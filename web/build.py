#!/usr/bin/env python3
"""Builds the web wallet into one folder of static files (web/dist by default), ready to put on a web host.

    python3 web/build.py                      goosecoin-main, through the goose pool's node
    python3 web/build.py --net rehearsal --chain-id HEX --genesis-time T --node http://127.0.0.1:18475 --out /tmp/w   a test build

A rehearsal started with its own first block time T has its own CHAIN_ID: `goosenode --net goosecoin-main-rehearsal
--genesis-time T --chain-id` prints it.

    python3 web/build.py --explorer --out FOLDER   the website's explorer page: the Explorer's screens alone, no wallet

That folder has the scripts and the style sheet (its rules all inside .goose-ex) that a page of another site loads; see
"The website's explorer page" in web/README.md.

It copies the desktop wallet's screens (node/crates/goose-wallet-app/ui, without dev/), adds the browser window.goose
(web/src), the vendored JavaScript (checked against web/vendor/VENDOR.json first) and an index.html with the strict
Content-Security-Policy of web/vercel.json: scripts only from the page's own site (plus the hash of its import map),
connections only to the one node. Python 3 only; no npm, no network.
"""
import argparse
import base64
import hashlib
import json
import posixpath
import re
import shutil
import subprocess
import sys
from pathlib import Path

WEB = Path(__file__).resolve().parent
ROOT = WEB.parent
UI = ROOT / "node" / "crates" / "goose-wallet-app" / "ui"
CARGO = ROOT / "node" / "crates" / "goose-wallet-app" / "Cargo.toml"

# The networks a web wallet can be built for: name, CHAIN_ID (the same pins as web/tests/vectors/wallet.jsonl), the
# default node and GENESIS_TIME (goose-rules pinned.rs and params.rs; the Explorer shows it as the first block's time).
# MIN_FEE is the same on both (goose-rules); the page uses it, never a node's word, for the fee.
NETS = {
    "main": ("goosecoin-main", "d573647720d59a061d9f9df3838f85980bce5f563dc4509a3df0f4a0d9afe810", "https://pool.plzgib.info", 1796864400),
    "rehearsal": ("goosecoin-main-rehearsal", "ffa5e089fd9ed2f3818943fc48015f22c2d789f9b7c879b13584417104e3dc2e", None, 1800000000),
}
MIN_FEE = 1_000_000
EXPLORER_NODE = "https://seeds.plzgib.info"   # the node the website has always read
MARK = ".goose-web-build"   # in every folder this script builds: only such a folder (or an empty one) is replaced


def die(msg):
    sys.exit(f"build.py: {msg}")


def node_origin(url):
    m = re.fullmatch(r"(https://[a-z0-9.-]+(?::\d{1,5})?|http://(?:127\.0\.0\.1|localhost)(?::\d{1,5})?)", url)
    if not m:
        die(f"{url!r}: the node is https://host[:port] (or http:// on this computer, for tests), with no path")
    return url


def check_vendor():
    v = json.loads((WEB / "vendor" / "VENDOR.json").read_text())
    for pkg, info in v["packages"].items():
        for name, want in info["files"].items():
            got = hashlib.sha256((WEB / "vendor" / pkg / name).read_bytes()).hexdigest()
            if got != want:
                die(f"vendor/{pkg}/{name} does not match VENDOR.json")
    return v["packages"]


def app_css(css, names):
    """The rules of app.css that only use class and id names in `names`, each one moved inside .goose-ex."""
    known = lambda one: all(n in names or n[:n.rfind("-") + 1] in names for n in re.findall(r"[.#]([\w-]+)", one))
    out = []
    for head, body in re.findall(r"([^{}]+)\{((?:[^{}]|\{[^{}]*\})*)\}", re.sub(r"/\*.*?\*/", "", css, flags=re.S)):
        head = head.strip()
        if head.startswith("@media"):
            inner = app_css(body, names)
            out += [f"{head}{{\n{inner}}}\n"] if inner else []
        elif not head.startswith("@"):
            keep = [".goose-ex" if one == ":root" else ".goose-ex " + one for one in re.split(r",(?![^(]*\))", head)
                    if known(one) and not re.match(r"html|body|\[dir", one)]
            out += [f"{','.join(keep)}{{{body}}}\n"] if keep else []
    return "".join(out)


