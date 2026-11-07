//! A stand-in for the system browser, for tests only.
//!
//! [`FormBrowser`] keeps cookies, follows redirects by hand and submits the
//! HTML forms it meets (MAS login, registration, consent and device-code
//! pages, the Dex login form) with a username and password. When a redirect
//! leaves the stack, for example to the app's loopback listener, it requests
//! that URL once so the app receives it and returns it.

use std::collections::HashMap;
use std::time::Duration;

use scraper::{ElementRef, Html, Selector};
use url::Url;

use crate::{Error, Result};

const MAX_STEPS: usize = 40;
/// How long to wait for the account to exist on Synapse before the final
/// redirect is requested. The redirect goes out even when it never shows.
const USER_WAIT: Duration = Duration::from_secs(10);
const USER_POLL: Duration = Duration::from_millis(100);

/// What a finished browser run ended on.
#[derive(Clone, Debug)]
pub struct Outcome {
    /// The redirect target outside the stack, usually the app's loopback URL.
    pub final_url: Url,
    /// True when the request to `final_url` got a success response, that is
    /// when something was listening.
    pub delivered: bool,
    /// One line per request, for diagnosing a failed flow.
    pub steps: Vec<String>,
}

pub struct FormBrowser {
    http: reqwest::Client,
    service_ports: Vec<u16>,
    provider: Option<String>,
    register: bool,
    device_code: Option<String>,
    user_check: Option<UserCheck>,
}

/// Where to ask whether an account exists.
#[derive(Clone, Debug)]
struct UserCheck {
    homeserver: Url,
    server_name: String,
}

/// Where a browser run ends.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// On a redirect that leaves the stack.
    Redirect,
    /// On MAS's "device authorized" page.
    DevicePage,
    /// On the first page without a form, whatever it says.
    Page,
}

#[derive(Debug, PartialEq)]
enum Next {
    Get(Url),
    Post(Url, Vec<(String, String)>),
}

