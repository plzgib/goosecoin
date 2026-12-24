//! The Full wallet's own node, in this process: the Rust node (goose-node) on the loopback address
//! only, with its folder under the wallet's. The wallet asks it over that address, as any wallet
//! asks a node; the node is reachable from this PC only and holds no key (mining pays an address,
//! and a pool sign-in is signed by the wallet).

use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::mine::member::Signin;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_rules::bigint::U512;
use goose_rules::hash::Addr;
use goose_rules::params::Params;

use crate::backend::Config;

/// Seed nodes built into the wallet, tried when no peer is given. Two seeds on different hosts, so
/// the wallet still finds the chain when one is down; the node tries each and keeps the peers that
/// answer. Names only (never IP addresses), so a seed can move without a new wallet.
pub const SEEDS: &[&str] = &["https://seed.goose3.plzgib.info", "https://seed2.goose3.plzgib.info"];

/// goosecoin-main's seeds: one name on each of two domains (plzgib.info and gary.is), each name served by
/// seed hosts at different providers, so the wallet finds the chain when a domain or a host is down.
pub const MAIN_SEEDS: &[&str] = &["https://seeds.plzgib.info", "https://seeds.gary.is"];

/// The built-in seeds of a network: goosecoin-main its own; goosecoin-main-rehearsal none (issue 39: the mainnet
/// seed names serve mainnet, and goosecoin-3's seeds run another chain), so a rehearsal wallet is started with
/// --peer; every goosecoin-3 network goosecoin-3's.
pub fn seeds_for(net: &str) -> &'static [&'static str] {
    match net {
        "goosecoin-main" => MAIN_SEEDS,
        "goosecoin-main-rehearsal" => &[],
        _ => SEEDS,
    }
}

const PEERS_FILE: &str = "peers.json";
const SAVE_EVERY: Duration = Duration::from_secs(60);
const SAVE_MAX: usize = 16;

/// Where to start: the peers the person gave; else the built-in seeds, then the pool.
/// (Peers kept from the last run are added by the node as candidates.)
pub fn start_peers(given: &[String], seeds: &[&str], pool: &str) -> Vec<String> {
    if !given.is_empty() {
        return given.to_vec();
    }
    let mut v: Vec<String> = seeds.iter().map(|s| s.to_string()).collect();
    if !pool.is_empty() && !v.iter().any(|u| u == pool) {
        v.push(pool.to_string());
    }
    v
}

/// The peers to start from, or why there are none: a network without built-in seeds (the rehearsal network)
/// needs a --peer, or a pool whose node it can start from.
pub fn first_peers(net: &str, given: &[String], pool: &str) -> Result<Vec<String>, String> {
    let v = start_peers(given, seeds_for(net), pool);
    if v.is_empty() {
        return Err(format!(
            "{net} has no built-in seeds: start the wallet with --peer URL (a node of that network)"
        ));
    }
    Ok(v)
}

/// The peers kept from an earlier run; a missing or damaged file is no peers.
pub fn load_peers(dir: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(dir.join(PEERS_FILE)) else {
        return vec![];
    };
    let list: Vec<String> = serde_json::from_str(&text).unwrap_or_default();
    list.into_iter().filter(|u| u.len() <= 200).take(SAVE_MAX).collect()
}

/// Writes the list through a temporary file, so a crash leaves the old one whole.
pub fn save_peers(dir: &Path, urls: &[String]) {
    use std::io::Write;
    static ONE_WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
    if urls.is_empty() {
        return;
    }
    let _one = ONE_WRITER.lock().unwrap_or_else(|e| e.into_inner());
    let tmp = dir.join("peers.json.tmp");
    let Ok(text) = serde_json::to_string(urls) else { return };
    let wrote = File::create(&tmp).and_then(|mut f| f.write_all(text.as_bytes()).and_then(|_| f.sync_all()));
    if wrote.is_ok() {
        let _ = std::fs::rename(&tmp, dir.join(PEERS_FILE));
    }
}

