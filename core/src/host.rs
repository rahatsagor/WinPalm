//! The [`CoreHost`] object the Windows host owns, and state shared by server tasks.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, oneshot, watch};

use crate::api::{
    ApprovalRequest, ConnectedDevice, DeckPageSummary, HostConfig, HostDelegate, HostError, HostEvent, LinkHost,
    PairingInfo, RemovalIssue, VoiceUpdate,
};
use crate::auth::{self, Pairing, TrustStore, TrustedDevice};
use crate::deck::{Deck, MAX_DECK_FILE_BYTES};
use crate::input::{Command, InputEngine, Interrupts, LayoutMap, Notice, SessionId, Tuning};
use crate::prefs::{DeviceSettings, SavedSettings, SettingsError};
use crate::protocol::{Features, KeyboardLayout, NoticeLevel, ServerMessage, VolumeState};
use crate::{server, store, tls};

/// The saved deck, if it can be used. One that parses but isn't valid, say
/// from a newer version, is kept aside so the next save can't overwrite it.
pub(crate) fn load_deck(path: &Path) -> Option<Deck> {
    let deck = store::load::<Deck>(path)?;
    match deck.validate() {
        Ok(()) => Some(deck),
        Err(_) => {
            // The reason can quote page and button names.
            tracing::error!(version = deck.version, "ignoring a saved deck that isn't valid");
            store::quarantine(path);
            None
        }
    }
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum Outgoing {
    Message(ServerMessage),
    Close { reason: String, reconnect: bool },
}

pub(crate) const STOPPED_SHARING: &str = "The PC stopped sharing.";

pub(crate) struct LiveSession {
    pub info: ConnectedDevice,
    pub display_epoch: u64,
    pub follows_active_app: bool,
    /// Authorizes HTTP requests (app icons) made on behalf of this session.
    pub key: String,
    pub tx: mpsc::UnboundedSender<Outgoing>,
}

pub(crate) struct PendingApproval {
    pub request: ApprovalRequest,
    pub reply: oneshot::Sender<bool>,
}

pub(crate) struct State {
    pub trust: TrustStore,
    pub pairing: Pairing,
    pub deck: Deck,
    pub deck_revision: u64,
    pub layout: Option<KeyboardLayout>,
    pub volume: Option<VolumeState>,
    pub active_app: Option<String>,
    pub paused: bool,
    pub caps_lock: bool,
    pub sessions: HashMap<SessionId, LiveSession>,
    pub approvals: HashMap<u64, PendingApproval>,
}

pub(crate) type IconCache = HashMap<(String, u32), Arc<Vec<u8>>>;

/// Voice operations share this lock so revocation cannot race a queued start.
#[derive(Default)]
pub(crate) struct Voices {
    pub active: HashMap<SessionId, Option<u32>>,
    pub accepted: HashMap<SessionId, Vec<Option<u32>>>,
}

pub(crate) struct Shared {
    pub displays: crate::display::DisplayHub,
    pub config: RwLock<Arc<HostConfig>>,
    pub delegate: Arc<dyn HostDelegate>,
    pub engine: Mutex<Sender<Command>>,
    pub interrupts: Arc<Interrupts>,
    /// Serializes clipboard swaps so overlapping pastes can't lose the
    /// clipboard the user had before.
    pub paste_lock: Mutex<()>,
    /// Keeps the saved deck file and the in-memory deck in step, and holds
    /// the ticket of the deck saved last.
    pub deck_lock: Mutex<u64>,
    pub deck_tickets: AtomicU64,
    /// The trusted-device file revision written last; see [`Shared::save_trust`].
    trust_written: Mutex<u64>,
    /// Open connections per address; see `server::ConnectionSlot`.
    pub connections: Mutex<HashMap<IpAddr, usize>>,
    pub settings: Mutex<DeviceSettings>,
    /// Disk writes serialize independently of the settings read lock.
    settings_write: Mutex<()>,
    /// Files of removed devices that couldn't be deleted yet. Changed only
    /// while holding `settings_write`.
    leftovers: Mutex<HashSet<PathBuf>>,
    /// What the PC was last told about unfinished removals.
    removal_issue: Mutex<Option<RemovalIssue>>,
    pub voices: Mutex<Voices>,
    pub voice_epoch: AtomicU64,
    state: Mutex<State>,
    pub tls: RwLock<Option<Arc<tls::Identity>>>,
    pub tls_lock: Mutex<()>,
    pub port: AtomicU16,
    next_id: AtomicU64,
    pub icons: Mutex<IconCache>,
    pub permission: Box<dyn Fn() -> bool + Send + Sync>,
    /// Wakes background housekeeping immediately on config or network changes.
    pub housekeeping_wake: tokio::sync::Notify,
}

/// Shown on the PC when the paired devices couldn't be loaded.
const DEVICES_UNREADABLE: &str =
    "WinPalm couldn’t read its list of paired devices. Your files are preserved. Check Devices before pairing again.";

impl Shared {
    pub(crate) fn new(
        config: HostConfig,
        delegate: Arc<dyn HostDelegate>,
        engine: &InputEngine,
        permission: Box<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        let dir = data_dir(&config);
        let mut trust = TrustStore::load(dir.as_ref().map(|d| d.join("devices.json")));
        let mut settings = DeviceSettings::load(dir.as_ref().map(|d| d.join("settings")));
        // A device list that couldn't be read must not take every device's
        // settings with it, on this launch or a later one. Pairing a device
        // again brings its settings back.
        let stale = trust.keep_settings(settings.ids()).map(|keep| settings.retain(&keep)).unwrap_or_default();
        let leftovers = stale.into_iter().filter(|path| !delete(path)).collect();
        let deck = dir.as_ref().and_then(|d| load_deck(&d.join("deck.json"))).unwrap_or_default();
        Self {
            displays: crate::display::DisplayHub::default(),
            config: RwLock::new(Arc::new(config)),
            delegate,
            engine: Mutex::new(engine.sender()),
            interrupts: engine.interrupts(),
            paste_lock: Mutex::new(()),
            deck_lock: Mutex::new(0),
            deck_tickets: AtomicU64::new(0),
            trust_written: Mutex::new(0),
            connections: Mutex::new(HashMap::new()),
            settings: Mutex::new(settings),
            settings_write: Mutex::new(()),
            leftovers: Mutex::new(leftovers),
            removal_issue: Mutex::new(None),
            voices: Mutex::new(Voices::default()),
            voice_epoch: AtomicU64::new(0),
            state: Mutex::new(State {
                trust,
                pairing: Pairing::new(Instant::now()),
                deck,
                deck_revision: 0,
                layout: None,
                volume: None,
                active_app: None,
                paused: false,
                caps_lock: false,
                sessions: HashMap::new(),
                approvals: HashMap::new(),
            }),
            tls: RwLock::new(None),
            tls_lock: Mutex::new(()),
            port: AtomicU16::new(0),
            next_id: AtomicU64::new(1),
            icons: Mutex::new(HashMap::new()),
            permission,
            housekeeping_wake: tokio::sync::Notify::new(),
        }
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn config(&self) -> Arc<HostConfig> {
        self.config.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn follow_active_app(&self, session: SessionId, enabled: bool) {
        let mut state = self.state();
        let app_id = enabled.then(|| state.active_app.clone());
        let Some(live) = state.sessions.get_mut(&session) else { return };
        live.follows_active_app = enabled;
        if let Some(app_id) = app_id {
            let _ = live.tx.send(Outgoing::Message(ServerMessage::ActiveApp { app_id }));
        }
    }

    pub fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn engine(&self, command: Command) {
        let _ = self.engine.lock().unwrap_or_else(|p| p.into_inner()).send(command);
    }

    /// Wait until the engine has processed everything queued so far.
    pub fn flush_engine(&self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.engine(Command::Flush(tx));
        let _ = rx.recv_timeout(Duration::from_secs(5));
    }

    /// Like [`Shared::flush_engine`], but with no time limit, for work that
    /// must not happen before queued input is posted. The engine answers in
    /// order, and returns at once if it has shut down.
    pub fn finish_engine(&self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.engine(Command::Flush(tx));
        let _ = rx.recv();
    }

    /// Call the delegate. Never call this while holding the state lock.
    pub fn emit(&self, event: HostEvent) {
        self.delegate.on_event(event);
    }

    pub fn broadcast(&self, message: ServerMessage) {
        for session in self.state().sessions.values() {
            let _ = session.tx.send(Outgoing::Message(message.clone()));
        }
    }

    pub fn send_to(&self, session: SessionId, message: ServerMessage) {
        if let Some(live) = self.state().sessions.get(&session) {
            let _ = live.tx.send(Outgoing::Message(message));
        }
    }

    /// Write changes to the trusted devices. Saving syncs to disk, so call it
    /// after the state lock is released, never while holding it.
    pub fn save_trust(&self) {
        let pending = self.state().trust.pending_save();
        if let Some(save) = pending {
            let revision = save.revision();
            if save.write(&self.trust_written) {
                self.state().trust.save_succeeded(revision);
            } else {
                // Housekeeping tries again, so a device paired while the disk
                // was full isn't forgotten when WinPalm next opens, and one
                // removed then doesn't come back.
                self.state().trust.save_failed(revision);
            }
        }
        self.report_removals();
    }

    /// Whether [`Shared::retry_unsaved`] has anything to do.
    pub fn unsaved(&self) -> bool {
        self.state().trust.unsaved() || !self.leftovers().is_empty()
    }

    /// Try again to write device changes and delete files that failed before.
    pub fn retry_unsaved(&self) {
        self.save_trust();
        {
            let _writer = self.settings_write.lock().unwrap_or_else(|p| p.into_inner());
            let paths = self.leftovers().iter().cloned().collect();
            self.delete_device_files(paths);
        }
        self.report_removals();
    }

    fn leftovers(&self) -> MutexGuard<'_, HashSet<PathBuf>> {
        self.leftovers.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Call while holding `settings_write`, so a file being deleted can't be
    /// one just saved for a device that paired again.
    fn delete_device_files(&self, paths: Vec<PathBuf>) {
        for path in paths {
            if delete(&path) {
                self.leftovers().remove(&path);
            } else {
                self.leftovers().insert(path);
            }
        }
    }

    /// Tell the PC when removals start or stop being unfinished.
    fn report_removals(&self) {
        // Held while telling, so two reports can't arrive in the wrong order.
        let mut told = self.removal_issue.lock().unwrap_or_else(|p| p.into_inner());
        let issue = if self.state().trust.revocation_failed() {
            Some(RemovalIssue::NotSaved)
        } else if !self.leftovers().is_empty() {
            Some(RemovalIssue::FilesLeft)
        } else {
            None
        };
        if *told != issue {
            *told = issue;
            self.emit(HostEvent::RemovalIssueChanged { issue });
        }
    }

    pub fn device_settings(&self) -> MutexGuard<'_, DeviceSettings> {
        self.settings.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn save_device_settings(&self, id: &str, saved: SavedSettings) -> Result<bool, SettingsError> {
        let writer = self.settings_write.lock().unwrap_or_else(|p| p.into_inner());
        if !self.state().trust.contains(id) {
            return Ok(false);
        }
        let Some(save) = self.device_settings().prepare(id, saved)? else { return Ok(false) };
        save.write()?;
        // The device paired again, and this replaced its old file.
        if let Some(path) = save.path() {
            self.leftovers().remove(&path);
        }
        self.device_settings().commit(save);
        drop(writer);
        self.report_removals();
        Ok(true)
    }

    /// Delete the settings of `ids`, or of every device along with any list
    /// that was set aside, which names them.
    fn remove_device_files(&self, ids: Option<&[String]>) {
        let damaged = ids.is_none().then(|| self.state().trust.quarantined_file()).flatten();
        let writer = self.settings_write.lock().unwrap_or_else(|p| p.into_inner());
        let paths: Vec<_> = {
            let mut settings = self.device_settings();
            let ids = ids.map(<[String]>::to_vec).unwrap_or_else(|| settings.ids());
            ids.iter().filter_map(|id| settings.forget(id)).chain(damaged).collect()
        };
        self.delete_device_files(paths);
        drop(writer);
        self.report_removals();
    }

    pub fn voices(&self) -> MutexGuard<'_, Voices> {
        self.voices.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn cancel_voices(&self) {
        self.voice_epoch.fetch_add(1, Ordering::SeqCst);
        let mut voices = self.voices();
        // A stopped recording may still be delivering its final phrase
        // after a newer one completed. Cancel those native resources too.
        let accepted = std::mem::take(&mut voices.accepted);
        for id in accepted.keys().filter(|id| !voices.active.contains_key(id)) {
            self.delegate.voice_stop(*id, true);
        }
        for (id, request_id) in voices.active.drain() {
            self.delegate.voice_stop(id, true);
            // Older open clients react to voice replies, but do not yet
            // release their microphone on a paused/features message.
            self.send_to(
                id,
                ServerMessage::Voice {
                    id: request_id,
                    state: crate::protocol::VoiceState::Unavailable,
                    text: None,
                    is_final: false,
                    message: Some("Dictation was stopped on the PC.".into()),
                },
            );
        }
    }

    /// Whether work started for `session` should stop: input is paused or the
    /// device has disconnected.
    pub fn should_stop(&self, session: SessionId) -> bool {
        self.interrupts.should_stop(session) || !self.state().sessions.contains_key(&session)
    }

    fn features_with(config: &HostConfig, permission: bool, window_moves: bool, secure: bool) -> Features {
        Features {
            voice: config.voice_available,
            shell: config.allow_shell,
            secure,
            permission,
            display: config.display_enabled,
            display_requests: true,
            display_original: true,
            display_tap: true,
            display_touch: true,
            display_transform: true,
            window_moves,
            active_app: true,
            find_pointer: true,
        }
    }

    pub fn features(&self, secure: bool) -> Features {
        let config = self.config();
        Self::features_with(&config, (self.permission)(), self.delegate.supports_window_moves(), secure)
    }

    pub fn send_features(&self) {
        let config = self.config();
        let permission = (self.permission)();
        let window_moves = self.delegate.supports_window_moves();
        let sessions: Vec<_> = self.state().sessions.values().map(|s| (s.tx.clone(), s.info.secure)).collect();
        for (tx, secure) in sessions {
            let features = Self::features_with(&config, permission, window_moves, secure);
            let _ = tx.send(Outgoing::Message(ServerMessage::Features { features }));
        }
    }

    pub fn data_dir(&self) -> Option<PathBuf> {
        data_dir(&self.config())
    }

    pub fn session_key_valid(&self, key: &str) -> bool {
        !key.is_empty()
            && self.state().sessions.values().any(|s| auth::constant_time_eq(s.key.as_bytes(), key.as_bytes()))
    }

    fn notice(&self, notice: Notice) {
        let (session, code, message) = match notice {
            Notice::CapsLock(on) => {
                self.state().caps_lock = on;
                self.broadcast(ServerMessage::CapsLock { on });
                return;
            }
            Notice::SecureInput(session) => (
                session,
                "secureInput",
                "A password field on the PC is blocking typed input. Click outside it or type on the PC.",
            ),
            Notice::NoPermission(session) => (
                session,
                "permission",
                "Windows blocked remote input. Close the UAC prompt or switch to a regular desktop app.",
            ),
        };
        self.send_to(
            session,
            ServerMessage::Notice { level: NoticeLevel::Warning, code: code.into(), message: message.into() },
        );
        if matches!(notice, Notice::NoPermission(_)) {
            self.emit(HostEvent::Notice { message: message.into() });
        }
    }
}

fn delete(path: &Path) -> bool {
    store::remove(path).inspect_err(|err| tracing::error!(%err, "could not delete a removed device's file")).is_ok()
}

fn data_dir(config: &HostConfig) -> Option<PathBuf> {
    (!config.data_dir.is_empty()).then(|| PathBuf::from(&config.data_dir))
}

/// Interfaces that VPNs and mesh networks create on Unix-like systems:
/// WireGuard and most VPN apps use `utun`, ZeroTier uses `feth`.
#[cfg(not(windows))]
const VPN_INTERFACES: [&str; 8] = ["utun", "ipsec", "ppp", "tun", "tap", "wg", "zt", "feth"];

/// Words in Windows adapter names and descriptions that mark VPNs and mesh
/// networks.
const VPN_WORDS: [&str; 12] = [
    "tailscale",
    "wireguard",
    "vpn",
    "zerotier",
    "tunnel",
    "openvpn",
    "tap-windows",
    "wintun",
    "nordlynx",
    "anyconnect",
    "fortinet",
    "globalprotect",
];

/// Words that mark adapters a phone on the same Wi-Fi can rarely reach: WSL,
/// Hyper-V, Docker, VM host-only networks, Bluetooth and Wi-Fi Direct.
const VIRTUAL_WORDS: [&str; 9] =
    ["hyper-v", "vethernet", "virtualbox", "vmware", "wsl", "docker", "virtual", "bluetooth", "npcap"];

/// Rank a Windows adapter for the pairing QR code; lower is better. Adapter
/// names are user-visible labels such as "Wi-Fi" or "vEthernet (WSL)", so use
/// the interface type and default gateway instead of name prefixes.
/// Returns `(rank, is_vpn)`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_adapter_rank(name: &str, description: &str, if_type: u32, gateway: bool) -> (u8, bool) {
    // IF_TYPE_PPP, IF_TYPE_PROP_VIRTUAL (Wintun, TAP) and IF_TYPE_TUNNEL.
    let text = format!("{name} {description}").to_ascii_lowercase();
    let vpn = matches!(if_type, 23 | 53 | 131) || VPN_WORDS.iter().any(|word| text.contains(word));
    let virtual_adapter = VIRTUAL_WORDS.iter().any(|word| text.contains(word));
    // IF_TYPE_ETHERNET_CSMACD and IF_TYPE_IEEE80211.
    let physical = matches!(if_type, 6 | 71) && !virtual_adapter;
    let rank = if vpn {
        4
    } else if gateway && physical {
        0
    } else if gateway {
        // A Hyper-V external switch moves the PC's real LAN address here.
        1
    } else if physical {
        2
    } else {
        3
    };
    (rank, vpn)
}

#[cfg(not(windows))]
fn interface_rank(name: &str) -> (u8, bool) {
    let lower = name.to_ascii_lowercase();
    let vpn = VPN_INTERFACES.iter().any(|prefix| name.starts_with(prefix))
        || VPN_WORDS.iter().any(|word| lower.contains(word));
    let rank = if name.starts_with("en") {
        0
    } else if vpn || name.starts_with("bridge") || name.starts_with("awdl") || name.starts_with("llw") {
        // VPNs, Internet Sharing and AirDrop interfaces are rarely what
        // a phone on the same Wi-Fi can reach.
        2
    } else {
        1
    };
    (rank, vpn)
}

/// Addresses a phone might reach, Wi-Fi and Ethernet first, each marked
/// with whether it belongs to a VPN.
#[cfg(not(windows))]
fn network_addresses() -> Vec<(IpAddr, bool)> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut found: Vec<(u8, IpAddr, bool)> = interfaces
        .into_iter()
        .filter(|iface| !iface.is_loopback())
        .filter_map(|iface| {
            let IpAddr::V4(v4) = iface.ip() else { return None };
            if v4.is_link_local() || v4.is_unspecified() {
                return None;
            }
            let (rank, vpn) = interface_rank(&iface.name);
            Some((rank, IpAddr::V4(v4), vpn))
        })
        .collect();
    found.sort();
    found.dedup_by_key(|(_, ip, _)| *ip);
    found.into_iter().map(|(_, ip, vpn)| (ip, vpn)).collect()
}

/// Addresses a phone might reach: the Wi-Fi or Ethernet adapter that has the
/// default gateway first, then by route metric, each marked with whether it
/// belongs to a VPN.
#[cfg(windows)]
fn network_addresses() -> Vec<(IpAddr, bool)> {
    network_adapters(false).into_iter().map(|(_, _, ip, vpn)| (ip, vpn)).collect()
}

#[cfg(windows)]
fn network_adapters(include_ipv6: bool) -> Vec<(u8, u32, IpAddr, bool)> {
    use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};

    fn wide(text: *const u16) -> String {
        if text.is_null() {
            return String::new();
        }
        // SAFETY: GetAdaptersAddresses returns NUL-terminated UTF-16 strings
        // that live as long as its buffer.
        unsafe {
            let length = (0..).take_while(|&i| *text.add(i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(text, length))
        }
    }

    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    let mut buffer: Vec<u64> = Vec::new();
    let mut result = ERROR_BUFFER_OVERFLOW;
    // Adapters can appear between the size query and the read; retry a little.
    for _ in 0..4 {
        buffer.resize((size as usize).div_ceil(8), 0);
        // SAFETY: the buffer is 8-byte aligned and `size` bytes long.
        result = unsafe {
            GetAdaptersAddresses(
                if include_ipv6 { AF_UNSPEC } else { AF_INET } as u32,
                flags,
                std::ptr::null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if result != ERROR_BUFFER_OVERFLOW {
            break;
        }
    }
    if result != ERROR_SUCCESS {
        return Vec::new();
    }
    let mut found: Vec<(u8, u32, IpAddr, bool)> = Vec::new();
    let mut adapter = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    // SAFETY: a linked list inside `buffer`, valid until it is dropped.
    unsafe {
        while let Some(current) = adapter.as_ref() {
            adapter = current.Next;
            // IF_TYPE_SOFTWARE_LOOPBACK.
            if current.OperStatus != IfOperStatusUp || current.IfType == 24 {
                continue;
            }
            let (rank, vpn) = windows_adapter_rank(
                &wide(current.FriendlyName),
                &wide(current.Description),
                current.IfType,
                !current.FirstGatewayAddress.is_null(),
            );
            let mut unicast = current.FirstUnicastAddress;
            while let Some(address) = unicast.as_ref() {
                unicast = address.Next;
                let socket = address.Address.lpSockaddr;
                if socket.is_null() {
                    continue;
                }
                let (ip, metric) = match (*socket).sa_family {
                    AF_INET => {
                        let ip = std::net::Ipv4Addr::from(u32::from_be(
                            (*socket.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr,
                        ));
                        if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
                            continue;
                        }
                        (IpAddr::V4(ip), current.Ipv4Metric)
                    }
                    AF_INET6 if include_ipv6 => {
                        let ip = std::net::Ipv6Addr::from((*socket.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte);
                        if ip.is_loopback() || ip.is_unicast_link_local() || ip.is_unspecified() || ip.is_multicast() {
                            continue;
                        }
                        (IpAddr::V6(ip), current.Ipv6Metric)
                    }
                    _ => continue,
                };
                found.push((rank, metric, ip, vpn));
            }
        }
    }
    found.sort();
    let mut seen = std::collections::HashSet::new();
    found.into_iter().filter(|(_, _, ip, _)| seen.insert(*ip)).collect()
}

/// LAN addresses a phone can reach, Wi-Fi and Ethernet first.
pub fn lan_addresses() -> Vec<IpAddr> {
    network_addresses().into_iter().map(|(ip, _)| ip).collect()
}

/// Ranked media ICE candidates `(tier, metric, ip)`, including usable IPv6 and
/// VPN interfaces while keeping physical LAN adapters ahead of virtual/VPN paths.
/// Pairing keeps its existing IPv4 address preference and URL representation.
pub(crate) fn media_addresses() -> Vec<(u8, u32, IpAddr)> {
    #[cfg(windows)]
    {
        network_adapters(true).into_iter().map(|(rank, metric, ip, _)| (rank, metric, ip)).collect()
    }
    #[cfg(not(windows))]
    {
        if_addrs::get_if_addrs()
            .unwrap_or_default()
            .into_iter()
            .map(|interface| {
                let (rank, _) = interface_rank(&interface.name);
                (rank, 0, interface.ip())
            })
            .collect()
    }
}

/// Plain and optional encrypted base URLs for an address typed by hand. A bare
/// host gets WinPalm's port; a URL is used as given, so a reverse proxy on the
/// default HTTPS port works. An HTTPS URL is only advertised when the address
/// explicitly specifies `https://` or the local CA can certify the host. `None`
/// if the address isn't usable.
pub(crate) fn custom_link(address: &str, port: u16) -> Option<(String, Option<String>)> {
    let address = address.trim();
    let (scheme, authority) = match address.split_once("://") {
        Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest.trim_end_matches('/')),
        None => (None, address.trim_end_matches('/')),
    };
    let (plain, authority) = match scheme.as_deref() {
        Some("https") => ("https", authority.to_string()),
        Some("http") => ("http", authority.to_string()),
        Some(_) => return None,
        None if authority.starts_with('[') => {
            let (_, after) = authority.split_once(']')?;
            ("http", if after.is_empty() { format!("{authority}:{port}") } else { authority.to_string() })
        }
        None if authority.matches(':').count() > 1 => ("http", format!("[{authority}]:{port}")),
        None if authority.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) => {
            ("http", authority.to_string())
        }
        None => ("http", format!("{authority}:{port}")),
    };
    let name = server::host_name(&authority);
    let valid = match name.strip_prefix('[') {
        Some(rest) => rest.strip_suffix(']').is_some_and(|ip| ip.parse::<std::net::Ipv6Addr>().is_ok()),
        None => {
            !name.is_empty()
                && name
                    .split('.')
                    .all(|label| !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        }
    };
    if !valid {
        return None;
    }
    let secure = (plain == "https" || tls::permitted(&name)).then(|| format!("https://{authority}"));
    Some((format!("{plain}://{authority}"), secure))
}

/// The host name of a custom pairing address, which the server accepts in
/// addition to the names in [`server::local_host`].
pub(crate) fn custom_host_name(config: &HostConfig) -> Option<String> {
    let LinkHost::Custom { address } = &config.link_host else { return None };
    let (base, _) = custom_link(address, config.port)?;
    let (_, authority) = base.split_once("://")?;
    Some(server::host_name(authority))
}

struct Running {
    runtime: tokio::runtime::Runtime,
    shutdown: watch::Sender<bool>,
}

/// The WinPalm host: owns the input engine and the local server.
#[derive()]
pub struct CoreHost {
    shared: Arc<Shared>,
    _engine: Option<InputEngine>,
    running: Mutex<Option<Running>>,
}

impl CoreHost {
    pub(crate) fn with_shared(shared: Arc<Shared>, engine: Option<InputEngine>) -> Self {
        Self { shared, _engine: engine, running: Mutex::new(None) }
    }

    fn running(&self) -> MutexGuard<'_, Option<Running>> {
        self.running.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn close_sessions(&self, reason: &str, reconnect: bool) {
        self.shared.displays.cancel_access(&self.shared, None, None, "cancelled", reason);
        self.shared.displays.cancel(&self.shared, None, None, reason);
        let sessions: Vec<_> = self.shared.state().sessions.values().map(|s| s.tx.clone()).collect();
        for tx in sessions {
            let _ = tx.send(Outgoing::Close { reason: reason.into(), reconnect });
        }
    }

    fn close_device(&self, device_id: &str, reason: &str) {
        let sessions: Vec<_> = self
            .shared
            .state()
            .sessions
            .values()
            .filter(|s| s.info.device_id == device_id)
            .map(|s| (s.info.session, s.tx.clone()))
            .collect();
        for (id, tx) in sessions {
            self.shared.displays.forget(&self.shared, id);
            let _ = tx.send(Outgoing::Close { reason: reason.into(), reconnect: false });
        }
    }
}

type Notify = Box<dyn Fn(Notice) + Send>;
type Permission = Box<dyn Fn() -> bool + Send + Sync>;

impl CoreHost {
    fn build(
        config: HostConfig,
        delegate: Arc<dyn HostDelegate>,
        engine: impl FnOnce(Notify) -> (InputEngine, Permission),
    ) -> Arc<Self> {
        let slot: Arc<OnceLock<Weak<Shared>>> = Arc::new(OnceLock::new());
        let notify_slot = slot.clone();
        let notify: Notify = Box::new(move |notice: Notice| {
            if let Some(shared) = notify_slot.get().and_then(Weak::upgrade) {
                shared.notice(notice);
            }
        });
        let (engine, permission) = engine(notify);
        let shared = Arc::new(Shared::new(config, delegate, &engine, permission));
        let _ = slot.set(Arc::downgrade(&shared));
        Arc::new(Self::with_shared(shared, Some(engine)))
    }

    /// A host that logs input instead of posting it (development and demos).
    pub fn dry_run(config: HostConfig, delegate: Arc<dyn HostDelegate>) -> Arc<Self> {
        Self::build(config, delegate, |notify| {
            (InputEngine::spawn(crate::input::LogSink::default, notify), Box::new(|| true))
        })
    }
}

impl CoreHost {
    pub fn new(config: HostConfig, delegate: Arc<dyn HostDelegate>) -> Arc<Self> {
        #[cfg(windows)]
        return Self::build(config, delegate, |notify| {
            (
                InputEngine::spawn(crate::input::windows::WindowsSink::new, notify),
                Box::new(crate::input::windows::has_post_permission),
            )
        });
        #[cfg(not(windows))]
        Self::dry_run(config, delegate)
    }

    /// Start serving. Returns the port in use.
    pub fn start(&self) -> Result<u16, HostError> {
        let mut running = self.running();
        if running.is_some() {
            return Ok(self.shared.port.load(Ordering::Relaxed));
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("winpalm-net")
            .enable_all()
            .build()
            .map_err(|e| {
                let message = format!("could not start the network runtime: {e}");
                self.shared.emit(HostEvent::Failed { message: message.clone() });
                HostError::new(message)
            })?;
        let (shutdown, shutdown_rx) = watch::channel(false);
        let shared = self.shared.clone();
        let (port, taken) = runtime.block_on(server::start(shared, shutdown_rx)).map_err(|e| {
            let message = e.to_string();
            self.shared.emit(HostEvent::Failed { message: message.clone() });
            HostError::new(message)
        })?;
        *running = Some(Running { runtime, shutdown });
        drop(running);
        self.shared.emit(HostEvent::Started { port, preferred_port_taken: taken });
        if !self.shared.state().trust.intact() {
            self.shared.emit(HostEvent::Notice { message: DEVICES_UNREADABLE.into() });
        }
        self.shared.report_removals();
        Ok(port)
    }

    pub fn stop(&self) {
        let Some(running) = self.running().take() else {
            self.retry_unsaved();
            return;
        };
        self.close_sessions(STOPPED_SHARING, true);
        let _ = running.shutdown.send(true);
        self.shared.cancel_voices();
        // Give sessions a moment to send their goodbye frames.
        std::thread::sleep(Duration::from_millis(100));
        running.runtime.shutdown_timeout(Duration::from_secs(1));
        // Session tasks may have been dropped mid-flight; release their input
        // and stop any dictation they left running.
        let ids: Vec<SessionId> = self.shared.state().sessions.drain().map(|(id, _)| id).collect();
        for id in ids {
            self.shared.interrupts.end(id);
            self.shared.engine(Command::EndSession(id));
            self.shared.delegate.voice_stop(id, true);
        }
        // A delegate start may have been in flight during runtime shutdown.
        // With sessions removed, cancel its registration under the voice lock.
        self.shared.cancel_voices();
        let approvals: Vec<u64> = self.shared.state().approvals.drain().map(|(id, _)| id).collect();
        for id in approvals {
            self.shared.emit(HostEvent::ApprovalEnded { id });
        }
        // Housekeeping has stopped, and CmdPalm may be about to quit.
        self.retry_unsaved();
        self.shared.emit(HostEvent::Stopped);
        self.shared.emit(HostEvent::SessionsChanged);
    }

    pub fn is_running(&self) -> bool {
        self.running().is_some()
    }

    pub fn update_config(&self, config: HostConfig) {
        let previous = self.shared.config();
        *self.shared.config.write().unwrap_or_else(|p| p.into_inner()) = Arc::new(config.clone());
        self.shared.housekeeping_wake.notify_one();
        if previous.allow_shell && !config.allow_shell {
            self.shared.interrupts.cancel_shell();
        }
        if previous.voice_available && !config.voice_available {
            self.shared.cancel_voices();
        }
        if previous.display_enabled && !config.display_enabled {
            self.shared.displays.cancel_access(
                &self.shared,
                None,
                None,
                "cancelled",
                "Screen mirroring was turned off on the PC.",
            );
            self.shared.displays.cancel(&self.shared, None, None, "Screen mirroring was turned off on the PC.");
        }
        if previous.allow_shell != config.allow_shell
            || previous.voice_available != config.voice_available
            || previous.display_enabled != config.display_enabled
        {
            self.shared.send_features();
        }
        if previous.link_host != config.link_host || previous.host_name != config.host_name {
            if self.is_running() {
                server::refresh_identity_now(&self.shared);
            }
            self.shared.emit(HostEvent::PairingChanged);
        }
    }

    pub fn network_changed(&self) {
        self.shared.housekeeping_wake.notify_one();
    }

    pub fn pairing_info(&self) -> PairingInfo {
        let config = self.shared.config();
        let port = self.shared.port.load(Ordering::Relaxed);
        let network = network_addresses();
        let addresses: Vec<IpAddr> = network.iter().map(|(ip, _)| *ip).collect();
        let lan_ip = addresses.iter().map(IpAddr::to_string).find(|candidate| tls::permitted(candidate));
        let vpn_ip = network
            .iter()
            .filter(|(_, vpn)| *vpn)
            .map(|(ip, _)| ip.to_string())
            .find(|candidate| tls::permitted(candidate));
        let fallback_ip = lan_ip.clone().unwrap_or_else(|| "127.0.0.1".into());
        let host = config.host_name.trim().trim_end_matches('.').to_string();
        let custom = match &config.link_host {
            LinkHost::Custom { address } => custom_link(address, port),
            _ => None,
        };
        let (address, secure_address) = match custom {
            Some((addr, Some(secure))) => (addr, secure),
            Some((addr, None)) => {
                // The local CA cannot certify arbitrary suffixes (such as `.ts.net`
                // or `.lan`) or IPv6 addresses. Fall back to a certified local address.
                let secure_host =
                    vpn_ip.or(lan_ip).or_else(|| tls::permitted(&host).then(|| host.clone())).unwrap_or(fallback_ip);
                (addr, format!("https://{secure_host}:{port}"))
            }
            None => {
                let link_host = match &config.link_host {
                    LinkHost::IpAddress => fallback_ip.clone(),
                    LinkHost::HostName | LinkHost::Custom { .. } if !host.is_empty() => host,
                    LinkHost::HostName | LinkHost::Custom { .. } => fallback_ip.clone(),
                };
                // Bare Windows computer names are not within the local CA's
                // DNS constraints. Advertise its certified IP for HTTPS instead.
                let secure_host = if tls::permitted(&link_host) { &link_host } else { &fallback_ip };
                (format!("http://{link_host}:{port}"), format!("https://{secure_host}:{port}"))
            }
        };
        let mut state = self.shared.state();
        let now = Instant::now();
        state.pairing.refresh(now);
        let info = PairingInfo {
            link: format!("{address}/#pair={}", state.pairing.code()),
            secure_address,
            address,
            pin: state.pairing.pin().to_string(),
            expires_in_secs: state.pairing.expires_in(now).as_secs() as u32,
            port,
            addresses: addresses.iter().map(IpAddr::to_string).collect(),
            vpn_addresses: network.iter().filter(|(_, vpn)| *vpn).map(|(ip, _)| ip.to_string()).collect(),
            ca_fingerprint: String::new(),
        };
        drop(state);
        let fingerprint = self
            .shared
            .tls
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|id| id.ca_fingerprint.clone())
            .unwrap_or_default();
        PairingInfo { ca_fingerprint: fingerprint, ..info }
    }

    /// Invalidate the current QR code and PIN.
    pub fn renew_pairing(&self) {
        self.shared.state().pairing.rotate(Instant::now());
        self.shared.emit(HostEvent::PairingChanged);
    }

    /// Tell the core whether the PIN is on screen. The PIN is only accepted
    /// while it is shown, and for a few minutes after it is hidden.
    pub fn set_pin_shown(&self, shown: bool) {
        self.shared.state().pairing.set_pin_shown(shown, Instant::now());
    }

    pub fn connected_devices(&self) -> Vec<ConnectedDevice> {
        let mut list: Vec<_> = self.shared.state().sessions.values().map(|s| s.info.clone()).collect();
        list.sort_by_key(|d| d.connected_at);
        list
    }

    pub fn trusted_devices(&self) -> Vec<TrustedDevice> {
        self.shared
            .state()
            .trust
            .devices()
            .into_iter()
            .map(|d| TrustedDevice { name: auth::visible_name(&d.name), ..d })
            .collect()
    }

    pub fn trust_store_intact(&self) -> bool {
        self.shared.state().trust.intact()
    }

    pub fn forget_device(&self, id: String) {
        let removed = self.shared.state().trust.remove(&id);
        // Before any disk work, which can be slow or fail.
        self.close_device(&id, "This device was removed on the PC. Pair again to reconnect.");
        self.shared.save_trust();
        self.shared.remove_device_files(Some(std::slice::from_ref(&id)));
        if removed {
            self.shared.emit(HostEvent::DevicesChanged);
        }
    }

    pub fn removal_issue(&self) -> Option<RemovalIssue> {
        *self.shared.removal_issue.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether [`CoreHost::forget_all_devices`] has anything to delete. That
    /// can be so with no paired devices, after their list was damaged.
    pub fn has_device_data(&self) -> bool {
        let (listed, damaged) = {
            let state = self.shared.state();
            let trust = &state.trust;
            let listed = !trust.devices().is_empty() || !trust.intact() || trust.revocation_failed();
            (listed, trust.quarantined_file())
        };
        listed
            || !self.shared.device_settings().ids().is_empty()
            || !self.shared.leftovers().is_empty()
            || damaged.is_some_and(|path| path.exists())
    }

    /// Finish removals, and save other device changes, that failed earlier.
    pub fn retry_unsaved(&self) {
        self.shared.retry_unsaved();
    }

    pub fn forget_all_devices(&self) {
        self.shared.state().trust.clear();
        self.close_sessions("All devices were removed on the PC. Pair again to reconnect.", false);
        self.shared.save_trust();
        self.shared.remove_device_files(None);
        self.shared.emit(HostEvent::DevicesChanged);
    }

    pub fn rename_device(&self, id: String, name: String) {
        let renamed = {
            let mut state = self.shared.state();
            let renamed = state.trust.rename(&id, &name);
            if renamed {
                let shown = auth::visible_name(&state.trust.name(&id).unwrap_or_default());
                for session in state.sessions.values_mut().filter(|s| s.info.device_id == id) {
                    session.info.name = shown.clone();
                }
            }
            renamed
        };
        self.shared.save_trust();
        if renamed {
            self.shared.emit(HostEvent::DevicesChanged);
            self.shared.emit(HostEvent::SessionsChanged);
        }
    }

    pub fn disconnect(&self, session: u64) {
        self.shared.displays.forget(&self.shared, session);
        if let Some(live) = self.shared.state().sessions.get(&session) {
            let _ = live.tx.send(Outgoing::Close { reason: "Disconnected from the PC.".into(), reconnect: false });
        }
    }

    pub fn respond_approval(&self, id: u64, allow: bool) {
        let pending = self.shared.state().approvals.remove(&id);
        if let Some(pending) = pending {
            let _ = pending.reply.send(allow);
            self.shared.emit(HostEvent::ApprovalEnded { id });
        }
    }

    /// Ignore all input from devices until resumed. Held keys are released.
    pub fn set_paused(&self, paused: bool) {
        {
            let mut state = self.shared.state();
            if state.paused == paused {
                return;
            }
            state.paused = paused;
        }
        self.shared.interrupts.set_paused(paused);
        // Release held input and notify the phone before waiting for a slow
        // native recognizer startup to leave the voice lock.
        self.shared.engine(Command::SetPaused(paused));
        self.shared.broadcast(ServerMessage::Paused { paused });
        if paused {
            self.shared.displays.cancel_access(
                &self.shared,
                None,
                None,
                "cancelled",
                "Screen mirroring is paused on the PC.",
            );
            self.shared.displays.cancel(&self.shared, None, None, "Screen mirroring is paused on the PC.");
            self.shared.cancel_voices();
        }
    }

    pub fn is_paused(&self) -> bool {
        self.shared.state().paused
    }

    /// The PC's active keyboard layout changed.
    pub fn set_layout(&self, layout: KeyboardLayout) {
        self.shared.engine(Command::Layout(LayoutMap::from_layout(&layout)));
        self.shared.state().layout = Some(layout.clone());
        self.shared.broadcast(ServerMessage::Layout { layout });
    }

    pub fn set_volume_state(&self, value: f32, muted: bool) {
        let volume = VolumeState { value: value.clamp(0.0, 1.0), muted };
        {
            let mut state = self.shared.state();
            if state.volume == Some(volume) {
                return;
            }
            state.volume = Some(volume);
        }
        self.shared.broadcast(ServerMessage::Volume(volume));
    }

    pub fn clear_volume_state(&self) {
        if self.shared.state().volume.take().is_some() {
            self.shared.broadcast(ServerMessage::VolumeUnavailable);
        }
    }

    /// Apps launched, quit, hid or changed focus.
    pub fn apps_changed(&self) {
        self.shared.broadcast(ServerMessage::AppsChanged);
    }

    pub fn set_active_app(&self, id: Option<String>) {
        let id = id.filter(|id| crate::deck::valid_app_id(id));
        let mut state = self.shared.state();
        if state.active_app == id {
            return;
        }
        state.active_app.clone_from(&id);
        for live in state.sessions.values().filter(|live| live.follows_active_app) {
            let _ = live.tx.send(Outgoing::Message(ServerMessage::ActiveApp { app_id: id.clone() }));
        }
    }

    pub fn set_input_timing(&self, repeat_delay_ms: u32, repeat_interval_ms: u32, double_click_ms: u32) {
        let defaults = Tuning::default();
        let ms = |v: u32, lo: u64, hi: u64| Duration::from_millis((v as u64).clamp(lo, hi));
        self.shared.engine(Command::Tuning(Tuning {
            key_repeat_delay: ms(repeat_delay_ms, 100, 3_000),
            key_repeat_interval: ms(repeat_interval_ms, 15, 2_000),
            double_click_interval: ms(double_click_ms, 150, 5_000),
            ..defaults
        }));
    }

    /// Input permission was granted or revoked (e.g. UAC/elevated window).
    pub fn permission_changed(&self) {
        if !(self.shared.permission)() {
            self.shared.displays.interrupt_input(&self.shared);
        }
        self.shared.send_features();
    }

    /// Only native Windows settings can grant this capability. An unremembered
    /// connection claiming the same device ID never inherits a stored grant.
    pub fn set_display_allowed(&self, id: String, allowed: bool) {
        let sessions = {
            let mut state = self.shared.state();
            state.trust.set_display_allowed(&id, allowed);
            state
                .sessions
                .values_mut()
                .filter(|s| s.info.device_id == id && s.info.remembered)
                .map(|s| {
                    s.info.display_allowed = allowed;
                    if !allowed {
                        s.display_epoch = s.display_epoch.wrapping_add(1);
                    }
                    s.info.session
                })
                .collect::<Vec<_>>()
        };
        if !allowed {
            for session in &sessions {
                self.shared.displays.forget(&self.shared, *session);
            }
        }
        for session in sessions {
            if allowed {
                self.shared.displays.cancel_access(
                    &self.shared,
                    Some(session),
                    None,
                    "allowed",
                    "Screen mirroring was allowed on the PC.",
                );
            }
            self.shared.send_to(session, ServerMessage::DisplayAccess { allowed });
        }
        self.shared.save_trust();
        self.shared.emit(HostEvent::DevicesChanged);
    }

    pub fn set_session_display_allowed(&self, session: u64, allowed: bool) {
        let changed = {
            let mut state = self.shared.state();
            if let Some(live) = state.sessions.get_mut(&session).filter(|s| !s.info.remembered) {
                live.info.display_allowed = allowed;
                if !allowed {
                    live.display_epoch = live.display_epoch.wrapping_add(1);
                }
                true
            } else {
                false
            }
        };
        if !changed {
            return;
        }
        if !allowed {
            self.shared.displays.forget(&self.shared, session);
        }
        self.shared.send_to(session, ServerMessage::DisplayAccess { allowed });
        if allowed {
            self.shared.displays.cancel_access(
                &self.shared,
                Some(session),
                None,
                "allowed",
                "Screen mirroring was allowed on the PC.",
            );
        }
        self.shared.emit(HostEvent::SessionsChanged);
    }

    pub fn display_sources(
        &self,
        session: u64,
        request_id: u32,
        displays: Vec<crate::protocol::DisplayInfo>,
        message: Option<String>,
    ) {
        self.shared.displays.sources(&self.shared, session, request_id, displays, message);
    }

    pub fn respond_display_approval(&self, id: u64, allow: bool) -> bool {
        self.shared.displays.respond_access(&self.shared, id, allow)
    }

    pub fn pending_display_approvals(&self) -> Vec<crate::api::DisplayApprovalRequest> {
        self.shared.displays.pending_access()
    }

    pub fn set_display_awake(&self, awake: bool) {
        self.shared.displays.set_awake(&self.shared, awake);
    }

    pub fn display_frame(
        &self,
        session: u64,
        generation: u64,
        data: Vec<u8>,
        timestamp_us: u64,
        keyframe: bool,
    ) -> bool {
        self.shared.displays.frame(&self.shared, session, generation, data, timestamp_us, keyframe)
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub(crate) fn try_display_frame(
        &self,
        session: u64,
        generation: u64,
        data: Vec<u8>,
        timestamp_us: u64,
        keyframe: bool,
    ) -> Result<(), Vec<u8>> {
        self.shared.displays.try_frame(&self.shared, session, generation, data, timestamp_us, keyframe)
    }

    pub fn display_capture_active(&self, session: u64, generation: u64) -> bool {
        self.shared.displays.capture_active(&self.shared, session, generation)
    }

    pub fn display_failed(&self, session: u64, generation: u64, message: String) {
        self.shared.displays.failed(&self.shared, session, generation, &message);
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn set_display_target(&self, session: u64, generation: u64, display_id: Option<u64>) {
        self.shared.displays.set_target(&self.shared, session, generation, display_id);
    }

    pub fn can_move_window(&self, session: u64) -> bool {
        !self.shared.should_stop(session) && (self.shared.permission)()
    }

    /// Lock, sleep, or native permission revocation ends viewing without
    /// preventing the existing input controls from reconnecting afterward.
    pub fn suspend_display(&self) {
        self.shared.displays.cancel_access(
            &self.shared,
            None,
            None,
            "cancelled",
            "Screen mirroring stopped on the PC.",
        );
        self.shared.displays.cancel(
            &self.shared,
            None,
            None,
            "Screen mirroring stopped on the PC. Unlock or wake the PC, then start viewing again.",
        );
    }

    pub fn voice_update(&self, session: u64, update: VoiceUpdate) {
        // Serialize delivery with revocation, including a rapid pause/resume.
        let mut voices = self.shared.voices();
        let Some(accepted) = voices.accepted.get_mut(&session) else { return };
        if !accepted.contains(&update.request_id) {
            return;
        }
        if matches!(
            update.state,
            crate::protocol::VoiceState::Stopped
                | crate::protocol::VoiceState::Unavailable
                | crate::protocol::VoiceState::Error
        ) {
            accepted.retain(|id| *id != update.request_id);
            if accepted.is_empty() {
                voices.accepted.remove(&session);
            }
            if voices.active.get(&session) == Some(&update.request_id) {
                voices.active.remove(&session);
            }
        }
        if self.shared.should_stop(session) || !self.shared.config().voice_available {
            return;
        }
        self.shared.send_to(
            session,
            ServerMessage::Voice {
                id: update.request_id,
                state: update.state,
                text: update.text,
                is_final: update.is_final,
                message: update.message,
            },
        );
    }

    pub fn deck_json(&self) -> String {
        // Formatted outside the state lock, which every device's session needs.
        let deck = self.shared.state().deck.clone();
        let pretty = serde_json::to_string_pretty(&deck).unwrap_or_default();
        // Deeply nested decks grow several times when indented; keep the export importable.
        if pretty.len() < MAX_DECK_FILE_BYTES { pretty } else { serde_json::to_string(&deck).unwrap_or_default() }
    }

    pub fn deck_summary(&self) -> Vec<DeckPageSummary> {
        let state = self.shared.state();
        state
            .deck
            .pages
            .iter()
            .map(|page| DeckPageSummary { name: page.name.clone(), buttons: page.tiles.len() as u32 })
            .collect()
    }

    pub fn set_deck_json(&self, json: String) -> Result<(), HostError> {
        let deck = crate::deck::parse(&json).map_err(|e| HostError::new(e.to_string()))?;
        server::save_deck(&self.shared, deck).map_err(|e| HostError::new(e.to_string()))
    }

    pub fn reset_deck(&self) -> Result<(), HostError> {
        server::save_deck(&self.shared, Deck::default()).map_err(|e| HostError::new(e.to_string()))
    }

    /// The CA certificate (DER) to install on devices for trusted HTTPS.
    pub fn ca_certificate(&self) -> Vec<u8> {
        self.shared
            .tls
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|id| id.ca_der.clone())
            .unwrap_or_default()
    }
}

impl Drop for CoreHost {
    fn drop(&mut self) {
        self.stop();
    }
}
