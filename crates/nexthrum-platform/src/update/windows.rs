//! Windows updater: `latest.json` + minisign verification, download and NSIS
//! installer launch.
//!
//! This module is compiled on Windows and in test builds on other platforms so
//! the flow can be exercised with injected transports/launchers without any
//! real network access, user data or installer execution.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::manifest::{
    parse_manifest, verify_windows_update, MAX_INSTALLER_BYTES, MAX_MANIFEST_BYTES,
    WINDOWS_MANIFEST_URL, WINDOWS_UPDATER_PUBKEY,
};
use super::{
    CheckOutcome, DownloadOutcome, DownloadedUpdate, InstallOutcome, PlatformOps, UpdateInfo,
};

/// NSIS arguments used by the old Tauri updater: passive progress, update mode
/// and restart the application after installation.
const NSIS_UPDATE_ARGS: &[&str] = &["/P", "/UPDATE", "/R"];

/// Minimal HTTP seam so tests never touch the network.
pub(crate) trait HttpTransport: Send + Sync {
    fn get(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String>;
}

struct ReqwestTransport;

impl HttpTransport for ReqwestTransport {
    fn get(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
        let client = reqwest::blocking::Client::builder()
            .user_agent(crate::version::USER_AGENT)
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|error| format!("could not create HTTP client: {error}"))?;
        let response = client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/octet-stream")
            .send()
            .map_err(|error| format!("request failed: {error}"))?;
        let status = response.status();
        if !status.is_success() {
            return Err(format!("HTTP {}", status.as_u16()));
        }
        if let Some(length) = response.content_length() {
            if length > max_bytes as u64 {
                return Err(format!("response is too large ({length} bytes)"));
            }
        }
        let mut response = response;
        let mut bytes = Vec::new();
        response
            .by_ref()
            .take(max_bytes as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("could not read response body: {error}"))?;
        if bytes.len() > max_bytes {
            return Err(format!("response exceeds {max_bytes} bytes"));
        }
        Ok(bytes)
    }
}

/// Launcher seam so install tests can assert what would be executed without
/// ever starting a process.
pub(crate) trait InstallerLauncher: Send + Sync {
    fn launch(&self, path: &Path, args: &[&str]) -> Result<(), String>;
}

struct CommandLauncher;

impl InstallerLauncher for CommandLauncher {
    fn launch(&self, path: &Path, args: &[&str]) -> Result<(), String> {
        std::process::Command::new(path)
            .args(args)
            .spawn()
            .map(|_child| ())
            .map_err(|error| format!("{error}"))
    }
}

pub(crate) struct WindowsBackend {
    endpoint: String,
    pubkey: String,
    current_version: String,
    transport: Arc<dyn HttpTransport>,
    launcher: Arc<dyn InstallerLauncher>,
    require_pe: bool,
}

impl WindowsBackend {
    pub(crate) fn new() -> Self {
        Self {
            endpoint: WINDOWS_MANIFEST_URL.to_string(),
            pubkey: WINDOWS_UPDATER_PUBKEY.to_string(),
            current_version: current_app_version(),
            transport: Arc::new(ReqwestTransport),
            launcher: Arc::new(CommandLauncher),
            require_pe: true,
        }
    }

    fn fetch_manifest(&self) -> Result<Option<UpdateInfo>, String> {
        if !self.endpoint.starts_with("https://") {
            return Err("update manifest endpoint must use HTTPS".into());
        }
        let bytes = self
            .transport
            .get(&self.endpoint, MAX_MANIFEST_BYTES)
            .map_err(|error| format!("could not fetch update manifest: {error}"))?;
        parse_manifest(&bytes, &self.current_version)
            .map_err(|error| format!("invalid update manifest: {error}"))
    }
}

impl PlatformOps for WindowsBackend {
    fn check(&self, _inner: &Arc<super::Inner>, _manual: bool) -> CheckOutcome {
        CheckOutcome::Finished(self.fetch_manifest())
    }

