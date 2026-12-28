fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../assets/netgo.ico");
        let mut resource = winresource::WindowsResource::new();
        resource
            .set_icon("../../assets/netgo.ico")
            .set("ProductName", "NetGo")
            .set("FileDescription", "NetGo Desktop");
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
            resource.set_windres_path("windres").set_ar_path("ar");
        }
        resource
            .compile()
            .expect("embed the NetGo application icon");
    }
}
