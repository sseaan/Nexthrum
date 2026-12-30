//! Platform data locations.
//!
//! Upgrading installs must keep reading the exact files used by the old
//! Windows (Tauri) and macOS (SwiftUI) hosts:
//!
//! - Windows: `%APPDATA%/Nexthrum/nexthrum_messages.db` and
//!   `%APPDATA%/Nexthrum/nexthrum_data/settings.json`
//! - macOS: `~/Library/Application Support/Nexthrum/nexthrum_messages.db` and
//!   `~/Library/Application Support/Nexthrum/settings.json`

use nexthrum_storage::StoragePaths;
use std::path::{Path, PathBuf};

/// Resolve the production storage paths using the host's legacy layout.
pub(crate) fn platform_storage_paths() -> Result<StoragePaths, String> {
    let root = platform_data_root()?;
    storage_paths_in(&root)
}

/// Resolve storage paths below an explicit root using the same layout as the
/// host platform. Used by production startup and by isolated runtimes.
pub(crate) fn storage_paths_in(root: &Path) -> Result<StoragePaths, String> {
    ensure_root(root)?;
    Ok(StoragePaths::new(
        root.join("nexthrum_messages.db"),
        settings_file_in(root),
    ))
}

pub(crate) fn ensure_root(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root)
        .map_err(|error| format!("Failed to create application data directory: {error}"))?;
    let settings_file = settings_file_in(root);
    if let Some(parent) = settings_file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Failed to create settings directory: {error}"))?;
    }
    Ok(())
}

fn settings_file_in(root: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        root.join("nexthrum_data").join("settings.json")
    }
    #[cfg(not(target_os = "windows"))]
    {
        root.join("settings.json")
    }
}

#[cfg(target_os = "windows")]
fn platform_data_root() -> Result<PathBuf, String> {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .map(|base| base.join("Nexthrum"))
        .map_err(|_| {
            "Could not resolve application data directory (APPDATA is not set)".to_string()
        })
}

#[cfg(not(target_os = "windows"))]
fn platform_data_root() -> Result<PathBuf, String> {
    dirs::data_dir()
        .map(|base| base.join("Nexthrum"))
        .ok_or_else(|| "Could not resolve application data directory".to_string())
}

#[cfg(test)]
mod tests {
    use super::storage_paths_in;

    #[test]
    fn explicit_root_keeps_the_platform_legacy_layout() {
        let root = tempfile::tempdir().unwrap();
        let paths = storage_paths_in(root.path()).unwrap();
        assert_eq!(
            paths.database_file,
            root.path().join("nexthrum_messages.db")
        );
        #[cfg(target_os = "windows")]
        assert_eq!(
            paths.settings_file,
            root.path().join("nexthrum_data").join("settings.json")
        );
        #[cfg(not(target_os = "windows"))]
        assert_eq!(paths.settings_file, root.path().join("settings.json"));
    }

    #[test]
    fn root_creation_failure_is_reported() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("not-a-directory");
        std::fs::write(&file, "x").unwrap();
        assert!(storage_paths_in(&file).is_err());
    }
}
