"""Scenarios for the three test fetchers. Builders of fetchers do not read this file.

    python3 fetchers/testnet/scenarios.py basic [--impls a,b,c]
"""
import json, os, random, sys, time, traceback

from harness import (Account, Net, WalletPost, base_users, code_of, http, keep, request, sha3)


def milli(credit_text):
    a, _, b = credit_text.partition(".")
    return int(a) * 1000 + int((b + "000")[:3])


class Result:
    def __init__(self, name):
        self.name, self.checks, self.notes = name, [], {}

    def check(self, what, ok, detail=""):
        self.checks.append({"what": what, "ok": bool(ok), "detail": detail})
        print(("PASS " if ok else "FAIL ") + what + ((" :: " + str(detail)[:400]) if detail else ""), flush=True)
        return ok

    @property
    def ok(self):
        return all(c["ok"] for c in self.checks)


def publish_now(net, users, xml=None):
    """An export whose files are already complete: update_time 38 minutes ago, files modified now.
    Returns export_time."""
    now = int(net.now())
    T = now - 2280
    net.publish(T, users=users if xml is None else None, xml=xml, tables_delay=2280, user_delay=2280)
    return T


def wait_included(net, T, vtimeout=4 * 3600):
    def f():
        for r in net.included():
            if r["export_time"] == T:
                return r
    return net.wait_until(f, vtimeout, 30, "snapshot of export %d" % T)


def disagreements(net):
    """check events that did not end in a signature, per fetcher."""
    out = {}
    for i in range(net.n):
        evs = [e for e in net.events(i) if e.get("ev") == "check"]
        out[i] = {"checks": len(evs), "answers": sum(1 for e in evs if e.get("result") == "answer"),
                  "items": sorted({e.get("item") for e in evs if e.get("result") != "signed" and e.get("item")})}
    return out


def finished_by(net, T):
    out = {}
    for i in range(net.n):
        for e in net.events(i):
            if e.get("ev") == "finished" and e.get("export_time") == T:
                out.setdefault(i, set()).add(e.get("core_sha3"))
    return {k: sorted(v) for k, v in out.items()}


def expected_entries(rows_by_uid, state_users, new_uids):
    out = []
    for uid, row in sorted(rows_by_uid.items()):
        if uid in state_users or uid in new_uids:
            st = state_users.get(uid, {"milli": 0, "team": 0})
            m, t = milli(row["total_credit"]), int(row["teamid"] or 0)
            if (m, t) != (st["milli"], st["team"]):
                out.append([uid, m, t])
    return out


# ------------------------------------------------------------------------------------------ basic

