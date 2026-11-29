fn main() {
    let icon = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/app-icon.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    nana_app_icon::embed_windows_from(icon);
    if std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default() == "msvc" {
        println!("cargo:rustc-link-arg=/NOIMPLIB");
        println!("cargo:rustc-link-arg=/NOEXP");
    }
}
