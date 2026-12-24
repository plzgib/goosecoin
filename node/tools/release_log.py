"""The public release log of the Goose3 wallet: write a line, sign it, check the log, append to it.

The maintainer's release key hardening (card 08:46 UTC 12-02): every release goes in a public, append-only log, and
wallets wait before installing an update by themselves (20 minutes, maintainer 12-04). The format and the wallet's rules are in
node/docs/RELEASES.md; the wallet's own check is node/crates/goose-update (same rules, in Rust).

One line per entry:   <ML-DSA-44 signature, 4,840 hex> <entry JSON>
The signature (ML-DSA-44, FIPS 204, context "goosecoin|release") covers b"goose3 release log v1\\n" + the entry
JSON, byte for byte as in the line. The release key file is one line of 64 hex digits: the 32-byte ML-DSA-44 key
seed, used directly (KeyGen_internal), and `keygen` makes one on the offline PC.

    # with the release files in DIR and the current log (the release-log branch's goosecoin-wallet.log):
    python3 release_log.py manifest --version 3.0.1 --dist DIR                 # goosecoin-wallet-manifest.json + SHA256SUMS.txt
    python3 release_log.py prepare release --version 3.0.1 --dist DIR --log goosecoin-wallet.log
    # then on the signing device, one of:
    python3 release_log.py sign --dist DIR --log goosecoin-wallet.log [--key-file ~/goosecoin-release-key.txt]
    python3 release_log.py targets --dist DIR --log goosecoin-wallet.log       # hardware key: what to sign, then
    python3 release_log.py attach entry --dist DIR --log goosecoin-wallet.log --sig-file entry.sig   # (and the manifest, SHA256SUMS.txt)
    # anyone, anywhere:
    python3 release_log.py verify goosecoin-wallet.log
    python3 release_log.py check --dist DIR --log goosecoin-wallet.log      # a downloaded release, against the log
    # the release-log workflow (CI): checks the new line against the log and every file of the release, then appends it
    python3 release_log.py append goosecoin-wallet.log DIR/release-log-entry.txt --dist DIR --tag TAG

`prepare` also takes `withdraw --version V --why "..."` (pull a release back during the wait) and
`key --new-key HEX --why "..."` (move to a new release key; signed by the recovery key).

This tool never sees a key except in `sign`, which reads a key file on the signing device and nowhere else.
Run it with python3 -I. It needs only the standard library and the ML-DSA-44 library that chain3/native/build.sh
builds from the pinned source (loaded through node/tools/mldsa44.py).
"""
import argparse
import hashlib
import importlib.util
import json
import os
import re
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
# ML-DSA-44 over the project's C shim; loaded by its path, so nothing else can stand in for it
_spec = importlib.util.spec_from_file_location("goose_mldsa44", os.path.join(HERE, "mldsa44.py"))
mldsa44 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(mldsa44)

