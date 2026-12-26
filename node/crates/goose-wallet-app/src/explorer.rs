//! What the Explorer tab reads: blocks and sends, decoded from the node's raw blocks into plain answers
//! (`chain.blocks`, `chain.block`, `chain.tx`, `chain.address` of UI-CONTRACT.md), the node's own totals (`chain.stats`),
//! and what an explorer server says (`explorer.read`), checked and cut down to the shapes it is known to have. Read only: nothing here signs or sends.

use goose_rules::codec::{to_hex, Header, Tx};
use goose_rules::hash::{Addr, BURN, POOL, VAULT};
use goose_rules::params::Params;
use goose_wallet::{addr, send};
use serde_json::{json, Map, Value};

/// The most blocks one `chain.blocks` look reads (one request each; a node allows 60 at once).
pub const MAX_BLOCKS: u64 = 20;
/// The sends that fill a page of `chain.address`, and the most blocks it reads for one.
pub const ADDRESS_PAGE: usize = 25;

fn who(a: &Addr) -> String {
    addr::encode(a)
}

/// What the chain itself calls an address: its own accounts, and the dev wallet where the network pays it a share.
pub fn name(p: &Params, a: &Addr) -> Option<&'static str> {
    match *a {
        BURN => Some("burn"),
        POOL => Some("pool"),
        VAULT => Some("vault"),
        a if p.dev_share && a == p.dev_addr => Some("dev"),
        _ => None,
    }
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

fn head(p: &Params, id: &str, h: &Header, txs: usize) -> Map<String, Value> {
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
        o.insert("split".into(), json!([]));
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
    // who shares the miners' part of the reward, each by its weight; empty: all of it is the miner's
    let split = body.split.iter().map(|(a, w)| json!({"address": who(a), "weight": w}));
    o.insert("split".into(), split.collect());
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
    let at = body
        .txs
        .iter()
        .position(|t| to_hex(&t.txid(p)) == tx_id)
        .ok_or("the block the node named does not hold this send")?;
    let mut v = tx_view(p, &body.txs[at], h.height, block_id);
    v["time"] = json!(h.time);
    v["confirmations"] = json!(confirmations);
    v["place"] = json!(at + 1);
    v["tx_count"] = json!(body.txs.len());
    Ok(v)
}

/// The sends of a block from or to `a`, the last one first.
pub fn sends_of(p: &Params, id: &str, bytes: &[u8], a: &Addr, confirmations: u64) -> Result<Vec<Value>, String> {
    let (h, body) = read(p, bytes, None)?;
    let of = |t: &&Tx| matches!(t, Tx::Send(s) if s.from == *a || s.to == *a);
    Ok(body
        .txs
        .iter()
        .rev()
        .filter(of)
        .map(|t| {
            let mut v = tx_view(p, t, h.height, id);
            v["time"] = json!(h.time);
            v["confirmations"] = json!(confirmations);
            v
        })
        .collect())
}

/// The calls of an explorer server (`goosenode --explorer`, INTERFACE.md §3): the name | what it is asked with ("?": may
/// be left out) | what its answer holds; after a colon, what each row of a list holds. web/src/reads.js has the same lines.
const CALLS: [&str; 9] = [
    "overview||height id time tip mined burned circulating max_supply next_reward holders addresses sends sent fees fees_burned fees_to_pool",
    "address|addr|height addr name balance locked_pool locked_vault sends_out sends_in sent received fees mined blocks_mined science_pool science_vault unlocked first last first_from",
    "history|addr kind? before?|height addr next lines:kind,height,time,amount,id?,from?,to?,fee?,day?,blocks?",
    "days|addr?|height addr? days:day,sent,fees,mined,blocks?,sends?,burned?,active?,new?,hashes?,science?,balance?,received?,unlocked?",
    "blocks|before?|height next blocks:height,id,time,miner,pool,paid,sends,size,reward,fees",
    "block|height|height id reward to_pool to_vault fees fees_burned fees_to_pool granted_pool granted_vault miners:addr,amount",
    "sends|before?|height next sends:id,height,time,from,to,amount,fee",
    "top||height top:addr,name,balance,locked,share",
    "waiting|addr?|height sends:id,from,to,amount,fee",
];
const KINDS: [&str; 5] = ["all", "in", "out", "mined", "science"];
const LINES: [&str; 11] = ["in", "out", "mined", "pool", "vault", "unlocked", "reward", "fees", "paid", "send", "science"];
const UNREAD: &str = "the explorer server's answer does not read";

