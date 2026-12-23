//! What the Explorer tab reads: blocks and sends, decoded from the node's raw blocks into plain answers
//! (`chain.blocks`, `chain.block`, `chain.tx` of UI-CONTRACT.md). Read only: nothing here signs or sends.

use goose_rules::codec::{to_hex, Header, Tx};
use goose_rules::params::Params;
use goose_wallet::{addr, send};
use serde_json::{json, Value};

/// The most blocks one `chain.blocks` look reads (one request each; a node allows 60 at once).
pub const MAX_BLOCKS: u64 = 20;

fn who(a: &goose_rules::hash::Addr) -> String {
    addr::encode(a)
}

fn tx_view(p: &Params, t: &Tx, height: u64, block: &str) -> Value {
    let id = to_hex(&t.txid(p));
    match t {
        Tx::Send(s) => json!({"id": id, "kind": "send", "from": who(&s.from), "to": who(&s.to),
            "amount_goose": send::show_amount(s.amount, p.coin), "fee_goose": send::show_amount(s.fee, p.coin),
            "height": height, "block": block}),
        // an entry of the chain's own (the science oracle keys): no amount, no sender
        Tx::OracleSet(_) => json!({"id": id, "kind": "admin", "from": null, "to": null,
            "amount_goose": "0", "fee_goose": "0", "height": height, "block": block}),
    }
}

fn head(p: &Params, id: &str, h: &Header, txs: usize) -> serde_json::Map<String, Value> {
    let _ = p;
    let mut o = serde_json::Map::new();
    o.insert("id".into(), json!(id));
    o.insert("height".into(), json!(h.height));
    o.insert("time".into(), json!(h.time));
    o.insert("miner".into(), json!(who(&h.miner)));
    o.insert("tx_count".into(), json!(txs));
    o
}

/// The first block of the chain (the genesis): it is made by the rules, not mined, so it has no bytes to read.
pub fn genesis(p: &Params, detail: bool) -> Value {
    let mut o = serde_json::Map::new();
    o.insert("id".into(), json!(to_hex(&p.chain_id())));
    o.insert("height".into(), json!(p.genesis_height));
    o.insert("time".into(), json!(p.genesis_time));
    o.insert("miner".into(), Value::Null);
    o.insert("tx_count".into(), json!(0));
    if detail {
        o.insert("prev".into(), Value::Null);
        o.insert("confirmations".into(), Value::Null);
        o.insert("size_bytes".into(), json!(0));
        o.insert("txs".into(), json!([]));
    }
    Value::Object(o)
}

/// A block read from the node's bytes, with the node's word checked: the sends in the body are the ones the
/// header names (`body_root`), and the block is at `height` when one is given. The block's own id is the
/// caller's to check, where an id was asked for. `summary`, `detail` and `find_tx` take bytes read this way.
pub fn read(p: &Params, bytes: &[u8], height: Option<u64>) -> Result<(Header, goose_rules::codec::Body), String> {
    let (h, body) =
        goose_rules::block::decode_block(p, bytes).map_err(|_| "the node's block does not read".to_string())?;
    if height.is_some_and(|want| want != h.height) {
        return Err("the node gave a block that is not the one asked for".into());
    }
    if goose_rules::codec::body_root(p, &body) != h.body_root {
        return Err("the node's block holds other sends than its header names".into());
    }
    Ok((h, body))
}

/// One line of the block list.
pub fn summary(p: &Params, id: &str, bytes: &[u8]) -> Result<Value, String> {
    let (h, body) =
        goose_rules::block::decode_block(p, bytes).map_err(|_| "the node's block does not read".to_string())?;
    Ok(Value::Object(head(p, id, &h, body.txs.len())))
}

/// One block with its sends.
pub fn detail(p: &Params, id: &str, bytes: &[u8], confirmations: u64) -> Result<Value, String> {
    let (h, body) =
        goose_rules::block::decode_block(p, bytes).map_err(|_| "the node's block does not read".to_string())?;
    let mut o = head(p, id, &h, body.txs.len());
    o.insert("prev".into(), json!(to_hex(&h.prev)));
    o.insert("confirmations".into(), json!(confirmations));
    o.insert("size_bytes".into(), json!(bytes.len()));
    o.insert(
        "txs".into(),
        Value::Array(body.txs.iter().map(|t| tx_view(p, t, h.height, id)).collect()),
    );
    Ok(Value::Object(o))
}

