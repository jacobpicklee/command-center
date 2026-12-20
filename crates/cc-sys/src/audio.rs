//! Volume, mute and output devices through Core Audio.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

use cc_base::{Callback, log, no_panic, wide};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDevice,
    IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator, eConsole, eMultimedia,
    eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::core::{GUID, HRESULT, IUnknown, PCWSTR, PWSTR, Result, implement, interface};

use crate::shared::{Latest, Worker};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// 0.0 to 1.0, of the default output device. 0 when there is none.
    pub volume: f32,
    pub muted: bool,
    /// The active output devices. Empty when there are none.
    pub devices: Vec<Device>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub default: bool,
}

enum Msg {
    VolumeChanged,
    DevicesChanged,
    SetVolume(f32),
    SetMuted(bool),
    SetDefault(String),
    Stop,
}

pub struct Audio {
    worker: Worker<Msg>,
    latest: Arc<Latest<State>>,
}

impl Audio {
    pub fn start(on_change: Callback<State>) -> Result<Audio> {
        let latest = Arc::new(Latest::new(on_change));
        let shared = latest.clone();
        let worker = Worker::spawn("cc-audio", Msg::Stop, move |tx, rx| run(tx, rx, &shared))?;
        Ok(Audio { worker, latest })
    }

    /// The last reported state; empty until the first callback.
    pub fn state(&self) -> State {
        self.latest.get().unwrap_or_default()
    }

    pub fn set_volume(&self, volume: f32) {
        if !volume.is_nan() {
            self.worker.send(Msg::SetVolume(volume.clamp(0.0, 1.0)));
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.worker.send(Msg::SetMuted(muted));
    }

    /// Makes a device from `State::devices` the default for sound and media. The device for calls stays.
    pub fn set_default(&self, id: &str) {
        self.worker.send(Msg::SetDefault(id.into()));
    }
}

fn run(tx: Sender<Msg>, rx: Receiver<Msg>, latest: &Latest<State>) {
    let mut core = match Core::new(tx) {
        Ok(core) => core,
        Err(e) => {
            log!("audio is unavailable: {e}");
            latest.set(State::default());
            while rx.recv().is_ok_and(|m| !matches!(m, Msg::Stop)) {}
            return;
        }
    };
    core.bind();
    let mut state = core.read();
    latest.set(state.clone());
    while let Ok(first) = rx.recv() {
        // A burst of notifications becomes one read.
        let (mut devices, mut volume) = (false, false);
        for message in std::iter::once(first).chain(rx.try_iter()) {
            match message {
                Msg::Stop => return,
                Msg::DevicesChanged => devices = true,
                Msg::VolumeChanged => volume = true,
                Msg::SetVolume(v) => {
                    core.set_volume(v);
                    volume = true;
                }
                Msg::SetMuted(m) => {
                    core.set_muted(m);
                    volume = true;
                }
                Msg::SetDefault(id) => {
                    set_default_endpoint(&id);
                    core.bind(); // so that a volume change queued behind this one reaches the new device
                    devices = true;
                }
            }
        }
        if devices {
            core.bind();
            state = core.read();
        } else if volume {
            core.read_volume(&mut state);
        }
        latest.set(state.clone());
    }
}

/// The COM objects. Lives and dies on the worker thread.
struct Core {
    enumerator: IMMDeviceEnumerator,
    device_events: IMMNotificationClient,
    volume_events: IAudioEndpointVolumeCallback,
    /// The default device's volume control, with `volume_events` registered on it.
    endpoint: Option<IAudioEndpointVolume>,
}

impl Core {
    fn new(tx: Sender<Msg>) -> Result<Core> {
        let enumerator: IMMDeviceEnumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }?;
        let device_events: IMMNotificationClient = DeviceEvents(tx.clone()).into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&device_events) }?;
        let volume_events = VolumeEvents(tx).into();
        Ok(Core { enumerator, device_events, volume_events, endpoint: None })
    }

    fn default_device(&self) -> Option<IMMDevice> {
        unsafe { self.enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) }.ok()
    }

    fn unbind(&mut self) {
        if let Some(endpoint) = self.endpoint.take() {
            // Fails for a device that is gone, which has dropped the callback already.
            let _ = unsafe { endpoint.UnregisterControlChangeNotify(&self.volume_events) };
        }
    }

    /// Attaches to whatever is the default device now. Always starts over: a device that was disabled and
    /// enabled again keeps its id but not its old volume control.
    fn bind(&mut self) {
        self.unbind();
        let Some(device) = self.default_device() else { return };
        let endpoint: Result<IAudioEndpointVolume> = unsafe { device.Activate(CLSCTX_ALL, None) };
        match endpoint {
            Ok(endpoint) => {
                if let Err(e) = unsafe { endpoint.RegisterControlChangeNotify(&self.volume_events) } {
                    log!("no volume notifications: {e}");
                }
                self.endpoint = Some(endpoint);
            }
            Err(e) => log!("cannot open the default output device: {e}"),
        }
    }

    fn read(&self) -> State {
        let default = self.default_device().and_then(|d| device_id(&d));
        let devices = self
            .devices()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|device| {
                let id = device_id(&device)?;
                let name = device_name(&device).unwrap_or_default();
                let default = default.as_ref() == Some(&id);
                Some(Device { id, name, default })
            })
            .collect();
        let mut state = State { devices, ..State::default() };
        self.read_volume(&mut state);
        state
    }

    fn devices(&self) -> Result<Vec<IMMDevice>> {
        unsafe {
            let list = self.enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            Ok((0..list.GetCount()?).filter_map(|i| list.Item(i).ok()).collect())
        }
    }

    fn read_volume(&self, state: &mut State) {
        let endpoint = self.endpoint.as_ref();
        state.volume = endpoint.and_then(|e| unsafe { e.GetMasterVolumeLevelScalar() }.ok()).unwrap_or(0.0);
        state.muted = endpoint.and_then(|e| unsafe { e.GetMute() }.ok()).is_some_and(|m| m.as_bool());
    }

    fn set_volume(&self, volume: f32) {
        if let Some(e) = &self.endpoint
            && let Err(e) = unsafe { e.SetMasterVolumeLevelScalar(volume, std::ptr::null()) }
        {
            log!("cannot set the volume: {e}");
        }
    }

    fn set_muted(&self, muted: bool) {
        if let Some(e) = &self.endpoint
            && let Err(e) = unsafe { e.SetMute(muted, std::ptr::null()) }
        {
            log!("cannot set mute: {e}");
        }
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        self.unbind();
        let _ = unsafe { self.enumerator.UnregisterEndpointNotificationCallback(&self.device_events) };
    }
}