DOMAIN = b"goose3 release log v1\n"
CONTEXT = b"goosecoin|release"                  # goose_update::CONTEXT
LOG_NAME = "goosecoin-wallet"
# goose_update::official::ROOT_KEY_HEX (ML-DSA-44 public key)
ROOT_KEY = "5475d472eedf6170ad9fd532518ff63c1f27bfe6ee97510c19f04a05eaf6fa8e7af4f70c2b884287080cbf36504671e3e65e36cd2cf7d3a7645e334771db301123286d1d01887300525d6f1589a822d1678726f610666d1f4c4d849819351b0b4a3e34dc6f1d7f10ed5bec79b596775d05d9a541ad9b1908af2b246d9c1685c8c6fbf9a98aadf26107824ffc2c6bfe0c69333ec088a82a0a8c692effd01ba58324bd98f5663b06ec38f20fb8406e32cf1048453724085ef8f159106d055631f198c79dcb87ca20996a79bb9d27bd6d18328ca2d347b40bcd8a5737896f86ba598c82b0c4dbf1ce6442ddc45cdc50083fec2742418a562bdf0fbb50efb6595138c3709a72c65c79e758cf835859ef016da05000e5965da234d5c66210414869f1e2a3a217f697c275ffc9f9c3feb48b1ba0ab5c679abe45a6a05050f98cc4b0c55a5b9d1e5ec589834994cdfd155ba1035ae84ca7ef21cc591b4c8043070d244fb2a319dfc313008e670c08923f09fc2c3c1df49e87dd49efa7111bedb48fdc0fc62716b832fa6ac8b96ed152bb9758227e5f527ae1c0c9cd4a96020cd14ef54f0978616cc99d6e2d3f606ff77241839ec68df98fb65fedad36837461a6d1eff25fe35702e48b87f0e8da7783f98760ba3e1fdf218037cf1e1036248d960be728d71883fcf61f68ede977ea339095b9b84e16e33ba2a1fcadd9d254ff40a8a8e0be34c700273f0c49580b72561a79b887bcf67142feb20eb36191e2c02214d387b0fe5a9114bb6680a3ab4c3aa1656b64fd45cf6448711a745009bd044a17542008d5ce7d5715d7a05dcf831136af8ef202bf44ed55fd14cfe14fc142db754cf555a106d8bf8ff661c0c1c13b18d3e0d016f84bf26e62bcf0cebbd5d59127e4a8ad4bc45347ae09c2f631a6f29184130f6c855ada101123724c9b1c95b3406d56900a2173d217e5551a3f2b6d159588becbf32ddf1ecc5a9b9f0482c00646d103cc692ed65f39cbc5db864355227327dd8fac6ca8b18a4172079d87c104b7abfb0ff7d3186d3beb50edf1b71e1940b7b7ffc480c3e9e0fdcf695038679458e4f3aca64fc77b740959b4496d32c6f85828652f4dca34c42ec2495477ea559c14971176a97715cd425b0dd1e4da565940353187c17c398a0957120b31818c92aee176cc16344f566274ffbcfd1ccdca42a184ac69fa83e07504729b18724cfe52b69411a16f0686cd2c3850d179e20a09c1bb9b8869205cd9d3d4d2425737f00ff9d5761944e99dd7d8f4d8e602c2784e0acab81179588b81f1e9dfc42110d3af2c95f7632b55f40c815d852d0646966d8d0f91fd17ebe934e72051f0840bdbcce07c33082800d5190b60be4e2ecf5cfb4590f742724ad66eb8f93684a69a7e4b65f66f3f8812515ae05419cd3e67383879f056e45e1e75040a0c7891421d337b02f1176b1935683505c775e6c4478d4e8fc8944408f0d2fcc9f53100ff7020d54e38638fa34d6e4789203a234ba42f6f4c6bb7f4d5c4994b37394bc3605f92eeec2c799f4d870ddb5c2a1aedab987bc77e1cae329e1c259c0f2eb5c80ff649bc858aaa4812b0021b823fd67f5662ec1aad31582528e88bd33db06f20f1455267d9e75c47c9d7e61ad6e2f45359a1871eb8cacc649ab2aff9df0c5db7f96eb4afe7f9eea7ef9e23ad7f3de24442827d134f79148be5133dfe1fdbb4d97a0cb05c3e5a99d3093af917aca3651245755cc13d7de48bf7748fd0103bae08d90539df011233f70ea378c1a416ae358d12363d675a9634916c3b94dddb7ca90f619a9a626093ca74dc32a8934520395ba9f9e3281131400aac42b129748fbfae6cf8d618"
# the only key that may sign a `key` line (goose_update::official::RECOVERY_KEY_HEX)
RECOVERY_KEY = "5133ff5e65ab88b1aa4cf810799b1f1be9d76acb62b854a9a8d8aa464f4d0d85cbb0ed3808b4bbb8dabc27fe539c744f789bc44856fc0647bc293a73f374715dc6b6b24030ffc961722a6774dfb20d408ae37731b56a7e5257dfc30cc17bfd616d43e2664e37ea4de6bd2d241e17f9bac5e972e5368f72bfef74ffb86ec00982fae17b0e1c2ce6e19ec0797db44e09df87e8623da41591edb8ac8df4d26c285d3a0fdb2d0c9d58814437eaf0507370873894c80508fb1fa8ac72f851dac1bc4bd34073a3ea7e2bdbb888b6418d756ff01b148fbc22378073b5ca0ee9abfbb42ef3832876507c81918d2a91ea1f0b04ab55feb1e0817f9825a9bee4490eebd46fc7a60114734bcb4d462270361877aa3350ac06af678bf69a7ab2f6b4db581ad0cdba0f63eb65fa446d01178bdb322092b4a55281947457057df21c0aee57fc5fcd7231b09620151a4c329d1b286cd03af5569ccf6f7be4cb7808d79456986f31aa2c8de2ca5529afe7d4e14510c0b4c88c92314d1848a8985cf10fdfe2cc1bbb64012f821360e87c97b4f2a2ae4d3de83c2d47406811871b4501b6d7ec973a66b53c8f907dfdc34e1aec0ca02411b9703f2f8310476149d781486e4f66674ba039c56cd7bc4ca37ed9c323f4b8fc06d6f91d2ba7c70b7f9bdabb4b2dd4d6cecdeabafd08acf742f3198012caba7a212b01e941c064ed6b559f12790ba2b7e09f6bdef038e8785817ed0d3210b9bf73934adfc3a6062139aac80c43f9db573d6075211c7142b1f69f6c5630136bb873f41cc91b8aabb205698006e61d70cf3d1ae17975ff19270e8ab900045f37012e47dbdd3742151e9a73b27e1af8bc6f1fc35cc64ff836888e76ccfbaa4ba09afc0b232de8aa3b6f308e5c9b21e7faeaf08653f15689fb05b85d23dd08962e507cfe822dbd8e373fd14d7641928d8d448557d442f70a2d80cbf3d3853acdc40e82878107b2197869216aeccb9c800b490eba66246427142e0976b4a1980476e14bbe8c59f182e2c6bb4bfb00222fcb97d78b4e8312e1bf21587d98ec11073685a3bec3b8e9320e721c2281aeffc9bffd03f784a62ffaa78471c282b942520ecd757aca9f32d40167b22001b6191ca1f42622982af06dc156bfdd8b98bd2261ae3c8538af20a0cb935fde8a115f9cad8c86985b43982bbf01f2da8cd7670dec6074fcd51b277bde651df4938b7d904d7db3e9c8934f6e9c44aaa8fbab529bc2c9739436765316353ac8d94d966256395ba4cd317a7a8442921283e0cc59d37e721b153cbdc753500db9c4c697fc5c506f83c5dbd15ac06037f6f3fa22c0637115332ae52eb6fac4129f079e7eb17e8cf8bac3f7b3a44ed71ef7ff09b43a37f226e733febedeb34e8516e48896cdce941a52eaab72afeb49ce30f497c54eb7cab17aa45dc049f910083eb65fe7a5ce846e83f38b3f0ab378e202b687faa42659143c17eab5df9222eef9f806b6595b08cb1a6d0b46115f7e5b7d2883367f4908cc273b3ff86612504ee61196f6743f4a94303d893ff79ea279ad1b7b3f916226b51f3bc9dbb05c5c92a3cf9d171288e4495217772767b1af572cb60f2e7c785aecc55aced64f65d9d187abd61703cca5ec8de63d9650307357b5d707258a14f4a748f0a6248ab9b006ef64621a5f1d320cf6daf75c60c02a2a6a57649617117e763b64a9efac67934f815c71618c22adbef005387e94e0d7d669b3652a3444a4ac72e761ceae0208b48cd0c4a659c59aa91efda593af827a5e3aa0e7e34ff886a7ab1ea845915796bbafa2dcb0139ad87956bcd95db288f2f00d010305dba403f6ddcba92cc0ac48fed07dce60e6c52092efa4"
MANIFEST = "goosecoin-wallet-manifest.json"     # not manifest.json: goosecoin-2's wallets read that one
MAX_PACKAGE = 64 << 20
MAX_MANIFEST = 64 << 10                         # goose_update::MAX_MANIFEST_BYTES
RELEASES_URL = "https://github.com/plzgib/goosecoin/releases/download/"
MAX_LINE = 16_384                               # goose_update::MAX_LINE_BYTES
MAX_LOG = 16 << 20                              # goose_update::MAX_LOG_BYTES
MAX_INT = 1 << 53
ZERO = "0" * 64
VERSION_RE = re.compile(r"^(0|[1-9][0-9]{0,5})\.(0|[1-9][0-9]{0,5})\.(0|[1-9][0-9]{0,5})$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
SIG_HEX = 2 * 2420
HEXSIG = re.compile(r"^[0-9a-f]{%d}$" % SIG_HEX)
HEXKEY = re.compile(r"^[0-9a-f]{2624}$")


def fp(key):
    """A short name for a key in messages: the first 16 hex digits of its SHA-256."""
    return hashlib.sha256(bytes.fromhex(key)).hexdigest()[:16]


def verify_sig(key, msg, sig_hex):
    return mldsa44.verify(bytes.fromhex(key), msg, CONTEXT, bytes.fromhex(sig_hex))
TAG_RE = re.compile(r"^[A-Za-z0-9._-]{1,64}$")
KIND_RE = re.compile(r"^[A-Za-z0-9_]{1,32}$")
ENTRY_JSON = "release-log-entry.json"
TO_SIGN = "release-log-entry.to-sign"
LINE_FILE = "release-log-entry.txt"


class Bad(Exception):
    pass


def sha256(b):
    return hashlib.sha256(b).hexdigest()


def version(s):
    m = VERSION_RE.fullmatch(s or "")
    if not m:
        raise Bad(f"version {s!r} is not like 1.2.3")
    return tuple(int(x) for x in m.groups())


def words_ok(w):
    return isinstance(w, str) and len(w.encode()) <= 300 and not any(ord(c) < 32 or 127 <= ord(c) < 160 for c in w)


def entry_json(e):
    """One spelling: keys sorted, no spaces, ASCII only."""
    return json.dumps(e, sort_keys=True, separators=(",", ":"), ensure_ascii=True)


def _no_constant(c):
    raise ValueError(c)


def _plain(v, depth=0):
    """Only what every JSON reader reads the same way: no deep nesting, no lone surrogates, no floats."""
    if depth > 16:
        raise Bad("the entry is nested too deep")
    if isinstance(v, dict):
        for k, x in v.items():
            _plain(k, depth + 1)
            _plain(x, depth + 1)
    elif isinstance(v, list):
        for x in v:
            _plain(x, depth + 1)
    elif isinstance(v, str):
        try:
            v.encode("utf-8")
        except UnicodeEncodeError:
            raise Bad("the entry has a broken character")
    elif isinstance(v, float):
        raise Bad("the entry has a number with a fraction")
    elif isinstance(v, int) and not isinstance(v, bool) and not 0 <= v <= MAX_INT:
        # the wallet (serde_json) reads numbers past a float's range as no number at all: a line it would
        # refuse must never reach the log, so only whole numbers every JSON reader reads exactly
        raise Bad("the entry has a whole number outside 0 to 2^53")


def loads_entry(body):
    """The entry, strictly: one spelling only (sorted keys, no spaces, ASCII), as entry_json writes it."""
    try:
        e = json.loads(body, parse_constant=_no_constant)
    except (ValueError, RecursionError):
        raise Bad("the entry is not JSON")
    if not isinstance(e, dict):
        raise Bad("the entry is not a JSON object")
    _plain(e)
    if entry_json(e) != body:
        raise Bad("the entry is not written in its one spelling (sorted keys, no spaces, ASCII)")
    return e


def check_line(line, n, prev, key):
    """One line, as the wallet checks it. Returns (entry dict, key after it)."""
    if len(line.encode()) > MAX_LINE:
        raise Bad("longer than its bound")
    if len(line) < SIG_HEX + 2 or line[SIG_HEX] != " " or not HEXSIG.fullmatch(line[:SIG_HEX]):
        raise Bad("not <signature> <entry>")
    body = line[SIG_HEX + 1:]
    e = loads_entry(body)
    # a key move is signed by the recovery key when there is one; everything else by the key in force
    signer = RECOVERY_KEY if (e.get("kind") == "key" and RECOVERY_KEY) else key
    if not verify_sig(signer, DOMAIN + body.encode(), line[:SIG_HEX]):
        raise Bad("the signature is not the release key's" if signer == key
                  else "a key move must be signed by the recovery key")
    return check_entry(body, n, prev, key)


def signer_of(body, key):
    """The key that must sign this entry."""
    e = loads_entry(body)
    return RECOVERY_KEY if (e.get("kind") == "key" and RECOVERY_KEY) else key


def check_entry(body, n, prev, key):
    """Everything about a line but its signature. Returns (entry dict, key after it)."""
    e = loads_entry(body)
    if not isinstance(e, dict):
        raise Bad("the entry is not a JSON object")
    if e.get("log") != LOG_NAME:
        raise Bad(f"an entry of another log ({e.get('log')!r})")
    if type(e.get("n")) is not int or e["n"] != n:
        raise Bad(f"numbered {e.get('n')!r}, expected {n}")
    if e.get("prev") != prev:
        raise Bad("prev is not the SHA-256 of the line before")
    t = e.get("time")
    if type(t) is not int or not 0 <= t < 1 << 40:
        raise Bad("no time")
    common = {"log", "n", "prev", "time", "kind"}
    kind = e.get("kind")

    def only(extra):
        unknown = set(e) - common - set(extra)
        if unknown:
            raise Bad(f"unknown field {sorted(unknown)[0]}")
        for k in extra:
            if not isinstance(e.get(k), str):
                raise Bad(f"no text {k}")

    if kind == "release":
        only(["version", "tag", "manifest_sha256", "sums_sha256"])
        version(e["version"])
        if not TAG_RE.fullmatch(e["tag"]):
            raise Bad("the tag has other characters")
        for k in ("manifest_sha256", "sums_sha256"):
            if not HEX64.fullmatch(e[k]):
                raise Bad(f"{k} is not 64 lower-case hex digits")
    elif kind == "withdraw":
        only(["version", "why"])
        version(e["version"])
        if not words_ok(e["why"]):
            raise Bad("why is too long or has control characters")
    elif kind == "key":
        only(["new_key", "why"])
        if not HEXKEY.fullmatch(e["new_key"]):
            raise Bad("new_key is not 64 lower-case hex digits")
        if e["new_key"] == key:
            raise Bad("the new key is the same key")
        if not words_ok(e["why"]):
            raise Bad("why is too long or has control characters")
        key = e["new_key"]
    elif not (isinstance(kind, str) and KIND_RE.fullmatch(kind)):
        raise Bad("the kind has other characters")
    return e, key


def read_log(path, root=ROOT_KEY):
    """The whole log, checked from line 1. Returns (entries, lines, key in force). A log that is not at `path` is
    refused, never read as an empty one."""
    raw = open(path, "rb").read()
    if len(raw) > MAX_LOG:
        raise Bad("the release log is larger than its bound")
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        raise Bad("the release log is not UTF-8 text")
    if text and not text.endswith("\n"):
        raise Bad("the release log does not end with a new line")
    lines = text[:-1].split("\n") if text else []
    entries, prev, key, top = [], ZERO, root, None
    for i, line in enumerate(lines):
        try:
            e, key = check_line(line, i, prev, key)
        except Bad as x:
            raise Bad(f"release log line {i + 1}: {x}")
        if e["kind"] == "release":
            v = version(e["version"])
            if top is not None and v <= top:
                raise Bad(f"release log line {i + 1}: version {e['version']} is not above the last release")
            top = v
        entries.append(e)
        prev = sha256(line.encode())
    return entries, lines, key


def check_new(e, entries, now):
    """What only a new line must meet (the log's own lines stand as they are). A withdraw names a release of this
    log; its time is read by no wallet. A wallet counts its wait from a release or key line's time when that is
    later than its own clock, so one dated ahead of now would hold the update back for every wallet: 10 minutes
    ahead at most (an honest clock is within that, one set to another time zone is not)."""
    if e["kind"] == "withdraw":
        if not any(x["kind"] == "release" and x["version"] == e["version"] for x in entries):
            raise Bad(f"{e['version']} is not a release in this log: nothing to withdraw (download the log again;"
                      " it can be 5 minutes old)")
    elif e["time"] - now > 600:
        at, clock = (time.strftime("%Y-%m-%d %H:%M UTC", time.gmtime(t)) for t in (e["time"], now))
        raise Bad(f"the entry is dated {at} and this computer's clock says {clock}: a new line may be 10 minutes"
                  " ahead at most (set the wrong clock right and prepare the line again, or run the workflow again"
                  " in a few minutes)")


PACKAGES = ("goosecoin-wallet-linux-x86_64", "goosecoin-wallet-windows-x86_64")


def read_sums(path):
    """SHA256SUMS.txt exactly as sha256sum writes it: one `<sha256>  <file>` line per file."""
    try:
        text = open(path, "rb").read().decode("ascii")
    except UnicodeDecodeError:
        raise Bad("SHA256SUMS.txt is not plain text")
    if not text.endswith("\n"):
        raise Bad("SHA256SUMS.txt does not end with a new line")
    sums = {}
    for i, line in enumerate(text[:-1].split("\n")):
        # a name starts with a letter or digit: never read as an option by a command it is given to
        m = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9][A-Za-z0-9._-]{0,99})", line)
        if not m:
            raise Bad(f"SHA256SUMS.txt line {i + 1} is not `<sha256>  <file>`")
        if m.group(2) in sums:
            raise Bad(f"SHA256SUMS.txt lists {m.group(2)} twice")
        sums[m.group(2)] = m.group(1)
    if not sums:
        raise Bad("SHA256SUMS.txt lists no file")
    return sums


