"""Pin a launch network: its GENESIS_TIME (and on goosecoin-main its LAUNCH_SEED) and the three constants of 06 §2.

    python3 -I node/tools/pin_launch.py --net goosecoin-main --genesis-time SECONDS \
        --launch-seed HASH --seed-from "Bitcoin block 930,000"            # print what it would write
    python3 -I node/tools/pin_launch.py ... --write                       # write it

goosecoin-main also needs `--launch-seed` (issue 28: no blocks mined before the launch): the hash of a Bitcoin
block named in advance, as hex the way block explorers show it (it starts with zeros), and `--seed-from` saying
which block. The seed goes into PARAMS_HASH, so into the first block and CHAIN_ID: nobody can mine a block of
goosecoin-main before that Bitcoin block exists. The launch steps, in order:

1. Announce the Bitcoin height H (an hour or so ahead) and the launch time T (a little after H is expected).
2. When block H is mined, read its hash from two block explorers; they must agree.
3. Run this tool with T, the hash and "Bitcoin block H", open the pin PR, merge it, build and publish the
   binaries, and start the seed miners as close to T as that allows (no earlier than T: blocks are not mined
   before the first time).
4. Anyone can check the pin: the hash of Bitcoin block H is public, and this tool rebuilds CHAIN_ID from it
   (add `--allow-past` once T is in the past).

The head start anyone can have is the time between block H and the binaries going public, not days.

`--net` is required: goosecoin-main (the main chain) or goosecoin-3 (the test chain, pinned 2026-12-04). A
network that is pinned already is never written again unless `--repin` is given too (a new pin is a new chain).
The launch keys are built in already (spec/launch-keys-mainnet.json, spec/launch-keys.json). This sets the one
value left, in the three places that hold it, and publishes the constants the Python reference computes for it:

- node/crates/goose-rules/src/pinned.rs: MAIN_GENESIS_TIME (LAUNCH_GENESIS_TIME), MAIN_LAUNCH_SEED and the
  network's row of PINNED
- chain3/goose3/params.py: MAIN_GENESIS_TIME (LAUNCH_GENESIS_TIME) and MAIN_LAUNCH_SEED
- spec/06-parameters.md §2: the network's constants table

From then on goosenode and the wallet start that network (and only with exactly these values). The Rust tests rebuild the constants from the Rust rules and compare them,
so a pin the two implementations disagree on fails CI. Needs chain3/native/build.sh (ML-DSA library).
"""
import argparse
import datetime
import os
import re
import sys
import time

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


def constants(net, t, seed=None):
    from goose3 import params as P
    p = P.get_params(net, genesis_time=t, **({"launch_seed": seed} if seed is not None else {}))
    return p.PARAMS_HASH.hex(), p.genesis_state_root.hex(), p.CHAIN_ID.hex()


def sub1(pattern, repl, text, what):
    new, n = re.subn(pattern, repl, text, count=1, flags=re.S)
    if n != 1:
        raise SystemExit(f"could not find {what}")
    return new


def existing_pin_summary(net, const, rs):
    tm = re.search(rf"pub const {const}: u64 = ([0-9_]+);", rs)
    cm = re.search(
        rf'\("{re.escape(net)}",\s*Pinned::Yes\(Pin \{{[^}}]*chain_id:\s*"([0-9a-f]{{64}})"',
        rs,
        flags=re.S,
    )
    old_t = int(tm.group(1).replace("_", "")) if tm else None
    old_cid = cm.group(1) if cm else None
    return old_t, old_cid