def sc_basic(impls, res):
    """Three exports with sign-ups, rises, a team change, a name with two codes, decimals."""
    net = Net("basic-" + "".join(impls), impls=impls, scale=60.0)
    try:
        net.wait_height(70)
        accts = [Account(100000 + k, 5000 + k, credit="%d.%06d" % (1000 + 17 * k, 123456 + k)) for k in range(40)]
        base = base_users()

        def rows():
            return base + [a.row() for a in accts]

        # E1: 40 sign-ups
        T1 = publish_now(net, rows())
        tip = net.tip()
        wp = WalletPost(net)
        for a in accts:
            wp.add(a.uid, request(net.p, a.uid, a.w, tip), "request", sender="198.51.100.%d" % (a.uid % 200))
        r1 = wait_included(net, T1)
        exp_c = [[a.uid, a.w.addr.hex(), 0] for a in accts]
        res.check("E1 confirms: 40 first links", r1["confirms"] == exp_c, (len(r1["confirms"]), r1["confirms"][:2]))
        exp_e = [[a.uid, milli(a.credit), 79] for a in accts]
        res.check("E1 entries: 40 totals", r1["entries"] == exp_e, (len(r1["entries"]), r1["entries"][:2]))
        res.check("E1 base_height rule", r1["base_height"] % 60 == 0 and r1["height"] - r1["base_height"] >= 6, r1)
        res.notes["E1"] = {"height": r1["height"], "finished_by": finished_by(net, T1)}

        # E2: rises, team change, new sign-ups, a name with two codes, '.4567' rounding
        users_before = {int(k): v for k, v in net.users()["users"].items()}
        new = [Account(200000 + k, 6000 + k, credit="%d.5" % (50 + k)) for k in range(10)]
        for k, a in enumerate(accts):
            if k < 20:
                a.credit = "%d.%s" % (int(a.credit.split(".")[0]) + 100 + k, "4567")
            elif k < 25:
                a.team = 0
        new[3].extra_name = " [%s]" % code_of(new[3].w.addr)     # two equal codes: shows nothing
        new[4].extra_name = " goose:fan"                           # not a code
        accts.extend(new)
        T2 = T1 + 3600
        net.wait_until(lambda: net.now() >= T2 + 2280, 7200, 30, "E2 time")
        net.publish(T2, users=rows(), tables_delay=2280, user_delay=2280)
        tip = net.tip()
        for a in new:
            wp.add(a.uid, request(net.p, a.uid, a.w, tip), "request", sender="203.0.113.%d" % (a.uid % 200))
        r2 = wait_included(net, T2)
        exp_c = [[a.uid, a.w.addr.hex(), 0] for a in new if a is not new[3]]
        res.check("E2 confirms: 9 first links, the name with two codes left out", r2["confirms"] == exp_c,
                  (len(r2["confirms"]), [c[0] for c in r2["confirms"]]))
        rows_by = {a.uid: a.row() for a in accts}
        new_ok = {c[0] for c in exp_c}
        exp_e = expected_entries(rows_by, users_before, new_ok)
        res.check("E2 entries: rises, team changes and new users", r2["entries"] == exp_e,
                  (len(r2["entries"]), len(exp_e), [e for e in r2["entries"] if e not in exp_e][:3],
                   [e for e in exp_e if e not in r2["entries"]][:3]))
        res.notes["E2"] = {"height": r2["height"], "finished_by": finished_by(net, T2)}

        # E3: nothing changed except one credit written with a different 4th decimal: no entry
        users_before = {int(k): v for k, v in net.users()["users"].items()}
        accts[0].credit = accts[0].credit[:-1] + "9"          # .4567 -> .4569: same thousandths
        T3 = T2 + 3600
        net.wait_until(lambda: net.now() >= T3 + 2280, 7200, 30, "E3 time")
        net.publish(T3, users=rows())
        r3 = wait_included(net, T3)
        res.check("E3: no confirms, no entries (only a 4th decimal changed)", r3["confirms"] == [] and r3["entries"] == [],
                  (r3["confirms"][:3], r3["entries"][:3]))
        res.notes["E3"] = {"height": r3["height"], "finished_by": finished_by(net, T3)}
        d = disagreements(net)
        res.notes["checks"] = d
        res.check("no fetcher answered (all builds equal at the first check)",
                  all(v["answers"] == 0 for v in d.values()), d)
    finally:
        net.close()
    return net




# ------------------------------------------------------------------------------------------ Q3b-1

