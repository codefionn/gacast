//! Dehydrated devices (MSC3814): a device the server holds while every real
//! session is signed out, so messages sent in the meantime can still be read.
//!
//! All of it runs through `matrix_sdk::encryption::dehydrated_devices`. The
//! pickle key lives in Secret Storage, so turning it on and rehydrating both
//! need the recovery key. That key is borrowed for the call and never kept.
//!
//! After a restart the device is not rotated until the recovery key is entered again.
//! matrix-sdk 0.19.1 caches the pickle key in the crypto store, but the only public way to
//! start the rotation is `DehydratedDevices::start(&SecretStore)`, and a `SecretStore` only
//! comes from `SecretStorage::open_secret_store(recovery_key)`. The calls that would use the
//! cached key (`cached_key`, `schedule_dehydration`, `rotate_tick`) are `pub(crate)` or
//! private. So the profile says the device is refreshed the next time the key is entered,
//! and core hears `TrustPart::DehydrationRotating` once a start worked.

use std::sync::Arc;

use gacast_core::{Dehydration, Event, TrustPart};
use matrix_sdk::{
    Client,
    encryption::dehydrated_devices::DehydratedDeviceError,
    ruma::api::{client::dehydrated_device::get_dehydrated_device, error::ErrorKind},
};
use zeroize::Zeroizing;

use crate::{
    error::{Error, Result},
    service::EventSink,
};

fn sdk_error(e: DehydratedDeviceError) -> Error {
    Error::external(e)
}

/// Asks the server whether it knows dehydrated devices and whether the
/// account has one now.
pub(crate) async fn probe(client: &Client) -> Dehydration {
    let request = get_dehydrated_device::unstable::Request::new();
    match client.send(request).await {
        Ok(_) => Dehydration::On,
        Err(e) => match e.client_api_error_kind() {
            Some(ErrorKind::NotFound) => Dehydration::Off,
            Some(ErrorKind::Unrecognized) => Dehydration::Unsupported,
            _ => {
                tracing::debug!("dehydrated device state unknown: {e}");
                Dehydration::Unknown
            }
        },
    }
}

/// Probes and sends the result to core. Returns it, so a caller can ask again after an
/// `Unknown` (a failed request).
pub(crate) async fn publish(client: &Client, sink: &Arc<dyn EventSink>) -> Dehydration {
    let state = probe(client).await;
    sink.send(Event::TrustChanged(TrustPart::Dehydration(state)));
    state
}

/// Turns the dehydrated device on: opens Secret Storage with the recovery
/// key, rehydrates an old device if there is one, then uploads a new one and
/// keeps rotating it while this session runs.
pub(crate) async fn enable(
    client: &Client,
    recovery: &Zeroizing<String>,
    sink: &Arc<dyn EventSink>,
) -> Result<()> {
    let devices = client.encryption().dehydrated_devices();
    if !devices.is_supported().await.map_err(sdk_error)? {
        sink.send(Event::TrustChanged(TrustPart::Dehydration(
            Dehydration::Unsupported,
        )));
        return Err(Error::other("err.dehydration_unsupported"));
    }
    let store = client
        .encryption()
        .secret_storage()
        .open_secret_store(recovery.trim())
        .await
        .map_err(Error::external)?;
    devices.start(&store).await.map_err(sdk_error)?;
    sink.send(Event::TrustChanged(TrustPart::DehydrationRotating(true)));
    publish(client, sink).await;
    Ok(())
}

/// Turns it off: stops the rotation and deletes the device on the server.
pub(crate) async fn disable(client: &Client, sink: &Arc<dyn EventSink>) -> Result<()> {
    client
        .encryption()
        .dehydrated_devices()
        .delete()
        .await
        .map_err(sdk_error)?;
    sink.send(Event::TrustChanged(TrustPart::DehydrationRotating(false)));
    publish(client, sink).await;
    Ok(())
}

/// Runs after the recovery key restored a session. When the account keeps a
/// dehydrated device, its messages are pulled in (rehydrated) and a fresh
/// device takes its place. Failures are logged: recovery itself worked.
pub(crate) async fn rehydrate_after_recovery(
    client: &Client,
    recovery: &Zeroizing<String>,
    sink: &Arc<dyn EventSink>,
) {
    // Only an existing device is picked up again. The pickle key stays in
    // Secret Storage after the switch goes off, so checking for it alone
    // would quietly turn dehydration back on.
    if probe(client).await != Dehydration::On {
        publish(client, sink).await;
        return;
    }
    let r = async {
        let store = client
            .encryption()
            .secret_storage()
            .open_secret_store(recovery.trim())
            .await
            .map_err(Error::external)?;
        let devices = client.encryption().dehydrated_devices();
        if devices.is_key_stored(&store).await.map_err(sdk_error)? {
            devices.start(&store).await.map_err(sdk_error)?;
            sink.send(Event::TrustChanged(TrustPart::DehydrationRotating(true)));
        }
        Ok::<_, Error>(())
    }
    .await;
    if let Err(e) = r {
        tracing::warn!("rehydration after recovery failed: {e}");
    }
    publish(client, sink).await;
}
