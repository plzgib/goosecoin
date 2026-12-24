"""Tests of package_wallet.py: the names and release key in the download, and the BOINC part
(python3 -I node/tools/test_package_wallet.py, or pytest).

The pinned BOINC files are 7 MB and come from fetch_boinc.py, so these tests use stand-in files and a copy of the
pins that names them; with the real files (BOINC_DIR=folder) they also make the Windows package twice and compare.
"""
import hashlib
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(HERE, "package_wallet.py")


def run(*args, env=None):
    return subprocess.run([sys.executable, "-I", TOOL, *args], capture_output=True, text=True, env=env)


def test_names_and_key():
    """The download names the mainnet wallet: no "test network" left, and the README's release key is mainnet's."""
    with tempfile.TemporaryDirectory() as d:
        prog = os.path.join(d, "prog")
        open(prog, "wb").write(b"\x7fELF" + bytes(range(256)) * 40)
        check_names_and_key(d, prog)


def test_install_sh():
    """install.sh writes an entry whose Exec= reads back as the program's path, and refuses what one cannot hold."""
    if os.name != "posix":
        # install.sh is the Linux installer (install.cmd is Windows'); its paths are POSIX paths
        import pytest
        pytest.skip("install.sh runs on Linux only")
    sh = os.path.join(HERE, "install", "install.sh")
    with tempfile.TemporaryDirectory() as d:
        pkg = os.path.join(d, "pkg")
        os.makedirs(pkg)
        open(os.path.join(pkg, "goosecoin-wallet"), "wb").write(b"#!/bin/sh\n")
        # missing program: the script stops before it writes a menu entry
        home = os.path.join(d, "none")
        os.makedirs(home)
        r = subprocess.run(["sh", sh], capture_output=True, text=True, cwd=d,
                           env={"HOME": home, "PATH": os.environ.get("PATH", "/usr/bin:/bin")})
        assert r.returncode != 0 and not os.path.exists(os.path.join(home, ".local", "share", "applications", "goosecoin3-wallet.desktop")), r
        import shutil
        shutil.copy(sh, os.path.join(pkg, "install.sh"))
        for name in ("plain", 'we"ird $HOME `x` back\\slash'):
            home = os.path.join(d, name)
            os.makedirs(home)
            env = {"HOME": home, "PATH": os.environ.get("PATH", "/usr/bin:/bin")}
            r = subprocess.run(["sh", os.path.join(pkg, "install.sh")], capture_output=True, text=True, env=env)
            assert r.returncode == 0, r.stderr
            entry = open(os.path.join(home, ".local", "share", "applications", "goosecoin3-wallet.desktop")).read()
            lines = dict(l.split("=", 1) for l in entry.splitlines() if "=" in l)
            assert lines["Name"] == "GOOSECOIN WALLET" and lines["StartupWMClass"] == "goosecoin-wallet", entry
            # Desktop Entry spec: string escapes first (\\ -> \), then the quoted argument's \" \` \$ \\
            exec_ = re.sub(r"\\(.)", lambda m: m.group(1) if m.group(1) == "\\" else m.group(0), lines["Exec"])
            assert exec_.startswith('"') and exec_.endswith('"'), exec_
            got = re.sub(r'\\([\\"`$])', r"\1", exec_[1:-1])
            assert got == os.path.join(home, ".local", "bin", "goosecoin-wallet"), (got, lines["Exec"])
            # what an update kept or left beside the program goes too; the wallet's own folder stays
            keys = os.path.join(home, ".local", "share", "goosecoin", "goosecoin-main", "wallet.json")
            os.makedirs(os.path.dirname(keys))
            for p in (keys, got + ".prev", got + ".new", got + ".new-0123456789abcdef"):
                open(p, "wb").write(b"x")
            r = subprocess.run(["sh", os.path.join(pkg, "install.sh"), "--uninstall"], capture_output=True, text=True, env=env)
            # mimeinfo.cache is the desktop's own index of the folder, written again where update-desktop-database is there
            left = [os.path.join(p, f) for p, _, files in os.walk(os.path.join(home, ".local")) for f in files if f != "mimeinfo.cache"]
            assert r.returncode == 0 and left == [keys], (r, left)
        for name in ("tab\there", "fifty%"):
            home = os.path.join(d, name)
            os.makedirs(home)
            r = subprocess.run(["sh", os.path.join(pkg, "install.sh")], capture_output=True, text=True,
                               env={"HOME": home, "PATH": os.environ.get("PATH", "/usr/bin:/bin")})
            assert r.returncode == 1 and not os.path.exists(os.path.join(home, ".local")), (name, r)


