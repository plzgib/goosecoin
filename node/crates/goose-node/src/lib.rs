//! goose-node: the goosecoin-3 node in Rust, ported from the Python reference `chain3/goosenode`.
//!
//! The core ([`core::Core`]) stores, chooses a chain, holds what waits and builds templates. It
//! decides nothing about validity: every verdict comes from `goose-rules`. It has no sockets, no
//! threads and no clock of its own: time enters as `now`, whole seconds. The network layer, the
//! wallets' calls and the pool sit around it (INTERFACE.md).

#![allow(clippy::type_complexity, clippy::too_many_arguments, clippy::result_large_err)]

pub mod addr;
pub mod chainstats;
pub mod core;
pub mod explorer;
pub mod hold;
pub mod limits;
pub mod mine;
pub mod net;
pub mod side;
pub mod states;
pub mod store;
pub mod template;
pub mod testnet;
pub mod tree;
pub mod waiting;

use std::fmt;

use serde_json::{json, Map, Value};

pub use store::Id;

/// A fault of the node itself (never something a peer sent). The store is left as it was.
#[derive(Debug, Clone)]
pub struct Fault(pub String);

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "node fault: {}", self.0)
    }
}

impl std::error::Error for Fault {}

/// Who offered something: a peer's address, or None for the node's own caller.
pub type Peer = Option<String>;

pub fn hex(b: &[u8]) -> String {
    goose_rules::codec::to_hex(b)
}

/// Something the core tells the layers around it (a new tip, an alarm, ...).
#[derive(Clone, Debug)]
pub struct Event {
    pub kind: String,
    pub data: Vec<(String, Value)>,
}

impl Event {
    pub fn new(kind: &str) -> Event {
        Event {
            kind: kind.into(),
            data: Vec::new(),
        }
    }

    pub fn with(mut self, k: &str, v: impl Into<Value>) -> Event {
        self.data.push((k.into(), v.into()));
        self
    }

    pub fn with_id(self, k: &str, id: &[u8]) -> Event {
        self.with(k, hex(id))
    }

    pub fn get(&self, k: &str) -> Option<&Value> {
        self.data.iter().find(|(x, _)| x == k).map(|(_, v)| v)
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("kind".into(), json!(self.kind));
        let mut d = self.data.clone();
        d.sort_by(|a, b| a.0.cmp(&b.0));
        for (k, v) in d {
            m.insert(k, v);
        }
        Value::Object(m)
    }
}

/// What a call of the core answers. `status` is one of the words listed at the top of core.rs.
#[derive(Clone, Debug, Default)]
pub struct Res {
    pub status: &'static str,
    pub code: Option<String>,
    pub id: Option<Id>,
    pub penalty: u32,
    pub relay: bool,
    pub want: Vec<Id>,
    pub events: Vec<Event>,
    pub items: Vec<Res>,
    /// the offer made the node do work that costs its sender no points (07 §5): a proof of work in
    /// the version probe that failed. The node slows such a sender down instead.
    pub costly: bool,
    /// how many headers this offer stored: each one the core did not hold before, once
    pub fresh: usize,
}

impl Res {
    pub fn new(status: &'static str) -> Res {
        Res {
            status,
            ..Default::default()
        }
    }

    pub fn code(mut self, c: impl Into<String>) -> Res {
        self.code = Some(c.into());
        self
    }

    pub fn id(mut self, id: Id) -> Res {
        self.id = Some(id);
        self
    }

    pub fn penalty(mut self, n: u32) -> Res {
        self.penalty = n;
        self
    }

    pub fn relay(mut self, r: bool) -> Res {
        self.relay = r;
        self
    }

    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        m.insert("status".into(), json!(self.status));
        m.insert(
            "code".into(),
            self.code.clone().map(Value::String).unwrap_or(Value::Null),
        );
        m.insert(
            "id".into(),
            self.id.map(|i| Value::String(hex(&i))).unwrap_or(Value::Null),
        );
        m.insert("penalty".into(), json!(self.penalty));
        m.insert("relay".into(), json!(self.relay));
        m.insert(
            "events".into(),
            Value::Array(self.events.iter().map(|e| e.to_json()).collect()),
        );
        if !self.want.is_empty() {
            m.insert(
                "want".into(),
                Value::Array(self.want.iter().map(|w| json!(hex(w))).collect()),
            );
        }
        if !self.items.is_empty() {
            m.insert(
                "items".into(),
                Value::Array(self.items.iter().map(|i| i.to_json()).collect()),
            );
        }
        Value::Object(m)
    }
}