def check_sig(dist, name, key):
    """<name>.sig (hex text) must be the key's signature of <name>'s exact bytes, as wallets check it."""
    p = os.path.join(dist, name + ".sig")
    if not os.path.exists(p):
        raise Bad(f"{name}.sig is missing (wallets would refuse the release)")
    s = open(p, "rb").read().decode("ascii", "replace").strip().lower()
    if not HEXSIG.fullmatch(s):
        raise Bad(f"{name}.sig is not a signature")
    if not verify_sig(key, open(os.path.join(dist, name), "rb").read(), s):
        raise Bad(f"{name}.sig is not a signature by the release key that signed the line ({fp(key)})")


# what may be in a release folder besides the files SHA256SUMS.txt lists: what the maintainer uploads after
# signing (and the two files `prepare` leaves in the maintainer's own folder, which never go on a release)
SIGNING_FILES = (MANIFEST, MANIFEST + ".sig", "SHA256SUMS.txt", "SHA256SUMS.txt.sig", LINE_FILE, ENTRY_JSON, TO_SIGN)


def check_release(dist, e, key, complete=True, signed=True):
    """Every file of a release against its checked log entry `e`, signed by `key`: the manifest and
    SHA256SUMS.txt hash to the entry and carry the key's signatures; the manifest names both programs, each
    on the project's release page and within the wallet's bounds; and every file is exactly the one both
    lists name. With complete=False a listed file that is not in the folder is skipped, not refused: for a
    person checking some of the files (one at least), or with signed=False for the maintainer's own folder,
    where the two signatures are still to be made and other files may lie. Returns the names of the files checked."""
    man_p, sums_p = os.path.join(dist, MANIFEST), os.path.join(dist, "SHA256SUMS.txt")
    for p in (man_p, sums_p):
        if not os.path.exists(p):
            raise Bad(f"{os.path.basename(p)} is not in {dist}")
    mb = open(man_p, "rb").read()
    if len(mb) > MAX_MANIFEST:
        raise Bad(f"{MANIFEST} is larger than the wallet's bound")
    if sha256(mb) != e["manifest_sha256"]:
        raise Bad(f"the release's {MANIFEST} is not the one in the entry")
    if sha256(open(sums_p, "rb").read()) != e["sums_sha256"]:
        raise Bad("the release's SHA256SUMS.txt is not the one in the entry")
    if signed:
        check_sig(dist, MANIFEST, key)
        check_sig(dist, "SHA256SUMS.txt", key)
    try:
        m = json.loads(mb, parse_constant=_no_constant)
    except (ValueError, RecursionError):
        raise Bad(f"{MANIFEST} is not JSON")
    if not isinstance(m, dict) or m.get("version") != e["version"] or m.get("tag") != e["tag"]:
        raise Bad(f"{MANIFEST} names another version or tag than the entry")
    pkgs = m.get("packages")
    if not isinstance(pkgs, dict):
        raise Bad(f"{MANIFEST} has no packages")
    for name in PACKAGES:
        # every wallet looks only at the newest release: one without its program would stop its updates
        if name not in pkgs:
            raise Bad(f"the release has no {name} (wallets on that system could not update)")
    sums = read_sums(sums_p)
    checked = []
    for k, p in sorted(pkgs.items()):
        # the wallet's own bounds (goose_update::check_manifest): a line it would refuse is not logged
        f = p.get("file") if isinstance(p, dict) else None
        if not (isinstance(f, str) and re.fullmatch(r"[A-Za-z0-9._-]{1,100}", f) and not f.startswith(".")):
            raise Bad(f"the package {k} has a bad file name")
        if f != k:
            raise Bad(f"the package {k} names another file ({f})")
        if type(p.get("size")) is not int or not 0 < p["size"] <= MAX_PACKAGE:
            raise Bad(f"the package {k} is outside the size bound")
        if not (isinstance(p.get("sha256"), str) and HEX64.fullmatch(p["sha256"])):
            raise Bad(f"the package {k} has no SHA-256")
        if p.get("url") != f"{RELEASES_URL}{e['tag']}/{f}":
            raise Bad(f"the package {k} is not on the project's release page")
        if sums.get(f) != p["sha256"]:
            raise Bad(f"SHA256SUMS.txt does not list {f} with the manifest's SHA-256")
        fp = os.path.join(dist, f)
        if not os.path.exists(fp):
            if complete:
                raise Bad(f"{f} is not in {dist}")
            continue
        if os.path.getsize(fp) != p["size"]:
            raise Bad(f"{f} is not the size the manifest names")
    for f, h in sorted(sums.items()):
        fp = os.path.join(dist, f)
        if not os.path.exists(fp):
            if complete:
                raise Bad(f"{f} (listed in SHA256SUMS.txt) is not in {dist}")
            continue
        if sha256(open(fp, "rb").read()) != h:
            raise Bad(f"{f} is not the file SHA256SUMS.txt names")
        checked.append(f)
    if complete or signed:
        for n in sorted(os.listdir(dist)):
            if n not in sums and n not in SIGNING_FILES:
                raise Bad(f"{n} is on the release but not in SHA256SUMS.txt" if complete else
                          f"{n} is in the folder but not in SHA256SUMS.txt (keep only the release's files there)")
        if not checked:
            raise Bad(f"none of the release's files is in {dist}: nothing was checked")
    return checked


