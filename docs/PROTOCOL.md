# Wire protocol

The phone app and the PC use a control WebSocket. Screen media uses a separate
local WebRTC connection. This page describes
protocol version **1**. The definitions live in
[`core/src/protocol.rs`](../core/src/protocol.rs) and are mirrored in
[`web/src/lib/protocol.ts`](../web/src/lib/protocol.ts).

## Transport

The PC listens on one TCP port (8790 by default, or the next free port if
that one is taken). The same port serves plain HTTP and TLS; the server looks
at the first byte of each connection to tell them apart.

| Path | Purpose |
| --- | --- |
| `/` and other paths | The phone app (static files). |
| `/ws` | The WebSocket. The `Origin` header, when present, must match `Host` (see below for proxies). |
| `/api/info` | `{"name", "version", "protocol", "secure"}`. No authentication. |
| `/api/icon?id=<catalog id>&size=<px>&k=<session key>` | App icon as PNG, 64 to 512 px. Needs the `sessionKey` from `welcome`. |
| `/winpalm.crt` | The PC's certificate authority (DER), for installing on the phone. |

Only `GET` and `HEAD` without a body are accepted, and `/ws` needs `GET`. The `Host` header must be present and be
an IP address, `localhost`, a single-label name, a name under `.local`,
`.home.arpa` or `.internal`, or the host of the custom pairing address set on
the PC. Anything else gets `421`,
so a website can't reach the server through DNS rebinding. Messages are
limited to 1 MiB.

When **Accept connections through a proxy on this PC** is on, a reverse
proxy on the PC itself may connect over loopback. For loopback connections
with `X-Forwarded-For`, the server
takes the client address from the last entry of the last `X-Forwarded-For`
header (with or without a port), treats the connection as encrypted when the
last `X-Forwarded-Proto` header is `https`, and checks the last
`X-Forwarded-Host` header (or `Host`) in place of `Host`, including for the
WebSocket `Origin` check. The forwarded headers are ignored otherwise, and
always on connections from other machines. The app must be served from `/`.

Text frames carry JSON objects with a `t` field naming the message type.
Field names are camelCase. Pointer data uses binary frames.

## Session

```text
phone                          PC
  │ hello ───────────────────▶ │
  │                            │  checks token / code / PIN,
  │ ◀─────────────── pending   │  or asks the person at the PC
  │ ◀── welcome  (or denied)   │
  │ ping ──▶  ◀── pong         │  every 2 s
  │ input, actions ──▶         │
  │ ◀── state updates          │
  │ ◀── bye                    │  disconnected, removed, shutting down
```

The first message must be `hello`, within 10 seconds:

```json
{
  "t": "hello",
  "v": 1,
  "device": { "id": "uuid", "name": "Living room iPhone", "model": "iPhone" },
  "auth": { "method": "token", "token": "…" },
  "remember": true
}
```

`device.id` is a stable random ID of up to 128 printable ASCII characters
without spaces; the phone app uses a UUID. Other IDs are `denied` as
`incompatible`.

`auth.method` is one of:

| Method | Fields | Meaning |
| --- | --- | --- |
| `token` | `token` | Reconnect with the token issued at pairing. |
| `pair` | `code` | The single-use code from the QR link (`/#pair=<code>`). |
| `pin` | `pin` | The six-digit PIN shown on the PC. It works only while the PC shows it, and for three minutes after. |
| `approve` | | Ask the person at the PC to accept. The PC replies `pending` and waits up to two minutes. |

If the saved trust file is unreadable or from an unsupported version, token
authentication and remembered pairing receive `denied` with `reason: "busy"`
and `retryAfter: 5`. This is retryable and must not erase the phone token.

On success the PC sends `welcome`:

