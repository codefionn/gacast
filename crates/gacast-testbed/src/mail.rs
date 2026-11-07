//! Reads the mail that Mailpit caught for the email sign-up stack, and finds the
//! validation link Synapse puts in it.

use std::time::{Duration, Instant};

use serde::Deserialize;
use url::Url;

use crate::{Error, Result};

const POLL: Duration = Duration::from_millis(250);

#[derive(Deserialize)]
struct Search {
    messages: Vec<Summary>,
}

#[derive(Deserialize)]
struct Summary {
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "To", default)]
    to: Option<Vec<Address>>,
}

#[derive(Deserialize)]
struct Address {
    #[serde(rename = "Address")]
    address: String,
}

/// One caught mail.
#[derive(Clone, Debug, Deserialize)]
pub struct Message {
    #[serde(rename = "ID")]
    pub id: String,
    #[serde(rename = "Subject", default)]
    pub subject: String,
    #[serde(rename = "Text", default)]
    pub text: String,
    #[serde(rename = "HTML", default)]
    pub html: String,
}

impl Summary {
    fn is_to(&self, address: &str) -> bool {
        self.to
            .iter()
            .flatten()
            .any(|a| a.address.eq_ignore_ascii_case(address))
    }
}

/// Ids of the mails to `address`, newest first. Mailpit's `to:` search matches parts of
/// addresses too, so the exact address is checked here.
async fn ids_to(http: &reqwest::Client, mailpit: &Url, address: &str) -> Result<Vec<String>> {
    let mut url = mailpit.join("api/v1/search")?;
    url.query_pairs_mut()
        .append_pair("query", &format!("to:\"{address}\""))
        .append_pair("limit", "1000");
    let found: Search = http
        .get(url)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(found
        .messages
        .into_iter()
        .filter(|m| m.is_to(address))
        .map(|m| m.id)
        .collect())
}

/// How many mails Mailpit caught for `address`.
pub async fn count_to(http: &reqwest::Client, mailpit: &Url, address: &str) -> Result<usize> {
    Ok(ids_to(http, mailpit, address).await?.len())
}

/// The newest mail to `address`, waiting for one at most `timeout`.
pub async fn newest_to(
    http: &reqwest::Client,
    mailpit: &Url,
    address: &str,
    timeout: Duration,
) -> Result<Message> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(id) = ids_to(http, mailpit, address).await?.into_iter().next() {
            let url = mailpit.join(&format!("api/v1/message/{id}"))?;
            return Ok(http
                .get(url)
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?);
        }
        if Instant::now() >= deadline {
            return Err(Error::Timeout(format!(
                "no mail to {address} reached Mailpit within {}s",
                timeout.as_secs()
            )));
        }
        tokio::time::sleep(POLL).await;
    }
}

/// The first link in `message` that submits an email validation token. The text part is
/// searched first; the HTML part has `&amp;` in its links.
pub fn validation_link(message: &Message) -> Option<Url> {
    let html = message.html.replace("&amp;", "&");
    [message.text.as_str(), html.as_str()]
        .into_iter()
        .flat_map(|body| body.split(|c: char| c.is_whitespace() || "\"'<>".contains(c)))
        .filter(|word| word.starts_with("http://") || word.starts_with("https://"))
        .find(|word| word.contains("submit_token"))
        .and_then(|word| Url::parse(word).ok())
}

/// `link` with the scheme, host and port of `homeserver`, so the host can open a link that
/// names Synapse by its public base URL.
pub fn on_homeserver(link: &Url, homeserver: &Url) -> Url {
    let mut out = homeserver.clone();
    out.set_path(link.path());
    out.set_query(link.query());
    out.set_fragment(None);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: &str, html: &str) -> Message {
        Message {
            id: "1".into(),
            subject: String::new(),
            text: text.into(),
            html: html.into(),
        }
    }

    #[test]
    fn the_submit_token_link_is_found_in_text_or_html() {
        let text = "Hello,\r\n\r\nclick here:\r\n\r\nhttp://127.0.0.1:7000/_matrix/client/unstable/registration/email/submit_token?token=abc&client_secret=s3c&sid=9\r\n\r\nIf this was not you...";
        let link = validation_link(&message(text, "")).unwrap();
        assert_eq!(
            link.path(),
            "/_matrix/client/unstable/registration/email/submit_token"
        );
        assert_eq!(link.query(), Some("token=abc&client_secret=s3c&sid=9"));

        let html = r#"<a href="http://h/_synapse/client/email/submit_token?token=a&amp;sid=2">confirm</a>"#;
        let link = validation_link(&message("no link here http://other/", html)).unwrap();
        assert_eq!(link.query(), Some("token=a&sid=2"));
        assert!(validation_link(&message("http://h/other", "")).is_none());
    }

    #[test]
    fn links_move_onto_the_host_reachable_homeserver() {
        let link = Url::parse("https://synapse.test/_matrix/x/submit_token?token=a&sid=1").unwrap();
        let hs = Url::parse("http://127.0.0.1:4321/").unwrap();
        assert_eq!(
            on_homeserver(&link, &hs).as_str(),
            "http://127.0.0.1:4321/_matrix/x/submit_token?token=a&sid=1"
        );
    }

    #[test]
    fn only_the_exact_address_counts() {
        let s: Search = serde_json::from_str(
            r#"{"messages":[{"ID":"a","To":[{"Name":"","Address":"Bob@Example.test"}]},
                {"ID":"b","To":[{"Name":"","Address":"xbob@example.test"}]},
                {"ID":"c","To":null}]}"#,
        )
        .unwrap();
        let hits: Vec<_> = s
            .messages
            .iter()
            .filter(|m| m.is_to("bob@example.test"))
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(hits, ["a"]);
    }
}
