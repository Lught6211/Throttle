//! Puts the icon and version info into throttle.exe.

fn main() {
    println!("cargo:rerun-if-changed=assets/throttle.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/throttle.ico");
    // The app works fine without this, so a missing tool is only a warning.
    if let Err(e) = res.compile() {
        println!("cargo:warning=The exe gets no icon: {e}");
    }
}