| Field | Meaning |
| --- | --- |
| `v` | Protocol version. |
| `host` | `{name, version, os}`. |
| `sessionKey` | Short-lived key for `/api/icon`. |
| `token` | Present after a new pairing with `remember: true`. Store it and use it for `token` auth. |
| `features` | `{voice, shell, secure, permission, display, displayRequests, displayOriginal}`: voice typing available, shell commands allowed, connection is TLS, Windows permits input to the foreground desktop and integrity level, screen mirroring enabled globally, native screen-access requests supported, lossless HD text supported. Display fields are absent on older hosts. They do not themselves grant this device screen access. |
| `deck` | The current deck (see below). |
| `deckRevision` | The revision of the current deck during this host run. Missing on older hosts. Send it with `deckSave` to avoid overwriting newer changes. |
| `layout` | The PC's keyboard layout, if known. |
| `volume` | `{value: 0–1, muted}`, if the output device has a volume control. |
| `capsLock` | Whether Caps Lock is on. |
| `paused` | Input is paused on the PC. |
| `settings` | `{settings, updatedAt}`: the settings this device saved with `settingsSave`, if the PC has any (see [Phone settings](#phone-settings)). |
| `settingsSaveAck` | True when `settingsSave` request IDs receive a persistence acknowledgement. Missing on older hosts. |

Otherwise the PC sends `denied` and closes the connection:

| `reason` | Meaning |
| --- | --- |
| `unknown` | The token is unknown or was revoked. Pair again. |
| `wrongPin` | The PIN is wrong, or it changed since the phone saw it. |
| `pinClosed` | The PIN isn't shown on the PC right now. Open the WinPalm menu on the PC and try again. Not counted as a wrong attempt. |
| `expiredCode` | The QR code is wrong, expired or already used. |
| `rejected` | The person at the PC declined or didn't answer in time, or this pairing method is turned off. |
| `blocked` | Too many wrong PINs, or too many approval requests declined, unanswered or abandoned. `retryAfter` gives seconds to wait. |
| `busy` | Too many approval requests are already waiting. |
| `incompatible` | Unsupported protocol version or invalid device info. |

The phone sends `ping` (`{"t":"ping","id":n}`) every two seconds and the PC
answers `pong` with the same `id`. A connection silent for 8 seconds is
treated as gone, and everything that device was holding (keys, buttons) is
released. Before that, a held key stops repeating after 3 seconds without any
message, and held keys and buttons are released after 6.

## Phone → PC

### Input

Key codes are the stable CmdPalm wire positions, **not Windows virtual-key codes**.
`core/src/input/windows_keys.rs` maps them to Windows set-1 scan codes. Modifiers are
a bitmask:

| Bit | Modifier |
| --- | --- |
| 1 | Windows logo |
| 2 | Shift |
| 4 | Alt |
| 8 | Ctrl |
| 16 | Local function-row modifier; Windows has no universal Fn scan code |
| 256 | Right Windows logo |
| 512 | Right Shift |
| 1024 | Right Alt (AltGr on layouts that have it) |
| 2048 | Right Ctrl |

A plain modifier bit is satisfied by either side's key when one is already
held, and otherwise presses the left key. A right-side bit presses that exact
key, for apps and tools that tell the two apart, such as AutoHotkey hotkeys on
right Ctrl. Deck actions use the plain bits only. The PC ignores a message with
any other bit.

| Message | Fields | Meaning |
| --- | --- | --- |
| `key` | `code`, `down`, `mods`, `repeat` (default true) | Press or release a key. `mods` are held only around this key. The PC repeats held keys at its own repeat rate unless `repeat` is false. |
| `tap` | `code`, `mods` | Press and release as one combo. Use this for shortcuts so a lost packet can't leave a modifier stuck. |
| `button` | `button`, `op`, `mods` | Mouse button `left`, `right`, `middle`, `back` or `forward`; `op` is `down`, `up` or `click`. |
| `media` | `key`, `op` | `volumeUp`, `volumeDown`, `mute`, `brightnessUp`, `brightnessDown`, `playPause`, `next`, `previous`, `fastForward`, `rewind`, `illuminationUp`, `illuminationDown`, `illuminationToggle`. |
| `text` | `text`, `mode` | Type text, up to 64 KiB; longer text gets a `notice` with code `tooLong`. `mode` is `unicode` (default), `keystrokes` (real key presses through the PC's layout) or `paste`. |
| `edit` | `delete`, `insert` | Delete characters before the caret (at most 4 096), then type `insert` (up to 64 KiB; longer gets a `notice` with code `tooLong`). Used for live typing and autocorrect. |
| `release` | | Release everything this device holds. |

### Binary frames

Little-endian. The first byte is the type.

| Byte | Layout | Meaning |
| --- | --- | --- |
| `0x01` | `dx: f32, dy: f32` | Move the pointer by this many points. |
| `0x02` | `phase: u8, dx: f32, dy: f32` | Scroll by pixels. Phases: 0 none (a plain wheel step), 1 began, 2 changed, 4 ended, 8 cancelled. A new `began` ends a gesture still in progress. |
| `0x03` | `vx: f32, vy: f32` | Fingers lifted while scrolling at this velocity (px/s). The PC continues with momentum. |
| `0x04` | | A finger touched the surface; stops momentum. |
| `0x05` | `kind: u8, phase: u8, value: f32` | A pinch for apps to handle. Kind 1 is zoom: `value` is the change in magnification, as a fraction, and phases are as for scrolling. The PC holds Ctrl and sends fine wheel steps, as a precision touchpad does, and ends a zoom that stops getting updates for a second. Kinds 2 (rotate) and 3 (smart zoom) are CmdPalm's; Windows has no system-wide equivalent, so the PC ignores them and the phone never sends them. |
| `0x10` | `pcm: i16…` | Microphone audio for voice typing: 16 kHz, mono. |

### Actions

`{"t":"action","action":{…},"id":n}` runs an action. If `id` is given, the PC
answers with `actionResult` (`{id, ok, message?}`). A failed action without an
`id` still gets an `actionResult`, with no `id`, and so does an action the PC
can't read. Actions are the same objects deck buttons store, tagged by `kind`:

| `kind` | Fields |
| --- | --- |
| `keys` | `code`, `mods`, `char` (optional letter, so the shortcut follows the key with that label on non-QWERTY layouts) |
| `text` | `text`, `enter` |
| `media` | `key` |
| `app` | `id` (opaque catalog identifier), `op`: `open`, `toggle`, `hide`, `quit` |
| `url` | `url`, with surrounding spaces ignored. `http:`, `https:` and `mailto:` work normally; other schemes (including `file:`, `ssh:`, `sftp:`, `ftps:`, `dav:`, `davs:`, `webdav:`, `webdavs:` and `vnc:`) require shell permission. `javascript:` and `data:` are always refused |
| `system` | `name`, e.g. `missionControl`, `launchpad`, `lockScreen`, `screenshotArea`; see `SystemAction` |
| `shortcut` | `name` of an owner-configured PowerShell automation; shell permission is required |
| `shell` | `command`; refused unless allowed on the PC. Pause, disconnect, turning shell commands off, or a five-minute timeout terminates a running command's Windows job and its descendants. Programs a finished command started keep running. At most 32 commands are watched at once. |
| `mouse` | `button`, `clicks` |
| `delay` | `ms`, up to 10 000 |
| `sequence` | `steps`: up to 64 actions, nested at most 3 deep |

### Other requests

| Message | Fields | Reply |
| --- | --- | --- |
| `apps` | | `apps` |
| `appAction` | `id`, `op` | `appsChanged` once the app responds |
| `deckSave` | `deck`, optional `id` and `revision` | `deck` to every device after persistence succeeds. With `id`, also returns `deckSaved` with that ID, success and revision. A stale `revision` is rejected. Without `id`, failures use a `notice` with code `deck`. |
| `volume` | `value?`, `muted?` | `volume` |
| `clipboardSet` | `text`, up to 64 KiB | a `notice` with code `tooLong` if it is longer |
| `clipboardGet` | | `clipboard`, cut to 64 KiB (UTF-8) |
| `voiceStart` | `locale?`, optional `id` unique to this dictation | `voice` updates with the same `id` |
| `voiceStop` | `cancel`, optional `id` | final `voice` update when not cancelled; a stale ID cannot stop a newer dictation |
| `settingsSave` | `settings`, `updatedAt`, optional `id` | With an ID, `settingsSaved` confirms persistence or explains a failure. Without an ID, only failures return a `notice` with code `settings`. |
| `settingsList` | | `settingsList` |
| `settingsCopy` | `from` (device ID), optional `id` (request ID) | `settings` with the same `id` if supplied, or a `notice` with code `settings` |

## PC → phone

| Message | Fields | Sent when |
| --- | --- | --- |
| `apps` | `apps: [{id, name, running, active, hidden}]` | Answer to `apps`. |
| `appsChanged` | | Apps launched, quit, hid or changed focus. Request `apps` again if the list is visible. |
| `deck` | `deck`, `revision` | The deck changed. Revisions are present on updated hosts. |
| `deckSaved` | `id`, `ok`, `revision`, `message?` | Answer to a `deckSave` with an ID, after persistence succeeds or the save is refused. Keep the edit’s draft until this reply. |
| `layout` | `layout` | The PC's input source changed. |
| `volume` | `value`, `muted` | Output volume changed. |
| `volumeUnavailable` | | The output device has no volume control (HDMI, for example). |
| `paused` | `paused` | Input was paused or resumed on the PC. While paused, the PC ignores input and refuses actions, text, clipboard and voice: `action` gets a failed `actionResult`, `voiceStart` gets `voice` with `unavailable`, and the others get a `notice` with code `paused`. Live typing (`edit`) is ignored like other input. Saving the deck and phone settings still works. |
| `capsLock` | `on` | Caps Lock turned on or off, from the PC's own keyboard or a phone. Text typed as key presses turns it off for its letters and back on afterwards, without this message. |
| `features` | `features` | Permissions or settings changed. |
| `notice` | `level`, `code`, `message` | Something the person should know, e.g. `secureInput` when a password field blocks typing. |
| `clipboard` | `text` | Answer to `clipboardGet`. |
| `voice` | `id?`, `state`, `text?`, `final`, `message?` | Voice typing: `listening`, `stopped`, `unavailable` or `error`. The ID identifies the dictation that produced this reply, including late final text. |
| `actionResult` | `id?`, `ok`, `message?` | Answer to an `action` with an `id`, or a failed action without one. |
| `settingsList` | `devices: [{id, name, model, updatedAt}]` | Answer to `settingsList`: other paired devices with saved settings, newest first. |
| `settingsSaved` | `id`, `ok`, `updatedAt`, `message?` | Answer to `settingsSave` with an ID. A successful reply reports the persisted timestamp, including an idempotent retry. |
| `settings` | `settings`, `updatedAt`, optional `id` | Answer to `settingsCopy`: that device's saved settings, with the request ID echoed if supplied. |
| `bye` | `reason`, `reconnect?` | The PC is closing the connection, with a message to show. `reconnect: true` means the PC stopped or restarted its server and the phone may reconnect with its token on its own; otherwise (disconnected or removed on the PC, protocol errors) it waits for the person to reconnect. |

### Save and dictation lifetimes

The optional Deck revisions, save IDs and voice IDs extend protocol 1 without
changing older requests. Updated clients wait for `deckSaved`; for an older
host without revisions, they accept an echo of the requested deck instead.
Only revision-aware saves detect conflicts. Undo history belongs to this
connection and is discarded after a remote edit or reconnect.

When `settingsSaveAck` is true, clients keep settings dirty until the matching
`settingsSaved` succeeds. A timeout or failed write can be retried with the
same timestamp and a fresh request ID. The phone retries three times with
backoff, then keeps an explicit retry available in Settings. Reconnecting
reconciles the PC's persisted copy again. Older hosts retain the original
send-and-reconcile behavior.

Pausing control or disabling voice cancels active recognition and invalidates
queued starts and late recognition results. Audio from the cancelled stream
is refused even after control resumes; the phone must send a new `voiceStart`.
Clients must release microphone tracks when paused, disconnected or voice is
disabled. Tagged replies from earlier dictations cannot end the active one.

### Keyboard layout

```json
{
  "id": "00000409",
  "name": "English (United States)",
  "iso": false,
  "keys": [{ "code": 0, "base": "a", "shift": "A", "option": "", "optionShift": "" }]
}
```

`dead` is a bitmask of levels that start a dead-key sequence (bit 0 base,
1 shift, 2 option, 3 option-shift). Their labels are for display only, and the
PC never uses them to type a character.

## Deck

```json
{
  "version": 1,
  "pages": [
    {
      "id": "main",
      "name": "Main",
      "columns": 4,
      "tiles": [
        {
          "id": "t1",
          "label": "Screenshot",
          "icon": { "kind": "symbol", "name": "camera" },
          "color": "#3b82f6",
          "action": { "kind": "system", "name": "screenshotArea" }
        }
      ]
    }
  ]
}
```

Limits: 1 to 24 pages, 1 to 8 columns and up to 64 tiles per page,
80-character labels, nonempty IDs of up to 128 bytes, and 4 096 bytes (UTF-8) of text,
URL or shell command per action. App IDs and shortcut names are limited to
512 bytes, a `keys` action's `char` to 16 bytes, an emoji icon to 64 bytes
and a symbol name to 128. `color` is `#rgb`, `#rgba`, `#rrggbb` or
`#rrggbbaa`. The PC rejects a deck that breaks these limits, and the sender
gets a `notice` explaining why.

The whole deck, as compact JSON, may be up to 1 044 480 bytes (UTF-8), 4 KiB
under the 1 MiB message limit so a `deckSave` always fits. The PC refuses a
larger save or import, but still loads a larger deck saved earlier so it can
be exported or trimmed.

Page IDs must be unique across a Deck. Button IDs must be unique within their
page. Invalid native imports and phone saves leave the previous Deck and
revision intact.

## Screen mirroring

Screen mirroring extends protocol version 1. Send listing and media requests
only to hosts advertising `features.display`; a false value means supported
but disabled globally, and a missing field identifies an older host. A disabled
host can answer listing requests with setup guidance. Access requests depend
on `features.displayRequests` and remain available when global viewing is off.
The browser receives video and does
not need camera access, `getDisplayMedia`, WebCodecs, or a secure context.
The PC captures monitors with DXGI Desktop Duplication and encodes video with
Media Foundation H.264. It prefers a compatible hardware encoder and uses the
Windows software encoder as a fallback. Screen audio is not captured. Media
and pictures never enter the control WebSocket or a recording file.

The General setting must enable screen mirroring, and each device needs a
separate screen-access grant in Devices. A phone can request approval when
`features.displayRequests` is true, even when global viewing is disabled. Only
the PC's native Allow action grants access. Requests expire after 60 seconds.
Remembered grants are per device and reset on re-pairing. Temporary connections
can receive access for their current session only. Phone messages never grant
access by themselves.

| Phone request | Fields | Meaning |
| --- | --- | --- |
| `displays` | `id` | Request the currently authorized display list. |
| `displayAccessRequest` | `id` | Request native approval when `features.displayRequests` is true. |
| `displayAccessCancel` | `id` | Cancel this session's matching pending request. |
| `displayStart` | `id`, `displayId`, `quality`, `sdp`, optional `patches` | Start a WebRTC offer for one listed display. `auto`, `battery`, and `sharp` use a receive-only video transceiver. `original` requires `features.displayOriginal` and uses a data channel. |
| `displayAlive` | `id` | Renew the visible viewing lease. The PC ends it after four seconds without renewal. |
| `displayStop` | `id` | Stop only the matching viewer owned by this session. |
| `displayFocus` | `id` | Move the pointer to the selected monitor. Also requires Windows input permission. |

| PC message | Fields | Meaning |
| --- | --- | --- |
| `displays` | `id`, `displays`, `canRequest`, optional `message` | Each source is `{id, name, width, height, main}`. IDs identify monitors; dimensions describe the source, not the scaled stream. Failures return an empty list and a message. `canRequest` permits showing the PC approval-request action. |
| `displayAccess` | `allowed` | The PC changed this device's screen-access grant. Refresh the display list; do not start viewing automatically. |
| `displayRequest` | `id`, `state`, optional `message` | `pending`, `allowed`, `denied`, `expired`, `cancelled`, or `error`. Approval enables listing, not automatic viewing. |
| `displayState` | `id`, `state`, optional `sdp`, optional `message` | `connecting`, `answer` with SDP, `streaming`, `stopped`, or `error`. `streaming` means native capture was requested; the phone should wait for video playback before showing it as live. |

The peer connection uses direct local IPv4/IPv6 ICE candidates, including
usable VPN interfaces. WinPalm does not use
external STUN/TURN services or cloud relays. A TCP-only reverse proxy cannot
carry the media path, and the network or VPN must allow direct UDP traffic to
the PC. WebRTC encrypts media automatically, but HTTP signaling remains
vulnerable to on-path modification.

Only one viewer can be active. Revocation, pause, lock, sleep, disconnect,
expired lease, monitor removal, or capture failure ends that viewer. The phone
tears down its peer and clears video on deactivation, hiding, or disconnect;
resuming requires another View action. Selecting a monitor does not move the
pointer. There is no desktop audio stream.

Refreshing the display list keeps an allowed active view. Overlapping native
queries are coalesced and answer the newest client request; immediate repeat
requests can use the cached list. A failed list does not clear a live view.
Single UDP send errors are treated as packet loss; a sustained send failure
ends the view. A live Windows capture holds display/system power requests,
which are released when that capture ends.

HD text (`original`) uses an ordered reliable data channel named
`cmdpalm.original`, protected by DTLS. The PC sends lossless PNG pictures at up
to four updates per second and preserves source pixels up to 3840 on the longer
edge and 3840 × 2160 pixels in total, in any shape or orientation, without
upscaling. Clients that send `patches: true` can also receive changed regions
after a full picture; older clients receive full pictures throughout.

Every binary message is at most 16 KiB. Its 16-byte header contains the four
ASCII bytes `CPNG` (full picture) or `CPAT` (patch), followed by three
little-endian u32 values for sequence, total payload length, and byte offset.
A full payload contains the PNG. A patch payload begins with four little-endian
u16 values for x, y, full width, and full height, followed by the cropped PNG.
Coordinates are measured in pixels from the top left. Each payload is limited
to 16 MiB. The phone validates chunk ordering, PNG dimensions, and patch bounds
before decoding.

The sender holds one in-flight transfer and one waiting update, caps SCTP
buffering at 256 KiB, and stops if a transfer takes more than 12 seconds. A full
picture may replace a waiting update. Dependent patches travel in order, and the
PC accumulates unsent changes while the waiting slot is occupied. The same
device grants, lease and stop controls apply to H.264 and HD text.

## Phone settings

Each remembered device can keep its own settings on the PC, so they survive
a cleared browser and can be copied to another device. The phone's own
storage stays the source of truth; the PC stores the object as it is.

```json
{ "t": "settingsSave", "settings": { "version": 1, "settings": { "theme": "dark" }, "keyboards": [] }, "updatedAt": 1750000000000 }
```

- `settings` must be a JSON object of at most 128 KiB. Its contents are up to
  the phone; the phone app sends `{version, settings, keyboards}` and leaves
  out per-device values such as the device name.
- `updatedAt` is when the person last changed a setting, in milliseconds since
  1970. The PC keeps a save only if it is not older than the copy it has.
- Only devices paired with `remember: true` are stored; for others,
  `settingsSave` is ignored. There is no reply on success.
- `welcome` carries the saved copy as `settings: {settings, updatedAt}`. The
  phone applies it when it is newer than its own settings and otherwise sends
  `settingsSave`.
- `settingsList` lists the other paired devices that have saved settings.
  `settingsCopy` with one of their `id`s answers with
  `{"t":"settings","settings":{…},"updatedAt":n}`. An optional numeric `id`
  is echoed in the reply so the phone can ignore a delayed answer to an older
  request. Reading this snapshot changes nothing on either device.
- The phone previews the available settings sections and custom keyboards.
  On confirmation it applies only checked sections, preserving preferences
  missing from older snapshots. Selected keyboards update matching IDs in
  place or are appended; other keyboards, their order, and the active keyboard
  are preserved. The resulting setup is saved as this device's own with a new
  `updatedAt`. Selections exceeding keyboard or backup-size limits are rejected
  before any changes are applied.
- Deck pages and buttons are shared by the PC, rather than stored in each
  device's settings. Only the device's Deck button size needs copying.

These messages are allowed while input is paused.

## Windows adaptations

`option` and `optionShift` hold AltGr (Ctrl+Alt) layout levels on Windows.
Compatibility system identifiers keep their protocol names: `missionControl`
and `appExpose` open Task View, `launchpad` opens Start, `spotlight` opens
Search, and `spaceLeft`/`spaceRight` switch virtual desktops. `hide` minimizes
app windows and `quit` requests a graceful close. Keyboard backlight media
messages return an unsupported-hardware notice. Brightness uses WMI for an
active internal panel, then DDC/CI for a supported external display. Fast
forward and rewind use Windows app commands and depend on the player.
