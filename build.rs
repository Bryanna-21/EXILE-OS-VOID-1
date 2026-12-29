use std::{env, fs, path::PathBuf};
fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=NEBULA_INIT_ELF");
    println!("cargo:rerun-if-env-changed=NEBULA_GPU_TIMEOUT_TEST");
    if env::var("NEBULA_GPU_TIMEOUT_TEST").as_deref() == Ok("1") {
        println!("cargo:rustc-env=NEBULA_GPU_TIMEOUT_TEST=1");
        println!("cargo:rustc-env=NEBULA_BLOCK_TIMEOUT_TEST=1");
        println!("cargo:rustc-env=NEBULA_NET_TIMEOUT_TEST=1");
        println!("cargo:rustc-env=NEBULA_INPUT_FAULT_TEST=1");
    }
    let init_path = match env::var_os("NEBULA_INIT_ELF") {
        Some(value) => {
            let path = PathBuf::from(value);
            let path = if path.is_absolute() {
                path
            } else {
                PathBuf::from(&dir).join(path)
            };
            if !path.is_file() || fs::metadata(&path).map(|m| m.len()).unwrap_or(0) == 0 {
                panic!("NEBULA_INIT_ELF must name a non-empty Zig init ELF");
            }
            path
        }
        None => {
            let path = out.join("empty-init.elf");
            fs::write(&path, []).expect("write empty init ELF marker");
            path
        }
    };
    println!("cargo:rerun-if-changed={}", init_path.display());
    println!(
        "cargo:rustc-env=NEBULA_INIT_ELF_PATH={}",
        init_path.display()
    );
    println!("cargo:rerun-if-changed=linker-a64.ld");
    println!("cargo:rerun-if-changed=linker-a32.ld");
    println!("cargo:rerun-if-changed=src/arch");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("none") {
        let ld = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
            Ok("aarch64") => "linker-a64.ld",
            Ok("arm") => "linker-a32.ld",
            _ => panic!("nebula-mobile supports aarch64 and armv7a only"),
        };
        println!("cargo:rustc-link-arg-bins=-T{dir}/{ld}");
        println!("cargo:rustc-link-arg-bins=--gc-sections");
        println!("cargo:rustc-link-arg-bins=--build-id=none");
    }
}
