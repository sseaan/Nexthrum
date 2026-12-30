//! Cross-platform update flow used by the desktop clients.
//!
//! * Windows: checks the existing GitHub `latest.json` channel, verifies the
//!   minisign signature and signed version with the old updater public key,
//!   refuses downgrades, downloads the NSIS installer and only launches it
//!   after re-verifying the bytes.
//! * macOS: loads the embedded Sparkle framework from
//!   `Nexthrum.app/Contents/Frameworks/Sparkle.framework` at runtime (no Swift,
//!   no link-time dependency) and drives it on the main thread. When the
//!   framework is not bundled, operations fail safely instead of crashing.
//!
//! All public commands are non-blocking: work happens on a worker thread or
//! is dispatched to the main thread, and progress is published through an
//! `async_channel` of [`crate::Action`] values. No Tauri dependency is used.

use std::sync::{Arc, Mutex, MutexGuard};

use async_channel::Sender;
use chrono::{SecondsFormat, Utc};

use crate::Action;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(windows, test))]
mod manifest;
#[cfg(any(windows, test))]
mod windows;

const UPDATE_WORKER_STACK_SIZE: usize = 2 * 1024 * 1024;

/// State machine exposed to the UI through `Action::Update`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    Available(String),
    Downloading,
    Ready,
    Failed(String),
}

/// An update offered by an update check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UpdateInfo {
    pub(crate) version: String,
    pub(crate) url: String,
    pub(crate) signature: String,
}

impl UpdateInfo {
    #[cfg(target_os = "macos")]
    pub(crate) fn version_only(version: String) -> Self {
        Self {
            version,
            url: String::new(),
            signature: String::new(),
        }
    }
}

/// A downloaded (and, where applicable, verified) update payload.
#[derive(Debug, Clone)]
pub(crate) enum DownloadedUpdate {
    #[cfg(any(windows, test))]
    Windows {
        bytes: Arc<Vec<u8>>,
        version: String,
        url: String,
        signature: String,
    },
    #[cfg(target_os = "macos")]
    MacSparkle,
}

pub(crate) enum CheckOutcome {
    Finished(Result<Option<UpdateInfo>, String>),
    #[cfg(target_os = "macos")]
    Deferred,
}

pub(crate) enum DownloadOutcome {
    Finished(Result<DownloadedUpdate, String>),
    #[cfg(target_os = "macos")]
    Deferred,
}

pub(crate) enum InstallOutcome {
    Finished(Result<(), String>),
    #[cfg(target_os = "macos")]
    Deferred,
}

/// Native update operations. Implementations must not block for long: they
/// are invoked from a worker thread and either return a finished result or
/// dispatch their work asynchronously and return `Deferred`.
pub(crate) trait PlatformOps: Send + Sync {
    fn check(&self, inner: &Arc<Inner>, manual: bool) -> CheckOutcome;
    fn download(&self, inner: &Arc<Inner>, update: &UpdateInfo) -> DownloadOutcome;
    fn install(&self, inner: &Arc<Inner>, downloaded: &DownloadedUpdate) -> InstallOutcome;
    fn set_automatic(&self, enabled: bool);
}

struct RuntimeState {
    update_state: UpdateState,
    automatic: bool,
    last_check: Option<String>,
    pending: Option<UpdateInfo>,
    downloaded: Option<DownloadedUpdate>,
    check_in_progress: bool,
    download_in_progress: bool,
    install_in_progress: bool,
    quit_sent: bool,
}

impl Default for RuntimeState {
    fn default() -> Self {
        Self {
            update_state: UpdateState::Idle,
            automatic: true,
            last_check: None,
            pending: None,
            downloaded: None,
            check_in_progress: false,
            download_in_progress: false,
            install_in_progress: false,
            quit_sent: false,
        }
    }
}

/// Shared state between the [`Updater`] handle and background/native callbacks.
pub(crate) struct Inner {
    tx: Sender<Action>,
    state: Mutex<RuntimeState>,
}

