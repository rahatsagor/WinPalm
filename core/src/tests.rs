//! End-to-end tests: a real server on a loopback port, a WebSocket client,
//! and an input engine that records the events it would post.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;

use crate::api::{DeckPageSummary, DisplayCommand, HostConfig, HostDelegate, HostEvent, LinkHost, NativeCommand};
use crate::host::{CoreHost, Shared};
use crate::input::{EventSink, InputEngine, SharedRecorder, Synth};
use crate::keycodes::{KEY_C, KEY_COMMAND, KEY_Q, KEY_RETURN, KEY_RIGHT_COMMAND, KEY_V, flags, mods};
use crate::protocol::{AppEntry, AppOp};

#[derive(Default)]
struct MockDelegate {
    events: Mutex<Vec<HostEvent>>,
    display_commands: Mutex<Vec<(u64, DisplayCommand)>>,
    opened: Mutex<Vec<String>>,
    voice: Mutex<Vec<&'static str>>,
    app_failure: std::sync::atomic::AtomicBool,
    speech_problem: Mutex<Option<String>>,
    starting_voice: std::sync::atomic::AtomicBool,
    recognizing: std::sync::atomic::AtomicBool,
    voice_requests: Mutex<Vec<Option<u32>>>,
    voice_gate: Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>>,
    /// The events posted so far, to tell when each call below happened.
    posted: SharedRecorder,
    /// App and link calls, with how many events were posted by then.
    calls: Mutex<Vec<(String, usize)>>,
    /// The next app list is slow and lists an app that has since quit.
    slow_stale_apps: std::sync::atomic::AtomicBool,
    /// The clipboard takes a while to accept pasted text.
    slow_paste: std::sync::atomic::AtomicBool,
    natives: Mutex<Vec<NativeCommand>>,
    window_moves_enabled: std::sync::atomic::AtomicBool,
    window_moves: Mutex<Vec<(String, String)>>,
    move_error: Mutex<Option<String>>,
}

impl MockDelegate {
    fn call(&self, name: String) {
        let posted = self.posted.0.lock().unwrap().len();
        self.calls.lock().unwrap().push((name, posted));
    }
}

impl HostDelegate for MockDelegate {
    fn on_event(&self, event: HostEvent) {
        self.events.lock().unwrap().push(event);
    }
    fn list_apps(&self) -> Vec<AppEntry> {
        if self.slow_stale_apps.swap(false, std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(300));
            return vec![AppEntry {
                id: "com.quit".into(),
                name: "Quit".into(),
                running: true,
                active: false,
                hidden: false,
            }];
        }
        vec![AppEntry {
            id: "com.apple.Safari".into(),
            name: "Safari".into(),
            running: true,
            active: false,
            hidden: false,
        }]
    }
    fn app_icon(&self, _id: String, _size: u32) -> Option<Vec<u8>> {
        Some(b"\x89PNG".to_vec())
    }
    fn app_action(&self, id: String, _op: AppOp, _session: u64) -> bool {
        self.call(format!("app {id}"));
        self.opened.lock().unwrap().push(id);
        !self.app_failure.swap(false, std::sync::atomic::Ordering::SeqCst)
    }
    fn supports_window_moves(&self) -> bool {
        self.window_moves_enabled.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn window_displays(&self, app_id: Option<String>) -> crate::api::WindowDisplayList {
        crate::api::WindowDisplayList {
            displays: vec![crate::protocol::DisplayInfo {
                id: "monitor-2".into(),
                name: "External".into(),
                width: 1920,
                height: 1080,
                main: false,
            }],
            current_display_id: app_id.map(|_| "monitor-1".into()),
        }
    }
    fn move_window(&self, _: u64, app_id: String, display_id: String) -> Option<String> {
        self.window_moves.lock().unwrap().push((app_id, display_id));
        self.move_error.lock().unwrap().take()
    }
    fn open_url(&self, url: String) -> bool {
        self.call(format!("url {url}"));
        true
    }
    fn native(&self, command: NativeCommand) -> bool {
        self.natives.lock().unwrap().push(command);
        true
    }
    fn automation_command(&self, _name: String) -> Option<String> {
        None
    }
    fn platform_media(&self, _key: crate::protocol::MediaKey) -> bool {
        false
    }
    fn set_volume(&self, _value: Option<f32>, _muted: Option<bool>) {}
    fn clipboard_text(&self) -> Option<String> {
        Some("from mac".into())
    }
    fn set_clipboard_text(&self, _text: String) {}
    fn begin_paste(&self, _text: String) -> bool {
        if self.slow_paste.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(300));
        }
        true
    }
    fn end_paste(&self) {}
    fn voice_start(&self, _session: u64, _locale: Option<String>, request_id: Option<u32>) -> Result<(), String> {
        if let Some(problem) = self.speech_problem.lock().unwrap().take() {
            return Err(problem);
        }
        // Starting recognition is slow; a stop sent meanwhile must wait for it.
        self.starting_voice.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some((started, ready)) = self.voice_gate.lock().unwrap().take() {
            started.send(()).unwrap();
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
        } else {
            std::thread::sleep(Duration::from_millis(100));
        }
        self.voice_requests.lock().unwrap().push(request_id);
        self.recognizing.store(true, std::sync::atomic::Ordering::SeqCst);
        self.starting_voice.store(false, std::sync::atomic::Ordering::SeqCst);
        self.voice.lock().unwrap().push("start");
        Ok(())
    }
    fn voice_audio(&self, _session: u64, _pcm: Vec<u8>) {
        self.voice.lock().unwrap().push("audio");
    }
    fn voice_stop(&self, _session: u64, _cancel: bool) {
        self.recognizing.store(false, std::sync::atomic::Ordering::SeqCst);
        self.voice.lock().unwrap().push("stop");
    }
    fn display_command(&self, session: u64, command: DisplayCommand) {
        self.display_commands.lock().unwrap().push((session, command));
    }
}

struct Fixture {
    shared: Arc<Shared>,
    host: CoreHost,
    config: HostConfig,
    delegate: Arc<MockDelegate>,
    recorder: SharedRecorder,
    port: u16,
    _dir: tempfile::TempDir,
    rt: tokio::runtime::Runtime,
}

/// Sleeps through pauses like the Mac does, so typing takes real time.
struct Paced(SharedRecorder);

impl EventSink for Paced {
    fn post(&mut self, event: Synth) {
        if let Synth::Pause(duration) = event {
            std::thread::sleep(duration);
        }
        self.0.post(event);
    }
    fn cursor(&mut self) -> (f64, f64) {
        self.0.cursor()
    }
}

fn fixture() -> Fixture {
    fixture_with(false)
}

fn fixture_with(paced: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let web = dir.path().join("web");
    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(web.join("index.html"), "<!doctype html><title>WinPalm</title>").unwrap();
    std::fs::write(web.join("assets/app-1234.js"), "console.log(1)").unwrap();
    let config = HostConfig {
        port: 0,
        data_dir: dir.path().join("data").to_string_lossy().into(),
        web_root: web.to_string_lossy().into(),
        host_name: "Test.local".into(),
        computer_name: "Test Mac".into(),
        app_version: "1.0.0".into(),
        link_host: LinkHost::HostName,
        allow_local_proxy: false,
        allow_pin: true,
        allow_approval: true,
        allow_shell: false,
        loopback_only: true,
        voice_available: true,
        display_enabled: false,
    };
    let recorder = SharedRecorder::default();
    let sink = recorder.clone();
    let engine = if paced {
        InputEngine::spawn(move || Paced(sink), Box::new(|_| {}))
    } else {
        InputEngine::spawn(move || sink, Box::new(|_| {}))
    };
    let delegate = Arc::new(MockDelegate { posted: recorder.clone(), ..MockDelegate::default() });
    let shared = Arc::new(Shared::new(config.clone(), delegate.clone(), &engine, Box::new(|| true)));
    let host = CoreHost::with_shared(shared.clone(), Some(engine));
    let port = host.start().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    Fixture { host, shared, config, delegate, recorder, port, _dir: dir, rt }
}

type Client = tokio_tungstenite::WebSocketStream<TcpStream>;

async fn connect(port: u16) -> Client {
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (ws, _) = tokio_tungstenite::client_async(format!("ws://127.0.0.1:{port}/ws"), tcp).await.unwrap();
    ws
}

async fn send(ws: &mut Client, value: Value) {
    ws.send(Message::text(value.to_string())).await.unwrap();
}

async fn recv(ws: &mut Client) -> Value {
    loop {
        let message =
            tokio::time::timeout(Duration::from_secs(5), ws.next()).await.expect("timed out").unwrap().unwrap();
        if let Message::Text(text) = message {
            return serde_json::from_str(&text).unwrap();
        }
    }
}

async fn recv_kind(ws: &mut Client, kind: &str) -> Value {
    loop {
        let value = recv(ws).await;
        if value["t"] == kind {
            return value;
        }
    }
}

fn hello(device: &str, auth: Value) -> Value {
    json!({"t": "hello", "v": 1, "device": {"id": device, "name": "Test Phone", "model": "iPhone"}, "auth": auth})
}

#[test]
fn pin_pairing_then_token_reconnect() {
    let f = fixture();
    let pin = f.host.pairing_info().pin;
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone-1", json!({"method": "pin", "pin": pin}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "pinClosed", "the PIN only works while the PC shows it");
    });
    f.host.set_pin_shown(true);
    let token = f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone-1", json!({"method": "pin", "pin": "000001"}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "wrongPin");

        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone-1", json!({"method": "pin", "pin": pin}))).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["t"], "welcome");
        assert_eq!(welcome["host"]["name"], "Test Mac");
        assert!(welcome["deck"]["pages"].as_array().unwrap().len() >= 2);
        welcome["token"].as_str().unwrap().to_string()
    });
    assert_ne!(f.host.pairing_info().pin, pin, "PIN is single-use");
    assert_eq!(f.host.trusted_devices().len(), 1);

    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone-1", json!({"method": "token", "token": token}))).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["t"], "welcome");
        assert!(welcome.get("token").is_none(), "no new token on reconnect");

        send(&mut ws, json!({"t": "ping", "id": 7})).await;
        assert_eq!(recv_kind(&mut ws, "pong").await["id"], 7);

        send(&mut ws, json!({"t": "apps"})).await;
        assert_eq!(recv_kind(&mut ws, "apps").await["apps"][0]["name"], "Safari");

        send(&mut ws, json!({"t": "clipboardGet"})).await;
        assert_eq!(recv_kind(&mut ws, "clipboard").await["text"], "from mac");

        send(&mut ws, json!({"t": "action", "id": 3, "action": {"kind": "shell", "command": "true"}})).await;
        let result = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(result["ok"], false, "shell is off by default");

        send(&mut ws, json!({"t": "action", "id": 4, "action": {"kind": "app", "id": "com.apple.Safari"}})).await;
        assert_eq!(recv_kind(&mut ws, "actionResult").await["ok"], true);

        // Clicks are limited to 1–3, so the Mac can't read this one.
        send(&mut ws, json!({"t": "action", "id": 5, "action": {"kind": "mouse", "button": "left", "clicks": 300}}))
            .await;
        let result = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(
            (&result["id"], &result["ok"]),
            (&json!(5), &json!(false)),
            "an unreadable action is still answered"
        );
        send(&mut ws, json!({"t": "deckSave", "deck": {"version": 1, "pages": "none"}})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "deck");
    });
    assert_eq!(f.delegate.opened.lock().unwrap().as_slice(), ["com.apple.Safari"]);

    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone-2", json!({"method": "token", "token": "forged"}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "unknown");
    });
}

#[test]
fn combos_from_the_wire_reach_the_engine_and_release_on_disconnect() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("ipad", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        // Hold ⌘ like a finger resting on the key, then tap Q.
        send(&mut ws, json!({"t": "key", "code": KEY_COMMAND, "down": true})).await;
        send(&mut ws, json!({"t": "tap", "code": KEY_Q})).await;
        // A click while ⌘ is held must carry the flag and must not release it.
        send(&mut ws, json!({"t": "button", "button": "left", "op": "click"})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
        // Pong confirms the session queued the click. Disconnect deliberately
        // cancels queued input, so let the engine process it before closing.
        f.shared.finish_engine();
        assert!(f.recorder.0.lock().unwrap().iter().any(|e| matches!(e, Synth::Button { down: false, .. })));
        drop(ws);
        tokio::time::timeout(Duration::from_secs(2), async {
            while !f.recorder.0.lock().unwrap().iter().any(
                |e| matches!(e, Synth::Flags { code, flags } if *code == KEY_COMMAND && flags & flags::COMMAND == 0),
            ) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("disconnect must release the held modifier");
    });
    let events = f.recorder.take();
    let q_down =
        events.iter().find(|e| matches!(e, Synth::Key { code, down: true, .. } if *code == KEY_Q)).expect("Q pressed");
    let Synth::Key { flags: q_flags, .. } = q_down else { unreachable!() };
    assert!(q_flags & flags::COMMAND != 0, "{events:?}");
    let click = events.iter().find(|e| matches!(e, Synth::Button { down: true, .. })).expect("clicked");
    let Synth::Button { flags: click_flags, .. } = click else { unreachable!() };
    assert!(click_flags & flags::COMMAND != 0, "⌘-click");
    let released = events.iter().rposition(
        |e| matches!(e, Synth::Flags { code, flags } if *code == KEY_COMMAND && flags & flags::COMMAND == 0),
    );
    let clicked = events.iter().position(|e| matches!(e, Synth::Button { down: false, .. })).unwrap();
    assert!(released.is_some_and(|r| r > clicked), "⌘ released only after the click, on disconnect: {events:?}");
}

#[test]
fn client_close_completes_handshake_and_releases_held_ctrl() {
    use crate::keycodes::KEY_CONTROL;
    use tokio_tungstenite::tungstenite::protocol::{CloseFrame, frame::coding::CloseCode};

    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("closing-client", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t": "key", "code": KEY_CONTROL, "down": true})).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let held = f.recorder.0.lock().unwrap().iter().any(
                    |event| matches!(event, Synth::Flags { code, flags } if *code == KEY_CONTROL && flags & flags::CONTROL != 0),
                );
                if held {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("Ctrl must be held before testing disconnect");

        ws.close(Some(CloseFrame { code: CloseCode::Normal, reason: "Finished".into() })).await.unwrap();
        let reply = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .expect("server must acknowledge the client close")
            .expect("server must send a close frame before ending the connection")
            .expect("server must complete the WebSocket close handshake");
        let Message::Close(Some(frame)) = reply else {
            panic!("expected a close reply, got {reply:?}");
        };
        assert_eq!(frame.code, CloseCode::Normal);
        assert_eq!(frame.reason, "Finished");

        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let released = f.recorder.0.lock().unwrap().iter().any(
                    |event| matches!(event, Synth::Flags { code, flags } if *code == KEY_CONTROL && flags & flags::CONTROL == 0),
                );
                if released && f.host.connected_devices().is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .expect("client close must release Ctrl and remove the session");
    });
}

