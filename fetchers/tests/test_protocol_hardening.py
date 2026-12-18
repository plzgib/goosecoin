"""Regression tests for fetcher protocol hardening across A, B, and C:
- stale proposal / wrong-sender rejection (no signer-copy clobber)
- retained base_height depth and age re-checks
- bounded signature maps with low-sig-first eviction
- C Content-Length truncation parity with A/B
- A/B/bridge no-redirect HTTP safety
"""
import asyncio
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from types import SimpleNamespace
import urllib.error

from fetchers.a import chainview as a_cv, fetcher as a_fet
from fetchers.b import oracle as b_or
from fetchers.c import core as c_core, net as c_net
from fetchers.deploy import rustnode


def test_sig_map_bounded_and_preserves_multi_sig_core_against_spam():
    # Fetcher A: 65 distinct 1-sig spam cores must not evict a 2-sig core and must cap map size.
    fa = a_fet.Fetcher.__new__(a_fet.Fetcher)
    fa.sigs = {}
    fa.finished_cores = set()
    fa.try_finish = lambda c: None
    hot = b"hot-core"
    fa.add_sig(hot, 0, b"s0")
    fa.add_sig(hot, 1, b"s1")
    for i in range(70):
        fa.add_sig(b"spam-%03d" % i, 2, b"sx")
    assert hot in fa.sigs and len(fa.sigs[hot]) == 2, "A must preserve higher-sig core"
    assert len(fa.sigs) <= 64, "A sigs map must stay bounded"

    # Fetcher B: same invariant.
    fb = b_or.Oracle.__new__(b_or.Oracle)
    fb.sigs = {}
    fb.finished = {}
    fb.chain = SimpleNamespace(oracles=lambda: (3, [b"k"] * 3))
    fb._add_sig(hot, 0, b"s0")
    fb._add_sig(hot, 1, b"s1")
    for i in range(70):
        fb._add_sig(b"spam-%03d" % i, 2, b"sx")
    assert hot in fb.sigs and len(fb.sigs[hot]) == 2, "B must preserve higher-sig core"
    assert len(fb.sigs) <= 64, "B sigs map must stay bounded"

    # Fetcher C: same invariant (using structurally valid Snapshot cores since C parses core in add_sig).
    from goose3.codec import Snapshot
    fc = c_core.Fetcher.__new__(c_core.Fetcher)
    fc.sigs = {}
    fc.fin = {}
    fc.oracle_set = lambda: (3, [b"k"] * 3)
    fc.try_finish = lambda c: None
    hot_c = Snapshot(1000, 0, [], [(999, 500, 79)], file_hash=b"\x11" * 32).core
    fc.add_sig(hot_c, 0, b"s0", verified=True)
    fc.add_sig(hot_c, 1, b"s1", verified=True)
    for i in range(70):
        spam_c = Snapshot(1000, 0, [], [(2000 + i, 10 + i, 79)], file_hash=b"\x11" * 32).core
        fc.add_sig(spam_c, 2, b"sx", verified=True)
    assert hot_c in fc.sigs and len(fc.sigs[hot_c]) == 2, "C must preserve higher-sig core"
    assert len(fc.sigs) <= 64, "C sigs map must stay bounded"


def test_finished_core_signature_replay_ignored_across_a_b_c():
    done = b"finished-core"

    fa = a_fet.Fetcher.__new__(a_fet.Fetcher)
    fa.sigs = {}
    fa.finished_cores = {done}
    fa.try_finish = lambda c: (_ for _ in ()).throw(AssertionError("A must not re-enter try_finish"))
    fa.add_sig(done, 0, b"s0")
    assert done not in fa.sigs, "A must ignore replayed signatures for finished cores"

    fb = b_or.Oracle.__new__(b_or.Oracle)
    fb.sigs = {}
    fb.finished = {done: object()}
    fb.chain = SimpleNamespace(oracles=lambda: (_ for _ in ()).throw(AssertionError("B must return early")))
    fb._add_sig(done, 0, b"s0")
    assert done not in fb.sigs, "B must ignore replayed signatures for finished cores"

    fc = c_core.Fetcher.__new__(c_core.Fetcher)
    fc.sigs = {}
    fc.fin = {done: object()}
    fc.oracle_set = lambda: (_ for _ in ()).throw(AssertionError("C must return early"))
    fc.add_sig(done, 0, b"s0", verified=True)
    assert done not in fc.sigs, "C must ignore replayed signatures for finished cores"


