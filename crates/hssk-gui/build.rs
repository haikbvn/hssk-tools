fn main() {
    println!("cargo:rerun-if-changed=../../packaging/assets/icon.ico");
    println!("cargo:rerun-if-env-changed=CARGO_CFG_TARGET_OS");

    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../packaging/assets/icon.ico");
        res.set("ProductName", "HSSK Tools");
        res.set(
            "FileDescription",
            "HSSK Tools — National Health Record Bulk Push Desktop App",
        );
        res.set("CompanyName", "hososuckhoe.com.vn");
        if let Err(err) = res.compile() {
            panic!("failed to compile Windows icon/version resource: {err}");
        }
    }
}