fn digits(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

/// The named fields of one object, each checked by what it is; anything else in it is left behind.
fn shaped(o: &Value, fields: &str, by: char) -> Option<Value> {
    let mut out = serde_json::Map::new();
    for f in fields.split(by) {
        let (name, rows) = f.split_once(':').unwrap_or((f, ""));
        let (name, may) = (name.trim_end_matches('?'), name.ends_with('?'));
        let v = match o.as_object()?.get(name) {
            None if may => continue,
            None => return None,
            Some(v) if !rows.is_empty() => {
                Value::Array(v.as_array().filter(|a| a.len() <= 1024)?.iter().map(|r| shaped(r, rows, ',')).collect::<Option<_>>()?)
            }
            Some(v) if !fits(name, v) => return None,
            Some(v) if v.is_object() => shaped(v, if name == "first_from" { "kind addr? id?" } else { "height time" }, ' ')?,
            Some(v) => v.clone(),
        };
        out.insert(name.into(), v);
    }
    Some(Value::Object(out))
}

fn fits(name: &str, v: &Value) -> bool {
    let text = |ok: &dyn Fn(&str) -> bool| v.as_str().is_some_and(ok);
    match name {
        "first" | "last" | "first_from" => v.is_null() || v.is_object(),
        "next" => v.is_null() || text(&|s| digits(s, 30)),
        "name" => v.is_null() || text(&|s| ["pool", "vault", "burn", "dev"].contains(&s)),
        "kind" => text(&|s| LINES.contains(&s)),
        "pool" => v.is_boolean(),
        "id" => text(&|s| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))),
        "addr" | "from" | "to" | "miner" => text(&|s| addr::decode(s).is_some_and(|a| who(&a) == s)),
        "share" => text(&|s| s.split_once('.').is_some_and(|(a, b)| digits(a, 3) && digits(b, 4) && b.len() == 4)),
        _ => text(&|s| digits(s, 30)),
    }
}

/// `chain.stats`: the chain's totals from `/api/status` (`st`) and today's from `/api/stats` (`day`), only where the sums
/// hold. The hash rate is what finds a block as hard as the newest one (`tip`, its bytes) once every block time.
pub fn stats(p: &Params, height: u64, st: &Map<String, Value>, tip: Option<&[u8]>, day: Option<&Map<String, Value>>) -> Result<Value, String> {
    let units = |o: &Map<String, Value>, k: &str| o.get(k)?.as_str()?.parse::<u64>().ok();
    let goose = |v| send::show_amount(v, p.coin);
    let (mined, next) = units(st, "mined")
        .zip(units(st, "next_reward"))
        .filter(|(m, n)| p.max_supply.checked_sub(*m).is_some_and(|left| *n == left / p.emission_k))
        .ok_or("the node's totals don't add up")?;
    let hashrate = match tip {
        Some(b) => {
            let work = goose_rules::pow::work_of_target(&goose_rules::bigint::U512::from_be32(&read(p, b, None)?.0.target));
            work.divrem_u64(p.block_time).0.to_decimal().parse::<u64>().ok()
        }
        None => None,
    };
    let today = day.and_then(|d| {
        let n = |k| units(d, k);
        let (all, burned) = (n("mined").filter(|m| *m <= p.max_supply)?, n("burned_all")?);
        if n("circulating")? != all.checked_sub(burned)? {
            return None;
        }
        Some((goose(burned), json!({"complete": d.get("complete") == Some(&json!(true)), "sends": n("txs_today")?,
            "sent_goose": goose(n("sent_today")?), "fees_goose": goose(n("fees_today")?), "burned_goose": goose(n("burned_today")?)})))
    });
    let (burned, today) = today.unzip();
    Ok(json!({"height": height, "hashrate": hashrate, "mined_goose": goose(mined), "max_goose": goose(p.max_supply),
        "next_reward_goose": goose(next), "burned_goose": burned, "today": today}))
}