#[test]
fn approval_flow() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("guest", json!({"method": "approve"}))).await;
        assert_eq!(recv(&mut ws).await["t"], "pending");
        let request = loop {
            let found = f.delegate.events.lock().unwrap().iter().find_map(|e| match e {
                HostEvent::ApprovalRequested { request } => Some(request.clone()),
                _ => None,
            });
            if let Some(request) = found {
                break request;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        assert_eq!(request.device_name, "Test Phone");
        f.host.respond_approval(request.id, true);
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        assert_eq!(f.host.connected_devices().len(), 1);

        f.host.forget_device("guest".into());
        let bye = recv_kind(&mut ws, "bye").await;
        assert!(bye.get("reconnect").is_none(), "a removed device must not reconnect on its own");
    });
    assert!(f.host.trusted_devices().is_empty());
}

#[test]
fn stopping_the_host_tells_a_phone_waiting_for_approval() {
    let f = fixture();
    let (mut ws, request) = f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("waiting", json!({"method": "approve"}))).await;
        assert_eq!(recv(&mut ws).await["t"], "pending");
        let request = loop {
            let found = f.delegate.events.lock().unwrap().iter().find_map(|e| match e {
                HostEvent::ApprovalRequested { request } => Some(request.clone()),
                _ => None,
            });
            if let Some(request) = found {
                break request;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        (ws, request)
    });
    // Shutting the host's runtime down inside the test runtime would panic.
    f.host.stop();
    f.rt.block_on(async {
        let bye = recv_kind(&mut ws, "bye").await;
        assert_eq!(bye["reason"], "The PC stopped sharing.");
        assert_eq!(bye["reconnect"], true);
    });
    let ended = f
        .delegate
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|e| matches!(e, HostEvent::ApprovalEnded { id } if *id == request.id))
        .count();
    assert_eq!(ended, 1);
}

#[test]
fn serves_the_web_client_and_guards_icons() {
    let f = fixture();
    f.rt.block_on(async {
        let port = f.port;
        let get_from = |host: String, path: &'static str| async move {
            let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            tcp.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes())
                .await
                .unwrap();
            let mut out = Vec::new();
            tcp.read_to_end(&mut out).await.unwrap();
            String::from_utf8_lossy(&out).into_owned()
        };
        let get = |path: &'static str| get_from(format!("127.0.0.1:{port}"), path);
        assert!(get_from(format!("test.local:{port}"), "/").await.starts_with("HTTP/1.1 200"));
        let rebound = get_from(format!("attacker.example:{port}"), "/api/info").await;
        assert!(rebound.starts_with("HTTP/1.1 421"), "names that could be DNS-rebound are refused: {rebound}");
        let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        tcp.write_all(b"GET /api/info HTTP/1.1\r\nConnection: close\r\n\r\n").await.unwrap();
        let mut out = Vec::new();
        tcp.read_to_end(&mut out).await.unwrap();
        assert!(out.starts_with(b"HTTP/1.1 421"), "requests without a Host header are refused");
        let index = get("/").await;
        assert!(index.starts_with("HTTP/1.1 200"), "{index}");
        assert!(index.contains("Cache-Control: no-cache") && index.contains("<title>WinPalm"));
        let route = get("/settings").await;
        assert!(route.contains("<title>WinPalm"), "client routes get the app shell");
        let asset = get("/assets/app-1234.js").await;
        assert!(asset.contains("immutable"));
        assert!(get("/assets/missing.js").await.starts_with("HTTP/1.1 404"));
        assert!(get("/../../etc/passwd").await.starts_with("HTTP/1.1 404"));
        assert!(get("/api/icon?id=com.apple.Safari&k=bogus").await.starts_with("HTTP/1.1 403"));
        let info = get("/api/info").await;
        assert!(info.contains("\"name\":\"Test Mac\""));
        assert!(get("/winpalm.crt").await.starts_with("HTTP/1.1 200"));
    });
}

#[test]
fn pause_refuses_everything_that_acts_on_the_mac() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        f.host.set_paused(true);
        assert_eq!(recv_kind(&mut ws, "paused").await["paused"], true);

        send(&mut ws, json!({"t": "action", "id": 1, "action": {"kind": "app", "id": "com.apple.Safari"}})).await;
        let result = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(result["ok"], false);
        send(&mut ws, json!({"t": "clipboardGet"})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "paused");
        send(&mut ws, json!({"t": "text", "text": "hello", "mode": "unicode"})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "paused");
        send(&mut ws, json!({"t": "ping", "id": 2})).await;
        recv_kind(&mut ws, "pong").await;

        f.host.set_paused(false);
        recv_kind(&mut ws, "paused").await;
        send(&mut ws, json!({"t": "action", "id": 3, "action": {"kind": "app", "id": "com.apple.Safari"}})).await;
        assert_eq!(recv_kind(&mut ws, "actionResult").await["ok"], true);
    });
    assert_eq!(
        f.delegate.opened.lock().unwrap().as_slice(),
        ["com.apple.Safari"],
        "only the action after resuming ran"
    );
    assert!(!f.recorder.take().iter().any(|e| matches!(e, Synth::Text { .. })), "paused text is never typed");
}

#[test]
fn disconnect_and_restart_tell_the_phone_whether_to_come_back() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    let token = f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, json!({"t": "hello", "v": 1, "device": {"id": "tab", "name": "Tab", "model": "iPad"}, "auth": {"method": "pair", "code": code}, "remember": true})).await;
        let welcome = recv(&mut ws).await;
        let session = f.host.connected_devices()[0].session;
        f.host.disconnect(session);
        let bye = recv_kind(&mut ws, "bye").await;
        assert!(bye.get("reconnect").is_none(), "{bye}");
        welcome["token"].as_str().unwrap().to_string()
    });
    let mut ws = f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("tab", json!({"method": "token", "token": token}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        ws
    });
    f.host.stop();
    f.rt.block_on(async {
        assert_eq!(recv_kind(&mut ws, "bye").await["reconnect"], true);
    });
}

#[test]
fn only_local_host_names_are_served() {
    use crate::server::local_host;
    for ok in [
        "192.168.1.5:8790",
        "127.0.0.1",
        "[::1]:8790",
        "[fd7a:115c:a1e0::1]:8790",
        "localhost:8790",
        "Studio.local:8790",
        "studio.local.",
        "studio:8790",
        "studio.home.arpa",
        "studio.internal:8790",
    ] {
        assert!(local_host(ok), "{ok}");
    }
    for bad in [
        "evil.example:8790",
        "local",
        ".local",
        "studio.local.evil.example",
        "[evil]:80",
        "[::1]evil.example",
        "[::1]:port",
        "localhost.evil.example",
        "studio.ts.net",
        "studio.local.evil.example:8790",
        "home.arpa",
        "internal",
        "studio..local",
        "stu_dio",
        "",
    ] {
        assert!(!local_host(bad), "{bad}");
    }
}

#[test]
fn trusts_forwarded_headers_only_from_an_allowed_proxy_on_this_mac() {
    use crate::server::{client, parse_head};
    let head = b"GET /ws HTTP/1.1\r\nHost: mac.example.com\r\nX-Forwarded-For: 10.0.0.9, 10.8.0.3\r\nX-Forwarded-Proto: https\r\nX-Forwarded-Host: mac.example.com\r\n";
    let request = parse_head(head).unwrap();
    let loopback: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    let phone: std::net::IpAddr = "10.8.0.3".parse().unwrap();
    let proxied = client(&request, loopback, false, true);
    assert_eq!(proxied.address, phone, "the proxy's own entry is the last one");
    assert!(proxied.secure);
    assert_eq!(proxied.host, Some("mac.example.com"));

    let off = client(&request, loopback, false, false);
    assert_eq!(off.address, loopback, "forwarded headers are ignored unless allowed");
    assert!(!off.secure);

    let lan: std::net::IpAddr = "192.168.1.20".parse().unwrap();
    let direct = client(&request, lan, false, true);
    assert_eq!(direct.address, lan, "a device on the network can't claim another address");
    assert!(!direct.secure);

    let appended = parse_head(b"GET /ws HTTP/1.1\r\nHost: 127.0.0.1:8790\r\nX-Forwarded-For: 10.0.0.9, 10.8.0.3\r\nX-Forwarded-Proto: http, https\r\nX-Forwarded-Host: evil.example, mac.example.com\r\n").unwrap();
    let appended = client(&appended, loopback, false, true);
    assert_eq!(appended.host, Some("mac.example.com"), "the phone can't choose the host by sending its own header");
    assert!(appended.secure);

    let ported = parse_head(b"GET / HTTP/1.1\r\nHost: mac.local\r\nX-Forwarded-For: [fd00::9]:51234\r\n").unwrap();
    assert_eq!(client(&ported, loopback, false, true).address, "fd00::9".parse::<std::net::IpAddr>().unwrap());

    let plain = parse_head(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:8790\r\n").unwrap();
    assert_eq!(client(&plain, "::1".parse().unwrap(), true, true).address, "::1".parse::<std::net::IpAddr>().unwrap());

    let repeated = parse_head(
        b"GET /ws HTTP/1.1\r\nHost: 127.0.0.1:8790\r\nX-Forwarded-For: 10.0.0.9\r\nX-Forwarded-For: 10.8.0.5\r\nX-Forwarded-Proto: https\r\nX-Forwarded-Proto: http\r\nX-Forwarded-Host: mac.local\r\nX-Forwarded-Host: evil.example\r\n",
    )
    .unwrap();
    let repeated_client = client(&repeated, loopback, false, true);
    assert_eq!(repeated_client.address, "10.8.0.5".parse::<std::net::IpAddr>().unwrap());
    assert!(!repeated_client.secure, "the last X-Forwarded-Proto header line wins");
    assert_eq!(repeated_client.host, Some("evil.example"), "the last X-Forwarded-Host header line wins");

    let empty_forwarded_host = parse_head(
        b"GET / HTTP/1.1\r\nHost: 127.0.0.1:8790\r\nX-Forwarded-For: 10.8.0.5\r\nX-Forwarded-Host: mac.local\r\nX-Forwarded-Host: \r\n",
    )
    .unwrap();
    assert_eq!(
        client(&empty_forwarded_host, loopback, false, true).host,
        None,
        "an empty final X-Forwarded-Host must not fall back to Host"
    );
}

#[test]
fn works_behind_a_reverse_proxy_when_allowed() {
    let f = fixture();
    let mut config = f.config.clone();
    config.link_host = LinkHost::Custom { address: "https://mac.example.com".into() };
    f.host.update_config(config.clone());
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    let port = f.port;
    let get = |extra: &'static str| async move {
        let mut tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let head = format!("GET /api/info HTTP/1.1\r\n{extra}Connection: close\r\n\r\n");
        tcp.write_all(head.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        tcp.read_to_end(&mut out).await.unwrap();
        String::from_utf8_lossy(&out).into_owned()
    };
    let proxied = "Host: mac.example.com\r\nX-Forwarded-For: 10.8.0.3\r\nX-Forwarded-Proto: https\r\n";
    f.rt.block_on(async {
        let info = get(proxied).await;
        assert!(info.contains("\"secure\":false"), "not believed until allowed: {info}");
    });
    config.allow_local_proxy = true;
    f.host.update_config(config);
    f.rt.block_on(async {
        let info = get(proxied).await;
        assert!(info.starts_with("HTTP/1.1 200") && info.contains("\"secure\":true"), "{info}");
        let rewritten =
            get("Host: 127.0.0.1:8790\r\nX-Forwarded-For: 10.8.0.3\r\nX-Forwarded-Host: evil.example\r\n").await;
        assert!(rewritten.starts_with("HTTP/1.1 421"), "forwarded names are checked too: {rewritten}");
        let repeated_forwarded_host = get(
            "Host: mac.example.com\r\nX-Forwarded-For: 10.8.0.3\r\nX-Forwarded-Host: mac.example.com\r\nX-Forwarded-Host: evil.example\r\n",
        )
        .await;
        assert!(
            repeated_forwarded_host.starts_with("HTTP/1.1 421"),
            "repeated X-Forwarded-Host uses the proxy's final entry: {repeated_forwarded_host}"
        );
        let empty_forwarded_host =
            get("Host: mac.example.com\r\nX-Forwarded-For: 10.8.0.3\r\nX-Forwarded-Host: \r\n").await;
        assert!(
            empty_forwarded_host.starts_with("HTTP/1.1 421"),
            "empty X-Forwarded-Host is rejected instead of falling back to Host: {empty_forwarded_host}"
        );
        let duplicate_origin = get(
            "Host: mac.example.com\r\nOrigin: https://mac.example.com\r\nOrigin: https://evil.example\r\nX-Forwarded-For: 10.8.0.3\r\nX-Forwarded-Proto: https\r\n",
        )
        .await;
        assert!(duplicate_origin.starts_with("HTTP/1.1 400"), "duplicate Origin is rejected: {duplicate_origin}");

        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let request = tokio_tungstenite::tungstenite::http::Request::builder()
            .uri(format!("ws://127.0.0.1:{port}/ws"))
            .header("Host", "mac.example.com")
            .header("Origin", "https://mac.example.com")
            .header("X-Forwarded-For", "fd00:8::42")
            .header("X-Forwarded-Proto", "https")
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", tokio_tungstenite::tungstenite::handshake::client::generate_key())
            .body(())
            .unwrap();
        let (mut ws, _) = tokio_tungstenite::client_async(request, tcp).await.unwrap();
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["t"], "welcome");
        assert_eq!(welcome["features"]["secure"], true, "HTTPS ended at the proxy still counts");
        // Inspect the connection while this client is still alive. Dropping
        // ws at the end of the block can unregister it before the assertion.
        let devices = f.host.connected_devices();
        let device = devices.first().expect("the paired proxy connection is active");
        assert_eq!(device.address, "fd00:8::42");
        assert!(device.secure);
    });
}

