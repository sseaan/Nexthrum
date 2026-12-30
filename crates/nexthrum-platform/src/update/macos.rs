//! macOS updater backed by the embedded Sparkle framework.
//!
//! Sparkle is loaded at runtime from
//! `Nexthrum.app/Contents/Frameworks/Sparkle.framework` with `dlopen` and driven
//! through the Objective-C runtime. No Swift code and no link-time Sparkle
//! dependency are required. All Sparkle calls and delegate callbacks run on the
//! main thread (commands dispatch asynchronously to the main queue).
//!
//! The existing `Info.plist` keys (`SUFeedURL`, `SUPublicEDKey`,
//! `SUEnableAutomaticChecks`, ...) stay in charge of the feed URL and EdDSA
//! verification; `apps/macos/Vendor/Sparkle.framework` is the source copied into
//! the application bundle by the packaging step. If the framework is missing,
//! operations fail safely with an actionable error instead of crashing.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use chrono::{DateTime, SecondsFormat, Utc};

use super::{
    CheckOutcome, DownloadOutcome, DownloadedUpdate, Inner, InstallOutcome, PlatformOps,
    UpdateInfo, UpdateState,
};

type ObjcObject = *mut c_void;

const SPARKLE_NO_UPDATE_ERROR: isize = 1001;
const RTLD_NOW: c_int = 2;
const RTLD_LOCAL: c_int = 4;

#[link(name = "dl")]
extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlerror() -> *const c_char;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

#[link(name = "objc")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> ObjcObject;
    fn objc_getProtocol(name: *const c_char) -> *mut c_void;
    fn sel_registerName(name: *const c_char) -> *mut c_void;
    fn objc_msgSend();
    fn objc_allocateClassPair(
        superclass: ObjcObject,
        name: *const c_char,
        extra_bytes: usize,
    ) -> ObjcObject;
    fn objc_registerClassPair(class: ObjcObject);
    fn class_addMethod(
        class: ObjcObject,
        selector: *mut c_void,
        implementation: *const c_void,
        types: *const c_char,
    ) -> i8;
    fn class_addProtocol(class: ObjcObject, protocol: *mut c_void) -> i8;
}

// `RTLD_DEFAULT` on Darwin.
const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;

type DispatchAsyncF = unsafe extern "C" fn(
    queue: *mut c_void,
    context: *mut c_void,
    work: unsafe extern "C" fn(*mut c_void),
);

pub(crate) struct MacBackend {
    runtime: Arc<Mutex<Option<SparkleRuntime>>>,
    automatic: Arc<AtomicBool>,
}

impl MacBackend {
    pub(crate) fn new() -> Self {
        Self {
            runtime: Arc::new(Mutex::new(None)),
            automatic: Arc::new(AtomicBool::new(true)),
        }
    }
}

impl PlatformOps for MacBackend {
    fn check(&self, inner: &Arc<Inner>, manual: bool) -> CheckOutcome {
        // Check for the bundled framework before touching the main queue. This
        // keeps the missing-framework path synchronous, cheap and safe to test.
        let runtime_present = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some();
        if !runtime_present {
            let executable = match std::env::current_exe() {
                Ok(executable) => executable,
                Err(error) => {
                    return CheckOutcome::Finished(Err(format!(
                        "could not locate the application executable: {error}"
                    )))
                }
            };
            if let Err(error) = sparkle_binary_for_executable(&executable) {
                return CheckOutcome::Finished(Err(error));
            }
        }

        let inner = inner.clone();
        let runtime_slot = self.runtime.clone();
        let automatic = self.automatic.clone();
        run_on_main(move || {
            let updater =
                match ensure_runtime(&runtime_slot, &inner, automatic.load(Ordering::SeqCst)) {
                    Ok(updater) => updater,
                    Err(error) => {
                        inner.finish_check_result(Err(error));
                        return;
                    }
                };
            unsafe {
                if manual {
                    if send_bool(updater, selector("canCheckForUpdates")) == 0 {
                        inner.finish_check_result(Err(
                            "An update check is already in progress".to_string()
                        ));
                        return;
                    }
                    send_void(updater, selector("checkForUpdates"));
                } else {
                    send_void(updater, selector("checkForUpdatesInBackground"));
                }
            }
        });
        CheckOutcome::Deferred
    }

