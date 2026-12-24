//! The local server: one port that speaks HTTP and HTTPS, serves the web
//! client and app icons, and upgrades `/ws` to the control WebSocket.

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, UNIX_EPOCH};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::api::HostEvent;
use crate::deck::{Deck, DeckError};
use crate::host::{Shared, lan_addresses};
use crate::protocol::ServerMessage;
use crate::{auth, session, store, tls};

const PORT_ATTEMPTS: u16 = 20;
const HEAD_LIMIT: usize = 16 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const TLS_TIMEOUT: Duration = Duration::from_secs(10);
const ICON_CACHE_LIMIT: usize = 256;
/// Open connections, so idle sockets from one device can't use up the app's
/// file descriptors and lock out real phones.
const MAX_CONNECTIONS: usize = 128;
const MAX_CONNECTIONS_PER_ADDRESS: usize = 16;
/// One machine can use any number of IPv6 addresses in its /64, but phones
/// on the same home network share one too, so a /64 gets several devices' worth.
const MAX_CONNECTIONS_PER_PREFIX: usize = MAX_CONNECTIONS / 2;
const MAX_REQUESTS_PER_CONNECTION: usize = 200;
const MAX_KEEP_ALIVE: Duration = Duration::from_secs(120);
pub const MAX_MESSAGE: usize = 1 << 20;
const IDENTITY_CHECK: Duration = Duration::from_secs(60 * 60);
const IDENTITY_RETRY: Duration = Duration::from_secs(60);
/// Upper bound between background interface/trust checks when idle.
/// Windows wakes housekeeping immediately on NetworkAddressChanged events.
const HOUSEKEEPING_POLL: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });

#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("The deck changed on another device. Review your edit and save again.")]
    Conflict,
    #[error(transparent)]
    Deck(#[from] DeckError),
    #[error("could not save the deck: {0}")]
    Io(#[from] std::io::Error),
}

/// Orders deck saves by when they were asked for.
pub(crate) fn deck_ticket(shared: &Shared) -> u64 {
    shared.deck_tickets.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
}

pub(crate) fn save_deck(shared: &Shared, deck: Deck) -> Result<(), SaveError> {
    save_deck_as(shared, deck, deck_ticket(shared))
}

/// Saves can run on separate threads and get here out of order. One older
/// than the deck already saved is dropped, as if it had come first.
pub(crate) fn save_deck_as(shared: &Shared, deck: Deck, ticket: u64) -> Result<(), SaveError> {
    save_deck_version(shared, deck, ticket, None).map(|_| ())
}

pub(crate) fn save_deck_version(
    shared: &Shared,
    deck: Deck,
    ticket: u64,
    revision: Option<u64>,
) -> Result<u64, SaveError> {
    deck.validate()?;
    deck.check_size()?;
    let mut newest = shared.deck_lock.lock().unwrap_or_else(|p| p.into_inner());
    let current = shared.state().deck_revision;
    if revision.is_some_and(|base| base != current) {
        return Err(SaveError::Conflict);
    }
    if ticket < *newest {
        return if revision.is_some() { Err(SaveError::Conflict) } else { Ok(current) };
    }
    if let Some(dir) = shared.data_dir() {
        store::save(&dir.join("deck.json"), &deck)?;
    }
    *newest = ticket;
    let revision = {
        let mut state = shared.state();
        state.deck = deck.clone();
        state.deck_revision += 1;
        state.deck_revision
    };
    shared.broadcast(ServerMessage::Deck { deck, revision });
    drop(newest);
    shared.emit(HostEvent::DeckChanged);
    Ok(revision)
}

fn bind(port: u16, loopback_only: bool) -> std::io::Result<(TcpListener, Option<TcpListener>)> {
    let address = if loopback_only { Ipv4Addr::LOCALHOST } else { Ipv4Addr::UNSPECIFIED };
    let v4 = std::net::TcpListener::bind(SocketAddr::from((address, port)))?;
    v4.set_nonblocking(true)?;
    let port = v4.local_addr()?.port();
    if loopback_only {
        return Ok((TcpListener::from_std(v4)?, None));
    }
    // Phones resolving `name.local` often try IPv6 first; listen there too
    // when possible so connections do not wait for a fallback.
    let v6 = (|| -> std::io::Result<std::net::TcpListener> {
        let socket = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::STREAM, None)?;
        socket.set_only_v6(true)?;
        // On Windows, SO_REUSEADDR would let another process bind the same
        // port and take over connections; its sockets don't need it.
        #[cfg(not(windows))]
        socket.set_reuse_address(true)?;
        socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())?;
        socket.listen(128)?;
        socket.set_nonblocking(true)?;
        Ok(socket.into())
    })()
    .inspect_err(|err| tracing::info!(%err, port, "not listening on IPv6"))
    .ok();
    Ok((TcpListener::from_std(v4)?, v6.and_then(|l| TcpListener::from_std(l).ok())))
}

