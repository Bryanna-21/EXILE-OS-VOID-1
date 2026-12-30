//! Fixed-capacity VFS descriptor layer. No allocation and no filesystem-specific pointers.
use crate::error::{KernelError, Result};

pub const O_RDONLY: u32 = 0;
pub const O_WRONLY: u32 = 1;
pub const O_RDWR: u32 = 2;
pub const O_CREAT: u32 = 0x40;
pub const O_TRUNC: u32 = 0x200;
pub const O_APPEND: u32 = 0x400;
const ACCESS: u32 = 3;

pub const FIRST_FD: usize = 3;
pub const MAX_OPEN: usize = 32;
pub const MAX_PATH: usize = 128;
pub const MAX_NAME: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Node {
    pub start: u32,
    pub size: u32,
    pub is_dir: bool,
    pub entry: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirEntry {
    pub name: [u8; MAX_NAME],
    pub name_len: u8,
    pub node: Node,
}

impl DirEntry {
    pub fn name(&self) -> &[u8] {
        &self.name[..self.name_len as usize]
    }
}

pub trait FileSystem {
    fn lookup(&mut self, path: &str) -> Result<Node>;
    fn create(&mut self, path: &str) -> Result<Node>;
    fn read(&mut self, node: &Node, offset: u32, buf: &mut [u8]) -> Result<usize>;
    fn write(&mut self, node: &mut Node, offset: u32, data: &[u8]) -> Result<usize>;
    fn truncate(&mut self, node: &mut Node) -> Result<()>;
    fn next_entry(&mut self, node: &Node, cursor: &mut u32) -> Result<Option<DirEntry>>;
    fn mkdir(&mut self, _path: &str) -> Result<Node> {
        Err(KernelError::Unsupported)
    }
    fn unlink(&mut self, _path: &str) -> Result<()> {
        Err(KernelError::Unsupported)
    }
    fn rmdir(&mut self, _path: &str) -> Result<()> {
        Err(KernelError::Unsupported)
    }
    fn rename(&mut self, _from: &str, _to: &str) -> Result<()> {
        Err(KernelError::Unsupported)
    }
    fn sync(&mut self) -> Result<()>;
}

#[derive(Clone, Copy)]
struct OpenFile {
    owner: usize,
    node: Node,
    offset: u32,
    flags: u32,
    cursor: u32,
    dirty: bool,
}

pub struct Vfs<F: FileSystem> {
    fs: F,
    files: [Option<OpenFile>; MAX_OPEN],
}

impl<F: FileSystem> Vfs<F> {
    pub const fn new(fs: F) -> Self {
        Self {
            fs,
            files: [None; MAX_OPEN],
        }
    }

    pub fn filesystem(&mut self) -> &mut F {
        &mut self.fs
    }

    pub fn open(&mut self, owner: usize, path: &str, flags: u32) -> Result<usize> {
        if !path.starts_with('/')
            || path.len() > MAX_PATH
            || flags & !(ACCESS | O_CREAT | O_TRUNC | O_APPEND) != 0
            || flags & ACCESS == ACCESS
        {
            return Err(KernelError::InvalidArgument);
        }
        let writing = flags & ACCESS != O_RDONLY;
        if !writing && flags & (O_CREAT | O_TRUNC | O_APPEND) != 0 {
            return Err(KernelError::InvalidArgument);
        }
        if flags & O_TRUNC != 0 && !writing {
            return Err(KernelError::InvalidArgument);
        }
        let slot = self
            .files
            .iter()
            .position(Option::is_none)
            .ok_or(KernelError::TooManyOpen)?;
        let mut created = false;
        let mut node = match self.fs.lookup(path) {
            Err(KernelError::NotFound) if flags & O_CREAT != 0 => {
                created = true;
                self.fs.create(path)
            }
            other => other,
        }?;
        if node.is_dir && writing {
            return Err(KernelError::IsDirectory);
        }
        if self
            .files
            .iter()
            .flatten()
            .any(|f| f.node.entry == node.entry && (writing || f.flags & ACCESS != O_RDONLY))
        {
            return Err(KernelError::Busy);
        }
        if flags & O_TRUNC != 0 {
            self.fs.truncate(&mut node)?;
        }
        let offset = if flags & O_APPEND != 0 { node.size } else { 0 };
        self.files[slot] = Some(OpenFile {
            owner,
            node,
            offset,
            flags,
            cursor: 0,
            dirty: created || flags & O_TRUNC != 0,
        });
        Ok(slot + FIRST_FD)
    }

    fn sync_after_mutation(&mut self) -> Result<()> {
        match self.fs.sync() {
            Err(KernelError::Unsupported) => Ok(()),
            result => result,
        }
    }

    fn file(&mut self, owner: usize, fd: usize) -> Result<&mut OpenFile> {
        fd.checked_sub(FIRST_FD)
            .and_then(|i| self.files.get_mut(i))
            .and_then(Option::as_mut)
            .filter(|f| f.owner == owner)
            .ok_or(KernelError::BadDescriptor)
    }

    pub fn read(&mut self, owner: usize, fd: usize, buf: &mut [u8]) -> Result<usize> {
        let f = *self.file(owner, fd)?;
        if f.node.is_dir {
            return Err(KernelError::IsDirectory);
        }
        if f.flags & ACCESS == O_WRONLY {
            return Err(KernelError::BadDescriptor);
        }
        let n = self.fs.read(&f.node, f.offset, buf)?;
        self.file(owner, fd)?.offset =
            f.offset.checked_add(n as u32).ok_or(KernelError::Corrupt)?;
        Ok(n)
    }

    pub fn write(&mut self, owner: usize, fd: usize, data: &[u8]) -> Result<usize> {
        let slot = fd.checked_sub(FIRST_FD).ok_or(KernelError::BadDescriptor)?;
        if self.file(owner, fd)?.flags & ACCESS == O_RDONLY {
            return Err(KernelError::BadDescriptor);
        }
        self.file(owner, fd)?.dirty = true;
        let mut f = *self.file(owner, fd)?;
        if f.flags & O_APPEND != 0 {
            f.offset = f.node.size;
        }
        let n = self.fs.write(&mut f.node, f.offset, data)?;
        f.offset = f.offset.checked_add(n as u32).ok_or(KernelError::Corrupt)?;
        f.dirty |= n != 0;
        self.files[slot] = Some(f);
        Ok(n)
    }

    pub fn seek(&mut self, owner: usize, fd: usize, offset: u32) -> Result<u32> {
        let f = self.file(owner, fd)?;
        if f.node.is_dir || offset > f.node.size {
            return Err(KernelError::InvalidArgument);
        }
        f.offset = offset;
        Ok(offset)
    }

    pub fn read_dir(&mut self, owner: usize, fd: usize) -> Result<Option<DirEntry>> {
        let f = *self.file(owner, fd)?;
        if !f.node.is_dir {
            return Err(KernelError::NotDirectory);
        }
        let mut cursor = f.cursor;
        let entry = self.fs.next_entry(&f.node, &mut cursor)?;
        self.file(owner, fd)?.cursor = cursor;
        Ok(entry)
    }

    pub fn close(&mut self, owner: usize, fd: usize) -> Result<()> {
        let slot = fd.checked_sub(FIRST_FD).ok_or(KernelError::BadDescriptor)?;
        if slot >= MAX_OPEN || self.files[slot].is_none_or(|f| f.owner != owner) {
            return Err(KernelError::BadDescriptor);
        }
        let dirty = self.files[slot].is_some_and(|file| file.dirty);
        self.files[slot] = None;
        if dirty { self.fs.sync() } else { Ok(()) }
    }

    pub fn close_owner(&mut self, owner: usize) -> Result<()> {
        let mut dirty = false;
        for file in &mut self.files {
            if file.is_some_and(|value| value.owner == owner) {
                dirty |= file.is_some_and(|value| value.dirty);
                *file = None;
            }
        }
        if dirty { self.fs.sync() } else { Ok(()) }
    }

    pub fn mkdir(&mut self, path: &str) -> Result<Node> {
        let node = self.fs.mkdir(path)?;
        self.sync_after_mutation()?;
        Ok(node)
    }
    pub fn unlink(&mut self, path: &str) -> Result<()> {
        let node = self.fs.lookup(path)?;
        if self
            .files
            .iter()
            .flatten()
            .any(|file| file.node.entry == node.entry)
        {
            return Err(KernelError::Busy);
        }
        self.fs.unlink(path)?;
        self.sync_after_mutation()
    }
    pub fn rmdir(&mut self, path: &str) -> Result<()> {
        let node = self.fs.lookup(path)?;
        if self
            .files
            .iter()
            .flatten()
            .any(|file| file.node.entry == node.entry)
        {
            return Err(KernelError::Busy);
        }
        self.fs.rmdir(path)?;
        self.sync_after_mutation()
    }
    pub fn rename(&mut self, from: &str, to: &str) -> Result<()> {
        self.fs.rename(from, to)?;
        self.sync_after_mutation()
    }

    /// Flush filesystem metadata and pending data without closing descriptors.
    pub fn sync(&mut self) -> Result<()> {
        self.fs.sync()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockFs {
        sync_count: usize,
        created: bool,
    }

    impl FileSystem for MockFs {
        fn lookup(&mut self, path: &str) -> Result<Node> {
            match path {
                "/file" => Ok(Node {
                    start: 0,
                    size: 0,
                    is_dir: false,
                    entry: 1,
                }),
                "/other" | "/new" if self.created => Ok(Node {
                    start: 0,
                    size: 0,
                    is_dir: false,
                    entry: 2,
                }),
                _ => Err(KernelError::NotFound),
            }
        }

        fn create(&mut self, _path: &str) -> Result<Node> {
            self.created = true;
            Ok(Node {
                start: 0,
                size: 0,
                is_dir: false,
                entry: 2,
            })
        }

        fn read(&mut self, _node: &Node, _offset: u32, _buf: &mut [u8]) -> Result<usize> {
            Ok(0)
        }

        fn write(&mut self, node: &mut Node, offset: u32, data: &[u8]) -> Result<usize> {
            node.size = node.size.max(offset + data.len() as u32);
            Ok(data.len())
        }

        fn truncate(&mut self, node: &mut Node) -> Result<()> {
            node.size = 0;
            Ok(())
        }

        fn next_entry(&mut self, _node: &Node, _cursor: &mut u32) -> Result<Option<DirEntry>> {
            Ok(None)
        }

        fn mkdir(&mut self, path: &str) -> Result<Node> {
            Ok(Node {
                start: 0,
                size: 0,
                is_dir: true,
                entry: path.len() as u64,
            })
        }

        fn unlink(&mut self, _path: &str) -> Result<()> {
            Ok(())
        }

        fn rmdir(&mut self, _path: &str) -> Result<()> {
            Ok(())
        }

        fn rename(&mut self, _from: &str, _to: &str) -> Result<()> {
            Ok(())
        }

        fn sync(&mut self) -> Result<()> {
            self.sync_count += 1;
            Ok(())
        }
    }

    #[test]
    fn read_only_close_does_not_issue_flush() {
        let mut vfs = Vfs::new(MockFs {
            sync_count: 0,
            created: true,
        });
        let fd = vfs.open(7, "/file", O_RDONLY).unwrap();
        vfs.close(7, fd).unwrap();
        assert_eq!(vfs.filesystem().sync_count, 0);
    }

    #[test]
    fn write_close_flushes_once() {
        let mut vfs = Vfs::new(MockFs {
            sync_count: 0,
            created: true,
        });
        let fd = vfs.open(7, "/file", O_RDWR).unwrap();
        assert_eq!(vfs.write(7, fd, b"data").unwrap(), 4);
        vfs.close(7, fd).unwrap();
        assert_eq!(vfs.filesystem().sync_count, 1);
    }

    #[test]
    fn create_and_truncate_close_flush_metadata() {
        let mut vfs = Vfs::new(MockFs {
            sync_count: 0,
            created: false,
        });
        let created = vfs.open(7, "/new", O_CREAT | O_RDWR).unwrap();
        vfs.close(7, created).unwrap();
        assert_eq!(vfs.filesystem().sync_count, 1);

        let truncated = vfs.open(7, "/file", O_RDWR | O_TRUNC).unwrap();
        vfs.close(7, truncated).unwrap();
        assert_eq!(vfs.filesystem().sync_count, 2);
    }

    #[test]
    fn close_owner_flushes_only_dirty_descriptors() {
        let mut vfs = Vfs::new(MockFs {
            sync_count: 0,
            created: true,
        });
        let read_fd = vfs.open(7, "/file", O_RDONLY).unwrap();
        let write_fd = vfs.open(8, "/other", O_CREAT | O_RDWR).unwrap();
        vfs.write(8, write_fd, b"x").unwrap();
        vfs.close_owner(7).unwrap();
        assert_eq!(vfs.filesystem().sync_count, 0);
        vfs.close_owner(8).unwrap();
        assert_eq!(vfs.filesystem().sync_count, 1);
        assert!(vfs.close(7, read_fd).is_err());
    }
}
