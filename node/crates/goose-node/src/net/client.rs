//! Requests the node makes to its peers (INTERFACE §2, "Requests a node makes"; net/client.py).
//!
//! One function, [`fetch`] (and [`fetch_bytes`], the same for a file, for the wallet's update check). It follows no redirect, reads no proxy from the environment (a proxy is
//! used only when the program sets one with [`set_proxy`]: the wallet's proxy setting), checks
//! certificates for `https` (rustls with the Mozilla roots), bounds the bytes it reads and the
//! time of every stage, and connects to the address it has itself resolved and checked (so that a
//! name that answers differently the second time gains nothing). Everything that goes wrong is a
//! [`PeerError`] with a short kind.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use super::json::{ListSpec, Parsed};
use super::limits::NetLimits;
use super::wire;

/// kind: connect, timeout, too_large, bad_answer, redirect, private, status, busy
#[derive(Debug, Clone)]
pub struct PeerError {
    pub kind: &'static str,
    pub detail: String,
    /// the whole request had been written when it failed (the peer may have it)
    pub sent: bool,
}

impl PeerError {
    pub fn new(kind: &'static str, detail: impl Into<String>) -> PeerError {
        PeerError { kind, detail: detail.into(), sent: false }
    }

    fn after_send(mut self) -> PeerError {
        self.sent = true;
        self
    }
}

impl std::fmt::Display for PeerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind, self.detail)
    }
}

type P<T> = Result<T, PeerError>;

fn v4_public(a: Ipv4Addr) -> bool {
    let o = a.octets();
    !(o[0] == 0
        || o[0] == 10
        || o[0] == 127
        || (o[0] == 100 && (64..128).contains(&o[1]))
        || (o[0] == 169 && o[1] == 254)
        || (o[0] == 172 && (16..32).contains(&o[1]))
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 192 && o[1] == 168)
        || (o[0] == 198 && (18..20).contains(&o[1]))
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
        || o[0] >= 224)
}

fn v6_public(a: Ipv6Addr) -> bool {
    let s = a.segments();
    // global unicast is 2000::/3; within it, documentation (2001:db8::/32) and the IETF block
    // 2001::/23 (Teredo, benchmarking, ORCHID) are not public
    (s[0] & 0xe000) == 0x2000 && !(s[0] == 0x2001 && s[1] == 0x0db8) && !(s[0] == 0x2001 && s[1] < 0x0200)
}

/// Not loopback, private, link-local, multicast, reserved or unspecified (INTERFACE §2).
pub fn is_public(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => v4_public(*a),
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(m) => v4_public(m),
            None => v6_public(*a),
        },
    }
}

pub fn is_public_str(ip: &str) -> bool {
    ip.parse::<IpAddr>().map(|a| is_public(&a)).unwrap_or(false)
}

/// A name lookup may take this long (issue 96): the system's resolver has no time limit of its own that
/// holds everywhere, and a name a stranger gave must not hold a thread of the node for minutes.
const LOOKUP_SECONDS: f64 = 10.0;
/// At most this many lookups at once; the threads of ones past their time end when the resolver gives up.
const LOOKUPS_MAX: usize = 8;
static LOOKUPS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `f` on a thread of its own, waited for at most `wait`; None when it is late or LOOKUPS_MAX are running.
pub fn within<T: Send + 'static>(wait: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    use std::sync::atomic::Ordering::SeqCst;
    if LOOKUPS.fetch_add(1, SeqCst) >= LOOKUPS_MAX {
        LOOKUPS.fetch_sub(1, SeqCst);
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("lookup".into()).spawn(move || {
        let _ = tx.send(f());
        LOOKUPS.fetch_sub(1, SeqCst);
    });
    if spawned.is_err() {
        LOOKUPS.fetch_sub(1, SeqCst);
        return None;
    }
    rx.recv_timeout(wait).ok()
}

/// How many addresses of one name are tried, one after the other, when a connect does not work.
const MAX_ADDRS: usize = 3;

/// The addresses worth a try: no repeats, only public ones when `public_only`, at most `MAX_ADDRS`.
/// The first address goes first, then the first of the other family (IPv4 or IPv6), so a broken
/// route of one family cannot use up every try; the rest follow in the order given.
fn usable_addrs(addrs: &[SocketAddr], public_only: bool) -> Vec<SocketAddr> {
    let mut all: Vec<SocketAddr> = Vec::new();
    for sa in addrs {
        if (!public_only || is_public(&sa.ip())) && !all.contains(sa) {
            all.push(*sa);
        }
    }
    if let Some(i) = all.iter().position(|a| a.is_ipv4() != all[0].is_ipv4()) {
        let other = all.remove(i);
        all.insert(1, other);
    }
    all.truncate(MAX_ADDRS);
    all
}

/// Resolve once; return the addresses to connect to (checked when `public_only`).
fn resolve(host: &str, port: u16, public_only: bool) -> P<Vec<SocketAddr>> {
    let found = match host.parse::<IpAddr>() {
        Ok(ip) => Some(Ok(vec![SocketAddr::new(ip, port)])),
        Err(_) => {
            let h = host.to_string();
            within(Duration::from_secs_f64(LOOKUP_SECONDS), move || {
                (h.as_str(), port).to_socket_addrs().map(|a| a.collect::<Vec<_>>())
            })
        }
    };
    let addrs: Vec<SocketAddr> = match found {
        Some(Ok(a)) => a,
        Some(Err(_)) => return Err(PeerError::new("connect", "the name does not resolve")),
        // as a name that does not resolve (no points): it may be this machine's own DNS that is slow
        None => return Err(PeerError::new("connect", "the name lookup took too long")),
    };
    let usable = usable_addrs(&addrs, public_only);
    if usable.is_empty() {
        return Err(PeerError::new(if addrs.is_empty() { "connect" } else { "private" }, "no usable address"));
    }
    Ok(usable)
}

/// The time one try may take: half of what is left, or all of it for the last address.
fn try_slice(left: Duration, tries_left: usize) -> Duration {
    if tries_left > 1 {
        (left / 2).max(Duration::from_millis(1))
    } else {
        left.max(Duration::from_millis(1))
    }
}

