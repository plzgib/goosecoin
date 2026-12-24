//! goosenode --net <name> --data <folder> [...]: the command line of the node (chain3/goosenode/__main__.py).
//!
//! The same flags as the Python reference, so either binary runs a data folder the other made.

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::explorer::Explorer;
use goose_node::net::guard::log;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::mine::member::Signin;
use goose_node::mine::pool::pool_name_ok;
use goose_node::net::mining::{read_hello, signin_url_ok};
use goose_node::net::wire::{parse_object, peer_address};
use goose_rules::hash::{is_reserved, Addr};
use goose_rules::bigint::U512;
use goose_node::testnet::{decimal_u512, start_params};
use goose_rules::params::Params;

use goose_node::net::peers::default_port;

/// The networks this node starts; a launch network (goosecoin-3, goosecoin-main) only once it is pinned
/// (see `build`).
const NETS: [&str; 5] = [
    "goosecoin-3",
    "goosecoin-3-test",
    "goosecoin-3-rehearsal",
    "goosecoin-main",
    "goosecoin-main-rehearsal",
];

const USAGE: &str = "usage: goosenode --net NAME --data FOLDER [--listen HOST:PORT] [--public] [--peer ADDRESS]...
  [--first-state FILE] [--checkpoint HEIGHT:ID]... [--min-work N] [--proxy ADDRESS_OR_RANGE]...
  [--advertise ADDRESS] [--allow-private-peers] [--origin ORIGIN]... [--alone] [--clock-offset SECONDS]
  [--chain-id] [--sync-every SECONDS] [--rate-scale X] [--no-discovery] [--silence SECONDS]
  [--test-param NAME=N]... [--genesis-time SECONDS] [--mine ADDRESS] [--threads N]
  [--pool-name NAME --pool-operator ADDRESS] [--join-pool ADDRESS --signin FILE] [--explorer]";

struct Usage(String);

fn usage<T>(s: impl Into<String>) -> Result<T, Usage> {
    Err(Usage(s.into()))
}

#[derive(Default)]
struct Args {
    /// Print the CHAIN_ID these settings give, and stop (a deploy names its chain folder after it).
    chain_id: bool,
    net: Option<String>,
    data: Option<String>,
    listen: Option<String>,
    public: bool,
    /// This node's own public address, which it asks its peers to list (issue 96).
    advertise: Option<String>,
    peer: Vec<String>,
    first_state: Option<String>,
    checkpoint: Vec<String>,
    min_work: String,
    proxy: Vec<String>,
    allow_private_peers: bool,
    origin: Vec<String>,
    alone: bool,
    clock_offset: i64,
    sync_every: Option<f64>,
    rate_scale: f64,
    no_discovery: bool,
    silence: Option<u64>,
    test_param: Vec<String>,
    genesis_time: Option<i128>,
    mine: Option<String>,
    threads: i64,
    pool_name: Option<String>,
    pool_operator: Option<String>,
    join_pool: Option<String>,
    signin: Option<String>,
    /// Keep the explorer's index and answer /api/explorer/.
    explorer: bool,
}

fn parse_args(argv: &[String]) -> Result<Args, Usage> {
    let mut a = Args { min_work: "0".into(), rate_scale: 1.0, threads: 1, ..Default::default() };
    let mut i = 0;
    while i < argv.len() {
        let (flag, inline) = match argv[i].split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f.to_string(), Some(v.to_string())),
            _ => (argv[i].clone(), None),
        };
        i += 1;
        let mut val = || -> Result<String, Usage> {
            if let Some(v) = inline.clone() {
                return Ok(v);
            }
            if i >= argv.len() {
                return usage(format!("{flag} wants a value"));
            }
            i += 1;
            Ok(argv[i - 1].clone())
        };
        match flag.as_str() {
            "--net" => a.net = Some(val()?),
            "--data" => a.data = Some(val()?),
            "--listen" => a.listen = Some(val()?),
            "--public" => a.public = true,
            "--advertise" => a.advertise = Some(val()?),
            "--peer" => a.peer.push(val()?),
            "--first-state" => a.first_state = Some(val()?),
            "--checkpoint" => a.checkpoint.push(val()?),
            "--min-work" => a.min_work = val()?,
            "--proxy" => a.proxy.push(val()?),
            "--allow-private-peers" => a.allow_private_peers = true,
            "--origin" => a.origin.push(val()?),
            "--alone" => a.alone = true,
            "--chain-id" => a.chain_id = true,
            "--clock-offset" => {
                a.clock_offset = val()?.parse().map_err(|_| Usage("--clock-offset wants whole seconds".into()))?
            }
            "--sync-every" => {
                a.sync_every = Some(val()?.parse().map_err(|_| Usage("--sync-every wants seconds".into()))?)
            }
            "--rate-scale" => a.rate_scale = val()?.parse().map_err(|_| Usage("--rate-scale wants a number".into()))?,
            "--no-discovery" => a.no_discovery = true,
            "--silence" => a.silence = Some(val()?.parse().map_err(|_| Usage("--silence wants whole seconds".into()))?),
            "--test-param" => a.test_param.push(val()?),
            "--genesis-time" => {
                a.genesis_time = Some(val()?.parse().map_err(|_| Usage("--genesis-time wants seconds since 1970".into()))?)
            }
            "--mine" => a.mine = Some(val()?),
            "--threads" => a.threads = val()?.parse().map_err(|_| Usage("--threads wants a whole number".into()))?,
            "--pool-name" => a.pool_name = Some(val()?),
            "--pool-operator" => a.pool_operator = Some(val()?),
            "--join-pool" => a.join_pool = Some(val()?),
            "--signin" => a.signin = Some(val()?),
            "--explorer" => a.explorer = true,
            "-h" | "--help" => return usage(USAGE),
            f => return usage(format!("unknown flag {f:?}\n{USAGE}")),
        }
    }
    Ok(a)
}

