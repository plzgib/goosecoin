"""Tests of release_log.py (python3 -I -m pytest node/tools/test_release_log.py, or run it directly).

Run directly with --write-vectors DIR to (re)write the log the Rust check reads in its tests
(node/crates/goose-update/tests/vectors): made by this tool with a TEST key, so both sides agree byte for byte.
"""
import hashlib
import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
TOOL = os.path.join(HERE, "release_log.py")
_spec = importlib.util.spec_from_file_location("release_log", TOOL)
rl = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rl)


class ed:
    """The release signatures the tool makes: ML-DSA-44 under the release context (zero hedging randomness, so
    test signatures are the same every run)."""
    @staticmethod
    def public_key(seed):
        return rl.mldsa44.public_key(seed)

    @staticmethod
    def sign(seed, msg):
        return rl.mldsa44.sign(seed, msg, rl.CONTEXT, bytes(32))

    @staticmethod
    def verify(pk, msg, sig):
        return rl.mldsa44.verify(pk, msg, rl.CONTEXT, sig)


# test keys only: made from fixed words, never used for anything real
SEED1 = hashlib.sha256(b"goosecoin release log TEST key 1").digest()
SEED2 = hashlib.sha256(b"goosecoin release log TEST key 2").digest()
PUB1 = ed.public_key(SEED1).hex()
PUB2 = ed.public_key(SEED2).hex()
URL = rl.RELEASES_URL


def run(*args, ok=True):
    # no recovery key unless a test gives one (the built-in one is the maintainer's)
    p = subprocess.run([sys.executable, "-I", TOOL, "--root", PUB1, "--recovery", "", *args], capture_output=True,
                       text=True)
    if ok and p.returncode != 0:
        raise AssertionError(p.stdout + p.stderr)
    if not ok and p.returncode == 0:
        raise AssertionError("expected a refusal:\n" + p.stdout)
    return p.stdout + p.stderr


def release_files(d, ver, tag=None):
    """A release folder as CI makes it: both bare programs, the manifest and SHA256SUMS.txt."""
    tag = tag or f"goosecoin-wallet-{ver}"
    os.makedirs(d, exist_ok=True)
    pkgs = {}
    for name in rl.PACKAGES:
        prog = f"program {ver} {name}".encode()
        open(os.path.join(d, name), "wb").write(prog)
        pkgs[name] = {"file": name, "size": len(prog), "sha256": hashlib.sha256(prog).hexdigest(),
                      "url": f"{URL}{tag}/{name}"}
    man = {"version": ver, "tag": tag, "published": "2026-12-02T00:00:00Z", "chains": {}, "packages": pkgs}
    body = json.dumps(man, indent=1, sort_keys=True).encode()
    open(os.path.join(d, rl.MANIFEST), "wb").write(body)
    open(os.path.join(d, "SHA256SUMS.txt"), "w", newline="\n").write(
        "".join(f"{p['sha256']}  {n}\n" for n, p in sorted(pkgs.items())))
    return body


def key_file(d, seed):
    p = os.path.join(d, "key.txt")
    open(p, "w").write(seed.hex() + "\n")
    return p


def add(log, d, kind, *extra, seed=SEED1, t=1764633600):
    run("prepare", kind, *extra, "--dist", d, "--log", log, "--time", str(t))
    kf = key_file(d, seed)
    run("sign", "--dist", d, "--log", log, "--key-file", kf, "--yes", "--deterministic")
    os.remove(kf)
    return os.path.join(d, rl.LINE_FILE)


def add_bad(log, d, why):
    """A release `sign` refuses, signed with the test key by other means: the gate must refuse it too."""
    run("prepare", "release", "--version", "1.0.0", "--dist", d, "--log", log)
    kf = key_file(d, SEED1)
    assert why in run("sign", "--dist", d, "--log", log, "--key-file", kf, "--yes", ok=False)
    os.remove(kf)
    for what, target in (("entry", rl.TO_SIGN), (rl.MANIFEST,) * 2, ("SHA256SUMS.txt",) * 2):
        sig = ed.sign(SEED1, open(os.path.join(d, target), "rb").read()).hex()
        run("attach", what, "--dist", d, "--log", log, "--sig", sig)
    return os.path.join(d, rl.LINE_FILE)


def empty_log(root):
    """The log before its first line."""
    log = os.path.join(root, "goosecoin-wallet.log")
    open(log, "w").close()
    return log


