use std::path::Path;
use std::process::Command;

fn git_describe(root: &Path) -> Option<String> {
    let out = Command::new("git")
        .args(["describe", "--tags", "--always", "--dirty"])
        .current_dir(root)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// Links the icon of the exe. Windows takes the one with the lowest number.
fn embed_icon() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::env::var("OUT_DIR").expect("OUT_DIR");
    let object = Path::new(&out).join("icon.o");
    let status = Command::new("x86_64-w64-mingw32-windres")
        .args(["-O", "coff", "icon/spin-wheel.rc"])
        .arg(&object)
        .status()
        .expect("windres not found");
    assert!(status.success(), "windres failed");
    println!("cargo:rustc-link-arg-bins={}", object.display());
}

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let root = Path::new(&manifest).join("../..");

    println!("cargo:rerun-if-env-changed=SPIN_WHEEL_VERSION");
    for p in [
        ".git/HEAD",
        ".git/index",
        ".git/packed-refs",
        ".git/refs",
        "crates",
    ] {
        let path = root.join(p);
        // A missing path makes cargo rerun this script on every build.
        if path.exists() {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    let version = std::env::var("SPIN_WHEEL_VERSION")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| git_describe(&root))
        .unwrap_or_else(|| "dev".into());
    println!("cargo:rustc-env=SPIN_WHEEL_VERSION={version}");

    embed_icon();

    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("slint build failed");
}
