use std::env;
use std::path::PathBuf;

#[path = "src/version_parse.rs"]
mod version_parse;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is not set"));
    let desktop_manifest = manifest_dir
        .join("..")
        .join("..")
        .join("apps")
        .join("desktop")
        .join("Cargo.toml");
    println!("cargo:rerun-if-changed={}", desktop_manifest.display());

    let version = version_parse::read_desktop_version(&desktop_manifest).unwrap_or_else(|error| {
        panic!(
            "failed to read desktop package.version for NEXTHRUM_APP_VERSION from {}: {error}",
            desktop_manifest.display()
        )
    });
    println!("cargo:rustc-env=NEXTHRUM_APP_VERSION={version}");
}
