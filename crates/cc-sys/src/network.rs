//! Which connection is in use and whether it reaches the internet. No thread of our own: Windows calls back
//! on its thread pool when an interface or the connectivity changes.

use std::ffi::c_void;
use std::sync::{Arc, Mutex};

use cc_base::{Callback, log, no_panic};
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, FreeMibTable, GetBestInterface, GetIfTable2, GetNetworkConnectivityHint,
    IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211, MIB_IF_ROW2, MIB_IF_TABLE2, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE,
    NotifyIpInterfaceChange, NotifyNetworkConnectivityHintChange,
};
use windows::Win32::NetworkManagement::Ndis::{IfOperStatusUp, MediaConnectStateConnected};
use windows::Win32::Networking::WinSock::{
    AF_UNSPEC, NL_NETWORK_CONNECTIVITY_HINT, NetworkConnectivityLevelHintInternetAccess,
};
use windows::core::{GUID, Result};

use crate::shared::Latest;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    None,
    /// Also anything else that carries internet and is not Wi-Fi, such as mobile broadband.
    Ethernet,
    /// `bars` is 0 to 4, as in the Windows taskbar.
    Wifi { ssid: String, bars: u8 },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub link: Link,
    pub internet: bool,
}

struct Shared {
    latest: Latest<State>,
    /// Two Windows threads may report at once; one reads and calls back at a time.
    refresh: Mutex<()>,
}

impl Shared {
    fn refresh(&self) {
        let _turn = self.refresh.lock().unwrap_or_else(|e| e.into_inner());
        self.latest.set(read());
    }
}

pub struct Network {
    shared: Arc<Shared>,
    interfaces: HANDLE,
    connectivity: HANDLE,
}

impl Network {
    pub fn start(on_change: Callback<State>) -> Result<Network> {
        let shared = Arc::new(Shared { latest: Latest::new(on_change), refresh: Mutex::new(()) });
        let mut network = Network { shared, interfaces: HANDLE::default(), connectivity: HANDLE::default() };
        let context = Arc::as_ptr(&network.shared).cast::<c_void>();
        // `network` owns `shared` and cancels both registrations before releasing it, also if the second fails.
        unsafe {
            NotifyIpInterfaceChange(AF_UNSPEC, Some(on_interface), Some(context), 0, &mut network.interfaces).ok()?;
            // Asking for an initial notification gives the first state, off the caller's thread.
            NotifyNetworkConnectivityHintChange(Some(on_connectivity), Some(context), 1, &mut network.connectivity)
                .ok()?;
        }
        Ok(network)
    }

    /// The last reported state; `Link::None` until the first callback.
    pub fn state(&self) -> State {
        self.shared.latest.get().unwrap_or_default()
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        for handle in [self.interfaces, self.connectivity] {
            if !handle.is_invalid() {
                // Returns only after callbacks already running have finished.
                let error = unsafe { CancelMibChangeNotify2(handle) };
                if error.is_err() {
                    log!("cannot stop a network notification: {error:?}");
                    // A callback may still arrive, so what it points at has to stay.
                    std::mem::forget(self.shared.clone());
                }
            }
        }
    }
}

unsafe extern "system" fn on_interface(
    context: *const c_void,
    _row: *const MIB_IPINTERFACE_ROW,
    _kind: MIB_NOTIFICATION_TYPE,
) {
    notify(context);
}

unsafe extern "system" fn on_connectivity(context: *const c_void, _hint: NL_NETWORK_CONNECTIVITY_HINT) {
    notify(context);
}

fn notify(context: *const c_void) {
    // The context is the `Shared` that outlives the registration.
    no_panic((), || unsafe { &*context.cast::<Shared>() }.refresh());
}

#[derive(Debug, PartialEq)]
struct Adapter {
    index: u32,
    guid: GUID,
    wifi: bool,
}

