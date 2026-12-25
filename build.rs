use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/icon.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // embed-resource menamai hasil llvm-rc "icon.lib" padahal isinya format
    // .res; lld-link membuangnya sehingga EXE tidak punya .rsrc/ikon sama
    // sekali (ikon generik di Start Menu/taskbar). Kompilasi sendiri ke
    // icon.res agar linker menanam resource ikon.
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let res = out.join("icon.res");
    let home = std::env::var("HOME").unwrap_or_default();
    let candidates = [
        std::env::var("LLVM_RC").unwrap_or_default(),
        "llvm-rc".into(),
        "/usr/bin/llvm-rc-23".into(),
        "/usr/lib/llvm-23/bin/llvm-rc".into(),
        format!("{home}/workspace/.tools/llvm-mingw-20250528-ucrt-ubuntu-22.04-x86_64/bin/llvm-rc"),
    ];
    for rc in candidates.iter().filter(|c| !c.is_empty()) {
        let ok = Command::new(rc)
            .arg(format!("/fo{}", res.display()))
            .arg("/Iassets")
            .arg("assets/icon.rc")
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok && res.exists() {
            println!("cargo:rustc-link-arg-bins={}", res.display());
            return;
        }
    }
    // Fallback (mis. build di Windows asli dengan rc.exe).
    embed_resource::compile("assets/icon.rc", embed_resource::NONE)
        .manifest_optional()
        .unwrap();
}