def test_uninstall_looks_at_every_program_before_any_goes():
    """install.cmd /uninstall beside an open wallet leaves the program and the way back from an update."""
    text = open(os.path.join(HERE, "install", "install.cmd"), encoding="utf-8").read().split(":uninstall\n")[1]
    look = text.index('(>>"%DIR%\\%%F" (call )) || goto inuse')
    assert look < text.index("del /q")
    assert 'PROGRAMS=goosecoin-wallet.exe.prev goosecoin-wallet.exe.old goosecoin-wallet.exe"' in text[:look]
    if os.name != "nt":
        return
    with tempfile.TemporaryDirectory() as d:
        env = dict(os.environ, LOCALAPPDATA=d, APPDATA=d)
        folder = os.path.join(d, "Programs", "Goose3 wallet")
        os.makedirs(folder)
        programs = [os.path.join(folder, "goosecoin-wallet.exe" + x) for x in ("", ".prev", ".old")]
        for p in programs:
            shutil.copy(os.path.join(os.environ["SystemRoot"], "System32", "PING.EXE"), p)
        cmd = ["cmd", "/c", os.path.join(HERE, "install", "install.cmd"), "/uninstall"]
        with subprocess.Popen([programs[0], "-n", "60", "127.0.0.1"], stdout=subprocess.DEVNULL) as wallet:
            time.sleep(1)
            r = subprocess.run(cmd, env=env, capture_output=True, text=True)
            wallet.kill()
        assert r.returncode == 1 and "still open" in r.stdout and all(map(os.path.exists, programs)), r
        r = subprocess.run(cmd, env=env, capture_output=True, text=True)
        assert r.returncode == 0 and not os.path.exists(folder), r


def check_names_and_key(d, prog):
    spec = json.load(open(os.path.join(HERE, "..", "..", "spec", "launch-keys-mainnet.json"), encoding="utf-8"))
    want = hashlib.sha256(bytes.fromhex(spec["release_pubkey"])).hexdigest()
    lib = open(os.path.join(HERE, "..", "crates", "goose-update", "src", "lib.rs"), encoding="utf-8").read()
    root = re.search(r'ROOT_KEY_HEX: &str = "([0-9a-f]+)"', lib).group(1)
    assert hashlib.sha256(bytes.fromhex(root)).hexdigest() == want, "the wallet's release key is not the spec's"
    spec_tool = importlib.util.spec_from_file_location("package_wallet", TOOL)
    tool = importlib.util.module_from_spec(spec_tool)
    spec_tool.loader.exec_module(tool)
    assert tool.RELEASE_KEY_SHA256 == want, "README.txt names another release key"
    for name in ("install.sh", "install.cmd"):
        text = open(os.path.join(HERE, "install", name), encoding="utf-8").read()
        # install.cmd still names the old shortcut, only to take it away
        left = [l for l in text.splitlines() if "test network" in l.lower() and "OLDLNK" not in l and "taken away" not in l]
        assert not left, (name, left)
    assert "StartupWMClass=goosecoin-wallet" in open(os.path.join(HERE, "install", "install.sh"), encoding="utf-8").read()
    # the release page's own words, written by the release workflow
    page = open(os.path.join(HERE, "..", "..", ".github", "workflows", "goosecoin-wallet-release.yml"), encoding="utf-8").read()
    assert "test network" not in page and "Goose3 wallet $ver" not in page and "Goosecoin wallet $ver" in page
    base = ["--program", prog, "--version", "1.0.1", "--time", "1700000000"]
    for os_name, updates in (("linux", "on"), ("windows", "on"), ("linux", "off")):
        out = os.path.join(d, f"names-{os_name}-{updates}")
        r = run(*base, "--os", os_name, "--updates", updates, "--out", out)
        assert r.returncode == 0, r.stderr
        if os_name == "linux":
            with tarfile.open(os.path.join(out, "goosecoin-wallet-1.0.1-linux-x86_64.tar.gz")) as tf:
                readme = tf.extractfile("goosecoin-wallet-1.0.1/README.txt").read().decode()
        else:
            with zipfile.ZipFile(os.path.join(out, "goosecoin-wallet-1.0.1-windows-x86_64.zip")) as z:
                readme = z.read("README.txt").decode()
        assert want in readme, readme
        for stale in ("test network", "TEST network", "no value", "20 minutes", "4a49c3fa"):
            assert stale not in readme, (stale, readme)
        # every place the wallet talks to is named: the Kessler@Home site, where it signs in for the person
        assert "kesslerathome.org" in readme, readme
        if updates == "on":
            assert "a day" in readme, readme


