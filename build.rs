fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=icon.ico");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        // winres itself handles the cross case (windres on Unix, rc.exe on
        // Windows), so do not gate this block with #[cfg(windows)] — that
        // would silently skip the icon and UAC manifest when cross-compiling.
        let mut res = winres::WindowsResource::new();
        res.set_manifest_file("app.manifest");
        res.set_icon("icon.ico");
        if let Err(e) = res.compile() {
            eprintln!("winres error: {}", e);
        }
        // winres emits `rustc-link-lib=static=resource` for GNU targets, but
        // resource.o has no referenced symbols, so the linker may drop the
        // whole archive member (observed with lld). Pass the object directly
        // to guarantee .rsrc (icon + UAC manifest) ends up in the PE.
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
            if let Ok(out_dir) = std::env::var("OUT_DIR") {
                let resource_obj = std::path::PathBuf::from(out_dir).join("resource.o");
                if resource_obj.exists() {
                    println!("cargo:rustc-link-arg={}", resource_obj.display());
                }
            }
        }
    }
}
