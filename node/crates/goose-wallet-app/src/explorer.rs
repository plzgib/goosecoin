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

/// Decodes a block and verifies that its body matches `hdr.body_root` (and `hdr.height` when given).
/// Mirrors `web/src/reads.js` so a spliced header+body from an untrusted pool is rejected.
pub fn decode_verified_block(
    p: &Params,
    bytes: &[u8],
    expected_height: Option<u64>,
) -> Result<(Header, goose_rules::codec::Body), String> {
    let (h, body) =
        goose_rules::block::decode_block(p, bytes).map_err(|_| "the node's block does not read".to_string())?;
    if expected_height.is_some_and(|want| h.height != want) {
        return Err("the node gave a block for the wrong height".into());
    }
    if goose_rules::codec::body_root(p, &body) != h.body_root {
        return Err("the node's block body does not match its header".into());
    }
    Ok((h, body))
}

/// One line of the block list.
pub fn summary(p: &Params, id: &str, bytes: &[u8]) -> Result<Value, String> {
    let (h, body) = decode_verified_block(p, bytes, None)?;
    let own_id = to_hex(&goose_rules::codec::block_id(p, &bytes[..p.header_len()]));
    if !own_id.eq_ignore_ascii_case(id) {
        return Err("the node's block id does not match its header".into());
    }
    Ok(Value::Object(head(p, &own_id, &h, body.txs.len())))
}

/// One block with its sends.
pub fn detail(p: &Params, id: &str, bytes: &[u8], confirmations: u64) -> Result<Value, String> {
    let (h, body) = decode_verified_block(p, bytes, None)?;
    let own_id = to_hex(&goose_rules::codec::block_id(p, &bytes[..p.header_len()]));
    if !own_id.eq_ignore_ascii_case(id) {
        return Err("the node's block id does not match its header".into());
    }
    let mut o = head(p, &own_id, &h, body.txs.len());
    o.insert("prev".into(), json!(to_hex(&h.prev)));
    o.insert("confirmations".into(), json!(confirmations));
    o.insert("size_bytes".into(), json!(bytes.len()));
    o.insert(
        "txs".into(),
        Value::Array(body.txs.iter().map(|t| tx_view(p, t, h.height, &own_id)).collect()),
    );
    Ok(Value::Object(o))
}

/// One send, found in its block by its id.
pub fn find_tx(p: &Params, block_id: &str, bytes: &[u8], tx_id: &str, confirmations: u64) -> Result<Value, String> {
    let (h, body) = decode_verified_block(p, bytes, None)?;
    let own_id = to_hex(&goose_rules::codec::block_id(p, &bytes[..p.header_len()]));
    if !own_id.eq_ignore_ascii_case(block_id) {
        return Err("the node's block id does not match its header".into());
    }
    let t = body
        .txs
        .iter()
        .find(|t| to_hex(&t.txid(p)) == tx_id)
        .ok_or("the block the node named does not hold this send")?;
    let mut v = tx_view(p, t, h.height, &own_id);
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
        let bid = to_hex(&goose_rules::codec::block_id(&p, &b[..p.header_len()]));
        let s = summary(&p, &bid, &b).unwrap();
        assert_eq!(
            (s["height"].as_u64(), s["tx_count"].as_u64(), s["time"].as_u64()),
            (Some(12), Some(1), Some(1_700_000_360))
        );
        let d = detail(&p, &bid, &b, 5).unwrap();
        assert_eq!(d["confirmations"], 5);
        let t = &d["txs"][0];
        assert_eq!(
            (t["kind"].as_str(), t["amount_goose"].as_str(), t["fee_goose"].as_str()),
            (Some("send"), Some("1.5"), Some("0.01"))
        );
        assert!(t["to"].as_str().unwrap().starts_with("goose1"));
        let id = t["id"].as_str().unwrap().to_string();
        let one = find_tx(&p, &bid, &b, &id, 5).unwrap();
        assert_eq!(
            (one["height"].as_u64(), one["time"].as_u64()),
            (Some(12), Some(1_700_000_360))
        );
        assert!(find_tx(&p, &bid, &b, &"0".repeat(64), 5).is_err());
        assert!(summary(&p, &"0".repeat(64), &b).is_err(), "mismatched block id must be rejected");
    }

    #[test]
    fn a_block_that_does_not_read_is_an_error_not_a_crash() {
        assert!(summary(&params(), "ab", &[1, 2, 3]).is_err());
    }

    #[test]
    fn spliced_body_with_mismatched_body_root_is_rejected() {
        let p = params();
        let good = block(&p);
        let bid = to_hex(&goose_rules::codec::block_id(&p, &good[..p.header_len()]));
        // Splice a different body onto the same valid header bytes.
        let fake_body = Body::new(vec![([9; 32], 1)], vec![], vec![]);
        let mut spliced = good[..p.header_len()].to_vec();
        spliced.extend(fake_body.encode());
        assert!(summary(&p, &bid, &spliced).is_err(), "summary must reject mismatched body_root");
        assert!(detail(&p, &bid, &spliced, 1).is_err(), "detail must reject mismatched body_root");
        assert!(
            decode_verified_block(&p, &good, Some(99)).is_err(),
            "height mismatch must be rejected"
        );
    }
}
