//! Notifications on Linux, over D-Bus.
//!
//! The first notification tries the xdg-desktop-portal `org.freedesktop.portal.Notification`
//! interface, which works inside a sandbox. When the portal is missing or refuses, it falls back
//! to `org.freedesktop.Notifications`, which every notification daemon serves. The choice holds
//! for the rest of the run. A thread per backend waits for the `ActionInvoked` signal and turns a
//! click on the default action into the click handler's room.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use futures_lite::StreamExt;
use gacast_core::RoomId;
use zbus::{Connection, OwnedVariant, Proxy, Variant, block_on};

use super::{ClickHandler, DesktopNotification, NotificationHandle, Notifier, NotifyError};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const PORTAL_IFACE: &str = "org.freedesktop.portal.Notification";
const FDO_DEST: &str = "org.freedesktop.Notifications";
const FDO_PATH: &str = "/org/freedesktop/Notifications";
const FDO_IFACE: &str = "org.freedesktop.Notifications";

/// The action a click on the notification's body sends.
const DEFAULT_ACTION: &str = "default";

/// Which service shows the notifications.
#[derive(Clone)]
enum Backend {
    Portal(Proxy<'static>),
    Fdo(Proxy<'static>),
}

/// How many notifications the click threads remember. The portal never says when one is
/// dismissed, so the oldest are forgotten instead: a click on one of them does nothing.
const REMEMBERED: usize = 64;

/// What the click threads and `close` look up.
#[derive(Default)]
struct Shown {
    /// Portal ids (`gacast-<n>`) and daemon ids, by handle.
    portal: HashMap<NotificationHandle, String>,
    fdo: HashMap<NotificationHandle, u32>,
    rooms: HashMap<NotificationHandle, RoomId>,
    /// Handles oldest first, to forget beyond `REMEMBERED`.
    order: VecDeque<NotificationHandle>,
}

impl Shown {
    /// Records `handle`'s room and forgets the oldest notifications beyond the cap.
    fn remember(&mut self, handle: NotificationHandle, room: RoomId) {
        self.rooms.insert(handle, room);
        self.order.push_back(handle);
        while self.order.len() > REMEMBERED {
            if let Some(old) = self.order.pop_front() {
                self.forget(old);
            }
        }
    }

    fn forget(&mut self, handle: NotificationHandle) {
        self.rooms.remove(&handle);
        self.portal.remove(&handle);
        self.fdo.remove(&handle);
        self.order.retain(|h| *h != handle);
    }
}

#[derive(Default)]
struct Shared {
    shown: Mutex<Shown>,
    handler: Mutex<Option<ClickHandler>>,
}

impl Shared {
    fn clicked(&self, handle: Option<NotificationHandle>) {
        let Some(handle) = handle else { return };
        let room = lock(&self.shown).rooms.get(&handle).cloned();
        let handler = lock(&self.handler).clone();
        if let (Some(room), Some(handler)) = (room, handler) {
            handler(room);
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// The portal, or the notification daemon, on the session bus.
pub struct DbusNotifier {
    /// `None` connects to the session bus on the first notification.
    conn: Mutex<Option<Connection>>,
    backend: OnceLock<Option<Backend>>,
    next: AtomicU64,
    shared: Arc<Shared>,
}

impl DbusNotifier {
    /// Connects to the session bus once the first notification shows.
    #[must_use]
    pub fn new() -> Self {
        Self {
            conn: Mutex::new(None),
            backend: OnceLock::new(),
            next: AtomicU64::new(1),
            shared: Arc::default(),
        }
    }

    /// Uses `conn`. Tests point it at a private bus.
    #[must_use]
    pub fn on_connection(conn: Connection) -> Self {
        let this = Self::new();
        *lock(&this.conn) = Some(conn);
        this
    }

    fn connection(&self) -> Result<Connection, NotifyError> {
        let mut conn = lock(&self.conn);
        if let Some(c) = conn.as_ref() {
            return Ok(c.clone());
        }
        let c = block_on(Connection::session()).map_err(|e| NotifyError::new(e.to_string()))?;
        *conn = Some(c.clone());
        Ok(c)
    }

    /// The backend in use, picked by the first notification: the portal if it takes one,
    /// otherwise the daemon.
    fn show_first(
        &self,
        handle: NotificationHandle,
        n: &DesktopNotification,
    ) -> Result<(), NotifyError> {
        let conn = self.connection()?;
        let mut first_error = None;
        let chosen = self.backend.get_or_init(|| {
            if let Ok(portal) = block_on(Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, PORTAL_IFACE))
            {
                match self.portal_show(&portal, handle, n) {
                    Ok(()) => {
                        listen_portal(portal.clone(), self.shared.clone());
                        first_error = Some(Ok(()));
                        return Some(Backend::Portal(portal));
                    }
                    Err(e) => log::info!("no notification portal, trying the daemon: {e}"),
                }
            }
            match block_on(Proxy::new(&conn, FDO_DEST, FDO_PATH, FDO_IFACE)) {
                Ok(fdo) => {
                    listen_fdo(fdo.clone(), self.shared.clone());
                    Some(Backend::Fdo(fdo))
                }
                Err(e) => {
                    first_error = Some(Err(NotifyError::new(e.to_string())));
                    None
                }
            }
        });
        match (first_error, chosen) {
            // The portal showed this one while it was picked.
            (Some(Ok(())), _) => Ok(()),
            (Some(Err(e)), _) => Err(e),
            (None, Some(backend)) => self.show_with(backend, handle, n),
            (None, None) => Err(NotifyError::new(
                "no notification service on the session bus",
            )),
        }
    }

    fn show_with(
        &self,
        backend: &Backend,
        handle: NotificationHandle,
        n: &DesktopNotification,
    ) -> Result<(), NotifyError> {
        match backend {
            Backend::Portal(p) => self.portal_show(p, handle, n),
            Backend::Fdo(p) => self.fdo_show(p, handle, n),
        }
    }

    fn portal_show(
        &self,
        portal: &Proxy<'static>,
        handle: NotificationHandle,
        n: &DesktopNotification,
    ) -> Result<(), NotifyError> {
        let id = format!("gacast-{}", handle.0);
        let mut map: HashMap<&str, Variant<'_>> = HashMap::new();
        map.insert("title", Variant::from(n.title.as_str()));
        if let Some(body) = &n.body {
            map.insert("body", Variant::from(body.as_str()));
        }
        map.insert("default-action", Variant::from(DEFAULT_ACTION));
        // Recorded first: a click can arrive before the call returns.
        {
            let mut shown = lock(&self.shared.shown);
            shown.portal.insert(handle, id.clone());
            shown.remember(handle, n.room.clone());
        }
        let r: Result<(), zbus::Error> =
            block_on(portal.call("AddNotification", &(id.as_str(), map)));
        if let Err(e) = r {
            lock(&self.shared.shown).forget(handle);
            return Err(NotifyError::new(e.to_string()));
        }
        Ok(())
    }

    fn fdo_show(
        &self,
        fdo: &Proxy<'static>,
        handle: NotificationHandle,
        n: &DesktopNotification,
    ) -> Result<(), NotifyError> {
        let hints: HashMap<&str, Variant<'_>> = HashMap::new();
        let actions = vec![DEFAULT_ACTION, ""];
        let body = n.body.as_deref().map(escape_markup).unwrap_or_default();
        // Held while the call runs, so the click thread finds the id once it knows it.
        let mut shown = lock(&self.shared.shown);
        let id: u32 = block_on(fdo.call(
            "Notify",
            &(
                "gacast",
                0u32,
                "",
                n.title.as_str(),
                body.as_str(),
                actions,
                hints,
                -1i32,
            ),
        ))
        .map_err(|e| NotifyError::new(e.to_string()))?;
        shown.fdo.insert(handle, id);
        shown.remember(handle, n.room.clone());
        Ok(())
    }
}

/// Escapes HTML/Pango markup metacharacters for `org.freedesktop.Notifications`, whose `body`
/// field is interpreted as markup by daemons advertising `body-markup`.
fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

impl Default for DbusNotifier {
    fn default() -> Self {
        Self::new()
    }
}

impl Notifier for DbusNotifier {
    fn show(&self, n: &DesktopNotification) -> Result<NotificationHandle, NotifyError> {
        let handle = NotificationHandle(self.next.fetch_add(1, Ordering::Relaxed));
        match self.backend.get() {
            Some(Some(backend)) => self.show_with(backend, handle, n)?,
            Some(None) => {
                return Err(NotifyError::new(
                    "no notification service on the session bus",
                ));
            }
            None => self.show_first(handle, n)?,
        }
        Ok(handle)
    }

    fn close(&self, handle: NotificationHandle) {
        let Some(Some(backend)) = self.backend.get() else {
            return;
        };
        let (portal, fdo) = {
            let mut shown = lock(&self.shared.shown);
            let ids = (shown.portal.remove(&handle), shown.fdo.remove(&handle));
            shown.forget(handle);
            ids
        };
        let r: Result<(), zbus::Error> = match (backend, portal, fdo) {
            (Backend::Portal(p), Some(id), _) => {
                block_on(p.call("RemoveNotification", &(id.as_str(),)))
            }
            (Backend::Fdo(p), _, Some(id)) => block_on(p.call("CloseNotification", &(id,))),
            _ => Ok(()),
        };
        if let Err(e) = r {
            log::debug!("closing a notification failed: {e}");
        }
    }

    fn on_click(&self, handler: ClickHandler) {
        *lock(&self.shared.handler) = Some(handler);
    }
}

/// Waits for portal clicks: `ActionInvoked(s id, s action, av parameter)`.
fn listen_portal(portal: Proxy<'static>, shared: Arc<Shared>) {
    spawn_listener(async move {
        let mut signals = portal.receive_signal("ActionInvoked").await?;
        while let Some(msg) = signals.next().await {
            let Ok((id, action, _)) = msg
                .body()
                .deserialize::<(String, String, Vec<OwnedVariant>)>()
            else {
                continue;
            };
            if action != DEFAULT_ACTION {
                continue;
            }
            let handle = lock(&shared.shown)
                .portal
                .iter()
                .find(|(_, v)| **v == id)
                .map(|(h, _)| *h);
            shared.clicked(handle);
        }
        Ok(())
    });
}

/// Waits for daemon clicks: `ActionInvoked(u id, s action_key)`.
fn listen_fdo(fdo: Proxy<'static>, shared: Arc<Shared>) {
    spawn_listener(async move {
        let mut signals = fdo.receive_signal("ActionInvoked").await?;
        while let Some(msg) = signals.next().await {
            let Ok((id, action)) = msg.body().deserialize::<(u32, String)>() else {
                continue;
            };
            if action != DEFAULT_ACTION {
                continue;
            }
            let handle = lock(&shared.shown)
                .fdo
                .iter()
                .find(|(_, v)| **v == id)
                .map(|(h, _)| *h);
            shared.clicked(handle);
        }
        Ok(())
    });
}

/// Runs `listen` on a thread of its own, which it blocks until the connection ends.
fn spawn_listener(listen: impl Future<Output = zbus::Result<()>> + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("gacast-notify".into())
        .spawn(move || {
            if let Err(e) = block_on(listen) {
                log::info!("notification clicks are not heard: {e}");
            }
        });
    if let Err(e) = spawned {
        log::info!("notification clicks are not heard: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shown_forgets_the_oldest_beyond_the_cap() {
        let mut shown = Shown::default();
        let room = RoomId::new("!a:example.org").unwrap();
        for n in 0..(REMEMBERED as u64 + 10) {
            let handle = NotificationHandle(n);
            shown.portal.insert(handle, format!("gacast-{n}"));
            shown.remember(handle, room.clone());
        }
        assert_eq!(shown.rooms.len(), REMEMBERED);
        assert_eq!(shown.portal.len(), REMEMBERED);
        assert_eq!(shown.order.len(), REMEMBERED);
        assert!(!shown.rooms.contains_key(&NotificationHandle(0)));
        let newest = NotificationHandle(REMEMBERED as u64 + 9);
        assert!(shown.rooms.contains_key(&newest));
        shown.forget(newest);
        assert_eq!(shown.order.len(), REMEMBERED - 1);
    }

    #[test]
    fn escape_markup_neutralizes_pango_and_html_tags() {
        assert_eq!(
            escape_markup(r#"<a href="http://evil">click & 'run'</a>"#),
            "&lt;a href=&quot;http://evil&quot;&gt;click &amp; &apos;run&apos;&lt;/a&gt;"
        );
    }
}