def build_log(root):
    """A log with every kind: 1.0.0, 1.0.1, withdraw 1.0.1, a key move, 1.0.2 signed by the new key."""
    log = empty_log(root)
    for i, (kind, extra, seed) in enumerate([
        ("release", ["--version", "1.0.0"], SEED1),
        ("release", ["--version", "1.0.1"], SEED1),
        ("withdraw", ["--version", "1.0.1", "--why", "found a bug during the wait"], SEED1),
        ("key", ["--new-key", PUB2, "--why", "the release key moves to a hardware key"], SEED1),
        ("release", ["--version", "1.0.2"], SEED2),
    ]):
        d = os.path.join(root, f"r{i}")
        if kind == "release":
            release_files(d, extra[1])
        line = add(log, d, kind, *extra, seed=seed, t=1764633600 + 3600 * i)
        args = ["append", log, line]
        if kind == "release":
            args += ["--dist", d]
        run(*args)
    return log


def test_full_log_round_trip():
    with tempfile.TemporaryDirectory() as root:
        log = build_log(root)
        out = run("verify", log)
        assert "OK: 5 line(s)" in out and f"key now {rl.fp(PUB2)}" in out, out


def test_a_log_that_is_not_there_is_not_an_empty_one():
    """A wrong path to the log stops every step, before a line numbered 0 is written, signed or appended."""
    with tempfile.TemporaryDirectory() as root:
        log, d, line = one_release(root)
        kf, away = key_file(root, SEED1), os.path.join(root, "away", "goosecoin-wallet.log")
        for n in (rl.ENTRY_JSON, rl.TO_SIGN):
            os.rename(os.path.join(d, n), os.path.join(root, n))
        prepare = ("prepare", "release", "--version", "1.0.0", "--dist", d, "--log")
        assert "REFUSED" in run(*prepare, away, ok=False) and not os.path.exists(os.path.join(d, rl.ENTRY_JSON))
        run(*prepare, log)
        os.remove(line)
        assert away in run("sign", "--dist", d, "--log", away, "--key-file", kf, "--yes", ok=False)
        assert not os.path.exists(line)
        assert away in run("verify", away, ok=False)


def test_refusals():
    with tempfile.TemporaryDirectory() as root:
        log = build_log(root)
        lines = open(log).read().splitlines()

        def bad(text, why):
            p = os.path.join(root, "bad.log")
            open(p, "w", newline="\n").write(text)
            out = run("verify", p, ok=False)
            assert why in out, out

        bad("\n".join(lines[:2] + lines[3:]) + "\n", "numbered")                    # a line removed
        bad("\n".join([lines[1], lines[0]] + lines[2:]) + "\n", "numbered")       # reordered (n is signed)
        flipped = lines[1][:-3] + ("1" if lines[1][-3] != "1" else "2") + lines[1][-2:]
        bad("\n".join([lines[0], flipped] + lines[2:]) + "\n", "signature")         # a changed byte
        bad("\n".join(lines), "new line")                                          # no final new line
        bad("\n".join(lines[:4]) + "\n" + lines[4].replace(lines[4][:rl.SIG_HEX], lines[0][:rl.SIG_HEX]) + "\n", "signature")

        # a line signed by the old key after the key moved
        d = os.path.join(root, "late")
        release_files(d, "1.0.3")
        line = add(log, d, "release", "--version", "1.0.3", seed=SEED2)
        open(line, "w").write("")                                                  # throw that one away
        run("prepare", "release", "--version", "1.0.3", "--dist", d, "--log", log)
        msg = open(os.path.join(d, rl.TO_SIGN), "rb").read()
        run("attach", "entry", "--dist", d, "--log", log, "--sig", ed.sign(SEED1, msg).hex(), ok=False)
        # the right key through attach (another signing device's signature, as a file of the raw bytes)
        sig_file = os.path.join(d, "entry.sig.bin")
        open(sig_file, "wb").write(ed.sign(SEED2, msg))
        run("attach", "entry", "--dist", d, "--log", log, "--sig-file", sig_file)
        # a key file that is not the key in force is refused before anything is signed
        kf = key_file(d, SEED1)
        assert "not the key that signs" in run("sign", "--dist", d, "--log", log, "--key-file", kf, ok=False)
        # append refuses a release whose manifest is not the one in the entry
        man = os.path.join(d, rl.MANIFEST)
        open(man, "ab").write(b" ")
        out = run("append", log, os.path.join(d, rl.LINE_FILE), "--dist", d, ok=False)
        assert rl.MANIFEST in out, out
        # an older version is refused
        d2 = os.path.join(root, "old")
        release_files(d2, "1.0.1", tag="goosecoin-wallet-1.0.1b")
        add(log, d2, "release", "--version", "1.0.1", "--tag", "goosecoin-wallet-1.0.1b", seed=SEED2)
        out = run("append", log, os.path.join(d2, rl.LINE_FILE), "--dist", d2, ok=False)
        assert "not above" in out, out