struct Plan {
    params: Params,
    host: String,
    port: u16,
    checkpoints: Vec<(u64, [u8; 32])>,
    first: Option<Vec<u8>>,
    min_work: U512,
    proxies: Vec<goose_node::net::server::ProxyNet>,
    mine: Option<Addr>,
    pool: Option<(String, Addr)>,
    join: Option<(String, Signin)>,
}

fn hex_address(text: &str, opt: &str) -> Result<Addr, Usage> {
    if !is_hex64(text) {
        return usage(format!("{opt} wants an address as 64 lowercase hex digits"));
    }
    let a = unhex32(text);
    if is_reserved(&a) {
        return usage(format!("{opt} wants a plain address, not a reserved one"));
    }
    Ok(a)
}

fn split_listen(text: Option<&str>, public: bool, default_port: u16) -> Result<(String, u16), Usage> {
    let Some(text) = text else {
        return Ok((if public { "0.0.0.0" } else { "127.0.0.1" }.into(), default_port));
    };
    let Some((host, port)) = text.rsplit_once(':') else {
        return usage(format!("--listen wants host:port, not {text:?}"));
    };
    let port: u16 = match port.parse() {
        Ok(p) if !port.is_empty() && port.bytes().all(|c| c.is_ascii_digit()) => p,
        _ => return usage(format!("--listen wants host:port, not {text:?}")),
    };
    if host.is_empty() {
        return usage(format!("--listen wants host:port, not {text:?}"));
    }
    Ok((host.trim_matches(|c| c == '[' || c == ']').to_string(), port))
}

