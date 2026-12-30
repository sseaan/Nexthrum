//! Windows update manifest (`latest.json`) parsing and minisign verification.
//!
//! The manifest URL, public key and platform keys below are the ones already
//! used by the released Tauri updater configuration (`apps/windows/src-tauri/
//! tauri.conf.json`). They are intentionally kept unchanged so existing
//! installations keep upgrading through the same channel.

use std::collections::HashMap;

use base64::Engine as _;
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;

use super::UpdateInfo;

pub(crate) const WINDOWS_MANIFEST_URL: &str =
    "https://github.com/sseaan/Nexthrum/releases/latest/download/latest.json";

/// Old Tauri updater public key (base64 of the minisign public key file).
pub(crate) const WINDOWS_UPDATER_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDNCODZGNjAzOTJFNTU3MTUKUldRVlYrV1NBL2FHTzhJZTVraUYrQXE1QlFMKzFUWS9VVUFneDJUVzZvdGFTMnI0VjBQaHNWN0IK";

/// Tauri's Windows NSIS target is preferred, with the plain target as fallback.
const WINDOWS_TARGETS: [&str; 2] = ["windows-x86_64-nsis", "windows-x86_64"];

pub(crate) const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_INSTALLER_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Deserialize)]
struct RawManifest {
    version: String,
    #[serde(default)]
    platforms: Option<HashMap<String, RawAsset>>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    signature: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct RawAsset {
    url: String,
    signature: String,
}

fn parse_version(value: &str) -> Result<Version, String> {
    let trimmed = value.trim();
    let trimmed = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    Version::parse(trimmed).map_err(|error| format!("invalid version '{value}': {error}"))
}

fn validate_https_url(url: &str) -> Result<(), String> {
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(format!("update URL must use HTTPS: '{url}'"));
    };
    if rest.is_empty()
        || rest.starts_with('/')
        || rest
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(format!("update URL is malformed: '{url}'"));
    }
    Ok(())
}

fn select_asset(manifest: &RawManifest) -> Result<RawAsset, String> {
    if let Some(platforms) = &manifest.platforms {
        for target in WINDOWS_TARGETS {
            if let Some(asset) = platforms.get(target) {
                return Ok(asset.clone());
            }
        }
        return Err(format!(
            "update manifest has no entry for any of {WINDOWS_TARGETS:?}"
        ));
    }
    match (&manifest.url, &manifest.signature) {
        (Some(url), Some(signature)) => Ok(RawAsset {
            url: url.clone(),
            signature: signature.clone(),
        }),
        _ => Err("update manifest is missing the Windows download entry".into()),
    }
}

/// Parse a `latest.json` payload and return the available update, if any.
///
/// Returns `Ok(None)` for equal or older versions: downgrades are treated as
/// "no update available" and never become downloadable.
pub(crate) fn parse_manifest(
    bytes: &[u8],
    current_version: &str,
) -> Result<Option<UpdateInfo>, String> {
    let manifest: RawManifest = serde_json::from_slice(bytes)
        .map_err(|error| format!("invalid update manifest: {error}"))?;
    let remote = parse_version(&manifest.version)?;
    let current = parse_version(current_version)?;
    if remote <= current {
        return Ok(None);
    }

    let asset = select_asset(&manifest)?;
    validate_https_url(&asset.url)?;
    if asset.signature.trim().is_empty() {
        return Err("update manifest entry has an empty signature".into());
    }

    Ok(Some(UpdateInfo {
        version: remote.to_string(),
        url: asset.url,
        signature: asset.signature,
    }))
}

fn decode_base64_text(encoded: &str) -> Result<String, String> {
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .map_err(|error| format!("invalid base64 data: {error}"))?;
    String::from_utf8(decoded).map_err(|_| "base64 data is not valid UTF-8".to_string())
}

/// Verify a minisign signature (and its signed version) over `bytes`.
///
/// The signature is verified before reading the trusted comment, and the
/// `version:` recorded in that signed comment must match the version advertised
/// by the manifest. That prevents a tampered manifest from pairing a newer
/// version with an older signed installer (a downgrade).
pub(crate) fn verify_signed_update(
    bytes: &[u8],
    announced_version: &str,
    signature_base64: &str,
    pubkey_base64: &str,
) -> Result<(), String> {
    let public_key_text = decode_base64_text(pubkey_base64)?;
    let public_key = PublicKey::decode(&public_key_text)
        .map_err(|error| format!("invalid update public key: {error}"))?;
    let signature_text = decode_base64_text(signature_base64)?;
    let signature = Signature::decode(&signature_text)
        .map_err(|error| format!("invalid update signature: {error}"))?;

    public_key
        .verify(bytes, &signature, true)
        .map_err(|error| format!("update signature verification failed: {error}"))?;

    // Only read the trusted comment after `verify` has validated its global
    // signature; before that it is attacker-controlled.
    let signed_version = signature
        .trusted_comment()
        .split('\t')
        .find_map(|field| field.strip_prefix("version:"))
        .ok_or_else(|| "update signature does not record the signed version".to_string())?;
    let signed = parse_version(signed_version)?;
    let announced = parse_version(announced_version)?;
    if signed != announced {
        return Err(format!(
            "update signature is for version {signed}, but the manifest advertises {announced}"
        ));
    }
    Ok(())
}