def test_manifest_and_hardware_signatures():
    """The whole release flow with a 'hardware key': manifest, prepare, targets, attach each signature."""
    with tempfile.TemporaryDirectory() as root:
        log = empty_log(root)
        d = os.path.join(root, "dist")
        os.makedirs(d)
        open(os.path.join(d, "goosecoin-wallet-linux-x86_64"), "wb").write(b"linux program")
        open(os.path.join(d, "goosecoin-wallet-windows-x86_64"), "wb").write(b"windows program")
        open(os.path.join(d, "goosecoin-wallet-3.0.0-windows.zip"), "wb").write(b"zip for people")
        run("manifest", "--version", "3.0.0", "--dist", d)
        man = json.load(open(os.path.join(d, rl.MANIFEST)))
        assert set(man["packages"]) == {"goosecoin-wallet-linux-x86_64", "goosecoin-wallet-windows-x86_64"}
        assert man["packages"]["goosecoin-wallet-linux-x86_64"]["url"] == f"{URL}goosecoin-wallet-3.0.0/goosecoin-wallet-linux-x86_64"
        assert open(os.path.join(d, "SHA256SUMS.txt")).read().count("\n") == 3
        run("prepare", "release", "--version", "3.0.0", "--dist", d, "--log", log)
        out = run("targets", "--dist", d, "--log", log)
        assert rl.fp(PUB1) in out and rl.MANIFEST in out and "SHA256SUMS.txt" in out
        for what, target in (("entry", rl.TO_SIGN), (rl.MANIFEST, rl.MANIFEST), ("SHA256SUMS.txt", "SHA256SUMS.txt")):
            sig = ed.sign(SEED1, open(os.path.join(d, target), "rb").read()).hex()
            run("attach", what, "--dist", d, "--log", log, "--sig", sig)
        run("append", log, os.path.join(d, rl.LINE_FILE), "--dist", d, "--tag", "goosecoin-wallet-3.0.0")
        assert "OK: 1 line(s)" in run("verify", log)
        assert ed.verify(bytes.fromhex(PUB1), open(os.path.join(d, rl.MANIFEST), "rb").read(),
                         bytes.fromhex(open(os.path.join(d, rl.MANIFEST + ".sig")).read().strip()))
        # a signature of the wrong file is refused
        sig = ed.sign(SEED1, b"something else").hex()
        assert "not by the release key" in run("attach", rl.MANIFEST, "--dist", d, "--log", log, "--sig", sig, ok=False)


def test_recovery_key_and_strict_entries():
    seed_r = hashlib.sha256(b"goosecoin release log TEST recovery key").digest()
    pub_r = ed.public_key(seed_r).hex()
    with tempfile.TemporaryDirectory() as root:
        log = empty_log(root)
        d = os.path.join(root, "r")
        release_files(d, "1.0.0")
        line = add(log, d, "release", "--version", "1.0.0")
        run("append", log, line, "--dist", d)
        k = os.path.join(root, "k")

        def rec(*args, ok=True):
            return run_r(pub_r, *args, ok=ok)

        # with a recovery key, the release key cannot move itself
        rec("prepare", "key", "--new-key", PUB2, "--why", "move", "--dist", k, "--log", log)
        kf = key_file(k, SEED1)
        assert "not the key that signs" in rec("sign", "--dist", k, "--log", log, "--key-file", kf, ok=False)
        msg = open(os.path.join(k, rl.TO_SIGN), "rb").read()
        rec("attach", "entry", "--dist", k, "--log", log, "--sig", ed.sign(SEED1, msg).hex(), ok=False)
        rec("attach", "entry", "--dist", k, "--log", log, "--sig", ed.sign(seed_r, msg).hex())
        rec("append", log, os.path.join(k, rl.LINE_FILE))
        assert f"key now {rl.fp(PUB2)}" in rec("verify", log)
        # the same log without the recovery key is refused (line 2 is not signed by the release key)
        run("verify", log, ok=False)
    # one spelling only: spaces, unsorted keys or a trailing new line inside a value are refused
    for bad in ['{"kind": "x"}', '{"log":"a","kind":"x"}', '{"kind":"x","n":1.0}', '{"kind":"x","v":NaN}']:
        try:
            rl.loads_entry(bad)
            raise AssertionError(bad)
        except rl.Bad:
            pass
    assert rl.VERSION_RE.fullmatch("1.0.0\n") is None