def show(a):
    """Checks and shows all there is to sign in DIR before anything is signed: the log line and, for a release,
    every file it stands for. Returns (what: the exact bytes to sign, the line's entry, the key in force)."""
    _, lines, key = read_log(a.log, a.root)
    todo = {what: open(os.path.join(a.dist, target), "rb").read() for what, (target, _) in _targets(a.dist).items()}
    body = open(os.path.join(a.dist, ENTRY_JSON)).read()
    if todo["entry"] != DOMAIN + body.encode():
        raise Bad(f"{TO_SIGN} does not match {ENTRY_JSON}: run prepare again")
    e, _ = check_entry(body, len(lines), sha256(lines[-1].encode()) if lines else ZERO, key)
    print(f"The release log line to sign:\n\n  {body}\n")
    if e["kind"] == "release":
        here = check_release(a.dist, e, key, complete=False, signed=False)
        if sha256(todo[MANIFEST]) != e["manifest_sha256"] or sha256(todo["SHA256SUMS.txt"]) != e["sums_sha256"]:
            raise Bad("the files changed while they were read: nothing was signed")
        print("Every file of the release. Compare each SHA-256 with the draft release's notes, read on ANOTHER")
        print("device (your phone), before you sign. A file that is not in those notes: do not sign.")
        for line in todo["SHA256SUMS.txt"].decode().splitlines():
            print(f"  {line}{'  (the file in this folder matches)' if line[66:] in here else ''}")
    return todo, body, key