#[test]
fn a_proxy_on_ipv6_loopback_gets_the_proxy_limit() {
    use crate::server::ConnectionSlot;
    let f = fixture();
    let mut config = f.config.clone();
    config.allow_local_proxy = true;
    let engine = InputEngine::spawn(SharedRecorder::default, Box::new(|_| {}));
    let shared = Arc::new(Shared::new(config, f.delegate.clone(), &engine, Box::new(|| true)));
    let loopback: std::net::IpAddr = "::1".parse().unwrap();
    let slots: Vec<_> = std::iter::from_fn(|| ConnectionSlot::take(&shared, loopback)).take(100).collect();
    assert_eq!(slots.len(), 64);
}

#[test]
fn phones_on_one_ipv6_network_get_their_own_connections() {
    use crate::server::ConnectionSlot;
    let f = fixture();
    let engine = InputEngine::spawn(SharedRecorder::default, Box::new(|_| {}));
    let shared = Arc::new(Shared::new(f.config.clone(), f.delegate.clone(), &engine, Box::new(|| true)));
    let take = |address: &str| {
        let address: std::net::IpAddr = address.parse().unwrap();
        std::iter::from_fn(|| ConnectionSlot::take(&shared, address)).take(100).collect::<Vec<_>>()
    };
    let first = take("fd00::5");
    assert_eq!(first.len(), 16);
    let second = take("fd00::6");
    assert_eq!(second.len(), 16, "a second phone in the same /64 isn't refused");
    let rest: Vec<_> = (7..20).flat_map(|host| take(&format!("fd00::{host}"))).collect();
    assert_eq!(rest.len(), 32, "one /64 can't take every connection");
    let other = take("fd01::5");
    assert_eq!(other.len(), 16);
    drop(first);
    assert_eq!(take("fd00::5").len(), 16, "closed connections free their slots");
}

#[test]
fn requests_with_a_body_are_refused() {
    let f = fixture();
    f.rt.block_on(async {
        let mut tcp = TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
        let smuggled = "GET /api/info HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 44\r\n\r\nGET /api/info HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        tcp.write_all(smuggled.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        tcp.read_to_end(&mut out).await.unwrap();
        let out = String::from_utf8_lossy(&out);
        assert!(out.starts_with("HTTP/1.1 400"), "{out}");
        assert_eq!(out.matches("HTTP/1.1").count(), 1, "the body is never read as a request: {out}");
    });
}

#[test]
fn abandoned_approval_requests_back_off() {
    let f = fixture();
    let ended =
        || f.delegate.events.lock().unwrap().iter().filter(|e| matches!(e, HostEvent::ApprovalEnded { .. })).count();
    f.rt.block_on(async {
        for attempt in 1..=3 {
            let mut ws = connect(f.port).await;
            send(&mut ws, hello("pest", json!({"method": "approve"}))).await;
            assert_eq!(recv(&mut ws).await["t"], "pending");
            drop(ws);
            while ended() < attempt {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("pest", json!({"method": "approve"}))).await;
        let denied = recv(&mut ws).await;
        assert_eq!(denied["reason"], "blocked", "{denied}");
        assert!(denied["retryAfter"].as_u64().is_some());
    });
}

#[test]
fn custom_pairing_addresses() {
    use crate::host::custom_link;
    let pair = |a: &str, b: Option<&str>| Some((a.to_string(), b.map(str::to_string)));
    assert_eq!(
        custom_link("https://Mac.example.com/", 8790),
        pair("https://Mac.example.com", Some("https://Mac.example.com")),
        "an explicit HTTPS URL keeps its own scheme and port, so a proxy on 443 works"
    );
    assert_eq!(
        custom_link(" custom-box.local ", 8790),
        pair("http://custom-box.local:8790", Some("https://custom-box.local:8790"))
    );
    assert_eq!(custom_link("100.101.2.3", 8790), pair("http://100.101.2.3:8790", Some("https://100.101.2.3:8790")));
    assert_eq!(custom_link(" studio.lan ", 8790), pair("http://studio.lan:8790", None));
    assert_eq!(custom_link("studio.lan:9000", 8790), pair("http://studio.lan:9000", None));
    assert_eq!(custom_link("studio.ts.net", 8790), pair("http://studio.ts.net:8790", None));
    assert_eq!(
        custom_link("https://studio.ts.net/", 8790),
        pair("https://studio.ts.net", Some("https://studio.ts.net"))
    );
    assert_eq!(custom_link("http://10.0.0.2:8790", 1), pair("http://10.0.0.2:8790", Some("https://10.0.0.2:8790")));
    assert_eq!(custom_link("fd7a:115c:a1e0::1", 8790), pair("http://[fd7a:115c:a1e0::1]:8790", None));
    assert_eq!(custom_link("[::1]", 8790), pair("http://[::1]:8790", None));
    for bad in ["", "   ", "ftp://studio", "studio/path", "user@studio", "https://", "studio?x"] {
        assert_eq!(custom_link(bad, 8790), None, "{bad:?}");
    }

    let f = fixture();
    let mut config = f.config.clone();
    config.link_host = LinkHost::Custom { address: "https://winpalm.example.com".into() };
    f.host.update_config(config);
    let info = f.host.pairing_info();
    assert!(info.link.starts_with("https://winpalm.example.com/#pair="), "{}", info.link);
    assert_eq!(info.address, "https://winpalm.example.com");
    assert_eq!(info.secure_address, "https://winpalm.example.com");
    f.rt.block_on(async {
        let mut tcp = TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
        tcp.write_all(b"GET /api/info HTTP/1.1\r\nHost: WINPALM.example.com\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut out = Vec::new();
        tcp.read_to_end(&mut out).await.unwrap();
        assert!(out.starts_with(b"HTTP/1.1 200"), "the custom name is served: {}", String::from_utf8_lossy(&out));
    });

    // Unsupported public suffix without explicit https:// advertises HTTP on that
    // name and falls back secure_address to a certified local address.
    let mut config = f.config.clone();
    config.link_host = LinkHost::Custom { address: "studio.ts.net".into() };
    f.host.update_config(config);
    let ts_info = f.host.pairing_info();
    assert_eq!(ts_info.address, format!("http://studio.ts.net:{}", f.port));
    assert!(!ts_info.secure_address.contains("studio.ts.net"), "{}", ts_info.secure_address);
    assert!(ts_info.secure_address.starts_with("https://"), "{}", ts_info.secure_address);

    // Permitted custom .local hostnames are advertised for HTTPS and immediately
    // included/refreshed in the live server TLS certificate SANs.
    let mut roots = tokio_rustls::rustls::RootCertStore::empty();
    roots.add(tokio_rustls::rustls::pki_types::CertificateDer::from(f.host.ca_certificate())).unwrap();
    let tls_config = Arc::new(
        tokio_rustls::rustls::ClientConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth(),
    );
    let connect_tls = |name: &str| {
        let tls_config = tls_config.clone();
        let name = name.to_string();
        let port = f.port;
        async move {
            let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let connector = tokio_rustls::TlsConnector::from(tls_config);
            let server_name = tokio_rustls::rustls::pki_types::ServerName::try_from(name).unwrap();
            connector.connect(server_name, tcp).await
        }
    };

    let mut config = f.config.clone();
    config.link_host = LinkHost::Custom { address: "custom-box.local".into() };
    f.host.update_config(config);
    let custom_info = f.host.pairing_info();
    assert_eq!(custom_info.address, format!("http://custom-box.local:{}", f.port));
    assert_eq!(custom_info.secure_address, format!("https://custom-box.local:{}", f.port));
    f.rt.block_on(async {
        assert!(connect_tls("custom-box.local").await.is_ok(), "custom .local host is covered by live cert SANs");
    });

    let mut config = f.config.clone();
    config.link_host = LinkHost::Custom { address: "100.101.2.3".into() };
    f.host.update_config(config);
    let vpn_info = f.host.pairing_info();
    assert_eq!(vpn_info.address, format!("http://100.101.2.3:{}", f.port));
    assert_eq!(vpn_info.secure_address, format!("https://100.101.2.3:{}", f.port));
    f.rt.block_on(async {
        assert!(connect_tls("100.101.2.3").await.is_ok(), "CGNAT custom IP is covered after SAN refresh");
        assert!(
            connect_tls("custom-box.local").await.is_err(),
            "removed custom hostname is no longer covered after SAN refresh"
        );
    });

    let mut config = f.config.clone();
    config.link_host = LinkHost::Custom { address: "not a url/".into() };
    f.host.update_config(config);
    assert!(f.host.pairing_info().address.starts_with("http://Test.local:"), "an unusable address falls back");
}

#[test]
fn device_ids_must_be_plain_text() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello(" spaced ", json!({"method": "approve"}))).await;
        assert_eq!(recv(&mut ws).await["reason"], "incompatible");
    });
}

#[test]
fn phone_settings_are_kept_per_device_and_can_be_copied() {
    let f = fixture();
    let pair = |id: &'static str| {
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        json!({"t": "hello", "v": 1, "device": {"id": id, "name": id, "model": "iPhone"}, "auth": {"method": "pair", "code": code}, "remember": true})
    };
    let token = f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, pair("phone")).await;
        let welcome = recv(&mut ws).await;
        assert!(welcome.get("settings").is_none());
        send(&mut ws, json!({"t": "settingsSave", "settings": {"theme": "light"}, "updatedAt": 20})).await;
        send(&mut ws, json!({"t": "settingsSave", "settings": [1], "updatedAt": 30})).await;
        assert_eq!(recv_kind(&mut ws, "notice").await["code"], "settings");
        welcome["token"].as_str().unwrap().to_string()
    });
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "token", "token": token}))).await;
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["settings"], json!({"settings": {"theme": "light"}, "updatedAt": 20}));

        let mut tablet = connect(f.port).await;
        send(&mut tablet, pair("tablet")).await;
        assert_eq!(recv(&mut tablet).await["t"], "welcome");
        send(&mut tablet, json!({"t": "settingsList"})).await;
        let list = recv_kind(&mut tablet, "settingsList").await;
        assert_eq!(list["devices"], json!([{"id": "phone", "name": "Test Phone", "model": "iPhone", "updatedAt": 20}]));
        send(&mut tablet, json!({"t": "settingsCopy", "from": "phone"})).await;
        let copied = recv_kind(&mut tablet, "settings").await;
        assert_eq!(copied["settings"]["theme"], "light");
        assert!(copied.get("id").is_none(), "older clients can omit a request id");
        send(&mut tablet, json!({"t": "settingsCopy", "from": "phone", "id": 42})).await;
        let copied = recv_kind(&mut tablet, "settings").await;
        assert_eq!(copied["id"], 42, "echo the request id so previews cannot use a delayed response");
        assert_eq!(copied["settings"]["theme"], "light");
    });
    f.host.forget_device("phone".into());
    f.rt.block_on(async {
        let mut tablet = connect(f.port).await;
        assert_eq!(f.host.trusted_devices().len(), 1);
        send(&mut tablet, pair("tablet")).await;
        recv_kind(&mut tablet, "welcome").await;
        send(&mut tablet, json!({"t": "settingsCopy", "from": "phone"})).await;
        assert_eq!(
            recv_kind(&mut tablet, "notice").await["code"],
            "settings",
            "forgetting a device drops its settings"
        );
    });
}

#[test]
fn voice_stops_after_it_starts_even_when_sent_right_away() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t": "voiceStart"})).await;
        send(&mut ws, json!({"t": "voiceStop", "cancel": false})).await;
        send(&mut ws, json!({"t": "voiceStart"})).await;
        wait_for_voice(&f.delegate, 3).await;
        drop(ws);
    });
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        !f.delegate.recognizing.load(std::sync::atomic::Ordering::SeqCst),
        "disconnect must cancel an in-flight recognizer or skip its queued start"
    );
    assert_eq!(
        f.delegate.voice.lock().unwrap().last(),
        Some(&"stop"),
        "a disconnect cannot leave a late recognizer running"
    );
}

