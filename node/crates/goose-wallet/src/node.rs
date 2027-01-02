//! The node's wallet calls (INTERFACE §3), with the checks a wallet makes before it trusts an answer:
//! the node is on the wallet's chain (its CHAIN_ID), and numbers are decimal strings.

use goose_node::net::client::fetch;
use goose_node::net::limits::NetLimits;
use goose_node::net::wire::peer_address;
use goose_rules::hash::{Addr, Hash};
use goose_rules::params::Params;
use serde_json::{json, Map, Value};

pub struct NodeClient {
    scheme: String,
    host: String,
    port: u16,
    lim: NetLimits,
    chain_id: Hash,
}

pub struct Account {
    pub balance: u64,
    pub nonce: u64,
    pub raw: Map<String, Value>,
}

pub enum CallError {
    NoAnswer(String),
    InvalidAnswer(String),
    Refused { status: u16, code: String },
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoAnswer(detail) | Self::InvalidAnswer(detail) => write!(f, "the node did not answer: {detail}"),
            Self::Refused { code, .. } => write!(f, "the node refused: {code}"),
        }
    }
}

fn num(o: &Map<String, Value>, k: &str) -> Result<u64, String> {
    o.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 20 && s.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("the node's answer has no number {k}"))
}

impl NodeClient {
    pub fn new(url: &str, p: &Params) -> Result<NodeClient, String> {
        let (scheme, host, port) =
            peer_address(url).ok_or(format!("{url:?} is not an address like https://host:port"))?;
        Ok(NodeClient {
            scheme,
            host,
            port,
            lim: NetLimits::default(),
            chain_id: p.chain_id(),
        })
    }

    /// Any call on the node (or its pool, /pool/): the answer object when the status is 200.
    pub fn call(&self, method: &str, target: &str, body: Option<&Value>) -> Result<Map<String, Value>, String> {
        self.call_with_status(method, target, body).map_err(|error| error.to_string())
    }

    pub fn call_with_status(&self, method: &str, target: &str, body: Option<&Value>) -> Result<Map<String, Value>, CallError> {
        let (st, obj, _) = fetch(
            &self.scheme,
            &self.host,
            self.port,
            method,
            target,
            body,
            1 << 20,
            false,
            &self.lim,
        )
        .map_err(|e| {
            if e.kind == "bad_answer" {
                CallError::InvalidAnswer(e.to_string())
            } else {
                CallError::NoAnswer(e.to_string())
            }
        })?;
        if st != 200 {
            // only the node's short code is passed on (letters, digits, "_"; 32 at most), never its free text:
            // what a node or pool writes must not show on the wallet's screens in the wallet's voice
            return Err(CallError::Refused { status: st, code: refusal_code(obj.get("error")) });
        }
        Ok(obj)
    }

    /// /api/status, after checking that the node is on this wallet's chain.
    pub fn status(&self) -> Result<Map<String, Value>, String> {
        let s = self.call("GET", "/api/status", None)?;
        if s.get("chain_id").and_then(Value::as_str) != Some(&goose_rules::codec::to_hex(&self.chain_id)) {
            return Err("this node is on another chain: its CHAIN_ID is not this wallet's".into());
        }
        Ok(s)
    }

    pub fn account(&self, a: &Addr) -> Result<Account, String> {
        let raw = self.call(
            "GET",
            &format!("/api/account?addr={}", goose_rules::codec::to_hex(a)),
            None,
        )?;
        Ok(Account {
            balance: num(&raw, "balance")?,
            nonce: num(&raw, "nonce")?,
            raw,
        })
    }

    /// The block at this height on the node's chain: None when the node has none there.
    pub fn block_at(&self, height: u64) -> Result<Option<Vec<u8>>, String> {
        match self.call("GET", &format!("/api/block?height={height}"), None) {
            Ok(o) => {
                let h = o.get("block").and_then(Value::as_str).ok_or("the node's answer has no block")?;
                Ok(Some(goose_rules::codec::from_hex(h).map_err(|_| "the node's block is not hex".to_string())?))
            }
            Err(e) if e.contains("not_found") => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn quote(&self, from: &Addr, amount: u64, fee: u64) -> Result<Map<String, Value>, String> {
        self.call(
            "GET",
            &format!(
                "/api/quote?from={}&amount={amount}&fee={fee}",
                goose_rules::codec::to_hex(from)
            ),
            None,
        )
    }

    pub fn post_tx(&self, tx: &[u8]) -> Result<Map<String, Value>, String> {
        self.call("POST", "/api/tx", Some(&json!({"tx": goose_rules::codec::to_hex(tx)})))
    }
}

/// A node's error code as the wallet passes it on: letters, digits and "_" only, 32 at most ("?" for none).
pub fn refusal_code(v: Option<&Value>) -> String {
    let c: String = v
        .and_then(Value::as_str)
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
        .take(32)
        .collect();
    if c.is_empty() {
        "?".into()
    } else {
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_short_code_of_a_refusal_is_passed_on() {
        assert_eq!(refusal_code(Some(&json!("E_TX_NONCE"))), "E_TX_NONCE");
        assert_eq!(
            refusal_code(Some(&json!("not found <b>go to evil.example</b>\nnow"))),
            "notfoundbgotoevilexamplebnow"
        );
        assert_eq!(refusal_code(Some(&json!("x".repeat(500)))).len(), 32);
        assert_eq!(refusal_code(Some(&json!(7))), "?");
        assert_eq!(refusal_code(None), "?");
    }
}