/// What to keep: the peers that answered in this run first, then earlier ones not yet tried
/// (a run that reached only one peer must not shrink the list to one).
pub fn merge_peers(answered: Vec<String>, earlier: &[String]) -> Vec<String> {
    let mut v = answered;
    for u in earlier {
        if !v.contains(u) {
            v.push(u.clone());
        }
    }
    v.truncate(SAVE_MAX);
    v
}

/// Why the wallet's own node is not running, in words for the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trouble {
    pub text: String,
    /// What the node keeps in its folder does not open: a new folder would help. Never set for a folder in use, a
    /// full disk or a file that may not be read or written: those pass, or need the person elsewhere.
    pub renew: bool,
    /// The node ran and stopped; false when it did not start.
    pub stopped: bool,
}

impl From<String> for Trouble {
    fn from(text: String) -> Trouble {
        Trouble { text, renew: false, stopped: false }
    }
}

/// The words for what a new folder does not cure: the store's own (SQLite's messages, and the system's: "(os error N)"),
/// and a mistake in the program itself.
const NOT_THE_FOLDER: [&str; 6] = ["os error", "disk is full", "unable to open", "is locked", "readonly", "panicked"];

/// A fault of the node's core, as the person reads it.
pub fn store_trouble(what: &str, fault: &str) -> Trouble {
    let renew = !NOT_THE_FOLDER.iter().any(|w| fault.contains(w));
    Trouble { text: format!("{what}: {fault}"), renew, stopped: false }
}

/// Puts the node's folder aside under a new name in the data folder and gives that place back: nothing in it is
/// changed or deleted. Only on the person's word. A folder that another program uses stays where it is.
pub fn set_aside(data: &Path) -> Result<std::path::PathBuf, String> {
    let dir = data.join("node");
    drop(lock_folder(&dir)?);
    let mut to = data.join("node-old");
    let mut n = 1;
    while to.symlink_metadata().is_ok() {
        n += 1;
        to = data.join(format!("node-old-{n}"));
    }
    std::fs::rename(&dir, &to).map_err(|e| format!("cannot put the node's folder aside: {e}"))?;
    Ok(to)
}

pub struct FullNode {
    pub node: Arc<Node>,
    pub url: String,
    dir: std::path::PathBuf,
    earlier: Vec<String>,
    /// Held while the node has its folder: let go at `stop`, so that the next one can open it.
    lock: Mutex<Option<File>>,
}