pub(crate) async fn start(shared: Arc<Shared>, shutdown: watch::Receiver<bool>) -> std::io::Result<(u16, bool)> {
    let config = shared.config();
    let preferred = config.port;
    let mut last_err = None;
    let mut bound = None;
    let attempts = if preferred == 0 { 1 } else { PORT_ATTEMPTS };
    for offset in 0..attempts {
        let Some(port) = preferred.checked_add(offset) else { break };
        match bind(port, config.loopback_only) {
            Ok(listeners) => {
                bound = Some(listeners);
                break;
            }
            Err(err) => last_err = Some(err),
        }
    }
    let Some((v4, v6)) = bound else {
        let err = last_err.unwrap_or_else(|| std::io::Error::other("no port available"));
        return Err(std::io::Error::new(err.kind(), format!("could not listen on port {preferred}: {err}")));
    };
    let port = v4.local_addr()?.port();
    shared.port.store(port, Ordering::Relaxed);

    let addresses = lan_addresses();
    let names = identity_names(&shared, &addresses);
    let identity_due = next_identity_check(refresh_identity(&shared).await);

    for listener in std::iter::once(v4).chain(v6) {
        tokio::spawn(accept_loop(shared.clone(), listener, shutdown.clone()));
    }
    tokio::spawn(housekeeping(shared.clone(), addresses, names, identity_due, shutdown));
    Ok((port, preferred != 0 && port != preferred))
}

/// Names the server certificate must cover right now.
fn identity_names(shared: &Shared, addresses: &[IpAddr]) -> Vec<String> {
    let config = shared.config();
    tls::server_names_with_custom(&config.host_name, crate::host::custom_host_name(&config).as_deref(), addresses)
}

/// Create or reissue the TLS certificate synchronously for the current config
/// and network addresses. Returns whether HTTPS is set up as well as it can be.
pub(crate) fn refresh_identity_now(shared: &Shared) -> bool {
    let _guard = shared.tls_lock.lock().unwrap_or_else(|p| p.into_inner());
    let Some(dir) = shared.data_dir() else { return true };
    let addresses = lan_addresses();
    let names = identity_names(shared, &addresses);
    match tls::load_identity(&dir.join("tls"), &names) {
        Ok(identity) => {
            *shared.tls.write().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(identity));
            true
        }
        Err(err) => {
            tracing::error!(%err, "HTTPS is unavailable");
            false
        }
    }
}

async fn refresh_identity(shared: &Arc<Shared>) -> bool {
    let shared = shared.clone();
    match tokio::task::spawn_blocking(move || refresh_identity_now(&shared)).await {
        Ok(ok) => ok,
        Err(err) => {
            tracing::error!(%err, "certificate task failed");
            false
        }
    }
}

/// When to look at the certificate again: soon after a failure, and every so
/// often anyway, so a PC that runs for months renews it before it expires.
fn next_identity_check(refreshed: bool) -> Instant {
    Instant::now() + if refreshed { IDENTITY_CHECK } else { IDENTITY_RETRY }
}

async fn housekeeping(
    shared: Arc<Shared>,
    mut addresses: Vec<IpAddr>,
    mut names: Vec<String>,
    mut identity_due: Instant,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut last_save_retry = Instant::now();
    loop {
        let now = Instant::now();
        let pairing_due = now + shared.state().pairing.expires_in(now).max(Duration::from_secs(1));
        let next_due = (now + HOUSEKEEPING_POLL).min(pairing_due).min(identity_due);
        tokio::select! {
            _ = tokio::time::sleep_until(next_due.into()) => {}
            _ = shared.housekeeping_wake.notified() => {}
            _ = shutdown.changed() => return,
        }
        let now = Instant::now();
        let rotated = shared.state().pairing.refresh(now);
        let current = lan_addresses();
        let moved = current != addresses;
        if moved {
            addresses = current;
        }
        // A new address, or the PC renamed in System Settings, needs a
        // certificate that names it.
        let wanted = identity_names(&shared, &addresses);
        if wanted != names || now >= identity_due {
            names = wanted;
            identity_due = next_identity_check(refresh_identity(&shared).await);
        }
        if rotated || moved {
            shared.emit(HostEvent::PairingChanged);
        }
        if last_save_retry.elapsed() >= HOUSEKEEPING_POLL && shared.unsaved() {
            last_save_retry = Instant::now();
            let saving = shared.clone();
            let _ = tokio::task::spawn_blocking(move || saving.retry_unsaved()).await;
        }
    }
}

async fn accept_loop(shared: Arc<Shared>, listener: TcpListener, mut shutdown: watch::Receiver<bool>) {
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = shutdown.changed() => return,
        };
        match accepted {
            Ok((stream, peer)) => {
                let peer = peer.ip().to_canonical();
                let Some(slot) = ConnectionSlot::take(&shared, peer) else {
                    tracing::debug!(%peer, "too many connections; refusing");
                    continue;
                };
                let shared = shared.clone();
                let shutdown = shutdown.clone();
                tokio::spawn(async move {
                    let _slot = slot;
                    connection(shared, stream, peer, shutdown).await;
                });
            }
            Err(err) => {
                // EMFILE and friends: back off instead of spinning.
                tracing::warn!(%err, "accept failed");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

fn open_connections(shared: &Shared) -> usize {
    shared.connections.lock().unwrap_or_else(|p| p.into_inner()).values().sum()
}

/// Counts an open connection until dropped.
pub(crate) struct ConnectionSlot {
    shared: Arc<Shared>,
    peer: IpAddr,
}

impl ConnectionSlot {
    pub(crate) fn take(shared: &Arc<Shared>, peer: IpAddr) -> Option<Self> {
        // A reverse proxy on this PC connects from loopback on behalf of
        // every phone that uses it.
        let proxy = peer.is_loopback() && shared.config().allow_local_proxy;
        let prefix = auth::throttle_key(peer);
        let mut open = shared.connections.lock().unwrap_or_else(|p| p.into_inner());
        let total: usize = open.values().sum();
        let in_prefix: usize = open.iter().filter(|(a, _)| auth::throttle_key(**a) == prefix).map(|(_, n)| n).sum();
        let limit = if proxy { MAX_CONNECTIONS / 2 } else { MAX_CONNECTIONS_PER_ADDRESS };
        let mine = open.entry(peer).or_insert(0);
        if total >= MAX_CONNECTIONS || in_prefix >= MAX_CONNECTIONS_PER_PREFIX || *mine >= limit {
            if *mine == 0 {
                open.remove(&peer);
            }
            return None;
        }
        *mine += 1;
        Some(Self { shared: shared.clone(), peer })
    }
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        let mut open = self.shared.connections.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(count) = open.get_mut(&self.peer) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.peer);
            }
        }
    }
}