def run_r(pub_r, *args, ok=True):
    p = subprocess.run([sys.executable, "-I", TOOL, "--root", PUB1, "--recovery", pub_r, *args], capture_output=True, text=True)
    if ok and p.returncode != 0:
        raise AssertionError(p.stdout + p.stderr)
    if not ok and p.returncode == 0:
        raise AssertionError("expected a refusal:\n" + p.stdout)
    return p.stdout + p.stderr


def test_package_must_be_on_the_release_page():
    with tempfile.TemporaryDirectory() as root:
        log = empty_log(root)
        d = os.path.join(root, "r")
        release_files(d, "1.0.0")
        man = json.load(open(os.path.join(d, rl.MANIFEST)))
        man["packages"]["goosecoin-wallet-linux-x86_64"]["url"] = "https://example.com/evil"
        open(os.path.join(d, rl.MANIFEST), "w").write(json.dumps(man, indent=1, sort_keys=True))
        line = add_bad(log, d, "release page")
        out = run("append", log, line, "--dist", d, ok=False)
        assert "release page" in out, out


def one_release(root, ver="1.0.0"):
    """An empty log, a release folder for `ver` with its signed line: (log, folder, line file)."""
    log = empty_log(root)
    d = os.path.join(root, "r-" + ver)
    release_files(d, ver)
    return log, d, add(log, d, "release", "--version", ver)


def test_gate_checks_every_file_of_the_release():
    """G-11 (audit U3): the gate refuses a release unless every program, both .sig files and both lists agree."""
    import shutil

    def refused(change, why):
        with tempfile.TemporaryDirectory() as root:
            log, d, line = one_release(root)
            change(d)
            out = run("append", log, line, "--dist", d, ok=False)
            assert why in out, (why, out)
            assert not open(log).read(), "nothing may be appended"

    lin, win = rl.PACKAGES

    def only_three(d):                      # the audit's proof: the line, the manifest and SHA256SUMS.txt only
        for n in os.listdir(d):
            if n not in (rl.MANIFEST, "SHA256SUMS.txt", rl.LINE_FILE):
                os.remove(os.path.join(d, n))

    def swap(d):                            # same size, other bytes: a program changed after CI built it
        b = bytearray(open(os.path.join(d, lin), "rb").read())
        b[0] ^= 1
        open(os.path.join(d, lin), "wb").write(bytes(b))

    def bad_sig(d):
        open(os.path.join(d, "SHA256SUMS.txt.sig"), "w").write(ed.sign(SEED2, b"x").hex() + "\n")

    refused(only_three, ".sig is missing")
    refused(lambda d: os.remove(os.path.join(d, win)), f"{win} is not in")
    refused(swap, f"{lin} is not the file SHA256SUMS.txt names")

    refused(lambda d: os.remove(os.path.join(d, rl.MANIFEST + ".sig")), rl.MANIFEST + ".sig is missing")
    refused(bad_sig, "SHA256SUMS.txt.sig is not a signature by the release key")
    refused(lambda d: open(os.path.join(d, "goosecoin-wallet-extra.zip"), "wb").write(b"?"),
            "goosecoin-wallet-extra.zip is on the release but not in SHA256SUMS.txt")
    refused(lambda d: open(os.path.join(d, "GOOSECOIN-Setup.exe"), "wb").write(b"?"),
            "GOOSECOIN-Setup.exe is on the release but not in SHA256SUMS.txt")
    refused(lambda d: open(os.path.join(d, "goosecoin-wallet-extra.json"), "wb").write(b"{}"),
            "goosecoin-wallet-extra.json is on the release but not in SHA256SUMS.txt")

    # a file for people (the zip), listed and signed, that is not on the release
    with tempfile.TemporaryDirectory() as root:
        log = empty_log(root)
        d = os.path.join(root, "r")
        release_files(d, "1.0.0")
        z = "goosecoin-wallet-1.0.0-windows-x86_64.zip"
        open(os.path.join(d, z), "wb").write(b"zip")
        open(os.path.join(d, "SHA256SUMS.txt"), "a", newline="\n").write(f"{hashlib.sha256(b'zip').hexdigest()}  {z}\n")
        line = add(log, d, "release", "--version", "1.0.0")
        os.remove(os.path.join(d, z))
        assert f"{z} (listed in SHA256SUMS.txt) is not in" in run("append", log, line, "--dist", d, ok=False)

    # a manifest without the Windows program, signed and listed properly, is still refused (audit I3)
    with tempfile.TemporaryDirectory() as root:
        log = empty_log(root)
        d = os.path.join(root, "r")
        release_files(d, "1.0.0")
        man = json.load(open(os.path.join(d, rl.MANIFEST)))
        del man["packages"][win]
        open(os.path.join(d, rl.MANIFEST), "w").write(json.dumps(man, indent=1, sort_keys=True))
        line = add_bad(log, d, f"the release has no {win}")
        assert f"the release has no {win}" in run("append", log, line, "--dist", d, ok=False)

    # and a good folder goes in; the tag must be the release's
    with tempfile.TemporaryDirectory() as root:
        log, d, line = one_release(root)
        assert "this release is goosecoin-wallet-9.9.9" in run("append", log, line, "--dist", d, "--tag",
                                                              "goosecoin-wallet-9.9.9", ok=False)
        run("append", log, line, "--dist", d, "--tag", "goosecoin-wallet-1.0.0")
        assert "OK: 1 line(s)" in run("verify", log)
        shutil.rmtree(d)