def copy_modules(out, entry):
    """Copies a module of web/src and all it imports, with the vendored packages named by their path: no import map."""
    todo, seen = [entry], {"net.js"}   # net.js is written by the build
    while todo:
        name = todo.pop()
        if name in seen:
            continue
        seen.add(name)

        def path(m):
            spec = m[2]
            to = posixpath.normpath(posixpath.join(posixpath.dirname(name), spec)) if spec[0] == "." else "vendor/" + spec
            todo.append(to)
            to = posixpath.relpath(to, posixpath.dirname(name) or ".")
            return f"{m[1]}'{to if to[0] == '.' else './' + to}'"
        text = (WEB / ("" if name.startswith("vendor/") else "src") / name).read_text("utf-8")
        text = re.sub(r"(^(?:import|export)\b[^;'\"]*\bfrom |\bimport\()'([^']+)'", path, text, flags=re.M)
        (out / name).parent.mkdir(parents=True, exist_ok=True)
        (out / name).write_bytes(text.encode())
    for pkg in {"/".join(n.split("/")[1:3]) for n in seen if n.startswith("vendor/")}:
        shutil.copyfile(WEB / "vendor" / pkg / "LICENSE", out / "vendor" / pkg / "LICENSE")


def build_explorer(out, scripts, args):
    read = lambda path: path.read_text("utf-8")
    screens = "\n".join(read(UI / s) for s in scripts if re.fullmatch(r"(base|art|chart|proof|explorer[\w-]*)\.js", s))
    (out / "screens.js").write_bytes(screens.encode())
    (out / "qr.js").write_bytes((read(UI / "vendor" / "qrcode.js") + "\n" + read(UI / "qr.js")).encode())
    copy_modules(out, "site.js")
    shutil.copyfile(UI / "vendor" / "LICENSE-qrcode-generator.txt", out / "vendor" / "LICENSE-qrcode-generator.txt")
    # the class and id names in the scripts; one that ends in "-" is the start of a name made there (chart-${kind})
    names = set(re.findall(r"[a-zA-Z][\w-]*", re.sub(r"/\*.*?\*/", "", screens + read(UI / "qr.js"), flags=re.S)))
    (out / "screens.css").write_bytes((app_css(read(UI / "app.css"), names) + ".goose-ex{color:var(--ink);font:400 15px/1.45 var(--sans)}\n").encode())
    git = lambda *a: subprocess.run(["git", "-C", str(ROOT), *a], capture_output=True, text=True).stdout.strip()
    commit = (git("rev-parse", "HEAD") or "unknown") + (" and changes not committed yet" if git("status", "--porcelain") else "")
    (out / "BUILT.txt").write_bytes((
        "The Explorer's screens of the goosecoin wallet, built for a page of another site. Never edit these files: change them in\n"
        f"https://github.com/plzgib/goosecoin and build them again.\n\ncommit   {commit}\ncommand  python3 web/build.py {args}--out THIS_FOLDER\n").encode())


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--net", choices=sorted(NETS), default="main")
    ap.add_argument("--node", help="the node the page talks to (default: the goose pool's, for main)")
    ap.add_argument("--chain-id", help="the rehearsal's CHAIN_ID, when it has its own first block time")
    ap.add_argument("--genesis-time", type=int, help="that first block time (with --chain-id)")
    ap.add_argument("--explorer", action="store_true", help="the website's explorer page in place of the wallet")
    ap.add_argument("--explorer-server", default="", help="for that page: a node run as goosenode --explorer, for totals and charts (default: none)")
    ap.add_argument("--out", help="the folder to build (default: web/dist; --explorer needs one named)")
    a = ap.parse_args()
    net, chain_id, default_node, genesis_time = NETS[a.net]
    if a.chain_id or a.genesis_time is not None:
        if a.net != "rehearsal" or not re.fullmatch(r"[0-9a-f]{64}", a.chain_id or "") or a.genesis_time is None:
            die("--chain-id (64 hex digits) and --genesis-time go together, for a rehearsal only: goosecoin-main's are pinned")
        if not 0 < a.genesis_time < 2**32:
            die("--genesis-time is a UNIX time in seconds")
        chain_id, genesis_time = a.chain_id, a.genesis_time
    if a.explorer and a.net == "main":
        default_node = EXPLORER_NODE
    if a.explorer and not a.out:
        die("--explorer needs --out FOLDER: web/dist is the web wallet's")
    if a.explorer_server and not a.explorer:
        die("--explorer-server goes with --explorer: the web wallet asks its one node only")
    node = node_origin(a.node or default_node or die(f"--node is needed for {a.net}"))
    server = {"explorer": a.explorer_server and node_origin(a.explorer_server)} if a.explorer else {}
    version = re.search(r'^version\s*=\s*"([^"]+)"', CARGO.read_text(), re.M).group(1)
    packages = check_vendor()
    importmap = json.dumps(json.loads((WEB / "vendor" / "importmap.json").read_text()), separators=(",", ":"))
    digest = base64.b64encode(hashlib.sha256(importmap.encode()).digest()).decode()
    # The policy is written once, in web/vercel.json, as the host sends it. The page's own tag is the same policy for
    # this build's node, without frame-ancestors (only a header can set that).
    main_node = NETS["main"][2]
    header = next(h["value"] for h in json.loads((WEB / "vercel.json").read_text())["headers"][0]["headers"] if h["key"] == "Content-Security-Policy")
    rules = {d.split()[0]: d.split()[1:] for d in header.split("; ")}
    if f"'sha256-{digest}'" not in rules.get("script-src", ()) or main_node not in rules.get("connect-src", ()):
        die(f"web/vercel.json's Content-Security-Policy needs script-src 'self' 'sha256-{digest}' and connect-src {main_node}")
    csp = "; ".join(d for d in header.replace(main_node, node).split("; ") if not d.startswith("frame-ancestors"))

    final = Path(a.out or WEB / "dist").resolve()
    if any(final == p or final in p.parents for p in (ROOT, WEB, UI, Path.cwd().resolve())):
        die(f"{final} holds the source or this folder: choose another --out")
    if final.exists() and (not final.is_dir() or (any(final.iterdir()) and not (final / MARK).is_file())):
        die(f"{final} is not empty and is not an earlier build: choose another --out")
    # built beside it first, then swapped in: a build that fails half way never leaves a page that looks finished
    out = final.with_name(final.name + ".building")
    if out.exists():
        if not (out / MARK).is_file():
            die(f"{out} is in the way")
        shutil.rmtree(out)
    out.mkdir(parents=True)
    (out / MARK).write_bytes(b"built by web/build.py\n")   # bytes, here and below: the same files on Windows (no CRLF)
    (out / "net.js").write_bytes((
        "// Written by web/build.py: the one network and node this page is for.\n"
        f"export default {json.dumps({'net': net, 'chainId': chain_id, 'node': node, 'minFee': str(MIN_FEE), 'genesisTime': genesis_time, 'version': version, **server})};\n"
    ).encode())
    page = (UI / "index.html").read_text("utf-8")
    scripts = re.findall(r'<script src="([^"]+)"></script>', page)

    def finish(what):
        # every file of the page and its SHA-256, as sha256sum writes them: `sha256sum -c SHA256SUMS` in the folder checks a copy
        names = sorted(p.relative_to(out).as_posix() for p in out.rglob("*") if p.is_file() and p.name != MARK)
        (out / "SHA256SUMS").write_bytes("".join(f"{hashlib.sha256((out / n).read_bytes()).hexdigest()}  {n}\n" for n in names).encode())
        if final.exists():
            shutil.rmtree(final)
        out.rename(final)
        print(f"built {net} {what} {version} for {node} in {final}")

    if a.explorer:
        flags = [("--explorer", True), ("--net", a.net != "main" and a.net), ("--chain-id", a.chain_id), ("--genesis-time", a.genesis_time), ("--node", node), ("--explorer-server", a.explorer_server)]
        build_explorer(out, scripts, "".join(k + (" " if v is True else f" {v} ") for k, v in flags if v))
        return finish("explorer page")

    shutil.copytree(UI, out, ignore=shutil.ignore_patterns("dev", "vercel.json"), dirs_exist_ok=True)
    for pkg, info in packages.items():
        (out / "vendor" / pkg).mkdir(parents=True, exist_ok=True)
        for name in info["files"]:
            dst = out / "vendor" / pkg / name
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(WEB / "vendor" / pkg / name, dst)
    for name in ("wallet-core.js", "core.js", "message.js", "reads.js", "node.js", "goose-web.js", "kdf-worker.js", "web.css"):
        shutil.copyfile(WEB / "src" / name, out / name)
    if "app.js" not in scripts:
        die("ui/index.html has no app.js script")
    # the scripts run in order once the page is read: goose-web.js (a module) first, so window.goose is there for app.js
    body = "\n".join(
        [f'<script type="importmap">{importmap}</script>', '<script type="module" src="goose-web.js"></script>']
        + [f'<script defer src="{s}"></script>' for s in scripts]
    )
    page = re.sub(r'(?:<script src="[^"]+"></script>\n?)+', body + "\n", page, count=1)
    head = (
        f'<meta http-equiv="Content-Security-Policy" content="{csp}">\n'
        '<meta name="referrer" content="no-referrer">\n'
    )
    page = page.replace('<meta charset="utf-8">\n', '<meta charset="utf-8">\n' + head, 1)
    page = page.replace('<link rel="stylesheet" href="app.css">', '<link rel="stylesheet" href="app.css">\n<link rel="stylesheet" href="web.css">', 1)
    if "web.css" not in page or "Content-Security-Policy" not in page:
        die("ui/index.html is not in the shape this script knows")
    (out / "index.html").write_bytes(page.encode())
    finish("web wallet")


if __name__ == "__main__":
    main()