async fn connection(shared: Arc<Shared>, stream: TcpStream, peer: IpAddr, shutdown: watch::Receiver<bool>) {
    let _ = stream.set_nodelay(true);
    let mut first = [0u8; 1];
    match timeout(HEAD_TIMEOUT, stream.peek(&mut first)).await {
        Ok(Ok(1)) => {}
        _ => return,
    }
    // 0x16 is a TLS handshake record; anything else is plain HTTP.
    if first[0] == 0x16 {
        let identity = shared.tls.read().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(identity) = identity else { return };
        let acceptor = tokio_rustls::TlsAcceptor::from(identity.config.clone());
        match timeout(TLS_TIMEOUT, acceptor.accept(stream)).await {
            Ok(Ok(tls)) => serve(shared, tls, peer, true, shutdown).await,
            Ok(Err(err)) => tracing::debug!(%err, %peer, "TLS handshake failed"),
            Err(_) => tracing::debug!(%peer, "TLS handshake timed out"),
        }
    } else {
        serve(shared, stream, peer, false, shutdown).await;
    }
}

#[derive(Debug)]
pub(crate) struct Request {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub http10: bool,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn header_values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.headers.iter().filter(move |(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn last_header(&self, name: &str) -> Option<&str> {
        self.headers.iter().rfind(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn query(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn header_has_token(&self, name: &str, token: &str) -> bool {
        self.headers
            .iter()
            .filter(|(k, _)| k == name)
            .any(|(_, v)| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)))
    }

    fn keep_alive(&self) -> bool {
        if self.http10 {
            self.header_has_token("connection", "keep-alive")
        } else {
            !self.header_has_token("connection", "close")
        }
    }
}

pub(crate) fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = bytes.get(i + 1..i + 3)?;
                // from_str_radix would also take a sign, as in `%+1`.
                if !hex.iter().all(u8::is_ascii_hexdigit) {
                    return None;
                }
                let value = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                out.push(value);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

pub(crate) fn parse_head(head: &[u8]) -> Option<Request> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let mut start = lines.next()?.split(' ');
    let method = start.next()?.to_string();
    let target = start.next()?;
    let version = start.next()?;
    if !version.starts_with("HTTP/1.") {
        return None;
    }
    let (raw_path, raw_query) = target.split_once('?').unwrap_or((target, ""));
    // `+` is literal in paths; only queries use it for spaces.
    let path = percent_decode(&raw_path.replace('+', "%2B"))?;
    let query = raw_query
        .split('&')
        .filter(|p| !p.is_empty())
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            Some((percent_decode(k)?, percent_decode(v)?))
        })
        .collect();
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (name, value) = line.split_once(':')?;
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    // A proxy in front could read a different copy of these than this server
    // does, which is how requests get smuggled past it.
    for name in ["host", "origin", "content-length", "transfer-encoding", "sec-websocket-key", "sec-websocket-version"]
    {
        if headers.iter().filter(|(k, _)| k == name).count() > 1 {
            return None;
        }
    }
    Some(Request { method, path, query, headers, http10: version == "HTTP/1.0" })
}

/// Read one request head. Leftover bytes stay in `buf` for the next request.
async fn read_head<S: AsyncRead + Unpin>(stream: &mut S, buf: &mut Vec<u8>, first: bool) -> Option<Vec<u8>> {
    let deadline = if first { HEAD_TIMEOUT } else { IDLE_TIMEOUT };
    let read = async {
        let mut chunk = [0u8; 4096];
        // Only rescan the bytes that could complete a terminator.
        let mut scanned = 0;
        loop {
            if let Some(end) = buf[scanned..].windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + scanned) {
                let head = buf[..end].to_vec();
                buf.drain(..end + 4);
                return Some(head);
            }
            scanned = buf.len().saturating_sub(3);
            if buf.len() > HEAD_LIMIT {
                return None;
            }
            let n = stream.read(&mut chunk).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
    };
    timeout(deadline, read).await.ok().flatten()
}

#[derive(Debug)]
pub(crate) struct Response {
    status: u16,
    content_type: &'static str,
    body: Arc<Vec<u8>>,
    headers: Vec<(&'static str, String)>,
}

impl Response {
    fn new(status: u16, content_type: &'static str, body: impl Into<Arc<Vec<u8>>>) -> Self {
        Self { status, content_type, body: body.into(), headers: Vec::new() }
    }