def test_only_the_entry_that_was_checked_is_appended():
    """The append job names the line file its check job read: another one, signed and valid too, is refused."""
    with tempfile.TemporaryDirectory() as root:
        log, d, line = one_release(root)
        seen = hashlib.sha256(open(line, "rb").read()).hexdigest()

        def append(entry):
            return ["append", log, line, "--dist", d, "--tag", "goosecoin-wallet-1.0.0", "--entry-sha256", entry]

        add(log, d, "release", "--version", "1.0.0", t=1764633601)                 # the swap: the same release again
        for entry in (seen, ""):                                                   # and a check that named none
            assert "not the one that was checked" in run(*append(entry), ok=False)
        assert not open(log).read(), "nothing may be appended"
        add(log, d, "release", "--version", "1.0.0")
        run(*append(seen))
        assert "OK: 1 line(s)" in run("verify", log)
    flow = open(os.path.join(rl.REPO, ".github", "workflows", "release-log.yml"), encoding="utf-8").read()
    assert "ENTRY: ${{ needs.check.outputs.entry }}" in flow and '--entry-sha256 "$ENTRY"' in flow


def test_a_new_line_is_not_dated_ahead():
    """A release or key line dated more than 10 minutes ahead is refused before it is signed, and again before it
    is appended. An old date is taken, and a withdraw's date is not looked at."""
    with tempfile.TemporaryDirectory() as root:
        log, d, line = one_release(root)
        t = json.loads(open(line).read().split(" ", 1)[1])["time"]

        def prepare(*entry, at, ok=True):
            return run("--now", str(t), "prepare", *entry, "--dist", d, "--log", log, "--time", str(at), ok=ok)

        for entry in (("release", "--version", "1.0.0"), ("key", "--new-key", PUB2, "--why", "test")):
            out = prepare(*entry, at=t + 601, ok=False)
            assert "this computer's clock says 2025-12-02 00:00 UTC" in out and "in a few minutes" in out, out
            assert "Dated 2025-12-02 00:10 UTC: compare with your phone" in prepare(*entry, at=t + 600)
            prepare(*entry, at=t - 30 * 86400)
        assert "is dated 2025-12-02 00:00 UTC" in run("--now", str(t - 601), "append", log, line, "--dist", d, ok=False)
        assert not open(log).read(), "nothing may be appended"
        run("--now", str(t + 30 * 86400), "append", log, line, "--dist", d)
        far = add(log, os.path.join(root, "w"), "withdraw", "--version", "1.0.0", "--why", "a bug", t=4102444800)
        run("append", log, far)                                  # dated 2100, by a clock that is wrong


