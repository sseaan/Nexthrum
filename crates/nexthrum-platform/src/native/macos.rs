//! macOS native integrations: UserNotifications, SMAppService, Dock policy,
//! NSUserDefaults preferences and locale detection.

use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_channel::Sender;
use block2::RcBlock;
use nexthrum_core::GotifyMessage;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, DeclaredClass, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::{
    NSArray, NSBundle, NSError, NSLocale, NSNumber, NSObject, NSObjectProtocol, NSString,
    NSUserDefaults,
};
use objc2_service_management::{SMAppService, SMAppServiceStatus};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSettings, UNNotificationSound,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use crate::notifications::{
    next_nonce, notification_identifier, notification_title, parse_notification_identifier,
    PermissionStatus,
};
use crate::{Action, Language, Preferences};

const THEME_KEY: &str = "preferences.theme";
const LANGUAGE_KEY: &str = "preferences.language";
const HIDE_DOCK_KEY: &str = "preferences.hideDockIcon";
const AUTO_UPDATE_KEY: &str = "preferences.autoUpdate";
const SPARKLE_AUTO_UPDATE_KEY: &str = "SUEnableAutomaticChecks";
const APPLE_LANGUAGES_KEY: &str = "AppleLanguages";

fn string_default(defaults: &NSUserDefaults, key: &str) -> Option<String> {
    defaults
        .stringForKey(&NSString::from_str(key))
        .map(|value| value.to_string())
}

fn bool_default(defaults: &NSUserDefaults, key: &str) -> Option<bool> {
    defaults
        .objectForKey(&NSString::from_str(key))
        .and_then(|value| value.downcast::<NSNumber>().ok())
        .map(|number| number.as_bool())
}

fn set_string_default(defaults: &NSUserDefaults, key: &str, value: &str) {
    let key = NSString::from_str(key);
    let value = NSString::from_str(value);
    let any: Retained<AnyObject> = value.into();
    // SAFETY: AnyObject is the type-erased representation of an NSString and
    // NSUserDefaults copies/retains the value for the duration of the call.
    unsafe {
        defaults.setObject_forKey(Some(&any), &key);
    }
}

pub(crate) fn load_preferences() -> Preferences {
    let defaults = NSUserDefaults::standardUserDefaults();
    let theme = string_default(&defaults, THEME_KEY);
    let language = string_default(&defaults, LANGUAGE_KEY);
    let hide_dock = bool_default(&defaults, HIDE_DOCK_KEY);
    let auto_update = bool_default(&defaults, AUTO_UPDATE_KEY);
    let sparkle_auto_update = bool_default(&defaults, SPARKLE_AUTO_UPDATE_KEY);
    Preferences::from_stored(
        theme.as_deref(),
        language.as_deref(),
        hide_dock,
        auto_update,
        sparkle_auto_update,
    )
}

pub(crate) fn save_preferences(preferences: &Preferences) -> Result<(), String> {
    let defaults = NSUserDefaults::standardUserDefaults();
    set_string_default(&defaults, THEME_KEY, preferences.theme.storage_value());
    set_string_default(
        &defaults,
        LANGUAGE_KEY,
        preferences.language.storage_value(),
    );
    defaults.setBool_forKey(preferences.hide_dock, &NSString::from_str(HIDE_DOCK_KEY));
    defaults.setBool_forKey(
        preferences.auto_update,
        &NSString::from_str(AUTO_UPDATE_KEY),
    );
    // Keep the legacy Sparkle key in sync for users migrating from 2.0.x.
    defaults.setBool_forKey(
        preferences.auto_update,
        &NSString::from_str(SPARKLE_AUTO_UPDATE_KEY),
    );
    Ok(())
}

/// Write the app-domain `AppleLanguages` override so system-provided strings
/// (permission prompts, menus) follow the selected language after restart.
pub(crate) fn apply_language(language: Language) -> Result<(), String> {
    let defaults = NSUserDefaults::standardUserDefaults();
    let key = NSString::from_str(APPLE_LANGUAGES_KEY);
    match language.apple_languages_value() {
        Some(code) => {
            let code = NSString::from_str(code);
            let languages = NSArray::from_slice(&[&*code]);
            let any: Retained<AnyObject> = languages.into();
            // SAFETY: AnyObject-erased NSArray<NSString>, copied by NSUserDefaults.
            unsafe {
                defaults.setObject_forKey(Some(&any), &key);
            }
        }
        None => defaults.removeObjectForKey(&key),
    }
    Ok(())
}

