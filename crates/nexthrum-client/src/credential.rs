//! Credential vault adapters and settings/credential transaction logic.

use nexthrum_core::AppSettings;
use nexthrum_storage::StoragePaths;
use std::sync::Mutex;

/// Minimal credential vault port so migration and rollback logic are testable
/// without touching the real OS vault.
pub trait CredentialStore: Send + Sync {
    fn read(&self) -> Result<Option<String>, String>;
    fn write(&self, secret: &str) -> Result<(), String>;
    fn delete(&self) -> Result<(), String>;
}

/// In-memory vault used by isolated/loopback runtimes and tests.
#[derive(Default)]
pub struct MemoryCredentialStore {
    secret: Mutex<Option<String>>,
}

impl MemoryCredentialStore {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub fn with_secret(secret: Option<&str>) -> Self {
        Self {
            secret: Mutex::new(secret.map(str::to_string)),
        }
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn read(&self) -> Result<Option<String>, String> {
        Ok(self.secret.lock().unwrap().clone())
    }

    fn write(&self, secret: &str) -> Result<(), String> {
        *self.secret.lock().unwrap() = Some(secret.to_string());
        Ok(())
    }

    fn delete(&self) -> Result<(), String> {
        *self.secret.lock().unwrap() = None;
        Ok(())
    }
}

pub(crate) fn redact_secret(message: &str, secret: &str) -> String {
    if secret.is_empty() {
        return message.to_string();
    }
    message.replace(secret, "[redacted]")
}

/// Remove raw `http(s)://` / `ws(s)://` URLs from diagnostics so logs and
/// events never expose server addresses or token-bearing query strings.
pub(crate) fn redact_urls(message: &str) -> String {
    const SCHEMES: [&str; 4] = ["https://", "http://", "wss://", "ws://"];
    let mut output = String::with_capacity(message.len());
    let mut rest = message;
    loop {
        let mut earliest: Option<(usize, usize)> = None;
        for scheme in SCHEMES {
            if let Some(position) = rest.find(scheme) {
                if earliest.is_none_or(|(current, _)| position < current) {
                    earliest = Some((position, scheme.len()));
                }
            }
        }
        let Some((position, scheme_length)) = earliest else {
            output.push_str(rest);
            break;
        };
        output.push_str(&rest[..position]);
        output.push_str("[url]");
        let after = &rest[position + scheme_length..];
        let end = after
            .char_indices()
            .find(|(_, character)| {
                character.is_whitespace()
                    || matches!(character, ')' | ']' | '}' | '"' | '\'' | ',' | ';')
            })
            .map(|(index, _)| index)
            .unwrap_or(after.len());
        rest = &after[end..];
    }
    output
}

#[cfg(windows)]
mod platform {
    use super::{CredentialStore, CREDENTIAL_TARGET};
    use std::ptr;
    use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
    use windows_sys::Win32::Security::Credentials::{
        CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
        CRED_TYPE_GENERIC,
    };

    pub struct PlatformVault;

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn last_error() -> u32 {
        unsafe { windows_sys::Win32::Foundation::GetLastError() }
    }

    impl CredentialStore for PlatformVault {
        fn read(&self) -> Result<Option<String>, String> {
            let target = wide(CREDENTIAL_TARGET);
            let mut credential = ptr::null_mut();
            let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) };
            if ok == 0 {
                let error = last_error();
                if error == ERROR_NOT_FOUND {
                    return Ok(None);
                }
                return Err(format!("Windows Credential Manager read failed: {error}"));
            }

            let result = unsafe {
                let credential_ref = &*credential;
                if credential_ref.CredentialBlobSize == 0 || credential_ref.CredentialBlob.is_null()
                {
                    Ok(Some(String::new()))
                } else {
                    let bytes = std::slice::from_raw_parts(
                        credential_ref.CredentialBlob,
                        credential_ref.CredentialBlobSize as usize,
                    );
                    String::from_utf8(bytes.to_vec())
                        .map(Some)
                        .map_err(|_| "Windows Credential Manager token is not UTF-8".to_string())
                }
            };
            unsafe { CredFree(credential.cast()) };
            result
        }