impl Inner {
    fn new(tx: Sender<Action>) -> Arc<Self> {
        Arc::new(Self {
            tx,
            state: Mutex::new(RuntimeState::default()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, RuntimeState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn send_update(&self, state: &UpdateState) {
        if self.tx.try_send(Action::Update(state.clone())).is_err() {
            log::debug!("update action channel is closed; dropping update state");
        }
    }

    fn send_error(&self, message: &str) {
        if self
            .tx
            .try_send(Action::Error(message.to_string()))
            .is_err()
        {
            log::debug!("update action channel is closed; dropping update error");
        }
    }

    fn send_quit(&self) {
        if self.tx.try_send(Action::Quit).is_err() {
            log::debug!("update action channel is closed; dropping quit action");
        }
    }

    fn publish_failure(&self, message: String) {
        let state = UpdateState::Failed(message.clone());
        {
            let mut guard = self.lock();
            guard.update_state = state.clone();
        }
        self.send_update(&state);
        self.send_error(&message);
    }

    #[cfg(any(target_os = "macos", test))]
    pub(crate) fn state(&self) -> UpdateState {
        self.lock().update_state.clone()
    }

    pub(crate) fn automatic(&self) -> bool {
        self.lock().automatic
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn is_check_in_progress(&self) -> bool {
        self.lock().check_in_progress
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn pending_version(&self) -> Option<String> {
        self.lock()
            .pending
            .as_ref()
            .map(|info| info.version.clone())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn seed_last_check(&self, value: Option<String>) {
        let Some(value) = value else {
            return;
        };
        let mut guard = self.lock();
        if guard.last_check.is_none() {
            guard.last_check = Some(value);
        }
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn record_last_check(&self) {
        self.lock().last_check = Some(now_timestamp());
    }

    fn start_check(&self) -> bool {
        let mut guard = self.lock();
        if guard.check_in_progress || guard.download_in_progress || guard.install_in_progress {
            return false;
        }
        guard.check_in_progress = true;
        guard.pending = None;
        guard.downloaded = None;
        guard.update_state = UpdateState::Checking;
        let state = guard.update_state.clone();
        drop(guard);
        self.send_update(&state);
        true
    }

    pub(crate) fn finish_check_result(&self, result: Result<Option<UpdateInfo>, String>) {
        match result {
            Ok(Some(info)) => {
                let version = info.version.clone();
                let state = UpdateState::Available(version);
                {
                    let mut guard = self.lock();
                    guard.check_in_progress = false;
                    guard.pending = Some(info);
                    guard.last_check = Some(now_timestamp());
                    guard.update_state = state.clone();
                }
                self.send_update(&state);
            }
            Ok(None) => {
                let state = UpdateState::Idle;
                {
                    let mut guard = self.lock();
                    guard.check_in_progress = false;
                    guard.pending = None;
                    guard.last_check = Some(now_timestamp());
                    guard.update_state = state.clone();
                }
                self.send_update(&state);
            }
            Err(message) => {
                {
                    let mut guard = self.lock();
                    guard.check_in_progress = false;
                    guard.pending = None;
                    guard.last_check = Some(now_timestamp());
                }
                self.publish_failure(message);
            }
        }
    }

    /// Called by the macOS delegate when Sparkle found a valid update.
    #[cfg(target_os = "macos")]
    pub(crate) fn backend_check_available(&self, info: UpdateInfo) {
        let version = info.version.clone();
        let state = UpdateState::Available(version);
        {
            let mut guard = self.lock();
            guard.check_in_progress = false;
            guard.pending = Some(info);
            guard.last_check = Some(now_timestamp());
            guard.update_state = state.clone();
        }
        self.send_update(&state);
    }

    /// Called by the macOS delegate when Sparkle finished with no update.
    #[cfg(target_os = "macos")]
    pub(crate) fn backend_check_none(&self) {
        let mut guard = self.lock();
        guard.check_in_progress = false;
        guard.last_check = Some(now_timestamp());
        if matches!(guard.update_state, UpdateState::Checking) {
            guard.pending = None;
            guard.update_state = UpdateState::Idle;
            let state = guard.update_state.clone();
            drop(guard);
            self.send_update(&state);
        }
        // If an update is already on screen, keep its state and only record
        // the last check timestamp.
    }

    /// Called by the macOS delegate when Sparkle begins downloading.
    #[cfg(target_os = "macos")]
    pub(crate) fn backend_download_started(&self, version: Option<String>) {
        let state = UpdateState::Downloading;
        {
            let mut guard = self.lock();
            if guard.pending.is_none() {
                if let Some(version) = version {
                    guard.pending = Some(UpdateInfo::version_only(version));
                }
            }
            guard.download_in_progress = true;
            guard.downloaded = None;
            guard.update_state = state.clone();
        }
        self.send_update(&state);
    }

    fn begin_download(&self) -> Result<UpdateInfo, (String, bool)> {
        let mut guard = self.lock();
        if guard.check_in_progress || guard.download_in_progress || guard.install_in_progress {
            return Err(("Another update operation is still in progress".into(), true));
        }
        let Some(info) = guard.pending.clone() else {
            return Err(("No update is available to download".into(), false));
        };
        guard.download_in_progress = true;
        guard.downloaded = None;
        guard.update_state = UpdateState::Downloading;
        drop(guard);
        self.send_update(&UpdateState::Downloading);
        Ok(info)
    }

    pub(crate) fn finish_download_result(&self, result: Result<DownloadedUpdate, String>) {
        match result {
            Ok(downloaded) => {
                let state = UpdateState::Ready;
                {
                    let mut guard = self.lock();
                    guard.download_in_progress = false;
                    guard.downloaded = Some(downloaded);
                    guard.update_state = state.clone();
                }
                self.send_update(&state);
            }
            Err(message) => {
                {
                    let mut guard = self.lock();
                    guard.download_in_progress = false;
                    guard.downloaded = None;
                }
                self.publish_failure(message);
            }
        }
    }

    fn begin_install(&self) -> Result<DownloadedUpdate, (String, bool)> {
        let mut guard = self.lock();
        if guard.check_in_progress || guard.download_in_progress || guard.install_in_progress {
            return Err(("Another update operation is still in progress".into(), true));
        }
        let Some(downloaded) = guard.downloaded.clone() else {
            return Err(("No downloaded update is ready to install".into(), false));
        };
        guard.install_in_progress = true;
        Ok(downloaded)
    }

    pub(crate) fn finish_install_result(&self, result: Result<(), String>) {
        match result {
            Ok(()) => self.finish_install_started(),
            Err(message) => {
                {
                    let mut guard = self.lock();
                    guard.install_in_progress = false;
                }
                self.publish_failure(message);
            }
        }
    }

    /// Called once the installer has been launched (Windows) or Sparkle is
    /// about to install (macOS): ask the host to quit cleanly.
    pub(crate) fn finish_install_started(&self) {
        let (should_quit, state_to_publish) = {
            let mut guard = self.lock();
            guard.install_in_progress = false;
            let notify = !matches!(guard.update_state, UpdateState::Ready);
            guard.update_state = UpdateState::Ready;
            let should_quit = if guard.quit_sent {
                false
            } else {
                guard.quit_sent = true;
                true
            };
            (
                should_quit,
                if notify {
                    Some(UpdateState::Ready)
                } else {
                    None
                },
            )
        };
        if let Some(state) = state_to_publish {
            self.send_update(&state);
        }
        if should_quit {
            self.send_quit();
        }
    }

    /// Any native update error (Sparkle abort, cancelled download, ...).
    #[cfg(target_os = "macos")]
    pub(crate) fn fail_operation(&self, message: String) {
        {
            let mut guard = self.lock();
            guard.check_in_progress = false;
            guard.download_in_progress = false;
            guard.install_in_progress = false;
        }
        self.publish_failure(message);
    }

    /// Drop transient flags when Sparkle dismisses its update session.
    #[cfg(target_os = "macos")]
    pub(crate) fn backend_dismissed(&self) {
        let state = {
            let mut guard = self.lock();
            let was_downloading = guard.download_in_progress;
            guard.download_in_progress = false;
            guard.install_in_progress = false;
            if was_downloading {
                if let Some(pending) = &guard.pending {
                    guard.update_state = UpdateState::Available(pending.version.clone());
                } else {
                    guard.update_state = UpdateState::Idle;
                }
                Some(guard.update_state.clone())
            } else {
                None
            }
        };
        if let Some(state) = state {
            self.send_update(&state);
        }
    }

    fn set_automatic(&self, enabled: bool) {
        self.lock().automatic = enabled;
    }

    fn last_check(&self) -> Option<String> {
        self.lock().last_check.clone()
    }
}

fn now_timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn worker_spawn<F>(name: &str, work: F) -> std::io::Result<()>
where
    F: FnOnce() + Send + 'static,
{
    std::thread::Builder::new()
        .name(name.into())
        .stack_size(UPDATE_WORKER_STACK_SIZE)
        .spawn(work)
        .map(|_| ())
}

/// Public update controller for one application instance.
pub struct Updater {
    inner: Arc<Inner>,
    backend: Arc<dyn PlatformOps>,
}

impl Updater {
    /// Create an updater that publishes state and errors to `tx`.
    ///
    /// Creation is cheap and does not touch the network, disk, user defaults
    /// or native framework; native work starts on the first command.
    pub fn new(tx: Sender<Action>) -> Self {
        Self::with_ops(tx, default_platform_ops())
    }

    fn with_ops(tx: Sender<Action>, backend: Arc<dyn PlatformOps>) -> Self {
        Self {
            inner: Inner::new(tx),
            backend,
        }
    }

    /// Check for updates without blocking the caller.
    ///
    /// `manual` checks always run; automatic checks are skipped when disabled
    /// through [`Self::set_automatic`].
    pub fn check(&mut self, manual: bool) {
        if !manual && !self.inner.automatic() {
            log::debug!("automatic update check is disabled; skipping");
            return;
        }
        if !self.inner.start_check() {
            if manual {
                self.inner
                    .send_error("Another update operation is already in progress");
            }
            return;
        }

        let inner = self.inner.clone();
        let backend = self.backend.clone();
        let spawned = worker_spawn("nexthrum-update-check", move || {
            match backend.check(&inner, manual) {
                CheckOutcome::Finished(result) => inner.finish_check_result(result),
                #[cfg(target_os = "macos")]
                CheckOutcome::Deferred => {}
            }
        });
        if let Err(error) = spawned {
            self.inner
                .finish_check_result(Err(format!("Could not start update check: {error}")));
        }
    }

    /// Enable or disable automatic update checks. Manual checks remain allowed.
    pub fn set_automatic(&mut self, automatic: bool) {
        self.inner.set_automatic(automatic);
        self.backend.set_automatic(automatic);
    }

    /// Start downloading the update found by the last check (non-blocking).
    pub fn download(&mut self) {
        let info = match self.inner.begin_download() {
            Ok(info) => info,
            Err((message, busy)) => {
                if busy {
                    self.inner.send_error(&message);
                } else {
                    self.inner.publish_failure(message);
                }
                return;
            }
        };

        let inner = self.inner.clone();
        let backend = self.backend.clone();
        let spawned = worker_spawn("nexthrum-update-download", move || {
            match backend.download(&inner, &info) {
                DownloadOutcome::Finished(result) => inner.finish_download_result(result),
                #[cfg(target_os = "macos")]
                DownloadOutcome::Deferred => {}
            }
        });
        if let Err(error) = spawned {
            self.inner
                .finish_download_result(Err(format!("Could not start update download: {error}")));
        }
    }

    /// Install the downloaded update (re-verifies it on Windows) and request a
    /// clean quit through `Action::Quit` once the installer is launched.
    pub fn install(&mut self) {
        let downloaded = match self.inner.begin_install() {
            Ok(downloaded) => downloaded,
            Err((message, busy)) => {
                if busy {
                    self.inner.send_error(&message);
                } else {
                    self.inner.publish_failure(message);
                }
                return;
            }
        };

        let inner = self.inner.clone();
        let backend = self.backend.clone();
        let spawned = worker_spawn("nexthrum-update-install", move || {
            match backend.install(&inner, &downloaded) {
                InstallOutcome::Finished(result) => inner.finish_install_result(result),
                #[cfg(target_os = "macos")]
                InstallOutcome::Deferred => {}
            }
        });
        if let Err(error) = spawned {
            self.inner
                .finish_install_result(Err(format!("Could not start update installer: {error}")));
        }
    }

    /// Timestamp (RFC 3339, UTC) of the last completed check, if any.
    pub fn last_check(&self) -> Option<String> {
        self.inner.last_check()
    }
}

#[cfg(target_os = "macos")]
fn default_platform_ops() -> Arc<dyn PlatformOps> {
    Arc::new(macos::MacBackend::new())
}

#[cfg(windows)]
fn default_platform_ops() -> Arc<dyn PlatformOps> {
    Arc::new(windows::WindowsBackend::new())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn default_platform_ops() -> Arc<dyn PlatformOps> {
    Arc::new(UnsupportedPlatform)
}

#[cfg(not(any(windows, target_os = "macos")))]
struct UnsupportedPlatform;

#[cfg(not(any(windows, target_os = "macos")))]
impl PlatformOps for UnsupportedPlatform {
    fn check(&self, _inner: &Arc<Inner>, _manual: bool) -> CheckOutcome {
        CheckOutcome::Finished(Err("Updates are not supported on this platform".to_string()))
    }

    fn download(&self, _inner: &Arc<Inner>, _update: &UpdateInfo) -> DownloadOutcome {
        DownloadOutcome::Finished(Err("Updates are not supported on this platform".to_string()))
    }

    fn install(&self, _inner: &Arc<Inner>, _downloaded: &DownloadedUpdate) -> InstallOutcome {
        InstallOutcome::Finished(Err("Updates are not supported on this platform".to_string()))
    }

    fn set_automatic(&self, _enabled: bool) {}
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::time::{Duration, Instant};

    use async_channel::{unbounded, Receiver, TryRecvError};

    use super::*;

    struct FakeBackend {
        check_calls: Mutex<Vec<bool>>,
        automatic_calls: Mutex<Vec<bool>>,
        check_results: Mutex<VecDeque<Result<Option<UpdateInfo>, String>>>,
        download_calls: Mutex<usize>,
        download_results: Mutex<VecDeque<Result<DownloadedUpdate, String>>>,
        install_calls: Mutex<usize>,
        install_results: Mutex<VecDeque<Result<(), String>>>,
        delay: Duration,
    }

    impl FakeBackend {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                check_calls: Mutex::new(Vec::new()),
                automatic_calls: Mutex::new(Vec::new()),
                check_results: Mutex::new(VecDeque::new()),
                download_calls: Mutex::new(0),
                download_results: Mutex::new(VecDeque::new()),
                install_calls: Mutex::new(0),
                install_results: Mutex::new(VecDeque::new()),
                delay: Duration::from_millis(0),
            })
        }

        fn with_delay(mut self: Arc<Self>, delay: Duration) -> Arc<Self> {
            // This helper is only called before sharing the Arc.
            let backend = Arc::get_mut(&mut self).expect("backend is not shared yet");
            backend.delay = delay;
            self
        }

        fn push_check(&self, result: Result<Option<UpdateInfo>, String>) {
            self.check_results.lock().unwrap().push_back(result);
        }

        fn push_download(&self, result: Result<DownloadedUpdate, String>) {
            self.download_results.lock().unwrap().push_back(result);
        }

        fn push_install(&self, result: Result<(), String>) {
            self.install_results.lock().unwrap().push_back(result);
        }
    }

    impl PlatformOps for FakeBackend {
        fn check(&self, _inner: &Arc<Inner>, manual: bool) -> CheckOutcome {
            self.check_calls.lock().unwrap().push(manual);
            if !self.delay.is_zero() {
                std::thread::sleep(self.delay);
            }
            let result = self
                .check_results
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Ok(None));
            CheckOutcome::Finished(result)
        }

        fn download(&self, _inner: &Arc<Inner>, _update: &UpdateInfo) -> DownloadOutcome {
            *self.download_calls.lock().unwrap() += 1;
            let result = self
                .download_results
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| Err("no download result queued".into()));
            DownloadOutcome::Finished(result)
        }

        fn install(&self, _inner: &Arc<Inner>, _downloaded: &DownloadedUpdate) -> InstallOutcome {
            *self.install_calls.lock().unwrap() += 1;
            let result = self
                .install_results
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(Ok(()));
            InstallOutcome::Finished(result)
        }

        fn set_automatic(&self, enabled: bool) {
            self.automatic_calls.lock().unwrap().push(enabled);
        }
    }

    fn info(version: &str) -> UpdateInfo {
        UpdateInfo {
            version: version.into(),
            url: "https://example.invalid/setup.exe".into(),
            signature: "c2ln".into(),
        }
    }

    #[cfg(any(windows, test))]
    fn downloaded(version: &str) -> DownloadedUpdate {
        DownloadedUpdate::Windows {
            bytes: Arc::new(vec![b'M', b'Z', 0, 0]),
            version: version.into(),
            url: "https://example.invalid/setup.exe".into(),
            signature: "c2ln".into(),
        }
    }

    fn wait_for<F>(receiver: &Receiver<Action>, timeout: Duration, mut predicate: F) -> Vec<Action>
    where
        F: FnMut(&Action) -> bool,
    {
        let deadline = Instant::now() + timeout;
        let mut seen = Vec::new();
        loop {
            match receiver.try_recv() {
                Ok(action) => {
                    let matched = predicate(&action);
                    seen.push(action);
                    if matched {
                        return seen;
                    }
                }
                Err(TryRecvError::Empty) => {
                    if Instant::now() >= deadline {
                        panic!("timed out waiting for update action");
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(TryRecvError::Closed) => panic!("update action channel closed unexpectedly"),
            }
        }
    }

    #[test]
    fn state_variants_are_cloneable_and_comparable() {
        let states = [
            UpdateState::Idle,
            UpdateState::Checking,
            UpdateState::Available("2.0.2".into()),
            UpdateState::Downloading,
            UpdateState::Ready,
            UpdateState::Failed("boom".into()),
        ];
        for state in states {
            assert_eq!(state.clone(), state);
        }
    }

    #[test]
    fn automatic_setting_gates_automatic_but_not_manual_checks() {
        let backend = FakeBackend::new();
        backend.push_check(Ok(Some(info("2.0.2"))));
        backend.push_check(Ok(None));
        let (tx, rx) = unbounded();
        let mut updater = Updater::with_ops(tx, backend.clone());

        updater.set_automatic(false);
        assert_eq!(*backend.automatic_calls.lock().unwrap(), vec![false]);

        updater.check(false);
        std::thread::sleep(Duration::from_millis(30));
        assert!(rx.try_recv().is_err());
        assert!(backend.check_calls.lock().unwrap().is_empty());
        assert!(updater.last_check().is_none());

        updater.check(true);
        let events = wait_for(
            &rx,
            Duration::from_secs(3),
            |action| matches!(action, Action::Update(UpdateState::Available(version)) if version == "2.0.2"),
        );
        assert!(matches!(
            events.first(),
            Some(Action::Update(UpdateState::Checking))
        ));
        assert_eq!(*backend.check_calls.lock().unwrap(), vec![true]);
        let last = updater.last_check().expect("last check timestamp");
        assert!(last.contains('T'), "unexpected timestamp: {last}");

        updater.set_automatic(true);
        updater.check(false);
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Update(UpdateState::Idle))
        });
        assert_eq!(*backend.check_calls.lock().unwrap(), vec![true, false]);
        assert_eq!(*backend.automatic_calls.lock().unwrap(), vec![false, true]);
    }

    #[test]
    fn check_is_non_blocking_and_can_retry_after_error() {
        let backend = FakeBackend::new().with_delay(Duration::from_millis(200));
        backend.push_check(Err("offline".into()));
        backend.push_check(Ok(Some(info("2.0.2"))));
        let (tx, rx) = unbounded();
        let mut updater = Updater::with_ops(tx, backend.clone());

        let started = Instant::now();
        updater.check(true);
        assert!(
            started.elapsed() < Duration::from_millis(100),
            "check blocked for {:?}",
            started.elapsed()
        );
        let events = wait_for(
            &rx,
            Duration::from_secs(3),
            |action| matches!(action, Action::Error(message) if message == "offline"),
        );
        assert!(events
            .iter()
            .any(|action| matches!(action, Action::Update(UpdateState::Checking))));
        assert!(events.iter().any(|action| matches!(
            action,
            Action::Update(UpdateState::Failed(message)) if message == "offline"
        )));
        assert!(updater.last_check().is_some());

        updater.check(true);
        wait_for(
            &rx,
            Duration::from_secs(3),
            |action| matches!(action, Action::Update(UpdateState::Available(version)) if version == "2.0.2"),
        );
        assert_eq!(backend.check_calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn download_requires_available_update_and_publishes_states() {
        let backend = FakeBackend::new();
        let (tx, rx) = unbounded();
        let mut updater = Updater::with_ops(tx, backend.clone());

        updater.download();
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Error(_))
        });
        assert_eq!(*backend.download_calls.lock().unwrap(), 0);

        backend.push_check(Ok(Some(info("2.0.2"))));
        backend.push_download(Ok(downloaded("2.0.2")));
        updater.check(true);
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Update(UpdateState::Available(_)))
        });

