"""Write (or check) the Rust launch-key modules from the public launch-key files.

- spec/launch-keys.json gives node/crates/goose-rules/src/launch.rs (goosecoin-3, the test chain).
- spec/launch-keys-mainnet.json gives node/crates/goose-rules/src/launch_main.rs (goosecoin-main).

Each file holds one network's public launch values exactly as the maintainer made them: the admin key,
the dev wallet address and the three oracle keys (06 §1 "set at launch"), and the release and recovery
keys of the wallet's update log. Only public keys are in them. The Rust rules read them from the modules
this tool writes; the Python reference reads the JSON files itself. CI runs `--check`, which checks both.

    python3 -I node/tools/launch_keys.py --check     # exit 1 if a module is not what its JSON gives
    python3 -I node/tools/launch_keys.py --write
"""
import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RULES = os.path.join(ROOT, "node", "crates", "goose-rules", "src")
# (network, its public launch-key file, the Rust module written from it)
FILES = (
    ("goosecoin-3", os.path.join(ROOT, "spec", "launch-keys.json"), os.path.join(RULES, "launch.rs")),
    ("goosecoin-main", os.path.join(ROOT, "spec", "launch-keys-mainnet.json"), os.path.join(RULES, "launch_main.rs")),
)
HEX = re.compile(r"[0-9a-f]+")


def load(src):
    with open(src, encoding="utf-8") as f:
        d = json.load(f)

    def key(v, n, what):
        if not (isinstance(v, str) and len(v) == 2 * n and HEX.fullmatch(v)):
            raise SystemExit(f"{what} must be {2 * n} lowercase hex digits")
        return v

    admin = key(d["admin_pk"], 1312, "admin_pk")
    dev = key(d["dev_addr_hex"], 32, "dev_addr_hex")
    oracles = [key(k, 1312, "oracle key") for k in d["oracle_keys"]]
    if len(oracles) != 3 or oracles != sorted(oracles) or len(set(oracles)) != 3:
        raise SystemExit("oracle_keys must be 3 different keys in ascending order")
    if not d["dev_address"].startswith("goose1"):
        raise SystemExit("dev_address must be a goose1 address")
    return admin, dev, d["dev_address"], oracles


def render(net, src):
    admin, dev, dev_address, oracles = load(src)
    name = os.path.basename(src)
    out = [
        f"//! {net}'s launch keys (06 §1 \"set at launch\"), public keys only.",
        "//!",
        f"//! Written by `node/tools/launch_keys.py --write` from `spec/{name}`; a test (run in CI) checks the two agree.",
        "//! Do not edit by hand. `GENESIS_TIME` is not here: it is set with the launch pin (pinned.rs).",
        "",
        "/// ADMIN_PK: the admin key, ML-DSA-44, 1,312 bytes as hex.",
        f'pub const ADMIN_PK_HEX: &str = "{admin}";',
        "",
        f"/// DEV_ADDR: the dev wallet, {dev_address}.",
        f'pub const DEV_ADDR_HEX: &str = "{dev}";',
        "",
        "/// The dev wallet's address as people write it (a test checks it encodes DEV_ADDR).",
        f'pub const DEV_ADDRESS: &str = "{dev_address}";',
        "",
        "/// ORACLE_KEYS: the launch oracle set, three ML-DSA-44 keys in ascending byte order.",
        "pub const ORACLE_KEYS_HEX: [&str; 3] = [",
    ]
    out += [f'    "{k}",' for k in oracles]
    out += ["];", ""]
    return "\n".join(out)


def main(argv):
    if argv not in (["--write"], ["--check"]):
        print(__doc__)
        return 2
    bad = 0
    for net, src, out in FILES:
        want = render(net, src)
        rel_out, rel_src = os.path.relpath(out, ROOT), os.path.relpath(src, ROOT)
        if argv == ["--write"]:
            with open(out, "w", encoding="utf-8", newline="\n") as f:
                f.write(want)
            print(f"wrote {rel_out}")
            continue
        try:
            with open(out, encoding="utf-8") as f:
                have = f.read()
        except FileNotFoundError:
            have = None
        if have != want:
            print(f"{rel_out} does not match {rel_src}: run --write")
            bad = 1
        else:
            print(f"launch keys: {rel_out} matches {rel_src}")
    return bad


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
