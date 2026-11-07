//! Changes of the default devices on Windows, told by the audio endpoint service.
//!
//! cpal opens the default device of the console role, and names each device by its
//! friendly name. An `IMMNotificationClient` hears when the console default of either
//! direction changes. The callback runs on a thread of the service, which must not block,
//! so it only signals this module's thread, which reads the new names through cpal.

// COM calls are unsafe, and so is the glue `#[implement]` writes for the callback object,
// which lands outside any item an attribute could sit on.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, MMDeviceEnumerator, eConsole,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::{PCWSTR, implement};

use super::AudioDefaults;

/// How often the thread looks at the stop flag.
const TICK: Duration = Duration::from_millis(200);

#[implement(IMMNotificationClient)]
struct Notify(Sender<()>);

impl IMMNotificationClient_Impl for Notify_Impl {
    fn OnDeviceStateChanged(
        &self,
        _id: &PCWSTR,
        _state: DEVICE_STATE,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnDefaultDeviceChanged(
        &self,
        _flow: EDataFlow,
        role: ERole,
        _id: &PCWSTR,
    ) -> windows::core::Result<()> {
        // cpal opens the console default; the other roles do not move its streams.
        if role == eConsole {
            let _ = self.0.send(());
        }
        Ok(())
    }

    fn OnPropertyValueChanged(
        &self,
        _id: &PCWSTR,
        _key: &PROPERTYKEY,
    ) -> windows::core::Result<()> {
        // A renamed default device is a new name for its profile.
        let _ = self.0.send(());
        Ok(())
    }
}

/// Hands `tell` the defaults now and after every change of them, until `stop` is on.
///
/// # Errors
///
/// When the endpoint service cannot be reached.
pub(super) fn watch(stop: &AtomicBool, tell: &dyn Fn(AudioDefaults)) -> Result<(), String> {
    // SAFETY: COM is set up and torn down on this thread, which owns every COM object below
    // and drops them before `CoUninitialize`.
    let inited = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let r = (|| {
        let enumerator: IMMDeviceEnumerator =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                .map_err(|e| format!("device enumerator: {e}"))?;
        let (tx, rx) = channel();
        let client: IMMNotificationClient = Notify(tx).into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }
            .map_err(|e| format!("register for device changes: {e}"))?;
        tell(AudioDefaults::default());
        loop {
            match rx.recv_timeout(TICK) {
                Ok(()) => {
                    // One change often comes as several calls: one per role and direction.
                    while rx.try_recv().is_ok() {}
                    tell(AudioDefaults::default());
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if stop.load(Ordering::Acquire) {
                break;
            }
        }
        let _ = unsafe { enumerator.UnregisterEndpointNotificationCallback(&client) };
        Ok(())
    })();
    if inited {
        unsafe { CoUninitialize() };
    }
    r
}