        updater.download();
        let events = wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Update(UpdateState::Ready))
        });
        assert!(events
            .iter()
            .any(|action| matches!(action, Action::Update(UpdateState::Downloading))));
        assert_eq!(*backend.download_calls.lock().unwrap(), 1);
    }

    #[test]
    fn download_failure_can_be_retried() {
        let backend = FakeBackend::new();
        backend.push_check(Ok(Some(info("2.0.2"))));
        backend.push_download(Err("network down".into()));
        backend.push_download(Ok(downloaded("2.0.2")));
        let (tx, rx) = unbounded();
        let mut updater = Updater::with_ops(tx, backend.clone());

        updater.check(true);
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Update(UpdateState::Available(_)))
        });

        updater.download();
        let failed = wait_for(
            &rx,
            Duration::from_secs(3),
            |action| matches!(action, Action::Error(message) if message == "network down"),
        );
        assert!(failed.iter().any(|action| matches!(
            action,
            Action::Update(UpdateState::Failed(message)) if message == "network down"
        )));

        updater.download();
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Update(UpdateState::Ready))
        });
        assert_eq!(*backend.download_calls.lock().unwrap(), 2);
    }

    #[test]
    fn install_requires_download_retries_and_quits_when_launched() {
        let backend = FakeBackend::new();
        let (tx, rx) = unbounded();
        let mut updater = Updater::with_ops(tx, backend.clone());

        updater.install();
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Error(_))
        });
        assert_eq!(*backend.install_calls.lock().unwrap(), 0);

        backend.push_check(Ok(Some(info("2.0.2"))));
        backend.push_download(Ok(downloaded("2.0.2")));
        backend.push_install(Err("cannot launch installer".into()));
        backend.push_install(Ok(()));
        updater.check(true);
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Update(UpdateState::Available(_)))
        });
        updater.download();
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Update(UpdateState::Ready))
        });

        updater.install();
        let failed = wait_for(
            &rx,
            Duration::from_secs(3),
            |action| matches!(action, Action::Error(message) if message == "cannot launch installer"),
        );
        assert!(!failed.iter().any(|action| matches!(action, Action::Quit)));

        updater.install();
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Quit)
        });
        assert_eq!(*backend.install_calls.lock().unwrap(), 2);
        assert_eq!(updater.inner.state(), UpdateState::Ready);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn missing_sparkle_framework_degrades_safely() {
        let (tx, rx) = unbounded();
        let mut updater = Updater::new(tx);

        updater.check(true);
        let events = wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Error(_))
        });
        assert!(events.iter().any(|action| matches!(
            action,
            Action::Update(UpdateState::Failed(message)) if message.contains("Sparkle")
        )));
        assert!(updater.last_check().is_some());

        updater.set_automatic(false);
        updater.check(false);
        std::thread::sleep(Duration::from_millis(20));
        assert!(rx.try_recv().is_err());

        updater.download();
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Error(_))
        });
        updater.install();
        wait_for(&rx, Duration::from_secs(3), |action| {
            matches!(action, Action::Error(_))
        });
    }
}