    fn text(status: u16, text: &str) -> Self {
        Self::new(status, "text/plain; charset=utf-8", text.as_bytes().to_vec())
    }

    fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        304 => "Not Modified",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        421 => "Misdirected Request",
        426 => "Upgrade Required",
        _ => "Error",
    }
}

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
connect-src 'self' ws: wss:; worker-src 'self'; manifest-src 'self'; media-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

async fn write_response<S: AsyncWrite + Unpin>(
    stream: &mut S,
    response: &Response,
    head_only: bool,
    keep_alive: bool,
) -> std::io::Result<()> {
    let not_modified = response.status == 304;
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nConnection: {}\r\n\
X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n\
Content-Security-Policy: {CSP}\r\n",
        response.status,
        reason(response.status),
        response.content_type,
        if keep_alive { "keep-alive" } else { "close" }
    );
    // A 304's Content-Length would describe the full representation.
    if !not_modified {
        write!(head, "Content-Length: {}\r\n", response.body.len()).expect("writing to a String cannot fail");
    }
    for (name, value) in &response.headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    if !head_only && !not_modified {
        stream.write_all(&response.body).await?;
    }
    stream.flush().await
}

async fn serve<S>(shared: Arc<Shared>, mut stream: S, peer: IpAddr, secure: bool, shutdown: watch::Receiver<bool>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut buf = Vec::with_capacity(4096);
    let mut first = true;
    let opened = Instant::now();
    let mut served = 0usize;
    loop {
        let Some(head) = read_head(&mut stream, &mut buf, first).await else { return };
        first = false;
        let Some(request) = parse_head(&head) else {
            let _ = write_response(&mut stream, &Response::text(400, "Bad request"), false, false).await;
            return;
        };
        if request.method != "GET" && request.method != "HEAD" {
            let _ = write_response(&mut stream, &Response::text(405, "Method not allowed"), false, false).await;
            return;
        }
        // A body would be read as the next request on this connection, which
        // could smuggle forwarded headers past a proxy.
        if request.header("transfer-encoding").is_some() || request.header("content-length").is_some_and(|n| n != "0") {
            let _ = write_response(&mut stream, &Response::text(400, "Bad request"), false, false).await;
            return;
        }
        let client = client(&request, peer, secure, shared.config().allow_local_proxy);
        let Some(host) = client.host.filter(|host| known_host(&shared, host)) else {
            let _ = write_response(&mut stream, &Response::text(421, "Unknown host name"), false, false).await;
            return;
        };
        let (address, secure) = (client.address, client.secure);
        if request.path == "/ws" {
            match websocket_accept(&request, host) {
                Ok(accept) => {
                    let reply = format!(
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                    );
                    if stream.write_all(reply.as_bytes()).await.is_err() || stream.flush().await.is_err() {
                        return;
                    }
                    let config = WebSocketConfig::default()
                        .max_message_size(Some(MAX_MESSAGE))
                        .max_frame_size(Some(MAX_MESSAGE));
                    let ws = WebSocketStream::from_raw_socket(stream, Role::Server, Some(config)).await;
                    session::run(shared, ws, address, secure, shutdown).await;
                }
                Err(response) => {
                    let _ = write_response(&mut stream, &response, false, false).await;
                }
            }
            return;
        }
        served += 1;
        // Keep-alive connections are recycled so idle sockets can't hold the
        // connection slots that phones need.
        let keep_alive = request.keep_alive()
            && served < MAX_REQUESTS_PER_CONNECTION
            && opened.elapsed() < MAX_KEEP_ALIVE
            && open_connections(&shared) < MAX_CONNECTIONS * 3 / 4;
        let response = route(&shared, &request, secure).await;
        if write_response(&mut stream, &response, request.method == "HEAD", keep_alive).await.is_err() || !keep_alive {
            return;
        }
    }
}

/// Private name suffixes that public DNS never answers for: Bonjour, home
/// networks (RFC 8375) and ICANN's private-use `.internal`.
const LOCAL_SUFFIXES: [&str; 3] = [".local", ".home.arpa", ".internal"];

/// Whether a `Host` header names this PC the way a device on the network
/// would: an IP address, `localhost`, a single-label name from the local
/// network's DNS, or a name under [`LOCAL_SUFFIXES`]. Anything else is
/// a domain that could resolve to this PC through DNS rebinding, which
/// would make another website same-origin with the server.
pub(crate) fn local_host(host: &str) -> bool {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split_once(']').is_some_and(|(ip, after)| {
            ip.parse::<Ipv6Addr>().is_ok()
                && (after.is_empty() || after.strip_prefix(':').is_some_and(|port| port.parse::<u16>().is_ok()))
        });
    }
    let name = host_name(host);
    if name.parse::<IpAddr>().is_ok() || name == "localhost" {
        return true;
    }
    let well_formed = name.split('.').all(|label| {
        !label.is_empty() && label.len() <= 63 && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    if !well_formed {
        return false;
    }
    // Public DNS has no dotless names, so only the local network's resolver
    // can answer for one. Bare suffixes are not machine names.
    if !name.contains('.') {
        return !LOCAL_SUFFIXES.iter().any(|suffix| suffix[1..] == name);
    }
    LOCAL_SUFFIXES.iter().any(|suffix| name.ends_with(suffix) && name.len() > suffix.len())
}

/// The name in a `Host` header, lowercased, without its port or final dot.
pub(crate) fn host_name(host: &str) -> String {
    let name = host.rsplit_once(':').filter(|(_, port)| port.parse::<u16>().is_ok()).map_or(host, |(name, _)| name);
    name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase()
}

/// Whether the server answers requests for `host`: a local name, or the host
/// of the custom pairing address the person set on the PC.
fn known_host(shared: &Shared, host: &str) -> bool {
    local_host(host) || crate::host::custom_host_name(&shared.config()).is_some_and(|name| host_name(host) == name)
}

/// Who a request is really from. When the person allows it, a reverse proxy
/// on this PC (Caddy, nginx, a VPN's HTTPS proxy) connects over loopback and
/// names the phone in `X-Forwarded-*` headers. Browsers can't add those
/// headers to a WebSocket upgrade or a navigation, so a web page can't fake
/// them, but other programs on the PC could, hence the opt-in.
#[derive(Debug, PartialEq)]
pub(crate) struct Client<'a> {
    pub address: IpAddr,
    pub secure: bool,
    /// The host name the phone used, for the `Host` and `Origin` checks.
    pub host: Option<&'a str>,
}

