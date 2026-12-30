//! Application version shared by the updater and HTTP User-Agent.
//!
//! The single version source is `apps/desktop/Cargo.toml` `package.version`.
//! `build.rs` reads it and injects `NEXTHRUM_APP_VERSION` at compile time.

#[cfg(test)]
#[path = "version_parse.rs"]
mod parse;

/// Desktop application version injected by `build.rs` from `apps/desktop/Cargo.toml`.
pub(crate) const APP_VERSION: &str = env!("NEXTHRUM_APP_VERSION");

/// HTTP User-Agent shared by this crate's update/download/client requests.
pub(crate) const USER_AGENT: &str = concat!("Nexthrum/", env!("NEXTHRUM_APP_VERSION"));

/// Prefer the Windows executable file version when present; otherwise use the
/// compile-time desktop version injected by `build.rs` (never the crate's own
/// `CARGO_PKG_VERSION`).
pub(crate) fn resolve_app_version(file_version: Option<String>, fallback: &str) -> String {
    file_version
        .filter(|version| !version.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn workspace_desktop_manifest() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("apps")
            .join("desktop")
            .join("Cargo.toml")
    }

    #[test]
    fn parses_desktop_package_version_from_fixture() {
        let fixture = r#"
            [package]
            name = "nexthrum"
            version = "2.1.0" # release version
            edition = "2024"

            [dependencies]
            example = { version = "9.9.9" }
        "#;
        assert_eq!(parse::parse_package_version(fixture).unwrap(), "2.1.0");
    }

    #[test]
    fn rejects_missing_invalid_or_duplicate_package_version() {
        assert!(parse::parse_package_version("[dependencies]\nversion = \"9.9.9\"\n").is_err());
        assert!(parse::parse_package_version("[package]\nversion = \"2.1\"\n").is_err());
        assert!(parse::parse_package_version(
            "[package]\nversion = \"2.1.0\"\nversion = \"2.1.1\"\n"
        )
        .is_err());
    }

    #[test]
    fn reads_desktop_version_from_workspace_relative_path() {
        let path = workspace_desktop_manifest();
        let version = parse::read_desktop_version(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        assert_eq!(version, APP_VERSION);
    }

    #[test]
    fn compile_time_version_and_user_agent_match_desktop_manifest() {
        let version = parse::read_desktop_version(&workspace_desktop_manifest()).unwrap();
        assert_eq!(APP_VERSION, version);
        assert_eq!(USER_AGENT, format!("Nexthrum/{version}"));
    }

    #[test]
    fn fallback_uses_desktop_version_and_preserves_existing_file_version() {
        assert_eq!(resolve_app_version(None, APP_VERSION), APP_VERSION);
        assert_eq!(
            resolve_app_version(Some(String::new()), APP_VERSION),
            APP_VERSION
        );
        assert_eq!(
            resolve_app_version(Some("9.9.9".to_string()), APP_VERSION),
            "9.9.9"
        );
    }
}
