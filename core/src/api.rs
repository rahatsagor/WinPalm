//! Thread-safe desktop host contract; the C ABI is in `ffi`.

use crate::protocol::{AppEntry, AppOp, DisplayInfo, MediaKey, VoiceState};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostConfig {
    /// Preferred TCP port. If it is taken the next free port is used.
    pub port: u16,
    /// Where pairing data, the deck and certificates are stored.
    pub data_dir: String,
    /// Directory containing the built web client.
    pub web_root: String,
    /// Bonjour host name, e.g. `Studio.local`.
    pub host_name: String,
    /// The PC's display name shown on the phone.
    pub computer_name: String,
    pub app_version: String,
    /// Address used in the pairing link.
    pub link_host: LinkHost,
    /// Believe `X-Forwarded-*` headers on connections from this PC, for a
    /// reverse proxy in front of WinPalm. Off by default.
    pub allow_local_proxy: bool,
    pub allow_pin: bool,
    pub allow_approval: bool,
    /// Lets deck buttons run shell commands. Off by default.
    pub allow_shell: bool,
    /// Whether the PC can transcribe speech streamed from the phone.
    pub voice_available: bool,
    /// Screen mirroring needs a separate explicit opt-in on the PC.
    #[serde(default)]
    pub display_enabled: bool,
    /// Listen on 127.0.0.1 only. The Windows self-tests use this so they
    /// don't trigger the firewall prompt or accept network connections.
    #[serde(default)]
    pub loopback_only: bool,
}

/// Split a string into approximate user-perceived grapheme cluster byte ranges
/// without pulling in an external crate: handles combining marks, variation
/// selectors, regional indicator pairs, emoji modifiers, and ZWJ sequences.
fn grapheme_starts(text: &str) -> Vec<usize> {
    fn is_combining_or_extend(ch: char) -> bool {
        let cp = ch as u32;
        matches!(
            cp,
            0x0300..=0x036F
                | 0x0483..=0x0489
                | 0x0591..=0x05BD
                | 0x05BF
                | 0x05C1..=0x05C2
                | 0x05C4..=0x05C5
                | 0x05C7
                | 0x0610..=0x061A
                | 0x064B..=0x065F
                | 0x0670
                | 0x06D6..=0x06DC
                | 0x06DF..=0x06E4
                | 0x06E7..=0x06E8
                | 0x06EA..=0x06ED
                | 0x0711
                | 0x0730..=0x074A
                | 0x0900..=0x0903
                | 0x093A..=0x094F
                | 0x0951..=0x0957
                | 0x0962..=0x0963
                | 0x0981..=0x0983
                | 0x09BC
                | 0x09BE..=0x09CD
                | 0x09D7
                | 0x09E2..=0x09E3
                | 0x0E31
                | 0x0E34..=0x0E3A
                | 0x0E47..=0x0E4E
                | 0x1AB0..=0x1AFF
                | 0x1DC0..=0x1DFF
                | 0x200C..=0x200D
                | 0x20D0..=0x20FF
                | 0xFE00..=0xFE0F
                | 0xFE20..=0xFE2F
                | 0x1F3FB..=0x1F3FF
                | 0xE0020..=0xE007F
                | 0xE0100..=0xE01EF
        )
    }
    fn is_regional(ch: char) -> bool {
        (0x1F1E6..=0x1F1FF).contains(&(ch as u32))
    }

    let mut starts = Vec::new();
    let mut prev: Option<char> = None;
    let mut ri_run = 0usize;
    for (idx, ch) in text.char_indices() {
        let attach = !starts.is_empty()
            && (prev == Some('\u{200D}') || is_combining_or_extend(ch) || (is_regional(ch) && ri_run % 2 == 1));
        if !attach {
            starts.push(idx);
        }
        ri_run = if is_regional(ch) { ri_run + 1 } else { 0 };
        prev = Some(ch);
    }
    starts
}

