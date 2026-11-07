//! Notifications on macOS, through `UNUserNotificationCenter`.
//!
//! The first notification asks for permission and installs a delegate that hears clicks. The
//! notification center needs an app bundle: a binary run outside one has no bundle id, and the
//! notifier then says so instead of crashing in the framework.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use block2::RcBlock;
use gacast_core::RoomId;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationDefaultActionIdentifier,
    UNNotificationRequest, UNNotificationResponse, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};

use super::{ClickHandler, DesktopNotification, NotificationHandle, Notifier, NotifyError};

/// The rooms of the notifications this run showed, by request identifier, and the click handler.
/// Global because the delegate is an Objective-C object that lives as long as the process.
#[derive(Default)]
struct Shared {
    rooms: Mutex<HashMap<String, RoomId>>,
    handler: Mutex<Option<ClickHandler>>,
}

static SHARED: OnceLock<Shared> = OnceLock::new();

fn shared() -> &'static Shared {
    SHARED.get_or_init(Shared::default)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and the class has no Drop.
    #[unsafe(super(NSObject))]
    #[name = "GacastNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion_handler: &block2::DynBlock<dyn Fn()>,
        ) {
            // SAFETY: a framework constant.
            #[allow(unsafe_code)]
            let default = unsafe { UNNotificationDefaultActionIdentifier };
            if response.actionIdentifier().isEqualToString(default) {
                let id = response.notification().request().identifier().to_string();
                let room = lock(&shared().rooms).get(&id).cloned();
                let handler = lock(&shared().handler).clone();
                if let (Some(room), Some(handler)) = (room, handler) {
                    handler(room);
                }
            }
            completion_handler.call(());
        }
    }
);

impl Delegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        // SAFETY: NSObject's init on a freshly allocated object.
        #[allow(unsafe_code)]
        unsafe {
            msg_send![super(this), init]
        }
    }
}

/// `UNUserNotificationCenter` of the app bundle.
pub struct UserNotifier {
    next: AtomicU64,
    setup: Once,
}

impl UserNotifier {
    #[must_use]
    pub fn new() -> Self {
        Self {
            next: AtomicU64::new(1),
            setup: Once::new(),
        }
    }
}

impl Default for UserNotifier {
    fn default() -> Self {
        Self::new()
    }
}

fn in_bundle() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

fn id_of(handle: NotificationHandle) -> String {
    format!("gacast-{}", handle.0)
}

impl Notifier for UserNotifier {
    fn show(&self, n: &DesktopNotification) -> Result<NotificationHandle, NotifyError> {
        if !in_bundle() {
            return Err(NotifyError::new(
                "notifications need gacast to run from its app bundle",
            ));
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        self.setup.call_once(|| {
            // The center keeps a weak reference: the delegate lives for the whole run.
            let delegate = Delegate::new();
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            std::mem::forget(delegate);
            let answer = RcBlock::new(|granted: Bool, _error: *mut NSError| {
                if !granted.as_bool() {
                    log::info!("the user did not allow notifications");
                }
            });
            center.requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                &answer,
            );
        });
        let handle = NotificationHandle(self.next.fetch_add(1, Ordering::Relaxed));
        let id = id_of(handle);
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&n.title));
        if let Some(body) = &n.body {
            content.setBody(&NSString::from_str(body));
        }
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&id),
            &content,
            None,
        );
        lock(&shared().rooms).insert(id, n.room.clone());
        center.addNotificationRequest_withCompletionHandler(&request, None);
        Ok(handle)
    }

    fn close(&self, handle: NotificationHandle) {
        if !in_bundle() {
            return;
        }
        let id = id_of(handle);
        lock(&shared().rooms).remove(&id);
        let ids = NSArray::from_retained_slice(&[NSString::from_str(&id)]);
        let center = UNUserNotificationCenter::currentNotificationCenter();
        center.removeDeliveredNotificationsWithIdentifiers(&ids);
        center.removePendingNotificationRequestsWithIdentifiers(&ids);
    }

    fn on_click(&self, handler: ClickHandler) {
        *lock(&shared().handler) = Some(handler);
    }
}
