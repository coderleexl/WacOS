use std::{
    env,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

/// Provide a link-time `libxkbcommon-x11.so` shim in OUT_DIR when the runtime
/// shared library (`libxkbcommon-x11.so.0`) is installed without the `-dev` symlink.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let lib_dirs = [
        "/usr/lib/x86_64-linux-gnu",
        "/lib/x86_64-linux-gnu",
        "/usr/lib64",
        "/usr/lib",
    ];
    let has_dev = lib_dirs
        .iter()
        .any(|dir| Path::new(dir).join("libxkbcommon-x11.so").exists());
    if has_dev {
        return;
    }
    let Some(runtime_so) = lib_dirs
        .iter()
        .map(|dir| Path::new(dir).join("libxkbcommon-x11.so.0"))
        .find(|p| p.exists())
    else {
        return;
    };
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let shim_dir = out_dir.join("libshim");
    let _ = std::fs::create_dir_all(&shim_dir);
    let link_path = shim_dir.join("libxkbcommon-x11.so");
    if link_path.exists() || link_path.symlink_metadata().is_ok() {
        let _ = std::fs::remove_file(&link_path);
    }
    if symlink(&runtime_so, &link_path).is_ok() {
        println!("cargo:rustc-link-search=native={}", shim_dir.display());
    }
}