    fn download(&self, _inner: &Arc<super::Inner>, update: &UpdateInfo) -> DownloadOutcome {
        let result = (|| -> Result<DownloadedUpdate, String> {
            let bytes = self
                .transport
                .get(&update.url, MAX_INSTALLER_BYTES)
                .map_err(|error| format!("could not download update: {error}"))?;
            verify_windows_update(&bytes, update, &self.current_version, &self.pubkey)?;
            if self.require_pe && !bytes.starts_with(b"MZ") {
                return Err("downloaded update is not a Windows installer executable".into());
            }
            Ok(DownloadedUpdate::Windows {
                bytes: Arc::new(bytes),
                version: update.version.clone(),
                url: update.url.clone(),
                signature: update.signature.clone(),
            })
        })();
        DownloadOutcome::Finished(result)
    }

    fn install(&self, _inner: &Arc<super::Inner>, downloaded: &DownloadedUpdate) -> InstallOutcome {
        match downloaded {
            DownloadedUpdate::Windows {
                bytes,
                version,
                url,
                signature,
            } => {
                let update = UpdateInfo {
                    version: version.clone(),
                    url: url.clone(),
                    signature: signature.clone(),
                };
                let result = (|| -> Result<(), String> {
                    // Write to a unique temp path, then verify the exact file on
                    // disk that will be launched so a swap cannot bypass the
                    // signature/version check.
                    let path = write_installer_temp(bytes, version)?;
                    let verified = verify_installer_file(
                        &path,
                        &update,
                        &self.current_version,
                        &self.pubkey,
                        self.require_pe,
                    );
                    if let Err(error) = verified {
                        let _ = std::fs::remove_file(&path);
                        return Err(error);
                    }
                    if let Err(error) = self.launcher.launch(&path, NSIS_UPDATE_ARGS) {
                        let _ = std::fs::remove_file(&path);
                        return Err(format!("could not launch update installer: {error}"));
                    }
                    Ok(())
                })();
                InstallOutcome::Finished(result)
            }
            #[cfg(target_os = "macos")]
            DownloadedUpdate::MacSparkle => {
                InstallOutcome::Finished(Err("unsupported update payload for Windows".into()))
            }
        }
    }

    fn set_automatic(&self, _enabled: bool) {}
}

fn verify_installer_file(
    path: &Path,
    update: &UpdateInfo,
    current_version: &str,
    pubkey: &str,
    require_pe: bool,
) -> Result<(), String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("could not read installer file for verification: {error}"))?;
    verify_windows_update(&bytes, update, current_version, pubkey)?;
    if require_pe && !bytes.starts_with(b"MZ") {
        return Err("downloaded update is not a Windows installer executable".into());
    }
    Ok(())
}

fn write_installer_temp(bytes: &[u8], version: &str) -> Result<PathBuf, String> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let directory = std::env::temp_dir().join("Nexthrum");
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("could not create temp directory: {error}"))?;
    let safe_version: String = version
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    for _ in 0..8 {
        let sequence = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!(
            "Nexthrum-update-{safe_version}-{}-{sequence}-{nonce}.exe",
            std::process::id()
        ));
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("could not create installer file: {error}")),
        };
        if let Err(error) = file.write_all(bytes).and_then(|_| file.flush()) {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(format!("could not write installer file: {error}"));
        }
        return Ok(path);
    }
    Err("could not allocate a unique installer file name".into())
}

fn current_app_version() -> String {
    crate::version::resolve_app_version(exe_file_version(), crate::version::APP_VERSION)
}

#[cfg(windows)]
#[repr(C)]
struct VsFixedFileInfo {
    signature: u32,
    struct_version: u32,
    file_version_ms: u32,
    file_version_ls: u32,
    product_version_ms: u32,
    product_version_ls: u32,
    file_flags_mask: u32,
    file_flags: u32,
    file_os: u32,
    file_type: u32,
    file_subtype: u32,
    file_date_ms: u32,
    file_date_ls: u32,
}