pub(crate) fn client(request: &Request, peer: IpAddr, secure: bool, allow_proxy: bool) -> Client<'_> {
    let host = request.header("host");
    let last = |name: &'static str| request.last_header(name).and_then(|v| v.rsplit(',').next()).map(str::trim);
    // The last entry of the last header line is the one added by the proxy that connected to us.
    let forwarded = (allow_proxy && peer.is_loopback())
        .then(|| last("x-forwarded-for"))
        .flatten()
        // Some proxies add the port: `10.0.0.9:51234` or `[fd00::9]:51234`.
        .and_then(|ip| ip.parse::<IpAddr>().ok().or_else(|| ip.parse::<SocketAddr>().ok().map(|a| a.ip())));
    let Some(address) = forwarded else {
        return Client { address: peer, secure, host };
    };
    // Last entries here too: a proxy that appends would otherwise let the
    // phone pick the host used for the Host and Origin checks.
    let forwarded_host = match last("x-forwarded-host") {
        Some(h) => (!h.is_empty()).then_some(h),
        None => host,
    };
    Client {
        address: address.to_canonical(),
        secure: secure || last("x-forwarded-proto").is_some_and(|proto| proto.eq_ignore_ascii_case("https")),
        host: forwarded_host,
    }
}

/// Validate a WebSocket upgrade. Browsers always send `Origin`; requiring it
/// to match the host stops other web pages from talking to the server.
fn websocket_accept(request: &Request, host: &str) -> Result<String, Response> {
    if request.method != "GET" {
        return Err(Response::text(405, "Method not allowed"));
    }
    if !request.header_has_token("upgrade", "websocket") || !request.header_has_token("connection", "upgrade") {
        return Err(Response::text(426, "WebSocket upgrade required"));
    }
    if request.header("sec-websocket-version") != Some("13") {
        return Err(Response::text(400, "Unsupported WebSocket version").header("Sec-WebSocket-Version", "13"));
    }
    let Some(key) = request.header("sec-websocket-key") else {
        return Err(Response::text(400, "Missing WebSocket key"));
    };
    let mut origins = request.headers.iter().filter(|(k, _)| k == "origin").map(|(_, v)| v.as_str());
    if let Some(origin) = origins.next() {
        if origins.next().is_some() {
            return Err(Response::text(400, "Duplicate Origin header"));
        }
        let origin_host = origin.split_once("://").map(|(_, rest)| rest).unwrap_or(origin);
        if !origin_host.eq_ignore_ascii_case(host) {
            return Err(Response::text(403, "Cross-origin connections are not allowed"));
        }
    }
    Ok(derive_accept_key(key.as_bytes()))
}

async fn route(shared: &Arc<Shared>, request: &Request, secure: bool) -> Response {
    match request.path.as_str() {
        "/api/info" => {
            let config = shared.config();
            let body = serde_json::json!({
                "name": config.computer_name,
                "homeScreenName": config.home_screen_name(),
                "version": config.app_version,
                "protocol": crate::protocol::PROTOCOL_VERSION,
                "secure": secure,
            });
            Response::new(200, "application/json", body.to_string().into_bytes()).header("Cache-Control", "no-store")
        }
        "/api/icon" => icon(shared, request).await,
        "/manifest.webmanifest" => app_manifest(&shared.config(), request).await,
        "/winpalm.crt" => {
            let der = shared.tls.read().unwrap_or_else(|p| p.into_inner()).as_ref().map(|id| id.ca_der.clone());
            match der {
                Some(der) => Response::new(200, "application/x-x509-ca-cert", der)
                    .header("Content-Disposition", "attachment; filename=\"WinPalm.crt\"")
                    .header("Cache-Control", "no-store"),
                None => Response::text(404, "HTTPS is not available"),
            }
        }
        _ => static_file(&shared.config().web_root, request).await,
    }
}