    fn download(&self, inner: &Arc<Inner>, _update: &UpdateInfo) -> DownloadOutcome {
        if self.current_updater().is_none() {
            return DownloadOutcome::Finished(Err(
                "Sparkle framework is not available for this update".to_string(),
            ));
        }
        let inner = inner.clone();
        let runtime_slot = self.runtime.clone();
        run_on_main(move || {
            if let Some(updater) = current_updater_from(&runtime_slot) {
                // Sparkle's standard user driver presents the update and starts
                // the verified download once the user chooses to install it.
                unsafe {
                    send_void(updater, selector("checkForUpdates"));
                }
            } else {
                inner.finish_download_result(Err(
                    "Sparkle framework is not available for this update".to_string(),
                ));
            }
        });
        DownloadOutcome::Deferred
    }

    fn install(&self, inner: &Arc<Inner>, downloaded: &DownloadedUpdate) -> InstallOutcome {
        if !matches!(downloaded, DownloadedUpdate::MacSparkle) {
            return InstallOutcome::Finished(Err(
                "Unsupported update payload for macOS".to_string()
            ));
        }
        if self.current_updater().is_none() {
            return InstallOutcome::Finished(Err(
                "Sparkle framework is not available for this update".to_string(),
            ));
        }
        let inner = inner.clone();
        let runtime_slot = self.runtime.clone();
        run_on_main(move || {
            if let Some(updater) = current_updater_from(&runtime_slot) {
                // Bring Sparkle's "ready to install" prompt to the foreground;
                // `willInstallUpdate` will send `Action::Quit` when it begins.
                unsafe {
                    send_void(updater, selector("checkForUpdates"));
                }
            } else {
                inner.finish_install_result(Err(
                    "Sparkle framework is not available for this update".to_string(),
                ));
            }
        });
        InstallOutcome::Deferred
    }

    fn set_automatic(&self, enabled: bool) {
        self.automatic.store(enabled, Ordering::SeqCst);
        if self.current_updater().is_some() {
            let runtime_slot = self.runtime.clone();
            run_on_main(move || {
                if let Some(updater) = current_updater_from(&runtime_slot) {
                    unsafe {
                        send_void_bool(
                            updater,
                            selector("setAutomaticallyChecksForUpdates:"),
                            if enabled { 1 } else { 0 },
                        );
                    }
                }
            });
        }
    }
}

impl MacBackend {
    fn current_updater(&self) -> Option<ObjcObject> {
        self.runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map(|runtime| runtime.updater)
    }
}

struct SparkleRuntime {
    _handle: *mut c_void,
    _controller: ObjcObject,
    _delegate: ObjcObject,
    updater: ObjcObject,
}

// All Objective-C calls are marshalled to the main thread; the struct itself
// only stores raw pointers that are read under a mutex.
unsafe impl Send for SparkleRuntime {}

fn ensure_runtime(
    slot: &Arc<Mutex<Option<SparkleRuntime>>>,
    inner: &Arc<Inner>,
    automatic: bool,
) -> Result<ObjcObject, String> {
    let mut guard = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(runtime) = guard.as_ref() {
        return Ok(runtime.updater);
    }
    let runtime = initialize_runtime(inner, automatic)?;
    let updater = runtime.updater;
    *guard = Some(runtime);
    Ok(updater)
}

fn current_updater_from(slot: &Arc<Mutex<Option<SparkleRuntime>>>) -> Option<ObjcObject> {
    let guard = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.as_ref().map(|runtime| runtime.updater)
}