#[cfg(windows)]
#[link(name = "version")]
extern "system" {
    fn GetFileVersionInfoSizeW(filename: *const u16, handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(
        filename: *const u16,
        handle: u32,
        length: u32,
        data: *mut std::ffi::c_void,
    ) -> i32;
    fn VerQueryValueW(
        block: *const std::ffi::c_void,
        sub_block: *const u16,
        buffer: *mut *mut std::ffi::c_void,
        length: *mut u32,
    ) -> i32;
}

#[cfg(windows)]
fn exe_file_version() -> Option<String> {
    use std::os::windows::ffi::OsStrExt;

    let executable = std::env::current_exe().ok()?;
    let wide_path: Vec<u16> = executable
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let sub_block: Vec<u16> = "\\".encode_utf16().chain(std::iter::once(0)).collect();

    // SAFETY: all buffers are valid for the duration of the calls and their
    // lengths are passed to the Windows version APIs.
    unsafe {
        let mut handle = 0u32;
        let length = GetFileVersionInfoSizeW(wide_path.as_ptr(), &mut handle);
        if length == 0 {
            return None;
        }
        let mut buffer = vec![0u8; length as usize];
        if GetFileVersionInfoW(
            wide_path.as_ptr(),
            0,
            length,
            buffer.as_mut_ptr().cast::<std::ffi::c_void>(),
        ) == 0
        {
            return None;
        }
        let mut info: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut info_length = 0u32;
        if VerQueryValueW(
            buffer.as_ptr().cast::<std::ffi::c_void>(),
            sub_block.as_ptr(),
            &mut info,
            &mut info_length,
        ) == 0
            || info.is_null()
            || (info_length as usize) < std::mem::size_of::<VsFixedFileInfo>()
        {
            return None;
        }
        let fixed = std::ptr::read_unaligned(info.cast::<VsFixedFileInfo>());
        if fixed.signature != 0xFEEF_04BD {
            return None;
        }
        let major = fixed.file_version_ms >> 16;
        let minor = fixed.file_version_ms & 0xFFFF;
        let patch = fixed.file_version_ls >> 16;
        if major == 0 && minor == 0 && patch == 0 {
            return None;
        }
        Some(format!("{major}.{minor}.{patch}"))
    }
}

#[cfg(not(windows))]
fn exe_file_version() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::AtomicBool;
    use std::sync::Mutex;

    use async_channel::{unbounded, Receiver};

    use super::*;
    use crate::update::manifest::test_vectors::{encode, PUBLIC_KEY, SIGNATURE_VERSIONED};
    use crate::update::{UpdateState, Updater};
    use crate::Action;

    struct FakeTransport {
        responses: Mutex<HashMap<String, Vec<u8>>>,
        requests: Mutex<Vec<String>>,
    }

    impl FakeTransport {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                responses: Mutex::new(HashMap::new()),
                requests: Mutex::new(Vec::new()),
            })
        }

        fn serve(&self, url: &str, body: impl Into<Vec<u8>>) {
            self.responses
                .lock()
                .unwrap()
                .insert(url.to_string(), body.into());
        }
    }

    impl HttpTransport for FakeTransport {
        fn get(&self, url: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
            self.requests.lock().unwrap().push(url.to_string());
            let guard = self.responses.lock().unwrap();
            let body = guard
                .get(url)
                .ok_or_else(|| format!("no fake response for {url}"))?;
            if body.len() > max_bytes {
                return Err("too large".into());
            }
            Ok(body.clone())
        }
    }

    type LaunchRecord = (PathBuf, Vec<String>, Vec<u8>);

    struct FakeLauncher {
        fail: AtomicBool,
        attempts: Mutex<Vec<PathBuf>>,
        launches: Mutex<Vec<LaunchRecord>>,
    }

    impl FakeLauncher {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                fail: AtomicBool::new(false),
                attempts: Mutex::new(Vec::new()),
                launches: Mutex::new(Vec::new()),
            })
        }
    }

    impl InstallerLauncher for FakeLauncher {
        fn launch(&self, path: &Path, args: &[&str]) -> Result<(), String> {
            self.attempts.lock().unwrap().push(path.to_path_buf());
            if self.fail.load(Ordering::SeqCst) {
                return Err("simulated launch failure".into());
            }
            let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
            self.launches.lock().unwrap().push((
                path.to_path_buf(),
                args.iter().map(|arg| (*arg).to_string()).collect(),
                bytes,
            ));
            Ok(())
        }
    }

    fn manifest(version: &str, url: &str, signature: &str) -> String {
        format!(
            r#"{{
                "version": "{version}",
                "platforms": {{
                    "windows-x86_64-nsis": {{
                        "url": "{url}",
                        "signature": "{signature}"
                    }}
                }}
            }}"#
        )
    }

    struct Harness {
        updater: Updater,
        rx: Receiver<Action>,
        transport: Arc<FakeTransport>,
        launcher: Arc<FakeLauncher>,
    }

    fn harness(current_version: &str, require_pe: bool, pubkey: &str) -> Harness {
        let transport = FakeTransport::new();
        let launcher = FakeLauncher::new();
        let backend = Arc::new(WindowsBackend {
            endpoint: "https://example.invalid/latest.json".into(),
            pubkey: pubkey.into(),
            current_version: current_version.into(),
            transport: transport.clone(),
            launcher: launcher.clone(),
            require_pe,
        });
        let (tx, rx) = unbounded();
        Harness {
            updater: Updater::with_ops(tx, backend),
            rx,
            transport,
            launcher,
        }
    }

    fn wait_for<F>(rx: &Receiver<Action>, mut predicate: F) -> Vec<Action>
    where
        F: FnMut(&Action) -> bool,
    {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let mut seen = Vec::new();
        loop {
            match rx.try_recv() {
                Ok(action) => {
                    let matched = predicate(&action);
                    seen.push(action);
                    if matched {
                        return seen;
                    }
                }
                Err(async_channel::TryRecvError::Empty) => {
                    if std::time::Instant::now() >= deadline {
                        panic!("timed out waiting for Windows update action");
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(async_channel::TryRecvError::Closed) => panic!("channel closed"),
            }
        }
    }

    fn cleanup(launcher: &FakeLauncher) {
        for path in launcher.attempts.lock().unwrap().iter() {
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn full_flow_verifies_version_and_launches_nsis_with_quit() {
        let mut h = harness("1.0.0", false, &encode(PUBLIC_KEY));
        let signature = encode(SIGNATURE_VERSIONED);
        h.transport.serve(
            "https://example.invalid/latest.json",
            manifest("2.0.0", "https://example.invalid/setup.exe", &signature),
        );
        h.transport
            .serve("https://example.invalid/setup.exe", b"test".to_vec());

        h.updater.check(true);
        wait_for(
            &h.rx,
            |action| matches!(action, Action::Update(UpdateState::Available(version)) if version == "2.0.0"),
        );
        assert!(h.updater.last_check().is_some());

        h.updater.download();
        wait_for(&h.rx, |action| {
            matches!(action, Action::Update(UpdateState::Ready))
        });

        h.updater.install();
        wait_for(&h.rx, |action| matches!(action, Action::Quit));
        let launches = h.launcher.launches.lock().unwrap();
        assert_eq!(launches.len(), 1);
        assert_eq!(launches[0].1, ["/P", "/UPDATE", "/R"]);
        assert_eq!(launches[0].2, b"test");
        assert_eq!(
            launches[0].0.extension().and_then(|e| e.to_str()),
            Some("exe")
        );
        drop(launches);
        cleanup(&h.launcher);
    }

    #[test]
    fn tampered_or_mismatched_payload_is_never_launched() {
        // Tampered downloaded bytes: signature over "test", artifact "tampered".
        let mut h = harness("1.0.0", false, &encode(PUBLIC_KEY));
        let signature = encode(SIGNATURE_VERSIONED);
        h.transport.serve(
            "https://example.invalid/latest.json",
            manifest("2.0.0", "https://example.invalid/setup.exe", &signature),
        );
        h.transport
            .serve("https://example.invalid/setup.exe", b"tampered".to_vec());
        h.updater.check(true);
        wait_for(&h.rx, |action| {
            matches!(action, Action::Update(UpdateState::Available(_)))
        });
        h.updater.download();
        let events = wait_for(&h.rx, |action| matches!(action, Action::Error(_)));
        assert!(events
            .iter()
            .any(|action| matches!(action, Action::Update(UpdateState::Failed(_)))));
        h.updater.install();
        wait_for(&h.rx, |action| matches!(action, Action::Error(_)));
        assert!(h.launcher.launches.lock().unwrap().is_empty());
        cleanup(&h.launcher);

        // Manifest advertises 3.0.0 but the signature is bound to version 2.0.0.
        let mut h = harness("1.0.0", false, &encode(PUBLIC_KEY));
        h.transport.serve(
            "https://example.invalid/latest.json",
            manifest("3.0.0", "https://example.invalid/setup.exe", &signature),
        );
        h.transport
            .serve("https://example.invalid/setup.exe", b"test".to_vec());
        h.updater.check(true);
        wait_for(
            &h.rx,
            |action| matches!(action, Action::Update(UpdateState::Available(version)) if version == "3.0.0"),
        );
        h.updater.download();
        let events = wait_for(&h.rx, |action| matches!(action, Action::Error(_)));
        let message = events
            .iter()
            .find_map(|action| match action {
                Action::Error(message) => Some(message.clone()),
                _ => None,
            })
            .unwrap();
        assert!(message.contains("signature"), "{message}");
        assert!(h.launcher.attempts.lock().unwrap().is_empty());
    }

    #[test]
    fn downgrade_is_not_offered_and_cannot_be_downloaded() {
        let mut h = harness("2.0.1", false, &encode(PUBLIC_KEY));
        let signature = encode(SIGNATURE_VERSIONED);
        h.transport.serve(
            "https://example.invalid/latest.json",
            manifest("0.9.0", "https://example.invalid/setup.exe", &signature),
        );
        h.updater.check(true);
        wait_for(&h.rx, |action| {
            matches!(action, Action::Update(UpdateState::Idle))
        });
        assert!(h.updater.last_check().is_some());

        h.updater.download();
        wait_for(&h.rx, |action| matches!(action, Action::Error(_)));
        h.updater.install();
        wait_for(&h.rx, |action| matches!(action, Action::Error(_)));
        assert!(h.launcher.attempts.lock().unwrap().is_empty());
    }

    #[test]
    fn signed_non_pe_payload_is_rejected_when_pe_required() {
        let mut h = harness("1.0.0", true, &encode(PUBLIC_KEY));
        let signature = encode(SIGNATURE_VERSIONED);
        h.transport.serve(
            "https://example.invalid/latest.json",
            manifest("2.0.0", "https://example.invalid/setup.exe", &signature),
        );
        h.transport
            .serve("https://example.invalid/setup.exe", b"test".to_vec());
        h.updater.check(true);
        wait_for(&h.rx, |action| {
            matches!(action, Action::Update(UpdateState::Available(_)))
        });
        h.updater.download();
        let events = wait_for(&h.rx, |action| matches!(action, Action::Error(_)));
        let message = events
            .iter()
            .find_map(|action| match action {
                Action::Error(message) => Some(message.clone()),
                _ => None,
            })
            .unwrap();
        assert!(message.contains("Windows installer"), "{message}");
        assert!(h.launcher.attempts.lock().unwrap().is_empty());
    }

    #[test]
    fn launch_failure_reports_error_and_allows_retry() {
        let mut h = harness("1.0.0", false, &encode(PUBLIC_KEY));
        let signature = encode(SIGNATURE_VERSIONED);
        h.transport.serve(
            "https://example.invalid/latest.json",
            manifest("2.0.0", "https://example.invalid/setup.exe", &signature),
        );
        h.transport
            .serve("https://example.invalid/setup.exe", b"test".to_vec());
        h.updater.check(true);
        wait_for(&h.rx, |action| {
            matches!(action, Action::Update(UpdateState::Available(_)))
        });
        h.updater.download();
        wait_for(&h.rx, |action| {
            matches!(action, Action::Update(UpdateState::Ready))
        });

        h.launcher.fail.store(true, Ordering::SeqCst);
        h.updater.install();
        let failed = wait_for(&h.rx, |action| matches!(action, Action::Error(_)));
        assert!(failed.iter().all(|action| !matches!(action, Action::Quit)));
        let failed_path = h.launcher.attempts.lock().unwrap()[0].clone();
        assert!(
            !failed_path.exists(),
            "failed installer temp file must be removed"
        );

        h.launcher.fail.store(false, Ordering::SeqCst);
        h.updater.install();
        wait_for(&h.rx, |action| matches!(action, Action::Quit));
        assert_eq!(h.launcher.attempts.lock().unwrap().len(), 2);
        assert_eq!(h.launcher.launches.lock().unwrap().len(), 1);
        cleanup(&h.launcher);
    }

    #[test]
    fn installer_file_is_reverified_on_disk_before_launch() {
        let update = UpdateInfo {
            version: "2.0.0".into(),
            url: "https://example.invalid/setup.exe".into(),
            signature: encode(SIGNATURE_VERSIONED),
        };
        let path = std::env::temp_dir().join(format!(
            "nexthrum-update-verify-test-{}.exe",
            std::process::id()
        ));
        std::fs::write(&path, b"tampered").unwrap();
        let result = verify_installer_file(&path, &update, "1.0.0", &encode(PUBLIC_KEY), false);
        let _ = std::fs::remove_file(&path);
        assert!(result.is_err());

        std::fs::write(&path, b"test").unwrap();
        let result = verify_installer_file(&path, &update, "1.0.0", &encode(PUBLIC_KEY), false);
        let _ = std::fs::remove_file(&path);
        result.unwrap();
    }

    #[test]
    fn check_fetch_failure_can_be_retried() {
        let mut h = harness("1.0.0", false, &encode(PUBLIC_KEY));
        h.updater.check(true);
        let failed = wait_for(&h.rx, |action| matches!(action, Action::Error(_)));
        assert!(failed
            .iter()
            .any(|action| matches!(action, Action::Update(UpdateState::Failed(_)))));
        assert!(h.updater.last_check().is_some());

        let signature = encode(SIGNATURE_VERSIONED);
        h.transport.serve(
            "https://example.invalid/latest.json",
            manifest("2.0.0", "https://example.invalid/setup.exe", &signature),
        );
        h.updater.check(true);
        wait_for(
            &h.rx,
            |action| matches!(action, Action::Update(UpdateState::Available(version)) if version == "2.0.0"),
        );
    }

    #[test]
    fn old_public_key_does_not_accept_untrusted_signature() {
        let mut h = harness("1.0.0", false, WINDOWS_UPDATER_PUBKEY);
        let signature = encode(SIGNATURE_VERSIONED);
        h.transport.serve(
            "https://example.invalid/latest.json",
            manifest("2.0.0", "https://example.invalid/setup.exe", &signature),
        );
        h.transport
            .serve("https://example.invalid/setup.exe", b"test".to_vec());
        h.updater.check(true);
        wait_for(&h.rx, |action| {
            matches!(action, Action::Update(UpdateState::Available(_)))
        });
        h.updater.download();
        wait_for(&h.rx, |action| matches!(action, Action::Error(_)));
        assert!(h.launcher.attempts.lock().unwrap().is_empty());
    }

    #[test]
    fn production_backend_uses_the_old_channel_and_public_key() {
        let backend = WindowsBackend::new();
        assert_eq!(backend.endpoint, WINDOWS_MANIFEST_URL);
        assert_eq!(backend.pubkey, WINDOWS_UPDATER_PUBKEY);
        assert!(backend.require_pe);
        assert_eq!(backend.current_version, crate::version::APP_VERSION);
        assert_ne!(backend.current_version, env!("CARGO_PKG_VERSION"));
    }
}