#[test]
fn pause_during_voice_start_cancels_the_late_recognizer_after_resume() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("voice-pause-race", json!({"method":"pair","code":code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t":"voiceStart"})).await;
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !f.delegate.starting_voice.load(std::sync::atomic::Ordering::SeqCst)
            && std::time::Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert!(f.delegate.starting_voice.load(std::sync::atomic::Ordering::SeqCst));
        f.host.set_paused(true);
        f.host.set_paused(false);
        tokio::time::sleep(Duration::from_millis(180)).await;
        let calls = f.delegate.voice.lock().unwrap().clone();
        assert_eq!(calls.last(), Some(&"stop"), "an in-progress start cannot revive cancelled dictation: {calls:?}");
    });
}

#[test]
fn windows_qr_address_prefers_the_real_lan_adapter() {
    use crate::host::windows_adapter_rank as rank;
    let wifi = rank("Wi-Fi", "Intel(R) Wi-Fi 6E AX211 160MHz", 71, true);
    let ethernet = rank("Ethernet", "Realtek PCIe GbE Family Controller", 6, true);
    let wsl = rank("vEthernet (WSL (Hyper-V firewall))", "Hyper-V Virtual Ethernet Adapter", 6, false);
    let external_switch = rank("vEthernet (External)", "Hyper-V Virtual Ethernet Adapter #2", 6, true);
    let virtualbox = rank("Ethernet 2", "VirtualBox Host-Only Ethernet Adapter", 6, false);
    let hotspot = rank("Local Area Connection* 10", "Microsoft Wi-Fi Direct Virtual Adapter #2", 71, false);
    let tailscale = rank("Tailscale", "Tailscale Tunnel", 53, false);
    let unplugged_router = rank("Ethernet", "Intel(R) Ethernet Connection", 6, false);
    assert_eq!(wifi, (0, false));
    assert_eq!(ethernet, (0, false));
    assert!(external_switch.0 < unplugged_router.0 && unplugged_router.0 < wsl.0);
    assert_eq!(wsl, virtualbox);
    assert_eq!(hotspot.0, wsl.0);
    assert_eq!(tailscale, (4, true));
    assert!(rank("Wi-Fi", "Intel", 71, true).0 < rank("NordLynx", "NordLynx Tunnel", 53, true).0);
}

#[test]
fn right_side_modifiers_arrive_from_the_wire_and_unknown_bits_are_refused() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t": "tap", "code": KEY_Q, "mods": 0x100})).await;
        send(&mut ws, json!({"t": "tap", "code": KEY_Q, "mods": 0x1000})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
    });
    std::thread::sleep(Duration::from_millis(200));
    let events = f.recorder.take();
    let right = flags::COMMAND | flags::DEVICE_RIGHT_COMMAND;
    assert_eq!(
        events,
        vec![
            Synth::Flags { code: KEY_RIGHT_COMMAND, flags: right },
            Synth::Key { code: KEY_Q, down: true, flags: right, repeat: false },
            Synth::Key { code: KEY_Q, down: false, flags: right, repeat: false },
            Synth::Flags { code: KEY_RIGHT_COMMAND, flags: 0 },
        ],
        "only the tap with known bits is typed"
    );
}

#[test]
fn deck_steps_wait_for_the_input_queued_before_them() {
    let f = fixture_with(true);
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    // A hundred pieces of text, each followed by a short pause.
    let text = "a".repeat(1600);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        let steps = json!([
            {"kind": "text", "text": text},
            {"kind": "app", "id": "com.apple.Notes"},
            {"kind": "keys", "code": KEY_C, "mods": mods::CONTROL, "char": "c"},
            {"kind": "url", "url": " https://example.com\n"},
        ]);
        send(&mut ws, json!({"t": "action", "id": 1, "action": {"kind": "sequence", "steps": steps}})).await;
        let result = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(result["ok"], true, "{result}");
    });
    let events = f.recorder.take();
    let typed = events.iter().filter(|e| matches!(e, Synth::Text { .. })).count();
    assert_eq!(typed, 100);
    assert!(events[typed..].iter().any(|e| matches!(e, Synth::Key { code: KEY_C, down: false, .. })), "{events:?}");
    let all = events.len();
    assert_eq!(
        f.delegate.calls.lock().unwrap().as_slice(),
        [("app com.apple.Notes".to_string(), typed), ("url https://example.com".to_string(), all),],
        "the app comes forward after the typing, and the link opens after Ctrl+C"
    );
}

#[test]
fn a_slow_app_list_never_replaces_a_newer_one() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.delegate.slow_stale_apps.store(true, std::sync::atomic::Ordering::SeqCst);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t": "apps"})).await;
        // Let the first list start before the app quits and the phone asks again.
        tokio::time::sleep(Duration::from_millis(50)).await;
        send(&mut ws, json!({"t": "apps"})).await;
        assert_eq!(recv_kind(&mut ws, "apps").await["apps"][0]["name"], "Safari");
        tokio::time::sleep(Duration::from_millis(500)).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        loop {
            let message = recv(&mut ws).await;
            assert_ne!(message["t"], "apps", "the older list arrived after the newer one: {message}");
            if message["t"] == "pong" {
                break;
            }
        }
    });
}

#[test]
fn input_sent_after_a_paste_waits_for_its_command_v() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.delegate.slow_paste.store(true, std::sync::atomic::Ordering::SeqCst);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t": "text", "text": "hello", "mode": "paste"})).await;
        send(&mut ws, json!({"t": "tap", "code": KEY_RETURN})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
    });
    std::thread::sleep(Duration::from_millis(200));
    let events = f.recorder.take();
    let down = |key| events.iter().position(|e| matches!(e, Synth::Key { code, down: true, .. } if *code == key));
    let (pasted, returned) = (down(KEY_V).expect("⌘V posted"), down(KEY_RETURN).expect("Return posted"));
    assert!(pasted < returned, "Return arrived before the paste: {events:?}");
}

async fn wait_for_voice(delegate: &MockDelegate, count: usize) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while delegate.voice.lock().unwrap().len() < count {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("voice operation did not finish");
}

#[test]
fn feature_updates_describe_the_session_like_its_welcome() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await["features"].clone();

        let mut config = f.config.clone();
        config.allow_shell = !config.allow_shell;
        f.host.update_config(config);
        let mut expected = welcome.clone();
        expected["shell"] = json!(!welcome["shell"].as_bool().unwrap());
        assert_eq!(recv_kind(&mut ws, "features").await["features"], expected);

        f.host.permission_changed();
        assert_eq!(recv_kind(&mut ws, "features").await["features"], expected);
    });
}

#[test]
fn disabling_dictation_cancels_recognition_and_refuses_later_audio_and_results() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t": "voiceStart", "id": 17})).await;
        wait_for_voice(&f.delegate, 1).await;
        let session = f.host.connected_devices()[0].session;
        let mut config = f.config.clone();
        config.voice_available = false;
        f.host.update_config(config);
        let stopped = recv_kind(&mut ws, "voice").await;
        assert_eq!(stopped["state"], "unavailable", "older clients need a voice reply to release their microphone");
        assert_eq!(stopped["id"], 17);
        assert_eq!(recv_kind(&mut ws, "features").await["features"]["voice"], false);
        assert_eq!(f.delegate.voice.lock().unwrap().as_slice(), ["start", "stop"]);
        ws.send(Message::Binary(vec![crate::protocol::binary::AUDIO, 0, 0].into())).await.unwrap();
        f.host.voice_update(
            session,
            crate::api::VoiceUpdate {
                request_id: Some(17),
                state: crate::protocol::VoiceState::Listening,
                text: Some("late text".into()),
                is_final: true,
                message: None,
            },
        );
        send(&mut ws, json!({"t": "ping", "id": 99})).await;
        loop {
            let message = recv(&mut ws).await;
            assert_ne!(message["t"], "voice", "revoked recognition must not reach the phone");
            if message["t"] == "pong" {
                break;
            }
        }
        assert!(!f.delegate.voice.lock().unwrap().contains(&"audio"));
    });
}

#[test]
fn pause_cancels_voice_and_resuming_requires_a_new_start() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t": "voiceStart", "id": 1})).await;
        wait_for_voice(&f.delegate, 1).await;
        f.host.set_paused(true);
        recv_kind(&mut ws, "paused").await;
        f.host.set_paused(false);
        recv_kind(&mut ws, "paused").await;
        let session = f.host.connected_devices()[0].session;
        f.host.voice_update(
            session,
            crate::api::VoiceUpdate {
                request_id: Some(1),
                state: crate::protocol::VoiceState::Listening,
                text: Some("cancelled phrase".into()),
                is_final: true,
                message: None,
            },
        );
        ws.send(Message::Binary(vec![crate::protocol::binary::AUDIO, 0, 0].into())).await.unwrap();
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        loop {
            let message = recv(&mut ws).await;
            assert_ne!(message["t"], "voice", "resume must not revive a cancelled dictation");
            if message["t"] == "pong" {
                break;
            }
        }
        assert_eq!(f.delegate.voice.lock().unwrap().as_slice(), ["start", "stop"]);
        send(&mut ws, json!({"t": "voiceStart", "id": 2})).await;
        wait_for_voice(&f.delegate, 3).await;
        ws.send(Message::Binary(vec![crate::protocol::binary::AUDIO, 0, 0].into())).await.unwrap();
        send(&mut ws, json!({"t": "ping", "id": 2})).await;
        recv_kind(&mut ws, "pong").await;
        assert_eq!(f.delegate.voice.lock().unwrap().as_slice(), ["start", "stop", "start", "audio"]);
    });
}

#[test]
fn voice_updates_echo_their_dictation_id() {
    let f = fixture();
    let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t": "voiceStart", "id": 42})).await;
        wait_for_voice(&f.delegate, 1).await;
        let session = f.host.connected_devices()[0].session;
        f.host.voice_update(
            session,
            crate::api::VoiceUpdate {
                request_id: Some(42),
                state: crate::protocol::VoiceState::Stopped,
                text: None,
                is_final: false,
                message: None,
            },
        );
        assert_eq!(recv_kind(&mut ws, "voice").await["id"], 42);
    });
}

#[test]
fn deck_saves_acknowledge_persistence_and_reject_stale_revisions() {
    let f = fixture();
    f.rt.block_on(async {
        let mut phone = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut phone, hello("phone", json!({"method": "pair", "code": code}))).await;
        let initial = recv_kind(&mut phone, "welcome").await;
        let mut tablet = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut tablet, hello("tablet", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut tablet, "welcome").await;
        let mut changed = initial["deck"].clone();
        changed["pages"][0]["name"] = json!("Phone edit");
        send(&mut phone, json!({"t": "deckSave", "deck": changed, "id": 7, "revision": initial["deckRevision"]})).await;
        let accepted = recv_kind(&mut phone, "deckSaved").await;
        assert_eq!(accepted["ok"], true);
        assert_eq!(accepted["id"], 7);
        assert_eq!(accepted["revision"], 1);
        let disk: Value = serde_json::from_str(
            &std::fs::read_to_string(std::path::Path::new(&f.config.data_dir).join("deck.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(disk["pages"][0]["name"], "Phone edit");
        recv_kind(&mut tablet, "deck").await;
        send(&mut tablet, json!({"t": "deckSave", "deck": initial["deck"], "id": 8, "revision": 0})).await;
        let rejected = recv_kind(&mut tablet, "deckSaved").await;
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["id"], 8);
        assert_eq!(rejected["revision"], 1);
        assert!(rejected["message"].as_str().unwrap().contains("another device"));
        assert_eq!(serde_json::from_str::<Value>(&f.host.deck_json()).unwrap()["pages"][0]["name"], "Phone edit");
    });
}

#[test]
fn ambiguous_deck_ids_are_rejected_before_import_save_and_sync() {
    let f = fixture();
    let initial: Value = serde_json::from_str(&f.host.deck_json()).unwrap();
    f.host.set_deck_json(initial.to_string()).unwrap();
    let path = std::path::Path::new(&f.config.data_dir).join("deck.json");
    let before = std::fs::read(&path).unwrap();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone", json!({"method":"pair", "code":code}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await;
        for problem in 0..4 {
            let mut invalid = initial.clone();
            match problem {
                0 => invalid["pages"][0]["id"] = json!(""),
                1 => invalid["pages"][1]["id"] = invalid["pages"][0]["id"].clone(),
                2 => invalid["pages"][0]["tiles"][0]["id"] = json!(""),
                _ => invalid["pages"][0]["tiles"][1]["id"] = invalid["pages"][0]["tiles"][0]["id"].clone(),
            }
            assert!(f.host.set_deck_json(invalid.to_string()).is_err(), "native imports must validate IDs");
            send(&mut ws, json!({"t":"deckSave", "id":problem, "deck":invalid, "revision":welcome["deckRevision"]}))
                .await;
            let refused = recv_kind(&mut ws, "deckSaved").await;
            assert_eq!(refused["ok"], false);
            assert_eq!(refused["revision"], welcome["deckRevision"]);
            assert_eq!(serde_json::from_str::<Value>(&f.host.deck_json()).unwrap(), initial);
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    });
}

