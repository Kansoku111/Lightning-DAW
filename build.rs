// The manually published GitHub tag identifies the binary, even if Cargo.toml
// has not changed. Local builds keep the package version.
#[path = "src/version.rs"]
mod version;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=src/version.rs");
    println!("cargo:rerun-if-env-changed=LIGHTNING_DAW_RELEASE_VERSION");
    let name = std::env::var("LIGHTNING_DAW_RELEASE_VERSION")
        .unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned());
    let [major, minor, patch] = version::parse(&name).expect("expected a stable X.Y.Z version");
    println!("cargo:rustc-env=LIGHTNING_DAW_VERSION={name}");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        use winresource::VersionInfo::{FILEVERSION, PRODUCTVERSION};
        let number = (u64::from(major) << 48) | (u64::from(minor) << 32) | (u64::from(patch) << 16);
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico")
            .set("FileVersion", &name)
            .set("ProductVersion", &name)
            .set_version_info(FILEVERSION, number)
            .set_version_info(PRODUCTVERSION, number);
        res.compile().expect("embed app resources");
    }
}
