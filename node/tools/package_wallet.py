#!/usr/bin/env python3
"""The files of a goosecoin-wallet release, from one built program (the release workflow runs this).

    package_wallet.py --program PATH --os linux|windows --version X.Y.Z --out DIR [--time SECONDS]

Writes into DIR:
  goosecoin-wallet-<os>-x86_64                   the bare program: what wallets update from (manifest)
  goosecoin-wallet-<version>-linux-x86_64.tar.gz  for people: the program, README.txt, install.sh and the icon
  goosecoin-wallet-<version>-windows-x86_64.zip   (Windows: goosecoin-wallet.exe, README.txt, install.cmd, and with
                                                   --boinc-dir the BOINC client in boinc/: boinc.exe,
                                                   boinccmd.exe, COPYING, COPYRIGHT; node/tools/fetch_boinc.py)

The packages are made the same way every time (fixed times, owners and order), so two builds of the
same commit give the same bytes, and anyone can make them again from the bare program.
"""
import argparse
import gzip
import hashlib
import io
import json
import os
import re
import shutil
import sys
import tarfile
import zipfile

# SHA-256 of the mainnet release key (release_pubkey in spec/launch-keys-mainnet.json, ROOT_KEY_HEX in goose-update);
# test_package_wallet.py checks that all three agree
RELEASE_KEY_SHA256 = "4bc5a28111458475841e010069df1c5f28669a205da5e35d3336126efe03716c"

README = """GOOSECOIN WALLET {version} ({os} x86_64)

One program: it mines, sends and receives GOOSE on goosecoin-main, the Goosecoin network.
It starts in light mode (the goose pool tells it the chain); Settings has "Run my own node".

Check it before you run it
  1. SHA256SUMS.txt on the release page lists every file; SHA256SUMS.txt.sig is its signature by
     the release key whose SHA-256 is {release_key_sha256}.
  2. The release is a line of the public release log:
     https://github.com/plzgib/goosecoin/blob/release-log/goosecoin-wallet.log
  3. The program is built twice from the tagged source and both builds must be equal
     (the release workflow's summary shows both sums). node/docs/RELEASES.md has the rest.

{run}

{updates}
Your wallet's files stay in its data folder. It talks only to the goose pool, the network's
nodes, {github}and, if you link Kessler@Home, kesslerathome.org and the science fetchers.
"""

UPDATES = {
    "on": """Updates: the wallet looks at the public log every hour and installs a new version by itself a day
after it first sees it there, so anyone has a day to spot a bad release ("Update now" skips that wait, never
the checks). It restarts into the new version only when no send is on its way, and mining and science carry on
as they were.""",
    "off": """Updates: this build never updates itself and never checks for updates (internal test build).
A new version is a new download.""",
}

RUN = {
    "linux": """Run it
  tar xzf goosecoin-wallet-{version}-linux-x86_64.tar.gz
  ./goosecoin-wallet-{version}/goosecoin-wallet
  To add it to your menu: ./goosecoin-wallet-{version}/install.sh (no root; --uninstall takes it
  out again and leaves your wallet's data alone).
  It needs the system web view: Debian/Ubuntu `sudo apt install libwebkit2gtk-4.1-0`,
  Fedora `sudo dnf install webkit2gtk4.1`, Arch `sudo pacman -S webkit2gtk-4.1`,
  openSUSE `sudo zypper install libwebkit2gtk-4_1-0`.""",
    "windows": """Run it
  Unzip, then open goosecoin-wallet.exe. To add it to the Start menu, open install.cmd (no admin;
  "install.cmd /uninstall" takes it out again and leaves your wallet's data alone). It uses Windows' own web view (WebView2, part of
  Windows 10 and 11). The program is not code-signed: Windows may ask once before it opens it.""",
}


BOINC_README = """
Science: BOINC comes with the wallet (the "boinc" folder beside the program: the official BOINC {boinc} client
and its command-line tool, unchanged, with their licence). Nothing else has to be installed. The wallet starts
it only while GPU science is on, with its own data folder and its own port, and stops it when science is turned
off and when the wallet quits. It never touches a BOINC you installed yourself.
"""