/// Verify downloaded installer bytes against the manifest and current version.
pub(crate) fn verify_windows_update(
    bytes: &[u8],
    update: &UpdateInfo,
    current_version: &str,
    pubkey_base64: &str,
) -> Result<(), String> {
    let announced = parse_version(&update.version)?;
    let current = parse_version(current_version)?;
    if announced <= current {
        return Err(format!(
            "refusing update to version {announced}: current version is {current}"
        ));
    }
    validate_https_url(&update.url)?;
    verify_signed_update(bytes, &update.version, &update.signature, pubkey_base64)
}

/// Public upstream test vectors (never real keys or secrets).
#[cfg(test)]
pub(crate) mod test_vectors {
    pub(crate) const PUBLIC_KEY: &str = "untrusted comment: minisign public key: A49EF4746FA6E6D7\nRWTX5qZvdPSepDGWg2bz8n6ArQnBMwgQK1geVosorcbLzcunD+KJ+cYe";
    pub(crate) const SIGNATURE_VERSIONED: &str = "untrusted comment: signature from tauri secret key\nRUTX5qZvdPSepPF2zsjvP/L/TQtBLRnWRvaq+4omK1UEugtQp/USrGiI1v762sDy3id3aor7bRC9ETyeot6lMHHrWoZ5hjUM1Qc=\ntrusted comment: timestamp:1791649051\tfile:payload\tversion:2.0.0\nDDq2CLOEl5cQmC2eJRHlnZPVViOZsu1CjpPKQoei4A/XBfkDqGO0B+QMrcrHgEQ5qV3mne75tdFWhJpqUXh9AA==";
    pub(crate) const PUBLIC_KEY_UNVERSIONED: &str = "untrusted comment: minisign public key E7620F1842B4E81F\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
    pub(crate) const SIGNATURE_UNVERSIONED: &str = "untrusted comment: signature from minisign secret key\nRUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=\ntrusted comment: timestamp:1633700835\tfile:test\tprehashed\nwLMDjy9FLAuxZ3q4NlEvkgtyhrr0gtTu6KC4KBJdITbbOeAi1zBIYo0v4iTgt8jJpIidRJnp94ABQkJAgAooBQ==";

    pub(crate) fn encode(text: &str) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::test_vectors::{
        encode, PUBLIC_KEY as TEST_PUBLIC_KEY,
        PUBLIC_KEY_UNVERSIONED as TEST_PUBLIC_KEY_UNVERSIONED,
        SIGNATURE_UNVERSIONED as TEST_SIGNATURE_UNVERSIONED,
        SIGNATURE_VERSIONED as TEST_SIGNATURE_VERSIONED,
    };
    use super::*;