def cmd_manifest(a):
    """manifest.json (the format of wallet/wallet/installer/release_sign.py) and SHA256SUMS.txt for a release
    of the Rust wallet: the bare programs wallets update from, and every goosecoin-wallet* file in DIR."""
    version(a.version)
    tag = a.tag or f"goosecoin-wallet-{a.version}"
    pkgs = {}
    for name in PACKAGES:
        p = os.path.join(a.dist, name)
        if os.path.exists(p):
            pkgs[name] = {"file": name, "size": os.path.getsize(p), "sha256": sha256(open(p, "rb").read()),
                          "url": f"{RELEASES_URL}{tag}/{name}"}
    if not pkgs:
        raise Bad(f"none of {', '.join(PACKAGES)} is in {a.dist}")
    man = {"version": a.version, "tag": tag, "published": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
           "packages": pkgs, "chains": {}}
    with open(os.path.join(a.dist, MANIFEST), "wb") as f:
        f.write(json.dumps(man, indent=1, sort_keys=True).encode())
    files = sorted(n for n in os.listdir(a.dist)
                   if n.startswith("goosecoin-wallet") and n != MANIFEST and not n.endswith((".sig", ".log")))
    with open(os.path.join(a.dist, "SHA256SUMS.txt"), "w", newline="\n") as f:
        f.write("".join(f"{sha256(open(os.path.join(a.dist, n), 'rb').read())}  {n}\n" for n in files))
    print(f"Wrote {MANIFEST} ({', '.join(pkgs)}) and SHA256SUMS.txt ({len(files)} files) for {a.version} / {tag}.")