def test_stale_turn_never_replaces_newer_signer_copy_in_c():
    fc = c_core.Fetcher.__new__(c_core.Fetcher)
    fc.scopies = {}
    fc.store = SimpleNamespace(all_held=lambda: [])
    fc.ev = lambda *a, **kw: None
    c_new = fc.scopes_get(1, 1000, 3, 50.0)
    assert c_new is not None and (c_new.E, c_new.t) == (1000, 3)
    # Replaying an older turn (1000, 0) for proposer 1 must return None and leave c_new intact.
    assert fc.scopes_get(1, 1000, 0, 55.0) is None
    assert fc.scopies[1] is c_new and not c_new.dead


def test_stale_turn_never_replaces_newer_signer_copy_in_a_and_b():
    """Replay full authenticated (ML-DSA-44 signed, owner-transmitted) newer (E, 3) then older (E, 0)
    proposals through the real proposal-receiving handlers of Fetchers A, B, and C, proving the newer
    signer copy is established first and then protected untouched when the older turn arrives."""
    import hashlib
    from goose3 import crypto
    from goose3.codec import Snapshot
    from fetchers.b import build as b_build

    E = 3600
    fhash = b"\x22" * 32
    core_new = Snapshot(E, 0, [], [(555, 100, 79)], file_hash=fhash).core
    core_old = Snapshot(E, 0, [], [(556, 100, 79)], file_hash=fhash).core
    old_sha3 = hashlib.sha3_256(core_old).hexdigest()
    chain_id = b"\x33" * 32
    ctx_snap = b"goosecoin|snap"
    keys = [crypto.wallet_keys(bytes([i + 10]) * 32) for i in range(3)]
    pks = [pk for pk, _ in keys]
    sig_new = crypto.sign(keys[1][1], chain_id + core_new, ctx_snap)
    sig_old = crypto.sign(keys[1][1], chain_id + core_old, ctx_snap)

    # Turns t=3 and t=0 both belong to owner 1 under (E // 3600 + t) % 3 == 1.
    body_new = {
        "export_time": E, "t": 3, "b_hash": "00" * 32,
        "core": core_new.hex(), "sig": sig_new.hex(), "records": [],
    }
    body_old = {
        "export_time": E, "t": 0, "b_hash": "00" * 32,
        "core": core_old.hex(), "sig": sig_old.hex(), "records": [],
    }

    # --- Fetcher A: full on_proposal() -> eval_one() path ---
    fa = a_fet.Fetcher.__new__(a_fet.Fetcher)
    a_evs = []
    fa.clock = SimpleNamespace(now=lambda: 5000.0)
    fa.chain = SimpleNamespace(
        pub=SimpleNamespace(tip=0, state=SimpleNamespace(sci=SimpleNamespace(last_export=0))),
        id_at=lambda h: None,
        flagged_above=lambda h: False,
        state_at=lambda h: None,
    )
    fa.params = SimpleNamespace(CHAIN_ID=chain_id, CTX_SNAP=ctx_snap, GENESIS_HEIGHT=0, SNAP_AGE_BLOCKS=200)
    fa.knobs = {"export_period": 3600, "base_step": 120, "base_depth": 12}
    fa.my_idx = 0
    fa.oracle_list = lambda: (2, pks)
    fa.newest_export = E
    fa.files = {E: SimpleNamespace(ready_at=4000.0, file_hash=fhash)}
    fa.store = SimpleNamespace(held_records=lambda: [])
    fa.sigs = {}
    fa.finished_cores = set()
    fa.try_finish = lambda c: None
    fa.copies = {}
    fa.pending = {}
    fa.last_check = {}
    fa.log = SimpleNamespace(ev=lambda ev, **kw: a_evs.append((ev, kw)))

    fa.on_proposal(body_new, frm=1)
    newer_a = fa.copies.get(1)
    assert newer_a is not None and (newer_a.E, newer_a.t) == (E, 3), "A must establish newer copy (E, 3)"
    fa.on_proposal(body_old, frm=1)
    assert fa.copies[1] is newer_a, "A must keep newer signer copy (E, 3) untouched on authenticated older turn"
    assert any(
        ev == "check" and kw.get("core_sha3") == old_sha3 and kw.get("result") == "drop" and kw.get("item") == 1
        for ev, kw in a_evs
    ), f"A must log item-1 drop for older proposal: {a_evs}"

    # --- Fetcher B: full _on_proposal() -> _work_all() -> _work_new() path ---
    fb = b_or.Oracle.__new__(b_or.Oracle)
    b_evs = []
    fb.clock = SimpleNamespace(now=lambda: 5000.0)
    fb.knobs = {"export_period": 3600, "base_step": 120, "base_depth": 12, "fixed_set": True}
    fb.newest = E
    fb.live_count = 0
    fb.files = {E: SimpleNamespace(ready_at=4000.0, file_hash=fhash)}
    fb.chain = SimpleNamespace(
        tip=0,
        version=1,
        oracles=lambda: (2, pks),
        id_at=lambda h: None,
        last_mark=lambda: None,
        state_at=lambda h: None,
    )
    fb.my_position = lambda: 0
    fb.params = SimpleNamespace(CHAIN_ID=chain_id, CTX_SNAP=ctx_snap, GENESIS_HEIGHT=0, SNAP_AGE_BLOCKS=200)
    fb.store = SimpleNamespace(held_set=lambda: b_build.RecSet())
    fb.copies = {}
    fb.pending = {}
    fb.log = lambda ev, **kw: b_evs.append((ev, kw))

    fb._on_proposal(body_new, frm=1)
    fb._work_all(5000.0)
    newer_b = fb.copies.get(1)
    assert newer_b is not None and newer_b.key == (E, 3), "B must establish newer copy (E, 3)"
    fb._on_proposal(body_old, frm=1)
    fb._work_all(5001.0)
    assert fb.copies[1] is newer_b, "B must keep newer signer copy (E, 3) untouched on authenticated older turn"
    assert any(
        ev == "check" and kw.get("core_sha3") == old_sha3 and kw.get("result") == "drop" and kw.get("item") == 1
        for ev, kw in b_evs
    ), f"B must log item-1 drop for older proposal: {b_evs}"

    # --- Fetcher C: full on_proposal() -> check_proposal() -> scopes_get() path ---
    fc = c_core.Fetcher.__new__(c_core.Fetcher)
    c_evs = []
    fc.clock = SimpleNamespace(now=lambda: 5000.0)
    fc.position = 0
    fc.knobs = {"export_period": 3600, "base_step": 120, "base_depth": 12, "fixed_set": True}
    fc.params = SimpleNamespace(CHAIN_ID=chain_id, CTX_SNAP=ctx_snap, GENESIS_HEIGHT=0, SNAP_AGE_BLOCKS=200)
    fc.newest = SimpleNamespace(export_time=E)
    fc.files = {E: SimpleNamespace(ready_time=4000.0, file_hash=fhash)}
    fc.chain = SimpleNamespace(
        tip=0,
        last_export=lambda: 0,
        id_at=lambda h: None,
        flagged_above=lambda h: False,
    )
    fc.oracle_set = lambda: (2, pks)
    fc.store = SimpleNamespace(all_held=lambda: [])
    fc.sigs = {}
    fc.fin = {}
    fc.try_finish = lambda c: None
    fc.scopies = {}
    fc.pending = []
    fc.ev = lambda ev, **kw: c_evs.append((ev, kw))

    fc.on_proposal(body_new, frm=1)
    newer_c = fc.scopies.get(1)
    assert newer_c is not None and (newer_c.E, newer_c.t) == (E, 3) and not newer_c.dead, "C must establish newer copy (E, 3)"
    fc.on_proposal(body_old, frm=1)
    assert fc.scopies[1] is newer_c and not newer_c.dead, "C must keep newer signer copy (E, 3) untouched on authenticated older turn"
    assert any(
        ev == "check" and kw.get("core_sha3") == old_sha3 and kw.get("result") == "drop" and kw.get("item") == 1
        for ev, kw in c_evs
    ), f"C must log item-1 drop for older proposal: {c_evs}"


