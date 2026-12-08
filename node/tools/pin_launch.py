"""Pin a launch network: its GENESIS_TIME and the three constants of 06 §2 it gives.

    python3 -I node/tools/pin_launch.py --net goosecoin-main --genesis-time SECONDS            # print what it would write
    python3 -I node/tools/pin_launch.py --net goosecoin-main --genesis-time SECONDS --write    # write it

`--net` is required: goosecoin-main (the main chain) or goosecoin-3 (the test chain, pinned 2026-12-04). A
network that is pinned already is never written again unless `--repin` is given too (a new pin is a new chain).
The launch keys are built in already (spec/launch-keys-mainnet.json, spec/launch-keys.json). This sets the one
value left, in the three places that hold it, and publishes the constants the Python reference computes for it:

- node/crates/goose-rules/src/pinned.rs: MAIN_GENESIS_TIME (LAUNCH_GENESIS_TIME) and the network's row of PINNED
- chain3/goose3/params.py: MAIN_GENESIS_TIME (LAUNCH_GENESIS_TIME)
- spec/06-parameters.md §2: the network's constants table

From then on goosenode and the wallet start that network (and only with exactly these values). The Rust tests rebuild the constants from the Rust rules and compare them,
so a pin the two implementations disagree on fails CI. Needs chain3/native/build.sh (ML-DSA library).
"""
import argparse
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "chain3"))

PINNED = os.path.join(ROOT, "node", "crates", "goose-rules", "src", "pinned.rs")
PARAMS = os.path.join(ROOT, "chain3", "goose3", "params.py")
SPEC = os.path.join(ROOT, "spec", "06-parameters.md")


# per network: the time constant's name, the start and end markers of its table in 06 §2, its launch-key file
NETS = {
    "goosecoin-3": ("LAUNCH_GENESIS_TIME", "<!-- launch pin:", "<!-- end launch pin -->", "launch-keys.json"),
    "goosecoin-main": ("MAIN_GENESIS_TIME", "<!-- main launch pin:", "<!-- end main launch pin -->", "launch-keys-mainnet.json"),
}


def constants(net, t):
    from goose3 import params as P
    p = P.get_params(net, genesis_time=t)
    return p.PARAMS_HASH.hex(), p.genesis_state_root.hex(), p.CHAIN_ID.hex()


def sub1(pattern, repl, text, what):
    new, n = re.subn(pattern, repl, text, count=1, flags=re.S)
    if n != 1:
        raise SystemExit(f"could not find {what}")
    return new


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--net", choices=sorted(NETS), required=True)
    ap.add_argument("--genesis-time", type=int, required=True, help="seconds since 1970 (UTC)")
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--repin", action="store_true", help="write over a network that is pinned already")
    a = ap.parse_args()
    t, net = a.genesis_time, a.net
    const, start, end, keyfile = NETS[net]
    if not 1_700_000_000 < t < 4_000_000_000:
        raise SystemExit("--genesis-time looks wrong: give seconds since 1970")
    ph, root, cid = constants(net, t)
    import datetime
    when = datetime.datetime.fromtimestamp(t, datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC")

    rs = open(PINNED, encoding="utf-8").read()
    pinned_now = re.search(rf'\("{re.escape(net)}",\s*Pinned::Yes\(', rs) is not None
    if a.write and pinned_now and not a.repin:
        raise SystemExit(f"{net} is pinned already: writing it again makes a new chain (add --repin only if that is meant)")
    rs = sub1(rf"pub const {const}: u64 = [0-9_]+;", f"pub const {const}: u64 = {t};", rs, f"{const} in pinned.rs")
    row = (f'("{net}",\n        Pinned::Yes(Pin {{\n            params_hash: "{ph}",\n'
           f'            first_state_root: "{root}",\n            chain_id: "{cid}",\n        }}),\n    )')
    rs = sub1(rf'\("{re.escape(net)}",\s*Pinned::(NotYet|Yes\(Pin \{{[^}}]*\}}\),\s*)\)', row, rs, f"{net}'s row of PINNED")

    py = open(PARAMS, encoding="utf-8").read()
    py = sub1(rf"\n{const} = (None|[0-9_]+)\n", f"\n{const} = {t}\n", py, f"{const} in params.py")

    md = open(SPEC, encoding="utf-8").read()
    table = (f"The constants of {net}, for its launch values: those of §1 with the launch keys of\n"
             f"[{keyfile}]({keyfile}), `GENESIS_TIME` {t:,} ({when}), `GENESIS_HEIGHT` 0 and\n"
             f"the empty first state:\n\n| constant | value |\n|---|---|\n| `PARAMS_HASH` | `{ph}` |\n"
             f"| root of the first state | `{root}` |\n| `CHAIN_ID` | `{cid}` |\n")
    md = sub1(rf"({re.escape(start)}[^\n]*-->\n).*?({re.escape(end)})", lambda m: m.group(1) + table + m.group(2),
              md, f"the pin markers of {net} in 06 §2")

    print(f"{net} GENESIS_TIME {t} ({when})\n  PARAMS_HASH {ph}\n  root        {root}\n  CHAIN_ID    {cid}")
    if a.write:
        for path, text in ((PINNED, rs), (PARAMS, py), (SPEC, md)):
            with open(path, "w", encoding="utf-8", newline="\n") as f:
                f.write(text)
        print("written: pinned.rs, params.py, 06-parameters.md")
    else:
        print("(not written: add --write)")


if __name__ == "__main__":
    main()