#[test]
fn failed_deck_writes_are_acknowledged_without_changing_the_deck() {
    let f = fixture();
    std::fs::create_dir(std::path::Path::new(&f.config.data_dir).join("deck.json")).unwrap();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        let initial = recv_kind(&mut ws, "welcome").await;
        let mut changed = initial["deck"].clone();
        changed["pages"][0]["name"] = json!("Must not stick");
        send(&mut ws, json!({"t": "deckSave", "deck": changed, "id": 9, "revision": 0})).await;
        let rejected = recv_kind(&mut ws, "deckSaved").await;
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["revision"], 0);
        assert_eq!(serde_json::from_str::<Value>(&f.host.deck_json()).unwrap(), initial["deck"]);
    });
}

/// A valid deck whose compact JSON is exactly `bytes` long.
fn deck_of_size(bytes: usize) -> crate::deck::Deck {
    const TILES: usize = 5 * 64;
    let build = |base: usize, extra: usize| -> crate::deck::Deck {
        let pages: Vec<Value> = (0..5)
            .map(|p| {
                let tiles: Vec<Value> = (0..64)
                    .map(|i| {
                        let len = base + usize::from(p * 64 + i < extra);
                        json!({"id": format!("t{p}-{i}"), "label": "x", "action": {"kind": "text", "text": "a".repeat(len)}})
                    })
                    .collect();
                json!({"id": format!("p{p}"), "name": "P", "columns": 4, "tiles": tiles})
            })
            .collect();
        serde_json::from_value(json!({"version": 1, "pages": pages})).unwrap()
    };
    let deficit = bytes - serde_json::to_vec(&build(1, 0)).unwrap().len();
    let deck = build(1 + deficit / TILES, deficit % TILES);
    assert_eq!(serde_json::to_vec(&deck).unwrap().len(), bytes);
    deck.validate().unwrap();
    deck
}

/// Valid, within the save limit, and several times larger once indented.
fn deeply_nested_deck() -> crate::deck::Deck {
    let leaves: Vec<Value> = (0..8).map(|_| json!({"kind": "delay", "ms": 0})).collect();
    let level =
        |steps: &Vec<Value>| -> Vec<Value> { (0..8).map(|_| json!({"kind": "sequence", "steps": steps})).collect() };
    let innermost = level(&leaves);
    let middle = level(&innermost);
    let tiles: Vec<Value> = (0..64)
        .map(|i| json!({"id": format!("t{i}"), "label": "x", "action": {"kind": "sequence", "steps": middle}}))
        .collect();
    serde_json::from_value(json!({"version": 1, "pages": [{"id": "p", "name": "P", "columns": 4, "tiles": tiles}]}))
        .unwrap()
}

#[test]
fn exports_stay_importable_when_indenting_would_exceed_the_file_limit() {
    use crate::deck::{MAX_DECK_BYTES, MAX_DECK_FILE_BYTES};
    let f = fixture();
    let deck = deeply_nested_deck();
    assert!(serde_json::to_vec(&deck).unwrap().len() <= MAX_DECK_BYTES);
    assert!(serde_json::to_string_pretty(&deck).unwrap().len() > MAX_DECK_FILE_BYTES);
    f.host.set_deck_json(serde_json::to_string(&deck).unwrap()).unwrap();
    let exported = f.host.deck_json();
    assert!(exported.len() < MAX_DECK_FILE_BYTES);
    assert!(!exported.contains('\n'));
    f.host.set_deck_json(exported).unwrap();
}

#[test]
fn the_default_deck_still_exports_indented() {
    let f = fixture();
    assert!(f.host.deck_json().contains("\n  "));
}

#[test]
fn deck_summary_lists_pages_and_counts_buttons_without_the_json() {
    let f = fixture();
    let default: Value = serde_json::from_str(&f.host.deck_json()).unwrap();
    let pages: Vec<_> = default["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|page| DeckPageSummary {
            name: page["name"].as_str().unwrap().into(),
            buttons: page["tiles"].as_array().unwrap().len() as u32,
        })
        .collect();
    assert_eq!(f.host.deck_summary(), pages);

    let tile = |id: &str| json!({"id": id, "label": "x", "action": {"kind": "delay", "ms": 10}});
    let deck = json!({"version": 1, "pages": [
        {"id": "a", "name": "A", "columns": 4, "tiles": [tile("t1"), tile("t2")]},
        {"id": "b", "name": "B", "columns": 4, "tiles": [tile("t3")]},
    ]});
    f.host.set_deck_json(deck.to_string()).unwrap();
    let summary = |name: &str, buttons| DeckPageSummary { name: name.into(), buttons };
    assert_eq!(f.host.deck_summary(), vec![summary("A", 2), summary("B", 1)]);
}

#[test]
fn deck_size_limit_is_exact() {
    use crate::deck::{DeckError, MAX_DECK_BYTES};
    deck_of_size(MAX_DECK_BYTES).check_size().unwrap();
    let err = deck_of_size(MAX_DECK_BYTES + 1).check_size().unwrap_err();
    assert_eq!(err, DeckError::Oversized(MAX_DECK_BYTES + 1));
    assert!(err.to_string().contains("it’s 1 KB over the limit"), "{err}");
}

#[test]
fn oversized_decks_are_refused_on_import_and_phone_saves() {
    use crate::deck::MAX_DECK_BYTES;
    let f = fixture();
    let big = deck_of_size(MAX_DECK_BYTES + 1_500);
    let json = serde_json::to_string(&big).unwrap();
    assert!(json.len() < crate::server::MAX_MESSAGE - 1024);
    let err = f.host.set_deck_json(json).unwrap_err().to_string();
    assert!(err.contains("too large to save"), "{err}");
    let err = f.host.set_deck_json("{not json".into()).unwrap_err().to_string();
    assert!(err.ends_with("That file isn’t a WinPalm deck, or it’s damaged."), "{err}");
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        let initial = recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t": "deckSave", "deck": big, "id": 5, "revision": 0})).await;
        let rejected = recv_kind(&mut ws, "deckSaved").await;
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["revision"], 0);
        assert!(rejected["message"].as_str().unwrap().contains("2 KB over the limit"), "{rejected}");
        assert_eq!(serde_json::from_str::<Value>(&f.host.deck_json()).unwrap(), initial["deck"]);
    });
}

#[test]
fn an_oversized_deck_saved_earlier_still_loads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deck.json");
    let big = deck_of_size(crate::deck::MAX_DECK_BYTES + 50_000);
    std::fs::write(&path, serde_json::to_vec(&big).unwrap()).unwrap();
    assert_eq!(crate::host::load_deck(&path), Some(big));
    assert!(path.exists(), "the deck must not be quarantined");
}

#[test]
fn failed_deck_resets_report_the_error_without_changing_the_deck() {
    let f = fixture();
    let initial = f.host.deck_json();
    let mut changed: Value = serde_json::from_str(&initial).unwrap();
    changed["pages"][0]["name"] = json!("Keep me");
    f.host.set_deck_json(changed.to_string()).unwrap();
    let before = f.host.deck_json();
    let revision = f.shared.state().deck_revision;
    std::fs::remove_file(std::path::Path::new(&f.config.data_dir).join("deck.json")).ok();
    std::fs::create_dir(std::path::Path::new(&f.config.data_dir).join("deck.json")).unwrap();
    assert!(f.host.reset_deck().is_err());
    assert_eq!(f.host.deck_json(), before);
    assert_eq!(f.shared.state().deck_revision, revision);
}

#[test]
fn queued_voice_starts_cannot_restart_recording_after_pause_and_resume() {
    let f = fixture();
    let (started, entering) = std::sync::mpsc::channel();
    let (release, ready) = std::sync::mpsc::channel();
    *f.delegate.voice_gate.lock().unwrap() = Some((started, ready));
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("phone", json!({"method": "pair", "code": code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t": "voiceStart", "id": 1})).await;
        entering.recv_timeout(Duration::from_secs(2)).unwrap();
        send(&mut ws, json!({"t": "voiceStart", "id": 2})).await;
        send(&mut ws, json!({"t": "ping", "id": 1})).await;
        recv_kind(&mut ws, "pong").await;
        std::thread::scope(|scope| {
            let pausing = scope.spawn(|| f.host.set_paused(true));
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !f.host.is_paused() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            assert!(f.host.is_paused());
            release.send(()).unwrap();
            pausing.join().unwrap();
        });
        f.host.set_paused(false);
        send(&mut ws, json!({"t": "voiceStart", "id": 3})).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while !f.delegate.voice_requests.lock().unwrap().contains(&Some(3)) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(*f.delegate.voice_requests.lock().unwrap(), [Some(1), Some(3)]);
    });
}

#[test]
fn settings_saves_acknowledge_persistence_and_idempotent_retries() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("settings-acks", json!({"method":"pair", "code":code}))).await;
        assert_eq!(recv(&mut ws).await["settingsSaveAck"], true);
        for id in [41, 42] {
            send(&mut ws, json!({"t":"settingsSave", "id":id, "settings":{"theme":"dark"}, "updatedAt":100})).await;
            let result = recv_kind(&mut ws, "settingsSaved").await;
            assert_eq!(result["id"], id);
            assert_eq!(result["ok"], true);
            assert_eq!(result["updatedAt"], 100);
        }
        send(&mut ws, json!({"t":"settingsSave", "id":43, "settings":"invalid", "updatedAt":101})).await;
        let result = recv_kind(&mut ws, "settingsSaved").await;
        assert_eq!(result["id"], 43);
        assert_eq!(result["ok"], false);
        send(&mut ws, json!({"t":"settingsCopy", "from":"settings-acks"})).await;
        assert_eq!(recv_kind(&mut ws, "settings").await["settings"]["theme"], "dark");
        send(&mut ws, json!({"t":"settingsSave", "id":44, "settings":{}, "updatedAt":"invalid"})).await;
        let result = recv_kind(&mut ws, "settingsSaved").await;
        assert_eq!(result["id"], 44);
        assert_eq!(result["ok"], false);
    });
}

#[test]
fn a_failed_settings_write_can_be_retried_with_the_same_timestamp() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("settings-retry", json!({"method":"pair", "code":code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        let directory = std::path::Path::new(&f.config.data_dir).join("settings");
        std::fs::write(&directory, b"not a directory").unwrap();
        send(&mut ws, json!({"t":"settingsSave", "id":1, "settings":{"theme":"dark"}, "updatedAt":100})).await;
        assert_eq!(recv_kind(&mut ws, "settingsSaved").await["ok"], false);
        std::fs::remove_file(&directory).unwrap();
        send(&mut ws, json!({"t":"settingsSave", "id":2, "settings":{"theme":"dark"}, "updatedAt":100})).await;
        let result = recv_kind(&mut ws, "settingsSaved").await;
        assert_eq!(result["ok"], true);
        assert_eq!(result["updatedAt"], 100);
    });
}

#[test]
fn speech_start_failures_preserve_the_specific_windows_cause() {
    let f = fixture();
    *f.delegate.speech_problem.lock().unwrap() =
        Some("Windows could not open the speech language. Error 0x80131515.".into());
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("speech-problem", json!({"method":"pair", "code":code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(&mut ws, json!({"t":"voiceStart", "id":17})).await;
        let result = recv_kind(&mut ws, "voice").await;
        assert_eq!(result["id"], 17);
        assert_eq!(result["state"], "unavailable");
        assert_eq!(result["message"], "Windows could not open the speech language. Error 0x80131515.");
    });
}

#[test]
fn an_app_that_cannot_activate_stops_the_rest_of_the_sequence() {
    let f = fixture();
    f.delegate.app_failure.store(true, std::sync::atomic::Ordering::SeqCst);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("app-failure", json!({"method":"pair", "code":code}))).await;
        assert_eq!(recv(&mut ws).await["t"], "welcome");
        send(
            &mut ws,
            json!({"t":"action", "id":21, "action":{"kind":"sequence", "steps":[
                {"kind":"app", "id":"missing-app", "op":"open"},
                {"kind":"text", "text":"must not be typed", "enter":true}
            ]}}),
        )
        .await;
        assert_eq!(recv_kind(&mut ws, "actionResult").await["ok"], false);
        assert!(f.recorder.0.lock().unwrap().is_empty(), "Failed activation must not type into the old foreground app");
    });
}

#[test]
fn pause_releases_held_input_before_a_slow_speech_start_finishes() {
    let f = fixture();
    let (started, entering) = std::sync::mpsc::channel();
    let (release, ready) = std::sync::mpsc::channel();
    *f.delegate.voice_gate.lock().unwrap() = Some((started, ready));
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("pause-held-input", json!({"method":"pair", "code":code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t":"key", "code":KEY_C, "down":true, "repeat":false})).await;
        tokio::time::timeout(Duration::from_secs(1), async {
            while f.recorder.0.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap();
        send(&mut ws, json!({"t":"voiceStart", "id":1})).await;
        entering.recv_timeout(Duration::from_secs(2)).unwrap();
        std::thread::scope(|scope| {
            let pausing = scope.spawn(|| f.host.set_paused(true));
            let deadline = std::time::Instant::now() + Duration::from_millis(500);
            let released = loop {
                if f.recorder
                    .0
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|event| matches!(event, Synth::Key { code: KEY_C, down: false, .. }))
                {
                    break true;
                }
                if std::time::Instant::now() >= deadline {
                    break false;
                }
                std::thread::sleep(Duration::from_millis(2));
            };
            release.send(()).unwrap();
            pausing.join().unwrap();
            assert!(released, "Held input cannot wait for speech startup to finish");
        });
    });
}

#[test]
fn pausing_cancels_finishing_recordings_after_the_newer_one_has_completed() {
    let f = fixture();
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        let code = f.host.pairing_info().link.split("#pair=").nth(1).unwrap().to_string();
        send(&mut ws, hello("finishing-voice", json!({"method":"pair", "code":code}))).await;
        recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t":"voiceStart", "id":1})).await;
        send(&mut ws, json!({"t":"voiceStop", "id":1, "cancel":false})).await;
        send(&mut ws, json!({"t":"voiceStart", "id":2})).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while !f.delegate.voice_requests.lock().unwrap().contains(&Some(2)) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        })
        .await
        .unwrap();
        let session = f.host.connected_devices()[0].session;
        f.host.voice_update(
            session,
            crate::api::VoiceUpdate {
                request_id: Some(2),
                state: crate::protocol::VoiceState::Stopped,
                text: None,
                is_final: false,
                message: None,
            },
        );
        let stopped_before = f.delegate.voice.lock().unwrap().iter().filter(|op| **op == "stop").count();
        f.host.set_paused(true);
        let stopped_after = f.delegate.voice.lock().unwrap().iter().filter(|op| **op == "stop").count();
        assert_eq!(stopped_after, stopped_before + 1, "The earlier, still-finishing recognizer must also be cancelled");
    });
}

