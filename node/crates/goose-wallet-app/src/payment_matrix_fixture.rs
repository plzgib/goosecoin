use super::*;
use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::thread::{self, JoinHandle};

const NET: &str = "goosecoin-3-test";
const DEFAULT: &str = "default";

struct Scratch {
    root: PathBuf,
    path: PathBuf,
}

impl Scratch {
    fn new() -> Result<Self, String> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().canonicalize().map_err(|e| e.to_string())?;
        loop {
            let seq = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = root.join(format!("activity-matrix-{}-{seq}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Ok(Self { root, path }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    fn remove(&self) -> Result<(), String> {
        let resolved = match self.path.canonicalize() {
            Ok(resolved) => resolved,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e.to_string()),
        };
        if resolved.parent() != Some(self.root.as_path()) || resolved != self.path {
            return Err("activity fixture path changed".into());
        }
        std::fs::remove_dir_all(resolved).map_err(|e| e.to_string())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

struct Profile {
    wallet: Option<Arc<Backend>>,
    jobs: BTreeMap<String, JoinHandle<Value>>,
    url: String,
    scratch: Scratch,
}

impl Profile {
    fn open(data: &Path, url: &str, genesis: i128) -> Result<Arc<Backend>, String> {
        let wallet = Backend::open(Config {
            edition: Some(Edition::Mini),
            data: data.to_owned(),
            net: NET.into(),
            test_params: vec![],
            genesis_time: Some(genesis),
            peers: vec![],
            pool_url: Some(url.into()),
            allow_private_peers: true,
        })?;
        wallet.set_science_port(9);
        Ok(wallet)
    }

    fn make(url: &str, genesis: i128) -> Result<(Self, String), String> {
        let port = url
            .strip_prefix("http://127.0.0.1:")
            .and_then(|port| port.parse::<u16>().ok())
            .filter(|&port| port > 0)
            .ok_or("expected an HTTP loopback node URL")?;
        let url = format!("http://127.0.0.1:{port}");
        let scratch = Scratch::new()?;
        std::fs::write(
            scratch.path.join("settings.json"),
            r#"{"start_mining":false,"open_alone":false,"gpu_on":false}"#,
        )
        .map_err(|e| e.to_string())?;
        let wallet = Self::open(&scratch.path, &url, genesis)?;
        let mut created = wallet.call("wallet.create", &json!({"password": null, "passphrase": null}));
        let address = if created["ok"] == true {
            created["address"].as_str().map(str::to_owned)
        } else {
            None
        };
        zeroize_json(&mut created);
        let address = address.ok_or("could not create a disposable test wallet")?;
        Ok((
            Self {
                wallet: Some(wallet),
                jobs: BTreeMap::new(),
                url,
                scratch,
            },
            address,
        ))
    }

    fn wallet(&self) -> Result<&Arc<Backend>, String> {
        self.wallet.as_ref().ok_or_else(|| "activity fixture is closed".into())
    }

    fn start_send(&mut self, job: &str, args: Value) -> Result<Value, String> {
        if self.jobs.contains_key(job) {
            return Err("send job already exists".into());
        }
        let wallet = Arc::clone(self.wallet()?);
        self.jobs
            .insert(job.to_owned(), thread::spawn(move || wallet.call("wallet.send", &args)));
        Ok(Value::Null)
    }

    fn join_send(&mut self, job: &str) -> Result<Value, String> {
        self.jobs
            .remove(job)
            .ok_or("unknown send job")?
            .join()
            .map_err(|_| "send job panicked".into())
    }

    fn close(&mut self) {
        for (_, job) in std::mem::take(&mut self.jobs) {
            let _ = job.join();
        }
        if let Some(wallet) = self.wallet.take() {
            wallet.stop_engines();
        }
    }

    fn reload(&mut self, genesis: i128, unlock: bool) -> Result<Value, String> {
        if !self.jobs.is_empty() {
            return Err("finish the send job before reopening its profile".into());
        }
        self.close();
        let wallet = Self::open(&self.scratch.path, &self.url, genesis)?;
        let method = if unlock { "wallet.unlock" } else { "wallet.lock" };
        let opened = wallet.call(method, &json!({}));
        self.wallet = Some(wallet);
        if opened["ok"] != true {
            return Err("could not restore the disposable wallet's lock state".into());
        }
        Ok(self.wallet()?.call("app.info", &json!({})))
    }

    fn seed(&self, activity: &Value) -> Result<Value, String> {
        if !self.jobs.is_empty() {
            return Err("finish the send job before seeding its profile".into());
        }
        let file = if activity.is_array() {
            json!({"items": activity})
        } else if activity["items"].is_array() {
            activity.clone()
        } else {
            return Err("expected an Activity object or list".into());
        };
        std::fs::write(self.scratch.path.join("activity.json"), file.to_string()).map_err(|e| e.to_string())?;
        lock(&self.wallet()?.inner).activity = Activity::load(&self.scratch.path);
        Ok(Value::Null)
    }

    fn activity_write_gate(&self, blocked: bool) -> Result<Value, String> {
        let path = self.scratch.path.join("activity.json");
        let saved = self.scratch.path.join("activity-matrix-saved.json");
        if blocked {
            let file = std::fs::symlink_metadata(&path).map_err(|e| e.to_string())?;
            if !file.is_file() || saved.exists() {
                return Err("expected one ordinary Activity file in the fixture".into());
            }
            std::fs::rename(&path, &saved).map_err(|e| e.to_string())?;
            if let Err(e) = std::fs::create_dir(&path) {
                let _ = std::fs::rename(&saved, &path);
                return Err(e.to_string());
            }
        } else {
            let file = std::fs::symlink_metadata(&saved).map_err(|e| e.to_string())?;
            if !file.is_file() {
                return Err("expected a saved Activity file in the fixture".into());
            }
            std::fs::remove_dir(&path).map_err(|e| e.to_string())?;
            std::fs::rename(&saved, &path).map_err(|e| e.to_string())?;
        }
        Ok(Value::Null)
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        self.close();
    }
}

struct Bridge {
    genesis: i128,
    chain: String,
    profiles: BTreeMap<String, Profile>,
}

impl Bridge {
    fn execute(&mut self, request: &Value) -> Result<Value, String> {
        let op = request["op"].as_str().ok_or("missing operation")?;
        let name = request["fixture"].as_str().unwrap_or(DEFAULT);
        if op == "make" {
            if self.profiles.contains_key(name) {
                return Err("activity fixture already exists".into());
            }
            let url = request["url"].as_str().ok_or("missing node URL")?;
            let (profile, address) = Profile::make(url, self.genesis)?;
            let address_hex = addr::decode(&address).map(|address| goose_rules::codec::to_hex(&address));
            self.profiles.insert(name.into(), profile);
            return Ok(
                json!({"address": address, "address_hex": address_hex, "genesis": self.genesis, "chain": self.chain}),
            );
        }
        if op == "quit" || op == "reset" {
            let mut profiles = if op == "quit" {
                std::mem::take(&mut self.profiles).into_values().collect::<Vec<_>>()
            } else {
                self.profiles.remove(name).into_iter().collect()
            };
            for profile in &mut profiles {
                profile.close();
                profile.scratch.remove()?;
            }
            return Ok(Value::Null);
        }
        let profile = self.profiles.get_mut(name).ok_or("unknown activity fixture")?;
        let job = request["job"].as_str().unwrap_or(DEFAULT);
        let args = request.get("args").cloned().unwrap_or_else(|| json!({}));
        match op {
            "call" => {
                let method = request["method"].as_str().ok_or("missing wallet method")?;
                if !matches!(
                    method,
                    "app.info"
                        | "wallet.quote"
                        | "wallet.send"
                        | "wallet.activity"
                        | "wallet.balance"
                        | "wallet.check_address"
                        | "wallet.lock"
                        | "wallet.unlock"
                        | "chain.status"
                        | "contacts.list"
                        | "mining.status"
                ) {
                    return Err("wallet method is outside the activity fixture".into());
                }
                Ok(profile.wallet()?.call(method, &args))
            }
            "tick" => {
                let wallet = profile.wallet()?;
                wallet.tick();
                Ok(json!(wallet.take_events()))
            }
            "events" => Ok(json!(profile.wallet()?.take_events())),
            "reoffer" => {
                profile.wallet()?.offer_sends_again_now();
                Ok(Value::Null)
            }
            "reload" => profile.reload(self.genesis, request["unlock"].as_bool().unwrap_or(true)),
            "seed" => profile.seed(&request["activity"]),
            "block_activity_save" => {
                std::fs::create_dir(profile.scratch.path.join("activity.json")).map_err(|e| e.to_string())?;
                Ok(Value::Null)
            }
            "review_block_activity_write" => profile.activity_write_gate(true),
            "review_unblock_activity_write" => profile.activity_write_gate(false),
            "start_send" => profile.start_send(job, args),
            "join_send" => profile.join_send(job),
            _ => Err("unknown activity fixture operation".into()),
        }
    }
}

#[test]
#[ignore = "driven by the activity lifecycle matrix runner"]
fn activity_table_bridge() {
    // An ordinary --ignored run must not wait for interactive input.
    if std::env::var_os("GOOSE_ACTIVITY_MATRIX_BRIDGE").is_none() {
        return;
    }
    let genesis = now() as i128 - 120;
    let params = goose_wallet::params_for(NET, &[], Some(genesis)).unwrap();
    let mut bridge = Bridge {
        genesis,
        chain: goose_rules::codec::to_hex(&params.chain_id()),
        profiles: BTreeMap::new(),
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    for line in stdin.lock().lines() {
        let line = line.unwrap();
        let request: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
        let response = match bridge.execute(&request) {
            Ok(result) => json!({"id": request["id"], "ok": true, "result": result}),
            Err(error) => json!({"id": request["id"], "ok": false, "error": error}),
        };
        let mut stdout = stdout.lock();
        // The test harness prints its first status on this line with --nocapture.
        writeln!(stdout, "\nPAYMATRIX {response}").unwrap();
        stdout.flush().unwrap();
        if request["op"] == "quit" {
            break;
        }
    }
}