def test_retained_base_height_rechecks_depth_in_b():
    fb = b_or.Oracle.__new__(b_or.Oracle)
    fb.knobs = {"base_step": 10, "base_depth": 12}
    fb.params = SimpleNamespace(SNAP_AGE_BLOCKS=200)
    picked = []
    fb.chain = SimpleNamespace(
        tip=105,  # tip - 100 == 5 < base_depth (12)
        id_at=lambda h: b"\xaa" * 32,
        state_at=lambda h: object(),
        last_mark=lambda: None,
        choose_base=lambda step, depth: (picked.append((step, depth)) or 90),
    )
    pt = {"base": 100, "base_id": b"\xaa" * 32}
    assert fb._base_for(pt) == 90 and picked == [(10, 12)]


def test_c_http_honors_content_length_and_a_bridge_refuse_redirects():
    class H(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def do_GET(self):
            if self.path == "/redir":
                self.send_response(302)
                self.send_header("Location", "/ok")
                self.end_headers()
                return
            if self.path == "/cl":
                self.wfile.write(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhelloEXTRA"
                )
                return
            self.send_response(200)
            self.end_headers()
            self.wfile.write(b"{}")

    srv = HTTPServer(("127.0.0.1", 0), H)
    port = srv.server_address[1]
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    try:
        # C http must truncate at Content-Length (matching urllib in A & B).
        st, _, body = asyncio.run(c_net.http("GET", f"http://127.0.0.1:{port}/cl", timeout=5))
        assert st == 200 and body == b"hello", f"expected exact Content-Length slice, got {body!r}"

        # A chainview and deploy rustnode must refuse 302 redirects.
        for fn in (a_cv.http_json, rustnode.call):
            raised = False
            try:
                fn(f"http://127.0.0.1:{port}/redir", timeout=5)
            except urllib.error.HTTPError as e:
                raised = (e.code == 302)
            assert raised, f"{fn} must refuse HTTP 302 redirects"
    finally:
        srv.shutdown()
        srv.server_close()


def test_rustnode_blocks_batch_uses_p2p_blocks_and_falls_back_on_404():
    import json
    import struct
    from goose3.hashing import H as domain_hash

    net_id = "goosecoin-3-test"
    raw_blocks = []
    expected_ids = []
    prev = b"\x00" * 32
    for h in range(1, 25):
        hdr = struct.pack("<HQ", 1, h) + prev + bytes([h % 251]) * (194 - 42)
        bid = domain_hash(net_id, "block", hdr)
        raw = hdr + b"\x00\x00\x00\x00"
        raw_blocks.append((h, bid.hex(), prev.hex(), hdr.hex(), raw.hex()))
        expected_ids.append(bid.hex())
        prev = bid

    counts = {"p2p": 0, "api_block": 0, "status": 0}
    allow_p2p = [True]
    allow_status = [True]

    class NodeH(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def _send(self, code, obj):
            b = json.dumps(obj).encode()
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(b)))
            self.end_headers()
            self.wfile.write(b)

        def do_GET(self):
            path, _, qs = self.path.partition("?")
            q = dict(x.split("=", 1) for x in qs.split("&") if "=" in x)
            if path == "/api/status":
                counts["status"] += 1
                if not allow_status[0]:
                    return self._send(404, {"error": "status gone"})
                return self._send(200, {"ok": True, "net_id": net_id, "height": str(len(raw_blocks)),
                                        "tip": expected_ids[-1], "time": "1700000000"})
            if path == "/p2p/blocks":
                counts["p2p"] += 1
                if not allow_p2p[0]:
                    return self._send(404, {"error": "not public"})
                a = int(q["from"])
                return self._send(200, {"ok": True, "blocks": [r[4] for r in raw_blocks[a - 1:]]})
            if path == "/api/block":
                counts["api_block"] += 1
                h = int(q["height"])
                r = raw_blocks[h - 1]
                return self._send(200, {"ok": True, "height": str(r[0]), "id": r[1], "header": r[3], "block": r[4]})
            return self._send(404, {"error": "no route"})

    srv = HTTPServer(("127.0.0.1", 0), NodeH)
    port = srv.server_address[1]
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    old_node = rustnode.NODE
    try:
        rustnode.NODE = f"http://127.0.0.1:{port}"
        got = rustnode.blocks_batch(1, 20)
        assert len(got) == 20
        assert counts["p2p"] == 1 and counts["api_block"] == 0, f"expected single /p2p/blocks call: {counts}"
        for i, blk in enumerate(got):
            h, bid, prev_h, _, raw_h = raw_blocks[i]
            assert blk == {"height": h, "id": bid, "prev": prev_h, "hex": raw_h}
        # Second call reuses cached net_id prefix (no extra /api/status call) and honors limit <= 0.
        status_before = counts["status"]
        assert rustnode.blocks_batch(21, 10) == [
            {"height": r[0], "id": r[1], "prev": r[2], "hex": r[4]} for r in raw_blocks[20:]
        ]
        assert counts["status"] == status_before
        assert rustnode.blocks_batch(1, 0) == []

        # Non-public node (/p2p/blocks -> 404) falls back to /api/block capped at FALLBACK_MAX_BLOCKS.
        allow_p2p[0] = False
        fb = rustnode.blocks_batch(1, 50)
        assert len(fb) == rustnode.FALLBACK_MAX_BLOCKS
        assert counts["api_block"] == rustnode.FALLBACK_MAX_BLOCKS

        # An uncached /api/status 404 must propagate immediately (1 status call, no fallback retry).
        rustnode._TAG_CACHE.pop(rustnode.NODE, None)
        api_before = counts["api_block"]
        status_before = counts["status"]
        allow_status[0] = False
        got_404 = False
        try:
            rustnode.blocks_batch(1, 5)
        except urllib.error.HTTPError as e:
            got_404 = (e.code == 404)
        assert got_404 and counts["api_block"] == api_before and counts["status"] == status_before + 1
    finally:
        rustnode.NODE = old_node
        srv.shutdown()
        srv.server_close()