#[test]
fn screen_viewing_needs_a_separate_native_grant_and_filters_late_lists() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await;
        assert_eq!(welcome["features"]["display"], false);
        assert!(!f.host.trusted_devices()[0].display_allowed);
        let session = f.host.connected_devices()[0].session;

        send(&mut ws, json!({"t":"displays", "id":1})).await;
        assert!(recv_kind(&mut ws, "displays").await["message"].as_str().unwrap().contains("off"));
        let mut config = f.config.clone();
        config.display_enabled = true;
        f.host.update_config(config);
        send(&mut ws, json!({"t":"displays", "id":2})).await;
        assert!(recv_kind(&mut ws, "displays").await["displays"].as_array().unwrap().is_empty());
        assert!(f.delegate.display_commands.lock().unwrap().is_empty());

        f.host.set_display_allowed("viewer".into(), true);
        assert_eq!(recv_kind(&mut ws, "displayAccess").await["allowed"], true);
        assert!(f.host.trusted_devices()[0].display_allowed);
        send(&mut ws, json!({"t":"displays", "id":3})).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            f.delegate.display_commands.lock().unwrap().contains(&(session, DisplayCommand::List { request_id: 3 }))
        );
        let display = crate::protocol::DisplayInfo {
            id: "monitor".into(),
            name: "Test display".into(),
            width: 2560,
            height: 1440,
            main: true,
        };
        f.host.display_sources(session, 2, vec![display.clone()], None);
        f.host.display_sources(session, 3, vec![display], None);
        let sources = recv_kind(&mut ws, "displays").await;
        assert_eq!(sources["id"], 3, "a stale native list must not replace the requested list");
        assert_eq!(sources["displays"][0]["id"], "monitor");

        f.host.set_display_allowed("viewer".into(), false);
        assert_eq!(recv_kind(&mut ws, "displayAccess").await["allowed"], false);
        f.host.display_sources(session, 3, vec![], None);
        send(&mut ws, json!({"t":"displays", "id":4})).await;
        let denied = recv_kind(&mut ws, "displays").await;
        assert_eq!(denied["id"], 4);
        assert!(denied["displays"].as_array().unwrap().is_empty());
        assert!(!f.host.display_frame(session, 999, vec![1], 0, true));
    });
}

#[test]
fn a_temporary_connection_cannot_inherit_or_persist_a_remembered_devices_screen_grant() {
    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut remembered = connect(f.port).await;
        send(&mut remembered, hello("same-id", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut remembered, "welcome").await;
        f.host.set_display_allowed("same-id".into(), true);
        recv_kind(&mut remembered, "displayAccess").await;

        let mut temporary = connect(f.port).await;
        let mut request = hello("same-id", json!({"method":"pin", "pin":f.host.pairing_info().pin}));
        request["remember"] = json!(false);
        send(&mut temporary, request).await;
        recv_kind(&mut temporary, "welcome").await;
        let session = f.host.connected_devices().into_iter().find(|d| !d.remembered).unwrap().session;
        assert!(!f.host.connected_devices().into_iter().find(|d| d.session == session).unwrap().display_allowed);
        f.host.set_display_allowed("same-id".into(), true);
        assert!(!f.host.connected_devices().into_iter().find(|d| d.session == session).unwrap().display_allowed);
        send(&mut temporary, json!({"t":"displays", "id":1})).await;
        assert!(recv_kind(&mut temporary, "displays").await["displays"].as_array().unwrap().is_empty());

        f.host.set_session_display_allowed(session, true);
        assert_eq!(recv_kind(&mut temporary, "displayAccess").await["allowed"], true);
        f.host.set_session_display_allowed(session, false);
        assert_eq!(recv_kind(&mut temporary, "displayAccess").await["allowed"], false);
        assert!(
            f.host.trusted_devices()[0].display_allowed,
            "changing a temporary connection cannot modify a stored grant"
        );
    });
}

#[test]
fn screen_access_is_revoked_before_a_pairing_can_reuse_it() {
    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        f.host.set_display_allowed("viewer".into(), true);
        recv_kind(&mut ws, "displayAccess").await;
        let mut again = connect(f.port).await;
        send(&mut again, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut again, "welcome").await;
        assert!(!f.host.trusted_devices()[0].display_allowed);
        send(&mut ws, json!({"t":"displays", "id":1})).await;
        assert!(recv_kind(&mut ws, "displays").await["displays"].as_array().unwrap().is_empty());
    });
}

#[test]
fn screen_video_negotiates_over_plain_websocket_and_stops_before_accepting_late_frames() {
    use std::time::Instant;
    use str0m::change::SdpAnswer;
    use str0m::media::{Direction, MediaKind};
    use str0m::net::{Protocol, Receive};
    use str0m::{Candidate, Event, Input, Output, Rtc};

    for end in ["stop", "pause", "revoke", "disable", "sleep", "disconnect"] {
        let f = fixture();
        let mut config = f.config.clone();
        config.display_enabled = true;
        f.host.update_config(config);
        f.host.set_pin_shown(true);
        f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("video-peer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        f.host.set_display_allowed("video-peer".into(), true);
        recv_kind(&mut ws, "displayAccess").await;
        let session = f.host.connected_devices()[0].session;
        send(&mut ws, json!({"t":"displays", "id":1})).await;
        for _ in 0..100 {
            if f.delegate.display_commands.lock().unwrap().contains(&(session, DisplayCommand::List { request_id: 1 })) { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        f.host.display_sources(session, 1, vec![crate::protocol::DisplayInfo { id: "test".into(), name: "Test".into(), width: 640, height: 360, main: true }], None);
        recv_kind(&mut ws, "displays").await;

        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local = socket.local_addr().unwrap();
        let mut builder = Rtc::builder();
        builder.codec_config().clear();
        builder.codec_config().add_h264(114.into(), Some(115.into()), true, 0x640c2a);
        builder.codec_config().add_h264(108.into(), Some(109.into()), true, 0x42e01f);
        let mut receiver = builder.build(Instant::now());
        receiver.add_local_candidate(Candidate::host(local, "udp").unwrap());
        while !matches!(receiver.poll_output().unwrap(), Output::Timeout(_)) {}
        let mut change = receiver.sdp_api();
        change.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
        let (offer, pending) = change.apply().unwrap();
        send(&mut ws, json!({"t":"displayStart", "id":2, "displayId":"test", "quality":"auto", "sdp":offer.to_sdp_string()})).await;
        let answer = loop {
            let answer = recv_kind(&mut ws, "displayState").await;
            if answer["state"] == "answer" { break answer; }
            assert_ne!(answer["state"], "error", "negotiation failed: {answer}");
        };
        receiver.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(answer["sdp"].as_str().unwrap()).unwrap()).unwrap();

        let mut buffer = [0; 2048];
        let mut pulse = tokio::time::interval(Duration::from_millis(20));
        let began = Instant::now();
        let mut generation = None;
        let mut timestamp = 0;
        let mut received_high = false;
        'video: loop {
            assert!(began.elapsed() < Duration::from_secs(5), "the encrypted video transport never delivered a frame");
            let deadline = loop {
                match receiver.poll_output().unwrap() {
                    Output::Timeout(deadline) => break deadline,
                    Output::Transmit(packet) => { socket.send_to(&packet.contents, packet.destination).await.unwrap(); }
                    Output::Event(Event::MediaData(data)) => {
                        assert!(!data.data.is_empty());
                        if !received_high {
                            assert_eq!(*data.pt, 114);
                            received_high = true;
                        } else if *data.pt == 108 {
                            break 'video;
                        }
                    }
                    _ => {}
                }
            };
            tokio::select! {
                result = socket.recv_from(&mut buffer) => {
                    let (length, source) = result.unwrap();
                    let packet = Receive::new(Protocol::Udp, source, local, &buffer[..length]).unwrap();
                    receiver.handle_input(Input::Receive(Instant::now(), packet)).unwrap();
                }
                _ = pulse.tick() => {
                    send(&mut ws, json!({"t":"displayAlive", "id":2})).await;
                    generation = f.delegate.display_commands.lock().unwrap().iter().find_map(|(owner, command)| {
                        if *owner == session && let DisplayCommand::Start { generation, .. } = command { Some(*generation) } else { None }
                    }).or(generation);
                    if let Some(generation) = generation {
                        // Minimal IDR payload: the transport test verifies
                        // packetization/decryption, not an H.264 decoder.
                        let (profile, constraints) = if received_high { (0x42, 0xc0) } else { (0x64, 0x0c) };
                        let keyframe = vec![0,0,0,1,0x67,profile,constraints,31,0x80,0,0,0,1,0x65,0x88,0x84,0x21];
                        f.host.display_frame(session, generation, keyframe, timestamp, true);
                        timestamp += 33_333;
                    }
                }
                _ = tokio::time::sleep_until(deadline.into()) => { receiver.handle_input(Input::Timeout(Instant::now())).unwrap(); }
            }
        }
        let generation = generation.expect("capture must start only after video negotiation");
        send(&mut ws, json!({"t":"displayStop", "id":1})).await;
        send(&mut ws, json!({"t":"ping", "id":987})).await;
        recv_kind(&mut ws, "pong").await;
        assert!(f.host.display_frame(session, generation, vec![0,0,0,1,0x67,0x42,0xc0,31,0x80,0,0,0,1,0x65,0x88,0x84,0x21], timestamp, true), "an old stop cannot cancel the current view");
        if end != "stop" {
            assert!(f.host.display_capture_active(session, generation));
            match end {
                "pause" => { f.host.set_paused(true); f.host.set_paused(false); }
                "revoke" => { f.host.set_display_allowed("video-peer".into(), false); f.host.set_display_allowed("video-peer".into(), true); }
                "disable" => {
                    let mut config = f.config.clone();
                    f.host.update_config(config.clone());
                    config.display_enabled = true;
                    f.host.update_config(config);
                }
                "sleep" => { f.host.set_display_awake(false); f.host.set_display_awake(true); }
                "disconnect" => f.host.disconnect(session),
                _ => unreachable!(),
            }
            assert!(!f.host.display_capture_active(session, generation), "old capture revived after {end}");
            assert!(!f.host.display_frame(session, generation, vec![0,0,0,1,0x65,0x88], timestamp, true));
            assert!(f.delegate.display_commands.lock().unwrap().contains(&(session, DisplayCommand::Stop { generation })));
            return;
        }
        send(&mut ws, json!({"t":"displayStop", "id":2})).await;
        loop { if recv_kind(&mut ws, "displayState").await["state"] == "stopped" { break; } }
        assert!(!f.host.display_frame(session, generation, vec![1], timestamp, true));
        assert!(f.delegate.display_commands.lock().unwrap().contains(&(session, DisplayCommand::Stop { generation })));

        // A client may reuse its own request ID. Late native failures and
        // cleanup from the prior worker must not cancel that replacement.
        send(&mut ws, json!({"t":"displayStart", "id":2, "displayId":"test", "quality":"auto", "sdp":offer.to_sdp_string()})).await;
        loop {
            let message = recv_kind(&mut ws, "displayState").await;
            if message["id"] == 2 && message["state"] == "connecting" { break; }
        }
        f.host.display_failed(session, generation, "Late failure from the prior capture".into());
        send(&mut ws, json!({"t":"displayStart", "id":99, "displayId":"test", "quality":"auto", "sdp":offer.to_sdp_string()})).await;
        loop {
            let message = recv_kind(&mut ws, "displayState").await;
            if message["id"] == 99 {
                assert_eq!(message["state"], "error");
                assert!(message["message"].as_str().unwrap().contains("already viewing"), "the replacement lost its viewer slot: {message}");
                break;
            }
        }
        send(&mut ws, json!({"t":"displayStop", "id":2})).await;
        loop { if recv_kind(&mut ws, "displayState").await["state"] == "stopped" { break; } }

        // A suspended phone may never deliver Stop. Its lease must still
        // release the viewer slot, even before media negotiation finishes.
        send(&mut ws, json!({"t":"displayStart", "id":3, "displayId":"test", "quality":"auto", "sdp":offer.to_sdp_string()})).await;
        let expired = loop {
            let message = recv_kind(&mut ws, "displayState").await;
            assert_ne!(message["state"], "error", "the prior viewer slot was not released: {message}");
            if message["id"] == 3 && message["state"] == "stopped" { break message; }
        };
        assert!(expired["message"].as_str().unwrap().contains("no longer active"));
        send(&mut ws, json!({"t":"displayStart", "id":4, "displayId":"test", "quality":"auto", "sdp":offer.to_sdp_string()})).await;
        let restarted = recv_kind(&mut ws, "displayState").await;
        assert_eq!(restarted["id"], 4);
        assert_eq!(restarted["state"], "connecting");
        send(&mut ws, json!({"t":"displayStop", "id":4})).await;
    });
    }
}