/// Connect to the first address that answers. Every address gets half of the time left, the last
/// one all of it, so the whole takes no longer than `wait` (one address gets all of `wait`).
/// On failure the error of the last try is returned.
fn connect(addrs: &[SocketAddr], wait: Duration) -> std::io::Result<(SocketAddr, TcpStream)> {
    let end = Instant::now() + wait;
    let mut last = std::io::Error::from(std::io::ErrorKind::NotFound);
    for (i, sa) in addrs.iter().enumerate() {
        let left = end.saturating_duration_since(Instant::now());
        match TcpStream::connect_timeout(sa, try_slice(left, addrs.len() - i)) {
            Ok(s) => return Ok((*sa, s)),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// A proxy that every request goes through: SOCKS5 (the proxy resolves the name, so a Tor proxy
/// sees no DNS leak) or an HTTP proxy's CONNECT.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proxy {
    Socks5 { host: String, port: u16 },
    Http { host: String, port: u16 },
}

impl Proxy {
    /// `socks5://host:port`, `socks5h://host:port` or `http://host:port`.
    pub fn parse(text: &str) -> Result<Proxy, String> {
        let bad = || format!("a proxy is socks5://host:port or http://host:port, not {text:?}");
        let (scheme, rest) = text.trim().split_once("://").ok_or_else(bad)?;
        let rest = rest.strip_suffix('/').unwrap_or(rest);
        let (host, port) = rest.rsplit_once(':').ok_or_else(bad)?;
        let host = host.trim_matches(|c| c == '[' || c == ']');
        let port: u16 = port.parse().ok().filter(|&p| p > 0).ok_or_else(bad)?;
        if host.is_empty() || host.len() > 253 || host.contains(['/', '@', ' ', '?', '#']) {
            return Err(bad());
        }
        match scheme {
            "socks5" | "socks5h" => Ok(Proxy::Socks5 { host: host.into(), port }),
            "http" => Ok(Proxy::Http { host: host.into(), port }),
            _ => Err(bad()),
        }
    }

    fn addr(&self) -> (&str, u16) {
        match self {
            Proxy::Socks5 { host, port } | Proxy::Http { host, port } => (host, *port),
        }
    }
}

static PROXY: RwLock<Option<Proxy>> = RwLock::new(None);

/// Every request from now on goes through `p` (None: straight to the peer).
pub fn set_proxy(p: Option<Proxy>) {
    *PROXY.write().unwrap() = p;
}

pub fn proxy() -> Option<Proxy> {
    PROXY.read().unwrap().clone()
}

static CLOSED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// While closed, no request leaves this machine: each one fails before a name is looked up or a connection is made.
/// Requests to this machine itself still work. The wallet closes the way out while it does not know whether the
/// person uses a proxy.
pub fn set_closed(on: bool) {
    CLOSED.store(on, std::sync::atomic::Ordering::SeqCst);
}

pub fn closed() -> bool {
    CLOSED.load(std::sync::atomic::Ordering::SeqCst)
}

fn read_exact_by(s: &mut TcpStream, buf: &mut [u8]) -> P<()> {
    s.read_exact(buf).map_err(|e| {
        if timed_out(&e) {
            PeerError::new("timeout", "the proxy")
        } else {
            PeerError::new("connect", "the proxy closed")
        }
    })
}

/// This machine itself: never sent through the proxy (a SOCKS proxy such as Tor refuses it, and the
/// Full wallet talks to its own node there).
fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// A connection to host:port made through the proxy (the proxy resolves the name).
fn via_proxy(
    px: &Proxy,
    host: &str,
    port: u16,
    public_only: bool,
    allow_proxy_host: bool,
    wait: Duration,
) -> P<TcpStream> {
    match host.parse::<IpAddr>() {
        Ok(ip) if public_only && !is_public(&ip) => {
            return Err(PeerError::new("private", "no usable address"));
        }
        // a learned peer's name could resolve, at the proxy, to a private address that is not checked
        // here: through a proxy a learned peer is an address or an onion name; an explicitly pinned
        // host (`allow_proxy_host`) resolves remotely at the proxy and keeps normal TLS name checks
        Err(_) if public_only && !allow_proxy_host && !host.to_ascii_lowercase().ends_with(".onion") => {
            return Err(PeerError::new("private", "a learned name through the proxy"));
        }
        _ => {}
    }
    let (ph, pp) = px.addr();
    let addrs = resolve(ph, pp, false).map_err(|_| PeerError::new("connect", "the proxy's name does not resolve"))?;
    let mut s = match connect(&addrs, wait) {
        Ok((_, s)) => s,
        Err(e) if timed_out(&e) => return Err(PeerError::new("timeout", "connect to the proxy")),
        Err(_) => return Err(PeerError::new("connect", "the proxy refused or is unreachable")),
    };
    let _ = s.set_read_timeout(Some(wait));
    let _ = s.set_write_timeout(Some(wait));
    let w = |s: &mut TcpStream, b: &[u8]| s.write_all(b).map_err(|_| PeerError::new("connect", "the proxy closed"));
    match px {
        Proxy::Socks5 { .. } => {
            w(&mut s, &[5, 1, 0])?; // version 5, one method: no authentication
            let mut r = [0u8; 2];
            read_exact_by(&mut s, &mut r)?;
            if r != [5, 0] {
                return Err(PeerError::new("connect", "the SOCKS proxy wants a login"));
            }
            let mut req = vec![5, 1, 0];
            match host.parse::<IpAddr>() {
                Ok(IpAddr::V4(a)) => {
                    req.push(1);
                    req.extend_from_slice(&a.octets());
                }
                Ok(IpAddr::V6(a)) => {
                    req.push(4);
                    req.extend_from_slice(&a.octets());
                }
                Err(_) => {
                    if host.len() > 255 {
                        return Err(PeerError::new("connect", "the name is too long"));
                    }
                    req.push(3);
                    req.push(host.len() as u8);
                    req.extend_from_slice(host.as_bytes());
                }
            }
            req.extend_from_slice(&port.to_be_bytes());
            w(&mut s, &req)?;
            let mut h = [0u8; 4];
            read_exact_by(&mut s, &mut h)?;
            if h[0] != 5 || h[1] != 0 {
                return Err(PeerError::new("connect", format!("the SOCKS proxy refused ({})", h[1])));
            }
            let n = match h[3] {
                1 => 4,
                4 => 16,
                3 => {
                    let mut l = [0u8; 1];
                    read_exact_by(&mut s, &mut l)?;
                    l[0] as usize
                }
                _ => return Err(PeerError::new("connect", "the SOCKS proxy's answer")),
            };
            let mut rest = vec![0u8; n + 2];
            read_exact_by(&mut s, &mut rest)?;
        }
        Proxy::Http { .. } => {
            let hp = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
            w(&mut s, format!("CONNECT {hp} HTTP/1.1\r\nHost: {hp}\r\n\r\n").as_bytes())?;
            let mut head = Vec::new();
            let mut b = [0u8; 1];
            let end = Instant::now() + wait;
            while !head.ends_with(b"\r\n\r\n") {
                if head.len() > 8192 {
                    return Err(PeerError::new("connect", "the proxy's answer is too long"));
                }
                if Instant::now() >= end {
                    return Err(PeerError::new("timeout", "the proxy's answer"));
                }
                read_exact_by(&mut s, &mut b)?;
                head.push(b[0]);
            }
            let ok = head.starts_with(b"HTTP/1.1 200") || head.starts_with(b"HTTP/1.0 200");
            if !ok {
                return Err(PeerError::new("connect", "the HTTP proxy refused"));
            }
        }
    }
    Ok(s)
}

fn tls_config() -> Arc<rustls::ClientConfig> {
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let c = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .expect("the ring provider has the default protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(c)
    })
    .clone()
}

/// A socket whose reads and writes all end at one time, `end`. TLS may read it many times for one answer (until a
/// whole record with data is there), so the time left is worked out anew before each of them.
struct Timed {
    s: TcpStream,
    end: Instant,
}

impl Timed {
    fn left(&self) -> std::io::Result<Duration> {
        let left = self.end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        Ok(left)
    }
}

impl Read for Timed {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let left = self.left()?;
        let _ = self.s.set_read_timeout(Some(left));
        self.s.read(b)
    }
}