async fn app_manifest(config: &crate::api::HostConfig, request: &Request) -> Response {
    let path = Path::new(&config.web_root).join("manifest.webmanifest");
    let Ok(file) = tokio::fs::read(&path).await else {
        return Response::text(404, "Not found");
    };
    let Ok(mut manifest) = serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&file) else {
        return Response::text(404, "Not found");
    };
    if let Some(label) = config.home_screen_name() {
        // Some launchers may use the full manifest name as the install label.
        manifest.insert("name".into(), format!("{label} · WinPalm").into());
        manifest.insert("short_name".into(), label.into());
    }
    let body = serde_json::to_vec(&manifest).expect("a JSON object can be serialized");
    let etag = format!("\"{}\"", URL_SAFE_NO_PAD.encode(Sha256::digest(&body)));
    let response = if etag_matches(request.header_values("if-none-match"), &etag) {
        Response::new(304, content_type(&path), Vec::new())
    } else {
        Response::new(200, content_type(&path), body)
    };
    response.header("ETag", etag).header("Cache-Control", "no-cache")
}

async fn icon(shared: &Arc<Shared>, request: &Request) -> Response {
    if !shared.session_key_valid(request.query("k").unwrap_or_default()) {
        return Response::text(403, "Forbidden");
    }
    let Some(id) = request.query("id").filter(|id| !id.is_empty() && id.len() <= 512) else {
        return Response::text(400, "Missing app");
    };
    let requested: u32 = request.query("size").and_then(|s| s.parse().ok()).unwrap_or(128);
    let size = [64, 128, 256, 512].into_iter().find(|s| *s >= requested).unwrap_or(512);
    let key = (id.to_string(), size);
    let cached = shared.icons.lock().unwrap_or_else(|p| p.into_inner()).get(&key).cloned();
    let png = match cached {
        Some(png) => Some(png),
        None => {
            let delegate = shared.delegate.clone();
            let id = id.to_string();
            let fetched =
                tokio::task::spawn_blocking(move || delegate.app_icon(id, size)).await.ok().flatten().map(Arc::new);
            if let Some(png) = &fetched {
                let mut icons = shared.icons.lock().unwrap_or_else(|p| p.into_inner());
                if icons.len() >= ICON_CACHE_LIMIT {
                    icons.clear();
                }
                icons.insert(key, png.clone());
            }
            fetched
        }
    };
    match png {
        Some(png) => Response::new(200, "image/png", png).header("Cache-Control", "private, max-age=86400"),
        None => Response::text(404, "No icon"),
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Map a URL path to a file under `root`, refusing anything that could
/// escape it. `None` means "serve the app shell".
pub(crate) fn resolve_static(root: &Path, url_path: &str) -> Result<Option<PathBuf>, ()> {
    let mut path = root.to_path_buf();
    let mut last = "";
    for segment in url_path.split('/').filter(|s| !s.is_empty()) {
        if segment.starts_with('.') || segment.contains('\\') || segment.contains(':') || segment.contains('\0') {
            return Err(());
        }
        path.push(segment);
        last = segment;
    }
    if last.is_empty() {
        return Ok(None);
    }
    Ok(Some(path))
}

const MISSING_CLIENT: &str = "<!doctype html><meta name=viewport content=\"width=device-width\"><title>WinPalm</title>\
<body style=\"font:16px system-ui;padding:2rem\"><h1>WinPalm</h1><p>The web client is missing from this build. \
Run <code>bun run build</code> in <code>web/</code>.</p>";

fn encoding_item(item: &str) -> (&str, bool) {
    let mut parts = item.split(';');
    let name = parts.next().unwrap_or_default().trim();
    let mut accepted = true;
    for parameter in parts {
        let Some((name, value)) = parameter.split_once('=') else { continue };
        if name.trim().eq_ignore_ascii_case("q") {
            accepted = value.trim().parse::<f32>().is_ok_and(|q| q > 0.0);
            break;
        }
    }
    (name, accepted)
}

fn accepts_gzip<'a>(values: impl Iterator<Item = &'a str>) -> bool {
    let mut gzip = None;
    let mut wildcard = None;
    for value in values {
        for item in value.split(',') {
            let (name, accepted) = encoding_item(item);
            if name.eq_ignore_ascii_case("gzip") && gzip.is_none() {
                gzip = Some(accepted);
            } else if name == "*" && wildcard.is_none() {
                wildcard = Some(accepted);
            }
        }
    }
    gzip.or(wildcard).unwrap_or(false)
}

/// `If-None-Match` uses weak comparison and may list several tags, as a
/// browser or proxy holding more than one cached copy sends.
fn etag_matches<'a>(mut values: impl Iterator<Item = &'a str>, etag: &str) -> bool {
    let Some(first) = values.next() else { return false };
    if first.trim_matches([' ', '\t']) == "*" {
        return values.next().is_none();
    }

    std::iter::once(first).chain(values).any(|value| {
        let mut quoted = false;
        value
            .split(|ch| {
                // A comma inside an opaque tag is part of the tag.
                if ch == '"' {
                    quoted = !quoted;
                }
                ch == ',' && !quoted
            })
            .any(|tag| {
                let tag = tag.trim_matches([' ', '\t']);
                tag.strip_prefix("W/").unwrap_or(tag) == etag
            })
    })
}

fn compressible(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).unwrap_or_default(),
        "html" | "js" | "mjs" | "css" | "json" | "webmanifest" | "svg" | "txt"
    )
}

