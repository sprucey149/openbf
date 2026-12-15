// Sets cfg xtask_private when src/private exists. The public export drops
// that folder, and the tool then builds without its private commands.
use std::path::Path;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(xtask_private)");
    println!("cargo::rerun-if-changed=build.rs");
    // Watch src, not src/private: a missing path counts as changed, so the
    // exported tree (no src/private) would rebuild xtask on every run.
    println!("cargo::rerun-if-changed=src");
    if Path::new("src/private/mod.rs").is_file() {
        println!("cargo::rustc-cfg=xtask_private");
    }
}
