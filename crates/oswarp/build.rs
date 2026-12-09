fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=../../assets/OSWarp.ico");

    #[cfg(target_os = "windows")]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/OSWarp.ico");
        res.set_manifest_file("app.manifest");
        res.set("ProductName", "OSWarp");
        res.set("FileDescription", "OSWarp");
        res.compile()?;
    }

    Ok(())
}
