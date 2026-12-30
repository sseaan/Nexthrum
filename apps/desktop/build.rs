use std::env;
use std::path::{Path, PathBuf};

fn maybe_rerun(path: &Path) {
    if path.exists() {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

fn resource_icon(manifest_dir: &Path) -> PathBuf {
    let icon = manifest_dir.join("assets").join("icon.ico");
    assert!(
        icon.is_file(),
        "required Windows resource input missing: {}",
        icon.display()
    );
    println!("cargo:rerun-if-changed={}", icon.display());
    icon
}

#[cfg(windows)]
fn embed_windows_resources(manifest_dir: &Path) {
    let icon = resource_icon(manifest_dir);

    // GPUI (`gpui-pre` / `gpui-pre-platform`) embeds the Windows application
    // manifest (DPI awareness, SegmentHeap, Common Controls, supportedOS), so
    // only add the application icon and version info here to avoid a duplicate
    // MANIFEST resource.
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(icon.to_str().expect("icon path is not valid UTF-8"));
    resource.set("ProductName", "Nexthrum");
    resource.set("FileDescription", "Nexthrum");
    resource.set("OriginalFilename", "Nexthrum.exe");
    resource.set("InternalName", "Nexthrum");
    resource.set("CompanyName", "Nexthrum");
    resource.set(
        "LegalCopyright",
        "Copyright © 2026 Sean. Licensed under AGPL-3.0.",
    );
    resource
        .compile()
        .expect("failed to compile Windows application resources");
}

#[cfg(not(windows))]
fn find_on_path(name: &str) -> Option<PathBuf> {
    if name.contains('/') || name.contains('\\') {
        let path = PathBuf::from(name);
        return path.is_file().then_some(path);
    }
    let path_var = env::var_os("PATH")?;
    env::split_paths(&path_var)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

#[cfg(not(windows))]
fn find_windres() -> PathBuf {
    if let Ok(value) = env::var("WINDRES") {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            if let Some(path) = find_on_path(trimmed) {
                return path;
            }
            panic!("WINDRES is set but not found: {trimmed}");
        }
    }
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let candidates: &[&str] = match arch.as_str() {
        "x86_64" => &["x86_64-w64-mingw32-windres", "llvm-windres", "windres"],
        "aarch64" => &["aarch64-w64-mingw32-windres", "llvm-windres", "windres"],
        "x86" => &["i686-w64-mingw32-windres", "llvm-windres", "windres"],
        _ => &["llvm-windres", "windres"],
    };
    for candidate in candidates {
        if let Some(path) = find_on_path(candidate) {
            return path;
        }
    }
    panic!("windres not found for Windows cross build; set WINDRES or install llvm-mingw");
}

#[cfg(not(windows))]
fn rc_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

#[cfg(not(windows))]
fn version_number(version: &str) -> String {
    let mut parts = version.split('.');
    let major = parts.next().unwrap_or("0");
    let minor = parts.next().unwrap_or("0");
    let patch = parts.next().unwrap_or("0");
    let clean = |value: &str| -> String {
        let digits: String = value.chars().take_while(|ch| ch.is_ascii_digit()).collect();
        if digits.is_empty() {
            "0".to_string()
        } else {
            digits
        }
    };
    format!("{},{},{},0", clean(major), clean(minor), clean(patch))
}

#[cfg(not(windows))]
fn embed_windows_resources(manifest_dir: &Path) {
    let icon = resource_icon(manifest_dir);
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is not set"));
    let rc_path = out_dir.join("nexthrum-resources.rc");
    let object_path = out_dir.join("nexthrum-resources.o");

    let version = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());
    let file_version = version_number(&version);
    let icon = rc_escape(&icon.to_string_lossy().replace('\\', "/"));
    let rc = format!(
        r#"#pragma code_page(65001)
1 VERSIONINFO
FILEVERSION {file_version}
PRODUCTVERSION {file_version}
FILEOS 0x40004
FILETYPE 0x1
FILESUBTYPE 0x0
FILEFLAGSMASK 0x3f
FILEFLAGS 0x0
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "000004b0"
    BEGIN
      VALUE "CompanyName", "Nexthrum"
      VALUE "FileDescription", "Nexthrum"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "Nexthrum"
      VALUE "LegalCopyright", "Copyright © 2026 Sean. Licensed under AGPL-3.0."
      VALUE "OriginalFilename", "Nexthrum.exe"
      VALUE "ProductName", "Nexthrum"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0, 0x04b0
  END
END
1 ICON "{icon}"
"#,
    );
    std::fs::write(&rc_path, rc).expect("failed to write Windows resource script");

    let target = match env::var("CARGO_CFG_TARGET_ARCH")
        .unwrap_or_default()
        .as_str()
    {
        "x86_64" => Some("pe-x86-64"),
        "aarch64" => Some("pe-aarch64-little"),
        "x86" => Some("pe-i386"),
        _ => None,
    };
    let windres = find_windres();
    println!("cargo:rerun-if-env-changed=WINDRES");
    let mut command = std::process::Command::new(&windres);
    command
        .arg("--include-dir")
        .arg(manifest_dir)
        .arg("--input")
        .arg(&rc_path)
        .arg("--output")
        .arg(&object_path)
        .arg("--output-format=coff");
    if let Some(target) = target {
        command.arg(format!("--target={target}"));
    }
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("failed to run {}: {error}", windres.display()));
    if !output.status.success() {
        panic!(
            "windres failed for Windows resources ({}):\nstdout: {}\nstderr: {}",
            windres.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    println!("cargo:rustc-link-arg-bins={}", object_path.display());
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    // Windows resources (icon + version info only; GPUI embeds the manifest)
    // apply to both debug and release builds: native Windows uses winresource,
    // while non-Windows hosts compile the same .rc through a real windres (e.g.
    // llvm-mingw). macOS loads Sparkle at runtime from Contents/Frameworks via
    // dlopen, so no build-script link flags or private rpaths are emitted.
    if target_os == "windows" {
        embed_windows_resources(&manifest_dir);
    }

    maybe_rerun(&manifest_dir.join("assets").join("AppIcon.icns"));
    maybe_rerun(&manifest_dir.join("assets").join("tray-icon.png"));
    maybe_rerun(&manifest_dir.join("assets").join("icon.png"));
}