impl Write for Timed {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let left = self.left()?;
        let _ = self.s.set_write_timeout(Some(left));
        self.s.write(b)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.s.flush()
    }
}

enum Conn {
    Plain(Timed),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, Timed>>),
}

impl Conn {
    fn timed(&mut self) -> &mut Timed {
        match self {
            Conn::Plain(s) => s,
            Conn::Tls(t) => &mut t.sock,
        }
    }
}

/// TLS over `tcp`, with the handshake done by `end`.
fn tls(cfg: Arc<rustls::ClientConfig>, host: &str, tcp: TcpStream, end: Instant) -> P<Conn> {
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| PeerError::new("connect", "TLS: the name"))?;
    let mut conn =
        rustls::ClientConnection::new(cfg, name).map_err(|_| PeerError::new("connect", "TLS: setup"))?;
    let mut sock = Timed { s: tcp, end };
    while conn.is_handshaking() {
        match conn.complete_io(&mut sock) {
            Ok(_) => {}
            Err(e) if timed_out(&e) => return Err(PeerError::new("timeout", "TLS: the handshake")),
            Err(_) => return Err(PeerError::new("connect", "TLS: the handshake failed")),
        }
    }
    Ok(Conn::Tls(Box::new(rustls::StreamOwned::new(conn, sock))))
}

impl Read for Conn {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.read(b),
            Conn::Tls(t) => t.read(b),
        }
    }
}

impl Write for Conn {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Conn::Plain(s) => s.write(b),
            Conn::Tls(t) => t.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Conn::Plain(s) => s.flush(),
            Conn::Tls(t) => t.flush(),
        }
    }
}

fn timed_out(e: &std::io::Error) -> bool {
    matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)
}

/// Bytes from a connection, each stage with its own end time and one bound on the total.
struct Reader {
    c: Conn,
    limit: usize,
    total_end: Instant,
    buf: Vec<u8>,
    read: usize,
}

impl Reader {
    fn more(&mut self, stage_end: Instant) -> P<bool> {
        let end = stage_end.min(self.total_end);
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(PeerError::new("timeout", "too slow"));
        }
        self.c.timed().end = end;
        let mut chunk = [0u8; 65536];
        let n = loop {
            match self.c.read(&mut chunk) {
                Ok(n) => break n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) if timed_out(&e) => return Err(PeerError::new("timeout", "too slow")),
                // a TLS peer that closes without close_notify: the end of the answer as for plain TCP
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break 0,
                Err(_) => return Err(PeerError::new("connect", "read failed")),
            }
        };
        if n == 0 {
            return Ok(false);
        }
        self.read += n;
        if self.read > self.limit {
            return Err(PeerError::new("too_large", "the answer is larger than its bound"));
        }
        self.buf.extend_from_slice(&chunk[..n]);
        Ok(true)
    }
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// One request, one answer. `obj` is the JSON body of a POST (or None). Returns (HTTP status, the
/// answer as an object, the address connected to, None through a proxy). `max_bytes` bounds everything read, headers included.
#[allow(clippy::too_many_arguments)]
pub fn fetch(
    scheme: &str,
    host: &str,
    port: u16,
    method: &str,
    target: &str,
    obj: Option<&Value>,
    max_bytes: usize,
    public_only: bool,
    lim: &NetLimits,
) -> P<(u16, Map<String, Value>, Option<IpAddr>)> {
    let (status, p, sa) = fetch_lists(scheme, host, port, method, target, obj, max_bytes, public_only, lim, &[])?;
    Ok((status, p.obj, sa))
}

/// A POST of a JSON object whose answer only matters by its HTTP status (a Discord webhook answers 204
/// with no body, which [`fetch`] refuses). Same proxy, TLS and bounds as [`fetch`]; the body of the
/// answer is read within a small bound and dropped.
pub fn post_json_status(scheme: &str, host: &str, port: u16, target: &str, obj: &Value, lim: &NetLimits) -> P<u16> {
    let out = exchange(scheme, host, port, "POST", target, Some(obj), "*/*", 65536, 65536, true, false, false, lim, None)?;
    Ok(out.status)
}

