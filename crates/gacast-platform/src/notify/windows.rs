//! Notifications on Windows, as toast notifications.
//!
//! An unpackaged app shows toasts under its AppUserModelID. Windows shows nothing for an id no
//! Start menu shortcut carries, so the installer must register it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::core::HSTRING;

use super::{ClickHandler, DesktopNotification, NotificationHandle, Notifier, NotifyError};

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn failed(e: windows::core::Error) -> NotifyError {
    NotifyError::new(e.to_string())
}

/// Text for the toast XML: escapes XML metacharacters and drops control characters that XML 1.0
/// forbids (which would make `LoadXml` fail and hide the notification).
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
    out
}

/// Toasts under the app's AppUserModelID.
pub struct ToastNotifier {
    app_id: HSTRING,
    next: AtomicU64,
    shown: Mutex<HashMap<NotificationHandle, ToastNotification>>,
    handler: Arc<Mutex<Option<ClickHandler>>>,
}

impl ToastNotifier {
    #[must_use]
    pub fn new(app_id: &str) -> Self {
        Self {
            app_id: HSTRING::from(app_id),
            next: AtomicU64::new(1),
            shown: Mutex::new(HashMap::new()),
            handler: Arc::default(),
        }
    }
}

impl Notifier for ToastNotifier {
    fn show(&self, n: &DesktopNotification) -> Result<NotificationHandle, NotifyError> {
        let body = n
            .body
            .as_deref()
            .map(|b| format!("<text>{}</text>", escape(b)))
            .unwrap_or_default();
        let xml = format!(
            "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text>{body}</binding></visual></toast>",
            escape(&n.title)
        );
        let doc = windows::Data::Xml::Dom::XmlDocument::new().map_err(failed)?;
        doc.LoadXml(&HSTRING::from(xml)).map_err(failed)?;
        let toast = ToastNotification::CreateToastNotification(&doc).map_err(failed)?;
        let room = n.room.clone();
        let handler = self.handler.clone();
        toast
            .Activated(&TypedEventHandler::new(move |_, _| {
                let handler = lock(&handler).clone();
                if let Some(handler) = handler {
                    handler(room.clone());
                }
                Ok(())
            }))
            .map_err(failed)?;
        let notifier =
            ToastNotificationManager::CreateToastNotifierWithId(&self.app_id).map_err(failed)?;
        notifier.Show(&toast).map_err(failed)?;
        let handle = NotificationHandle(self.next.fetch_add(1, Ordering::Relaxed));
        lock(&self.shown).insert(handle, toast);
        Ok(handle)
    }

    fn close(&self, handle: NotificationHandle) {
        let Some(toast) = lock(&self.shown).remove(&handle) else {
            return;
        };
        let hidden = ToastNotificationManager::CreateToastNotifierWithId(&self.app_id)
            .and_then(|notifier| notifier.Hide(&toast));
        if let Err(e) = hidden {
            log::debug!("hiding a toast failed: {e}");
        }
    }

    fn on_click(&self, handler: ClickHandler) {
        *lock(&self.handler) = Some(handler);
    }
}