fn initialize_runtime(inner: &Arc<Inner>, automatic: bool) -> Result<SparkleRuntime, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("could not locate the application executable: {error}"))?;
    let binary = sparkle_binary_for_executable(&executable)?;
    let binary_c = CString::new(binary.to_string_lossy().as_bytes())
        .map_err(|_| "Sparkle framework path contains a NUL byte".to_string())?;

    // SAFETY: `binary_c` is a valid NUL-terminated path for the duration of the
    // call. The returned handle is intentionally kept alive for the lifetime of
    // the process (stored in `SparkleRuntime`).
    let handle = unsafe { dlopen(binary_c.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
    if handle.is_null() {
        let detail = unsafe {
            let error = dlerror();
            if error.is_null() {
                "unknown load error".to_string()
            } else {
                CStr::from_ptr(error).to_string_lossy().into_owned()
            }
        };
        return Err(format!(
            "could not load Sparkle framework from {}: {detail}",
            binary.display()
        ));
    }

    // SAFETY: all Objective-C objects are only used on the main thread and kept
    // alive for the lifetime of the runtime struct.
    unsafe {
        let controller_class = objc_getClass(c"SPUStandardUpdaterController".as_ptr());
        if controller_class.is_null() {
            return Err("Sparkle framework does not export SPUStandardUpdaterController".into());
        }
        let delegate_class = create_delegate_class()?;
        let delegate_alloc = send_ptr(delegate_class, selector("alloc"));
        if delegate_alloc.is_null() {
            return Err("could not allocate Sparkle delegate".into());
        }
        let delegate = send_ptr(delegate_alloc, selector("init"));
        if delegate.is_null() {
            return Err("could not initialize Sparkle delegate".into());
        }
        register_delegate_context(delegate, inner);

        let controller_alloc = send_ptr(controller_class, selector("alloc"));
        if controller_alloc.is_null() {
            return Err("could not allocate Sparkle updater controller".into());
        }
        // Start with the updater stopped so the persisted automatic-checks
        // preference is applied before the updater starts.
        let controller = send_ptr_bool3(
            controller_alloc,
            selector("initWithStartingUpdater:updaterDelegate:userDriverDelegate:"),
            0,
            delegate,
            std::ptr::null_mut(),
        );
        if controller.is_null() {
            return Err("could not initialize Sparkle updater controller".into());
        }
        let updater = send_ptr(controller, selector("updater"));
        if updater.is_null() {
            return Err("Sparkle updater controller has no updater".into());
        }
        send_void_bool(
            updater,
            selector("setAutomaticallyChecksForUpdates:"),
            if automatic { 1 } else { 0 },
        );
        send_void(controller, selector("startUpdater"));

        let last_date = send_ptr(updater, selector("lastUpdateCheckDate"));
        if !last_date.is_null() {
            let seconds = send_f64(last_date, selector("timeIntervalSince1970"));
            if seconds.is_finite() {
                if let Some(timestamp) = DateTime::<Utc>::from_timestamp(seconds as i64, 0) {
                    inner.seed_last_check(Some(
                        timestamp.to_rfc3339_opts(SecondsFormat::Secs, true),
                    ));
                }
            }
        }

        Ok(SparkleRuntime {
            _handle: handle,
            _controller: controller,
            _delegate: delegate,
            updater,
        })
    }
}

fn sparkle_binary_for_executable(executable: &Path) -> Result<PathBuf, String> {
    sparkle_framework_binary(executable).ok_or_else(|| {
        format!(
            "Sparkle framework is not bundled (expected Contents/Frameworks/Sparkle.framework next to {})",
            executable.display()
        )
    })
}

fn sparkle_framework_binary(executable: &Path) -> Option<PathBuf> {
    // `.../Nexthrum.app/Contents/MacOS/Nexthrum`
    let macos_dir = executable.parent()?;
    if macos_dir.file_name()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()? != "Contents" {
        return None;
    }
    let framework = contents_dir.join("Frameworks").join("Sparkle.framework");
    let candidates = [
        framework.join("Sparkle"),
        framework.join("Versions").join("Current").join("Sparkle"),
        framework.join("Versions").join("B").join("Sparkle"),
    ];
    candidates.into_iter().find(|candidate| candidate.is_file())
}

fn is_main_thread() -> bool {
    // SAFETY: `NSThread` is an Objective-C class from Foundation.
    unsafe {
        let thread_class = objc_getClass(c"NSThread".as_ptr());
        if thread_class.is_null() {
            return false;
        }
        send_bool(thread_class, selector("isMainThread")) != 0
    }
}

fn dispatch_symbols() -> Option<(*mut c_void, DispatchAsyncF)> {
    // `dispatch_get_main_queue` is an inline helper in the SDK, so resolve the
    // real exported main-queue object (`_dispatch_main_q`) plus
    // `dispatch_async_f` through `dlsym`. No link-time dispatch dependency.
    unsafe {
        let main_queue = dlsym(RTLD_DEFAULT, c"_dispatch_main_q".as_ptr());
        let async_f = dlsym(RTLD_DEFAULT, c"dispatch_async_f".as_ptr());
        if main_queue.is_null() || async_f.is_null() {
            return None;
        }
        let async_f: DispatchAsyncF = std::mem::transmute(async_f);
        Some((main_queue, async_f))
    }
}

fn run_on_main<F>(work: F)
where
    F: FnOnce() + Send + 'static,
{
    if is_main_thread() {
        work();
        return;
    }
    let Some((main_queue, dispatch_async)) = dispatch_symbols() else {
        log::error!("libdispatch is unavailable; running Sparkle work on the caller thread");
        work();
        return;
    };
    unsafe extern "C" fn trampoline<F>(context: *mut c_void)
    where
        F: FnOnce() + Send + 'static,
    {
        // SAFETY: `context` was created by `Box::into_raw` for this `F`.
        let work = *Box::from_raw(context.cast::<F>());
        work();
    }
    let context = Box::into_raw(Box::new(work)).cast::<c_void>();
    // SAFETY: the main queue invokes `trampoline::<F>` exactly once and takes
    // ownership of the boxed closure.
    unsafe {
        dispatch_async(main_queue, context, trampoline::<F>);
    }
}

fn selector(name: &str) -> *mut c_void {
    let name = CString::new(name).expect("Objective-C selector must not contain NUL");
    unsafe { sel_registerName(name.as_ptr()) }
}

unsafe fn send_fn<F>() -> F {
    let symbol: unsafe extern "C" fn() = objc_msgSend;
    debug_assert_eq!(
        std::mem::size_of::<F>(),
        std::mem::size_of::<unsafe extern "C" fn()>()
    );
    std::mem::transmute_copy(&symbol)
}

unsafe fn send_ptr(object: ObjcObject, selector: *mut c_void) -> ObjcObject {
    let function: unsafe extern "C" fn(ObjcObject, *mut c_void) -> ObjcObject = send_fn();
    function(object, selector)
}

unsafe fn send_ptr_bool3(
    object: ObjcObject,
    selector: *mut c_void,
    flag: i8,
    first: ObjcObject,
    second: ObjcObject,
) -> ObjcObject {
    let function: unsafe extern "C" fn(
        ObjcObject,
        *mut c_void,
        i8,
        ObjcObject,
        ObjcObject,
    ) -> ObjcObject = send_fn();
    function(object, selector, flag, first, second)
}

unsafe fn send_void(object: ObjcObject, selector: *mut c_void) {
    let function: unsafe extern "C" fn(ObjcObject, *mut c_void) = send_fn();
    function(object, selector);
}

unsafe fn send_void_bool(object: ObjcObject, selector: *mut c_void, flag: i8) {
    let function: unsafe extern "C" fn(ObjcObject, *mut c_void, i8) = send_fn();
    function(object, selector, flag);
}

unsafe fn send_bool(object: ObjcObject, selector: *mut c_void) -> i8 {
    let function: unsafe extern "C" fn(ObjcObject, *mut c_void) -> i8 = send_fn();
    function(object, selector)
}

unsafe fn send_f64(object: ObjcObject, selector: *mut c_void) -> f64 {
    let function: unsafe extern "C" fn(ObjcObject, *mut c_void) -> f64 = send_fn();
    function(object, selector)
}

unsafe fn send_isize(object: ObjcObject, selector: *mut c_void) -> isize {
    let function: unsafe extern "C" fn(ObjcObject, *mut c_void) -> isize = send_fn();
    function(object, selector)
}

unsafe fn nsstring_to_string(string: ObjcObject) -> Option<String> {
    if string.is_null() {
        return None;
    }
    let utf8 = send_ptr(string, selector("UTF8String"));
    if utf8.is_null() {
        return None;
    }
    Some(
        CStr::from_ptr(utf8.cast::<c_char>())
            .to_string_lossy()
            .into_owned(),
    )
}

unsafe fn item_version(item: ObjcObject) -> Option<String> {
    if item.is_null() {
        return None;
    }
    let display = send_ptr(item, selector("displayVersionString"));
    nsstring_to_string(display)
        .or_else(|| nsstring_to_string(send_ptr(item, selector("versionString"))))
}

unsafe fn error_description(error: ObjcObject) -> String {
    if error.is_null() {
        return "unknown Sparkle error".to_string();
    }
    nsstring_to_string(send_ptr(error, selector("localizedDescription")))
        .or_else(|| nsstring_to_string(send_ptr(error, selector("description"))))
        .unwrap_or_else(|| "unknown Sparkle error".to_string())
}

unsafe fn error_code(error: ObjcObject) -> isize {
    if error.is_null() {
        0
    } else {
        send_isize(error, selector("code"))
    }
}

fn delegate_contexts() -> &'static Mutex<HashMap<usize, Arc<Inner>>> {
    static CONTEXTS: OnceLock<Mutex<HashMap<usize, Arc<Inner>>>> = OnceLock::new();
    CONTEXTS.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe fn register_delegate_context(delegate: ObjcObject, inner: &Arc<Inner>) {
    delegate_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(delegate as usize, inner.clone());
}

unsafe fn with_delegate_context<F: FnOnce(&Arc<Inner>)>(delegate: ObjcObject, work: F) {
    let inner = delegate_contexts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&(delegate as usize))
        .cloned();
    if let Some(inner) = inner {
        work(&inner);
    } else {
        log::warn!("Sparkle delegate callback arrived without an update context");
    }
}