/// [`fetch`] for an answer with lists of hex texts (headers, blocks, ids), which are read straight
/// into bytes as the answer is parsed.
#[allow(clippy::too_many_arguments)]
pub fn fetch_lists(
    scheme: &str,
    host: &str,
    port: u16,
    method: &str,
    target: &str,
    obj: Option<&Value>,
    max_bytes: usize,
    public_only: bool,
    lim: &NetLimits,
    lists: &[ListSpec],
) -> P<(u16, Parsed, Option<IpAddr>)> {
    let out =
        exchange(scheme, host, port, method, target, obj, "application/json", max_bytes, 65536, public_only, false, false, lim, None)?;
    let obj = if out.body.is_empty() {
        return Err(PeerError::new("bad_answer", "not a JSON object").after_send());
    } else {
        wire::parse_object_lists(&out.body, 4, lists).map_err(|_| PeerError::new("bad_answer", "not a JSON object").after_send())?
    };
    Ok((out.status, obj, out.addr))
}

/// A GET for a file (the wallet's update check: the release log, a manifest, the program), through the
/// same proxy, TLS and bounds as [`fetch`]. Returns (HTTP status, the body, the `Location` of a
/// redirect). Unlike [`fetch`] a redirect is handed back, not refused: the caller decides whether to
/// follow it (release downloads redirect to GitHub's file host).
pub fn fetch_bytes(
    scheme: &str,
    host: &str,
    port: u16,
    target: &str,
    max_bytes: usize,
    lim: &NetLimits,
) -> P<(u16, Vec<u8>, Option<String>)> {
    let out = exchange(scheme, host, port, "GET", target, None, "*/*", max_bytes, 65536, false, false, true, lim, None)?;
    Ok((out.status, out.body, out.location))
}

/// A page of a web site (the wallet's Kessler@Home sign-in and team join): a GET, or a POST of a URL-encoded
/// `form`, with the given extra request headers (name and value must have no line break). Same proxy, TLS and
/// bounds as [`fetch`]; a redirect is handed back, not followed. Returns (HTTP status, the body, the `Location`).
#[allow(clippy::too_many_arguments)]
pub fn fetch_page(
    scheme: &str,
    host: &str,
    port: u16,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    form: Option<&[u8]>,
    max_bytes: usize,
    lim: &NetLimits,
) -> P<(u16, Vec<u8>, Option<String>)> {
    if !matches!(method, "GET" | "POST")
        || (method == "GET") == form.is_some()
        || !valid_target(target)
        || !valid_headers(headers)
    {
        return Err(PeerError::new("bad_request", "not a request this client makes"));
    }
    let extra = Extra { headers, form };
    let out = exchange(
        scheme,
        host,
        port,
        method,
        target,
        None,
        "text/html, */*",
        max_bytes,
        65536,
        false,
        false,
        true,
        lim,
        Some(&extra),
    )?;
    Ok((out.status, out.body, out.location))
}

/// Bounded HTTP reply for a JSON session request (such as the wallet's faucet client).
#[derive(Debug, Clone)]
pub struct JsonReply {
    pub status: u16,
    pub body: Vec<u8>,
    pub content_type: Option<String>,
    pub set_cookies: Vec<String>,
}

/// A JSON GET or POST with bounded request/response sizes, explicit headers (such as `Cookie` and
/// `Origin`), no redirects, and preserved `Set-Cookie` lines. Uses the same TLS, proxy and timeouts
/// as [`fetch`].
#[allow(clippy::too_many_arguments)]
pub fn fetch_json_session(
    scheme: &str,
    host: &str,
    port: u16,
    method: &str,
    target: &str,
    obj: Option<&Value>,
    headers: &[(&str, &str)],
    max_bytes: usize,
    head_cap: usize,
    public_only: bool,
    allow_proxy_host: bool,
    lim: &NetLimits,
) -> P<JsonReply> {
    if !matches!(method, "GET" | "POST")
        || (method == "GET" && obj.is_some())
        || !valid_target(target)
        || !valid_headers(headers)
        || max_bytes == 0
        || head_cap == 0
    {
        return Err(PeerError::new("bad_request", "not a request this client makes"));
    }
    let extra = Extra { headers, form: None };
    let out = exchange(
        scheme,
        host,
        port,
        method,
        target,
        obj,
        "application/json",
        max_bytes,
        head_cap,
        public_only,
        allow_proxy_host,
        false,
        lim,
        Some(&extra),
    )?;
    Ok(JsonReply {
        status: out.status,
        body: out.body,
        content_type: out.content_type,
        set_cookies: out.set_cookies,
    })
}

fn valid_target(target: &str) -> bool {
    !target.is_empty() && target.starts_with('/') && !target.bytes().any(|b| b <= b' ' || b == 0x7f)
}

fn valid_headers(headers: &[(&str, &str)]) -> bool {
    !headers.iter().any(|(n, v)| {
        n.is_empty()
            || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || v.bytes().any(|b| b < b' ' || b == 0x7f)
    })
}

/// Extra request headers and a form body for [`fetch_page`] and [`fetch_json_session`].
struct Extra<'a> {
    headers: &'a [(&'a str, &'a str)],
    form: Option<&'a [u8]>,
}