def _turn_of(export_time, t, n, period=14400):
    return (export_time // period + t) % n


def sc_q3b1(impls, res, copy_life=300, gap_v=1200, keep_after_v=60, tag="q3b1"):
    """A proposer that holds a turn open (REVIEW-LOG Q3b-1).

    Position 0 is the dishonest fetcher D: no program runs there; the harness, which holds D's key, plays
    it. Position 2 is the honest signer S under test (impls[2]). Position 1 is an honest fetcher Hp
    (impls[1]) that is cut off from S for export E3 and never gets the owner's cancel; it stands in for
    the attacker's own computation of the bytes that a signer with an old copy would build: its
    proposals to S are captured and not delivered.

    E1 links Kessler account V to the owner's address O. E2 starts the thief's wait (V -> T). In E3, D
    primes S with a proposal of turn t (a bogus core, so S answers and does not sign); `keep_after_v`
    later the owner's wallet comes online and sends its cancel to S; `gap_v` after the prime, once
    Hp has built the completing move, D sends that core under the same t. With a copy life of 5
    minutes S must not sign; with an endless copy (control) it signs and the account moves.
    """
    from goose3 import crypto
    from goose3.chain import Wallet
    from goose3.params import ORACLE_SECRETS
    from harness import decode_core

    D, HP, S = 0, 1, 2
    net = Net("%s-%s-life%d" % (tag, "".join(impls), copy_life), impls=impls, scale=60.0,
              overrides={"REBIND_BLOCKS": 60}, start=[HP, S], knobs_per={S: {"copy_life": copy_life}})
    d_pk, d_sk = crypto.wallet_keys(ORACLE_SECRETS[D])
    try:
        net.wait_height(70)
        owner, thief = Wallet.from_int(91001), Wallet.from_int(91002)
        V = Account(300001, 91001, credit="5000.000000")
        filler = [Account(300100 + k, 92000 + k, credit="%d.0" % (700 + k)) for k in range(5)]
        base = base_users()
        rows = lambda: base + [V.row()] + [f.row() for f in filler]
        # E1: link V to the owner
        T1 = publish_now(net, rows())
        tip = net.tip()
        wp = WalletPost(net)
        wp.add("own", request(net.p, V.uid, owner, tip), "request")
        for f in filler:
            wp.add(f.uid, request(net.p, f.uid, f.w, tip), "request", sender="198.51.100.77")
        r1 = wait_included(net, T1)
        res.check("E1 links V to the owner", [V.uid, owner.addr.hex(), 0] in r1["confirms"], r1["confirms"])
        # E2: the thief puts its code in the name and asks
        V.name_code_addr = thief.addr
        T2 = T1 + 3600
        net.wait_until(lambda: net.now() >= T2 + 2280, 7200, 30, "E2 time")
        net.publish(T2, users=rows())
        wp.add("thief", request(net.p, V.uid, thief, net.tip()), "request", sender="203.0.113.66", only=[HP, S])
        r2 = wait_included(net, T2)
        res.check("E2 starts the thief's wait", [V.uid, thief.addr.hex(), 0] in r2["confirms"], r2["confirms"])
        u = net.users()["users"][str(V.uid)]
        move_at = u["move_at"]
        res.notes["move_at"] = move_at
        res.check("the waiting move names the thief", u["move_to"] == thief.addr.hex(), u)

        # E3: cut S and Hp apart; capture Hp's proposals to S
        captured = []

        def hook(i, j, path, obj):
            if {i, j} == {HP, S}:
                if i == HP and path == "/oracle/proposal":
                    captured.append((net.now(), obj))
                return []                                   # nothing between S and Hp is delivered
            return None
        net.relay.hook = hook
        # E3's export time is chosen so that its turn 0 is still D's after any t we pick (any t works)
        T3 = T2 + 3600
        xml_rows = rows()
        net.wait_until(lambda: net.now() >= T3 + 2280, 7200, 30, "E3 time")
        net.publish(T3, users=xml_rows)
        ready_at = T3 + 2280 + 1200
        net.wait_until(lambda: net.now() >= ready_at + 30, 7200, 10, "E3 ready")
        # wait for Hp to build the completing move, and for the gap
        def completion():
            for vt, obj in reversed(captured):
                sn = decode_core(obj["core"])
                if any(c[0] == V.uid and c[1] == thief.addr and c[2] == 0 for c in sn.confirms):
                    return obj
        comp = net.wait_until(completion, 4 * 3600, 10, "Hp's completing proposal")
        t_d = next(t for t in range(3) if _turn_of(T3, t, 3) == D)
        # the prime: a core that S will not sign (one bogus entry), so S only takes its copy
        tipn = net.tip()
        base_h = (tipn - 6) // 60 * 60
        bid = http("GET", net.node_url + "/block/%d" % base_h)["id"] if base_h > 0 else None
        from goose3.codec import Snapshot
        from harness import sha3 as _sha3
        import gzip
        file_hash = None
        # the file hash S expects: SHA3 of the decompressed user file the stand-in serves
        import urllib.request
        raw = gzip.decompress(urllib.request.urlopen(net.kess_url + "/stats/user.gz").read())
        import hashlib
        file_hash = hashlib.sha3_256(raw).digest()
        bogus = Snapshot(T3, base_h, [], [(V.uid, 1, 79)], file_hash=file_hash)
        core = bogus.core
        sig = crypto.sign(d_sk, net.p.CHAIN_ID + core, net.p.CTX_SNAP)
        prime_vt = net.now()
        net.relay.inject(D, S, "/oracle/proposal", {"export_time": T3, "t": t_d, "core": core.hex(), "sig": sig.hex(),
                                                    "b_hash": bid, "records": []})
        res.notes["prime"] = {"vt": prime_vt, "t": t_d, "base": base_h}
        # the owner's wallet comes online and cancels, to S only, every 5 minutes from now on
        net.sleep_v(keep_after_v)
        stop = [False]

        def owner_loop():
            while not stop[0]:
                net.submit(keep(net.p, V.uid, owner, net.tip()), "keep", sender="192.0.2.10", only=[S])
                net.sleep_v(300)
        import threading
        threading.Thread(target=owner_loop, daemon=True).start()
        keep_vt = net.now()
        res.notes["keep_first_vt"] = keep_vt

        net.wait_until(lambda: net.now() >= prime_vt + gap_v, 7200, 5, "the gap")
        comp = completion()
        core = bytes.fromhex(comp["core"])
        sig = crypto.sign(d_sk, net.p.CHAIN_ID + core, net.p.CTX_SNAP)
        send_vt = net.now()
        net.relay.inject(D, S, "/oracle/proposal", {"export_time": T3, "t": t_d, "core": comp["core"], "sig": sig.hex(),
                                                    "b_hash": comp["b_hash"], "records": comp["records"]})
        res.notes["completion"] = {"vt": send_vt, "since_prime_v": round(send_vt - prime_vt),
                                   "since_keep_v": round(send_vt - keep_vt), "core_sha3": sha3(core)}
        net.sleep_v(600)
        stop[0] = True
        signed = [e for e in net.events(S) if e.get("ev") == "signed" and e.get("core_sha3") == sha3(core)]
        checks = [e for e in net.events(S) if e.get("ev") == "check" and e.get("core_sha3") == sha3(core)]
        u = net.users()["users"][str(V.uid)]
        res.notes["S_checks_of_completion"] = checks[-3:]
        res.notes["V_after"] = {"addr": u["addr"], "move_to": u["move_to"]}
        res.notes["thief_wins"] = bool(signed) or u["addr"] == thief.addr.hex()
        return net, res.notes["thief_wins"]
    finally:
        net.close()


def sc_q3b1_pair(impls, res):
    """The attack against each implementation as the signer, with the 5-minute life and with an endless
    copy (control)."""
    out = {}
    port0 = int(os.environ.get("FETCH_BASE_PORT", "7000"))
    for life in (300, 10 ** 9):
        os.environ["FETCH_BASE_PORT"] = str(port0 + (50 if life != 300 else 0))
        sub = Result("sub")
        try:
            _, thief = sc_q3b1(impls, sub, copy_life=life)
        except Exception as e:
            traceback.print_exc()
            sub.check("ran", False, repr(e))
            thief = None
        out[life] = {"thief_wins": thief, "checks": sub.checks, "notes": sub.notes}
        res.checks.extend({"what": "[life %d] %s" % (life, c["what"]), "ok": c["ok"], "detail": c["detail"]} for c in sub.checks)
    res.notes["runs"] = out
    res.check("with the 5-minute copy life the signer does not sign the thief's move", out[300]["thief_wins"] is False,
              out[300]["notes"].get("S_checks_of_completion"))
    res.check("control: with an endless copy the attack works (the test can see it)", out[10 ** 9]["thief_wins"] is True,
              out[10 ** 9]["notes"].get("V_after"))


def sc_q3b2(impls, res):
    """REVIEW-LOG Q3b-2: a cancel that S began to hold less than 5 minutes before the completing proposal.
    Before g's rule of 2026-11-30 it was missed; now S adds a keep record it holds for that user to the
    records of the turn, so it answers with it and does not sign the thief's move."""
    _, thief = sc_q3b1(impls, res, copy_life=300, gap_v=240, keep_after_v=60, tag="q3b2")
    res.notes["thief_wins"] = thief
    res.check("a cancel S has held for under 5 minutes still stops the move (08 §9, g 2026-11-30)", thief is False,
              res.notes.get("S_checks_of_completion"))


# ------------------------------------------------------------------------------------------ P3b-1

def sc_p3b1(impls, res, n_accounts=300, fixed=True, exports=3, scale=10.0, every_v=60):
    """A stream of newly signed requests for accounts that are really linked (REVIEW-LOG P3b-1): each
    account's wallet re-signs its request every few seconds, in turn with and without the old wallet's
    agreement, and sends it to every fetcher (each account once a minute). Messages between fetchers take 0.2 to 1.0 real seconds.
    Every export must still be signed."""
    import threading
    from goose3.chain import Wallet
    net = Net("p3b1-%s-%s-%d" % ("".join(impls), "fixed" if fixed else "live", n_accounts), impls=impls, scale=scale,
              overrides={"REBIND_BLOCKS": 60}, knobs={"fixed_set": fixed})
    net.relay.latency = lambda i, j, path: random.uniform(0.2, 1.0)
    try:
        net.wait_height(70)
        accts = [Account(400000 + k, 70000 + k, credit="%d.000000" % (2000 + k)) for k in range(n_accounts)]
        targets = {a.uid: [Wallet.from_int(10 ** 6 + a.uid * 10 + r) for r in range(exports + 1)] for a in accts}
        pays = {a.uid: a.w for a in accts}
        base = base_users()
        rows = lambda: base + [a.row() for a in accts]
        T = publish_now(net, rows())
        tip = net.tip()
        wp = WalletPost(net)
        for a in accts:
            wp.add(a.uid, request(net.p, a.uid, a.w, tip), "request", sender="10.0.%d.%d" % (a.uid // 250 % 250, a.uid % 250))
        r = wait_included(net, T)
        res.check("E1 links %d accounts" % n_accounts, len(r["confirms"]) == n_accounts, len(r["confirms"]))
        net.wait_height(r["height"] + 61)
        stop = [False]
        sent = [0]
        cur = {}

        def stream(part):
            k = 0
            while not stop[0]:
                for a in part:
                    if stop[0]:
                        break
                    tgt = cur.get(a.uid)
                    if tgt is None:
                        continue
                    old = pays[a.uid] if k % 2 == 0 else None
                    rec = request(net.p, a.uid, tgt, net.tip(), old=old)
                    net.submit(rec, "request", sender="10.1.%d.%d" % (a.uid // 250 % 250, a.uid % 250))
                    sent[0] += 1
                    net.sleep_v(every_v / len(part))
                k += 1
        parts = [accts[i::8] for i in range(8)]
        threads = [threading.Thread(target=stream, args=(pt,), daemon=True) for pt in parts]
        stats = []
        for e in range(1, exports + 1):
            users = net.users()["users"]
            for a in accts:
                pays[a.uid] = next(w for w in [a.w] + targets[a.uid] if w.addr.hex() == users[str(a.uid)]["addr"])
                cur[a.uid] = targets[a.uid][e - 1]
                a.name_code_addr = cur[a.uid].addr
                a.credit = "%d.000000" % (int(a.credit.split(".")[0]) + 10)
            T = T + 3600
            net.wait_until(lambda: net.now() >= T + 2280, 3 * 3600, 30, "export time")
            net.publish(T, users=rows())
            if e == 1:
                for th in threads:
                    th.start()
            ready = T + 2280 + 1200
            sent0 = sent[0]
            try:
                r = wait_included(net, T, vtimeout=3 * 3600)
                ok = True
            except TimeoutError:
                r, ok = None, False
            fin = [ev for i in range(net.n) for ev in net.events(i) if ev.get("ev") == "finished" and ev.get("export_time") == T]
            props = [ev for i in range(net.n) for ev in net.events(i) if ev.get("ev") == "propose" and ev.get("export_time") == T]
            chks = [ev for i in range(net.n) for ev in net.events(i) if ev.get("ev") == "check" and ev.get("export_time") == T]
            first_fin = min((ev["vt"] for ev in fin), default=None)
            st = {"export": e, "included": ok, "height": r and r["height"], "confirms": r and len(r["confirms"]),
                  "entries": r and len(r["entries"]),
                  "minutes_ready_to_finished": first_fin and round((first_fin - ready) / 60, 1),
                  "turns_used": sorted({ev.get("t") for ev in props}), "proposals": len(props),
                  "checks": len(chks), "answers": sum(1 for c in chks if c.get("result") == "answer"),
                  "records_streamed_during": sent[0] - sent0}
            stats.append(st)
            print("EXPORT", st, flush=True)
        stop[0] = True
        res.notes["exports"] = stats
        res.notes["records_streamed"] = sent[0]
        for st in stats:
            res.check("export %d signed and in the chain under the stream" % st["export"], st["included"], st)
    finally:
        net.close()


def sc_p3b1_pair(impls, res):
    for fixed in (True, False):
        sub = Result("sub")
        try:
            sc_p3b1(impls, sub, fixed=fixed)
        except Exception as e:
            traceback.print_exc()
            sub.check("ran", False, repr(e))
        res.notes["fixed" if fixed else "live"] = sub.notes
        res.checks.extend({"what": "[%s] %s" % ("fixed set" if fixed else "control, no fixed set", c["what"]),
                           "ok": c["ok"] if fixed else True, "detail": c["detail"]} for c in sub.checks)


# ------------------------------------------------------------------------------------- key change

def sc_keychange(impls, res):
    """The admin replaces the oracle key of the first fetcher by one that sorts last, so both others move. They
    keep running with their old configs; the new fetcher starts before the admin's entry is in the chain. Then an
    export by the two others alone, one after both restarted, and one by the new fetcher and one of the others."""
    from goose3 import crypto
    from goose3.chain import admin_wallet
    net = Net("keychange-" + "".join(impls), impls=impls, overrides={"ORACLE_DELAY_BLOCKS": 30})
    try:
        old = [crypto.wallet_keys(s)[0] for s in net.secrets]
        secret = next(s for s in (bytes([0xF1]) + i.to_bytes(31, "big") for i in range(1000))
                      if crypto.wallet_keys(s)[0] > max(old))
        keys = sorted(old[1:] + [crypto.wallet_keys(secret)[0]])
        acct = Account(100000, 5000)
        T = publish_now(net, [acct.row()])
        r = wait_included(net, T)
        res.check("before: signed with the launch list", r["signers"] in (0b011, 0b101, 0b110, 0b111), r)

        net.stop_fetcher(0)
        net.secrets[0] = secret
        net.start_fetcher(0)
        res.check("the new fetcher runs before the entry is in the chain, with no position",
                  net.status(0)["position"] is None, net.status(0))
        net.ctl("tx", {"hex": admin_wallet().oracle_set(net.p, 0, 2, keys).encode().hex()})
        net.wait_height(net.tip() + 34)
        where = lambda: [net.status(i)["position"] for i in range(3)]
        res.check("after: all three know their positions", where() == [2, 0, 1], where())

        def export(what, mask):
            nonlocal T
            T = T + 3600
            net.wait_until(lambda: net.now() >= T + 2280, 7200, 30, what)
            net.publish(T, users=[acct.row()])
            r = wait_included(net, T)
            res.check(what, r["signers"] & mask == mask, r)

        net.stop_fetcher(0)
        export("the two kept oracles sign alone, never restarted", 0b011)
        for i in (1, 2):
            net.stop_fetcher(i)
            net.start_fetcher(i)
        export("the two kept oracles sign alone after a restart", 0b011)
        net.start_fetcher(0)
        net.stop_fetcher(1)
        export("the new oracle signs with one of the others", 0b110)
        bad = [x for i in range(3) for x in net.events(i) if x["ev"] == "error"]
        res.check("no fetcher logged an error", not bad, bad[:2])
    finally:
        net.close()


SCENARIOS = {"basic": sc_basic, "keychange": sc_keychange, "q3b1": sc_q3b1_pair, "q3b2": sc_q3b2, "p3b1": sc_p3b1_pair,
             "p3b1-fixed": lambda i, r: sc_p3b1(i, r)}


def main():
    name = sys.argv[1]
    impls = ("a", "b", "c")
    for a in sys.argv[2:]:
        if a.startswith("--impls="):
            impls = tuple(a.split("=", 1)[1].split(","))
    res = Result(name + "-" + "".join(impls))
    t0 = time.time()
    try:
        SCENARIOS[name](impls, res)
    except Exception as e:
        traceback.print_exc()
        res.check("scenario ran to the end", False, repr(e))
    res.notes["real_seconds"] = round(time.time() - t0)
    out = "/tmp/claude-0/fetch-runs/%s.result.json" % res.name
    json.dump({"name": res.name, "ok": res.ok, "checks": res.checks, "notes": res.notes}, open(out, "w"), indent=1,
              default=str)
    print("RESULT", res.name, "OK" if res.ok else "FAILED", out)


if __name__ == "__main__":
    main()