/// One send, found in its block by its id.
pub fn find_tx(p: &Params, block_id: &str, bytes: &[u8], tx_id: &str, confirmations: u64) -> Result<Value, String> {
    let (h, body) =
        goose_rules::block::decode_block(p, bytes).map_err(|_| "the node's block does not read".to_string())?;
    let t = body
        .txs
        .iter()
        .find(|t| to_hex(&t.txid(p)) == tx_id)
        .ok_or("the block the node named does not hold this send")?;
    let mut v = tx_view(p, t, h.height, block_id);
    v["time"] = json!(h.time);
    v["confirmations"] = json!(confirmations);
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use goose_rules::codec::{Body, Send, PK_LEN, SIG_LEN};

    fn params() -> Params {
        goose_wallet::params_for("goosecoin-3-test", &[], Some(1_700_000_000)).unwrap()
    }

    fn block(p: &Params) -> Vec<u8> {
        let send = Tx::Send(Send {
            from: [1; 32],
            to: [2; 32],
            amount: p.coin * 3 / 2,
            fee: p.coin / 100,
            nonce: 0,
            pk: Some(vec![7; PK_LEN]),
            sig: vec![9; SIG_LEN],
        });
        let body = Body::new(vec![([3; 32], 1)], vec![], vec![send]);
        let hdr = Header {
            version: 1,
            height: 12,
            prev: [4; 32],
            time: 1_700_000_360,
            target: [255; 32],
            miner: [3; 32],
            body_root: goose_rules::codec::body_root(p, &body),
            state_root: [0; 32],
            extranonce: 0,
            nonce: 0,
        };
        let mut b = hdr.encode().to_vec();
        b.extend(body.encode());
        b
    }

    #[test]
    fn a_block_reads_as_a_line_and_as_a_page_with_its_send() {
        let p = params();
        let b = block(&p);
        let s = summary(&p, "ab", &b).unwrap();
        assert_eq!(
            (s["height"].as_u64(), s["tx_count"].as_u64(), s["time"].as_u64()),
            (Some(12), Some(1), Some(1_700_000_360))
        );
        let d = detail(&p, "ab", &b, 5).unwrap();
        assert_eq!(d["confirmations"], 5);
        let t = &d["txs"][0];
        assert_eq!(
            (t["kind"].as_str(), t["amount_goose"].as_str(), t["fee_goose"].as_str()),
            (Some("send"), Some("1.5"), Some("0.01"))
        );
        assert!(t["to"].as_str().unwrap().starts_with("goose1"));
        let id = t["id"].as_str().unwrap().to_string();
        let one = find_tx(&p, "ab", &b, &id, 5).unwrap();
        assert_eq!(
            (one["height"].as_u64(), one["time"].as_u64()),
            (Some(12), Some(1_700_000_360))
        );
        assert!(find_tx(&p, "ab", &b, &"0".repeat(64), 5).is_err());
    }

    #[test]
    fn a_block_that_does_not_read_is_an_error_not_a_crash() {
        assert!(summary(&params(), "ab", &[1, 2, 3]).is_err());
    }

    #[test]
    fn a_good_block_reads_and_a_wrong_height_is_refused() {
        let p = params();
        let b = block(&p);
        assert_eq!(read(&p, &b, None).unwrap().0.height, 12);
        assert_eq!(read(&p, &b, Some(12)).unwrap().0.height, 12);
        assert!(read(&p, &b, Some(13)).is_err());
    }

    #[test]
    fn a_good_header_with_another_body_is_refused() {
        let p = params();
        let b = block(&p);
        let other = Body::new(vec![([8; 32], 1)], vec![], vec![]);
        let mut spliced = b[..p.header_len()].to_vec();
        spliced.extend(other.encode());
        assert!(read(&p, &spliced, None).is_err());
    }
}