struct RawReply {
    status: u16,
    body: Vec<u8>,
    addr: Option<IpAddr>,
    location: Option<String>,
    content_type: Option<String>,
    set_cookies: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
fn exchange(
    scheme: &str,
    host: &str,
    port: u16,
    method: &str,
    target: &str,
    obj: Option<&Value>,
    accept: &str,
    max_bytes: usize,
    head_cap: usize,
    public_only: bool,
    allow_proxy_host: bool,
    redirects: bool,
    lim: &NetLimits,
    extra: Option<&Extra>,
) -> P<RawReply> {
    let t0 = Instant::now();
    let total_end = t0 + Duration::from_secs_f64(lim.client_total_seconds);
    let wait = Duration::from_secs_f64(lim.client_head_seconds);
    if closed() && !is_loopback_host(host) {
        return Err(PeerError::new("connect", "the wallet is offline until its settings are checked"));
    }
    let (sa, tcp) = match proxy().filter(|_| !is_loopback_host(host)) {
        // through the proxy: the name is not resolved here (the peer's address is then unknown)
        Some(px) => (None, via_proxy(&px, host, port, public_only, allow_proxy_host, wait)?),
        None => {
            let addrs = resolve(host, port, public_only)?;
            match connect(&addrs, wait) {
                Ok((sa, s)) => (Some(sa), s),
                Err(e) if timed_out(&e) => return Err(PeerError::new("timeout", "connect")),
                Err(_) => return Err(PeerError::new("connect", "refused or unreachable")),
            }
        }
    };
    let _ = tcp.set_nodelay(true);
    let mut c = if scheme == "https" {
        // the handshake has the request's whole deadline
        tls(tls_config(), host, tcp, total_end)?
    } else {
        Conn::Plain(Timed { s: tcp, end: total_end })
    };
    let body = match (obj, extra.and_then(|e| e.form)) {
        (Some(v), _) => serde_json::to_vec(v).unwrap_or_default(),
        (None, Some(f)) => f.to_vec(),
        (None, None) => Vec::new(),
    };
    let mut hostline = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    if !((scheme == "http" && port == 80) || (scheme == "https" && port == 443)) {
        hostline.push_str(&format!(":{port}"));
    }
    let mut req = format!(
        "{method} {target} HTTP/1.1\r\nHost: {hostline}\r\nAccept: {accept}\r\nConnection: close\r\nUser-Agent: goosenode"
    );
    if let Some(e) = extra {
        for (n, v) in e.headers {
            req.push_str(&format!("\r\n{n}: {v}"));
        }
    }
    if method == "POST" {
        let kind = if extra.is_some_and(|e| e.form.is_some()) { "application/x-www-form-urlencoded" } else { "application/json" };
        req.push_str(&format!("\r\nContent-Type: {kind}\r\nContent-Length: {}", body.len()));
    }
    req.push_str("\r\n\r\n");
    let mut data = req.into_bytes();
    data.extend_from_slice(&body);
    let send_left = Duration::from_secs_f64(lim.client_body_seconds)
        .min(total_end.saturating_duration_since(Instant::now()))
        .max(Duration::from_millis(100));
    c.timed().end = Instant::now() + send_left;
    if let Err(e) = c.write_all(&data).and_then(|_| c.flush()) {
        let _ = c.timed().s.shutdown(Shutdown::Both);
        if timed_out(&e) {
            return Err(PeerError::new("timeout", "send"));
        }
        if scheme == "https" {
            return Err(PeerError::new("connect", "TLS: the handshake or the send failed"));
        }
        return Err(PeerError::new("connect", "send failed"));
    }
    let mut r = Reader { c, limit: max_bytes + head_cap, total_end, buf: Vec::new(), read: 0 };
    let out = read_answer(&mut r, head_cap, max_bytes, redirects, lim).map_err(PeerError::after_send);
    let _ = r.c.timed().s.shutdown(Shutdown::Both);
    let (status, body, location, content_type, set_cookies) = out?;
    Ok(RawReply { status, body, addr: sa.map(|a| a.ip()), location, content_type, set_cookies })
}

#[allow(clippy::type_complexity)]
fn read_answer(
    r: &mut Reader,
    head_cap: usize,
    max_bytes: usize,
    redirects: bool,
    lim: &NetLimits,
) -> P<(u16, Vec<u8>, Option<String>, Option<String>, Vec<String>)> {
    let head_end = Instant::now() + Duration::from_secs_f64(lim.client_head_seconds);
    let mut seen = 0;
    let i = loop {
        if let Some(i) = wire::find_new(&r.buf, b"\r\n\r\n", seen) {
            if i + 4 > head_cap {
                return Err(PeerError::new("bad_answer", "headers too long"));
            }
            break i;
        }
        seen = r.buf.len();
        if r.buf.len() > head_cap {
            return Err(PeerError::new("bad_answer", "headers too long"));
        }
        if !r.more(head_end)? {
            return Err(PeerError::new("bad_answer", "closed before the headers ended"));
        }
    };
    let (status, headers, set_cookies) = parse_head(&r.buf[..i])?;
    r.buf.drain(..i + 4);
    let content_type = header(&headers, b"content-type")
        .and_then(|v| std::str::from_utf8(v).ok())
        .map(str::to_string);
    if (300..400).contains(&status) {
        let location = header(&headers, b"location").and_then(|v| std::str::from_utf8(v).ok()).map(str::to_string);
        return match location {
            Some(l) if redirects => Ok((status, Vec::new(), Some(l), content_type, set_cookies)),
            _ => Err(PeerError::new("redirect", format!("status {status}"))),
        };
    }
    if !(200..600).contains(&status) || status == 204 {
        return Err(PeerError::new("bad_answer", format!("status {status}")));
    }
    let body_end = Instant::now() + Duration::from_secs_f64(lim.client_body_seconds);
    let raw = read_body(r, &headers, max_bytes, body_end)?;
    Ok((status, raw, None, content_type, set_cookies))
}

#[allow(clippy::type_complexity)]
fn parse_head(raw: &[u8]) -> P<(u16, Vec<(Vec<u8>, Vec<u8>)>, Vec<String>)> {
    let lines: Vec<&[u8]> = raw.split(|&c| c == b'\n').map(|l| l.strip_suffix(b"\r").unwrap_or(l)).collect();
    if lines.len() > 100 {
        return Err(PeerError::new("bad_answer", "too many headers"));
    }
    let first: Vec<&[u8]> = lines[0].splitn(3, |&c| c == b' ').collect();
    if first.len() < 2
        || !(first[0] == b"HTTP/1.1" || first[0] == b"HTTP/1.0")
        || first[1].len() != 3
        || !first[1].iter().all(u8::is_ascii_digit)
    {
        return Err(PeerError::new("bad_answer", "status line"));
    }
    let status: u16 = std::str::from_utf8(first[1]).unwrap().parse().unwrap();
    let mut headers: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut set_cookies: Vec<String> = Vec::new();
    for ln in &lines[1..] {
        let Some(c) = ln.iter().position(|&x| x == b':') else {
            return Err(PeerError::new("bad_answer", "header line"));
        };
        if ln.len() > 8192 {
            return Err(PeerError::new("bad_answer", "header line"));
        }
        let n = ln[..c].trim_ascii().to_ascii_lowercase();
        let v = ln[c + 1..].trim_ascii().to_vec();
        if (n == b"content-length" || n == b"transfer-encoding") && headers.iter().any(|(k, _)| *k == n) {
            return Err(PeerError::new("bad_answer", "header twice"));
        }
        if n == b"set-cookie" {
            if let Ok(s) = std::str::from_utf8(&v) {
                set_cookies.push(s.to_string());
            }
            continue;
        }
        headers.retain(|(k, _)| *k != n);
        headers.push((n, v));
    }
    Ok((status, headers, set_cookies))
}

fn header<'a>(h: &'a [(Vec<u8>, Vec<u8>)], name: &[u8]) -> Option<&'a [u8]> {
    h.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_slice())
}