unsafe fn create_delegate_class() -> Result<ObjcObject, String> {
    let existing = objc_getClass(c"NexthrumSparkleUpdaterDelegate".as_ptr());
    if !existing.is_null() {
        return Ok(existing);
    }
    let nsobject = objc_getClass(c"NSObject".as_ptr());
    if nsobject.is_null() {
        return Err("Objective-C runtime has no NSObject".into());
    }
    let class = objc_allocateClassPair(nsobject, c"NexthrumSparkleUpdaterDelegate".as_ptr(), 0);
    if class.is_null() {
        return Err("could not create Sparkle delegate class".into());
    }

    add_delegate_method(
        class,
        c"updater:didFindValidUpdate:",
        did_find_update as *const (),
        c"v32@0:8@16@24",
    )?;
    add_delegate_method(
        class,
        c"updater:didNotFindUpdate:",
        did_not_find_update as *const (),
        c"v24@0:8@16",
    )?;
    add_delegate_method(
        class,
        c"updater:didNotFindUpdate:error:",
        did_not_find_update_error as *const (),
        c"v32@0:8@16@24",
    )?;
    add_delegate_method(
        class,
        c"updater:willDownloadUpdate:withRequest:",
        will_download_update as *const (),
        c"v32@0:8@16@24",
    )?;
    add_delegate_method(
        class,
        c"updater:didDownloadUpdate:",
        did_download_update as *const (),
        c"v24@0:8@16",
    )?;
    add_delegate_method(
        class,
        c"updater:failedToDownloadUpdate:error:",
        failed_to_download_update as *const (),
        c"v40@0:8@16@24@32",
    )?;
    add_delegate_method(
        class,
        c"updater:willInstallUpdate:",
        will_install_update as *const (),
        c"v24@0:8@16",
    )?;
    add_delegate_method(
        class,
        c"updater:didAbortWithError:",
        did_abort_with_error as *const (),
        c"v24@0:8@16",
    )?;
    add_delegate_method(
        class,
        c"updater:didFinishUpdateCycleForUpdateCheck:error:",
        did_finish_update_cycle as *const (),
        c"v40@0:8@16q24@32",
    )?;
    add_delegate_method(
        class,
        c"userDidCancelDownload:",
        user_did_cancel_download as *const (),
        c"v24@0:8@16",
    )?;
    add_delegate_method(
        class,
        c"dismissUpdateInstallation",
        dismiss_update_installation as *const (),
        c"v16@0:8",
    )?;

    let protocol = objc_getProtocol(c"SPUUpdaterDelegate".as_ptr());
    if !protocol.is_null() {
        let _ = class_addProtocol(class, protocol);
    }
    objc_registerClassPair(class);
    Ok(class)
}

