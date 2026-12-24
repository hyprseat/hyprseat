//! Builds the guard (`src/guard.bpf.c`) for the kernel's BPF machine; `src/guard.rs` carries it.

use std::path::Path;
use std::process::Command;

fn main() {
    const SRC: &str = "src/guard.bpf.c";
    println!("cargo::rerun-if-changed={SRC}");
    println!("cargo::rerun-if-env-changed=CLANG");
    let out = Path::new(&std::env::var_os("OUT_DIR").expect("cargo says where")).join("guard.o");
    let clang = std::env::var_os("CLANG").unwrap_or_else(|| "clang".into());
    // -g: the kernel's structures by name (BTF), to find their fields in the kernel that runs
    let done = Command::new(&clang)
        .args(["-O2", "-g", "-Wall", "-Werror", "-target", "bpf"])
        .args(["-fdebug-compilation-dir=.", "-c", SRC, "-o"])
        .arg(&out)
        .status();
    match done {
        Ok(s) if s.success() => {}
        Ok(s) => panic!("{}: {SRC}: {s}", clang.display()),
        Err(e) => panic!(
            "{} builds {SRC}, and libbpf has its headers: {e}",
            clang.display()
        ),
    }
}
