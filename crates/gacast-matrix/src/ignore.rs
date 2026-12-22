//! Ignored users: `m.ignored_user_list` account data, changed one entry at a time on the
//! server's copy, and the watcher that tells core when the list changes.
//!
//! The SDK timeline keeps showing what an ignored user sent, so the timeline mirror drops
//! their items itself (see [`crate::timeline`]), from the same list.

use std::collections::HashSet;

use gacast_core::{Event, UserId};
use matrix_sdk::{
    Client,
    ruma::events::ignored_user_list::{IgnoredUser, IgnoredUserListEventContent},
};

use crate::{
    error::{Error, Result},
    service::{EventSink, Inner, active_client},
};

/// The ignored users as the account data in the store says, empty when there is none.
pub(crate) async fn current(client: &Client) -> HashSet<String> {
    match client
        .account()
        .account_data::<IgnoredUserListEventContent>()
        .await
    {
        Ok(Some(raw)) => match raw.deserialize() {
            Ok(content) => content
                .ignored_users
                .keys()
                .map(ToString::to_string)
                .collect(),
            Err(e) => {
                tracing::debug!("ignored users: {e}");
                HashSet::new()
            }
        },
        Ok(None) => HashSet::new(),
        Err(e) => {
            tracing::debug!("ignored users: {e}");
            HashSet::new()
        }
    }
}

fn to_core(list: impl IntoIterator<Item = String>) -> Vec<UserId> {
    list.into_iter()
        .filter_map(|u| UserId::new(u).ok())
        .collect()
}

/// Sends the list at start and again whenever a sync brings a new one.
pub(crate) async fn run(client: Client, sink: std::sync::Arc<dyn EventSink>) {
    let mut changes = client.subscribe_to_ignore_user_list_changes();
    sink.send(Event::IgnoredUsersChanged(to_core(current(&client).await)));
    while let Some(list) = changes.next().await {
        sink.send(Event::IgnoredUsersChanged(to_core(
            list.into_iter().map(String::from),
        )));
    }
}

/// One ignore or unignore at a time, across accounts. Each one reads the list, changes one
/// entry and writes the whole list back, so two at once would lose one of the changes.
static WRITING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The list as the server has it now. The SDK's `ignore_user` reads it from the local store,
/// which only learns of a write with the sync after it: a second ignore before that sync
/// would write the list without the first one. The server's copy already has every write
/// made under [`WRITING`].
async fn server_list(client: &Client) -> Result<IgnoredUserListEventContent> {
    let raw = client
        .account()
        .fetch_account_data_static::<IgnoredUserListEventContent>()
        .await?;
    match raw {
        Some(raw) => raw.deserialize().map_err(Error::external),
        None => Ok(IgnoredUserListEventContent::default()),
    }
}

/// Ignores or unignores `user`. The answer is [`Event::IgnoreSet`]. The new list comes with
/// the sync that brings the account data back.
pub(crate) async fn set(inner: &Inner, user: UserId, ignore: bool) {
    let r: Result<()> = async {
        let client = active_client(inner).await?;
        let target = matrix_sdk::ruma::UserId::parse(user.as_str()).map_err(Error::external)?;
        if ignore && client.user_id() == Some(&*target) {
            return Err(matrix_sdk::Error::CantIgnoreLoggedInUser.into());
        }
        let _one_at_a_time = WRITING.lock().await;
        let mut list = server_list(&client).await?;
        let changed = if ignore {
            list.ignored_users
                .insert(target, IgnoredUser::new())
                .is_none()
        } else {
            list.ignored_users.remove(&target).is_some()
        };
        if changed {
            client.account().set_account_data(list).await?;
        }
        Ok(())
    }
    .await;
    let result = r.map_err(|e| {
        tracing::info!("ignore {user}: {e}");
        e.user_message()
    });
    inner.sink.send(Event::IgnoreSet {
        user,
        ignore,
        result,
    });
}