unsafe fn add_delegate_method(
    class: ObjcObject,
    name: &CStr,
    implementation: *const (),
    types: &CStr,
) -> Result<(), String> {
    let selector = sel_registerName(name.as_ptr());
    if class_addMethod(
        class,
        selector,
        implementation.cast::<c_void>(),
        types.as_ptr(),
    ) == 0
    {
        return Err(format!(
            "could not add Sparkle delegate method {}",
            name.to_string_lossy()
        ));
    }
    Ok(())
}

fn handle_sparkle_error(inner: &Arc<Inner>, error: ObjcObject) {
    if error.is_null() {
        return;
    }
    // SAFETY: `error` is a valid NSError object while this callback runs.
    unsafe {
        if error_code(error) == SPARKLE_NO_UPDATE_ERROR {
            if inner.is_check_in_progress() || matches!(inner.state(), UpdateState::Checking) {
                inner.backend_check_none();
            }
            return;
        }
        let message = error_description(error);
        if matches!(inner.state(), UpdateState::Failed(_)) {
            inner.record_last_check();
            return;
        }
        inner.fail_operation(format!("Update failed: {message}"));
    }
}

unsafe extern "C" fn did_find_update(
    this: ObjcObject,
    _cmd: *mut c_void,
    _updater: ObjcObject,
    item: ObjcObject,
) {
    with_delegate_context(this, |inner| {
        let version = item_version(item).unwrap_or_else(|| "unknown".to_string());
        inner.backend_check_available(UpdateInfo::version_only(version));
    });
}