fn device_id(device: &IMMDevice) -> Option<String> {
    let id: PWSTR = unsafe { device.GetId() }.ok()?;
    let text = unsafe { id.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(id.0.cast_const().cast())) };
    text
}

fn device_name(device: &IMMDevice) -> Option<String> {
    let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
    let value = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }.ok()?;
    Some(value.to_string())
}

// The callbacks below run on Windows' threads and must not call back into audio, so they only send.

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeEvents(Sender<Msg>);

impl IAudioEndpointVolumeCallback_Impl for VolumeEvents_Impl {
    fn OnNotify(&self, _data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        no_panic((), || drop(self.0.send(Msg::VolumeChanged)));
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceEvents(Sender<Msg>);

impl DeviceEvents {
    fn changed(&self) -> Result<()> {
        no_panic((), || drop(self.0.send(Msg::DevicesChanged)));
        Ok(())
    }
}

impl IMMNotificationClient_Impl for DeviceEvents_Impl {
    fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> Result<()> {
        self.changed()
    }

    fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
        self.changed()
    }

    fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
        self.changed()
    }

    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, _role: ERole, _id: &PCWSTR) -> Result<()> {
        if flow == eRender { self.changed() } else { Ok(()) }
    }

    fn OnPropertyValueChanged(&self, _id: &PCWSTR, key: &PROPERTYKEY) -> Result<()> {
        // Fires constantly for properties nobody sees; only a rename matters.
        if *key == PKEY_Device_FriendlyName { self.changed() } else { Ok(()) }
    }
}

/// Undocumented, but the only way to switch the output device. Only `set_default_endpoint` is ever
/// called; the other methods hold its place in the vtable.
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn get_mix_format(&self) -> HRESULT;
    fn get_device_format(&self) -> HRESULT;
    fn reset_device_format(&self) -> HRESULT;
    fn set_device_format(&self) -> HRESULT;
    fn get_processing_period(&self) -> HRESULT;
    fn set_processing_period(&self) -> HRESULT;
    fn get_share_mode(&self) -> HRESULT;
    fn set_share_mode(&self) -> HRESULT;
    fn get_property_value(&self) -> HRESULT;
    fn set_property_value(&self) -> HRESULT;
    fn set_default_endpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
}

const POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

fn set_default_endpoint(id: &str) {
    let id = wide(id);
    let result = unsafe {
        CoCreateInstance::<_, IPolicyConfig>(&POLICY_CONFIG_CLIENT, None, CLSCTX_ALL).and_then(|policy| {
            [eConsole, eMultimedia]
                .into_iter()
                .try_for_each(|role| policy.set_default_endpoint(PCWSTR(id.as_ptr()), role).ok())
        })
    };
    if let Err(e) = result {
        log!("cannot change the default output device: {e}");
    }
}