fn read_body(r: &mut Reader, headers: &[(Vec<u8>, Vec<u8>)], max_bytes: usize, end: Instant) -> P<Vec<u8>> {
    let te = header(headers, b"transfer-encoding");
    let cl = header(headers, b"content-length");
    if let Some(te) = te {
        if !te.eq_ignore_ascii_case(b"chunked") || cl.is_some() {
            return Err(PeerError::new("bad_answer", "transfer coding"));
        }
        return read_chunked(r, max_bytes, end);
    }
    if let Some(cl) = cl {
        if cl.is_empty() || cl.len() > 10 || !cl.iter().all(u8::is_ascii_digit) {
            return Err(PeerError::new("bad_answer", "Content-Length"));
        }
        let n: usize = std::str::from_utf8(cl).unwrap().parse().unwrap();
        if n > max_bytes {
            return Err(PeerError::new("too_large", "Content-Length above the bound"));
        }
        while r.buf.len() < n {
            if !r.more(end)? {
                return Err(PeerError::new("bad_answer", "closed before the body ended"));
            }
        }
        return Ok(r.buf[..n].to_vec());
    }
    loop {
        if r.buf.len() > max_bytes {
            return Err(PeerError::new("too_large", "the answer is larger than its bound"));
        }
        if !r.more(end)? {
            return Ok(std::mem::take(&mut r.buf));
        }
    }
}

fn read_chunked(r: &mut Reader, max_bytes: usize, end: Instant) -> P<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let i = loop {
            if let Some(i) = find(&r.buf, b"\r\n") {
                break i;
            }
            if r.buf.len() > 64 || !r.more(end)? {
                return Err(PeerError::new("bad_answer", "chunk size"));
            }
        };
        let line = r.buf[..i].to_vec();
        r.buf.drain(..i + 2);
        let text = line.split(|&c| c == b';').next().unwrap_or(b"").trim_ascii();
        let size = if !text.is_empty() && text.len() <= 8 {
            std::str::from_utf8(text).ok().and_then(|t| usize::from_str_radix(t, 16).ok())
        } else {
            None
        };
        let Some(size) = size else {
            return Err(PeerError::new("bad_answer", "chunk size"));
        };
        if size == 0 {
            return Ok(out);
        }
        if out.len() + size > max_bytes {
            return Err(PeerError::new("too_large", "the answer is larger than its bound"));
        }
        while r.buf.len() < size + 2 {
            if !r.more(end)? {
                return Err(PeerError::new("bad_answer", "closed inside a chunk"));
            }
        }
        out.extend_from_slice(&r.buf[..size]);
        r.buf.drain(..size + 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_addresses() {
        for a in ["127.0.0.1", "10.1.2.3", "192.168.0.1", "172.16.5.5", "169.254.1.1", "0.0.0.0", "::1", "fe80::1", "fd00::1", "::ffff:10.0.0.1", "224.0.0.1", "100.64.0.1"] {
            assert!(!is_public_str(a), "{a}");
        }
        for a in ["8.8.8.8", "1.1.1.1", "2606:4700::1111", "::ffff:8.8.8.8"] {
            assert!(is_public_str(a), "{a}");
        }
    }

    fn sa(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn connect_tries_the_next_address_when_the_first_refuses() {
        let live = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let live_addr = live.local_addr().unwrap();
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead); // nobody listens there now: the connect is refused
        let tries = usable_addrs(&[dead_addr, live_addr], false);
        let (got, _s) = connect(&tries, Duration::from_secs(5)).expect("the live address answers");
        assert_eq!(got, live_addr);
    }

    #[test]
    fn connect_with_only_dead_addresses_fails() {
        let dead = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_addr = dead.local_addr().unwrap();
        drop(dead);
        assert!(connect(&[dead_addr], Duration::from_secs(5)).is_err());
        assert!(connect(&[], Duration::from_secs(5)).is_err());
    }

    #[test]
    fn usable_addrs_keeps_only_public_ones_of_a_mixed_list() {
        let list = [sa("127.0.0.1:80"), sa("8.8.8.8:80"), sa("[::1]:80"), sa("10.0.0.1:80"), sa("1.1.1.1:80")];
        assert_eq!(usable_addrs(&list, true), vec![sa("8.8.8.8:80"), sa("1.1.1.1:80")]);
        assert_eq!(usable_addrs(&list, false).len(), MAX_ADDRS);
    }

    #[test]
    fn usable_addrs_all_private_gives_none_and_resolve_says_private() {
        assert!(usable_addrs(&[sa("127.0.0.1:80"), sa("[fe80::1]:80")], true).is_empty());
        let e = resolve("10.1.2.3", 80, true).unwrap_err();
        assert_eq!(e.kind, "private");
        assert_eq!(resolve("10.1.2.3", 80, false).unwrap(), vec![sa("10.1.2.3:80")]);
    }

    #[test]
    fn usable_addrs_has_no_repeats_and_at_most_three() {
        let list = [sa("8.8.8.8:80"), sa("8.8.8.8:80"), sa("1.1.1.1:80"), sa("9.9.9.9:80"), sa("4.4.4.4:80")];
        assert_eq!(usable_addrs(&list, true), vec![sa("8.8.8.8:80"), sa("1.1.1.1:80"), sa("9.9.9.9:80")]);
    }

    #[test]
    fn tries_never_use_more_than_the_budget_and_one_address_gets_all_of_it() {
        let budget = Duration::from_secs(5);
        assert_eq!(try_slice(budget, 1), budget);
        // every try runs into its full slice: the total must stay within the budget
        let mut left = budget;
        let mut used = Duration::ZERO;
        for n in (1..=MAX_ADDRS).rev() {
            let s = try_slice(left, n);
            assert!(s <= left);
            used += s;
            left -= s;
        }
        assert!(used <= budget);
        assert_eq!(used, budget); // the last one took what was left
        assert_eq!(try_slice(budget, MAX_ADDRS), budget / 2);
    }

    #[test]
    fn usable_addrs_gives_the_other_family_a_try() {
        // a name with four IPv6 then four IPv4 addresses (as raw.githubusercontent.com gave here)
        let list = [
            sa("[2606:50c0:8000::154]:443"),
            sa("[2606:50c0:8001::154]:443"),
            sa("[2606:50c0:8002::154]:443"),
            sa("[2606:50c0:8003::154]:443"),
            sa("185.199.108.133:443"),
            sa("185.199.109.133:443"),
            sa("185.199.110.133:443"),
            sa("185.199.111.133:443"),
        ];
        let got = usable_addrs(&list, true);
        assert_eq!(got, vec![sa("[2606:50c0:8000::154]:443"), sa("185.199.108.133:443"), sa("[2606:50c0:8001::154]:443")]);
        // one family only: the order given
        assert_eq!(usable_addrs(&list[4..], true), vec![sa("185.199.108.133:443"), sa("185.199.109.133:443"), sa("185.199.110.133:443")]);
        // private ones are dropped first: the other family counted is a public one
        let mixed = [sa("[2606:50c0:8000::154]:443"), sa("10.0.0.1:443"), sa("185.199.108.133:443")];
        assert_eq!(usable_addrs(&mixed, true), vec![sa("[2606:50c0:8000::154]:443"), sa("185.199.108.133:443")]);
    }

    #[test]
    fn fetch_bytes_reaches_a_listener_on_one_family_only() {
        // where `localhost` gives ::1 first, only the try of the next address reaches this 127.0.0.1 listener
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").unwrap();
        });
        let (status, body, _) =
            fetch_bytes("http", "localhost", port, "/", 4096, &NetLimits::default()).expect("the next address answers");
        assert_eq!((status, body.as_slice()), (200, &b"ok"[..]));
        t.join().unwrap();
    }

    #[test]
    fn an_answer_that_comes_byte_by_byte_is_read() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let _ = s.set_nodelay(true);
            let _ = s.read(&mut [0u8; 1024]);
            for b in b"HTTP/1.1 200 OK\r\nX-Pad: a\r\nContent-Length: 2\r\n\r\nok" {
                s.write_all(&[*b]).unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
        });
        let (status, body, _) = fetch_bytes("http", "127.0.0.1", port, "/", 4096, &NetLimits::default()).unwrap();
        assert_eq!((status, body.as_slice()), (200, &b"ok"[..]));
        t.join().unwrap();
    }

    #[test]
    fn via_proxy_tries_the_next_address_of_the_proxy_name() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
        });
        let px = Proxy::Http { host: "localhost".into(), port };
        via_proxy(&px, "8.8.8.8", 80, true, false, Duration::from_secs(5))
            .expect("the proxy answers on its next address");
        t.join().unwrap();
    }
}

