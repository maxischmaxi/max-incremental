fn main() {
    println!("cargo:rerun-if-changed=icon.ico");
    let system = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // the library of Steam lies next to the program
    if std::env::var_os("CARGO_FEATURE_STEAM").is_some() && system == "linux" {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("icon.ico");
        // a build without an icon is still a build
        if let Err(error) = resource.compile() {
            println!("cargo:warning=no exe icon: {error}");
        }
    }
}
