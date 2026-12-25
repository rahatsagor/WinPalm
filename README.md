<div align="center">

<img src="web/public/icon.svg" width="112" height="112" alt="WinPalm app icon" />

# WinPalm

### Your PC, in your palm.

See and control your Windows PC from your iPhone, iPad or Android phone.<br />
Screen mirroring, trackpad, keyboard, shortcut deck and voice typing, together in your browser.<br />
**No phone app. No account. Free and open source.**

<br />

<a href="https://github.com/rahatsagor/WinPalm/releases/latest/download/WinPalm-Setup.exe"><img src="https://img.shields.io/badge/Download_for_Windows-f9813d?style=for-the-badge&logo=windows&logoColor=white" alt="Download for Windows" height="36" /></a>
&nbsp;
<a href="https://winpalm.rsapplication.com"><img src="https://img.shields.io/badge/Website-1f1f1f?style=for-the-badge&logo=googlechrome&logoColor=white" alt="WinPalm website" height="36" /></a>
&nbsp;
<a href="https://winpalm.rsapplication.com/docs/"><img src="https://img.shields.io/badge/Docs-1f1f1f?style=for-the-badge&logo=readthedocs&logoColor=white" alt="Documentation" height="36" /></a>

<br />

[![Latest release](https://img.shields.io/github/v/release/rahatsagor/WinPalm?style=flat-square&label=release&color=f9813d)](https://github.com/rahatsagor/WinPalm/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/rahatsagor/WinPalm/ci.yml?branch=main&style=flat-square&label=checks)](https://github.com/rahatsagor/WinPalm/actions/workflows/ci.yml)
[![Windows x64 and ARM64](https://img.shields.io/badge/Windows-x64%20%2B%20ARM64-1f1f1f?style=flat-square)](#requirements)
[![AGPL-3.0 License](https://img.shields.io/badge/license-AGPL--3.0-1f1f1f?style=flat-square)](LICENSE)

[What’s new in 1.2](https://winpalm.rsapplication.com/docs/whats-new/) · [Guides](https://winpalm.rsapplication.com/guides/) · [Using a Mac? Meet CmdPalm](#using-a-mac-meet-cmdpalm)

<br />

<a href="https://winpalm.rsapplication.com"><img src="docs/media/hero.webp?v=b573f5e" width="800" alt="Control Windows by touch, pin a preview, find the pointer, switch Deck pages, move a window and dictate from Trackpad" /></a>

<sub><a href="https://winpalm.rsapplication.com/#film">▶ Watch the WinPalm 1.2 film (1:41)</a> · <a href="https://winpalm.rsapplication.com">Try the interactive demo</a></sub>

</div>

## Using a Mac? Meet CmdPalm.

<table>
<tr>
<td width="180" align="center" valign="middle">
<a href="https://github.com/rahatsagor/CmdPalm"><img src="docs/media/cmdpalm.svg" width="140" height="140" alt="CmdPalm app icon" /></a>
</td>
<td valign="middle">

<sub>ALSO FROM RS APPLICATION</sub>

### Your Mac, in your palm.

**[CmdPalm](https://github.com/rahatsagor/CmdPalm)** brings the same phone-to-computer idea to macOS, with native Mac input and integrations. Turn your phone into a Mac trackpad, keyboard and shortcut deck.

**[CmdPalm on GitHub →](https://github.com/rahatsagor/CmdPalm)** · [Website](https://cmdpalm.app) · [Mac documentation](https://cmdpalm.app/docs/)

</td>
</tr>
</table>

## Install and connect

**[Download and illustrated installation guide →](https://winpalm.rsapplication.com/download/)**

1. **[Download WinPalm-Setup.exe](https://github.com/rahatsagor/WinPalm/releases/latest/download/WinPalm-Setup.exe)** and run it. One installer chooses the native x64 or ARM64 app and includes its .NET runtime. No administrator access or separate runtime installation is needed.
2. **Open WinPalm** from Start. Allow Windows Firewall on your **Private** home network, and keep your phone and PC on that network.
3. **Scan the QR code** with your phone camera. You can also open the displayed address and enter its PIN, or request approval on the PC.
4. **Add to your phone's home screen** for an app-like experience.

Setup adds a Start menu shortcut. Desktop and sign-in shortcuts are optional. Closing the window keeps WinPalm in the notification area; reopen, pause or quit it from the tray. **Ctrl + Alt + Pause** toggles control when that shortcut is available.

Away from home? Use [Tailscale or a private VPN](#away-from-home-with-tailscale) and the PC’s VPN address.

New Home Screen shortcuts use a short version of the PC's name so you can tell your PCs apart. By default, enabling PIN pairing, pairing requests, local proxy access, screen mirroring or PowerShell commands requires the PC's own mouse or keyboard. **Settings → Devices → Let paired devices approve requests** lets paired devices approve those changes when every paired device is yours.

### New in 1.2.0

Tap, scroll, drag and pinch directly on the mirrored display. Rotate the picture on your phone, switch to **View only**, or pin a live preview while using another tab. Closing the pinned preview stops sharing.

Use **Find My Pointer**, dictate from Trackpad, customize Quick Actions and let Deck follow the active app. From Apps, move a window to another monitor without starting screen mirroring. See the [changelog](CHANGELOG.md) for the full release notes.

<table>
<tr>
<td width="33%" align="center"><strong>Quick Actions</strong></td>
<td width="33%" align="center"><strong>Simple typing</strong></td>
<td width="33%" align="center"><strong>Deck starters</strong></td>
</tr>
<tr>
<td align="center"><img src="docs/media/ui-trackpad.webp?v=b5c21d1" width="250" alt="Trackpad with a row of shortcuts, Find My Pointer and the dictation microphone" /></td>
<td align="center"><img src="docs/media/ui-simple.webp?v=b5c21d1" width="250" alt="Simple typing layout with more space above the text field" /></td>
<td align="center"><img src="docs/media/ui-starters.webp?v=b5c21d1" width="250" alt="Starter pages for PowerPoint and VS Code in the Deck editor" /></td>
</tr>
<tr>
<td align="center"><a href="https://winpalm.rsapplication.com/docs/trackpad-and-gestures/">Choose up to five shortcuts</a></td>
<td align="center"><a href="https://winpalm.rsapplication.com/docs/keyboard-and-typing/">Make room for the trackpad</a></td>
<td align="center"><a href="https://winpalm.rsapplication.com/docs/deck/">Link a page to an app</a></td>
</tr>
</table>

### Windows download and installation warnings

WinPalm is currently **unsigned**, so Windows cannot verify a trusted publisher signature. New or uncommon unsigned apps can trigger a warning in your browser while downloading and a separate Windows SmartScreen warning when opened. You may therefore see more than one confirmation.

Continue only if you downloaded **WinPalm-Setup.exe** from the [official GitHub Releases](https://github.com/rahatsagor/WinPalm/releases/latest) and trust the project:

<table>
<tr>
<td width="50%" valign="middle">

**1. Keep the download**

If your browser says the installer **isn't commonly downloaded**, choose **Keep**. In Microsoft Edge, you may also need **Show more → Keep anyway**.

If there is no warning, open **WinPalm-Setup.exe** from your downloads.

</td>
<td width="50%"><img src="docs/media/install-keep.jpg" width="440" alt="Illustration of the browser download warning for WinPalm-Setup.exe, with Keep highlighted" /></td>
</tr>
<tr>
<td width="50%" valign="middle">

**2. Choose More info**

Open the installer. If SmartScreen shows **Windows protected your PC**, select **More info** to show the app details.

</td>
<td width="50%"><img src="docs/media/install-more-info.jpg" width="440" alt="Illustration of Windows SmartScreen with More info highlighted" /></td>
</tr>
<tr>
<td width="50%" valign="middle">

**3. Run the installer**

Check that the app is **WinPalm-Setup.exe**. The publisher will be listed as **Unknown publisher** because this release is unsigned.

Choose **Run anyway**, if available, and follow the setup. Then open WinPalm from Start.

</td>
<td width="50%"><img src="docs/media/install-run-anyway.jpg" width="440" alt="Illustration of Windows SmartScreen showing WinPalm-Setup.exe and Unknown publisher, with Run anyway highlighted" /></td>
</tr>
</table>

<sub>Illustrations only. Wording may vary by browser or Windows version. [View the full download guide →](https://winpalm.rsapplication.com/download/)</sub>

These steps apply to unrecognized-app and reputation warnings. If a warning names a malware threat, stop and [report the exact detection](https://github.com/rahatsagor/WinPalm/issues). **Smart App Control or an organization policy can block unsigned apps without an individual override.** If **Run anyway** is unavailable, contact your administrator on a managed PC or wait for a signed release. We do not recommend disabling antivirus or Smart App Control. See [Microsoft's Smart App Control FAQ](https://support.microsoft.com/en-us/windows/security/threat-malware-protection/smart-app-control-frequently-asked-questions) and the [installation guide](https://winpalm.rsapplication.com/docs/getting-started/#windows-download-and-installation-warnings).

**Future signing:** we plan to purchase and renew a trusted Windows code-signing certificate if WinPalm gains enough adoption or sponsorship to cover the recurring cost. This will let Windows verify the publisher of future releases. Newly signed apps can still show SmartScreen warnings while reputation builds. [Microsoft explains signing and reputation](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation).

<details>
<summary><strong>Prefer a portable copy?</strong></summary>

Download the matching `win-x64.zip` or `win-arm64.zip` from [Releases](https://github.com/rahatsagor/WinPalm/releases/latest), extract the **whole ZIP** to a permanent folder and open `WinPalm.exe`. Keep `winpalm_core.dll`, `web/` and `Resources/` alongside it. Your architecture is listed in **Settings → System → About → System type**.

If you used a private development preview, quit it and install the latest public release manually once. Preview version numbers do not follow the public release sequence. Existing private device data stays in the same per-user folder.

</details>

## See your PC. Stay where you are.

<a href="https://winpalm.rsapplication.com/guides/windows-screen-on-phone/"><img src="docs/media/display.webp?v=b573f5e" width="800" alt="Drag a Notepad window in fullscreen, then move a pinned preview across Trackpad" /></a>

Use your phone as both a controller and a window into your PC. **Screen mirroring** in the **Display**
tab brings a selected Windows monitor to your phone, on its own, above the
trackpad or keyboard, or beside controls on a wide screen. In fullscreen,
**Touch on** lets you control the PC directly by default: tap to click,
double-tap to open, swipe to scroll, hold and lift to right-click, hold and
move to drag, or pinch with two fingers to zoom in supported PC apps. Switch to
**View only** to zoom and pan just the picture and keep hardware keyboard input
local; WinPalm remembers that choice separately from **Tap display to click**
for the smaller Display preview. Use the fullscreen rotation buttons to turn a
wide monitor to fit an upright phone (tap the angle to return upright; **Fit**
keeps the turn). Choose between smooth motion, lower bandwidth, sharper text, or
lossless HD text.

<p align="center">
  <img src="docs/media/ui-fullscreen.webp?v=b5c21d1" width="720" alt="Fullscreen Display in landscape showing Touch on, rotation, Pointer here, zoom and Exit" />
</p>

**Pin a live preview** to keep watching while using other WinPalm tabs. Drag
the picture or tap its grip to switch corners, tap the picture to return to
Display, go fullscreen and **Exit** back to the same tab, or stop viewing from
the card.

<table>
<tr>
<td width="33%" align="center"><strong>Pin the preview</strong></td>
<td width="33%" align="center"><strong>Choose how to tap</strong></td>
<td width="33%" align="center"><strong>Move a window</strong></td>
</tr>
<tr>
<td align="center"><img src="docs/media/ui-display-pinned.webp?v=b5c21d1" width="250" alt="A floating Windows desktop preview over Trackpad with a move handle and close button" /></td>
<td align="center"><img src="docs/media/ui-settings-display.webp?v=b5c21d1" width="250" alt="Separate switches for Fullscreen touch and Tap display to click" /></td>
<td align="center"><img src="docs/media/ui-app-actions.webp?v=b5c21d1" width="250" alt="Running app menu with Move window to display" /></td>
</tr>
<tr>
<td align="center">Keep your PC in view on another tab.</td>
<td align="center">Set fullscreen and preview taps separately.</td>
<td align="center">Hold a running app in Apps to move it without sharing the screen.</td>
</tr>
</table>

Screen mirroring needs separate permission. Enable **Allow screen
mirroring** in WinPalm's **Settings → General**, then grant access to your phone
in **Settings → Devices**. You can also ask for approval on the PC from the
phone; approval uses the PC's own input unless **Let paired devices approve
requests** is enabled. Video travels directly between the PC and phone over
encrypted WebRTC, with no cloud relay. WinPalm captures no desktop audio and
saves no screen recordings. Viewing stops when you leave Display without
pinning the preview, close the card, background the phone app, pause control,
or the PC locks, sleeps, or turns off its displays. Going fullscreen cancels
dictation, so tap Stop first to keep final words. Read the [screen mirroring
guide](https://winpalm.rsapplication.com/docs/screen-mirroring/)
for setup and privacy details.

During a live view, WinPalm asks Windows to keep the PC and display awake.
Explicit lock, sleep and display power-off still end capture. Refreshing the
monitor list keeps an authorized view running.

One allowed device can view one selected monitor at a time. Use trusted HTTPS
to protect the page, controls and pairing too; WebRTC encryption alone does not
protect HTTP signaling. A reachable private VPN can work, but screen media
requires a working UDP path through that network. Controls may connect while
Display cannot, and a web reverse proxy does not carry the screen stream. WinPalm is not an extra
monitor or an extended desktop.

[Screen mirroring setup →](https://winpalm.rsapplication.com/docs/screen-mirroring/)

## Everything you need from the couch

<table>
<tr>
<td width="50%" valign="top">

<img src="docs/media/trackpad.webp?v=b573f5e" width="100%" alt="Scroll with Trackpad, use Quick Actions and highlight the cursor with Find My Pointer" />

#### Trackpad
Tap to click, right-click, drag, drag lock and three-finger drag. Scroll with two fingers, momentum or a one-thumb strip. Pinch to zoom and assign your own finger gestures. Tap the **Find My Pointer** crosshair to highlight the Windows cursor without moving it, or enable **Quick Actions** in **Settings → Trackpad** for up to five per-device shortcuts above the pad.

</td>
<td width="50%" valign="top">

<img src="docs/media/keyboard.webp?v=b573f5e" width="100%" alt="Type on the Windows keyboard and use Simple typing layout for more trackpad space" />

#### Keyboard
Your PC's active layout, left and right modifiers, function and media keys, Unicode typing and clipboard paste with restoration. A sideways keyboard fills an upright phone. Tap Win to open Start, or hold Ctrl while another finger presses a letter. Enable **Simple typing layout** for extra trackpad space; Live typing resets after tab switches, clicks or display taps, and Display keeps unsent drafts across tabs (including pinned previews) and reconnects.

</td>
</tr>
<tr>
<td valign="top">

<img src="docs/media/custom.webp?v=b573f5e" width="100%" alt="Custom keyboard with game controls mapped to Windows keys" />

#### Custom keyboards
Build the controls you need for games, presentations and editing. Hold several keys at once; each stays pressed while you touch it. Edit the layout and drag tabs to reorder your keyboards.

</td>
<td valign="top">

<img src="docs/media/deck.webp?v=b573f5e" width="100%" alt="Choose a PowerPoint or VS Code starter, follow the active app and pin a Deck page" />

#### Shortcut Deck
A button grid for shortcuts, snippets, apps, websites, clicks and multi-step actions. Resize buttons, reorder pages, undo or redo confirmed edits, and import or export from the PC. Link pages to Windows apps with **Follow active app**, pin a page to hold it in view, or add starter pages for PowerPoint and VS Code. Failed saves keep your draft, and conflicting saves ask you to review newer changes. Sequences wait for opened apps to become active. PowerShell actions are available when you enable them.

</td>
</tr>
<tr>
<td valign="top">

<img src="docs/media/apps-media.webp?v=b573f5e" width="100%" alt="Move a browser window between monitors, then control playback and volume" />

#### Apps and media
Find Start Menu, Store and portable apps. Launch, switch, minimize and request a graceful close, or hold an open app to **Move window to display** across extended monitors (works without screen mirroring). Control playback, volume (with percentage display and mute cancellation), mute and supported display brightness.

</td>
<td valign="top">

<img src="docs/media/voice.webp?v=b573f5e" width="100%" alt="Dictate from the Trackpad microphone into a Windows app using offline speech recognition" />

#### Local voice typing
On trusted HTTPS, tap the **Trackpad** microphone to dictate directly into the active Windows app, or use the typing panel with **Live** off to review first. You can stop even while the microphone is opening; audio stays on your network and uses a compatible installed offline Windows speech recognizer.

</td>
</tr>
</table>

<table>
<tr>
<td width="50%" valign="top">

#### Live screen mirroring
See a selected Windows monitor right on your phone. Pick the display, choose
how it fits beside your controls, pin the live preview across tabs, rotate it
in fullscreen, or control the PC directly with **Touch on**. HD text mode sends
lossless pictures up to a 3840 × 2160 pixel budget and updates changed regions
up to four times per second.

</td>
<td width="50%" valign="top">

#### Permission stays with you
Screen mirroring starts off disabled. Turn it on in General, grant it per device,
or approve a one-time request using the PC's own input (unless **Let paired
devices approve requests** is enabled). The PC stops capturing when viewing ends,
access is revoked, control is paused, or Windows locks or sleeps. No desktop
audio or screen recording.

</td>
</tr>
</table>

<sub>Screenshots show the WinPalm 1.2 web client with a simulated host. The animations use illustrated Windows interactions from the 101-second launch film.</sub>

### Phone settings and devices

Pair multiple phones and tablets with one PC. Each device keeps its own
preferences, gestures and custom keyboards. All paired devices share the
shortcut Deck. [Manage device settings and backups →](https://winpalm.rsapplication.com/docs/settings-and-devices/)

For slides, use large arrow keys. For games, make a WASD layout. For movie night, keep playback and volume within reach. For editing and streaming, put your repeated shortcuts on a Deck page. Explore the [guides](https://winpalm.rsapplication.com/guides/) for more ideas.

<div align="center">

<a href="https://winpalm.rsapplication.com/#film"><img src="docs/media/film.jpg?v=b573f5e" width="640" alt="Watch the 101-second WinPalm 1.2 film featuring fullscreen touch and pinned previews" /></a>

<sub><a href="https://winpalm.rsapplication.com/#film">▶ Watch the 101-second film on winpalm.rsapplication.com</a></sub>

</div>

## Away from home with Tailscale

Use WinPalm outside your home network by connecting your Windows PC and phone
with **Tailscale** or another private VPN. Keep WinPalm running and Windows
awake and unlocked for screen mirroring.

1. Install Tailscale on the PC and phone, connect both to the same authorized
   tailnet, and copy the PC’s **Tailscale IPv4 address**.
2. In WinPalm on Windows, open **Advanced → Network & Binding**. Under
   **QR link address**, select **Custom / VPN** and paste the bare Tailscale IP
   into **Custom host or URL**, without a scheme or port.
3. Choose **Save & restart server**, then use the newly generated address on
   **Connect**. WinPalm adds the current port; the default is 8790, but it may
   choose another available port. An old home-Wi-Fi QR code or bookmark will
   not work away from that LAN.
4. Keep Tailscale connected on both devices and pair at the new address.
   Choose **Encrypted HTTPS** and follow the certificate instructions for a
   trusted browser connection. Tailscale encryption alone does not make an
   HTTP page a secure context for microphone access.

Tailnet access rules and Windows Firewall must allow the intended connection.
Display still requires separate screen permission and a working UDP path
through the private network. Controls can connect while video cannot.
WinPalm has no hosted video relay; Tailscale may use its own direct or relayed
connection. A web reverse proxy does not carry the screen stream. No public
port forwarding is needed.

**[Full Tailscale setup and troubleshooting →](https://winpalm.rsapplication.com/docs/remote-access/)**

## Private by design

- **No accounts or analytics.** Phone controls connect to your PC over your own LAN or private VPN.
- **Pair devices you trust.** Use QR, PIN or explicit PC approval; revoke a device from Windows at any time. By default, enabling access settings or approving prompts requires the PC's own mouse or keyboard unless **Let paired devices approve requests** is enabled in **Devices**.
- **You stay in control.** Pause releases held input and stops screen mirroring, running commands and dictation. PowerShell is off by default and uses your normal user permissions when enabled.
- **Your setup stays on your PC.** Pairings, settings, Deck pages, custom keyboards and certificates live under `%LOCALAPPDATA%\RS Application\WinPalm`.

Use trusted HTTPS where network traffic could be observed. HTTP does not encrypt input or reconnect tokens. Update checks contact GitHub and can be turned off. Using your phone keyboard's own dictation follows the phone provider's privacy settings. See [SECURITY.md](SECURITY.md) for the full model.

## Requirements

- **Windows 11 recommended**, on Intel/AMD x64 or ARM64. Setup accepts Windows 10 version 1809 or later; every older Windows/driver combination has not been verified. There is no 32-bit app.
- **iOS/iPadOS 17+**, or a current Android browser.
- **A shared private LAN or VPN**, with Windows Firewall allowing WinPalm. No public internet port is needed.
- **For voice typing:** trusted HTTPS and a compatible installed offline Windows speech recognizer.

WinPalm runs with normal user permissions. UAC prompts, the lock screen and higher-integrity apps are protected by Windows. Some games and remote desktop apps reject synthetic input; media seeking, brightness and app activation depend on Windows, the app and hardware support.

## Updates

WinPalm checks GitHub once a day for a newer stable release and shows a notification. Turn automatic checks off in General or Updates, or choose **Check for updates** from the tray.

Choose **Download & restart** to verify the native package, replace the app and reopen it. Installed and portable copies use the same updater. Pairings, settings, Deck pages, custom keyboards and certificates are retained. Replacement failures, or a new process exiting before startup confirmation, restore the previous package.

You can also download and run the latest **[WinPalm-Setup.exe](https://github.com/rahatsagor/WinPalm/releases/latest/download/WinPalm-Setup.exe)** over your installation. Use this route for read-only, network or linked app folders, or when an in-app update is unavailable. Drafts and prereleases are excluded from automatic checks.

## Docs and troubleshooting

Start with the **[documentation](https://winpalm.rsapplication.com/docs/)** for installation, pairing, HTTPS, Tailscale remote access, voice typing and settings. The **[guides](https://winpalm.rsapplication.com/guides/)** cover everyday workflows.

- **Phone cannot connect:** check the shared LAN or VPN, the intended Windows network profile and Windows Firewall. The PC's Connect page links to network/firewall settings when it detects a problem. Do not expose WinPalm's port to the public internet.
- **Controls work, but Display won’t connect:** open **Settings → General** on the PC and check **Allow screen mirroring**, then confirm the phone has screen access under **Settings → Devices**. If the view stalls over a VPN, try connecting both devices to the same Wi-Fi network; Display needs a direct UDP connection.
- **Physical keyboard on phone or tablet:** **Tab** and **Shift+Tab** move focus through the phone UI. To send Tab to the PC, open the on-screen **Keyboard → PC** layout and tap **Tab** (or combine it with **Shift**).
- **Microphone unavailable:** open **Settings → Keyboard → Dictation setup** on the phone. Export the public certificate from **Phone setup → Encrypted HTTPS & Voice Typing** on the PC, verify its fingerprint, trust it on your phone, and connect using HTTPS. On iPhone, also enable full trust in **Settings → General → About → Certificate Trust Settings**. Never transfer the private key.
- **Paired devices cannot be loaded:** quit and reopen WinPalm after restoring access to its data folder or using the version that wrote the file. Phone tokens are retained. To intentionally start over, back up the data folder, then use **Devices → Remove all** and pair again.
- **HTTPS authority changed:** damaged or inconsistent certificate files may require a new local authority. Verify its new fingerprint, trust the new public certificate on each phone and remove the obsolete authority. An ordinary server-certificate renewal keeps the existing authority.
- **Speech will not start:** choose **General → Check setup** on Windows. Install or repair a compatible offline speech language, including the one your phone uses, then restart WinPalm. Recognition support and quality depend on the installed recognizer.
- **Need a diagnostic report:** run **Test-WinPalm.cmd** from the app folder. Its disposable checks cover the native DLL, storage, icons, server, pairing and pause/revocation. The optional input test uses a temporary editor; leave the PC idle while it runs.

Reports are saved to `%TEMP%\WinPalm-selftest.json` and `%TEMP%\WinPalm-input-test.json`. When [reporting a bug](https://github.com/rahatsagor/WinPalm/issues), include your Windows version, architecture, keyboard layout and phone/browser. Hardware and speech behavior require checks on the actual PC.

## Build and contribute

Install Git, **Bun**, stable Rust with the MSVC toolchain, the .NET SDK selected in [global.json](global.json), and Visual Studio Build Tools with Desktop development with C++. ARM64 builds need the corresponding C++ tools and Windows SDK. In PowerShell 7:

```powershell
./scripts/build.ps1 -Architecture x64 -Package
./scripts/build.ps1 -Architecture arm64 -Package
# With NSIS 3.10+ installed, combine both native payloads into one setup:
bun scripts/build-installer.ts --payloads ../winpalm-dev/artifacts/builds --output ../winpalm-dev/artifacts/WinPalm-1.2.0-Setup.exe
```

Builds, dependencies, caches and local reports go to `../winpalm-dev/`. The source repository contains the app, tests, packaging and public project documentation. Release assets are distributed through GitHub Releases. Each app package includes its corresponding source and licenses.

Future releases follow CmdPalm's routine: update the changelog, run **`bun scripts/bump-version.ts VERSION`**, commit and push, then tag **`vVERSION`**. The release workflow runs native x64/ARM64 checks, builds setup, verifies checksums and publishes the release. See [CONTRIBUTING.md](CONTRIBUTING.md), [the release guide](docs/RELEASING.md) and [the protocol](docs/PROTOCOL.md).

When the launch film changes, regenerate the README animations and poster with **`scripts/readme-media.sh ../winpalm-dev/launch-film/renders/winpalm-launch-1.2.mp4`**. Pass the verified screenshot directory as a second argument if it lives outside the adjacent website checkout. The [media manifest](docs/media/manifest.json) records the source, cut times and output hashes.

## License

Built by **[RS Application](https://rsapplication.com)**. WinPalm shares its Rust engine and Vue phone client lineage with [CmdPalm](https://github.com/rahatsagor/CmdPalm), adapted natively for Windows. See [NOTICE](NOTICE) for provenance and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for dependency licenses.

Licensed under **[AGPL-3.0-only](LICENSE)**.

<div align="center">
<br />
<a href="https://winpalm.rsapplication.com"><img src="web/public/icon.svg" width="40" height="40" alt="WinPalm" /></a>
<br />
<a href="https://winpalm.rsapplication.com"><strong>winpalm.rsapplication.com</strong></a>
</div>
