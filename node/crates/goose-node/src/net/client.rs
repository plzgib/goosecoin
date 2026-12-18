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

/// Maximum resolved addresses tried per connect attempt (bounded so large DNS sets cannot stall a call).
const MAX_CONNECT_ADDRS: usize = 8;

/// Resolve once; return up to `MAX_CONNECT_ADDRS` usable addresses in resolver order (checked when `public_only`).
fn resolve_all(host: &str, port: u16, public_only: bool) -> P<Vec<SocketAddr>> {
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
    let mut usable = Vec::new();
    for sa in &addrs {
        if public_only && !is_public(&sa.ip()) {
            continue;
        }
        if !usable.contains(sa) {
            usable.push(*sa);
            if usable.len() >= MAX_CONNECT_ADDRS {
                break;
            }
        }
    }
    if usable.is_empty() {
        return Err(PeerError::new(
            if addrs.is_empty() { "connect" } else { "private" },
            "no usable address",
        ));
    }
    Ok(usable)
}

/// Tries each resolved address in order within one shared `budget`, so dual-stack hosts (such as
/// `localhost` resolving `[::1, 127.0.0.1]` or public `AAAA`+`A` peers on an IPv4-only link) fall
/// back cleanly when the first address refuses or times out.
fn connect_any(
    addrs: &[SocketAddr],
    budget: Duration,
    timeout_detail: &'static str,
    refused_detail: &'static str,
) -> P<(SocketAddr, TcpStream)> {
    let deadline = Instant::now() + budget;
    let mut last_timeout = false;
    for (idx, &sa) in addrs.iter().enumerate() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(PeerError::new("timeout", timeout_detail));
        }
        let remaining = (addrs.len() - idx) as u32;
        let slice = if remaining > 1 {
            (left / remaining).max(Duration::from_millis(1)).min(left)
        } else {
            left
        };
        match TcpStream::connect_timeout(&sa, slice) {
            Ok(s) => return Ok((sa, s)),
            Err(e) => last_timeout = timed_out(&e),
        }
    }
    if last_timeout {
        Err(PeerError::new("timeout", timeout_detail))
    } else {
        Err(PeerError::new("connect", refused_detail))
    }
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
fn via_proxy(px: &Proxy, host: &str, port: u16, public_only: bool, wait: Duration) -> P<TcpStream> {
    match host.parse::<IpAddr>() {
        Ok(ip) if public_only && !is_public(&ip) => {
            return Err(PeerError::new("private", "no usable address"));
        }
        // a learned peer's name could resolve, at the proxy, to a private address that is not checked
        // here: through a proxy a learned peer is an address or an onion name
        Err(_) if public_only && !host.to_ascii_lowercase().ends_with(".onion") => {
            return Err(PeerError::new("private", "a learned name through the proxy"));
        }
        _ => {}
    }
    let (ph, pp) = px.addr();
    let addrs = resolve_all(ph, pp, false)
        .map_err(|_| PeerError::new("connect", "the proxy's name does not resolve"))?;
    let (_, mut s) = connect_any(
        &addrs,
        wait,
        "connect to the proxy",
        "the proxy refused or is unreachable",
    )?;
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

enum Conn {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Conn {
    fn tcp(&self) -> &TcpStream {
        match self {
            Conn::Plain(s) => s,
            Conn::Tls(t) => &t.sock,
        }
    }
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
        let _ = self.c.tcp().set_read_timeout(Some(left));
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
    let (status, _, _, _) = exchange(scheme, host, port, "POST", target, Some(obj), "*/*", 65536, true, false, lim, None)?;
    Ok(status)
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
    let (status, raw, sa, _) =
        exchange(scheme, host, port, method, target, obj, "application/json", max_bytes, public_only, false, lim, None)?;
    let obj = if raw.is_empty() {
        return Err(PeerError::new("bad_answer", "not a JSON object").after_send());
    } else {
        wire::parse_object_lists(&raw, 4, lists).map_err(|_| PeerError::new("bad_answer", "not a JSON object").after_send())?
    };
    Ok((status, obj, sa))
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
    let (status, raw, _, location) = exchange(scheme, host, port, "GET", target, None, "*/*", max_bytes, false, true, lim, None)?;
    Ok((status, raw, location))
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
        || target.is_empty()
        || !target.starts_with('/')
        || target.bytes().any(|b| b <= b' ' || b == 0x7f)
        || headers.iter().any(|(n, v)| {
            n.is_empty()
                || !n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || v.bytes().any(|b| b < b' ' || b == 0x7f)
        })
    {
        return Err(PeerError::new("bad_request", "not a request this client makes"));
    }
    let extra = Extra { headers, form };
    let (status, raw, _, location) = exchange(
        scheme,
        host,
        port,
        method,
        target,
        None,
        "text/html, */*",
        max_bytes,
        false,
        true,
        lim,
        Some(&extra),
    )?;
    Ok((status, raw, location))
}

/// Extra request headers and a form body for [`fetch_page`].
struct Extra<'a> {
    headers: &'a [(&'a str, &'a str)],
    form: Option<&'a [u8]>,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn exchange(
    scheme: &str,
    host: &str,
    port: u16,
    method: &str,
    target: &str,
    obj: Option<&Value>,
    accept: &str,
    max_bytes: usize,
    public_only: bool,
    redirects: bool,
    lim: &NetLimits,
    extra: Option<&Extra>,
) -> P<(u16, Vec<u8>, Option<IpAddr>, Option<String>)> {
    let head_cap = 65536;
    let t0 = Instant::now();
    let total_end = t0 + Duration::from_secs_f64(lim.client_total_seconds);
    let wait = Duration::from_secs_f64(lim.client_head_seconds);
    let (sa, tcp) = match proxy().filter(|_| !is_loopback_host(host)) {
        // through the proxy: the name is not resolved here (the peer's address is then unknown)
        Some(px) => (None, via_proxy(&px, host, port, public_only, wait)?),
        None => {
            let addrs = resolve_all(host, port, public_only)?;
            let (sa, s) = connect_any(&addrs, wait, "connect", "refused or unreachable")?;
            (Some(sa), s)
        }
    };
    let _ = tcp.set_nodelay(true);
    let mut c = if scheme == "https" {
        let name = rustls::pki_types::ServerName::try_from(host.to_string())
            .map_err(|_| PeerError::new("connect", "TLS: the name"))?;
        let mut conn = rustls::ClientConnection::new(tls_config(), name)
            .map_err(|_| PeerError::new("connect", "TLS: setup"))?;
        let mut tcp = tcp;
        // the handshake has the request's whole deadline: a peer that sends one byte at a time cannot
        // hold it longer (each read alone would wait a fresh timeout)
        while conn.is_handshaking() {
            let left = total_end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(PeerError::new("timeout", "TLS: the handshake"));
            }
            let step = left.min(wait).max(Duration::from_millis(50));
            let _ = tcp.set_read_timeout(Some(step));
            let _ = tcp.set_write_timeout(Some(step));
            match conn.complete_io(&mut tcp) {
                Ok(_) => {}
                Err(e) if timed_out(&e) => {}
                Err(_) => return Err(PeerError::new("connect", "TLS: the handshake failed")),
            }
        }
        Conn::Tls(Box::new(rustls::StreamOwned::new(conn, tcp)))
    } else {
        Conn::Plain(tcp)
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
    let _ = c.tcp().set_write_timeout(Some(send_left));
    // the TLS handshake happens in the first write and read: it is bounded by these timeouts too
    let _ = c.tcp().set_read_timeout(Some(send_left));
    if let Err(e) = c.write_all(&data).and_then(|_| c.flush()) {
        let _ = c.tcp().shutdown(Shutdown::Both);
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
    let _ = r.c.tcp().shutdown(Shutdown::Both);
    let (status, raw, location) = out?;
    Ok((status, raw, sa.map(|a| a.ip()), location))
}

fn read_answer(
    r: &mut Reader,
    head_cap: usize,
    max_bytes: usize,
    redirects: bool,
    lim: &NetLimits,
) -> P<(u16, Vec<u8>, Option<String>)> {
    let head_end = Instant::now() + Duration::from_secs_f64(lim.client_head_seconds);
    let i = loop {
        if let Some(i) = find(&r.buf, b"\r\n\r\n") {
            break i;
        }
        if r.buf.len() > head_cap {
            return Err(PeerError::new("bad_answer", "headers too long"));
        }
        if !r.more(head_end)? {
            return Err(PeerError::new("bad_answer", "closed before the headers ended"));
        }
    };
    let (status, headers) = parse_head(&r.buf[..i])?;
    r.buf.drain(..i + 4);
    if (300..400).contains(&status) {
        let location = header(&headers, b"location").and_then(|v| std::str::from_utf8(v).ok()).map(str::to_string);
        return match location {
            Some(l) if redirects => Ok((status, Vec::new(), Some(l))),
            _ => Err(PeerError::new("redirect", format!("status {status}"))),
        };
    }
    if !(200..600).contains(&status) || status == 204 {
        return Err(PeerError::new("bad_answer", format!("status {status}")));
    }
    let body_end = Instant::now() + Duration::from_secs_f64(lim.client_body_seconds);
    let raw = read_body(r, &headers, max_bytes, body_end)?;
    Ok((status, raw, None))
}

fn parse_head(raw: &[u8]) -> P<(u16, Vec<(Vec<u8>, Vec<u8>)>)> {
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
        headers.retain(|(k, _)| *k != n);
        headers.push((n, v));
    }
    Ok((status, headers))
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

    #[test]
    fn connect_any_falls_back_from_refused_addr_to_live_listener() {
        let live = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let live_addr = live.local_addr().unwrap();
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_addr = closed.local_addr().unwrap();
        drop(closed);

        let (got, _stream) = connect_any(
            &[closed_addr, live_addr],
            Duration::from_secs(3),
            "connect",
            "refused or unreachable",
        )
        .expect("should fall back from refused address to live listener");
        assert_eq!(got, live_addr);
    }

    #[test]
    fn resolve_all_enforces_public_only_filter() {
        let err = resolve_all("127.0.0.1", 80, true).unwrap_err();
        assert_eq!(err.kind, "private");
        let ok = resolve_all("127.0.0.1", 80, false).unwrap();
        assert_eq!(ok, vec!["127.0.0.1:80".parse().unwrap()]);
    }
}