/// `explorer.read`: one of [`CALLS`], asked of an explorer server by `ask` (path -> status and the JSON object, if it
/// was one). `{off: true}` when the server has no such calls; words when it is down, not ready or does not read.
pub fn read_server(a: &Value, ask: impl FnOnce(&str) -> Result<(u16, Option<Value>), String>) -> Result<Value, String> {
    let calls: Vec<Vec<&str>> = CALLS.iter().map(|c| c.split('|').collect()).collect();
    let names = || calls.iter().map(|c| c[0]).collect::<Vec<_>>().join(", ");
    let call = calls.iter().find(|c| a["what"] == c[0]).ok_or_else(|| format!("what is one of {}", names()))?;
    let what = call[0];
    let takes = || call[1].split(' ').filter(|k| !k.is_empty());
    let mut args = std::collections::BTreeMap::new();
    for (k, v) in a.as_object().into_iter().flatten().filter(|(k, v)| *k != "what" && !v.is_null()) {
        if !takes().any(|t| t.trim_end_matches('?') == k) {
            return Err(format!("{what} takes no {k}"));
        }
        let text = v.as_str().map_or_else(|| v.to_string(), str::to_string);
        let good = match k.as_str() {
            "addr" => who(&crate::backend::goose1(&text)?),
            "kind" if KINDS.contains(&text.as_str()) => text,
            "kind" => return Err(format!("kind is one of {}", KINDS.join(", "))),
            _ if digits(&text, 19) => text,
            _ => return Err(format!("{k} is a whole number")),
        };
        args.insert(k.as_str(), good);
    }
    if let Some(k) = takes().find(|k| !k.ends_with('?') && !args.contains_key(k)) {
        return Err(format!("{k} is missing"));
    }
    let query: Vec<String> = args.iter().map(|(k, v)| format!("{k}={v}")).collect();
    let (status, o) = ask(&format!("/api/explorer/{what}{}{}", if query.is_empty() { "" } else { "?" }, query.join("&")))?;
    match (status, o.as_ref().and_then(|o| o["error"].as_str())) {
        (404, _) if what == "block" => return Err("the explorer server has no such block".into()),
        (404, _) => return Ok(json!({"off": true})),
        (200, _) => {}
        // every argument was checked: only the place of a page that was opened too long ago is refused
        (400, Some("bad_request")) => return Err("this page of the list is too old: open its first page".into()),
        (_, Some("not_ready")) => return Err("the explorer server is still reading the chain".into()),
        (_, Some("explorer_stopped")) => return Err("the explorer server stopped: its own check of the numbers failed".into()),
        _ => return Err("the explorer server is busy: try again in a moment".into()),
    }
    let out = o.filter(|o| o["ok"] == true).and_then(|o| shaped(&o, call[2], ' ')).ok_or(UNREAD)?;
    // about something else than was asked
    if ((what == "days" || out.get("addr").is_some()) && out["addr"].as_str() != args.get("addr").map(String::as_str))
        || (what == "block" && out["height"] != args["height"])
    {
        return Err(UNREAD.into());
    }
    Ok(out)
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
        assert_eq!((one["place"].as_u64(), one["tx_count"].as_u64()), (Some(1), Some(1)));
        assert!(find_tx(&p, "ab", &b, &"0".repeat(64), 5).is_err());
        assert_eq!(d["split"], json!([{"address": who(&[3; 32]), "weight": 1}]));
    }

    // the same numbers as web/tests/test_reads.mjs
    #[test]
    fn the_chains_totals_are_told_only_where_they_add_up() {
        let p = params();
        let map = |v: Value| v.as_object().unwrap().clone();
        let st = map(json!({"mined": "7881415783460", "next_reward": "218063185"}));
        let day = json!({"complete": true, "mined": "7881415783460", "burned_all": "2549302117906", "circulating": "5332113665554",
            "txs_today": "319", "sent_today": "388959437144", "fees_today": "319015922", "burned_today": "31499676452"});
        // a target of 256 in its first two bytes: 2^256 / (2^248 + 1) = 255 hashes a block
        let mut tip = block(&p);
        tip[50..82].copy_from_slice(&{ let mut t = [0; 32]; t[0] = 1; t });
        let got = stats(&p, 12, &st, Some(&tip), Some(&map(day.clone()))).unwrap();
        assert_eq!(got, json!({"height": 12, "hashrate": 255 / p.block_time, "mined_goose": "78814.1578346", "max_goose": "10000000",
            "next_reward_goose": "2.18063185", "burned_goose": "25493.02117906", "today": {"complete": true, "sends": 319,
            "sent_goose": "3889.59437144", "fees_goose": "3.19015922", "burned_goose": "314.99676452"}}));
        // a day that does not add up, or is not all there, is not told; the rest is
        for (k, v) in [("circulating", json!("5332113665555")), ("burned_all", json!("9999999999999")), ("txs_today", json!(319)), ("sent_today", json!("-1"))] {
            let mut d = map(day.clone());
            d.insert(k.into(), v);
            let s = stats(&p, 12, &st, None, Some(&d)).unwrap();
            assert_eq!((&s["burned_goose"], &s["today"], &s["hashrate"], &s["mined_goose"]), (&Value::Null, &Value::Null, &Value::Null, &json!("78814.1578346")), "{k}");
        }
        for (k, v) in [("mined", "7881415783461000"), ("next_reward", "218063186"), ("next_reward", "x")] {
            let mut s = st.clone();
            s.insert(k.into(), json!(v));
            assert_eq!(stats(&p, 12, &s, None, None), Err("the node's totals don't add up".into()));
        }
    }

    #[test]
    fn an_address_gets_only_its_own_sends_of_a_block() {
        let p = params();
        let b = block(&p);
        for side in [[1; 32], [2; 32]] {
            let got = sends_of(&p, "ab", &b, &side, 5).unwrap();
            assert_eq!(got.len(), 1);
            assert_eq!(
                (got[0]["time"].as_u64(), got[0]["confirmations"].as_u64()),
                (Some(1_700_000_360), Some(5))
            );
        }
        // the miner of the block and a member of its split sent nothing
        assert!(sends_of(&p, "ab", &b, &[3; 32], 5).unwrap().is_empty());
    }

    #[test]
    fn the_chains_own_addresses_have_names_and_the_dev_wallet_only_where_it_has_a_share() {
        let mut p = params();
        assert_eq!(
            [BURN, POOL, VAULT, [9; 32]].map(|a| name(&p, &a)),
            [Some("burn"), Some("pool"), Some("vault"), None]
        );
        p.dev_share = true;
        assert_eq!(name(&p, &p.dev_addr), Some("dev"));
        p.dev_share = false;
        assert_eq!(name(&p, &p.dev_addr), None);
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

    /// The real answers of an explorer server (cut short), shared with the browser's tests.
    fn real(name: &str) -> Value {
        let all: Value = serde_json::from_str(include_str!("../../../../web/tests/vectors/explorer.json")).unwrap();
        all[name].clone()
    }

    #[test]
    fn an_explorer_servers_answers_come_through_and_a_wrong_value_does_not() {
        let a = real("address")["addr"].clone();
        for (what, name, more) in [
            ("overview", "overview", json!({})),
            ("address", "address", json!({"addr": a})),
            ("history", "history", json!({"addr": a, "kind": "all"})),
            ("history", "history-science", json!({"addr": a, "kind": "science", "before": "37641060352"})),
            ("days", "days", json!({})),
            ("days", "days-address", json!({"addr": a})),
            ("blocks", "blocks", json!({"before": 36001})),
            ("block", "block-split", json!({"height": 36000})),
            ("sends", "sends", json!({"before": null})),
            ("top", "top", json!({})),
            ("waiting", "waiting", json!({})),
        ] {
            let mut args = more.clone();
            args["what"] = json!(what);
            let mut whole = real(name);
            assert_eq!(read_server(&args, |_| Ok((200, Some(whole.clone())))).map(|mut v| { v["ok"] = json!(true); v }), Ok(whole.clone()), "{name}");
            whole["height"] = json!("<b>");
            assert_eq!(read_server(&args, |_| Ok((200, Some(whole)))), Err(UNREAD.into()), "{name}");
        }
        let mut top = real("top");
        // an address counts only as it is written, letter for letter
        for addr in ["goose1<img>".to_string(), format!(" {}", a.as_str().unwrap()), "02".repeat(32)] {
            top["top"][0]["addr"] = json!(addr);
            assert_eq!(read_server(&json!({"what": "top"}), |_| Ok((200, Some(top.clone())))), Err(UNREAD.into()));
        }
        let old = read_server(&json!({"what": "sends", "before": 5}), |_| Ok((400, Some(json!({"error": "bad_request"})))));
        assert_eq!(old, Err("this page of the list is too old: open its first page".into()));
        assert_eq!(read_server(&json!({"what": "block", "height": 5}), |_| Ok((200, Some(real("block-split"))))), Err(UNREAD.into()));
        let mut more = real("overview");
        more["html"] = json!("<b>");
        assert_eq!(read_server(&json!({"what": "overview"}), |_| Ok((200, Some(more)))).unwrap().get("html"), None);
    }

    #[test]
    fn an_explorer_server_is_asked_only_what_the_table_allows() {
        let a = real("address")["addr"].clone();
        for (args, says) in [
            (json!({"what": "../status"}), "what is one of"),
            (json!({}), "what is one of"),
            (json!({"what": "top", "addr": a}), "top takes no addr"),
            (json!({"what": "address"}), "addr is missing"),
            (json!({"what": "address", "addr": "goose1x&kind=in"}), "typo"),
            (json!({"what": "address", "addr": "02".repeat(32)}), "starts with goose1"),
            (json!({"what": "history", "addr": a, "kind": "pool"}), "kind is one of"),
            (json!({"what": "sends", "before": "5&x=1"}), "whole number"),
            (json!({"what": "sends", "before": -1}), "whole number"),
            (json!({"what": "block", "height": 1.5}), "whole number"),
        ] {
            let e = read_server(&args, |p| panic!("{p} was asked")).unwrap_err();
            assert!(e.contains(says), "{args}: {e}");
        }
        let path = |args: Value| {
            let mut seen = String::new();
            let r = read_server(&args, |p| { seen = p.into(); Ok((404, None)) });
            (seen, r)
        };
        let (p, r) = path(json!({"what": "history", "addr": a, "kind": "in", "before": "7"}));
        assert_eq!((p, r), (format!("/api/explorer/history?addr={}&before=7&kind=in", a.as_str().unwrap()), Ok(json!({"off": true}))));
        assert_eq!(path(json!({"what": "block", "height": 9})), ("/api/explorer/block?height=9".into(), Err("the explorer server has no such block".into())));
    }
}