        fn write(&self, secret: &str) -> Result<(), String> {
            let target = wide(CREDENTIAL_TARGET);
            let mut blob = secret.as_bytes().to_vec();
            let credential = CREDENTIALW {
                Flags: 0,
                Type: CRED_TYPE_GENERIC,
                TargetName: target.as_ptr() as *mut u16,
                Comment: ptr::null_mut(),
                LastWritten: windows_sys::Win32::Foundation::FILETIME {
                    dwLowDateTime: 0,
                    dwHighDateTime: 0,
                },
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                AttributeCount: 0,
                Attributes: ptr::null_mut(),
                TargetAlias: ptr::null_mut(),
                UserName: ptr::null_mut(),
            };
            let ok = unsafe { CredWriteW(&credential, 0) };
            if ok == 0 {
                return Err(format!(
                    "Windows Credential Manager write failed: {}",
                    last_error()
                ));
            }
            Ok(())
        }

        fn delete(&self) -> Result<(), String> {
            let target = wide(CREDENTIAL_TARGET);
            let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
            if ok == 0 {
                let error = last_error();
                if error == ERROR_NOT_FOUND {
                    return Ok(());
                }
                return Err(format!("Windows Credential Manager delete failed: {error}"));
            }
            Ok(())
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::CredentialStore;
    use security_framework::passwords::{
        delete_generic_password, generic_password, set_generic_password, PasswordOptions,
    };
    use security_framework_sys::base::errSecItemNotFound;

    const SERVICE: &str = "com.nexthrum.gotify";
    const ACCOUNT: &str = "client-token";

    pub struct PlatformVault;

    impl CredentialStore for PlatformVault {
        fn read(&self) -> Result<Option<String>, String> {
            let options = PasswordOptions::new_generic_password(SERVICE, ACCOUNT);
            match generic_password(options) {
                Ok(bytes) => String::from_utf8(bytes)
                    .map(Some)
                    .map_err(|_| "Stored Keychain credential is not valid UTF-8".to_string()),
                Err(error) if error.code() == errSecItemNotFound => Ok(None),
                Err(error) => Err(format!("macOS Keychain read failed: {error}")),
            }
        }

        fn write(&self, secret: &str) -> Result<(), String> {
            set_generic_password(SERVICE, ACCOUNT, secret.as_bytes())
                .map_err(|error| format!("macOS Keychain write failed: {error}"))
        }

        fn delete(&self) -> Result<(), String> {
            match delete_generic_password(SERVICE, ACCOUNT) {
                Ok(()) => Ok(()),
                Err(error) if error.code() == errSecItemNotFound => Ok(()),
                Err(error) => Err(format!("macOS Keychain delete failed: {error}")),
            }
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::CredentialStore;

    /// Fallback for unsupported platforms; production targets use the OS vault.
    pub struct PlatformVault;

    impl CredentialStore for PlatformVault {
        fn read(&self) -> Result<Option<String>, String> {
            Ok(None)
        }

        fn write(&self, _: &str) -> Result<(), String> {
            Ok(())
        }

        fn delete(&self) -> Result<(), String> {
            Ok(())
        }
    }
}

pub use platform::PlatformVault;

#[cfg(windows)]
const CREDENTIAL_TARGET: &str = "Nexthrum/GotifyClientToken";

pub struct LoadOutcome {
    pub settings: AppSettings,
    /// Set when a configured install could not read the credential vault. The
    /// error has no secret attached and non-secret settings are preserved.
    pub credential_error: Option<String>,
}

/// Load settings and migrate a legacy plaintext token into the vault.
///
/// An unconfigured install (no settings file, or an empty server URL with no
/// token) never touches the credential vault, so first launch cannot trigger a
/// Keychain prompt.
pub fn load_settings_with(paths: &StoragePaths, store: &dyn CredentialStore) -> LoadOutcome {
    let Some(mut settings) = nexthrum_storage::load_settings(paths) else {
        return LoadOutcome {
            settings: AppSettings::default(),
            credential_error: None,
        };
    };

    if !settings.client_token.is_empty() {
        let token = settings.client_token.clone();
        match store.write(&token) {
            Ok(()) => {
                let mut persisted = settings.clone();
                persisted.client_token.clear();
                if let Err(error) = nexthrum_storage::save_settings(paths, &persisted) {
                    log::warn!(
                        "Keeping legacy plaintext token until it can be scrubbed: {}",
                        redact_secret(&redact_urls(&error), &token)
                    );
                }
            }
            Err(error) => {
                // Keep the plaintext token usable for this run; retry next launch.
                log::warn!(
                    "Keeping legacy plaintext token until migration succeeds: {}",
                    redact_secret(&redact_urls(&error), &token)
                );
            }
        }
        return LoadOutcome {
            settings,
            credential_error: None,
        };
    }

    if settings.server_url.trim().is_empty() {
        return LoadOutcome {
            settings,
            credential_error: None,
        };
    }

    match store.read() {
        Ok(secret) => settings.client_token = secret.unwrap_or_default(),
        Err(error) => {
            log::warn!(
                "Could not read the stored Gotify token: {}",
                redact_urls(&error)
            );
            return LoadOutcome {
                settings,
                credential_error: Some(error),
            };
        }
    }

    LoadOutcome {
        settings,
        credential_error: None,
    }
}

/// Persist settings with the token in the vault and the JSON scrubbed.
///
/// If writing the JSON fails, the previous vault value is restored so both
/// stores remain consistent.
pub fn save_settings_with(
    paths: &StoragePaths,
    store: &dyn CredentialStore,
    settings: &AppSettings,
) -> Result<(), String> {
    let previous = store.read()?;

    if settings.client_token.is_empty() {
        store.delete()?;
    } else {
        store.write(&settings.client_token)?;
    }

    let mut persisted = settings.clone();
    persisted.client_token.clear();
    if let Err(error) = nexthrum_storage::save_settings(paths, &persisted) {
        let rollback = match previous.as_deref() {
            Some(secret) if !secret.is_empty() => store.write(secret),
            _ => store.delete(),
        };
        return match rollback {
            Ok(()) => Err(error),
            Err(rollback_error) => Err(format!(
                "{error}; restoring the previous credential also failed: {rollback_error}"
            )),
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        load_settings_with, redact_secret, save_settings_with, CredentialStore,
        MemoryCredentialStore,
    };
    use nexthrum_core::AppSettings;
    use nexthrum_storage::StoragePaths;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    fn paths() -> StoragePaths {
        let dir = tempfile::tempdir().unwrap().keep();
        StoragePaths {
            database_file: dir.join("db/messages.sqlite"),
            settings_file: dir.join("prefs/settings.json"),
        }
    }

    fn settings() -> AppSettings {
        AppSettings {
            server_url: "https://gotify.example.test".into(),
            client_token: "secret".into(),
            ..Default::default()
        }
    }

    fn raw(paths: &StoragePaths) -> String {
        std::fs::read_to_string(&paths.settings_file).unwrap_or_default()
    }

    #[derive(Default)]
    struct CountingVault {
        inner: MemoryCredentialStore,
        reads: AtomicUsize,
        writes: AtomicUsize,
        fail_write: Mutex<bool>,
        fail_read: Mutex<bool>,
    }

    impl CredentialStore for CountingVault {
        fn read(&self) -> Result<Option<String>, String> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            if *self.fail_read.lock().unwrap() {
                return Err("vault locked".into());
            }
            self.inner.read()
        }

        fn write(&self, secret: &str) -> Result<(), String> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            if *self.fail_write.lock().unwrap() {
                return Err("vault unavailable".into());
            }
            self.inner.write(secret)
        }

        fn delete(&self) -> Result<(), String> {
            self.inner.delete()
        }
    }

    #[test]
    fn unconfigured_start_does_not_touch_the_vault() {
        let paths = paths();
        let vault = CountingVault::default();
        let loaded = load_settings_with(&paths, &vault);
        assert_eq!(loaded.settings.client_token, "");
        assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
        assert_eq!(vault.writes.load(Ordering::SeqCst), 0);

        std::fs::create_dir_all(paths.settings_file.parent().unwrap()).unwrap();
        std::fs::write(&paths.settings_file, r#"{"server_url":""}"#).unwrap();
        let loaded = load_settings_with(&paths, &vault);
        assert_eq!(loaded.settings.client_token, "");
        assert_eq!(vault.reads.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn saving_moves_the_token_out_of_the_settings_file() {
        let paths = paths();
        let vault = MemoryCredentialStore::new();
        save_settings_with(&paths, &vault, &settings()).unwrap();

        assert_eq!(vault.read().unwrap().as_deref(), Some("secret"));
        let persisted = raw(&paths);
        assert!(!persisted.contains("secret"));
        assert!(persisted.contains("gotify.example.test"));
    }

    #[test]
    fn loading_migrates_a_legacy_plaintext_token_once() {
        let paths = paths();
        std::fs::create_dir_all(paths.settings_file.parent().unwrap()).unwrap();
        std::fs::write(
            &paths.settings_file,
            r#"{"server_url":"https://gotify.example.test","client_token":"legacy"}"#,
        )
        .unwrap();

        let vault = CountingVault::default();
        let loaded = load_settings_with(&paths, &vault);
        assert_eq!(loaded.settings.client_token, "legacy");
        assert_eq!(loaded.settings.server_url, "https://gotify.example.test");
        assert_eq!(vault.writes.load(Ordering::SeqCst), 1);
        assert!(!raw(&paths).contains("legacy"));

        let reloaded = load_settings_with(&paths, &vault);
        assert_eq!(reloaded.settings.client_token, "legacy");
        assert_eq!(vault.writes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn failed_migration_keeps_settings_usable_until_retry() {
        let paths = paths();
        std::fs::create_dir_all(paths.settings_file.parent().unwrap()).unwrap();
        std::fs::write(
            &paths.settings_file,
            r#"{"server_url":"https://gotify.example.test","client_token":"legacy"}"#,
        )
        .unwrap();

        let vault = CountingVault::default();
        *vault.fail_write.lock().unwrap() = true;
        let loaded = load_settings_with(&paths, &vault);
        assert_eq!(loaded.settings.client_token, "legacy");
        assert_eq!(loaded.settings.server_url, "https://gotify.example.test");
        assert!(raw(&paths).contains("legacy"));

        *vault.fail_write.lock().unwrap() = false;
        let migrated = load_settings_with(&paths, &vault);
        assert_eq!(migrated.settings.client_token, "legacy");
        assert!(!raw(&paths).contains("legacy"));
    }

    #[test]
    fn failed_settings_write_restores_the_previous_credential() {
        let paths = paths();
        let vault = MemoryCredentialStore::new();
        save_settings_with(&paths, &vault, &settings()).unwrap();

        // Replace the settings file with a directory so the atomic rename fails.
        std::fs::remove_file(&paths.settings_file).unwrap();
        std::fs::create_dir_all(&paths.settings_file).unwrap();

        let mut updated = settings();
        updated.client_token = "rotated".into();
        let error = save_settings_with(&paths, &vault, &updated).unwrap_err();
        assert!(error.contains("settings"), "unexpected error: {error}");
        assert_eq!(vault.read().unwrap().as_deref(), Some("secret"));
    }

    #[test]
    fn vault_read_failure_keeps_non_secret_settings() {
        let paths = paths();
        let vault = CountingVault::default();
        save_settings_with(&paths, &vault, &settings()).unwrap();
        // Wipe the file's token and make reads fail.
        let mut persisted = settings();
        persisted.client_token.clear();
        nexthrum_storage::save_settings(&paths, &persisted).unwrap();
        *vault.fail_read.lock().unwrap() = true;

        let loaded = load_settings_with(&paths, &vault);
        assert_eq!(loaded.settings.server_url, "https://gotify.example.test");
        assert_eq!(loaded.settings.client_token, "");
        assert!(loaded.credential_error.is_some());
    }

    #[test]
    fn clearing_the_token_removes_the_stored_credential() {
        let paths = paths();
        let vault = MemoryCredentialStore::new();
        save_settings_with(&paths, &vault, &settings()).unwrap();

        let mut cleared = settings();
        cleared.client_token.clear();
        save_settings_with(&paths, &vault, &cleared).unwrap();
        assert_eq!(vault.read().unwrap(), None);
    }

    #[test]
    fn error_redaction_removes_secrets() {
        assert_eq!(
            redact_secret("failed with token abc123", "abc123"),
            "failed with token [redacted]"
        );
        assert_eq!(redact_secret("unchanged", ""), "unchanged");
    }

    #[test]
    fn url_redaction_removes_raw_urls() {
        assert_eq!(
            super::redact_urls(
                "error sending request for url (https://example.test/gotify/stream?token=x)"
            ),
            "error sending request for url ([url])"
        );
        assert_eq!(
            super::redact_urls("ws://127.0.0.1:1234/stream?token=abc failed"),
            "[url] failed"
        );
        assert_eq!(super::redact_urls("no url here"), "no url here");
    }

    #[test]
    fn memory_vault_round_trips_credentials() {
        let vault = MemoryCredentialStore::with_secret(Some("abc"));
        assert_eq!(vault.read().unwrap().as_deref(), Some("abc"));
        vault.write("def").unwrap();
        assert_eq!(vault.read().unwrap().as_deref(), Some("def"));
        vault.delete().unwrap();
        assert_eq!(vault.read().unwrap(), None);
    }
}