unsafe extern "C" fn did_not_find_update(
    this: ObjcObject,
    _cmd: *mut c_void,
    _updater: ObjcObject,
) {
    with_delegate_context(this, |inner| inner.backend_check_none());
}

unsafe extern "C" fn did_not_find_update_error(
    this: ObjcObject,
    _cmd: *mut c_void,
    _updater: ObjcObject,
    _error: ObjcObject,
) {
    with_delegate_context(this, |inner| inner.backend_check_none());
}

unsafe extern "C" fn will_download_update(
    this: ObjcObject,
    _cmd: *mut c_void,
    _updater: ObjcObject,
    item: ObjcObject,
) {
    with_delegate_context(this, |inner| {
        inner.backend_download_started(item_version(item));
    });
}

unsafe extern "C" fn did_download_update(
    this: ObjcObject,
    _cmd: *mut c_void,
    _updater: ObjcObject,
    item: ObjcObject,
) {
    with_delegate_context(this, |inner| {
        if item_version(item).is_none() && inner.pending_version().is_none() {
            log::debug!("Sparkle downloaded an update without a readable version");
        }
        inner.finish_download_result(Ok(DownloadedUpdate::MacSparkle));
    });
}

unsafe extern "C" fn failed_to_download_update(
    this: ObjcObject,
    _cmd: *mut c_void,
    _updater: ObjcObject,
    _item: ObjcObject,
    error: ObjcObject,
) {
    with_delegate_context(this, |inner| {
        let message = error_description(error);
        inner.finish_download_result(Err(format!("Update download failed: {message}")));
    });
}

unsafe extern "C" fn will_install_update(
    this: ObjcObject,
    _cmd: *mut c_void,
    _updater: ObjcObject,
    _item: ObjcObject,
) {
    with_delegate_context(this, |inner| {
        inner.finish_install_started();
    });
}

unsafe extern "C" fn did_abort_with_error(
    this: ObjcObject,
    _cmd: *mut c_void,
    _updater: ObjcObject,
    error: ObjcObject,
) {
    with_delegate_context(this, |inner| handle_sparkle_error(inner, error));
}

unsafe extern "C" fn did_finish_update_cycle(
    this: ObjcObject,
    _cmd: *mut c_void,
    _updater: ObjcObject,
    _update_check: isize,
    error: ObjcObject,
) {
    with_delegate_context(this, |inner| {
        if error.is_null() {
            inner.record_last_check();
            if matches!(inner.state(), UpdateState::Checking) {
                inner.backend_check_none();
            }
        } else {
            handle_sparkle_error(inner, error);
        }
    });
}

unsafe extern "C" fn user_did_cancel_download(
    this: ObjcObject,
    _cmd: *mut c_void,
    _updater: ObjcObject,
) {
    with_delegate_context(this, |inner| {
        if matches!(inner.state(), UpdateState::Downloading) {
            inner.finish_download_result(Err("Update download was cancelled".into()));
        }
    });
}