fn is_loopback(host: &str) -> bool {
    host == "localhost" || host.parse::<IpAddr>().map(|a| a.is_loopback()).unwrap_or(false)
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn unhex32(s: &str) -> [u8; 32] {
    let mut o = [0u8; 32];
    for i in 0..32 {
        o[i] = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
    }
    o
}

/// Everything that can be refused before a file is touched.
fn build(a: &Args) -> Result<Plan, Usage> {
    let Some(net) = a.net.as_deref() else { return usage(format!("--net is required\n{USAGE}")) };
    if a.data.is_none() {
        return usage(format!("--data is required\n{USAGE}"));
    }
    // a launch network starts only in a build that has its constants pinned (06 §2); this program refuses it without
    if goose_rules::pinned::pin_of(net) == Some(goose_rules::pinned::Pinned::NotYet) {
        return usage(format!(
            "this build does not have the {net} values pinned (06 §1), so this node does not start on it. \
             Use a test or rehearsal network."
        ));
    }
    if !NETS.contains(&net) {
        return usage(format!("unknown network {net:?}; the networks are {}", NETS.join(", ")));
    }
    if net == "goosecoin-main" && a.clock_offset != 0 {
        return usage("--clock-offset is for test networks: goosecoin-main runs on this computer's own clock");
    }
    let (host, port) = split_listen(a.listen.as_deref(), a.public, default_port(net))?;
    if !a.public && !is_loopback(&host) {
        return usage("without --public the node listens on the loopback address only");
    }
    // not for `--chain-id`: start.sh asks for the chain id with EXTRA_ARGS (where --advertise goes) but without --public
    if let Some(u) = a.advertise.as_ref().filter(|_| !a.chain_id) {
        if !a.public || a.no_discovery {
            return usage("--advertise wants --public, and peer discovery on (no --no-discovery)");
        }
        if goose_node::net::peers::peer_key(u).as_deref() != Some(u.as_str()) {
            return usage(format!("--advertise wants this node's public address like https://host:port (no :443 or :80), not {u:?}"));
        }
    }
    for u in &a.peer {
        if peer_address(u).is_none() {
            return usage(format!("--peer wants an address like https://host:port, not {u:?}"));
        }
    }
    let mut checkpoints = Vec::new();
    for c in &a.checkpoint {
        let bad = || Usage(format!("--checkpoint wants HEIGHT:ID with the id as 64 lowercase hex digits, not {c:?}"));
        let (h, i) = c.split_once(':').ok_or_else(bad)?;
        if h.is_empty() || !h.bytes().all(|x| x.is_ascii_digit()) || !is_hex64(i) {
            return Err(bad());
        }
        checkpoints.push((h.parse().map_err(|_| bad())?, unhex32(i)));
    }
    let Some(min_work) = decimal_u512(&a.min_work) else { return usage("--min-work wants a decimal number") };
    let mut proxies = Vec::new();
    for pr in &a.proxy {
        match goose_node::net::server::ProxyNet::parse(pr) {
            Some(n) => proxies.push(n),
            None => return usage(format!("--proxy wants the IP address of the proxy, or a range like 100.64.0.0/10 written from its first address, not {pr:?}")),
        }
    }
    let first = match &a.first_state {
        None => None,
        Some(f) => Some(std::fs::read(f).map_err(|e| Usage(format!("cannot read --first-state: {e}")))?),
    };
    if let Some(s) = a.sync_every {
        if !(0.05..=3600.0).contains(&s) {
            return usage("--sync-every wants seconds between 0.05 and 3600");
        }
    }
    if !(0.01..=1000.0).contains(&a.rate_scale) {
        return usage("--rate-scale wants a number between 0.01 and 1000");
    }
    let mine = match &a.mine {
        None => None,
        Some(m) => Some(hex_address(m, "--mine")?),
    };
    if !(1..=1024).contains(&a.threads) {
        return usage("--threads wants a number between 1 and 1024");
    }
    if a.pool_name.is_none() != a.pool_operator.is_none() {
        return usage("--pool-name and --pool-operator go together");
    }
    let mut pool = None;
    if let (Some(n), Some(op)) = (&a.pool_name, &a.pool_operator) {
        if !pool_name_ok(n) {
            return usage("--pool-name is the pool's address as members type it: lowercase, no scheme, port, path or blank");
        }
        pool = Some((n.clone(), hex_address(op, "--pool-operator")?));
    }
    if a.join_pool.is_none() != a.signin.is_none() {
        return usage("--join-pool and --signin go together");
    }
    let mut join = None;
    if let (Some(url), Some(file)) = (&a.join_pool, &a.signin) {
        if mine.is_some() {
            return usage("--mine and --join-pool: one or the other");
        }
        if peer_address(url).is_none() {
            return usage(format!("--join-pool wants an address like https://host:port, not {url:?}"));
        }
        if !signin_url_ok(url) {
            return usage("--join-pool: a sign-in is sent only over https, or to a pool on this machine");
        }
        let raw = std::fs::read(file).map_err(|e| Usage(format!("cannot read --signin: {e}")))?;
        let raw = &raw[..raw.len().min(65536)];
        let hello = parse_object(raw, 4)
            .and_then(|o| read_hello(&o))
            .map_err(|e| Usage(format!("--signin is not a sign-in: {}", e.detail)))?;
        join = Some((url.clone(), hello));
    }
    // 06 §2: the parameters, checked against the constants built into this program, before any file
    // of the chain is opened
    let params = start_params(net, &a.test_param, a.genesis_time, first.as_deref()).map_err(Usage)?;
    Ok(Plan { params, host, port, checkpoints, first, min_work, proxies, mine, pool, join })
}

// ------------------------------------------------------------ signals (unix: SIGINT, SIGTERM)

static STOP: AtomicBool = AtomicBool::new(false);
static SIGNAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

#[cfg(unix)]
mod sig {
    extern "C" {
        fn signal(sig: i32, handler: usize) -> usize;
    }
    extern "C" fn on_signal(s: i32) {
        super::SIGNAL.store(s, std::sync::atomic::Ordering::SeqCst);
        super::STOP.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    pub fn install() {
        // SAFETY: the handler only stores into two atomics, which is async-signal-safe
        unsafe {
            signal(2, on_signal as *const () as usize); // SIGINT
            signal(15, on_signal as *const () as usize); // SIGTERM
        }
    }
}

#[cfg(not(unix))]
mod sig {
    pub fn install() {}
}

fn lock_folder(dir: &std::path::Path) -> Result<std::fs::File, Usage> {
    use std::io::Write;
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(dir.join("node.lock"))
        .map_err(|e| Usage(format!("cannot open the data folder: {e}")))?;
    if f.try_lock().is_err() {
        return usage("another node is using this data folder; two nodes on one folder would corrupt it");
    }
    let _ = f.set_len(0);
    let mut g = &f;
    let _ = writeln!(g, "{}", std::process::id());
    Ok(f)
}

fn run(a: &Args, plan: Plan) -> Result<i32, Usage> {
    let data = PathBuf::from(a.data.as_ref().unwrap());
    std::fs::create_dir_all(&data).map_err(|e| Usage(format!("cannot make the data folder: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o700));
    }
    let data = std::fs::canonicalize(&data).unwrap_or(data);
    let _lock = lock_folder(&data)?;
    let core = match Core::open(
        Arc::new(plan.params),
        &data,
        plan.first.as_deref(),
        &plan.checkpoints,
        plan.min_work,
        Limits::default(),
    ) {
        Ok(c) => c,
        Err(f) => {
            log::error(&format!("the node cannot start: {}", f.0));
            return Ok(2);
        }
    };
    let d = NetLimits::default();
    let mut lim = d.clone();
    lim.rate_read = d.rate_read * a.rate_scale;
    lim.rate_post = d.rate_post * a.rate_scale;
    lim.rate_pool = d.rate_pool * a.rate_scale;
    if let Some(s) = a.silence {
        lim.silence_seconds = s as f64;
    }
    if let Some(s) = a.sync_every {
        lim.sync_every = s;
    }
    let opts = Options {
        host: plan.host.clone(),
        port: plan.port,
        public: a.public,
        peers: a.peer.clone(),
        proxies: plan.proxies,
        allow_private: a.allow_private_peers,
        origins: a.origin.clone(),
        alone: a.alone,
        discovery: !a.no_discovery,
        start_sync: true,
        clock_offset: a.clock_offset,
    };
    let node = Node::new(core, lim, opts, Some(&data)).map_err(|e| Usage(format!("cannot listen: {e}")))?;
    // /local/mining and /local/pool (INTERFACE §5), and pool mode
    if let Some((name, operator)) = &plan.pool {
        if let Err(f) = node.serve_pool(*operator, &data.join("pool"), name) {
            log::error(&format!("the node cannot start: {}", f.0));
            return Ok(2);
        }
        log::info(&format!("the goose pool {name} is open on /pool/"));
        // the public pool also tells where Kessler@Home team 79 stands (GET /pool/team); test chains ask nobody
        if matches!(a.net.as_deref(), Some("goosecoin-3") | Some("goosecoin-main")) {
            node.team.watch(("https".into(), "kesslerathome.org".into(), 443), &data.join("pool"));
            node.science.watch(("https".into(), "kesslerathome.org".into(), 443), &data.join("pool"));
        }
    }
    if a.explorer {
        let _ = node.explorer.set(Arc::new(Explorer::new(node.params.clone(), &data)));
    }
    let threads = a.threads as usize;
    let started = (|| {
        if let Some((url, hello)) = plan.join.clone() {
            node.set_pool(Some(url), Some(hello))?;
            node.set_mining(true, threads, None)?;
        }
        if let Some(m) = plan.mine {
            node.set_mining(true, threads, Some(m))?; // with the node's ready function (INTERFACE §2)
        }
        Ok::<(), goose_node::net::wire::Refused>(())
    })();
    if let Err(e) = started {
        node.close_mining();
        return usage(format!("mining: {}", e.detail));
    }
    if let Some(u) = &a.advertise {
        let _ = node.advertise.set(u.clone());
    }
    sig::install();
    node.start();
    println!("listening on {}:{}", plan.host, node.port());
    let reason = loop {
        if STOP.load(Ordering::SeqCst) {
            let s = SIGNAL.load(Ordering::SeqCst);
            node.request_stop(if s == 2 { "SIGINT" } else { "SIGTERM" });
        }
        if let Some(r) = node.wait_stop(Duration::from_millis(250)) {
            break r;
        }
    };
    log::info(&format!("stopping: {reason}"));
    node.stop();
    let fault = node.fault.lock().unwrap().is_some();
    Ok(if fault { 2 } else { 0 })
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let code = match parse_args(&argv).and_then(|a| {
        let plan = build(&a)?;
        if a.chain_id {
            // a first state the rules refuse is an error here, not a panic inside chain_id()
            plan.params
                .genesis_state()
                .map_err(|e| Usage(format!("the first state is refused: {e}")))?;
            println!("{}", goose_rules::codec::to_hex(&plan.params.chain_id()));
            return Ok(0);
        }
        run(&a, plan)
    }) {
        Ok(c) => c,
        Err(Usage(e)) => {
            eprintln!("goosenode: {e}");
            1
        }
    };
    std::process::exit(code);
}