impl FormBrowser {
    /// `service_ports` are the loopback ports of the stack. A redirect to any
    /// other loopback port is taken to be the app and ends the flow.
    pub fn new(service_ports: Vec<u16>) -> Result<FormBrowser> {
        let http = reqwest::Client::builder()
            .no_proxy()
            .cookie_store(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(FormBrowser {
            http,
            service_ports,
            provider: None,
            register: false,
            device_code: None,
            user_check: None,
        })
    }

    /// Before the final redirect is handed to the app, wait (at most ten
    /// seconds) until the signed-in user's profile exists on `homeserver`.
    /// MAS creates the account on Synapse from a background job right after
    /// the sign-in, and an instant token request would beat it.
    pub fn with_user_check(mut self, homeserver: Url, server_name: impl Into<String>) -> Self {
        self.user_check = Some(UserCheck {
            homeserver,
            server_name: server_name.into(),
        });
        self
    }

    /// On a page that offers several identity providers, click the one whose
    /// name contains `name`, for example "Dex".
    pub fn with_provider(mut self, name: impl Into<String>) -> Self {
        self.provider = Some(name.into());
        self
    }

    /// On a login page, follow the link to account registration.
    pub fn with_registration(mut self) -> Self {
        self.register = true;
        self
    }

    /// The user code to type into a device-code page.
    pub fn with_device_code(mut self, code: impl Into<String>) -> Self {
        self.device_code = Some(code.into());
        self
    }

    /// Open `start`, fill and submit forms until a redirect leaves the stack.
    pub async fn complete(&self, start: Url, username: &str, password: &str) -> Result<Outcome> {
        self.run(start, username, password, End::Redirect).await
    }

    /// Open a page whose flow ends inside the stack, such as the homeserver's confirmation
    /// page of a user-interactive auth stage. The flow ends on the first page without a
    /// form, and `final_url` is that page. The last step holds its text.
    pub async fn complete_page(
        &self,
        start: Url,
        username: &str,
        password: &str,
    ) -> Result<Outcome> {
        self.run(start, username, password, End::Page).await
    }

    /// Open a device-grant verification URI and confirm it. The flow ends on
    /// the first page without a form (MAS's "device authorized" page), and
    /// `final_url` is that page.
    pub async fn complete_device(
        &self,
        verification_uri: Url,
        username: &str,
        password: &str,
    ) -> Result<Outcome> {
        self.run(verification_uri, username, password, End::DevicePage)
            .await
    }

    async fn run(&self, start: Url, username: &str, password: &str, end: End) -> Result<Outcome> {
        let mut steps = Vec::new();
        let mut next = Next::Get(start);
        let mut posts: HashMap<String, usize> = HashMap::new();
        for _ in 0..MAX_STEPS {
            let resp = match &next {
                Next::Get(u) => {
                    steps.push(format!("GET {u}"));
                    self.http.get(u.clone()).send().await?
                }
                Next::Post(u, fields) => {
                    let n = posts.entry(u.to_string()).or_default();
                    *n += 1;
                    steps.push(format!("POST {u} {:?}", field_names(fields)));
                    if *n > 3 {
                        return Err(stuck("the same form was rejected three times", &steps, ""));
                    }
                    self.http.post(u.clone()).form(fields).send().await?
                }
            };
            let url = resp.url().clone();
            let status = resp.status();
            if status.is_redirection() {
                let loc = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(|| stuck("redirect without Location", &steps, ""))?;
                let target = url.join(loc)?;
                if self.leaves_stack(&target) {
                    return self.deliver(target, steps, username).await;
                }
                next = Next::Get(target);
                continue;
            }
            let body = resp.text().await?;
            if !status.is_success() {
                return Err(stuck(
                    &format!("{status} from {url}"),
                    &steps,
                    &page_text(&body),
                ));
            }
            match self.decide(&body, &url, username, password) {
                Ok(n) => {
                    if let Next::Get(u) = &n
                        && self.leaves_stack(u)
                    {
                        return self.deliver(u.clone(), steps, username).await;
                    }
                    next = n;
                }
                Err(Stop::NoForm) if end != End::Redirect => {
                    let text = page_text(&body);
                    steps.push(format!("done on {url}: {text}"));
                    if end == End::DevicePage && !is_device_success(&text) {
                        return Err(stuck("not the device success page", &steps, &text));
                    }
                    return Ok(Outcome {
                        final_url: url,
                        delivered: false,
                        steps,
                    });
                }
                Err(Stop::NoForm) => {
                    return Err(stuck("no form to submit", &steps, &page_text(&body)));
                }
                Err(Stop::Other(why)) => return Err(stuck(&why, &steps, &page_text(&body))),
            }
        }
        Err(stuck("too many steps", &steps, ""))
    }

    fn leaves_stack(&self, u: &Url) -> bool {
        match u.scheme() {
            "http" | "https" => {}
            _ => return true,
        }
        let loopback = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        loopback
            && u.port_or_known_default()
                .is_some_and(|p| !self.service_ports.contains(&p))
    }

    async fn deliver(&self, target: Url, steps: Vec<String>, username: &str) -> Result<Outcome> {
        if let Some(check) = &self.user_check {
            // A sign-in through an upstream provider names the account after
            // the provider's user, not the name typed here.
            let localpart = if self.provider.is_some() {
                crate::stacks::DEX_USERNAME
            } else {
                username
            };
            wait_for_user(&self.http, check, localpart, USER_WAIT).await;
        }
        let delivered = if matches!(target.scheme(), "http" | "https") {
            match self.http.get(target.clone()).send().await {
                Ok(r) => r.status().is_success(),
                Err(_) => false,
            }
        } else {
            false
        };
        Ok(Outcome {
            final_url: target,
            delivered,
            steps,
        })
    }

    /// Pick the next request for an HTML page.
    fn decide(
        &self,
        body: &str,
        base: &Url,
        username: &str,
        password: &str,
    ) -> std::result::Result<Next, Stop> {
        let doc = Html::parse_document(body);
        let form_sel = Selector::parse("form").expect("selector");
        let link_sel = Selector::parse("a[href]").expect("selector");
        let forms: Vec<ElementRef> = doc.select(&form_sel).collect();

        // MAS renders its registration form with JavaScript. The script
        // posts an ordinary form to the page's own URL, so do the same.
        let island = Selector::parse("#register-form[data-csrf-token]").expect("selector");
        if let Some(el) = doc.select(&island).next() {
            let csrf = el.value().attr("data-csrf-token").unwrap_or_default();
            let tos = el
                .value()
                .attr("data-branding")
                .and_then(|b| serde_json::from_str::<serde_json::Value>(b).ok())
                .is_some_and(|b| b["tos_uri"].is_string());
            let mut fields = vec![
                ("csrf".to_string(), csrf.to_string()),
                ("username".to_string(), username.to_string()),
                ("password".to_string(), password.to_string()),
                ("password_confirm".to_string(), password.to_string()),
            ];
            if tos {
                fields.push(("accept_terms".to_string(), "on".to_string()));
            }
            return Ok(Next::Post(base.clone(), fields));
        }

        if let Some(name) = &self.provider {
            let name = name.to_lowercase();
            for f in &forms {
                if text_of(*f).to_lowercase().contains(&name) && !has_password(*f) {
                    return self.submit(*f, base, username, password, Some(&name));
                }
            }
            for a in doc.select(&link_sel) {
                if text_of(a).to_lowercase().contains(&name) {
                    return join(base, a.value().attr("href").unwrap_or_default());
                }
            }
        }
        if self.register
            && let Some(a) = doc.select(&link_sel).find(|a| {
                a.value()
                    .attr("href")
                    .is_some_and(|h| h.contains("register"))
            })
        {
            let already_registering = forms.iter().any(|f| has_field(*f, "password_confirm"));
            if !already_registering {
                return join(base, a.value().attr("href").unwrap_or_default());
            }
        }
        let pick = forms
            .iter()
            .find(|f| has_password(**f))
            .or_else(|| forms.iter().find(|f| has_field(**f, "code")))
            .or_else(|| {
                forms
                    .iter()
                    .find(|f| choose_button(**f, None).is_some() || has_inputs(**f))
            });
        match pick {
            Some(f) => self.submit(*f, base, username, password, None),
            None => Err(Stop::NoForm),
        }
    }

    fn submit(
        &self,
        form: ElementRef,
        base: &Url,
        username: &str,
        password: &str,
        button_hint: Option<&str>,
    ) -> std::result::Result<Next, Stop> {
        let input_sel = Selector::parse("input, select, textarea").expect("selector");
        let mut fields: Vec<(String, String)> = Vec::new();
        for el in form.select(&input_sel) {
            let v = el.value();
            let Some(name) = v.attr("name") else { continue };
            let ty = v.attr("type").unwrap_or("text").to_lowercase();
            let value = v.attr("value").unwrap_or_default();
            let lname = name.to_lowercase();
            let filled = match ty.as_str() {
                "hidden" => Some(value.to_string()),
                "password" => Some(password.to_string()),
                "submit" | "button" | "image" | "reset" | "file" => None,
                "checkbox" | "radio" => (v.attr("checked").is_some()
                    || (ty == "checkbox"
                        && (v.attr("required").is_some()
                            || lname.contains("terms")
                            || lname.contains("accept"))))
                .then(|| {
                    if value.is_empty() {
                        "on".to_string()
                    } else {
                        value.to_string()
                    }
                }),
                _ => {
                    // MAS fills the device code box from the URL with a script.
                    let from_url = base
                        .query_pairs()
                        .find(|(k, _)| k == "code")
                        .map(|(_, v)| v.into_owned());
                    if lname == "code" && (self.device_code.is_some() || from_url.is_some()) {
                        self.device_code.clone().or(from_url)
                    } else if lname.contains("code") {
                        Some(value.to_string())
                    } else {
                        Some(username.to_string())
                    }
                }
            };
            if let Some(f) = filled {
                fields.push((name.to_string(), f));
            }
        }
        if let Some((n, v)) = choose_button(form, button_hint)
            && !n.is_empty()
        {
            fields.push((n, v));
        }
        let action = form.value().attr("action").unwrap_or_default();
        let target = if action.is_empty() {
            base.clone()
        } else {
            base.join(action).map_err(|e| Stop::Other(e.to_string()))?
        };
        let method = form.value().attr("method").unwrap_or("get").to_lowercase();
        if method == "post" {
            Ok(Next::Post(target, fields))
        } else {
            let mut u = target;
            u.query_pairs_mut().clear().extend_pairs(fields);
            Ok(Next::Get(u))
        }
    }
}

fn join(base: &Url, href: &str) -> std::result::Result<Next, Stop> {
    base.join(href)
        .map(Next::Get)
        .map_err(|e| Stop::Other(e.to_string()))
}

#[derive(Debug)]
enum Stop {
    NoForm,
    Other(String),
}

fn field_names(fields: &[(String, String)]) -> Vec<&str> {
    fields.iter().map(|(n, _)| n.as_str()).collect()
}

fn text_of(el: ElementRef) -> String {
    let mut t = el.text().collect::<Vec<_>>().join(" ");
    let btn = Selector::parse("input[type=submit], button").expect("selector");
    for b in el.select(&btn) {
        if let Some(v) = b.value().attr("value") {
            t.push(' ');
            t.push_str(v);
        }
    }
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn has_password(form: ElementRef) -> bool {
    let sel = Selector::parse("input[type=password]").expect("selector");
    form.select(&sel).next().is_some()
}

fn has_field(form: ElementRef, name: &str) -> bool {
    let sel = Selector::parse("input[name]").expect("selector");
    form.select(&sel)
        .any(|i| i.value().attr("name") == Some(name))
}

fn has_inputs(form: ElementRef) -> bool {
    let sel = Selector::parse("input[type=text], input[type=email]").expect("selector");
    form.select(&sel).next().is_some()
}

const AFFIRM: &[&str] = &[
    "continue",
    "allow",
    "approve",
    "authorize",
    "sign in",
    "log in",
    "login",
    "register",
    "submit",
    "confirm",
    "accept",
    "next",
    "create",
];
const REFUSE: &[&str] = &[
    "deny", "cancel", "decline", "reject", "back", "logout", "sign out", "refuse",
];

/// The submit button to press, as a `(name, value)` pair to send along.
/// `None` when the form has no acceptable button.
fn choose_button(form: ElementRef, hint: Option<&str>) -> Option<(String, String)> {
    let sel = Selector::parse("button, input[type=submit]").expect("selector");
    let mut best: Option<(i32, (String, String))> = None;
    for b in form.select(&sel) {
        let v = b.value();
        if v.name() == "button" && v.attr("type").is_some_and(|t| t != "submit") {
            continue;
        }
        let label = if v.name() == "input" {
            v.attr("value").unwrap_or_default().to_string()
        } else {
            b.text().collect::<Vec<_>>().join(" ")
        }
        .to_lowercase();
        let label = label.trim();
        let mut score = 1;
        if REFUSE.iter().any(|w| label.contains(w)) {
            continue;
        }
        if AFFIRM.iter().any(|w| label.contains(w)) {
            score += 1;
        }
        if hint.is_some_and(|h| label.contains(h)) {
            score += 3;
        }
        let pair = (
            v.attr("name").unwrap_or_default().to_string(),
            v.attr("value").unwrap_or_default().to_string(),
        );
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, pair));
        }
    }
    best.map(|(_, p)| p)
}