def test_a_build_checkpoint_is_a_line_of_the_log():
    """A build's CHECKPOINT is `<lines> <head>` of the log at one of its lines, as the wallet checks it
    (goose_update::Checkpoint) and written one way only. Empty only while the log has no line."""
    with tempfile.TemporaryDirectory() as root:
        log = build_log(root)
        head = [hashlib.sha256(l.encode()).hexdigest() for l in open(log).read().splitlines()]
        src = os.path.join(root, "lib.rs")

        def fits(text, ok=True):
            open(src, "w").write(f'    pub const CHECKPOINT: &str = "{text}";\n')
            return run("checkpoint", log, "--source", src, ok=ok)

        for good in (f"5 {head[4]}", f"3 {head[2]}"):            # the whole log; the log has grown since
            assert "OK" in fits(good)
        # none: only while the log has no line
        assert "is not a line of this log (5 line(s))" in fits("", ok=False)
        none = empty_log(os.path.join(root, "r0"))
        assert "OK" in run("checkpoint", none, "--source", src)
        for bad in (f"6 {head[4]}", f"4 {head[4]}", f"5 {head[4][:-1]}0", f"05 {head[4]}", f"5  {head[4]}", "5",
                    f"0 {rl.ZERO}", f"5 {head[4].upper()}"):
            assert "is not a line of this log" in fits(bad, ok=False), bad
        open(src, "w").write("no checkpoint here\n")
        assert "does not set CHECKPOINT" in run("checkpoint", log, "--source", src, ok=False)
        # the wallet's own source sets it once (it is of the real log, so no line of an empty one)
        try:
            rl.main(["checkpoint", none])
        except SystemExit as x:
            assert "is not a line of this log" in str(x), x


def test_check_a_downloaded_release():
    """`check` (docs/VERIFY.md): a person's downloaded release against the log."""
    with tempfile.TemporaryDirectory() as root:
        log, d, line = one_release(root)
        run("append", log, line, "--dist", d)
        out = run("check", "--dist", d, "--log", log)
        assert "OK: 1.0.0 (goosecoin-wallet-1.0.0) is line 0" in out and "2 file(s)" in out, out
        # only the Linux program downloaded: --partial checks what is there
        os.remove(os.path.join(d, rl.PACKAGES[1]))
        assert "is not in" in run("check", "--dist", d, "--log", log, ok=False)
        assert "1 file(s)" in run("check", "--dist", d, "--log", log, "--partial")
        # a download under another name is not passed over, and a folder with none of the files is not OK
        os.rename(os.path.join(d, rl.PACKAGES[0]), os.path.join(d, "goosecoin-wallet (1)"))
        out = run("check", "--dist", d, "--log", log, "--partial", ok=False)
        assert "goosecoin-wallet (1) is in the folder but not in SHA256SUMS.txt (keep only the release's" in out, out
        os.remove(os.path.join(d, "goosecoin-wallet (1)"))
        assert "nothing was checked" in run("check", "--dist", d, "--log", log, "--partial", ok=False)
        # a release that is not in the log, and one that was withdrawn
        assert "not in the release log" in run("check", "--dist", d, "--log", log, "--tag", "goosecoin-wallet-2.0.0", ok=False)
        w = os.path.join(root, "w")
        # only a version that is in the log can be withdrawn: refused before signing, and a signed line at the gate
        out = run("prepare", "withdraw", "--version", "1.0.1", "--why", "a bug", "--dist", w, "--log", log, ok=False)
        assert "1.0.1 is not a release in this log: nothing to withdraw (download the log again" in out, out
        assert not os.path.exists(w)
        body = rl.entry_json({"log": rl.LOG_NAME, "n": 1, "prev": hashlib.sha256(open(log, "rb").read()[:-1]).hexdigest(),
                              "time": 1764633600, "kind": "withdraw", "version": "1.0.1", "why": "a bug"})
        open(line, "w").write(ed.sign(SEED1, rl.DOMAIN + body.encode()).hex() + " " + body + "\n")
        assert "1.0.1 is not a release in this log" in run("append", log, line, ok=False)
        run("append", log, add(log, w, "withdraw", "--version", "1.0.0", "--why", "a bug"))
        assert "WITHDRAWN" in run("check", "--dist", d, "--log", log, "--partial", ok=False)