def main():
    pins = json.load(open(os.path.join(HERE, "boinc-pins.json"), encoding="utf-8"))
    assert set(pins["files"]) == {"boinc.exe", "boinccmd.exe", "COPYING", "COPYRIGHT"}
    assert all(len(p["sha256"]) == 64 for p in pins["files"].values()) and len(pins["installer_sha256"]) == 64
    with tempfile.TemporaryDirectory() as d:
        prog = os.path.join(d, "prog.exe")
        open(prog, "wb").write(b"MZ" + bytes(range(256)) * 40)
        base = ["--program", prog, "--version", "3.0.3", "--time", "1700000000", "--updates", "off"]
        # no BOINC folder: the Windows zip is what it was before (three files)
        r = run(*base, "--os", "windows", "--out", os.path.join(d, "a"))
        assert r.returncode == 0, r.stderr
        # every zip is closed before the folder goes (Windows will not delete an open file)
        with zipfile.ZipFile(os.path.join(d, "a", "goosecoin-wallet-3.0.3-windows-x86_64.zip")) as z:
            assert [i.filename for i in z.infolist()] == ["README.txt", "goosecoin-wallet.exe", "install.cmd"]
            assert b"BOINC" not in z.read("README.txt")
            cmd = z.read("install.cmd")                 # Windows line ends, whatever the package was made on
            assert cmd.count(b"\n") == cmd.count(b"\r\n") > 0
        # a folder of stand-ins is refused, whatever it holds
        fake = os.path.join(d, "fake")
        os.makedirs(fake)
        for n in pins["files"]:
            open(os.path.join(fake, n), "wb").write(b"not the real one")
        r = run(*base, "--os", "windows", "--out", os.path.join(d, "b"), "--boinc-dir", fake)
        assert r.returncode != 0 and "not the pinned BOINC file" in r.stderr, r.stderr
        r = run(*base, "--os", "windows", "--out", os.path.join(d, "b"), "--boinc-dir", os.path.join(d, "none"))
        assert r.returncode != 0 and "is missing" in r.stderr, r.stderr
        r = run(*base, "--os", "linux", "--out", os.path.join(d, "c"), "--boinc-dir", fake)
        assert r.returncode != 0 and "Windows package" in r.stderr, r.stderr
        # the real files (when given): the files are in boinc/, the zip is the same twice
        real = os.environ.get("BOINC_DIR")
        if real:
            for out in ("e", "f"):
                r = run(*base, "--os", "windows", "--out", os.path.join(d, out), "--boinc-dir", real)
                assert r.returncode == 0, r.stderr
            e, f = (os.path.join(d, o, "goosecoin-wallet-3.0.3-windows-x86_64.zip") for o in ("e", "f"))
            assert open(e, "rb").read() == open(f, "rb").read(), "two packages of the same files differ"
            with zipfile.ZipFile(e) as z:
                names = [i.filename for i in z.infolist()]
                boinc_readme = z.read("README.txt")
                sums = {n: hashlib.sha256(z.read("boinc/" + n)).hexdigest() for n in pins["files"]}
            assert names == ["README.txt", "goosecoin-wallet.exe", "install.cmd", "boinc/boinc.exe", "boinc/boinccmd.exe",
                             "boinc/COPYING", "boinc/COPYRIGHT"], names
            for n, p in pins["files"].items():
                assert sums[n] == p["sha256"]
            assert b"BOINC 8.2.11" in boinc_readme


# pytest (the CI job "Release tool tests") runs the test_ functions; python3 -I runs them all too
test_boinc_part = main


if __name__ == "__main__":
    test_names_and_key()
    test_uninstall_looks_at_every_program_before_any_goes()
    if os.name == "posix":
        test_install_sh()
    main()
    print("ok")
