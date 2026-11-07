//! The emails and phone numbers of the account (`/account/3pid`), and adding an email through
//! the spec'd link flow.

use std::sync::Mutex;

use gacast_core::{AccountId, Event, Medium, PendingOp, ThreePid};
use matrix_sdk::{
    Client,
    ruma::{
        ClientSecret, OwnedClientSecret, OwnedSessionId, UInt,
        api::client::discovery::get_authorization_server_metadata::v1::AccountManagementActionData,
        thirdparty,
    },
};
use zeroize::Zeroizing;

use crate::{
    deactivate::password_auth,
    error::{Error, Result},
    service::EventSink,
};

/// The email being added: the secret and session the server's link belongs to. Kept here, not
/// in core, since the secret proves the link was clicked.
#[derive(Default)]
pub(crate) struct PendingEmail(Mutex<Option<(OwnedClientSecret, OwnedSessionId)>>);

impl PendingEmail {
    fn set(&self, v: Option<(OwnedClientSecret, OwnedSessionId)>) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = v;
    }

    fn get(&self) -> Option<(OwnedClientSecret, OwnedSessionId)> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub(crate) fn clear(&self) {
        self.set(None);
    }
}

fn medium(m: &thirdparty::Medium) -> Option<Medium> {
    match m {
        thirdparty::Medium::Email => Some(Medium::Email),
        thirdparty::Medium::Msisdn => Some(Medium::Phone),
        _ => None,
    }
}

/// Reads the account's emails and phone numbers and sends `ThreePidsLoaded`.
pub(crate) async fn load(client: &Client, sink: &dyn EventSink) -> Result<()> {
    // The list names its account, so a load that ends after an account switch is dropped.
    let account = AccountId::new(
        client
            .user_id()
            .map(ToString::to_string)
            .unwrap_or_default(),
    )?;
    let list = client
        .account()
        .get_3pids()
        .await?
        .threepids
        .into_iter()
        .filter_map(|t| {
            Some(ThreePid {
                medium: medium(&t.medium)?,
                address: t.address,
            })
        })
        .collect();
    sink.send(Event::ThreePidsLoaded { account, list });
    Ok(())
}

/// Removes `id` from the account, then reads the list again.
pub(crate) async fn remove(client: &Client, sink: &dyn EventSink, id: &ThreePid) -> Result<()> {
    let m = match id.medium {
        Medium::Email => thirdparty::Medium::Email,
        Medium::Phone => thirdparty::Medium::Msisdn,
    };
    client.account().delete_3pid(&id.address, m, None).await?;
    load(client, sink).await
}

/// Asks the homeserver to mail a link to `email` and sends `EmailTokenSent` once it did.
pub(crate) async fn request_token(
    client: &Client,
    sink: &dyn EventSink,
    pending: &PendingEmail,
    email: &str,
) -> Result<()> {
    let secret = ClientSecret::new();
    let r = client
        .account()
        .request_3pid_email_token(&secret, email, UInt::new(1).unwrap_or_default())
        .await?;
    pending.set(Some((secret, r.sid)));
    sink.send(Event::EmailTokenSent {
        email: email.to_owned(),
    });
    Ok(())
}

/// Adds the mailed address after the user clicked the link, with `password` for the
/// user-interactive auth the server asks for. Reads the list again.
pub(crate) async fn add_email(
    client: &Client,
    sink: &dyn EventSink,
    pending: &PendingEmail,
    password: &Zeroizing<String>,
) -> Result<()> {
    let (secret, sid) = pending
        .get()
        .ok_or_else(|| Error::other("err.email_not_requested"))?;
    let account = client.account();
    let err = match account.add_3pid(&secret, &sid, None).await {
        Ok(_) => return done(client, sink, pending).await,
        Err(e) => e,
    };
    let Some(info) = err.as_uiaa_response() else {
        return Err(err.into());
    };
    let auth = password_auth(client, info, password)
        .ok_or_else(|| Error::other("err.deactivate_no_password"))?;
    match account.add_3pid(&secret, &sid, Some(auth)).await {
        Ok(_) => done(client, sink, pending).await,
        Err(e) if e.as_uiaa_response().is_some() => Err(Error::other("err.wrong_password")),
        Err(e) => Err(e.into()),
    }
}

async fn done(client: &Client, sink: &dyn EventSink, pending: &PendingEmail) -> Result<()> {
    pending.clear();
    load(client, sink).await
}

/// Sends the browser to the authorization server's profile page, which keeps an OAuth
/// account's emails.
pub(crate) async fn manage(client: &Client, sink: &dyn EventSink) -> Result<()> {
    let meta = client.oauth().cached_server_metadata().await?;
    let url = meta
        .account_management_url_with_action(AccountManagementActionData::Profile)
        .ok_or_else(|| Error::other("err.no_account_page"))?;
    sink.send(Event::AccountPageUrl {
        op: PendingOp::LoadThreePids,
        url: url.into(),
    });
    Ok(())
}