def cmd_prepare(a):
    entries, lines, key = read_log(a.log, a.root)
    e = {"log": LOG_NAME, "n": len(lines), "prev": sha256(lines[-1].encode()) if lines else ZERO,
         "time": int(a.time if a.time is not None else a.now), "kind": a.kind}
    if a.kind == "release":
        version(a.version)
        tag = a.tag or f"goosecoin-wallet-{a.version}"
        man = os.path.join(a.dist, MANIFEST)
        sums = os.path.join(a.dist, "SHA256SUMS.txt")
        m = json.load(open(man))
        if m.get("version") != a.version or m.get("tag") != tag:
            raise Bad(f"{man} is for {m.get('version')} / {m.get('tag')}, not {a.version} / {tag}")
        e.update(version=a.version, tag=tag, manifest_sha256=sha256(open(man, "rb").read()),
                 sums_sha256=sha256(open(sums, "rb").read()))
    elif a.kind == "withdraw":
        version(a.version)
        e.update(version=a.version, why=a.why or "")
    else:
        e.update(new_key=(a.new_key or "").lower(), why=a.why or "")
    body = entry_json(e)
    check_entry(body, len(lines), e["prev"], key)            # only the signature is left to make
    check_new(e, entries, a.now)
    os.makedirs(a.dist, exist_ok=True)
    with open(os.path.join(a.dist, ENTRY_JSON), "w", newline="\n") as f:
        f.write(body)
    with open(os.path.join(a.dist, TO_SIGN), "wb") as f:
        f.write(DOMAIN + body.encode())
    print(f"Line {e['n']} of the release log ({a.kind}), to be signed by the key {fp(signer_of(body, key))}:\n\n  {body}\n")
    if a.kind != "withdraw":
        print(time.strftime("Dated %Y-%m-%d %H:%M UTC: compare with your phone.", time.gmtime(e["time"])))
    print("Sign it with `sign` (a key file on the offline PC) or, with a hardware key, sign the files the")
    print("`targets` command lists and give each signature to `attach` (node/docs/RELEASE-KEY.md).")


# what gets signed, by name: the file whose exact bytes are signed, and where its signature goes. The manifest
# and SHA256SUMS.txt only with the release line that names them.
def _targets(dist):
    t = {"entry": (TO_SIGN, None)}
    if loads_entry(open(os.path.join(dist, ENTRY_JSON)).read()).get("kind") == "release":
        for name in (MANIFEST, "SHA256SUMS.txt"):
            t[name] = (name, name + ".sig")
    return t


def _store(a, what, sig_hex, key):
    target, sig_name = _targets(a.dist)[what]
    msg = open(os.path.join(a.dist, target), "rb").read()
    if what == "entry":
        key = signer_of(open(os.path.join(a.dist, ENTRY_JSON)).read(), key)
    if not verify_sig(key, msg, sig_hex):
        raise Bad(f"that signature of {target} is not by the release key in force ({fp(key)})")
    if sig_name:
        with open(os.path.join(a.dist, sig_name), "w", newline="\n") as f:
            f.write(sig_hex + "\n")
        print(f"OK: {sig_name} written.")
        return
    entries, lines, key = read_log(a.log, a.root)
    body = open(os.path.join(a.dist, ENTRY_JSON)).read()
    if DOMAIN + body.encode() != msg:
        raise Bad(f"{TO_SIGN} does not match {ENTRY_JSON}: run prepare again")
    line = f"{sig_hex} {body}"
    check_line(line, len(lines), sha256(lines[-1].encode()) if lines else ZERO, key)
    with open(os.path.join(a.dist, LINE_FILE), "w", newline="\n") as f:
        f.write(line + "\n")
    print(f"OK: {LINE_FILE} written (line {len(lines)}). Upload it with the release, or paste the line into the"
          " release-log workflow.")


