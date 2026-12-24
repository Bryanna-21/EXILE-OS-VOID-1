//! Shared, allocation-free kernel error vocabulary for drivers and filesystems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KernelError {
    Timeout,
    Io,
    NotFound,
    AlreadyExists,
    InvalidArgument,
    Unsupported,
    NoSpace,
    NoMemory,
    Corrupt,
    NotDirectory,
    IsDirectory,
    BadDescriptor,
    TooManyOpen,
    Busy,
    BadFormat,
    PermissionDenied,
    BadAddress,
}

pub type Result<T> = core::result::Result<T, KernelError>;

impl KernelError {
    pub const fn errno(self) -> i64 {
        match self {
            Self::Timeout => 110,
            Self::Io => 5,
            Self::NotFound => 2,
            Self::AlreadyExists => 17,
            Self::InvalidArgument => 22,
            Self::Unsupported => 38,
            Self::NoSpace => 28,
            Self::NoMemory => 12,
            Self::Corrupt => 117,
            Self::NotDirectory => 20,
            Self::IsDirectory => 21,
            Self::BadDescriptor => 9,
            Self::TooManyOpen => 24,
            Self::Busy => 16,
            Self::BadFormat => 8,
            Self::PermissionDenied => 13,
            Self::BadAddress => 14,
        }
    }

    pub const fn syscall_return(self) -> u64 {
        (-(self.errno())) as u64
    }
}