def test_sign_shows_the_programs_and_waits_for_yes():
    """g reads each program's SHA-256 and types yes before anything is signed."""
    with tempfile.TemporaryDirectory() as root:
        log = empty_log(root)
        d = os.path.join(root, "r")
        release_files(d, "1.0.0")
        run("prepare", "release", "--version", "1.0.0", "--dist", d, "--log", log)
        kf = key_file(root, SEED1)
        cmd = [sys.executable, "-I", TOOL, "--root", PUB1, "sign", "--dist", d, "--log", log, "--key-file", kf]
        p = subprocess.run(cmd, input="no\n", capture_output=True, text=True)
        assert p.returncode != 0 and "nothing was signed" in p.stderr, p.stdout + p.stderr
        assert not os.path.exists(os.path.join(d, rl.LINE_FILE))
        sha = json.load(open(os.path.join(d, rl.MANIFEST)))["packages"][rl.PACKAGES[0]]["sha256"]
        assert sha in p.stdout and "the file in this folder matches" in p.stdout, p.stdout
        assert not any(n.endswith(".sig") for n in os.listdir(d))
        p = subprocess.run(cmd, input="yes\n", capture_output=True, text=True)
        assert p.returncode == 0 and os.path.exists(os.path.join(d, rl.LINE_FILE)), p.stdout + p.stderr
        # a program in the folder that is not the manifest's is refused before the question
        open(os.path.join(d, rl.PACKAGES[0]), "ab").write(b"!")
        p = subprocess.run(cmd, input="yes\n", capture_output=True, text=True)
        assert p.returncode != 0 and "is not the size the manifest names" in p.stderr, p.stdout + p.stderr
        # a manifest that is not the expected shape is refused cleanly, never a crash
        open(os.path.join(d, rl.MANIFEST), "w").write("[1]")
        p = subprocess.run(cmd, input="yes\n", capture_output=True, text=True)
        assert p.returncode != 0 and "REFUSED" in p.stderr and "Traceback" not in p.stderr, p.stderr
    # a file name that a command would read as an option is refused
    with tempfile.TemporaryDirectory() as root:
        p = os.path.join(root, "SHA256SUMS.txt")
        open(p, "w").write("0" * 64 + "  -h\n")
        try:
            rl.read_sums(p)
            raise AssertionError("-h")
        except rl.Bad:
            pass


def test_only_what_was_shown_is_signed():
    """Nothing in the folder gets a signature unless the line names it and the person saw it."""
    with tempfile.TemporaryDirectory() as root:
        log = empty_log(root)
        kf = key_file(root, SEED1)

        def folder(name, *entry, files=True):
            d = os.path.join(root, name)
            if files:
                release_files(d, "1.0.0")
            run("prepare", *entry, "--dist", d, "--log", log)
            return d

        def refused(d, why):
            for cmd in (["sign", "--key-file", kf, "--yes"], ["targets"]):
                out = run(cmd[0], "--dist", d, "--log", log, *cmd[1:], ok=False)
                assert why in out and "Traceback" not in out, out
            assert not any(n.endswith(".sig") or n == rl.LINE_FILE for n in os.listdir(d)), os.listdir(d)

        release = ("release", "--version", "1.0.0")
        # another manifest where SHA256SUMS.txt should be, also when the line names it
        d = os.path.join(root, "swap")
        other = release_files(d, "1.0.0").replace(b"published", b"Published")
        open(os.path.join(d, "SHA256SUMS.txt"), "wb").write(other)
        run("prepare", *release, "--dist", d, "--log", log)
        refused(d, "SHA256SUMS.txt")
        # bytes that would pass as a log line where the manifest should be
        d = os.path.join(root, "line")
        release_files(d, "1.0.0")
        run("prepare", *release, "--dist", d, "--log", log)
        os.replace(os.path.join(d, rl.TO_SIGN), os.path.join(d, rl.MANIFEST))
        entry = open(os.path.join(d, rl.ENTRY_JSON), "rb").read()
        open(os.path.join(d, rl.TO_SIGN), "wb").write(rl.DOMAIN + entry)
        refused(d, "is not the one in the entry")
        # a file changed after the line was made
        for name in (rl.MANIFEST, "SHA256SUMS.txt"):
            d = folder("late" + name, *release)
            open(os.path.join(d, name), "ab").write(b"\n")
            refused(d, "is not the one in the entry")
        # bytes to sign that are not the line shown
        d = folder("bytes", *release)
        open(os.path.join(d, rl.TO_SIGN), "ab").write(b" ")
        refused(d, "run prepare again")
        # a file for people is shown too, not only the two programs
        d = os.path.join(root, "zip")
        release_files(d, "1.0.0")
        sha = hashlib.sha256(b"zip for people").hexdigest()
        open(os.path.join(d, "goosecoin-wallet-1.0.0.zip"), "wb").write(b"zip for people")
        open(os.path.join(d, "SHA256SUMS.txt"), "a", newline="\n").write(f"{sha}  goosecoin-wallet-1.0.0.zip\n")
        run("prepare", *release, "--dist", d, "--log", log)
        for cmd in (["targets"], ["sign", "--key-file", kf, "--yes"]):
            assert f"{sha}  goosecoin-wallet-1.0.0.zip" in run(cmd[0], "--dist", d, "--log", log, *cmd[1:])
        # a withdraw or key line signs the line only, whatever else lies in the folder
        _, d, line = one_release(root)                           # the release to withdraw
        run("append", log, line, "--dist", d)
        for entry in (("withdraw", "--version", "1.0.0", "--why", "test"), ("key", "--new-key", PUB2, "--why", "test")):
            d = folder(*entry[:1], *entry)
            assert "SHA256SUMS.txt" not in run("targets", "--dist", d, "--log", log)
            run("sign", "--dist", d, "--log", log, "--key-file", kf, "--yes")
            assert os.path.exists(os.path.join(d, rl.LINE_FILE))
            assert not any(n.endswith(".sig") for n in os.listdir(d)), os.listdir(d)