def cmd_targets(a):
    _, _, key = show(a)
    print(f"The key in force: {fp(key)}. Sign each file's exact bytes (pure ML-DSA-44, context "
          f"{CONTEXT.decode()!r}, no hashing first):")
    for what, (target, _) in _targets(a.dist).items():
        print(f"  {what:15} {os.path.join(a.dist, target)}")


def confirm(a):
    """A typed "yes" after the maintainer has read what is about to be signed (--yes only for tests and scripts)."""
    if a.yes:
        return
    try:
        answer = input("Type yes to sign: ")
    except EOFError:
        answer = ""
    if answer.strip() != "yes":
        raise Bad("nothing was signed")


def cmd_sign(a):
    """Signs what `show` has checked and shown, and nothing else in DIR: only on the offline PC."""
    seed = read_seed(a.key_file)
    todo, body, key = show(a)
    if signer_of(body, key) != mldsa44.public_key(seed).hex():
        raise Bad(f"that key file is not the key that signs these (the release key in force is {fp(key)})")
    confirm(a)
    for what, msg in todo.items():
        rnd = bytes(32) if a.deterministic else None
        _store(a, what, mldsa44.sign(seed, msg, CONTEXT, rnd).hex(), key)


def cmd_attach(a):
    """One signature made elsewhere (another signing device): hex text, or a file of the 2,420 raw bytes."""
    _, _, key = read_log(a.log, a.root)
    if a.sig_file:
        raw = open(a.sig_file, "rb").read()
        s = raw.hex() if len(raw) == SIG_HEX // 2 else raw.decode("ascii", "replace").strip().lower()
    else:
        s = (a.sig or "").strip().lower()
    if not HEXSIG.fullmatch(s):
        raise Bad("the signature is not an ML-DSA-44 signature (2,420 bytes, 4,840 hex digits)")
    if a.what not in _targets(a.dist):
        raise Bad(f"nothing called {a.what} to sign in {a.dist}")
    _store(a, a.what, s, key)


def read_seed(path):
    """A key file: one line of 64 hex digits, the 32-byte ML-DSA-44 key seed."""
    t = open(os.path.expanduser(path)).read().strip().lower()
    if not HEX64.fullmatch(t):
        raise Bad("the key file is not one line of 64 hex digits (a 32-byte key seed)")
    return bytes.fromhex(t)


def _outside_git(path):
    d = os.path.dirname(os.path.abspath(path))
    while True:
        if os.path.exists(os.path.join(d, ".git")):
            raise Bad("refusing to write a private key inside a git repository")
        if os.path.dirname(d) == d:
            return
        d = os.path.dirname(d)