    fn manifest(version: &str, target: &str, url: &str) -> String {
        format!(
            r#"{{
                "version": "{version}",
                "notes": "test",
                "pub_date": "2026-01-01T00:00:00Z",
                "platforms": {{
                    "{target}": {{
                        "url": "{url}",
                        "signature": "c2lnbmF0dXJl"
                    }}
                }}
            }}"#
        )
    }

    #[test]
    fn production_channel_keeps_old_endpoint_and_public_key() {
        assert_eq!(
            WINDOWS_MANIFEST_URL,
            "https://github.com/sseaan/Nexthrum/releases/latest/download/latest.json"
        );
        let decoded = decode_base64_text(WINDOWS_UPDATER_PUBKEY).unwrap();
        assert!(decoded.contains("3B86F60392E55715"));
        assert!(PublicKey::decode(&decoded).is_ok());
    }

    #[test]
    fn parses_static_manifest_and_prefers_nsis_target() {
        let json = r#"{
                "version": "2.0.2",
                "notes": "notes",
                "platforms": {
                    "windows-x86_64": {"url": "https://example.invalid/plain.exe", "signature": "cGxhaW4="},
                    "windows-x86_64-nsis": {"url": "https://example.invalid/setup.exe", "signature": "bnNpcw=="},
                    "darwin-aarch64": {"url": "https://example.invalid/app.zip", "signature": "bWFj"}
                }
            }"#;
        let update = parse_manifest(json.as_bytes(), "2.0.1").unwrap().unwrap();
        assert_eq!(update.version, "2.0.2");
        assert_eq!(update.url, "https://example.invalid/setup.exe");
        assert_eq!(update.signature, "bnNpcw==");
    }

    #[test]
    fn falls_back_to_windows_x86_64_and_supports_dynamic_manifest() {
        let json = manifest(
            "2.0.2",
            "windows-x86_64",
            "https://example.invalid/plain.exe",
        );
        let update = parse_manifest(json.as_bytes(), "2.0.1").unwrap().unwrap();
        assert_eq!(update.url, "https://example.invalid/plain.exe");

        let dynamic = r#"{
            "version": "2.0.2",
            "url": "https://example.invalid/dynamic.exe",
            "signature": "ZHluYW1pYw=="
        }"#;
        let update = parse_manifest(dynamic.as_bytes(), "2.0.1")
            .unwrap()
            .unwrap();
        assert_eq!(update.url, "https://example.invalid/dynamic.exe");
        assert_eq!(update.signature, "ZHluYW1pYw==");
    }

    #[test]
    fn rejects_downgrades_and_equal_versions() {
        for version in ["2.0.1", "2.0.0", "1.9.9", "v2.0.1"] {
            let json = manifest(
                version,
                "windows-x86_64-nsis",
                "https://example.invalid/setup.exe",
            );
            assert!(
                parse_manifest(json.as_bytes(), "2.0.1").unwrap().is_none(),
                "version {version} must not be offered as an update"
            );
        }
    }

    #[test]
    fn rejects_malformed_manifests_and_insecure_urls() {
        assert!(parse_manifest(b"{}", "2.0.1").is_err());
        assert!(parse_manifest(b"not json", "2.0.1").is_err());
        let bad_version = manifest(
            "not-a-version",
            "windows-x86_64-nsis",
            "https://example.invalid/setup.exe",
        );
        assert!(parse_manifest(bad_version.as_bytes(), "2.0.1").is_err());
        let no_windows = manifest("2.0.2", "darwin-aarch64", "https://example.invalid/app.zip");
        assert!(parse_manifest(no_windows.as_bytes(), "2.0.1").is_err());
        let http = manifest(
            "2.0.2",
            "windows-x86_64-nsis",
            "http://example.invalid/setup.exe",
        );
        assert!(parse_manifest(http.as_bytes(), "2.0.1").is_err());
        let empty_sig = r#"{
            "version": "2.0.2",
            "platforms": {"windows-x86_64-nsis": {"url": "https://example.invalid/setup.exe", "signature": ""}}
        }"#;
        assert!(parse_manifest(empty_sig.as_bytes(), "2.0.1").is_err());
        let invalid_current = manifest(
            "2.0.2",
            "windows-x86_64-nsis",
            "https://example.invalid/setup.exe",
        );
        assert!(parse_manifest(invalid_current.as_bytes(), "unknown").is_err());
    }

    #[test]
    fn verifies_versioned_minisign_signature() {
        let pubkey = encode(TEST_PUBLIC_KEY);
        let signature = encode(TEST_SIGNATURE_VERSIONED);
        verify_signed_update(b"test", "2.0.0", &signature, &pubkey).unwrap();

        assert!(verify_signed_update(b"tampered", "2.0.0", &signature, &pubkey).is_err());
        assert!(verify_signed_update(b"test", "3.0.0", &signature, &pubkey).is_err());
        assert!(verify_signed_update(b"test", "2.0.0", "not-base64", &pubkey).is_err());
        assert!(verify_signed_update(b"test", "2.0.0", &signature, "not-base64").is_err());
        let wrong_key = encode(&TEST_PUBLIC_KEY.replace("RWTX", "RWTY"));
        assert!(verify_signed_update(b"test", "2.0.0", &signature, &wrong_key).is_err());
    }

    #[test]
    fn rejects_signature_without_signed_version() {
        let pubkey = encode(TEST_PUBLIC_KEY_UNVERSIONED);
        let signature = encode(TEST_SIGNATURE_UNVERSIONED);
        let error = verify_signed_update(b"test", "2.0.0", &signature, &pubkey).unwrap_err();
        assert!(error.contains("signed version"), "{error}");
    }

    #[test]
    fn production_key_does_not_accept_test_signature() {
        let signature = encode(TEST_SIGNATURE_VERSIONED);
        assert!(
            verify_signed_update(b"test", "2.0.0", &signature, WINDOWS_UPDATER_PUBKEY).is_err()
        );
    }

    #[test]
    fn verify_windows_update_rejects_downgrade_and_bad_url() {
        let pubkey = encode(TEST_PUBLIC_KEY);
        let update = UpdateInfo {
            version: "2.0.0".into(),
            url: "https://example.invalid/setup.exe".into(),
            signature: encode(TEST_SIGNATURE_VERSIONED),
        };
        verify_windows_update(b"test", &update, "1.9.0", &pubkey).unwrap();
        assert!(verify_windows_update(b"test", &update, "2.0.0", &pubkey).is_err());
        assert!(verify_windows_update(b"test", &update, "2.1.0", &pubkey).is_err());

        let insecure = UpdateInfo {
            url: "http://example.invalid/setup.exe".into(),
            ..update
        };
        assert!(verify_windows_update(b"test", &insecure, "1.9.0", &pubkey).is_err());
    }
}