/// An https server that is slow on purpose, against the bounds on the time of a request.
#[cfg(test)]
mod slow_tls_tests {
    use super::*;
    use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
    use std::net::TcpListener;

    /// Takes any certificate: these tests are about time, not about who answers.
    #[derive(Debug)]
    struct AnyServer;

    impl rustls::client::danger::ServerCertVerifier for AnyServer {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            vec![rustls::SignatureScheme::ED25519]
        }
    }

    /// One key made for the test, with a certificate that nobody reads.
    #[derive(Debug)]
    struct OneKey(Arc<rustls::sign::CertifiedKey>);

    impl rustls::server::ResolvesServerCert for OneKey {
        fn resolve(&self, _: rustls::server::ClientHello<'_>) -> Option<Arc<rustls::sign::CertifiedKey>> {
            Some(self.0.clone())
        }
    }

    fn client_config() -> Arc<rustls::ClientConfig> {
        let c = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyServer))
            .with_no_client_auth();
        Arc::new(c)
    }

    fn server_config(tickets: usize) -> Arc<rustls::ServerConfig> {
        let made = ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        let key = rustls::crypto::ring::sign::any_eddsa_type(&PrivatePkcs8KeyDer::from(made.as_ref())).unwrap();
        let certified = rustls::sign::CertifiedKey::new(vec![CertificateDer::from(vec![0u8; 32])], key);
        let mut c = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(OneKey(Arc::new(certified))));
        c.send_tls13_tickets = tickets;
        c.max_fragment_size = Some(512); // many tickets are then many records
        Arc::new(c)
    }

    /// Head, body and total, in seconds.
    fn limits(head: f64, body: f64, total: f64) -> NetLimits {
        NetLimits { client_head_seconds: head, client_body_seconds: body, client_total_seconds: total, ..NetLimits::default() }
    }

    /// The server's side of one connection up to the end of the handshake. Nothing after it is sent yet.
    fn shake(s: &mut TcpStream, tickets: usize) -> rustls::ServerConnection {
        let mut c = rustls::ServerConnection::new(server_config(tickets)).unwrap();
        while c.is_handshaking() {
            while c.is_handshaking() && c.wants_write() {
                c.write_tls(s).unwrap();
            }
            if c.is_handshaking() {
                assert!(c.read_tls(s).unwrap() > 0);
                c.process_new_packets().unwrap();
            }
        }
        c
    }

    fn records(c: &mut rustls::ServerConnection) -> Vec<Vec<u8>> {
        let mut raw = Vec::new();
        while c.wants_write() {
            c.write_tls(&mut raw).unwrap();
        }
        let mut out = Vec::new();
        while !raw.is_empty() {
            let n = 5 + u16::from_be_bytes([raw[3], raw[4]]) as usize;
            out.push(raw.drain(..n).collect());
        }
        out
    }

    /// The request to a server that does the handshake and then runs `answer`: what came of it, and after how long.
    fn ask(
        tickets: usize,
        lim: &NetLimits,
        answer: impl FnOnce(&mut TcpStream, rustls::ServerConnection) + Send + 'static,
    ) -> (P<(u16, Vec<u8>, Option<String>)>, Duration) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let _ = s.set_nodelay(true);
            let c = shake(&mut s, tickets);
            answer(&mut s, c);
            // the request is still unread: closing now could reset the connection before the answer is read
            let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
            while matches!(s.read(&mut [0u8; 1024]), Ok(n) if n > 0) {}
        });
        let t0 = Instant::now();
        let end = t0 + Duration::from_secs_f64(lim.client_total_seconds);
        let tcp = TcpStream::connect(addr).unwrap();
        let mut c = tls(client_config(), "localhost", tcp, end).unwrap();
        c.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        let mut r = Reader { c, limit: 1 << 20, total_end: end, buf: Vec::new(), read: 0 };
        let out = read_answer(&mut r, 65536, 1 << 20, false, lim).map(|(s, b, l, _, _)| (s, b, l));
        let took = t0.elapsed();
        drop(r);
        t.join().unwrap();
        (out, took)
    }

    /// Each piece, one every 100 ms, for 8 seconds or until the client has gone.
    fn drip<'a>(s: &mut TcpStream, pieces: impl Iterator<Item = &'a [u8]>) {
        for p in pieces.take(80) {
            if s.write_all(p).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn assert_cut<T: std::fmt::Debug>(out: P<T>, took: Duration) {
        assert!(took < Duration::from_secs(4), "back only after {took:?}");
        assert_eq!(out.expect_err("no whole answer came").kind, "timeout");
    }

    #[test]
    fn a_quick_https_answer_is_read() {
        let (out, _) = ask(2, &NetLimits::default(), |s, mut c| {
            c.writer().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok").unwrap();
            for r in records(&mut c) {
                s.write_all(&r).unwrap();
            }
        });
        assert_eq!(out.unwrap(), (200, b"ok".to_vec(), None));
    }

    #[test]
    fn a_record_that_comes_byte_by_byte_ends_at_the_bound_of_its_stage() {
        // in the head
        let (out, took) = ask(0, &limits(1.0, 20.0, 30.0), |s, mut c| {
            c.writer().write_all(&[b'x'; 400]).unwrap();
            let all = records(&mut c).concat();
            drip(s, all.chunks(1));
        });
        assert_cut(out, took);
        // in the body, after a head in good time; here the total ends first
        let (out, took) = ask(0, &limits(20.0, 20.0, 1.0), |s, mut c| {
            c.writer().write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 400\r\n\r\n").unwrap();
            for r in records(&mut c) {
                s.write_all(&r).unwrap();
            }
            c.writer().write_all(&[b'x'; 400]).unwrap();
            let all = records(&mut c).concat();
            drip(s, all.chunks(1));
        });
        assert_cut(out, took);
    }

    #[test]
    fn records_without_data_end_at_the_bound_too() {
        let (out, took) = ask(400, &limits(1.0, 20.0, 30.0), |s, mut c| {
            let all = records(&mut c);
            assert!(all.len() >= 40, "{} records", all.len());
            drip(s, all.iter().map(|r| r.as_slice()));
        });
        assert_cut(out, took);
    }

    #[test]
    fn a_handshake_that_comes_byte_by_byte_ends_at_the_bound_of_the_request() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let _ = s.set_nodelay(true);
            let mut c = rustls::ServerConnection::new(server_config(0)).unwrap();
            while !c.wants_write() {
                assert!(c.read_tls(&mut s).unwrap() > 0);
                c.process_new_packets().unwrap();
            }
            let all = records(&mut c).concat();
            drip(&mut s, all.chunks(1));
        });
        let t0 = Instant::now();
        let out = fetch_bytes("https", "127.0.0.1", port, "/", 4096, &limits(20.0, 20.0, 1.0));
        let took = t0.elapsed();
        assert_cut(out, took);
        t.join().unwrap();
    }

    #[test]
    fn json_session_preserves_multiple_set_cookies_and_rejects_redirects() {
        use std::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming().take(3) {
                let Ok(mut s) = s else { continue };
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let target = req.split_whitespace().nth(1).unwrap_or("/");
                let resp = if target == "/redirect" {
                    "HTTP/1.1 302 Found\r\nLocation: https://example.com/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else if target == "/big" {
                    let b = "x".repeat(256);
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len())
                } else {
                    let body = if req.contains("Cookie: gf_id=abc.123") && req.contains("Origin: http://127.0.0.1") {
                        r#"{"seen":true}"#
                    } else {
                        r#"{"seen":false}"#
                    };
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nSet-Cookie: first=1; Path=/\r\nSet-Cookie: gf_id=abc.123; Path=/; HttpOnly\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let lim = NetLimits::default();
        let origin = format!("http://127.0.0.1:{port}");
        let body = serde_json::json!({"ok": true});
        let r = fetch_json_session(
            "http",
            "127.0.0.1",
            port,
            "POST",
            "/api/test",
            Some(&body),
            &[("Origin", origin.as_str()), ("Cookie", "gf_id=abc.123")],
            4096,
            4096,
            false,
            false,
            &lim,
        )
        .unwrap();
        assert_eq!(r.status, 200);
        assert_eq!(r.body, br#"{"seen":true}"#);
        assert_eq!(r.set_cookies.len(), 2);
        assert!(r.content_type.as_deref().unwrap_or("").starts_with("application/json"));

        let err = fetch_json_session("http", "127.0.0.1", port, "GET", "/redirect", None, &[], 4096, 4096, false, false, &lim).unwrap_err();
        assert_eq!(err.kind, "redirect");

        let err = fetch_json_session("http", "127.0.0.1", port, "GET", "/big", None, &[], 64, 4096, false, false, &lim).unwrap_err();
        assert_eq!(err.kind, "too_large");
    }

    #[test]
    fn json_session_rejects_oversized_headers_delivered_in_single_read() {
        use std::net::TcpListener;
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = l.accept() {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let big_hdr = "a".repeat(600);
                let body = r#"{"ok":true}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-Pad: {big_hdr}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        let lim = NetLimits::default();
        let err = fetch_json_session("http", "127.0.0.1", port, "GET", "/bighead", None, &[], 4096, 512, false, false, &lim).unwrap_err();
        assert_eq!(err.kind, "bad_answer");
        assert!(err.detail.contains("headers too long"), "{}", err.detail);
    }
}