#[test]
fn existing_pairings_do_not_automatically_gain_screen_access() {
    let device: crate::auth::TrustedDevice = serde_json::from_value(json!({
        "id":"old-phone", "name":"Phone", "model":"Phone", "pairedAt":1,
        "lastSeen":2, "lastAddress":"127.0.0.1"
    }))
    .unwrap();
    assert!(!device.display_allowed);
}

fn latest_display_approval(f: &Fixture) -> crate::api::DisplayApprovalRequest {
    f.delegate
        .events
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find_map(|event| {
            if let HostEvent::DisplayApprovalRequested { request } = event { Some(request.clone()) } else { None }
        })
        .expect("the PC must receive a separate screen approval request")
}

#[test]
fn requesting_screen_access_cannot_grant_it_and_native_approval_is_bound_to_the_connection() {
    for remembered in [true, false] {
        let f = fixture();
        f.host.set_pin_shown(true);
        f.rt.block_on(async {
            let mut ws = connect(f.port).await;
            let mut request = hello("requesting-phone", json!({"method":"pin", "pin":f.host.pairing_info().pin}));
            request["remember"] = json!(remembered);
            send(&mut ws, request).await;
            recv_kind(&mut ws, "welcome").await;
            send(&mut ws, json!({"t":"displayAccessRequest", "id":7})).await;
            assert_eq!(recv_kind(&mut ws, "displayRequest").await["state"], "pending");
            let request = latest_display_approval(&f);
            assert_eq!(request.remembered, remembered);
            assert_eq!(f.host.pending_display_approvals()[0].id, request.id);
            assert!(!f.host.connected_devices()[0].display_allowed);
            assert!(f.delegate.display_commands.lock().unwrap().is_empty(), "requesting must never begin capture");
            assert!(!f.host.respond_display_approval(request.id + 1, true));
            assert!(f.host.respond_display_approval(request.id, true));
            assert!(f.host.pending_display_approvals().is_empty());
            assert_eq!(recv_kind(&mut ws, "displayAccess").await["allowed"], true);
            assert_eq!(recv_kind(&mut ws, "displayRequest").await["state"], "allowed");
            assert!(f.host.connected_devices()[0].display_allowed);
            assert!(!f.host.respond_display_approval(request.id, true), "an approval can be consumed only once");
            if remembered {
                assert!(f.host.trusted_devices()[0].display_allowed);
            } else {
                assert!(f.host.trusted_devices().is_empty());
            }
        });
    }
}

#[test]
fn screen_approval_cannot_survive_revocation_pause_sleep_repair_or_client_cancellation() {
    for stop in ["revoke", "pause", "sleep", "repair", "cancel"] {
        let f = fixture();
        f.host.set_pin_shown(true);
        f.rt.block_on(async {
            let mut ws = connect(f.port).await;
            send(&mut ws, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
            recv_kind(&mut ws, "welcome").await;
            send(&mut ws, json!({"t":"displayAccessRequest", "id":5})).await;
            recv_kind(&mut ws, "displayRequest").await;
            let request = latest_display_approval(&f);
            match stop {
                "revoke" => f.host.set_display_allowed("viewer".into(), false),
                "pause" => {
                    f.host.set_paused(true);
                    f.host.set_paused(false);
                }
                "sleep" => {
                    f.host.set_display_awake(false);
                    f.host.set_display_awake(true);
                }
                "repair" => {
                    let mut again = connect(f.port).await;
                    send(&mut again, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
                    recv_kind(&mut again, "welcome").await;
                }
                "cancel" => {
                    send(&mut ws, json!({"t":"displayAccessCancel", "id":5})).await;
                    recv_kind(&mut ws, "displayRequest").await;
                }
                _ => unreachable!(),
            }
            assert!(!f.host.respond_display_approval(request.id, true), "stale approval survived {stop}");
            assert!(f.host.pending_display_approvals().is_empty(), "stale prompt survived {stop}");
            assert!(!f.host.trusted_devices()[0].display_allowed);
        });
    }
}

#[test]
fn declined_screen_approval_is_rate_limited_across_token_reconnects() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await;
        send(&mut ws, json!({"t":"displayAccessRequest", "id":5})).await;
        recv_kind(&mut ws, "displayRequest").await;
        assert!(f.host.respond_display_approval(latest_display_approval(&f).id, false));
        assert_eq!(recv_kind(&mut ws, "displayRequest").await["state"], "denied");
        let mut second = connect(f.port).await;
        send(&mut second, hello("viewer", json!({"method":"token", "token":welcome["token"]}))).await;
        recv_kind(&mut second, "welcome").await;
        send(&mut second, json!({"t":"displayAccessRequest", "id":6})).await;
        assert_eq!(recv_kind(&mut second, "displayRequest").await["state"], "error");
        let count = f
            .delegate
            .events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, HostEvent::DisplayApprovalRequested { .. }))
            .count();
        assert_eq!(count, 1);
    });
}

#[test]
fn screen_approval_expires_without_native_interaction() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("viewer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        let session = f.host.connected_devices()[0].session;
        f.shared.displays.request_access(f.shared.clone(), session, 7);
        let request = latest_display_approval(&f);
        tokio::time::pause();
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(61)).await;
        tokio::task::yield_now().await;
        assert!(!f.host.respond_display_approval(request.id, true));
        assert!(!f.host.trusted_devices()[0].display_allowed);
    });
}

fn check_hd_transfer(patches: bool) {
    use std::time::Instant;
    use str0m::change::SdpAnswer;
    use str0m::net::{Protocol, Receive};
    use str0m::{Candidate, Event, Input, Output, Rtc};
    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("original-peer", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        f.host.set_display_allowed("original-peer".into(), true);
        recv_kind(&mut ws, "displayAccess").await;
        let session = f.host.connected_devices()[0].session;
        send(&mut ws, json!({"t":"displays", "id":1})).await;
        for _ in 0..100 {
            if f.delegate.display_commands.lock().unwrap().contains(&(session, DisplayCommand::List { request_id: 1 })) { break; }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        f.host.display_sources(session, 1, vec![crate::protocol::DisplayInfo { id: "test".into(), name: "Test".into(), width: 1920, height: 1080, main: true }], None);
        recv_kind(&mut ws, "displays").await;
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let local = socket.local_addr().unwrap();
        let mut receiver = Rtc::builder().build(Instant::now());
        receiver.add_local_candidate(Candidate::host(local, "udp").unwrap());
        while !matches!(receiver.poll_output().unwrap(), Output::Timeout(_)) {}
        let mut change = receiver.sdp_api();
        change.add_channel("cmdpalm.original".into());
        let (offer, pending) = change.apply().unwrap();
        send(&mut ws, json!({"t":"displayStart", "id":2, "displayId":"test", "quality":"original", "patches":patches, "sdp":offer.to_sdp_string()})).await;
        let answer = loop {
            let state = recv_kind(&mut ws, "displayState").await;
            assert_ne!(state["state"], "error", "{state}");
            if state["state"] == "answer" { break state; }
        };
        receiver.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(answer["sdp"].as_str().unwrap()).unwrap()).unwrap();
        // Larger than the SCTP send buffer: correct delivery requires the
        // sender to honor backpressure rather than enqueueing a whole frame.
        let image: Vec<u8> = (0..300_000).map(|i| (i * 31 + i / 7) as u8).collect();
        let skipped: Vec<u8> = image.iter().map(|byte| byte ^ 0x55).collect();
        let newest: Vec<u8> = image.iter().rev().copied().collect();
        let patch: Vec<u8> = {
            let mut body = Vec::with_capacity(24 + 4096);
            body.extend_from_slice(&12u32.to_le_bytes());
            body.extend_from_slice(&34u32.to_le_bytes());
            body.extend_from_slice(&64u32.to_le_bytes());
            body.extend_from_slice(&64u32.to_le_bytes());
            body.extend_from_slice(&1920u32.to_le_bytes());
            body.extend_from_slice(&1080u32.to_le_bytes());
            body.extend((0..4096).map(|i| (i * 17) as u8));
            body
        };
        let mut pictures: Vec<([u8; 4], Vec<u8>)> = Vec::new();
        let mut received = Vec::new();
        let mut current_magic = [0u8; 4];
        let mut expected_len = 0usize;
        let mut buffer = [0; 2048];
        let mut pulse = tokio::time::interval(Duration::from_millis(20));
        let began = Instant::now();
        let mut generation = None;
        let mut sent = false;
        let mut queued_patch = false;
        let target = if patches { 3 } else { 2 };
        while pictures.len() < target {
            assert!(began.elapsed() < Duration::from_secs(12), "HD picture transfer stalled at {} bytes", received.len());
            let deadline = loop {
                match receiver.poll_output().unwrap() {
                    Output::Timeout(deadline) => break deadline,
                    Output::Transmit(packet) => { socket.send_to(&packet.contents, packet.destination).await.unwrap(); }
                    Output::Event(Event::ChannelData(data)) => {
                        assert!(data.binary); assert!(data.data.len() <= 16 * 1024);
                        let magic: [u8; 4] = data.data[..4].try_into().unwrap();
                        assert!(magic == *b"CPNG" || (patches && magic == *b"CPAT"), "unexpected magic {magic:?}");
                        let total = u32::from_le_bytes(data.data[8..12].try_into().unwrap()) as usize;
                        let offset = u32::from_le_bytes(data.data[12..16].try_into().unwrap()) as usize;
                        if offset == 0 {
                            current_magic = magic;
                            expected_len = total;
                            received.clear();
                        }
                        assert_eq!(magic, current_magic);
                        assert_eq!(total, expected_len);
                        assert_eq!(offset, received.len());
                        if pictures.is_empty() && received.is_empty() {
                            let generation = generation.unwrap();
                            assert!(f.host.display_frame(session, generation, skipped.clone(), 1, true));
                            assert!(f.host.display_frame(session, generation, newest.clone(), 2, true));
                        }
                        received.extend_from_slice(&data.data[16..]);
                        if received.len() == expected_len {
                            pictures.push((current_magic, std::mem::take(&mut received)));
                            if patches && pictures.len() == 2 && !queued_patch {
                                let generation = generation.unwrap();
                                assert!(f.host.try_display_frame(session, generation, patch.clone(), 3, false).is_ok());
                                queued_patch = true;
                            }
                        }
                    }
                    _ => {}
                }
            };
            tokio::select! {
                packet = socket.recv_from(&mut buffer) => {
                    let (size, source) = packet.unwrap();
                    receiver.handle_input(Input::Receive(Instant::now(), Receive::new(Protocol::Udp, source, local, &buffer[..size]).unwrap())).unwrap();
                }
                _ = pulse.tick() => {
                    send(&mut ws, json!({"t":"displayAlive", "id":2})).await;
                    generation = f.delegate.display_commands.lock().unwrap().iter().find_map(|(_, command)| {
                        if let DisplayCommand::Start { generation, original: true, max_dimension, fps, patches: cmd_patches, .. } = command {
                            assert_eq!((*max_dimension, *fps, *cmd_patches), (3840, 4, patches));
                            Some(*generation)
                        } else { None }
                    }).or(generation);
                    if !sent && let Some(generation) = generation { sent = f.host.display_frame(session, generation, image.clone(), 0, true); }
                }
                _ = tokio::time::sleep_until(deadline.into()) => { receiver.handle_input(Input::Timeout(Instant::now())).unwrap(); }
                message = ws.next() => {
                    if let Some(Ok(Message::Text(text))) = message {
                        let state: Value = serde_json::from_str(&text).unwrap();
                        assert!(!(state["t"] == "displayState" && state["state"] == "stopped"), "{state}");
                    }
                }
            }
        }
        assert_eq!(pictures[0].0, *b"CPNG");
        assert!(pictures[0].1 == image, "encrypted transport must preserve original picture bytes exactly");
        assert_eq!(pictures[1].0, *b"CPNG");
        assert!(pictures[1].1 != skipped, "a picture replaced while waiting must not be sent");
        assert!(pictures[1].1 == newest, "the newest picture must follow the one in flight");
        if patches {
            assert_eq!(pictures[2].0, *b"CPAT");
            assert!(pictures[2].1 == patch, "a negotiated patch must follow its base picture intact");
        }
        send(&mut ws, json!({"t":"displayStop", "id":2})).await;
        loop { if recv_kind(&mut ws, "displayState").await["state"] == "stopped" { break; } }
        assert!(!f.host.display_frame(session, generation.unwrap(), image, 1, true));
    });
}

#[test]
fn original_pictures_cross_encrypted_data_channels_with_bounded_chunks_and_stop_cleanly() {
    check_hd_transfer(false);
}

#[test]
fn negotiated_hd_patches_follow_their_base_picture_over_the_data_channel() {
    check_hd_transfer(true);
}

#[test]
fn an_unreadable_device_list_preserves_tokens_and_refuses_to_overwrite_the_file() {
    let f = fixture();
    let path = std::path::Path::new(&f.config.data_dir).join("devices.json");
    // A directory is unreadable as a JSON file even when tests run as root.
    std::fs::create_dir(&path).unwrap();
    f.shared.state().trust = crate::auth::TrustStore::load(Some(path.clone()));
    f.host.set_pin_shown(true);
    let pin = f.host.pairing_info().pin;
    f.rt.block_on(async {
        for auth in [json!({"method":"token", "token":"saved-token"}), json!({"method":"pin", "pin":pin})] {
            let mut ws = connect(f.port).await;
            send(&mut ws, hello("paired-phone", auth)).await;
            let denied = recv_kind(&mut ws, "denied").await;
            assert_eq!(denied["reason"], "busy", "never tell the phone to erase its saved token");
            assert_eq!(denied["retryAfter"], 5);
        }
    });
    assert!(path.is_dir(), "a remembered pairing must not replace an unreadable list");
    assert_eq!(f.host.pairing_info().pin, pin, "refused pairing must not consume the PIN");
    assert!(f.host.trusted_devices().is_empty());
}