def main(argv=None, now=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--net", choices=sorted(NETS), required=True)
    ap.add_argument("--genesis-time", type=int, required=True, help="seconds since 1970 (UTC)")
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--launch-seed", help="goosecoin-main only: the hash of the named Bitcoin block, hex as explorers show it")
    ap.add_argument("--seed-from", help='goosecoin-main only: which block, e.g. "Bitcoin block 930,000"')
    ap.add_argument("--repin", action="store_true", help="write over a network that is pinned already")
    ap.add_argument(
        "--allow-past",
        action="store_true",
        help="allow a --genesis-time in the past (for testing or reproducing an earlier pin)",
    )
    a = ap.parse_args(argv)
    t, net = a.genesis_time, a.net
    const, start, end, keyfile = NETS[net]
    if not 1_700_000_000 < t < 4_000_000_000:
        raise SystemExit("--genesis-time looks wrong: give seconds since 1970")
    now_s = int(time.time()) if now is None else int(now)
    when = datetime.datetime.fromtimestamp(t, datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC")
    if t < now_s and not a.allow_past:
        now_utc = datetime.datetime.fromtimestamp(now_s, datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC")
        raise SystemExit(
            f"--genesis-time {t} ({when}) is in the past (now: {now_s}, {now_utc}); "
            "pass --allow-past only if that is meant"
        )
    seed = None
    if net == "goosecoin-main":
        if not a.launch_seed or not a.seed_from:
            raise SystemExit("goosecoin-main needs --launch-seed and --seed-from (issue 28)")
        h = a.launch_seed.strip().lower()
        if not re.fullmatch(r"[0-9a-f]{64}", h):
            raise SystemExit("--launch-seed must be 64 hex digits")
        if not h.startswith("0" * 16):
            raise SystemExit("--launch-seed does not start with zeros: give the hash as block explorers show it "
                             "(a hash that ends in zeros is byte-reversed)")
        if not re.fullmatch(r"[A-Za-z0-9 ,.#]{1,80}", a.seed_from):
            raise SystemExit("--seed-from must be plain words of at most 80 characters, e.g. \"Bitcoin block 930,000\"")
        seed = bytes.fromhex(h)
    elif a.launch_seed or a.seed_from:
        raise SystemExit(f"{net} takes no --launch-seed")
    ph, root, cid = constants(net, t, seed)

    rs = open(PINNED, encoding="utf-8").read()
    pinned_now = re.search(rf'\("{re.escape(net)}",\s*Pinned::Yes\(', rs) is not None
    if a.write and pinned_now and not a.repin:
        raise SystemExit(f"{net} is pinned already: writing it again makes a new chain (add --repin only if that is meant)")
    if pinned_now and a.repin:
        old_t, old_cid = existing_pin_summary(net, const, rs)
        if old_t is None or old_cid is None:
            raise SystemExit(f"could not read the existing pin for {net} in {PINNED}")
        try:
            old_when = datetime.datetime.fromtimestamp(old_t, datetime.timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC")
        except (OverflowError, OSError, ValueError):
            raise SystemExit(f"existing {const} ({old_t}) for {net} in {PINNED} is out of range") from None
        verb = "replacing" if a.write else "would replace"
        print(f"repinning {net}: {verb} GENESIS_TIME {old_t} ({old_when}), CHAIN_ID {old_cid}")
    rs = sub1(rf"pub const {const}: u64 = [0-9_]+;", f"pub const {const}: u64 = {t};", rs, f"{const} in pinned.rs")
    row = (f'("{net}",\n        Pinned::Yes(Pin {{\n            params_hash: "{ph}",\n'
           f'            first_state_root: "{root}",\n            chain_id: "{cid}",\n        }}),\n    )')
    rs = sub1(rf'\("{re.escape(net)}",\s*Pinned::(NotYet|Yes\(Pin \{{[^}}]*\}}\),\s*)\)', row, rs, f"{net}'s row of PINNED")

    py = open(PARAMS, encoding="utf-8").read()
    py = sub1(rf"\n{const} = (None|[0-9_]+)\n", f"\n{const} = {t}\n", py, f"{const} in params.py")
    if seed is not None:
        rs = sub1(r'pub const MAIN_LAUNCH_SEED: &str = "[0-9a-f]{64}";',
                  f'pub const MAIN_LAUNCH_SEED: &str = "{seed.hex()}";', rs, "MAIN_LAUNCH_SEED in pinned.rs")
        py = sub1(r'\nMAIN_LAUNCH_SEED = (None|"[0-9a-f]{64}")\n', f'\nMAIN_LAUNCH_SEED = "{seed.hex()}"\n', py,
                  "MAIN_LAUNCH_SEED in params.py")

    md = open(SPEC, encoding="utf-8").read()
    seeded = "" if seed is None else f"`LAUNCH_SEED` `{seed.hex()}` (the hash of {a.seed_from}),\n"
    table = (f"The constants of {net}, for its launch values: those of §1 with the launch keys of\n"
             f"[{keyfile}]({keyfile}), `GENESIS_TIME` {t:,} ({when}), {seeded}`GENESIS_HEIGHT` 0 and\n"
             f"the empty first state:\n\n| constant | value |\n|---|---|\n| `PARAMS_HASH` | `{ph}` |\n"
             f"| root of the first state | `{root}` |\n| `CHAIN_ID` | `{cid}` |\n")
    md = sub1(rf"({re.escape(start)}[^\n]*-->\n).*?({re.escape(end)})", lambda m: m.group(1) + table + m.group(2),
              md, f"the pin markers of {net} in 06 §2")

    if seed is not None:
        print(f"{net} LAUNCH_SEED {seed.hex()} ({a.seed_from})")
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