def test_keygen_makes_a_seed_file_and_pubkey_reads_it():
    """keygen: 64 hex digits for this user only, never over a file, never inside a git repository; pubkey
    gives the same public key that signing uses (the seed is used directly, with no hashing first)."""
    with tempfile.TemporaryDirectory() as root:
        kf = os.path.join(root, "k.txt")
        out = run("keygen", "--out", kf)
        seed = bytes.fromhex(open(kf).read().strip())
        assert len(seed) == 32 and (os.stat(kf).st_mode & 0o077) == 0
        pk = ed.public_key(seed).hex()
        assert pk in out and len(pk) == 2624
        assert run("pubkey", "--key-file", kf).splitlines()[0] == pk
        assert "REFUSED" in run("keygen", "--out", kf, ok=False)                   # never over a file
        open(kf, "w").write("zz\n")
        assert "64 hex digits" in run("pubkey", "--key-file", kf, ok=False)
    assert "inside a git repository" in run("keygen", "--out", os.path.join(HERE, "k-test.txt"), ok=False)
    assert not os.path.exists(os.path.join(HERE, "k-test.txt"))


def test_whole_numbers_every_reader_reads():
    """G-51 (audit U11): a number the wallet's JSON reader refuses never reaches the log."""
    for n in (2 ** 53, 0):
        rl.loads_entry('{"kind":"x","v":%d}' % n)
    for n in ("9" * 400, str(2 ** 53 + 1), "-1"):
        try:
            rl.loads_entry('{"kind":"x","v":%s}' % n)
            raise AssertionError(n)
        except rl.Bad as x:
            assert "whole number" in str(x)


def test_the_key_is_the_same_everywhere():
    """G-51, G-10 (audit U4, U11): the release key and the recovery key are written in several places; a
    PR that changes one copy and not the others fails here instead of passing CI."""
    import base64
    repo = rl.REPO

    def read(*p):
        return open(os.path.join(repo, *p), encoding="utf-8").read()

    lib = read("node", "crates", "goose-update", "src", "lib.rs")
    rust = {k: re.findall(r'pub const %s: &str = "([0-9a-f]*)";' % k, lib) for k in ("ROOT_KEY_HEX", "RECOVERY_KEY_HEX")}
    assert rust["ROOT_KEY_HEX"] == [rl.ROOT_KEY], rust
    assert rust["RECOVERY_KEY_HEX"] == [rl.RECOVERY_KEY], rust
    # Goose3 has no goosecoin-2 copies (docs/VERIFY.md, docs/release-key.pem, wallet/wallet/release.json);
    # the key's public page is node/docs/RELEASE-KEY.md.
    assert "`%s`" % rl.ROOT_KEY in read("node", "docs", "RELEASE-KEY.md"), "node/docs/RELEASE-KEY.md"


def write_vectors(out):
    """The Rust tests' inputs: a good log and the release files of its last release."""
    os.makedirs(out, exist_ok=True)
    with tempfile.TemporaryDirectory() as root:
        log = build_log(root)
        open(os.path.join(out, "good.log"), "wb").write(open(log, "rb").read())
        d = os.path.join(root, "r4")
        for src, n in ((rl.MANIFEST, "manifest.json"), ("goosecoin-wallet-linux-x86_64",) * 2):
            open(os.path.join(out, n), "wb").write(open(os.path.join(d, src), "rb").read())
        open(os.path.join(out, "manifest.json.sig"), "w").write(
            ed.sign(SEED2, open(os.path.join(d, rl.MANIFEST), "rb").read()).hex() + "\n")
        open(os.path.join(out, "keys.json"), "w").write(json.dumps({"root": PUB1, "second": PUB2}, indent=1) + "\n")


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--write-vectors":
        write_vectors(sys.argv[2])
        print(f"wrote {sys.argv[2]}")
    else:
        for name, fn in list(globals().items()):
            if name.startswith("test_"):
                fn()
                print("ok", name)