unsafe extern "C" fn dismiss_update_installation(this: ObjcObject, _cmd: *mut c_void) {
    with_delegate_context(this, |inner| inner.backend_dismissed());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static TREE_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempTree {
        root: PathBuf,
    }

    impl TempTree {
        fn new(label: &str) -> Self {
            let sequence = TREE_COUNTER.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "nexthrum-update-test-{label}-{}-{sequence}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            Self { root }
        }
    }

    impl Drop for TempTree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn loads_sparkle_only_from_app_bundle_contents_frameworks() {
        let tree = TempTree::new("bundle");
        let app = tree.root.join("Nexthrum.app");
        let macos = app.join("Contents").join("MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let executable = macos.join("Nexthrum");
        std::fs::write(&executable, b"binary").unwrap();

        assert!(sparkle_framework_binary(&executable).is_none());
        let error = sparkle_binary_for_executable(&executable).unwrap_err();
        assert!(error.contains("Sparkle"), "{error}");

        let framework = app
            .join("Contents")
            .join("Frameworks")
            .join("Sparkle.framework");
        std::fs::create_dir_all(framework.join("Versions").join("B")).unwrap();
        let binary = framework.join("Versions").join("B").join("Sparkle");
        std::fs::write(&binary, b"framework").unwrap();
        assert_eq!(sparkle_framework_binary(&executable), Some(binary.clone()));
        assert_eq!(sparkle_binary_for_executable(&executable).unwrap(), binary);
    }

    #[test]
    fn rejects_frameworks_and_executables_outside_a_bundle() {
        let tree = TempTree::new("outside");
        let executable = tree.root.join("Nexthrum");
        std::fs::write(&executable, b"binary").unwrap();
        let framework = tree.root.join("Frameworks").join("Sparkle.framework");
        std::fs::create_dir_all(framework.join("Versions").join("B")).unwrap();
        std::fs::write(framework.join("Versions").join("B").join("Sparkle"), b"x").unwrap();
        assert!(sparkle_framework_binary(&executable).is_none());

        let not_macos = tree
            .root
            .join("Nexthrum.app")
            .join("Contents")
            .join("Other")
            .join("Nexthrum");
        std::fs::create_dir_all(not_macos.parent().unwrap()).unwrap();
        assert!(sparkle_framework_binary(&not_macos).is_none());
    }

    #[test]
    fn supports_current_symlink_layout() {
        let tree = TempTree::new("current");
        let app = tree.root.join("Nexthrum.app");
        let executable = app.join("Contents").join("MacOS").join("Nexthrum");
        std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
        let framework = app
            .join("Contents")
            .join("Frameworks")
            .join("Sparkle.framework");
        std::fs::create_dir_all(framework.join("Versions").join("B")).unwrap();
        let binary = framework.join("Versions").join("B").join("Sparkle");
        std::fs::write(&binary, b"framework").unwrap();
        std::os::unix::fs::symlink("B", framework.join("Versions").join("Current")).unwrap();
        std::os::unix::fs::symlink(
            framework.join("Versions").join("Current").join("Sparkle"),
            framework.join("Sparkle"),
        )
        .unwrap();
        assert!(sparkle_framework_binary(&executable).is_some());
    }

    #[test]
    fn acquires_the_real_main_queue_without_starting_an_update() {
        let (queue, _dispatch_async) = dispatch_symbols().expect("libdispatch main queue symbols");
        assert!(!queue.is_null());
        let get_label = unsafe { dlsym(RTLD_DEFAULT, c"dispatch_queue_get_label".as_ptr()) };
        assert!(!get_label.is_null());
        let get_label: unsafe extern "C" fn(*mut c_void) -> *const c_char =
            unsafe { std::mem::transmute(get_label) };
        let label = unsafe { CStr::from_ptr(get_label(queue)) }
            .to_string_lossy()
            .into_owned();
        assert_eq!(label, "com.apple.main-thread");
    }

    #[test]
    fn missing_framework_error_is_actionable() {
        let tree = TempTree::new("missing");
        let app = tree.root.join("Nexthrum.app");
        let executable = app.join("Contents").join("MacOS").join("Nexthrum");
        std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
        std::fs::write(&executable, b"binary").unwrap();
        let error = sparkle_binary_for_executable(&executable).unwrap_err();
        assert!(
            error.contains("Contents/Frameworks/Sparkle.framework"),
            "{error}"
        );
    }
}