def cmd_keygen(a):
    """A new key file (32 random bytes, hex) for this user only, never over an existing file: only on the
    offline PC. Prints the public key, which is all that ever leaves that PC."""
    out = os.path.expanduser(a.out)
    _outside_git(out)
    seed = os.urandom(32)
    fd = os.open(out, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w") as f:
        f.write(seed.hex() + "\n")
    print(f"Wrote {out}. Back it up on paper. Its public key ({fp(mldsa44.public_key(seed).hex())}):")
    print(mldsa44.public_key(seed).hex())


def cmd_pubkey(a):
    """The public key of a key file (to check it against the one built into the wallet)."""
    pk = mldsa44.public_key(read_seed(a.key_file)).hex()
    print(pk)
    print(f"(short name {fp(pk)}; the release key built in is {fp(ROOT_KEY)}, the recovery key {fp(RECOVERY_KEY)})",
          file=sys.stderr)


def cmd_verify(a):
    entries, lines, key = read_log(a.log, a.root)
    for e in entries:
        t = time.strftime("%Y-%m-%d %H:%M UTC", time.gmtime(e["time"]))
        what = {"release": lambda: f"release {e['version']} ({e['tag']})",
                "withdraw": lambda: f"WITHDRAW {e['version']}: {e['why']}",
                "key": lambda: f"KEY moves to {e['new_key']}: {e['why']}"}.get(e["kind"], lambda: e["kind"])()
        print(f"{e['n']:>4}  {t}  {what}")
    head = sha256(lines[-1].encode()) if lines else ZERO
    print(f"OK: {len(lines)} line(s), every signature and link checked; head {head}; key now {fp(key)}")


def cmd_checkpoint(a):
    """The checkpoint a wallet build carries (CHECKPOINT in goose-update) is `<lines> <head>` of the log as it
    stood at one of its lines, and empty only while the log has none: a wallet whose checkpoint the log does not
    hold stops updating for good."""
    _, lines, _ = read_log(a.log, a.root)
    found = re.findall(r'pub const CHECKPOINT: &str = "(.*)";', open(a.source, encoding="utf-8").read())
    if len(found) != 1:
        raise Bad(f"{a.source} does not set CHECKPOINT once")
    if found[0] not in ([f"{n} {sha256(l.encode())}" for n, l in enumerate(lines, 1)] or [""]):
        raise Bad(f"CHECKPOINT {found[0]!r} is not a line of this log ({len(lines)} line(s)): set it to what `verify`"
                  " prints, as `<lines> <head>`")
    print(f"OK: the log ({len(lines)} line(s)) holds CHECKPOINT {found[0]!r}")


def cmd_check(a):
    """A downloaded release, checked against the log: the line that names it, the key that signed that
    line, both signatures and every file. What the release-log workflow checks before appending."""
    entries, _, _ = read_log(a.log, a.root)
    man = os.path.join(a.dist, MANIFEST)
    tag = a.tag
    if not tag:
        try:
            tag = json.load(open(man)).get("tag")
        except (OSError, ValueError, AttributeError):
            raise Bad(f"give --tag, or put the release's {MANIFEST} in {a.dist}")
    key, found = a.root, None
    for e in entries:
        if e["kind"] == "release" and e["tag"] == tag:
            found = (e, key)
        elif e["kind"] == "key":
            key = e["new_key"]
    if not found:
        raise Bad(f"{tag} is not in the release log: no wallet installs it")
    e, signer = found
    for x in entries:
        if x["kind"] == "withdraw" and x["version"] == e["version"]:
            raise Bad(f"{e['version']} was WITHDRAWN (line {x['n']}): {x['why']}")
    checked = check_release(a.dist, e, signer, complete=not a.partial)
    for f in checked:
        print(f"  ok  {f}")
    print(f"OK: {e['version']} ({tag}) is line {e['n']} of the release log, signed by {signer}; the manifest,"
          f" SHA256SUMS.txt, both signatures and {len(checked)} file(s) check.")


def cmd_append(a):
    entries, lines, key = read_log(a.log, a.root)
    raw = open(a.line, "rb").read()
    if a.entry_sha256 is not None and sha256(raw) != a.entry_sha256:
        raise Bad("the new entry is not the one that was checked: run the workflow again")
    new = raw.decode("utf-8")
    if new.count("\n") != 1 or not new.endswith("\n"):
        raise Bad("the new entry must be exactly one line")
    line = new[:-1]
    e, _ = check_line(line, len(lines), sha256(lines[-1].encode()) if lines else ZERO, key)
    check_new(e, entries, a.now)
    if e["kind"] == "release":
        v = version(e["version"])
        if any(x["kind"] == "release" and version(x["version"]) >= v for x in entries):
            raise Bad(f"version {e['version']} is not above the last release")
        if a.tag and e["tag"] != a.tag:
            raise Bad(f"the entry is for the tag {e['tag']}, this release is {a.tag}")
        if not a.dist:
            raise Bad("a release entry needs --dist: a folder with every file of the release itself")
        check_release(a.dist, e, key)
    with open(a.log, "a", newline="\n") as f:
        f.write(line + "\n")
    read_log(a.log, a.root)                               # the whole log once more, with the new line
    print(f"Appended line {e['n']} ({e['kind']}) to {a.log}")


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--root", default=ROOT_KEY, help="the key the first line must be signed by")
    ap.add_argument("--recovery", default=None, help="the key that signs key moves (empty: none yet)")
    ap.add_argument("--now", type=int, default=int(time.time()), help="the time now, not the clock's (tests only)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("prepare", help="write the next entry and the bytes to sign")
    p.add_argument("kind", choices=["release", "withdraw", "key"])
    p.add_argument("--version")
    p.add_argument("--tag")
    p.add_argument("--why")
    p.add_argument("--new-key")
    p.add_argument("--dist", required=True, help="folder with the manifest and SHA256SUMS.txt; the entry is written here")
    p.add_argument("--log", required=True, help="the current log (an empty file for the first line)")
    p.add_argument("--time", type=int)
    p.set_defaults(fn=cmd_prepare)
    p = sub.add_parser("manifest", help="write the manifest and SHA256SUMS.txt for a release (no key)")
    p.add_argument("--version", required=True)
    p.add_argument("--tag")
    p.add_argument("--dist", required=True)
    p.set_defaults(fn=cmd_manifest)
    for name, fn in (("targets", cmd_targets), ("sign", cmd_sign), ("attach", cmd_attach)):
        p = sub.add_parser(name)
        p.add_argument("--dist", required=True)
        p.add_argument("--log", required=True, help="the current log: says which key is in force and where the line goes")
        if name == "sign":
            p.add_argument("--key-file", default="~/goosecoin-release-key.txt")
            p.add_argument("--yes", action="store_true", help="sign without the typed yes (tests only)")
            p.add_argument("--deterministic", action="store_true",
                           help="zero hedging randomness, the same signature every run (test vectors only)")
        if name == "attach":
            p.add_argument("what", help=f"entry, {MANIFEST} or SHA256SUMS.txt")
            p.add_argument("--sig")
            p.add_argument("--sig-file")
        p.set_defaults(fn=fn)
    p = sub.add_parser("keygen", help="make a new key file (offline PC only)")
    p.add_argument("--out", required=True)
    p.set_defaults(fn=cmd_keygen)
    p = sub.add_parser("pubkey", help="print the public key of a key file")
    p.add_argument("--key-file", default="~/goosecoin-release-key.txt")
    p.set_defaults(fn=cmd_pubkey)
    p = sub.add_parser("verify")
    p.add_argument("log")
    p.set_defaults(fn=cmd_verify)
    p = sub.add_parser("checkpoint", help="check the build's CHECKPOINT against the log")
    p.add_argument("log")
    p.add_argument("--source", default=os.path.join(REPO, "node", "crates", "goose-update", "src", "lib.rs"))
    p.set_defaults(fn=cmd_checkpoint)
    p = sub.add_parser("check", help="check a downloaded release (its files in --dist) against the log")
    p.add_argument("--dist", required=True)
    p.add_argument("--log", required=True)
    p.add_argument("--tag", help="the release's tag (default: the one its manifest names)")
    p.add_argument("--partial", action="store_true", help="skip listed files that are not in the folder")
    p.set_defaults(fn=cmd_check)
    p = sub.add_parser("append")
    p.add_argument("log")
    p.add_argument("line")
    p.add_argument("--dist", help="a release line: the folder with every file of the release")
    p.add_argument("--tag")
    p.add_argument("--entry-sha256", help="the SHA-256 of the line file that was checked: any other is refused")
    p.set_defaults(fn=cmd_append)
    a = ap.parse_args(argv)
    if a.recovery is not None:
        globals()["RECOVERY_KEY"] = a.recovery.lower()
    try:
        a.fn(a)
    except (Bad, OSError, ValueError) as x:
        sys.exit(f"REFUSED: {x}")


if __name__ == "__main__":
    main()