fn read() -> State {
    let mut hint = NL_NETWORK_CONNECTIVITY_HINT::default();
    let internet = unsafe { GetNetworkConnectivityHint(&mut hint) }.is_ok()
        && hint.ConnectivityLevel == NetworkConnectivityLevelHintInternetAccess;
    let mut best = 0;
    // The interface that would carry a packet to a public address. Only the routing table is consulted.
    let routed = unsafe { GetBestInterface(u32::from_ne_bytes([8, 8, 8, 8]), &mut best) } == 0;
    let adapters = connected_adapters();
    let link = match choose(&adapters, routed.then_some(best)) {
        Some(a) if a.wifi => wifi(a.guid),
        Some(_) => Link::Ethernet,
        None if internet => Link::Ethernet,
        None => Link::None,
    };
    State { link, internet }
}

/// The adapter the traffic uses; otherwise, as with a VPN on top, a wired one before a wireless one.
fn choose(adapters: &[Adapter], best: Option<u32>) -> Option<&Adapter> {
    adapters.iter().find(|a| Some(a.index) == best).or_else(|| adapters.iter().min_by_key(|a| a.wifi))
}

/// Real network hardware with a live link. Virtual switches, VPNs and filter drivers are left out.
fn connected_adapters() -> Vec<Adapter> {
    let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) }.is_err() || table.is_null() {
        return Vec::new();
    }
    let rows = unsafe { std::slice::from_raw_parts((&raw const (*table).Table).cast(), (*table).NumEntries as usize) };
    let adapters = rows
        .iter()
        .filter_map(|row: &MIB_IF_ROW2| {
            let flags = row.InterfaceAndOperStatusFlags._bitfield;
            let (hardware, filter) = (flags & 1 != 0, flags & 2 != 0);
            let up = row.OperStatus == IfOperStatusUp && row.MediaConnectState == MediaConnectStateConnected;
            let kind = row.Type;
            (hardware && !filter && up && (kind == IF_TYPE_ETHERNET_CSMACD || kind == IF_TYPE_IEEE80211)).then_some({
                Adapter { index: row.InterfaceIndex, guid: row.InterfaceGuid, wifi: kind == IF_TYPE_IEEE80211 }
            })
        })
        .collect();
    unsafe { FreeMibTable(table.cast()) };
    adapters
}

/// Name and signal of the Wi-Fi connection on this adapter. These need no location permission.
fn wifi(adapter: GUID) -> Link {
    let profile = NetworkInformation::GetConnectionProfiles().ok().and_then(|profiles| {
        profiles.into_iter().find(|p| {
            p.IsWlanConnectionProfile().unwrap_or(false)
                && p.NetworkAdapter().and_then(|a| a.NetworkAdapterId()).ok() == Some(adapter)
        })
    });
    let Some(profile) = profile else { return Link::Wifi { ssid: String::new(), bars: 0 } };
    let ssid = profile
        .WlanConnectionProfileDetails()
        .and_then(|d| d.GetConnectedSsid())
        .or_else(|_| profile.ProfileName())
        .map(|s| s.to_string_lossy())
        .unwrap_or_default();
    let bars = profile.GetSignalBars().and_then(|b| b.Value()).unwrap_or(0).min(4);
    Link::Wifi { ssid: ssid.trim_end_matches('\0').into(), bars }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(index: u32, wifi: bool) -> Adapter {
        Adapter { index, guid: GUID::zeroed(), wifi }
    }

    #[test]
    fn prefers_the_routed_adapter_then_wired() {
        let both = [adapter(3, true), adapter(7, false)];
        assert_eq!(choose(&both, Some(3)).map(|a| a.index), Some(3));
        assert_eq!(choose(&both, Some(99)).map(|a| a.index), Some(7), "routed through a VPN");
        assert_eq!(choose(&both, None).map(|a| a.index), Some(7));
        assert_eq!(choose(&[adapter(3, true)], None).map(|a| a.index), Some(3));
        assert_eq!(choose(&[], Some(3)), None);
    }
}
