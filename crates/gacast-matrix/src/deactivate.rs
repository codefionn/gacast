//! Deactivating the account: password confirmation through user-interactive auth for an
//! account the homeserver keeps, the authorization server's page for an OAuth account.

use gacast_core::{Event, PendingOp};
use matrix_sdk::{
    Client,
    ruma::api::client::{
        discovery::get_authorization_server_metadata::v1::AccountManagementActionData,
        uiaa::{self, AuthType, UiaaInfo},
    },
};
use zeroize::Zeroizing;

use crate::{
    error::{Error, Result},
    service::EventSink,
};

/// The password answer to the user-interactive auth `info` asked for. `None` when the server
/// offers no password stage.
pub(crate) fn password_auth(
    client: &Client,
    info: &UiaaInfo,
    password: &str,
) -> Option<uiaa::AuthData> {
    let me = client.user_id()?;
    if !info.flows.iter().any(|f| f.stages == [AuthType::Password]) {
        return None;
    }
    let mut auth = uiaa::Password::new(
        uiaa::UserIdentifier::Matrix(uiaa::MatrixUserIdentifier::new(me.localpart().to_owned())),
        password.to_owned(),
    );
    auth.session = info.session.clone();
    Some(uiaa::AuthData::Password(auth))
}

/// Deactivates the account with `password` as confirmation. With `erase`, the server forgets
/// the messages the account sent. The caller signs out afterwards.
pub(crate) async fn deactivate_account(
    client: &Client,
    password: &Zeroizing<String>,
    erase: bool,
) -> Result<()> {
    let account = client.account();
    let err = match account.deactivate(None, None, erase).await {
        Ok(_) => return Ok(()),
        Err(e) => e,
    };
    let Some(info) = err.as_uiaa_response() else {
        return Err(err.into());
    };
    let auth = password_auth(client, info, password)
        .ok_or_else(|| Error::other("err.deactivate_no_password"))?;
    match account.deactivate(None, Some(auth), erase).await {
        Ok(_) => Ok(()),
        // The server asks again: the password was refused.
        Err(e) if e.as_uiaa_response().is_some() => Err(Error::other("err.wrong_password")),
        Err(e) => Err(e.into()),
    }
}

/// Sends the browser to the authorization server's deactivation page
/// (`org.matrix.account_deactivate`), which owns an OAuth account.
pub(crate) async fn manage_deactivate(client: &Client, sink: &dyn EventSink) -> Result<()> {
    let meta = client.oauth().cached_server_metadata().await?;
    let url = meta
        .account_management_url_with_action(AccountManagementActionData::AccountDeactivate)
        .ok_or_else(|| Error::other("err.no_account_page"))?;
    sink.send(Event::AccountPageUrl {
        op: PendingOp::DeactivateAccount,
        url: url.into(),
    });
    Ok(())
}
