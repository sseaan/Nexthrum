//! Pure parser for `apps/desktop/Cargo.toml` `[package] version`.
//!
//! Shared by `build.rs` (via `#[path]`) and the crate's isolated unit tests so
//! the compile-time version injection is tested against the exact parser.

use std::path::Path;

pub(crate) fn parse_package_version(text: &str) -> Result<String, String> {
    let mut in_package = false;
    let mut version: Option<String> = None;

    for (index, raw_line) in text.lines().enumerate() {
        let line_number = index + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            let Some(header) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            else {
                return Err(format!("line {line_number}: malformed TOML section header"));
            };
            in_package = header.trim() == "package";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "version" {
            continue;
        }
        if version.is_some() {
            return Err("duplicate package.version in [package]".into());
        }
        let value = value.trim();
        let Some(rest) = value.strip_prefix('"') else {
            return Err(format!(
                "line {line_number}: package.version must be a quoted string"
            ));
        };
        let Some((version_value, trailing)) = rest.split_once('"') else {
            return Err(format!(
                "line {line_number}: unterminated package.version string"
            ));
        };
        let trailing = trailing.trim();
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return Err(format!(
                "line {line_number}: unexpected text after package.version"
            ));
        }
        if !is_valid_version(version_value) {
            return Err(format!(
                "line {line_number}: invalid package.version {version_value:?}"
            ));
        }
        version = Some(version_value.to_string());
    }

    version.ok_or_else(|| "no [package] version found".to_string())
}

pub(crate) fn read_desktop_version(path: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    parse_package_version(&text).map_err(|error| format!("{}: {error}", path.display()))
}

fn is_valid_version(value: &str) -> bool {
    let mut parts = value.splitn(3, '.');
    let (Some(major), Some(minor), Some(rest)) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let numeric = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !numeric(major) || !numeric(minor) {
        return false;
    }
    let patch_len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if patch_len == 0 {
        return false;
    }
    let (_patch, suffix) = rest.split_at(patch_len);
    if suffix.is_empty() {
        return true;
    }
    (suffix.starts_with('.') || suffix.starts_with('-'))
        && suffix.len() > 1
        && suffix[1..]
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
}