/// Polls the profile of `@localpart` until Synapse knows it, or `cap` passes.
async fn wait_for_user(http: &reqwest::Client, check: &UserCheck, localpart: &str, cap: Duration) {
    let Ok(mut url) = check.homeserver.join("_matrix/client/v3/profile/") else {
        return;
    };
    if let Ok(mut parts) = url.path_segments_mut() {
        parts.pop_if_empty();
        parts.push(&format!("@{localpart}:{}", check.server_name));
    }
    let deadline = std::time::Instant::now() + cap;
    loop {
        if let Ok(r) = http.get(url.clone()).send().await
            && r.status().is_success()
        {
            return;
        }
        if std::time::Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep(USER_POLL).await;
    }
}

/// MAS's page after a device was authorized: "Access granted ... You can
/// close this window." Any other page without a form is an error page.
fn is_device_success(text: &str) -> bool {
    text.to_lowercase().contains("access granted")
}

pub(crate) fn page_text(body: &str) -> String {
    let doc = Html::parse_document(body);
    let sel = Selector::parse("body").expect("selector");
    let t = doc
        .select(&sel)
        .next()
        .map(|b| b.text().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    t.chars().take(400).collect()
}

fn stuck(why: &str, steps: &[String], page: &str) -> Error {
    Error::Other(format!(
        "form browser stuck: {why}\nsteps:\n  {}\npage: {page}",
        steps.join("\n  ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn browser() -> FormBrowser {
        FormBrowser::new(vec![9000]).unwrap()
    }

    fn base() -> Url {
        Url::parse("http://127.0.0.1:9000/login").unwrap()
    }

    #[test]
    fn fills_login_form() {
        let html = r#"<form method="post" action="/login">
            <input type="hidden" name="csrf" value="t0k">
            <input name="username"><input type="password" name="password">
            <button type="submit">Continue</button></form>"#;
        let Next::Post(u, f) = browser().decide(html, &base(), "al", "pw").unwrap() else {
            panic!("expected a post");
        };
        assert_eq!(u.path(), "/login");
        let f: HashMap<_, _> = f.into_iter().collect();
        assert_eq!(f["csrf"], "t0k");
        assert_eq!(f["username"], "al");
        assert_eq!(f["password"], "pw");
    }

    #[test]
    fn consent_skips_deny_button() {
        let html = r#"<form method="post"><button name="choice" value="deny">Deny</button>
            <button name="choice" value="ok">Continue</button></form>"#;
        let Next::Post(_, f) = browser().decide(html, &base(), "a", "b").unwrap() else {
            panic!("expected a post");
        };
        assert_eq!(f, vec![("choice".to_string(), "ok".to_string())]);
    }

    #[test]
    fn provider_button_is_picked() {
        let html = r#"<form method="post" action="/up/1"><button>Continue with Dex</button></form>
            <form method="post" action="/login"><input type="password" name="password">
            <button>Continue</button></form>"#;
        let b = browser().with_provider("Dex");
        let Next::Post(u, _) = b.decide(html, &base(), "a", "b").unwrap() else {
            panic!("expected a post");
        };
        assert_eq!(u.path(), "/up/1");
    }

    #[test]
    fn registration_link_is_followed_on_request() {
        let html = r#"<a href="/register">Create an account</a>
            <form method="post"><input type="password" name="password"><button>Continue</button></form>"#;
        let b = browser().with_registration();
        assert_eq!(
            b.decide(html, &base(), "a", "b").unwrap(),
            Next::Get(Url::parse("http://127.0.0.1:9000/register").unwrap())
        );
    }

    #[test]
    fn only_the_access_granted_page_ends_a_device_flow() {
        let ok = page_text(
            "<body><h1>Access granted</h1><p>You granted access to gacast testbed. You can close this window.</p></body>",
        );
        assert!(is_device_success(&ok), "{ok}");
        let bad =
            page_text("<body><h1>Something went wrong</h1><p>The code is not valid.</p></body>");
        assert!(!is_device_success(&bad), "{bad}");
        assert!(!is_device_success(""));
    }

    /// A tiny HTTP server that answers 404 until `after` requests came in,
    /// then 200. Returns its port and the request counter.
    async fn profile_server(after: usize) -> (u16, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(AtomicUsize::new(0));
        let counter = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let (status, body) = if n > after {
                    ("200 OK", "{}")
                } else {
                    ("404 Not Found", "{\"errcode\":\"M_NOT_FOUND\"}")
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(reply.as_bytes()).await;
            }
        });
        (port, seen)
    }

    fn check(port: u16) -> UserCheck {
        UserCheck {
            homeserver: Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap(),
            server_name: "synapse.test".into(),
        }
    }

    #[tokio::test]
    async fn delivery_waits_for_the_user_and_not_longer() {
        use std::sync::atomic::Ordering;
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        // The user shows up on the third look: no fixed pause, just polling.
        let (port, seen) = profile_server(2).await;
        let started = std::time::Instant::now();
        wait_for_user(&http, &check(port), "bob", Duration::from_secs(10)).await;
        assert_eq!(seen.load(Ordering::SeqCst), 3);
        assert!(started.elapsed() < Duration::from_secs(2));

        // A user that never shows up ends at the cap.
        let (port, seen) = profile_server(usize::MAX).await;
        let started = std::time::Instant::now();
        wait_for_user(&http, &check(port), "bob", Duration::from_millis(400)).await;
        assert!(seen.load(Ordering::SeqCst) >= 2);
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn loopback_detection() {
        let b = browser();
        assert!(!b.leaves_stack(&Url::parse("http://127.0.0.1:9000/x").unwrap()));
        assert!(b.leaves_stack(&Url::parse("http://127.0.0.1:41234/callback?code=1").unwrap()));
        assert!(b.leaves_stack(&Url::parse("element://callback").unwrap()));
        assert!(!b.leaves_stack(&Url::parse("http://synapse:8008/").unwrap()));
    }
}