impl HostConfig {
    pub(crate) fn home_screen_name(&self) -> Option<String> {
        const HEAD_LIMIT: usize = 3;
        const TAIL_LIMIT: usize = 8;

        let name: String = self.computer_name.chars().filter(|c| !c.is_control()).collect();
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let starts = grapheme_starts(name);
        if starts.len() <= HEAD_LIMIT + 1 + TAIL_LIMIT {
            return Some(name.into());
        }

        // Keep part of the preceding word when names share an ending such as "PC".
        let head = &name[..starts[HEAD_LIMIT]];
        let tail = &name[starts[starts.len() - TAIL_LIMIT]..];
        Some(format!("{}…{}", head.trim_end(), tail.trim_start()))
    }
}

/// Which address the pairing link and QR code use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LinkHost {
    /// The Bonjour name, which survives IP changes.
    HostName,
    /// The current LAN IP address, for networks without mDNS.
    IpAddress,
    /// An address chosen by the person: another of the PC's addresses (a
    /// VPN's, say), a name from their own DNS, or a URL such as
    /// `https://mac.example.com` for a reverse proxy. Its host name is also
    /// accepted by the server.
    Custom { address: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingInfo {
    /// Link encoded in the QR code. Contains the one-time pairing code in the
    /// URL fragment so it never reaches server logs or proxies.
    pub link: String,
    /// Address to type by hand, without the pairing code.
    pub address: String,
    pub secure_address: String,
    pub pin: String,
    pub expires_in_secs: u32,
    pub port: u16,
    pub addresses: Vec<String>,
    /// The subset of `addresses` on VPN interfaces.
    pub vpn_addresses: Vec<String>,
    pub ca_fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectedDevice {
    pub session: u64,
    pub device_id: String,
    pub name: String,
    pub model: String,
    pub address: String,
    pub connected_at: i64,
    pub secure: bool,
    pub remembered: bool,
    pub display_allowed: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowDisplayList {
    pub displays: Vec<DisplayInfo>,
    pub current_display_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub id: u64,
    pub device_name: String,
    pub model: String,
    pub address: String,
}

/// One deck page as Settings lists it, without its buttons' contents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeckPageSummary {
    pub name: String,
    pub buttons: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayApprovalRequest {
    pub id: u64,
    pub session: u64,
    pub device_name: String,
    pub model: String,
    pub address: String,
    pub remembered: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum HostEvent {
    Started {
        port: u16,
        preferred_port_taken: bool,
    },
    Stopped,
    Failed {
        message: String,
    },
    SessionsChanged,
    DevicesChanged,
    DeckChanged,
    PairingChanged,
    ApprovalRequested {
        request: ApprovalRequest,
    },
    /// The request was answered elsewhere or the device gave up.
    ApprovalEnded {
        id: u64,
    },
    DisplayApprovalRequested {
        request: DisplayApprovalRequest,
    },
    DisplayApprovalEnded {
        id: u64,
    },
    Paired {
        name: String,
    },
    /// Something the person at the PC should know (e.g. missing permission).
    Notice {
        message: String,
    },
    RemovalIssueChanged {
        issue: Option<RemovalIssue>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RemovalIssue {
    NotSaved,
    FilesLeft,
}

/// Actions that need Windows desktop services.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NativeCommand {
    MissionControl,
    Launchpad,
    FindPointer,
    LockScreen,
    SleepDisplay,
    Sleep,
    Minimize,
    CloseWindow,
    Screenshot,
}

/// Implemented by the Windows desktop host. Called from background threads; implementations
/// must be thread-safe and must not call back into [`crate::host::CoreHost`]
/// synchronously from the main thread while waiting on these calls.
pub trait HostDelegate: Send + Sync {
    fn on_event(&self, event: HostEvent);
    fn list_apps(&self) -> Vec<AppEntry>;
    /// PNG data for an app icon at `size` pixels.
    fn app_icon(&self, id: String, size: u32) -> Option<Vec<u8>>;
    /// Opening an app must wait for its window to activate, and stop waiting
    /// when control for the requesting session is revoked.
    fn app_action(&self, id: String, op: AppOp, session: u64) -> bool;
    fn supports_window_moves(&self) -> bool {
        false
    }
    fn window_displays(&self, _app_id: Option<String>) -> WindowDisplayList {
        WindowDisplayList::default()
    }
    /// Returns a message if the window could not be moved.
    fn move_window(&self, _session: u64, _app_id: String, _display_id: String) -> Option<String> {
        Some("Moving windows is unavailable on this PC.".into())
    }
    fn open_url(&self, url: String) -> bool;
    fn native(&self, command: NativeCommand) -> bool;
    fn automation_command(&self, name: String) -> Option<String>;
    fn platform_media(&self, key: MediaKey) -> bool;
    fn set_volume(&self, value: Option<f32>, muted: Option<bool>);
    fn clipboard_text(&self) -> Option<String>;
    fn set_clipboard_text(&self, text: String);
    /// Save the clipboard and replace it with `text` for a paste.
    fn begin_paste(&self, text: String) -> bool;
    /// Restore the clipboard saved by [`HostDelegate::begin_paste`].
    fn end_paste(&self);
    /// Return startup errors directly; synchronous voice-update callbacks
    /// here would reenter the voice lock before the recording is registered.
    fn voice_start(&self, session: u64, locale: Option<String>, request_id: Option<u32>) -> Result<(), String>;
    /// 16 kHz mono signed 16-bit little-endian PCM.
    fn voice_audio(&self, session: u64, pcm: Vec<u8>);
    fn voice_stop(&self, session: u64, cancel: bool);
    /// Queue capture work; capture and encoding never run on this callback.
    fn display_command(&self, session: u64, command: DisplayCommand);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DisplayProfile {
    ConstrainedBaseline,
    Main,
    High,
    ConstrainedHigh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayVideoFormat {
    pub profile: DisplayProfile,
    pub level: u8,
}

impl DisplayVideoFormat {
    pub(crate) fn from_profile_level_id(id: u32) -> Option<Self> {
        let [_, profile, constraints, level] = id.to_be_bytes();
        let profile = match profile {
            0x42 if constraints & 0x4f == 0x40 => DisplayProfile::ConstrainedBaseline,
            0x4d if constraints & 0x8f == 0x80 => DisplayProfile::ConstrainedBaseline,
            0x58 if constraints & 0xcf == 0xc0 => DisplayProfile::ConstrainedBaseline,
            0x4d if constraints & 0xaf == 0 => DisplayProfile::Main,
            0x64 if constraints == 0 => DisplayProfile::High,
            0x64 if constraints == 0x0c => DisplayProfile::ConstrainedHigh,
            _ => return None,
        };
        // Desktop capture requires at least Level 1.2. This also excludes
        // Level 1b, whose profile-level-id encodes it out of numerical order.
        matches!(level, 12 | 13 | 20..=22 | 30..=32 | 40..=42 | 50..=52 | 60..=62).then_some(Self { profile, level })
    }

    pub(crate) fn accepts(self, sequence: Self) -> bool {
        self.profile == sequence.profile && sequence.level <= self.level
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DisplayCommand {
    List {
        request_id: u32,
    },
    Start {
        generation: u64,
        display_id: String,
        max_dimension: u32,
        fps: u32,
        bitrate: u32,
        original: bool,
        patches: bool,
        video_formats: Vec<DisplayVideoFormat>,
    },
    Configure {
        generation: u64,
        fps: u32,
        bitrate: u32,
    },
    KeyFrame {
        generation: u64,
    },
    Stop {
        generation: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceUpdate {
    pub request_id: Option<u32>,
    pub state: VoiceState,
    pub text: Option<String>,
    pub is_final: bool,
    pub message: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("{message}")]
    Failed { message: String },
}

impl HostError {
    pub fn new(message: impl Into<String>) -> Self {
        HostError::Failed { message: message.into() }
    }
}