/// Apply the Dock visibility preference via the activation policy.
///
/// `.accessory` removes both the Dock tile and the ⌘-Tab entry while the menu
/// bar item remains available. Must be called on the main thread.
pub(crate) fn apply_dock_visibility(hidden: bool) -> Result<(), String> {
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| "Dock visibility must be changed on the main thread".to_string())?;
    let app = NSApplication::sharedApplication(mtm);
    let policy = if hidden {
        NSApplicationActivationPolicy::Accessory
    } else {
        NSApplicationActivationPolicy::Regular
    };
    if !app.setActivationPolicy(policy) {
        return Err("could not update the Dock activation policy".to_string());
    }
    if !hidden {
        app.activate();
    }
    Ok(())
}

pub(crate) fn system_is_chinese() -> bool {
    let languages = NSLocale::preferredLanguages();
    if let Some(first) = languages.firstObject() {
        return crate::preferences::is_chinese_locale(&first.to_string());
    }
    let fallback = std::env::var("LANG").unwrap_or_default();
    crate::preferences::is_chinese_locale(&fallback)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutostartState {
    NotRegistered,
    Enabled,
    RequiresApproval,
    NotFound,
}

impl AutostartState {
    fn from_status(status: SMAppServiceStatus) -> Self {
        match status {
            SMAppServiceStatus::NotRegistered => Self::NotRegistered,
            SMAppServiceStatus::Enabled => Self::Enabled,
            SMAppServiceStatus::RequiresApproval => Self::RequiresApproval,
            SMAppServiceStatus::NotFound => Self::NotFound,
            _ => Self::NotRegistered,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutostartDecision {
    None,
    Register,
    Unregister,
}

fn autostart_decision(state: AutostartState, enabled: bool) -> AutostartDecision {
    if enabled {
        match state {
            AutostartState::Enabled | AutostartState::RequiresApproval => AutostartDecision::None,
            AutostartState::NotRegistered | AutostartState::NotFound => AutostartDecision::Register,
        }
    } else {
        match state {
            AutostartState::NotRegistered | AutostartState::NotFound => AutostartDecision::None,
            AutostartState::Enabled | AutostartState::RequiresApproval => {
                AutostartDecision::Unregister
            }
        }
    }
}

pub(crate) fn set_autostart(enabled: bool) -> Result<(), String> {
    // SAFETY: SMAppService is thread-safe and mainAppService has no preconditions.
    let service = unsafe { SMAppService::mainAppService() };
    let status = unsafe { service.status() };
    let state = AutostartState::from_status(status);
    match autostart_decision(state, enabled) {
        AutostartDecision::None => Ok(()),
        AutostartDecision::Register => {
            unsafe { service.registerAndReturnError() }.map_err(|error| {
                format!(
                    "could not enable launch at login: {}",
                    error.localizedDescription()
                )
            })
        }
        AutostartDecision::Unregister => {
            unsafe { service.unregisterAndReturnError() }.map_err(|error| {
                format!(
                    "could not disable launch at login: {}",
                    error.localizedDescription()
                )
            })
        }
    }
}

fn permission_from_authorization(status: UNAuthorizationStatus) -> PermissionStatus {
    if status == UNAuthorizationStatus::Authorized {
        PermissionStatus::Authorized
    } else if status == UNAuthorizationStatus::Provisional {
        PermissionStatus::Provisional
    } else if status == UNAuthorizationStatus::Ephemeral {
        PermissionStatus::Ephemeral
    } else if status == UNAuthorizationStatus::Denied {
        PermissionStatus::Denied
    } else if status == UNAuthorizationStatus::NotDetermined {
        PermissionStatus::NotDetermined
    } else {
        PermissionStatus::Unavailable
    }
}

fn can_use_user_notifications(bundle_identifier: Option<&str>) -> bool {
    bundle_identifier.is_some_and(|identifier| !identifier.trim().is_empty())
}

fn app_bundle_identifier() -> Option<String> {
    NSBundle::mainBundle()
        .bundleIdentifier()
        .map(|identifier| identifier.to_string())
}

struct NotificationDelegateIvars {
    tx: Sender<Action>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "NexthrumNotificationDelegate"]
    #[ivars = NotificationDelegateIvars]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            completion_handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            let options = UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound;
            completion_handler.call((options,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion_handler: &block2::DynBlock<dyn Fn()>,
        ) {
            // SAFETY: Framework-provided constant string.
            let default_action = unsafe { UNNotificationDefaultActionIdentifier };
            if response.actionIdentifier().isEqualToString(default_action) {
                let identifier = response.notification().request().identifier().to_string();
                if let Some(message_id) = parse_notification_identifier(&identifier) {
                    let _ = self.ivars().tx.try_send(Action::Show(message_id));
                }
            }
            completion_handler.call(());
        }
    }
);

fn query_permission_status(
    center: &UNUserNotificationCenter,
    tx: &Sender<Action>,
    status: &Arc<Mutex<PermissionStatus>>,
    chinese: &Arc<AtomicBool>,
) {
    let tx = tx.clone();
    let status = Arc::clone(status);
    let chinese = Arc::clone(chinese);
    let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
        // SAFETY: UserNotifications provides a non-null settings object.
        let authorization = unsafe { settings.as_ref().authorizationStatus() };
        let mapped = permission_from_authorization(authorization);
        if let Ok(mut current) = status.lock() {
            *current = mapped;
        }
        let chinese = chinese.load(Ordering::Relaxed);
        let _ = tx.try_send(Action::Permission(mapped.display(chinese).to_string()));
    });
    center.getNotificationSettingsWithCompletionHandler(&block);
}

enum Backend {
    Unavailable {
        tx: Sender<Action>,
        chinese: Arc<AtomicBool>,
    },
    Bundled {
        tx: Sender<Action>,
        center: Retained<UNUserNotificationCenter>,
        _delegate: Retained<NotificationDelegate>,
        status: Arc<Mutex<PermissionStatus>>,
        chinese: Arc<AtomicBool>,
    },
}

pub(crate) struct Notifications {
    backend: Backend,
}

impl Notifications {
    pub(crate) fn new(tx: Sender<Action>, chinese: bool) -> Result<Self, String> {
        let chinese = Arc::new(AtomicBool::new(chinese));
        let identifier = app_bundle_identifier();
        if !can_use_user_notifications(identifier.as_deref()) {
            // UNUserNotificationCenter raises an ObjC exception when the
            // process is not an app bundle (e.g. `cargo run`), so skip it
            // entirely and report notifications as unavailable.
            log::warn!("UserNotifications unavailable: process is not running from an app bundle");
            let _ = tx.try_send(Action::Permission(
                PermissionStatus::Unavailable
                    .display(chinese.load(Ordering::Relaxed))
                    .to_string(),
            ));
            return Ok(Self {
                backend: Backend::Unavailable { tx, chinese },
            });
        }

        // SAFETY: Running inside a bundled application; currentNotificationCenter
        // is valid from the main thread.
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let delegate: Retained<NotificationDelegate> = {
            let allocated = NotificationDelegate::alloc()
                .set_ivars(NotificationDelegateIvars { tx: tx.clone() });
            // SAFETY: NSObject init on a freshly allocated instance with ivars set.
            unsafe { msg_send![super(allocated), init] }
        };
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let status = Arc::new(Mutex::new(PermissionStatus::NotDetermined));
        query_permission_status(&center, &tx, &status, &chinese);
        Ok(Self {
            backend: Backend::Bundled {
                tx,
                center,
                _delegate: delegate,
                status,
                chinese,
            },
        })
    }

    pub(crate) fn set_chinese(&self, value: bool) {
        match &self.backend {
            Backend::Unavailable { .. } => {}
            Backend::Bundled { chinese, .. } => {
                chinese.store(value, Ordering::Relaxed);
            }
        }
        self.refresh_permission_status();
    }

    fn refresh_permission_status(&self) {
        match &self.backend {
            Backend::Unavailable { tx, chinese } => {
                let _ = tx.try_send(Action::Permission(
                    PermissionStatus::Unavailable
                        .display(chinese.load(Ordering::Relaxed))
                        .to_string(),
                ));
            }
            Backend::Bundled {
                tx,
                center,
                status,
                chinese,
                ..
            } => {
                query_permission_status(center, tx, status, chinese);
            }
        }
    }

    pub(crate) fn request_permission(&self) {
        match &self.backend {
            Backend::Unavailable { .. } => {
                self.refresh_permission_status();
            }
            Backend::Bundled {
                tx,
                center,
                status,
                chinese,
                ..
            } => {
                let tx = tx.clone();
                let center_for_query = center.clone();
                let status = Arc::clone(status);
                let chinese = Arc::clone(chinese);
                let block = RcBlock::new(move |_granted: Bool, error: *mut NSError| {
                    if !error.is_null() {
                        // SAFETY: Non-null error pointer owned by the callback.
                        let message = unsafe { (&*error).localizedDescription() }.to_string();
                        let _ = tx.try_send(Action::Error(format!(
                            "Notification permission request failed: {message}"
                        )));
                    }
                    query_permission_status(&center_for_query, &tx, &status, &chinese);
                });
                center.requestAuthorizationWithOptions_completionHandler(
                    UNAuthorizationOptions::Alert
                        | UNAuthorizationOptions::Sound
                        | UNAuthorizationOptions::Badge,
                    &block,
                );
            }
        }
    }

    pub(crate) fn notify(
        &self,
        message: &GotifyMessage,
        preferences: &Preferences,
    ) -> Result<(), String> {
        match &self.backend {
            Backend::Unavailable { .. } => {
                log::debug!("skipping notification: UserNotifications unavailable");
                Ok(())
            }
            Backend::Bundled {
                tx, center, status, ..
            } => {
                let current = status
                    .lock()
                    .map(|guard| *guard)
                    .unwrap_or(PermissionStatus::Unavailable);
                if !current.is_authorized() {
                    log::debug!("skipping notification: permission {}", current.as_str());
                    return Ok(());
                }

                let title = notification_title(message, preferences);
                let content = UNMutableNotificationContent::new();
                content.setTitle(&NSString::from_str(&title));
                content.setBody(&NSString::from_str(&message.message));
                let sound = UNNotificationSound::defaultSound();
                content.setSound(Some(&sound));

                let identifier = notification_identifier(message.id, next_nonce());
                let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
                    &NSString::from_str(&identifier),
                    &content,
                    None,
                );
                let tx = tx.clone();
                let block = RcBlock::new(move |error: *mut NSError| {
                    if !error.is_null() {
                        // SAFETY: Non-null error pointer owned by the callback.
                        let message = unsafe { (&*error).localizedDescription() }.to_string();
                        let _ = tx.try_send(Action::Error(format!(
                            "Could not send notification: {message}"
                        )));
                    }
                });
                center.addNotificationRequest_withCompletionHandler(&request, Some(&block));
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        autostart_decision, can_use_user_notifications, permission_from_authorization,
        AutostartDecision, AutostartState,
    };
    use crate::notifications::PermissionStatus;
    use objc2_user_notifications::UNAuthorizationStatus;

    #[test]
    fn unbundled_processes_skip_user_notifications() {
        assert!(can_use_user_notifications(Some("com.nexthrum.app")));
        assert!(!can_use_user_notifications(None));
        assert!(!can_use_user_notifications(Some("")));
        assert!(!can_use_user_notifications(Some("   ")));
    }

    #[test]
    fn authorization_status_maps_to_normalized_permissions() {
        assert_eq!(
            permission_from_authorization(UNAuthorizationStatus::Authorized),
            PermissionStatus::Authorized
        );
        assert_eq!(
            permission_from_authorization(UNAuthorizationStatus::Denied),
            PermissionStatus::Denied
        );
        assert_eq!(
            permission_from_authorization(UNAuthorizationStatus::Provisional),
            PermissionStatus::Provisional
        );
        assert_eq!(
            permission_from_authorization(UNAuthorizationStatus::Ephemeral),
            PermissionStatus::Ephemeral
        );
        assert_eq!(
            permission_from_authorization(UNAuthorizationStatus::NotDetermined),
            PermissionStatus::NotDetermined
        );
    }

    #[test]
    fn autostart_only_calls_smappservice_when_state_differs() {
        assert_eq!(
            autostart_decision(AutostartState::Enabled, true),
            AutostartDecision::None
        );
        assert_eq!(
            autostart_decision(AutostartState::RequiresApproval, true),
            AutostartDecision::None
        );
        assert_eq!(
            autostart_decision(AutostartState::NotRegistered, true),
            AutostartDecision::Register
        );
        assert_eq!(
            autostart_decision(AutostartState::NotFound, true),
            AutostartDecision::Register
        );
        assert_eq!(
            autostart_decision(AutostartState::Enabled, false),
            AutostartDecision::Unregister
        );
        assert_eq!(
            autostart_decision(AutostartState::RequiresApproval, false),
            AutostartDecision::Unregister
        );
        assert_eq!(
            autostart_decision(AutostartState::NotRegistered, false),
            AutostartDecision::None
        );
        assert_eq!(
            autostart_decision(AutostartState::NotFound, false),
            AutostartDecision::None
        );
    }
}