fn lock_folder(dir: &Path) -> Result<File, String> {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(dir.join("node.lock"))
        .map_err(|e| format!("cannot open the node's folder: {e}"))?;
    // a program that the wallet is starting at this moment holds a copy of the lock until it runs (Linux and Mac), also
    // of one just let go: so half a second's patience
    let end = std::time::Instant::now() + Duration::from_millis(500);
    while f.try_lock().is_err() {
        if std::time::Instant::now() >= end {
            return Err("another wallet or node is using this folder; close it first".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(f)
}

impl FullNode {
    /// `pool`: the goose pool's node, the first peer when no peers were given (it is a node the
    /// person already chose to trust for light mode).
    pub fn start(cfg: &Config, p: Arc<Params>, pool: &str) -> Result<FullNode, Trouble> {
        let peers = first_peers(&cfg.net, &cfg.peers, pool)?;
        let dir = cfg.data.join("node");
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot make the node's folder: {e}"))?;
        let lock = lock_folder(&dir)?;
        let core = Core::open(p, &dir, None, &[], U512::ZERO, Limits::default())
            .map_err(|f| store_trouble("the node cannot start", &f.0))?;
        let opts = Options {
            host: "127.0.0.1".into(),
            port: 0, // any free port, on this PC only
            public: false,
            peers,
            proxies: vec![],
            allow_private: cfg.allow_private_peers,
            origins: vec![],
            alone: false,
            discovery: true,
            start_sync: true,
            clock_offset: 0,
        };
        let node = Node::new(core, NetLimits::default(), opts, Some(&dir))
            .map_err(|e| format!("the node cannot open its loopback port: {e}"))?;
        let earlier = load_peers(&dir);
        node.add_saved_peers(&earlier);
        node.start();
        let saver = node.clone();
        let save_dir = dir.clone();
        let save_earlier = earlier.clone();
        std::thread::Builder::new()
            .name("save-peers".into())
            .spawn(move || {
                let mut waited = Duration::ZERO;
                while !saver.stopping() {
                    std::thread::sleep(Duration::from_secs(1));
                    waited += Duration::from_secs(1);
                    if waited >= SAVE_EVERY {
                        waited = Duration::ZERO;
                        save_peers(&save_dir, &merge_peers(saver.peers.answered_urls(SAVE_MAX), &save_earlier));
                    }
                }
            })
            .ok();
        let url = format!("http://127.0.0.1:{}", node.port());
        Ok(FullNode { node, url, dir, earlier, lock: Mutex::new(Some(lock)) })
    }

    /// Mining to `miner` alone, or for the pool at `pool` with the wallet's sign-in.
    pub fn set_mining(
        &self,
        on: bool,
        threads: usize,
        miner: Addr,
        pool: Option<(String, Signin)>,
    ) -> Result<(), String> {
        let r = (|| match pool {
            Some((url, hello)) => {
                self.node.set_pool(Some(url), Some(hello))?;
                self.node.set_mining(on, threads, None)
            }
            None => {
                self.node.set_pool(None, None)?;
                self.node.set_mining(on, threads, Some(miner))
            }
        })();
        r.map_err(|e| e.detail)
    }

    pub fn status(&self) -> Map<String, Value> {
        let mut d = Map::new();
        self.node.mining_status(&mut d);
        d
    }

    pub fn peers(&self) -> usize {
        self.node.peers.active_urls().len()
    }

    pub fn synced(&self) -> bool {
        self.node.in_step()
    }

    pub fn stop(&self) {
        save_peers(&self.dir, &merge_peers(self.node.peers.answered_urls(SAVE_MAX), &self.earlier));
        self.node.close_mining();
        self.node.request_stop("the wallet closed");
        let _ = self.node.wait_stop(Duration::from_secs(5));
        self.node.stop();
        // the store is closed now; whoever still holds this node does not keep its folder from the next one, nor does a
        // program that is just being started and has a copy of the open file for a moment
        if let Some(f) = self.lock.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = f.unlock();
        }
    }

    /// Why the node cannot go on, when its store or its core failed (a full disk, a damaged file). It stays that way:
    /// only a new start reads the store again.
    pub fn fault(&self) -> Option<String> {
        self.node.fault.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn a_folder_let_go_a_moment_late_is_taken_and_one_in_use_is_not() {
        let d = std::env::temp_dir().join(format!("goose-lock-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let held = lock_folder(&d).unwrap();
        assert!(lock_folder(&d).is_err());
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(held);
        });
        assert!(lock_folder(&d).is_ok());
        t.join().unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_folder_is_offered_only_for_what_it_cures() {
        for f in [
            "the store failed: file is not a database",
            "the store failed: database disk image is malformed",
            "the store failed: disk I/O error",
            "the store has another schema version",
            "the store belongs to another CHAIN_ID",
            "the tip has no body in the store",
        ] {
            assert!(store_trouble("the node cannot start", f).renew, "{f}");
        }
        for f in [
            "the store failed: database or disk is full",
            "the store failed: attempt to write a readonly database",
            "the store cannot begin: database is locked",
            "the store cannot be opened: unable to open database file: node/goosenode.sqlite3",
            "a state file cannot be written: No space left on device (os error 28)",
            "a tick of the core thread panicked",
        ] {
            assert!(!store_trouble("the node cannot start", f).renew, "{f}");
        }
    }

    #[test]
    fn given_peers_win() {
        assert_eq!(
            start_peers(&s(&["http://a:1"]), &["http://seed:1"], "http://pool:1"),
            s(&["http://a:1"])
        );
    }

    #[test]
    fn built_in_seeds_are_distinct_https_names() {
        assert!(SEEDS.len() >= 2);
        for (i, u) in SEEDS.iter().enumerate() {
            let host = u.strip_prefix("https://").expect("https");
            assert!(!host.contains('/') && !host.contains(':'), "bare host: {u}");
            assert!(host.contains('.') && host.split('.').any(|l| l.chars().any(|c| c.is_ascii_alphabetic())), "a name, not an IP: {u}");
            assert!(!SEEDS[..i].contains(u), "duplicate: {u}");
        }
    }

    #[test]
    fn mainnet_seeds_are_the_two_domains_and_only_for_goosecoin_main() {
        assert_eq!(seeds_for("goosecoin-main"), ["https://seeds.plzgib.info", "https://seeds.gary.is"]);
        for net in ["goosecoin-3", "goosecoin-3-test"] {
            assert_eq!(seeds_for(net), SEEDS, "{net}");
        }
    }

    #[test]
    fn rehearsal_has_no_built_in_seeds_and_asks_for_a_peer() {
        assert!(seeds_for("goosecoin-main-rehearsal").is_empty());
        let e = first_peers("goosecoin-main-rehearsal", &[], "").unwrap_err();
        assert!(e.contains("--peer"), "{e}");
        let given = vec!["https://node.example".to_string()];
        assert_eq!(first_peers("goosecoin-main-rehearsal", &given, "").unwrap(), given);
        assert_eq!(first_peers("goosecoin-main-rehearsal", &[], "https://pool.example").unwrap(), ["https://pool.example"]);
        assert_eq!(first_peers("goosecoin-3", &[], "").unwrap(), SEEDS);
        assert_eq!(first_peers("goosecoin-3-test", &[], "").unwrap(), SEEDS);
        assert_eq!(first_peers("goosecoin-main", &[], "").unwrap(), MAIN_SEEDS);
    }

    #[test]
    fn built_in_seeds_then_pool_by_default() {
        let v = start_peers(&[], SEEDS, "https://pool.goose3.plzgib.info");
        assert_eq!(v.len(), SEEDS.len() + 1);
        assert_eq!(v.last().unwrap(), "https://pool.goose3.plzgib.info");
    }

    #[test]
    fn seeds_then_pool_when_none_given() {
        assert_eq!(
            start_peers(&[], &["http://seed:1"], "http://pool:1"),
            s(&["http://seed:1", "http://pool:1"])
        );
        assert_eq!(start_peers(&[], &[], "http://pool:1"), s(&["http://pool:1"]));
        assert!(start_peers(&[], &[], "").is_empty());
    }

    #[test]
    fn a_run_that_reached_one_peer_keeps_the_others() {
        let m = merge_peers(s(&["http://b:2"]), &s(&["http://a:1", "http://b:2", "http://c:3"]));
        assert_eq!(m, s(&["http://b:2", "http://a:1", "http://c:3"]));
    }

    #[test]
    fn peers_survive_a_restart_and_damage_is_ignored() {
        let d = std::env::temp_dir().join(format!("goose-peers-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(load_peers(&d).is_empty());
        save_peers(&d, &s(&["http://a:1", "http://b:2"]));
        assert_eq!(load_peers(&d), s(&["http://a:1", "http://b:2"]));
        save_peers(&d, &[]); // nothing learned: the old list stays
        assert_eq!(load_peers(&d).len(), 2);
        std::fs::write(d.join(PEERS_FILE), "{ not json").unwrap();
        assert!(load_peers(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
