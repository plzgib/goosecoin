"""The /api/ calls (INTERFACE §3): read-only, open to anyone who can reach the node. What needs
only the tip is built from one value of `core.tip` and does not wait for the core thread."""
from goose3 import codec
from goose3.offer import next_state, send_cost

from . import wire
from .calls import hexs, no_args, read_body, read_query, run
from .jobs import ENTRIES, READS
from .server import Route
from .wire import Refused

U64 = (1 << 64) - 1
RULE_NAMES = ("COIN", "MAX_SUPPLY", "EMISSION_K", "BLOCK_TIME", "RETARGET_WINDOW", "ASERT_HALF_LIFE",
              "DAY_BLOCKS", "MIN_FEE", "HOLD_BLOCKS", "VAULT_DRIP_BLOCKS", "MAX_TXS", "REORG_LIMIT")


def rules_obj(params):
    from goose3.params import REORG_LIMIT
    out = {}
    for n in RULE_NAMES:
        out[n] = str(REORG_LIMIT if n == "REORG_LIMIT" else getattr(params, n))
    return out


def status_obj(ctx):
    tip, v, p = ctx.core.tip, ctx.view, ctx.params
    return {"ok": True, "net_id": p.NET_ID, "chain_id": p.CHAIN_ID.hex(), "height": str(tip.height),
            "tip": tip.id.hex(), "time": str(tip.time), "work": str(tip.work), "ready": ctx.ready_now(v),
            "peers": ctx.peer_count(), "waiting": v.waiting, "agent": ctx.agent, "rules": rules_obj(p),
            "next_reward": str((p.MAX_SUPPLY - tip.state.mined) // p.EMISSION_K),
            "mined": str(tip.state.mined), "alarms": ctx.alarm_words(v)}


def status(ctx, req):
    no_args(req)
    return 200, status_obj(ctx)


def account_obj(state, addr):
    a = state.get(addr)
    pairs = lambda arr: [(arr[i], arr[i + 1]) for i in range(0, len(arr) - 1, 2)]
    d = {"balance": str(a.balance), "nonce": str(a.nonce),
         "has_key": a.pk is not None or a.nonce > 0,
         "vesting": [{"orig": str(x), "left": str(y)} for x, y in pairs(a.vesting)],
         "held": [{"gross": str(x), "release": str(y)} for x, y in pairs(a.held)]}
    sci = state.sci
    uid = sci.by_addr.get(addr)
    u = sci.users.get(uid) if uid is not None else None
    if u is not None:
        d["science"] = {"user_id": str(u.uid), "since": str(u.since), "milli": str(u.milli), "team": str(u.team),
                        "move_to": None if u.move_to == bytes(32) else u.move_to.hex(), "move_at": str(u.move_at)}
    return d


def account(ctx, req):
    a = read_query(ctx, req, {"addr": lambda v, k: wire.hexbytes(v, k, exact=32)})
    d = account_obj(ctx.core.tip.state, a["addr"])
    d["ok"] = True
    return 200, d


def quote(ctx, req):
    a = read_query(ctx, req, {"from": lambda v, k: wire.hexbytes(v, k, exact=32),
                              "amount": lambda v, k: wire.decimal(v, k, 20, U64),
                              "fee": lambda v, k: wire.decimal(v, k, 20, U64)})
    p, tip = ctx.params, ctx.core.tip
    state = next_state(p, tip.state, tip.height)
    total, enough = send_cost(p, state, a["from"], a["amount"], a["fee"])
    # the checks of 02 §5.4 a and b that POST /api/tx would refuse the send for, with the same codes
    code = None
    if not (1 <= a["amount"] <= p.MAX_SUPPLY and a["fee"] <= p.MAX_SUPPLY):
        code = "E_TX_AMOUNT"
    elif a["fee"] < p.MIN_FEE:
        code = "E_TX_FEE"
    elif not enough:
        code = "E_TX_FUNDS"
    d = {"ok": True, "total": str(total), "enough": code is None, "height": str(tip.height + 1)}
    if code is not None:
        d["code"] = code
    return 200, d


def tx_post(ctx, req):
    a = read_body(ctx, req, {"tx": lambda v, k: wire.hexbytes(v, k, maxlen=ctx.lim.BODY_ENTRY // 2)})
    peer = "api:" + req.addr
    res = run(ctx, ENTRIES, lambda core: core.offer_tx(peer, a["tx"], ctx.clock.now()))
    ctx.after(req.addr, res, "tx", a["tx"])
    d = {"ok": res.status in ("accepted", "known"), "status": res.status, "id": hexs(res.id)}
    if res.code:
        d["code"] = res.code
    return 200, d


def waiting(ctx, req):
    no_args(req)
    txs, snap = ctx.waiting_detail(ctx.lim.API_WAITING_MAX)
    return 200, {"ok": True, "txs": txs, "snapshot": snap}


def block(ctx, req):
    a = read_query(ctx, req, [{"height": lambda v, k: wire.decimal(v, k, 19)},
                              {"id": lambda v, k: wire.hexbytes(v, k, exact=32)}])
    tip = ctx.core.tip

    def job(core):
        bid = a.get("id")
        if bid is None:
            bid = core.id_at(a["height"])
        if bid is None or core.status(bid) != "best":
            return None
        b = core.block(bid)
        return None if b is None else (bid, b)

    r = run(ctx, READS, job)
    if r is None:
        raise Refused("not_found", "no such block on the chain", 404)
    bid, b = r
    h = codec.decode_header(bytes(b[:codec.HEADER_LEN])).height
    return 200, {"ok": True, "id": bid.hex(), "height": str(h), "header": b[:codec.HEADER_LEN].hex(),
                 "block": b.hex(), "confirmations": str(max(0, tip.height - h + 1))}


def routes(ctx):
    L = ctx.lim
    return [
        Route("GET", "/api/status", status, cors=True),
        Route("GET", "/api/account", account, cors=True),
        Route("GET", "/api/quote", quote, cors=True),
        Route("POST", "/api/tx", tx_post, L.BODY_ENTRY),
        Route("GET", "/api/waiting", waiting, cors=True),
        Route("GET", "/api/block", block, cors=True),
    ]
