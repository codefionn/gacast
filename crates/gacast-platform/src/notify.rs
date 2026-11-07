//! OS notifications for new messages.
//!
//! [`Notifier`] shows one notification and closes it again, and calls the click handler with the
//! room the notification belongs to. [`SystemNotifier`] is the one for this OS: the
//! xdg-desktop-portal Notification interface on Linux with org.freedesktop.Notifications as the
//! fallback, `UNUserNotificationCenter` on macOS, toast notifications on Windows. [`NoNotifier`]
//! shows nothing and is the default of an app that was not given one, so a test never reaches
//! the desktop. [`FakeNotifier`] records what it was asked to show and clicks on request.
//!
//! `show` and `close` may talk to a system service and wait for it. Call them off the UI
//! thread.

use std::fmt;
use std::sync::Arc;

use gacast_core::RoomId;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::DbusNotifier;
#[cfg(target_os = "macos")]
pub use macos::UserNotifier;
#[cfg(target_os = "windows")]
pub use windows::ToastNotifier;

/// One notification, in the words the user reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesktopNotification {
    /// The room a click opens.
    pub room: RoomId,
    pub title: String,
    /// `None` shows the title alone.
    pub body: Option<String>,
}

/// Names a notification that is showing, for [`Notifier::close`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NotificationHandle(pub u64);

/// Why a notification could not be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyError(String);

impl NotifyError {
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl fmt::Display for NotifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotifyError {}

/// Called with the room of a notification the user clicked, on whatever thread the system
/// reports the click.
pub type ClickHandler = Arc<dyn Fn(RoomId) + Send + Sync>;

/// Shows notifications on the desktop.
pub trait Notifier: Send + Sync {
    /// Shows `notification`. Returns once the system took it.
    ///
    /// # Errors
    ///
    /// When no notification service answered.
    fn show(&self, notification: &DesktopNotification) -> Result<NotificationHandle, NotifyError>;

    /// Takes a notification away, if it still shows.
    fn close(&self, handle: NotificationHandle);

    /// Sets what a click on a notification does. A later call replaces the handler.
    fn on_click(&self, handler: ClickHandler);
}

/// Shows nothing. The default of an app that was not given a notifier.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoNotifier;

impl Notifier for NoNotifier {
    fn show(&self, _: &DesktopNotification) -> Result<NotificationHandle, NotifyError> {
        Err(NotifyError::new("notifications are off in this build"))
    }

    fn close(&self, _: NotificationHandle) {}

    fn on_click(&self, _: ClickHandler) {}
}

/// The notifier for this OS. Nothing talks to the system until the first notification.
/// `app_id` is the id the desktop knows the app by; Windows shows toasts under it.
#[must_use]
pub fn system_notifier(app_id: &str) -> Arc<dyn Notifier> {
    #[cfg(target_os = "linux")]
    return {
        let _ = app_id;
        Arc::new(DbusNotifier::new())
    };
    #[cfg(target_os = "macos")]
    return {
        let _ = app_id;
        Arc::new(UserNotifier::new())
    };
    #[cfg(target_os = "windows")]
    return Arc::new(ToastNotifier::new(app_id));
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    return {
        let _ = app_id;
        Arc::new(NoNotifier)
    };
}

/// Test double: remembers every notification it shows and which were closed, and calls the
/// click handler from [`FakeNotifier::click`]. It never reaches the desktop.
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
pub struct FakeNotifier {
    shown: std::sync::Mutex<Vec<(NotificationHandle, DesktopNotification)>>,
    closed: std::sync::Mutex<Vec<NotificationHandle>>,
    handler: std::sync::Mutex<Option<ClickHandler>>,
}

#[cfg(any(test, feature = "testing"))]
impl FakeNotifier {
    /// Every notification shown so far, oldest first.
    pub fn shown(&self) -> Vec<DesktopNotification> {
        self.shown
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(_, n)| n.clone())
            .collect()
    }

    /// The notifications that were closed.
    pub fn closed(&self) -> Vec<NotificationHandle> {
        self.closed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// The user clicks the `index`th notification shown. False when there is none or no handler.
    pub fn click(&self, index: usize) -> bool {
        let room = self
            .shown
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(index)
            .map(|(_, n)| n.room.clone());
        let handler = self
            .handler
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        match (room, handler) {
            (Some(room), Some(handler)) => {
                handler(room);
                true
            }
            _ => false,
        }
    }
}

#[cfg(any(test, feature = "testing"))]
impl Notifier for FakeNotifier {
    fn show(&self, notification: &DesktopNotification) -> Result<NotificationHandle, NotifyError> {
        let mut shown = self.shown.lock().unwrap_or_else(|p| p.into_inner());
        let handle = NotificationHandle(shown.len() as u64 + 1);
        shown.push((handle, notification.clone()));
        Ok(handle)
    }

    fn close(&self, handle: NotificationHandle) {
        self.closed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(handle);
    }

    fn on_click(&self, handler: ClickHandler) {
        *self.handler.lock().unwrap_or_else(|p| p.into_inner()) = Some(handler);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn note(room: &str) -> DesktopNotification {
        DesktopNotification {
            room: RoomId::new(room).unwrap(),
            title: "Bob".into(),
            body: Some("hi".into()),
        }
    }

    #[test]
    fn the_fake_records_and_clicks_with_the_room() {
        let fake = FakeNotifier::default();
        let clicked = Arc::new(Mutex::new(Vec::new()));
        assert!(!fake.click(0), "nothing shown yet");
        let a = fake.show(&note("!a:x")).unwrap();
        let b = fake.show(&note("!b:x")).unwrap();
        assert_ne!(a, b);
        assert!(!fake.click(1), "no handler yet");
        fake.on_click({
            let clicked = clicked.clone();
            Arc::new(move |room| clicked.lock().unwrap().push(room))
        });
        assert!(fake.click(1));
        assert_eq!(*clicked.lock().unwrap(), vec![RoomId::new("!b:x").unwrap()]);
        fake.close(a);
        assert_eq!(fake.closed(), vec![a]);
        assert_eq!(fake.shown().len(), 2);
    }

    #[test]
    fn no_notifier_shows_nothing() {
        assert!(NoNotifier.show(&note("!a:x")).is_err());
    }
}
