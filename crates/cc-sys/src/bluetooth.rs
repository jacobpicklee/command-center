//! Whether Bluetooth is on, and switching it, through Windows.Devices.Radios.

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use cc_base::{Callback, log, no_panic};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Foundation::TypedEventHandler;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL,
    CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CM_Register_Notification,
    CM_Unregister_Notification, CR_SUCCESS, HCMNOTIFICATION,
};
use windows::core::{GUID, Result};

use crate::shared::{Latest, Worker};

/// The device interface class behind `Radio::GetDeviceSelector`.
const RADIO_INTERFACE: GUID = GUID::from_u128(0xa8804298_2d5f_42e3_9531_9c8c39eb29ce);

enum Msg {
    /// A radio was plugged in, removed, enabled or disabled.
    Rescan,
    Radios(u64, Result<Option<Radio>>),
    StateChanged,
    Set(bool),
    Stop,
}

pub struct Bluetooth {
    worker: Worker<Msg>,
}

impl Bluetooth {
    /// Calls back with `Some(on)`, or `None` while there is no Bluetooth radio.
    pub fn start(on_change: Callback<Option<bool>>) -> Result<Bluetooth> {
        let latest = Arc::new(Latest::new(on_change));
        let worker = Worker::spawn("cc-bluetooth", Msg::Stop, move |tx, rx| run(tx, rx, &latest))?;
        Ok(Bluetooth { worker })
    }

    /// Switches the radio. The callback reports the result.
    pub fn set(&self, on: bool) {
        self.worker.send(Msg::Set(on));
    }
}

fn run(tx: Sender<Msg>, rx: Receiver<Msg>, latest: &Latest<Option<bool>>) {
    let _arrivals = Arrivals::register(tx.clone());
    let mut radio: Option<Watched> = None;
    let mut scan = 0;
    find_radio(&tx, scan, latest);
    while let Ok(message) = rx.recv() {
        match message {
            Msg::Stop => return,
            Msg::Rescan => {
                scan += 1;
                find_radio(&tx, scan, latest);
            }
            Msg::Radios(n, found) if n == scan => {
                drop(radio.take());
                match found {
                    Ok(found) => radio = found.map(|r| Watched::new(r, &tx)),
                    Err(e) => log!("cannot list radios: {e}"),
                }
                latest.set(radio.as_ref().and_then(Watched::is_on));
            }
            Msg::Radios(..) => {}
            Msg::StateChanged => latest.set(radio.as_ref().and_then(Watched::is_on)),
            Msg::Set(on) => match &radio {
                Some(watched) => set_state(watched.radio.clone(), on),
                None => log!("no Bluetooth radio to switch"),
            },
        }
    }
}

/// Asks for the radios; the answer arrives as `Msg::Radios`.
fn find_radio(tx: &Sender<Msg>, scan: u64, latest: &Latest<Option<bool>>) {
    let tx = tx.clone();
    let asked = Radio::GetRadiosAsync().and_then(|op| {
        op.when(move |radios| {
            no_panic((), || {
                let found = radios.map(|list| list.into_iter().find(|r| r.Kind().ok() == Some(RadioKind::Bluetooth)));
                let _ = tx.send(Msg::Radios(scan, found));
            })
        })
    });
    if let Err(e) = asked {
        log!("cannot list radios: {e}");
        latest.set(None);
    }
}

fn set_state(radio: Radio, on: bool) {
    let target = if on { RadioState::On } else { RadioState::Off };
    let refused = |step: &str, result: Result<RadioAccessStatus>| match result {
        Ok(RadioAccessStatus::Allowed) => false,
        other => {
            log!("Bluetooth {step} refused: {other:?}");
            true
        }
    };
    let asked = Radio::RequestAccessAsync().and_then(|op| {
        op.when(move |access| {
            no_panic((), || {
                if refused("access", access) {
                    return;
                }
                let set = radio.SetStateAsync(target).and_then(|op| {
                    op.when(move |done| {
                        no_panic((), || {
                            refused("switch", done);
                        })
                    })
                });
                if let Err(e) = set {
                    log!("cannot switch Bluetooth: {e}");
                }
            })
        })
    });
    if let Err(e) = asked {
        log!("cannot switch Bluetooth: {e}");
    }
}

/// The radio with its state event.
struct Watched {
    radio: Radio,
    token: Option<i64>,
}

impl Watched {
    fn new(radio: Radio, tx: &Sender<Msg>) -> Watched {
        let tx = tx.clone();
        let token = radio
            .StateChanged(&TypedEventHandler::new(move |_, _| {
                no_panic((), || drop(tx.send(Msg::StateChanged)));
                Ok(())
            }))
            .ok();
        Watched { radio, token }
    }

    /// `None` if the radio no longer answers, which is as good as gone.
    fn is_on(&self) -> Option<bool> {
        self.radio.State().ok().map(|s| s == RadioState::On)
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        if let Some(token) = self.token {
            let _ = self.radio.RemoveStateChanged(token);
        }
    }
}

/// Hears about radios coming and going, which the Radio API itself does not announce.
struct Arrivals {
    handle: HCMNOTIFICATION,
    context: *mut Sender<Msg>,
}

impl Arrivals {
    fn register(tx: Sender<Msg>) -> Option<Arrivals> {
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            ..Default::default()
        };
        filter.u.DeviceInterface.ClassGuid = RADIO_INTERFACE;
        let context = Box::into_raw(Box::new(tx));
        let mut handle = HCMNOTIFICATION::default();
        let result = unsafe {
            CM_Register_Notification(&filter, Some(context.cast_const().cast()), Some(on_radio), &mut handle)
        };
        if result != CR_SUCCESS {
            log!("cannot watch for radios: {result:?}");
            drop(unsafe { Box::from_raw(context) });
            return None;
        }
        Some(Arrivals { handle, context })
    }
}

impl Drop for Arrivals {
    fn drop(&mut self) {
        // Returns only after callbacks already running have finished; then nothing uses the context.
        let result = unsafe { CM_Unregister_Notification(self.handle) };
        if result == CR_SUCCESS {
            drop(unsafe { Box::from_raw(self.context) });
        } else {
            log!("cannot stop watching for radios: {result:?}"); // and leak the context, to be safe
        }
    }
}

unsafe extern "system" fn on_radio(
    _notification: HCMNOTIFICATION,
    context: *const c_void,
    action: CM_NOTIFY_ACTION,
    _data: *const CM_NOTIFY_EVENT_DATA,
    _size: u32,
) -> u32 {
    no_panic((), || {
        if action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL || action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL {
            let tx = unsafe { &*context.cast::<Sender<Msg>>() };
            let _ = tx.send(Msg::Rescan);
        }
    });
    0 // ERROR_SUCCESS
}
