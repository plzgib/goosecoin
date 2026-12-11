//! Pinned-IP SSRF protection through outbound proxies (`net::client::fetch_pinned`):
//! verifies that both HTTP CONNECT and SOCKS5 proxies receive strictly the numeric pinned IP
//! (never the announced hostname), for both `http://` and `https://`, while preserving the
//! original hostname in HTTP `Host` and TLS SNI. One test: the proxy is process-wide.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use goose_node::net::client::{fetch_pinned, set_proxy, Proxy};
use goose_node::net::limits::NetLimits;

fn pipe(a: TcpStream, b: TcpStream) {
    let (mut a2, mut b2) = (a.try_clone().unwrap(), b.try_clone().unwrap());
    let (mut a, mut b) = (a, b);
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut a2, &mut b2);
    });
    let _ = std::io::copy(&mut b, &mut a);
}

/// Echoes HTTP 200 JSON while recording the received `Host:` header.
fn capture_peer(hosts: Arc<Mutex<Vec<String>>>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 4096];
            let k = s.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..k]);
            for line in req.lines() {
                if let Some(rest) = line.strip_prefix("Host:").or_else(|| line.strip_prefix("host:")) {
                    hosts.lock().unwrap().push(rest.trim().to_string());
                }
            }
            let body = b"{\"ok\":true}";
            let _ = s.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .as_bytes(),
            );
            let _ = s.write_all(body);
        }
    });
    port
}

/// Mock HTTP CONNECT proxy recording exact CONNECT targets and tunneling to `to`.
fn http_connect_proxy(to: u16, asked: Arc<Mutex<Vec<String>>>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let asked = asked.clone();
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if s.read_exact(&mut b).is_err() {
                        return;
                    }
                    head.push(b[0]);
                }
                let first = String::from_utf8_lossy(&head).lines().next().unwrap_or("").to_string();
                asked.lock().unwrap().push(first);
                let up = TcpStream::connect(("127.0.0.1", to)).unwrap();
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
                pipe(s, up);
            });
        }
    });
    port
}

/// Mock SOCKS5 proxy recording exact ATYP + destination address and tunneling to `to`.
fn socks5_proxy(to: u16, asked: Arc<Mutex<Vec<(u8, String)>>>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let asked = asked.clone();
            std::thread::spawn(move || {
                let mut g = [0u8; 3];
                if s.read_exact(&mut g).is_err() {
                    return;
                }
                assert_eq!(g, [5, 1, 0]);
                let _ = s.write_all(&[5, 0]);
                let mut h = [0u8; 4];
                if s.read_exact(&mut h).is_err() {
                    return;
                }
                let atyp = h[3];
                let dest = match atyp {
                    1 => {
                        let mut addr = [0u8; 4];
                        let mut p = [0u8; 2];
                        s.read_exact(&mut addr).unwrap();
                        s.read_exact(&mut p).unwrap();
                        format!("{}:{}", Ipv4Addr::from(addr), u16::from_be_bytes(p))
                    }
                    3 => {
                        let mut len = [0u8; 1];
                        s.read_exact(&mut len).unwrap();
                        let mut name = vec![0u8; len[0] as usize];
                        let mut p = [0u8; 2];
                        s.read_exact(&mut name).unwrap();
                        s.read_exact(&mut p).unwrap();
                        format!("{}:{}", String::from_utf8_lossy(&name), u16::from_be_bytes(p))
                    }
                    other => panic!("unexpected SOCKS5 atyp {other}"),
                };
                asked.lock().unwrap().push((atyp, dest));
                let up = TcpStream::connect(("127.0.0.1", to)).unwrap();
                let _ = s.write_all(&[5, 0, 0, 1, 127, 0, 0, 1, 0, 0]);
                pipe(s, up);
            });
        }
    });
    port
}

#[test]
fn fetch_pinned_dials_numeric_ip_through_http_and_socks5_proxies() {
    let hosts = Arc::new(Mutex::new(Vec::new()));
    let peer_port = capture_peer(hosts.clone());
    let pinned_public = IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1));
    let lim = NetLimits {
        client_head_seconds: 3.0,
        client_body_seconds: 3.0,
        client_total_seconds: 5.0,
        ..NetLimits::default()
    };

    // 1. HTTP CONNECT proxy: both http:// and https:// must CONNECT to the numeric pinned IP,
    //    never the attacker-controlled hostname, while preserving `Host: evil.example:8475`.
    let http_asked = Arc::new(Mutex::new(Vec::new()));
    let hp = http_connect_proxy(peer_port, http_asked.clone());
    set_proxy(Some(Proxy::Http { host: "127.0.0.1".into(), port: hp }));

    let (st, obj, _) = fetch_pinned(
        "http",
        "evil.example",
        8475,
        pinned_public,
        "GET",
        "/p2p/info",
        None,
        8192,
        true,
        &lim,
    )
    .unwrap();
    assert_eq!(st, 200);
    assert_eq!(obj["ok"], serde_json::json!(true));
    assert_eq!(http_asked.lock().unwrap()[0], "CONNECT 1.1.1.1:8475 HTTP/1.1");
    assert_eq!(hosts.lock().unwrap()[0], "evil.example:8475");

    // HTTPS through HTTP CONNECT proxy also connects strictly to numeric pinned IP (TLS fails on
    // our plain capture_peer, which is expected; what matters is the proxy target is numeric).
    let _ = fetch_pinned(
        "https",
        "evil.example",
        8475,
        pinned_public,
        "GET",
        "/p2p/info",
        None,
        8192,
        true,
        &lim,
    );
    assert_eq!(http_asked.lock().unwrap()[1], "CONNECT 1.1.1.1:8475 HTTP/1.1");

    // Non-public pinned IP is rejected BEFORE touching the proxy in public_only mode.
    let before = http_asked.lock().unwrap().len();
    let err = fetch_pinned(
        "http",
        "evil.example",
        8475,
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        "GET",
        "/p2p/info",
        None,
        8192,
        true,
        &lim,
    )
    .unwrap_err();
    assert_eq!(err.kind, "private");
    assert_eq!(http_asked.lock().unwrap().len(), before);

    // 2. SOCKS5 proxy: must send ATYP=1 (IPv4) with pinned numeric IP, NEVER ATYP=3 (hostname).
    let socks_asked = Arc::new(Mutex::new(Vec::new()));
    let sp = socks5_proxy(peer_port, socks_asked.clone());
    set_proxy(Some(Proxy::Socks5 { host: "127.0.0.1".into(), port: sp }));

    let (st2, obj2, _) = fetch_pinned(
        "http",
        "evil.example",
        8475,
        pinned_public,
        "GET",
        "/p2p/info",
        None,
        8192,
        true,
        &lim,
    )
    .unwrap();
    assert_eq!(st2, 200);
    assert_eq!(obj2["ok"], serde_json::json!(true));
    assert_eq!(socks_asked.lock().unwrap()[0], (1, "1.1.1.1:8475".to_string()));
    assert_eq!(hosts.lock().unwrap()[1], "evil.example:8475");

    // HTTPS through SOCKS5 also sends ATYP=1 numeric IP.
    let _ = fetch_pinned(
        "https",
        "evil.example",
        8475,
        pinned_public,
        "GET",
        "/p2p/info",
        None,
        8192,
        true,
        &lim,
    );
    assert_eq!(socks_asked.lock().unwrap()[1], (1, "1.1.1.1:8475".to_string()));

    set_proxy(None);
}