#[test]
fn repeated_display_list_requests_share_one_answer_instead_of_failing() {
    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("lister", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        f.host.set_display_allowed("lister".into(), true);
        recv_kind(&mut ws, "displayAccess").await;
        let session = f.host.connected_devices()[0].session;
        let lists = |f: &Fixture| {
            let commands = f.delegate.display_commands.lock().unwrap();
            commands.iter().filter(|(_, command)| matches!(command, DisplayCommand::List { .. })).count()
        };
        let display = crate::protocol::DisplayInfo {
            id: "monitor".into(),
            name: "Test".into(),
            width: 1920,
            height: 1080,
            main: true,
        };

        // A second request during the native query receives that query's answer.
        send(&mut ws, json!({"t":"displays", "id":1})).await;
        send(&mut ws, json!({"t":"displays", "id":2})).await;
        send(&mut ws, json!({"t":"ping", "id":1})).await;
        recv_kind(&mut ws, "pong").await;
        assert_eq!(lists(&f), 1, "overlapping requests must not start overlapping native queries");
        f.host.display_sources(session, 1, vec![display.clone()], None);
        let sources = recv_kind(&mut ws, "displays").await;
        assert_eq!(sources["id"], 2, "the answer belongs to the phone's newest request");
        assert_eq!(sources["displays"][0]["id"], "monitor");
        f.host.display_sources(session, 1, vec![], None);

        // A double tap right after an answer still shows the displays.
        send(&mut ws, json!({"t":"displays", "id":3})).await;
        send(&mut ws, json!({"t":"ping", "id":2})).await;
        // A cached list is sent before the pong. Keep it rather than letting
        // recv_kind discard the very response this test is checking.
        let mut cached = None;
        loop {
            let message = recv(&mut ws).await;
            if message["t"] == "displays" {
                cached = Some(message);
            } else if message["t"] == "pong" {
                break;
            }
        }
        // A slow test machine can outlast the repeat window and query again.
        if lists(&f) == 2 {
            f.host.display_sources(session, 3, vec![display], None);
        }
        let repeated = match cached {
            Some(message) => message,
            None => recv_kind(&mut ws, "displays").await,
        };
        assert_eq!(repeated["id"], 3);
        assert_eq!(repeated["displays"][0]["id"], "monitor", "a repeated request must never hide the displays");
    });
}

#[test]
fn input_event_marker_is_wplm() {
    assert_eq!(crate::input_event_marker(), 0x5750_4c4d);
}

#[test]
fn active_app_is_sent_only_to_devices_that_follow_it() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut follower = connect(f.port).await;
        send(&mut follower, hello("follower", json!({"method":"pin","pin":f.host.pairing_info().pin}))).await;
        let _ = recv_kind(&mut follower, "welcome").await;
        let mut other = connect(f.port).await;
        send(&mut other, hello("other", json!({"method":"pin","pin":f.host.pairing_info().pin}))).await;
        let _ = recv_kind(&mut other, "welcome").await;

        f.host.set_active_app(Some("builtin:notepad".into()));
        send(&mut follower, json!({"t":"followActiveApp","enabled":true})).await;
        let active = recv_kind(&mut follower, "activeApp").await;
        assert_eq!(active["appId"], "builtin:notepad");

        f.host.set_active_app(Some("builtin:explorer".into()));
        let active = recv_kind(&mut follower, "activeApp").await;
        assert_eq!(active["appId"], "builtin:explorer");

        send(&mut other, json!({"t":"ping","id":7})).await;
        let pong = recv(&mut other).await;
        assert_eq!(pong["t"], "pong", "non-followers must not receive activeApp updates");
    });
}

#[test]
fn finding_the_pointer_needs_no_viewing_lease_and_never_posts_input() {
    let f = fixture();
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("locator", json!({"method":"pin","pin":f.host.pairing_info().pin}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await;
        assert_eq!(welcome["features"]["findPointer"], true);

        send(&mut ws, json!({"t":"action","id":1,"action":{"kind":"system","name":"findPointer"}})).await;
        let result = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(result["ok"], true);
        assert_eq!(*f.delegate.natives.lock().unwrap(), [NativeCommand::FindPointer]);
        assert!(f.delegate.posted.0.lock().unwrap().is_empty());
    });
}

#[test]
fn app_windows_can_move_without_screen_access_and_obey_pause() {
    let f = fixture();
    f.delegate.window_moves_enabled.store(true, std::sync::atomic::Ordering::SeqCst);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("mover", json!({"method":"pin","pin":f.host.pairing_info().pin}))).await;
        let welcome = recv_kind(&mut ws, "welcome").await;
        assert_eq!(welcome["features"]["windowMoves"], true);
        assert_eq!(welcome["features"]["display"], false);

        send(&mut ws, json!({"t":"windowDisplays","id":10,"appId":"builtin:notepad"})).await;
        let list = recv_kind(&mut ws, "windowDisplays").await;
        assert_eq!(list["id"], 10);
        assert_eq!(list["currentDisplayId"], "monitor-1");
        assert_eq!(list["displays"][0]["id"], "monitor-2");

        send(&mut ws, json!({"t":"moveWindow","id":11,"appId":"builtin:notepad","displayId":"monitor-2"})).await;
        let moved = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(moved["ok"], true);
        assert_eq!(*f.delegate.window_moves.lock().unwrap(), [("builtin:notepad".into(), "monitor-2".into())]);

        f.host.set_paused(true);
        send(&mut ws, json!({"t":"moveWindow","id":12,"appId":"builtin:notepad","displayId":"monitor-2"})).await;
        let refused = recv_kind(&mut ws, "actionResult").await;
        assert_eq!(refused["ok"], false);
    });
}

#[test]
fn names_new_home_screen_installations_after_the_current_pc() {
    let f = fixture();
    let manifest_path = std::path::Path::new(&f.config.web_root).join("manifest.webmanifest");
    std::fs::write(&manifest_path, r#"{"name":"WinPalm","short_name":"WinPalm","id":"/","start_url":"/"}"#).unwrap();
    f.host.set_pin_shown(true);
    let port = f.port;
    f.rt.block_on(async {
        let get = |path: &'static str| async move {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
            stream.write_all(req.as_bytes()).await.unwrap();
            let mut buf = String::new();
            stream.read_to_string(&mut buf).await.unwrap();
            buf
        };

        for (index, (name, label)) in [
            ("Studio PC", "Studio PC"),
            ("Rahat's Gaming Workstation", "Rah…kstation"),
            ("Cafe\u{301} Editing Desktop", "Caf…Desktop"),
            ("Ca\u{301}fe\u{301} Editing Desktop", "Ca\u{301}f…Desktop"),
        ]
        .into_iter()
        .enumerate()
        {
            let mut config = f.config.clone();
            config.computer_name = name.into();
            f.host.update_config(config);

            let response = get("/manifest.webmanifest").await;
            let manifest: Value = serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(manifest["name"], format!("{label} · WinPalm"));
            assert_eq!(manifest["short_name"], label);

            let info = get("/api/info").await;
            let info: Value = serde_json::from_str(info.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(info["name"], name);
            assert_eq!(info["homeScreenName"], label);

            let mut ws = connect(port).await;
            send(&mut ws, hello(&format!("pc-label-{index}"), json!({"method":"pin","pin":f.host.pairing_info().pin})))
                .await;
            let welcome = recv_kind(&mut ws, "welcome").await;
            assert_eq!(welcome["host"]["name"], name);
            assert_eq!(welcome["host"]["homeScreenName"], label);
        }
    });
}

#[test]
fn serves_gzip_web_assets_only_when_accepted() {
    let f = fixture();
    let asset = std::path::Path::new(&f.config.web_root).join("app.js");
    std::fs::write(&asset, b"console.log('winpalm');").unwrap();
    std::fs::write(std::path::Path::new(&f.config.web_root).join("app.js.gz"), b"FAKEGZ").unwrap();
    let port = f.port;
    f.rt.block_on(async {
        let request = |path: &'static str, accept: &'static str| async move {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let req = format!(
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept-Encoding: {accept}\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            stream.read_to_end(&mut buf).await.unwrap();
            buf
        };

        let plain = String::from_utf8(request("/app.js", "identity").await).unwrap();
        assert!(plain.contains("Vary: Accept-Encoding"));
        assert!(!plain.contains("Content-Encoding: gzip"));
        assert!(plain.ends_with("console.log('winpalm');"));

        let gzipped = String::from_utf8(request("/app.js", "gzip").await).unwrap();
        assert!(gzipped.contains("Content-Encoding: gzip"));
        assert!(gzipped.contains("Vary: Accept-Encoding"));
        assert!(gzipped.ends_with("FAKEGZ"));

        let direct_gz = String::from_utf8(request("/app.js.gz", "gzip").await).unwrap();
        assert!(direct_gz.starts_with("HTTP/1.1 404 "));
    });
}

#[test]
fn display_start_during_a_list_refresh_keeps_the_displays_already_offered() {
    let f = fixture();
    let mut config = f.config.clone();
    config.display_enabled = true;
    f.host.update_config(config);
    f.host.set_pin_shown(true);
    f.rt.block_on(async {
        let mut ws = connect(f.port).await;
        send(&mut ws, hello("refresher", json!({"method":"pin", "pin":f.host.pairing_info().pin}))).await;
        recv_kind(&mut ws, "welcome").await;
        f.host.set_display_allowed("refresher".into(), true);
        recv_kind(&mut ws, "displayAccess").await;
        let session = f.host.connected_devices()[0].session;
        let lists = || {
            let commands = f.delegate.display_commands.lock().unwrap();
            commands.iter().filter(|(_, command)| matches!(command, DisplayCommand::List { .. })).count()
        };
        let display = crate::protocol::DisplayInfo {
            id: "monitor".into(),
            name: "Test".into(),
            width: 1920,
            height: 1080,
            main: true,
        };

        send(&mut ws, json!({"t":"displays", "id":1})).await;
        for _ in 0..100 {
            if lists() == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        f.host.display_sources(session, 1, vec![display], None);
        recv_kind(&mut ws, "displays").await;

        tokio::time::sleep(Duration::from_millis(350)).await;
        send(&mut ws, json!({"t":"displays", "id":2})).await;
        for _ in 0..100 {
            if lists() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(lists(), 2, "the refresh must start a second native query that stays unanswered");

        let offer = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n";
        send(&mut ws, json!({"t":"displayStart", "id":3, "displayId":"monitor", "quality":"auto", "sdp":offer})).await;
        let state = recv_kind(&mut ws, "displayState").await;
        assert_eq!(state["state"], "connecting", "{state}");
        send(&mut ws, json!({"t":"displayStop", "id":3})).await;
        loop {
            if recv_kind(&mut ws, "displayState").await["state"] == "stopped" {
                break;
            }
        }
    });
}

#[test]
fn failed_removal_warns_until_the_change_is_saved() {
    use crate::api::RemovalIssue;
    let f = fixture();
    let data = std::path::Path::new(&f.config.data_dir);
    let path = data.join("devices.json");
    let device = crate::protocol::DeviceInfo { id: "phone".into(), name: "Phone".into(), model: "test".into() };
    f.shared.state().trust.issue(&device, "127.0.0.1".parse().unwrap());
    f.shared.save_trust();
    std::fs::rename(&path, data.join("backup")).unwrap();
    std::fs::create_dir(&path).unwrap();
    f.host.forget_device("phone".into());
    assert!(f.host.trusted_devices().is_empty());
    assert_eq!(f.host.removal_issue(), Some(RemovalIssue::NotSaved));
    assert!(f.host.has_device_data());
    std::fs::remove_dir(&path).unwrap();
    f.host.retry_unsaved();
    assert_eq!(f.host.removal_issue(), None);
    assert!(!f.host.has_device_data());
    assert!(crate::auth::TrustStore::load(Some(path)).devices().is_empty());
    assert!(
        f.delegate.events.lock().unwrap().iter().any(|e| matches!(e, HostEvent::RemovalIssueChanged { issue: None }))
    );
}

#[test]
fn removing_a_device_retries_failed_settings_cleanup() {
    let f = fixture();
    let data = std::path::Path::new(&f.config.data_dir);
    let device = crate::protocol::DeviceInfo { id: "phone".into(), name: "Phone".into(), model: "test".into() };
    f.shared.state().trust.issue(&device, "127.0.0.1".parse().unwrap());
    f.shared
        .save_device_settings("phone", crate::prefs::SavedSettings { settings: json!({"theme":"dark"}), updated_at: 1 })
        .unwrap();
    let path = std::fs::read_dir(data.join("settings")).unwrap().next().unwrap().unwrap().path();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    f.host.forget_all_devices();
    assert_eq!(f.host.removal_issue(), Some(crate::api::RemovalIssue::FilesLeft));
    assert!(f.shared.device_settings().get("phone").is_none());
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, b"obsolete").unwrap();
    f.host.retry_unsaved();
    assert!(!path.exists());
    assert_eq!(f.host.removal_issue(), None);
}