def boinc_files(d):
    """[(zip name, bytes)] of the pinned BOINC files in `d`; refuses a folder that holds anything else."""
    pins = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "boinc-pins.json"), encoding="utf-8"))
    out = []
    for name, pin in pins["files"].items():
        p = os.path.join(d, name)
        if not os.path.isfile(p):
            sys.exit(f"{p} is missing (node/tools/fetch_boinc.py makes the folder)")
        data = open(p, "rb").read()
        if hashlib.sha256(data).hexdigest() != pin["sha256"]:
            sys.exit(f"{p} is not the pinned BOINC file (SHA-256 {pin['sha256']}); not packaging")
        out.append((f"boinc/{name}", data))
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--program", required=True)
    ap.add_argument("--os", required=True, choices=("linux", "windows"))
    ap.add_argument("--version", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--updates", choices=("on", "off"), default="off",
                    help="whether the program was built with GOOSE_UPDATES=on (the README says so)")
    ap.add_argument("--boinc-dir", help="Windows only: the folder fetch_boinc.py made; its files go into the zip, in boinc/")
    ap.add_argument("--icon", help="a 256x256 PNG for the Linux menu entry (optional)")
    ap.add_argument("--time", type=int, default=int(os.environ.get("SOURCE_DATE_EPOCH", "315532800")))
    a = ap.parse_args()
    if not re.fullmatch(r"(0|[1-9][0-9]{0,5})\.(0|[1-9][0-9]{0,5})\.(0|[1-9][0-9]{0,5})", a.version):
        sys.exit(f"not a version: {a.version}")
    if a.boinc_dir and a.os != "windows":
        sys.exit("--boinc-dir is for the Windows package (Linux uses the BOINC installed on the PC)")
    boinc = boinc_files(a.boinc_dir) if a.boinc_dir else []
    os.makedirs(a.out, exist_ok=True)
    prog = open(a.program, "rb").read()
    bare = os.path.join(a.out, f"goosecoin-wallet-{a.os}-x86_64")
    shutil.copyfile(a.program, bare)
    os.chmod(bare, 0o755)
    readme = README.format(version=a.version, os=a.os.capitalize(), release_key_sha256=RELEASE_KEY_SHA256,
                           run=RUN[a.os].format(version=a.version),
                           updates=UPDATES[a.updates], github="GitHub (the update check) " if a.updates == "on" else "").replace("\n", "\r\n" if a.os == "windows" else "\n")
    readme = readme.encode()
    if boinc:
        pins = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "boinc-pins.json"), encoding="utf-8"))
        version = re.search(r"boinc_([0-9.]+)_", pins["installer_url"]).group(1)
        readme += BOINC_README.format(boinc=version).replace("\n", "\r\n").encode()
    t = max(a.time, 315532800)  # zip times start in 1980
    here = os.path.join(os.path.dirname(os.path.abspath(__file__)), "install")
    installer = open(os.path.join(here, "install.sh" if a.os == "linux" else "install.cmd"), "rb").read()
    if a.os == "linux":
        top = f"goosecoin-wallet-{a.version}"
        raw = io.BytesIO()
        with tarfile.open(fileobj=raw, mode="w", format=tarfile.USTAR_FORMAT) as tf:
            files = [(f"{top}/README.txt", readme, 0o644), (f"{top}/goosecoin-wallet", prog, 0o755),
                     (f"{top}/install.sh", installer, 0o755)]
            if a.icon:
                files.append((f"{top}/goosecoin-wallet.png", open(a.icon, "rb").read(), 0o644))
            for name, data, mode in files:
                ti = tarfile.TarInfo(name)
                ti.size, ti.mode, ti.mtime = len(data), mode, t
                ti.uid = ti.gid = 0
                ti.uname = ti.gname = ""
                tf.addfile(ti, io.BytesIO(data))
        path = os.path.join(a.out, f"goosecoin-wallet-{a.version}-linux-x86_64.tar.gz")
        with open(path, "wb") as f, gzip.GzipFile(filename="", mode="wb", fileobj=f, mtime=0, compresslevel=9) as gz:
            gz.write(raw.getvalue())
    else:
        import time
        dt = time.gmtime(t)[:6]
        path = os.path.join(a.out, f"goosecoin-wallet-{a.version}-windows-x86_64.zip")
        with zipfile.ZipFile(path, "w") as zf:
            for name, data in (("README.txt", readme), ("goosecoin-wallet.exe", prog), ("install.cmd", installer), *boinc):
                zi = zipfile.ZipInfo(name, date_time=dt)
                zi.compress_type = zipfile.ZIP_DEFLATED
                zi.external_attr = 0o644 << 16
                zi.create_system = 0
                zf.writestr(zi, data, compresslevel=9)
    print(f"{bare}\n{path}")


if __name__ == "__main__":
    main()