async fn static_file(root: &str, request: &Request) -> Response {
    let root = Path::new(root);
    let not_found = || Response::text(404, "Not found");
    if Path::new(&request.path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("gz")) {
        return not_found();
    }
    let file = match resolve_static(root, &request.path) {
        Ok(file) => file,
        Err(()) => return not_found(),
    };
    let index = root.join("index.html");
    let (path, shell) = match file {
        Some(path) if tokio::fs::metadata(&path).await.map(|m| m.is_file()).unwrap_or(false) => (path, false),
        // Unknown extension-less paths are client-side routes.
        Some(path) if path.extension().is_none() => (index, true),
        Some(_) => return not_found(),
        None => (index, true),
    };
    let mut gzip_name = path.as_os_str().to_os_string();
    gzip_name.push(".gz");
    let gzip_path = PathBuf::from(gzip_name);
    let gzip = compressible(&path)
        && accepts_gzip(request.header_values("accept-encoding"))
        && tokio::fs::metadata(&gzip_path).await.map(|m| m.is_file()).unwrap_or(false);
    let served_path = if gzip { &gzip_path } else { &path };
    let Ok(metadata) = tokio::fs::metadata(served_path).await else {
        return if shell {
            let response = Response::new(200, "text/html; charset=utf-8", MISSING_CLIENT.as_bytes().to_vec());
            if compressible(&path) { response.header("Vary", "Accept-Encoding") } else { response }
        } else {
            not_found()
        };
    };
    let modified =
        metadata.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    let etag = format!("\"{:x}-{:x}{}\"", metadata.len(), modified, if gzip { "-gz" } else { "" });
    // The app shell can be served for a missing path under /assets/, and must
    // never be cached as if it were a hashed file.
    let hashed = !shell && request.path.starts_with("/assets/");
    let cache = if hashed { "public, max-age=31536000, immutable" } else { "no-cache" };
    let vary = compressible(&path);
    if etag_matches(request.header_values("if-none-match"), &etag) {
        let response =
            Response::new(304, content_type(&path), Vec::new()).header("ETag", etag).header("Cache-Control", cache);
        return if vary { response.header("Vary", "Accept-Encoding") } else { response };
    }
    match tokio::fs::read(served_path).await {
        Ok(body) => {
            let mut response =
                Response::new(200, content_type(&path), body).header("ETag", etag).header("Cache-Control", cache);
            if vary {
                response = response.header("Vary", "Accept-Encoding");
            }
            if gzip {
                response = response.header("Content-Encoding", "gzip");
            }
            if path.file_name().is_some_and(|n| n == "sw.js") {
                response = response.header("Service-Worker-Allowed", "/");
            }
            response
        }
        Err(_) => not_found(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_listed_and_weak_entity_tags() {
        let tag = "\"1a-2b\"";
        assert!(etag_matches(["\"1a-2b\""].into_iter(), tag));
        assert!(etag_matches(["W/\"1a-2b\""].into_iter(), tag));
        assert!(etag_matches(["\"old\", \"1a-2b\""].into_iter(), tag));
        assert!(etag_matches(["\"old\"", "\"1a-2b\""].into_iter(), tag));
        assert!(etag_matches(["*"].into_iter(), tag));
        assert!(etag_matches([r#""old,tag", W/"1a-2b""#].into_iter(), tag));
        assert!(!etag_matches([r#""old,*,tag""#].into_iter(), tag));
        assert!(!etag_matches([r#""old", *"#].into_iter(), tag));
        assert!(!etag_matches(["\"old\"", "*"].into_iter(), tag));
        assert!(!etag_matches(["W/W/\"1a-2b\""].into_iter(), tag));
        assert!(!etag_matches(["\"1a-2b-gz\""].into_iter(), tag));
        assert!(!etag_matches(std::iter::empty(), tag));
    }

    #[test]
    fn parses_accept_encoding_for_gzip() {
        let one = |value: &str| accepts_gzip([value].into_iter());
        assert!(one("gzip"));
        assert!(one("GZIP"));
        assert!(one("br, gzip;q=0.5"));
        assert!(!one("gzip;q=0"));
        assert!(!one("gzip; q=0.0"));
        assert!(one("*"));
        assert!(!one("*;q=0"));
        assert!(!one("gzip;q=0, *"));
        assert!(one("identity;q=0, *;q=0.5"));
        assert!(!one("br, *;q=0"));
        assert!(!one("identity"));
        assert!(!accepts_gzip(std::iter::empty()));
        assert!(accepts_gzip(["br", "gzip"].into_iter()));
        assert!(!accepts_gzip(["gzip;q=0", "*"].into_iter()));
    }

    #[test]
    fn parses_request_heads() {
        let request = parse_head(b"GET /api/icon?id=com.apple.Safari&size=128&k=a%2Bb HTTP/1.1\r\nHost: Mac.local:8790\r\nConnection: Upgrade, keep-alive\r\n").unwrap();
        assert_eq!(request.path, "/api/icon");
        assert_eq!(request.query("id"), Some("com.apple.Safari"));
        assert_eq!(request.query("k"), Some("a+b"));
        assert_eq!(request.header("host"), Some("Mac.local:8790"));
        assert!(request.header_has_token("connection", "upgrade"));
        assert!(request.keep_alive());
        assert!(parse_head(b"GET / SPDY/3\r\n").is_none());
        assert!(parse_head(b"GET / HTTP/1.1\r\nHost: mac.local\r\nHost: evil.example\r\n").is_none());
        assert!(
            parse_head(
                b"GET / HTTP/1.1\r\nHost: mac.local\r\nOrigin: http://mac.local\r\norigin: https://evil.example\r\n"
            )
            .is_none()
        );
        assert!(
            parse_head(b"GET / HTTP/1.1\r\nHost: mac.local\r\nContent-Length: 0\r\ncontent-length: 40\r\n").is_none()
        );
        assert_eq!(percent_decode("%41%2b"), Some("A+".into()));
        assert_eq!(percent_decode("%+1"), None, "a sign is not a hex digit");
    }

    #[test]
    fn static_paths_cannot_escape_the_root() {
        let root = Path::new("/srv/web");
        assert_eq!(resolve_static(root, "/"), Ok(None));
        assert_eq!(resolve_static(root, "/assets/app.js"), Ok(Some(PathBuf::from("/srv/web/assets/app.js"))));
        assert_eq!(resolve_static(root, "/../etc/passwd"), Err(()));
        let decoded = parse_head(b"GET /assets/..%2F..%2Fsecret HTTP/1.1\r\n").unwrap();
        assert_eq!(resolve_static(root, &decoded.path), Err(()), "decoded traversal is rejected");
        assert_eq!(resolve_static(root, "/.git/config"), Err(()));
        assert_eq!(resolve_static(root, "/C:/Windows/win.ini"), Err(()));
        assert_eq!(resolve_static(root, "/assets/file:secret"), Err(()));
        assert_eq!(resolve_static(root, "/C:relative-path"), Err(()));
    }

    #[test]
    fn websocket_upgrades_require_same_origin() {
        let base = "GET /ws HTTP/1.1\r\nHost: mac.local:8790\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
        let ok = parse_head(format!("{base}Origin: http://mac.local:8790\r\n").as_bytes()).unwrap();
        assert_eq!(websocket_accept(&ok, "mac.local:8790").unwrap(), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        let evil = parse_head(format!("{base}Origin: https://evil.example\r\n").as_bytes()).unwrap();
        assert_eq!(websocket_accept(&evil, "mac.local:8790").unwrap_err().status, 403);
        let head = parse_head(base.replacen("GET", "HEAD", 1).as_bytes()).unwrap();
        assert_eq!(websocket_accept(&head, "mac.local:8790").unwrap_err().status, 405);
        let mut duplicate_origin = parse_head(format!("{base}Origin: http://mac.local:8790\r\n").as_bytes()).unwrap();
        duplicate_origin.headers.push(("origin".into(), "https://evil.example".into()));
        assert_eq!(websocket_accept(&duplicate_origin, "mac.local:8790").unwrap_err().status, 400);
        let split_connection = parse_head(
            b"GET /ws HTTP/1.1\r\nHost: mac.local:8790\r\nUpgrade: websocket\r\nConnection: keep-alive\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nOrigin: http://mac.local:8790\r\n",
        )
        .unwrap();
        assert_eq!(websocket_accept(&split_connection, "mac.local:8790").unwrap(), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn uses_the_last_forwarded_header_lines_the_proxy_added() {
        let loopback = IpAddr::from([127, 0, 0, 1]);
        let head = "GET / HTTP/1.1\r\nHost: 127.0.0.1:8790\r\n\
            X-Forwarded-For: 203.0.113.9\r\nX-Forwarded-Proto: https\r\nX-Forwarded-Host: evil.example\r\n\
            X-Forwarded-For: 10.8.0.3\r\nX-Forwarded-Proto: http\r\nX-Forwarded-Host: pc.example.com\r\n";
        let request = parse_head(head.as_bytes()).unwrap();
        let forwarded = client(&request, loopback, false, true);
        assert_eq!(forwarded.address, IpAddr::from([10, 8, 0, 3]));
        assert!(!forwarded.secure);
        assert_eq!(forwarded.host, Some("pc.example.com"));

        let head = "GET / HTTP/1.1\r\nHost: 127.0.0.1:8790\r\nX-Forwarded-For: 10.8.0.3\r\n\
            X-Forwarded-Host: pc.example.com\r\nX-Forwarded-Host: evil.example\r\n";
        let request = parse_head(head.as_bytes()).unwrap();
        assert_eq!(client(&request, loopback, false, true).host, Some("evil.example"));
    }

    #[test]
    fn reads_every_connection_line_and_refuses_repeated_websocket_headers() {
        let base = "GET /ws HTTP/1.1\r\nHost: pc.local\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
        let split = parse_head(
            format!("{base}Connection: keep-alive\r\nConnection: Upgrade\r\nOrigin: http://pc.local\r\n").as_bytes(),
        )
        .unwrap();
        assert!(websocket_accept(&split, "pc.local").is_ok());

        let closing =
            parse_head(b"GET / HTTP/1.1\r\nHost: pc.local\r\nConnection: keep-alive\r\nConnection: close\r\n").unwrap();
        assert!(!closing.keep_alive());

        for extra in [
            "Origin: http://pc.local\r\nOrigin: http://evil.example\r\n",
            "Sec-WebSocket-Key: c2Vjb25kIGtleQ==\r\n",
            "Sec-WebSocket-Version: 8\r\n",
        ] {
            assert!(parse_head(format!("{base}Origin: http://pc.local\r\n{extra}").as_bytes()).is_none(), "{extra:?}");
        }
    }
}
