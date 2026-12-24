//! goose-update: how the wallet decides to update itself (the release key hardening, card 08:46 UTC
//! 12-02). Three rules:
//!
//! 1. **Every release is in a public release log** ([`Log`]): one line per entry, each signed by the
//!    release key and chained to the line before it by its SHA-256. The wallet remembers how much of
//!    the log it has seen ([`Seen`]) and refuses to update at all if the log ever stops extending
//!    what it saw (a line changed, removed or reordered): a rewritten log is the alarm.
//! 2. **An automatic install waits** ([`DELAY_SECONDS`]: 20 minutes on this test network, a day on mainnet)
//!    from the moment this wallet first saw the release in the log, by its own clock, so nobody can backdate it. The person can click
//!    "Update now" to skip the wait; every check below still applies. A release withdrawn in the log
//!    during the wait is never installed.
//! 3. **What is installed is exactly what was signed**: the release's `manifest.json` must hash to the
//!    log entry's `manifest_sha256` and carry the release key's signature, its download address must be
//!    the project's own release page, and the downloaded program must match the manifest's size and
//!    SHA-256 ([`check_manifest`], [`check_package`]). Never an older version.
//!
//! The crate has no network or clock of its own, and touches files only to put them in place ([`install`],
//! [`save`]): the app brings the rest, so all of it runs in tests. Format and reasons: node/docs/RELEASES.md.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use goose_ffi::mldsa44;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

/// Every log line's signature covers these bytes first, then the entry's JSON. The same key also signs
/// `manifest.json` and `SHA256SUMS.txt`, which never start like this: release_log.py signs those two only
/// with the line that names them, after checking all three against each other.
pub const DOMAIN: &[u8] = b"goose3 release log v1\n";
/// Release signatures are ML-DSA-44 (FIPS 204) under this context string, which no other signature of the
/// project uses (sends, pool sign-ins and signed messages have their own), so none can pass as another.
pub const CONTEXT: &[u8] = b"goosecoin|release";
/// A release key's public half: an ML-DSA-44 public key.
pub type Key = [u8; mldsa44::PUBLIC_KEY_BYTES];
/// Hex digits of a signature, in a log line and in `manifest.json.sig`.
pub const SIG_HEX: usize = 2 * mldsa44::SIGNATURE_BYTES;
/// How long an automatic install waits after this wallet first saw a release in the log, as set in
/// [`official::AUTO_INSTALL_SECONDS`]. The wallet uses [`official::auto_install_seconds`], which off the test
/// network never goes below a day.
pub const DELAY_SECONDS: u64 = official::AUTO_INSTALL_SECONDS;
/// What a mainnet wallet waits at least (issue 193): a withdraw must fit in the wait. Writing and signing a
/// `withdraw` line on the offline device, running the release-log workflow and GitHub's 5-minute cache take
/// hours, not minutes, so a stolen release key or a bad build would otherwise reach every online wallet.
pub const MAINNET_MIN_AUTO_INSTALL_SECONDS: u64 = 86_400;
/// The longest a mainnet wallet goes between looks at the log, so a withdraw reaches it well inside the day.
pub const MAINNET_MAX_CHECK_SECONDS: u64 = 3_600;
/// After the release key moves (a `key` line), releases signed by the new key wait this long from when
/// this wallet first saw the move, even with "Update now": a week for people to notice a move nobody
/// announced.
pub const KEY_DELAY_SECONDS: u64 = 7 * 86_400;
/// Bounds on what the wallet reads.
pub const MAX_LOG_BYTES: usize = 16 << 20;
/// A line: the signature (4,840 hex digits) and the entry, which for a key move holds the new key (2,624).
pub const MAX_LINE_BYTES: usize = 16_384;
pub const MAX_MANIFEST_BYTES: usize = 64 << 10;
/// Bound on a manifest signature file: the signature in hex with room for a line end.
pub const MAX_SIG_FILE_BYTES: usize = SIG_HEX + 64;
pub const MAX_PACKAGE_BYTES: u64 = 64 << 20;

/// The project's own settings. A fork changes these (and nothing else) to its own.
pub mod official {
    /// The release key the first log line must be signed by: an ML-DSA-44 public key, 2,624 hex digits
    /// (node/docs/RELEASE-KEY.md). A `key` entry in the log moves to a new key.
    pub const ROOT_KEY_HEX: &str = "5475d472eedf6170ad9fd532518ff63c1f27bfe6ee97510c19f04a05eaf6fa8e7af4f70c2b884287080cbf36504671e3e65e36cd2cf7d3a7645e334771db301123286d1d01887300525d6f1589a822d1678726f610666d1f4c4d849819351b0b4a3e34dc6f1d7f10ed5bec79b596775d05d9a541ad9b1908af2b246d9c1685c8c6fbf9a98aadf26107824ffc2c6bfe0c69333ec088a82a0a8c692effd01ba58324bd98f5663b06ec38f20fb8406e32cf1048453724085ef8f159106d055631f198c79dcb87ca20996a79bb9d27bd6d18328ca2d347b40bcd8a5737896f86ba598c82b0c4dbf1ce6442ddc45cdc50083fec2742418a562bdf0fbb50efb6595138c3709a72c65c79e758cf835859ef016da05000e5965da234d5c66210414869f1e2a3a217f697c275ffc9f9c3feb48b1ba0ab5c679abe45a6a05050f98cc4b0c55a5b9d1e5ec589834994cdfd155ba1035ae84ca7ef21cc591b4c8043070d244fb2a319dfc313008e670c08923f09fc2c3c1df49e87dd49efa7111bedb48fdc0fc62716b832fa6ac8b96ed152bb9758227e5f527ae1c0c9cd4a96020cd14ef54f0978616cc99d6e2d3f606ff77241839ec68df98fb65fedad36837461a6d1eff25fe35702e48b87f0e8da7783f98760ba3e1fdf218037cf1e1036248d960be728d71883fcf61f68ede977ea339095b9b84e16e33ba2a1fcadd9d254ff40a8a8e0be34c700273f0c49580b72561a79b887bcf67142feb20eb36191e2c02214d387b0fe5a9114bb6680a3ab4c3aa1656b64fd45cf6448711a745009bd044a17542008d5ce7d5715d7a05dcf831136af8ef202bf44ed55fd14cfe14fc142db754cf555a106d8bf8ff661c0c1c13b18d3e0d016f84bf26e62bcf0cebbd5d59127e4a8ad4bc45347ae09c2f631a6f29184130f6c855ada101123724c9b1c95b3406d56900a2173d217e5551a3f2b6d159588becbf32ddf1ecc5a9b9f0482c00646d103cc692ed65f39cbc5db864355227327dd8fac6ca8b18a4172079d87c104b7abfb0ff7d3186d3beb50edf1b71e1940b7b7ffc480c3e9e0fdcf695038679458e4f3aca64fc77b740959b4496d32c6f85828652f4dca34c42ec2495477ea559c14971176a97715cd425b0dd1e4da565940353187c17c398a0957120b31818c92aee176cc16344f566274ffbcfd1ccdca42a184ac69fa83e07504729b18724cfe52b69411a16f0686cd2c3850d179e20a09c1bb9b8869205cd9d3d4d2425737f00ff9d5761944e99dd7d8f4d8e602c2784e0acab81179588b81f1e9dfc42110d3af2c95f7632b55f40c815d852d0646966d8d0f91fd17ebe934e72051f0840bdbcce07c33082800d5190b60be4e2ecf5cfb4590f742724ad66eb8f93684a69a7e4b65f66f3f8812515ae05419cd3e67383879f056e45e1e75040a0c7891421d337b02f1176b1935683505c775e6c4478d4e8fc8944408f0d2fcc9f53100ff7020d54e38638fa34d6e4789203a234ba42f6f4c6bb7f4d5c4994b37394bc3605f92eeec2c799f4d870ddb5c2a1aedab987bc77e1cae329e1c259c0f2eb5c80ff649bc858aaa4812b0021b823fd67f5662ec1aad31582528e88bd33db06f20f1455267d9e75c47c9d7e61ad6e2f45359a1871eb8cacc649ab2aff9df0c5db7f96eb4afe7f9eea7ef9e23ad7f3de24442827d134f79148be5133dfe1fdbb4d97a0cb05c3e5a99d3093af917aca3651245755cc13d7de48bf7748fd0103bae08d90539df011233f70ea378c1a416ae358d12363d675a9634916c3b94dddb7ca90f619a9a626093ca74dc32a8934520395ba9f9e3281131400aac42b129748fbfae6cf8d618";
    /// The recovery key: the only key that may sign a `key` line, kept offline and used for nothing else,
    /// so a stolen release key cannot move the log to its thief's key. ML-DSA-44, like the release key
    /// (node/docs/RELEASE-KEY.md). Empty would let the release key in force sign its own move.
    pub const RECOVERY_KEY_HEX: &str = "5133ff5e65ab88b1aa4cf810799b1f1be9d76acb62b854a9a8d8aa464f4d0d85cbb0ed3808b4bbb8dabc27fe539c744f789bc44856fc0647bc293a73f374715dc6b6b24030ffc961722a6774dfb20d408ae37731b56a7e5257dfc30cc17bfd616d43e2664e37ea4de6bd2d241e17f9bac5e972e5368f72bfef74ffb86ec00982fae17b0e1c2ce6e19ec0797db44e09df87e8623da41591edb8ac8df4d26c285d3a0fdb2d0c9d58814437eaf0507370873894c80508fb1fa8ac72f851dac1bc4bd34073a3ea7e2bdbb888b6418d756ff01b148fbc22378073b5ca0ee9abfbb42ef3832876507c81918d2a91ea1f0b04ab55feb1e0817f9825a9bee4490eebd46fc7a60114734bcb4d462270361877aa3350ac06af678bf69a7ab2f6b4db581ad0cdba0f63eb65fa446d01178bdb322092b4a55281947457057df21c0aee57fc5fcd7231b09620151a4c329d1b286cd03af5569ccf6f7be4cb7808d79456986f31aa2c8de2ca5529afe7d4e14510c0b4c88c92314d1848a8985cf10fdfe2cc1bbb64012f821360e87c97b4f2a2ae4d3de83c2d47406811871b4501b6d7ec973a66b53c8f907dfdc34e1aec0ca02411b9703f2f8310476149d781486e4f66674ba039c56cd7bc4ca37ed9c323f4b8fc06d6f91d2ba7c70b7f9bdabb4b2dd4d6cecdeabafd08acf742f3198012caba7a212b01e941c064ed6b559f12790ba2b7e09f6bdef038e8785817ed0d3210b9bf73934adfc3a6062139aac80c43f9db573d6075211c7142b1f69f6c5630136bb873f41cc91b8aabb205698006e61d70cf3d1ae17975ff19270e8ab900045f37012e47dbdd3742151e9a73b27e1af8bc6f1fc35cc64ff836888e76ccfbaa4ba09afc0b232de8aa3b6f308e5c9b21e7faeaf08653f15689fb05b85d23dd08962e507cfe822dbd8e373fd14d7641928d8d448557d442f70a2d80cbf3d3853acdc40e82878107b2197869216aeccb9c800b490eba66246427142e0976b4a1980476e14bbe8c59f182e2c6bb4bfb00222fcb97d78b4e8312e1bf21587d98ec11073685a3bec3b8e9320e721c2281aeffc9bffd03f784a62ffaa78471c282b942520ecd757aca9f32d40167b22001b6191ca1f42622982af06dc156bfdd8b98bd2261ae3c8538af20a0cb935fde8a115f9cad8c86985b43982bbf01f2da8cd7670dec6074fcd51b277bde651df4938b7d904d7db3e9c8934f6e9c44aaa8fbab529bc2c9739436765316353ac8d94d966256395ba4cd317a7a8442921283e0cc59d37e721b153cbdc753500db9c4c697fc5c506f83c5dbd15ac06037f6f3fa22c0637115332ae52eb6fac4129f079e7eb17e8cf8bac3f7b3a44ed71ef7ff09b43a37f226e733febedeb34e8516e48896cdce941a52eaab72afeb49ce30f497c54eb7cab17aa45dc049f910083eb65fe7a5ce846e83f38b3f0ab378e202b687faa42659143c17eab5df9222eef9f806b6595b08cb1a6d0b46115f7e5b7d2883367f4908cc273b3ff86612504ee61196f6743f4a94303d893ff79ea279ad1b7b3f916226b51f3bc9dbb05c5c92a3cf9d171288e4495217772767b1af572cb60f2e7c785aecc55aced64f65d9d187abd61703cca5ec8de63d9650307357b5d707258a14f4a748f0a6248ab9b006ef64621a5f1d320cf6daf75c60c02a2a6a57649617117e763b64a9efac67934f815c71618c22adbef005387e94e0d7d669b3652a3444a4ac72e761ceae0208b48cd0c4a659c59aa91efda593af827a5e3aa0e7e34ff886a7ab1ea845915796bbafa2dcb0139ad87956bcd95db288f2f00d010305dba403f6ddcba92cc0ac48fed07dce60e6c52092efa4";
    /// The log's name, inside every entry, so an entry of another log signed by the same key never fits.
    pub const LOG_NAME: &str = "goosecoin-wallet";
    /// Where the log is read: the `release-log` branch, written only by the release-log workflow.
    pub const LOG_URL: &str = "https://raw.githubusercontent.com/plzgib/goosecoin/release-log/goosecoin-wallet.log";
    /// Every download must come from the project's release page: `<this><tag>/<file>`.
    pub const RELEASES_URL: &str = "https://github.com/plzgib/goosecoin/releases/download/";
    /// The release's manifest file name. Not `manifest.json`: goosecoin-2's wallets read that one from the
    /// latest release, and must never be handed this wallet's.
    pub const MANIFEST: &str = "goosecoin-wallet-manifest.json";
    /// How long an automatic install waits after this wallet first saw a release in the log ("Update now"
    /// skips it). The test network: 20 minutes, so testers have a new release within the hour (maintainer,
    /// 12-04). Mainnet: a day (issue 193), so there is time to withdraw a bad release. Off the test network
    /// the wallet never waits less than [`super::MAINNET_MIN_AUTO_INSTALL_SECONDS`], whatever this says
    /// ([`auto_install_seconds`]).
    pub const AUTO_INSTALL_SECONDS: u64 = 24 * 60 * 60;
    /// How often the wallet looks at the log. The test network: 10 minutes. Mainnet: an hour; off the test
    /// network never longer than [`super::MAINNET_MAX_CHECK_SECONDS`] ([`check_seconds`]).
    pub const CHECK_SECONDS: u64 = 60 * 60;

    /// The release log as it stood when this version was made: `<lines> <SHA-256 of the last line>`, as
    /// `release_log.py verify` prints them. Empty: none (no release yet). Each release's version PR sets it
    /// (node/docs/RELEASES.md): a key move in those lines is already trusted by this build, so a fresh install
    /// does not wait a week for an old move, and a log shorter than this, or with other lines, is refused.
    pub const CHECKPOINT: &str = "5 7c27ed9adfbf7ce528efae825304531703e549ae3f79ffcb88efcd51a095dde2";

    pub fn root_key() -> Option<super::Key> {
        super::unhex(ROOT_KEY_HEX)
    }

    pub fn recovery_key() -> Option<super::Key> {
        super::unhex(RECOVERY_KEY_HEX)
    }

    pub fn checkpoint() -> Option<super::Checkpoint> {
        super::Checkpoint::parse(CHECKPOINT)
    }

    /// This build is the test network's: its root key and log are goose3's (by SHA-256, so a fork that edits
    /// the settings above, or replaces the text everywhere, is never taken for the test network).
    pub fn is_test_network() -> bool {
        super::hex(&super::sha256(ROOT_KEY_HEX.as_bytes())) == super::TEST_NETWORK_ROOT_KEY_SHA256
            && super::hex(&super::sha256(LOG_URL.as_bytes())) == super::TEST_NETWORK_LOG_URL_SHA256
    }

    /// The wait the wallet uses: [`AUTO_INSTALL_SECONDS`], and never less than a day off the test network.
    pub fn auto_install_seconds() -> u64 {
        if is_test_network() {
            AUTO_INSTALL_SECONDS
        } else {
            AUTO_INSTALL_SECONDS.max(super::MAINNET_MIN_AUTO_INSTALL_SECONDS)
        }
    }

    /// How often the wallet looks at the log: [`CHECK_SECONDS`], and never longer than an hour off the test
    /// network.
    pub fn check_seconds() -> u64 {
        if is_test_network() {
            CHECK_SECONDS
        } else {
            CHECK_SECONDS.min(super::MAINNET_MAX_CHECK_SECONDS)
        }
    }
}

/// The test network's settings by SHA-256 (of `official::ROOT_KEY_HEX` and `official::LOG_URL` as goose3 has
/// them). Do not change these in a fork: any other key or log is a mainnet one and waits a day.
const TEST_NETWORK_ROOT_KEY_SHA256: &str = "734738646ee22cde90f571da56b08ce4e49780cf00ac9c7a9b57c07ec0e72901";
const TEST_NETWORK_LOG_URL_SHA256: &str = "e9e131f7fe03d2125647910a029ff7e63a2d81dbea04935cc1cbd053542a3fa6";

/// The log as a build knew it ([`official::CHECKPOINT`]): its first `len` lines, the last hashing to `head`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    pub len: u64,
    pub head: Hash,
}

impl Checkpoint {
    /// `<lines> <head hex>`, lines at least 1. Anything else is None.
    pub fn parse(s: &str) -> Option<Checkpoint> {
        let (n, h) = s.split_once(' ')?;
        if n.is_empty() || n.len() > 9 || !n.bytes().all(|c| c.is_ascii_digit()) || n.starts_with('0') {
            return None;
        }
        Some(Checkpoint {
            len: n.parse().ok()?,
            head: unhex(h)?,
        })
    }

    /// The log must hold the lines this build was made after, unchanged.
    pub fn check(&self, log: &Log) -> Result<(), String> {
        if self.len == 0 {
            return Ok(());
        }
        let fits = (log.entries.len() as u64) >= self.len && log.entries[self.len as usize - 1].line_hash == self.head;
        if !fits {
            return Err(format!(
                "the release log does not hold the {} lines this version was made after: it was rewritten or is an old copy, so updates stop",
                self.len
            ));
        }
        Ok(())
    }
}

/// The package (the bare program) this build updates itself from, by platform. None: no automatic
/// updates on this platform (the person downloads by hand).
pub fn platform_package() -> Option<&'static str> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("goosecoin-wallet-linux-x86_64")
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("goosecoin-wallet-windows-x86_64")
    } else {
        None
    }
}

pub type Hash = [u8; 32];

pub fn sha256(b: &[u8]) -> Hash {
    Sha256::digest(b).into()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Lower-case hex only (one spelling per value, so a line has one meaning).
pub fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != 2 * N || !s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// A version "MAJOR.MINOR.PATCH", digits only, compared as numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let p: Vec<&str> = s.split('.').collect();
        if p.len() != 3 {
            return None;
        }
        let n = |t: &str| -> Option<u32> {
            if t.is_empty()
                || t.len() > 6
                || !t.bytes().all(|c| c.is_ascii_digit())
                || (t.len() > 1 && t.starts_with('0'))
            {
                return None;
            }
            t.parse().ok()
        };
        Some(Version(n(p[0])?, n(p[1])?, n(p[2])?))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A new release: its tag and the SHA-256 of its signed manifest.json and SHA256SUMS.txt.
    Release {
        version: Version,
        tag: String,
        manifest_sha256: Hash,
        sums_sha256: Hash,
    },
    /// A release pulled back (found bad during the wait): wallets never install it.
    Withdraw { version: Version, why: String },
    /// The release key moves to `new_key` (signed by the key it replaces). Later lines use the new key.
    Key { new_key: Box<Key>, why: String },
    /// A kind this wallet does not know: its signature and place in the chain are checked, nothing else.
    Other(String),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub n: u64,
    pub time: u64,
    pub kind: Kind,
    /// The key that signed this line.
    pub key: Box<Key>,
    /// SHA-256 of the whole line (the next line's `prev`).
    pub line_hash: Hash,
}

#[derive(Clone, Debug)]
pub struct Log {
    pub entries: Vec<Entry>,
    /// The key in force after the last line.
    pub key: Box<Key>,
}

fn ok_text(s: &str, max: usize, extra: &[u8]) -> bool {
    !s.is_empty() && s.len() <= max && s.bytes().all(|c| c.is_ascii_alphanumeric() || extra.contains(&c))
}

fn ok_words(s: &str) -> bool {
    s.len() <= 300 && !s.chars().any(char::is_control)
}

fn s<'a>(o: &'a Map<String, Value>, k: &str) -> Result<&'a str, String> {
    o.get(k).and_then(Value::as_str).ok_or_else(|| format!("no text {k}"))
}

fn h(o: &Map<String, Value>, k: &str) -> Result<Hash, String> {
    unhex::<32>(s(o, k)?).ok_or_else(|| format!("{k} is not 64 lower-case hex digits"))
}

fn ver(o: &Map<String, Value>) -> Result<Version, String> {
    Version::parse(s(o, "version")?).ok_or_else(|| "version is not like 1.2.3".to_string())
}

fn only(o: &Map<String, Value>, keys: &[&str]) -> Result<(), String> {
    match o.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(format!("unknown field {k}")),
        None => Ok(()),
    }
}

fn hk(o: &Map<String, Value>, k: &str) -> Result<Box<Key>, String> {
    unhex::<{ mldsa44::PUBLIC_KEY_BYTES }>(s(o, k)?)
        .map(Box::new)
        .ok_or_else(|| format!("{k} is not an ML-DSA-44 public key in lower-case hex"))
}

/// A signature in lower-case hex: exactly [`SIG_HEX`] digits.
fn unhex_sig(t: &str) -> Option<Vec<u8>> {
    unhex::<{ mldsa44::SIGNATURE_BYTES }>(t).map(|a| a.to_vec())
}

fn verify_sig(key: &Key, msg: &[u8], sig: &[u8]) -> bool {
    mldsa44::verify_bytes(key, msg, CONTEXT, sig)
}

/// What a signer signs for one log line: [`DOMAIN`] then the entry's JSON, byte for byte as in the line.
pub fn signed_bytes(entry_json: &str) -> Vec<u8> {
    [DOMAIN, entry_json.as_bytes()].concat()
}

impl Log {
    /// Reads and checks the whole log: every line `<signature hex> <entry JSON>`, numbered from 0, each
    /// naming the SHA-256 of the line before (64 zeros for the first), signed by the key in force, the
    /// first by `root`. A `key` line is signed by `recovery` when there is one. Release versions only go
    /// up. Any fault refuses the whole log.
    pub fn parse(text: &[u8], root: &Key, recovery: Option<&Key>, log_name: &str) -> Result<Log, String> {
        if text.len() > MAX_LOG_BYTES {
            return Err("the release log is larger than its bound".into());
        }
        let text = std::str::from_utf8(text).map_err(|_| "the release log is not UTF-8 text".to_string())?;
        let body = match text.strip_suffix('\n') {
            Some(b) => b,
            None if text.is_empty() => "",
            None => return Err("the release log does not end with a new line".into()),
        };
        let mut log = Log {
            entries: Vec::new(),
            key: Box::new(*root),
        };
        if body.is_empty() {
            return Ok(log);
        }
        let mut prev = [0u8; 32];
        let mut top: Option<Version> = None;
        for (i, line) in body.split('\n').enumerate() {
            let e = Self::line(line, i as u64, &prev, &log.key, recovery, log_name)
                .map_err(|e| format!("release log line {}: {e}", i + 1))?;
            match &e.kind {
                Kind::Release { version, .. } => {
                    if top.is_some_and(|t| *version <= t) {
                        return Err(format!(
                            "release log line {}: version {version} is not above the last release",
                            i + 1
                        ));
                    }
                    top = Some(*version);
                }
                Kind::Key { new_key, .. } => {
                    if *new_key == log.key {
                        return Err(format!("release log line {}: the new key is the same key", i + 1));
                    }
                    log.key = new_key.clone();
                }
                _ => {}
            }
            prev = e.line_hash;
            log.entries.push(e);
        }
        Ok(log)
    }

    fn line(
        line: &str,
        n: u64,
        prev: &Hash,
        key: &Key,
        recovery: Option<&Key>,
        log_name: &str,
    ) -> Result<Entry, String> {
        if line.len() > MAX_LINE_BYTES {
            return Err("longer than its bound".into());
        }
        if line.len() < SIG_HEX + 2 || line.as_bytes()[SIG_HEX] != b' ' {
            return Err("not <signature> <entry>".into());
        }
        let sig = unhex_sig(&line[..SIG_HEX]).ok_or("the signature is not 4,840 lower-case hex digits")?;
        let json_text = &line[SIG_HEX + 1..];
        let v: Value = serde_json::from_str(json_text).map_err(|_| "the entry is not JSON".to_string())?;
        let o = v.as_object().ok_or("the entry is not a JSON object")?;
        // a key move is signed by the recovery key when there is one; everything else by the key in force
        let signer = match (o.get("kind").and_then(Value::as_str), recovery) {
            (Some("key"), Some(r)) => r,
            _ => key,
        };
        if !verify_sig(signer, &signed_bytes(json_text), &sig) {
            return Err(if signer == key {
                "the signature is not the release key's".into()
            } else {
                "a key move must be signed by the recovery key".into()
            });
        }
        if s(o, "log")? != log_name {
            return Err(format!("an entry of another log ({:?})", s(o, "log")?));
        }
        let got_n = o.get("n").and_then(Value::as_u64).ok_or("no number n")?;
        if got_n != n {
            return Err(format!("numbered {got_n}, expected {n}"));
        }
        if h(o, "prev")? != *prev {
            return Err("prev is not the SHA-256 of the line before".into());
        }
        let time = o
            .get("time")
            .and_then(Value::as_u64)
            .filter(|t| *t < 1 << 40)
            .ok_or("no time")?;
        let common = ["log", "n", "prev", "time", "kind"];
        let kind = match s(o, "kind")? {
            "release" => {
                only(
                    o,
                    &[&common[..], &["version", "tag", "manifest_sha256", "sums_sha256"]].concat(),
                )?;
                let tag = s(o, "tag")?;
                if !ok_text(tag, 64, b"._-") {
                    return Err("the tag has other characters".into());
                }
                Kind::Release {
                    version: ver(o)?,
                    tag: tag.to_string(),
                    manifest_sha256: h(o, "manifest_sha256")?,
                    sums_sha256: h(o, "sums_sha256")?,
                }
            }
            "withdraw" => {
                only(o, &[&common[..], &["version", "why"]].concat())?;
                let why = s(o, "why")?;
                if !ok_words(why) {
                    return Err("why is too long or has control characters".into());
                }
                Kind::Withdraw {
                    version: ver(o)?,
                    why: why.to_string(),
                }
            }
            "key" => {
                only(o, &[&common[..], &["new_key", "why"]].concat())?;
                let why = s(o, "why")?;
                if !ok_words(why) {
                    return Err("why is too long or has control characters".into());
                }
                Kind::Key {
                    new_key: hk(o, "new_key")?,
                    why: why.to_string(),
                }
            }
            k if ok_text(k, 32, b"_") => Kind::Other(k.to_string()),
            _ => return Err("the kind has other characters".into()),
        };
        Ok(Entry {
            n,
            time,
            kind,
            key: Box::new(*key),
            line_hash: sha256(line.as_bytes()),
        })
    }

    pub fn head(&self) -> Hash {
        self.entries.last().map(|e| e.line_hash).unwrap_or([0; 32])
    }

    pub fn withdrawn(&self, v: Version) -> Option<&str> {
        self.entries.iter().find_map(|e| match &e.kind {
            Kind::Withdraw { version, why } if *version == v => Some(why.as_str()),
            _ => None,
        })
    }

    /// The newest release above `current` that is not withdrawn.
    pub fn newest_above(&self, current: Version) -> Option<&Entry> {
        self.entries
            .iter()
            .filter(|e| matches!(&e.kind, Kind::Release { version, .. } if *version > current && self.withdrawn(*version).is_none()))
            .max_by_key(|e| match &e.kind {
                Kind::Release { version, .. } => *version,
                _ => unreachable!(),
            })
    }
}

/// What this wallet remembers of the log (`update.json` in its data folder; nothing secret).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// Lines seen so far, and the SHA-256 of the last of them.
    pub len: u64,
    pub head: Hash,
    /// When this wallet first saw each release in the log (its own clock, never before the line's time).
    pub first_seen: BTreeMap<String, u64>,
    /// When this wallet first saw each key move, by the SHA-256 of the move's line (hex), so a move back
    /// to a key used before waits its own week. 0: trusted by this build's [`Checkpoint`].
    pub key_seen: BTreeMap<String, u64>,
    /// The version this wallet last put in place, until a start of that program shows it holds that version.
    pub installed: Option<Installed>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub version: Version,
    /// The program file it was written to, and the SHA-256 of what was written.
    pub program: String,
    pub sha256: Hash,
    /// When, in milliseconds since 1970 (this computer's clock).
    pub at_ms: u64,
}

impl Installed {
    fn from_json(i: &Value) -> Option<Installed> {
        Some(Installed {
            version: Version::parse(i.get("version")?.as_str()?)?,
            program: i.get("program")?.as_str()?.to_string(),
            sha256: unhex(i.get("sha256")?.as_str()?)?,
            at_ms: i.get("at_ms")?.as_u64()?,
        })
    }
}

impl Seen {
    /// Every entry is kept (the file's bound, [`MAX_LOG_BYTES`], bounds them), so no release is ever "first
    /// seen" again after a round trip.
    pub fn from_json(v: &Value) -> Seen {
        let len = v.get("log_len").and_then(Value::as_u64).unwrap_or(0);
        let head = v.get("log_head").and_then(Value::as_str).and_then(unhex::<32>);
        let mut first_seen = BTreeMap::new();
        if let Some(m) = v.get("first_seen").and_then(Value::as_object) {
            for (k, t) in m {
                if let (Some(_), Some(t)) = (Version::parse(k), t.as_u64()) {
                    first_seen.insert(k.clone(), t);
                }
            }
        }
        let mut key_seen = BTreeMap::new();
        if let Some(m) = v.get("key_seen").and_then(Value::as_object) {
            for (k, t) in m {
                if let (Some(_), Some(t)) = (unhex::<32>(k), t.as_u64()) {
                    key_seen.insert(k.clone(), t);
                }
            }
        }
        let installed = v.get("installed").and_then(Installed::from_json);
        match head {
            Some(head) if len > 0 => Seen {
                len,
                head,
                first_seen,
                key_seen,
                installed,
            },
            _ => Seen {
                first_seen,
                key_seen,
                installed,
                ..Seen::default()
            },
        }
    }

    /// update.json as the app reads it: a file that is there but cannot be read is an error, never a
    /// fresh start (a fresh start would forget the log this wallet saw).
    pub fn from_bytes(b: &[u8]) -> Result<Seen, String> {
        // every entry comes from a line of the log, which is longer than the entry: the log's bound holds
        if b.len() > MAX_LOG_BYTES {
            return Err("update.json is larger than its bound".into());
        }
        let v: Value = serde_json::from_slice(b).map_err(|_| "update.json is not JSON".to_string())?;
        // only what this wallet writes: an object, its fields of the right kind (a length that is text or a
        // fraction is damage, never a fresh start)
        let o = v.as_object().ok_or("update.json is damaged: not a JSON object")?;
        let kind_ok = |k: &str, ok: fn(&Value) -> bool| o.get(k).is_none_or(ok);
        if !kind_ok("log_len", |x| x.as_u64().is_some())
            || !kind_ok("log_head", Value::is_string)
            || !kind_ok("first_seen", Value::is_object)
            || !kind_ok("key_seen", Value::is_object)
            || !kind_ok("installed", |i| Installed::from_json(i).is_some())
        {
            return Err("update.json is damaged".into());
        }
        let s = Seen::from_json(&v);
        if v.get("log_len").and_then(Value::as_u64).unwrap_or(0) != s.len {
            return Err("update.json is damaged".into());
        }
        Ok(s)
    }

    pub fn to_json(&self) -> Value {
        let mut v = json!({"log_len": self.len, "log_head": hex(&self.head), "first_seen": self.first_seen, "key_seen": self.key_seen});
        if let Some(i) = &self.installed {
            v["installed"] = json!({"version": i.version.to_string(), "program": i.program,
                                    "sha256": hex(&i.sha256), "at_ms": i.at_ms});
        }
        v
    }

    /// The log must extend what this wallet saw before: same lines, maybe more at the end.
    pub fn check_extends(&self, log: &Log) -> Result<(), String> {
        if self.len == 0 {
            return Ok(());
        }
        if (log.entries.len() as u64) < self.len {
            return Err(format!(
                "the release log is shorter than before ({} lines, this wallet saw {}): it was rewritten, so updates stop",
                log.entries.len(),
                self.len
            ));
        }
        if log.entries[self.len as usize - 1].line_hash != self.head {
            return Err(
                "a line this wallet saw in the release log has changed: it was rewritten, so updates stop".into(),
            );
        }
        Ok(())
    }

    /// Takes in a checked log: remembers its length and head, and when each release was first seen.
    pub fn record(&mut self, log: &Log, now: u64) {
        self.len = log.entries.len() as u64;
        self.head = log.head();
        for e in &log.entries {
            // a clock behind the line's own time is wrong: count from the line's time instead
            let t = now.max(e.time);
            match &e.kind {
                Kind::Release { version, .. } => {
                    self.first_seen.entry(version.to_string()).or_insert(t);
                }
                Kind::Key { .. } => {
                    self.key_seen.entry(hex(&e.line_hash)).or_insert(t);
                }
                _ => {}
            }
        }
    }

    /// One look at a checked log, all the rules in order: it must extend what this wallet saw and what
    /// this build was made after (`checkpoint`); then it is recorded, and key moves inside the checkpoint
    /// are trusted (no week's wait: the build itself came after them). Nothing is pruned: two copies of the
    /// wallet at different versions may share one data folder, and the log's own bound bounds the file.
    pub fn take_in(&mut self, log: &Log, now: u64, checkpoint: Option<&Checkpoint>) -> Result<(), String> {
        self.check_extends(log)?;
        if let Some(cp) = checkpoint {
            cp.check(log)?;
        }
        self.record(log, now);
        if let Some(cp) = checkpoint {
            for e in &log.entries[..cp.len as usize] {
                if let Kind::Key { .. } = &e.kind {
                    self.key_seen.insert(hex(&e.line_hash), 0);
                }
            }
        }
        Ok(())
    }

    /// At a look after an install: the version this wallet put in `program` last time, when the program now
    /// running from there is older than it, so the release named a version its program is not. That holds
    /// only when this run started after the install (`started_ms`; a run that was already going still runs
    /// the old program) and the file there is still exactly what was written (`file_sha256`, read only when
    /// needed; a program put back by hand is not the release's fault). None when all is well; the record is
    /// cleared once the program shows that version or a newer one, or the file was replaced.
    pub fn installed_mismatch(
        &mut self,
        current: Version,
        program: &str,
        started_ms: u64,
        file_sha256: impl FnOnce() -> Option<Hash>,
    ) -> Option<Version> {
        let i = self.installed.as_ref()?;
        if i.program != program {
            return None;
        }
        if current >= i.version {
            self.installed = None;
            return None;
        }
        if started_ms <= i.at_ms {
            return None;
        }
        if file_sha256() != Some(i.sha256) {
            self.installed = None;
            return None;
        }
        Some(i.version)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub tag: String,
    pub manifest_sha256: Hash,
    pub sums_sha256: Hash,
    /// The key that signed its log line (and must have signed its manifest).
    pub key: Box<Key>,
    pub first_seen: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    UpToDate,
    /// A newer release, waiting out the day before installing by itself. `hand_ok`: "Update now" may
    /// install it sooner (false while a key move is younger than [`KEY_DELAY_SECONDS`]).
    Waiting {
        release: Release,
        ready_at: u64,
        hand_ok: bool,
    },
    /// Install it now: the day has passed, or the person clicked "Update now".
    Install {
        release: Release,
        by_hand: bool,
    },
}

/// A wait in plain words for the wallet's screen: "20 minutes", "an hour", "a day", "2 days".
pub fn wait_words(seconds: u64) -> String {
    let plural = |n: u64, one: &str, unit: &str| {
        if n == 1 {
            one.to_string()
        } else {
            format!("{n} {unit}s")
        }
    };
    if seconds >= 86_400 && seconds.is_multiple_of(86_400) {
        plural(seconds / 86_400, "a day", "day")
    } else if seconds >= 3_600 && seconds.is_multiple_of(3_600) {
        plural(seconds / 3_600, "an hour", "hour")
    } else {
        plural(seconds.div_ceil(60).max(1), "a minute", "minute")
    }
}

/// The update rule with this network's wait, [`official::auto_install_seconds`]. `seen` must already have [`Seen::record`]ed `log`.
pub fn decide(log: &Log, seen: &Seen, current: Version, now: u64, by_hand: bool) -> Decision {
    decide_after(log, seen, current, now, by_hand, official::auto_install_seconds())
}

/// The update rule with a given wait (`delay` seconds) before an automatic install. `seen` must already have
/// [`Seen::record`]ed `log`.
pub fn decide_after(log: &Log, seen: &Seen, current: Version, now: u64, by_hand: bool, delay: u64) -> Decision {
    let Some(e) = log.newest_above(current) else {
        return Decision::UpToDate;
    };
    let Kind::Release {
        version,
        tag,
        manifest_sha256,
        sums_sha256,
    } = &e.kind
    else {
        unreachable!()
    };
    let first_seen = seen.first_seen.get(&version.to_string()).copied().unwrap_or(now);
    let release = Release {
        version: *version,
        tag: tag.clone(),
        manifest_sha256: *manifest_sha256,
        sums_sha256: *sums_sha256,
        key: e.key.clone(),
        first_seen,
    };
    let mut ready_at = first_seen.saturating_add(delay);
    // a release signed by a moved key also waits out the week after this wallet first saw the move that put
    // that key in force (the last move before it; none: the root key)
    let moved = log.entries[..e.n as usize]
        .iter()
        .rev()
        .find(|m| matches!(m.kind, Kind::Key { .. }));
    let key_ready = match moved {
        Some(m) => seen
            .key_seen
            .get(&hex(&m.line_hash))
            .copied()
            .unwrap_or(now)
            .saturating_add(KEY_DELAY_SECONDS),
        None => 0,
    };
    ready_at = ready_at.max(key_ready);
    let hand_ok = now >= key_ready;
    if now >= ready_at || (by_hand && hand_ok) {
        Decision::Install { release, by_hand }
    } else {
        Decision::Waiting {
            release,
            ready_at,
            hand_ok,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub file: String,
    pub size: u64,
    pub sha256: Hash,
    pub url: String,
}

/// The release's manifest.json (as release_sign.py writes it): it must hash to the log entry, carry the
/// key's signature (`sig_text`, hex as in manifest.json.sig), name the same version and tag, and give
/// this platform's package at `<releases_url><tag>/<file>`.
pub fn check_manifest(
    bytes: &[u8],
    sig_text: &[u8],
    r: &Release,
    package: &str,
    releases_url: &str,
) -> Result<Package, String> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err("manifest.json is larger than its bound".into());
    }
    if sha256(bytes) != r.manifest_sha256 {
        return Err("manifest.json is not the one in the release log".into());
    }
    let sig = std::str::from_utf8(sig_text)
        .ok()
        .and_then(|t| unhex_sig(t.trim()))
        .ok_or("manifest.json.sig is not a signature")?;
    if !verify_sig(&r.key, bytes, &sig) {
        return Err("manifest.json is not signed by the release key".into());
    }
    let v: Value = serde_json::from_slice(bytes).map_err(|_| "manifest.json is not JSON".to_string())?;
    let o = v.as_object().ok_or("manifest.json is not a JSON object")?;
    if Version::parse(s(o, "version")?) != Some(r.version) || s(o, "tag")? != r.tag {
        return Err("manifest.json names another version or tag than the release log".into());
    }
    let p = o
        .get("packages")
        .and_then(|p| p.get(package))
        .and_then(Value::as_object)
        .ok_or_else(|| format!("this release has no {package}"))?;
    let file = s(p, "file")?;
    if !ok_text(file, 100, b"._-") || file.starts_with('.') {
        return Err("the package's file name has other characters".into());
    }
    let size = p.get("size").and_then(Value::as_u64).ok_or("the package has no size")?;
    if size == 0 || size > MAX_PACKAGE_BYTES {
        return Err("the package's size is outside its bound".into());
    }
    let url = s(p, "url")?;
    if url != format!("{releases_url}{}/{file}", r.tag) {
        return Err("the package is not on the project's release page".into());
    }
    Ok(Package {
        file: file.to_string(),
        size,
        sha256: h(p, "sha256")?,
        url: url.to_string(),
    })
}

/// The downloaded program must be exactly the one in the manifest.
pub fn check_package(bytes: &[u8], p: &Package) -> Result<(), String> {
    if bytes.len() as u64 != p.size || sha256(bytes) != p.sha256 {
        return Err("the download is not the signed file".into());
    }
    Ok(())
}

/// A new file beside `path`, under a name no other program is using (`<name>.<kind>-<16 random hex>`):
/// created only where nothing is (never through a link someone left), for this user only.
fn create_beside(path: &Path, kind: &str) -> std::io::Result<(PathBuf, File)> {
    use ring::rand::SecureRandom;
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name"))?
        .to_string_lossy()
        .to_string();
    let mut r = [0u8; 8];
    ring::rand::SystemRandom::new()
        .fill(&mut r)
        .map_err(|_| std::io::Error::other("no random numbers"))?;
    let p = path.with_file_name(format!("{name}.{kind}-{}", hex(&r)));
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let f = o.open(&p)?;
    Ok((p, f))
}

/// Writes `bytes`, syncs them to disk, and reads them back through the same file (from the system's cache:
/// it catches a short write or a file-system error, not a disk that lies).
fn write_checked(f: &mut File, bytes: &[u8]) -> std::io::Result<()> {
    f.write_all(bytes)?;
    f.sync_all()?;
    f.rewind()?;
    let mut back = Vec::with_capacity(bytes.len());
    f.take(bytes.len() as u64 + 1).read_to_end(&mut back)?;
    if back.len() != bytes.len() || sha256(&back) != sha256(bytes) {
        return Err(std::io::Error::other("what was written is not what was read back"));
    }
    Ok(())
}

/// Syncs the folder that holds `path`, so a rename into it is on disk too (Unix; Windows has no such call).
fn sync_folder(path: &Path) {
    #[cfg(unix)]
    {
        let dir = match path.parent() {
            Some(d) if !d.as_os_str().is_empty() => d,
            _ => Path::new("."),
        };
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Writes a small file whole (update.json, the wallet's settings): a new file beside it, synced and read
/// back, renamed over it, the folder synced (Unix). A power cut leaves the old file or the new one, not an
/// empty or cut one. The file is this user's only (0600 on Unix).
pub fn save(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let err = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    let (tmp, mut f) = create_beside(path, "tmp").map_err(err)?;
    let r = write_checked(&mut f, bytes).and_then(|_| {
        drop(f);
        std::fs::rename(&tmp, path)
    });
    if let Err(e) = r {
        let _ = std::fs::remove_file(&tmp);
        return Err(err(e));
    }
    sync_folder(path);
    Ok(())
}

/// Puts the new program in place of `exe`: written beside it first under a name of its own (see
/// [`create_beside`]: two wallets run from one program file never meet), synced and read back, then renamed
/// over it. On Linux the rename is one step, so a cut at any moment leaves one whole program. On Windows the
/// running file must be renamed aside first (Windows allows that, not a write): a cut between the two renames
/// leaves the program as `<name>.prev` (rename it back by hand). Either way the program it replaced stays
/// beside it as `<name>.prev`, so [`put_back`] can undo the update (a second update before the restart keeps the
/// program that is running as `<name>.prev` instead, see [`install_with`] and [`swap_in_aside`]). The running
/// program keeps running; the new one starts next time.
pub fn install(exe: &Path, bytes: &[u8]) -> Result<(), String> {
    install_with(exe, bytes, false, || Ok(()))
}

/// [`install`], with `before_swap` run once the new program is written and checked, directly before it takes the
/// place of `exe` (the wallet saves its start record there); an error from it stops the update. `again` is a
/// second update before the restart: `exe` is an update that never ran, so the new one goes straight over it and
/// `<name>.prev`, the program running now, stays the way back (with no `<name>.prev` it is a plain install).
pub fn install_with(
    exe: &Path,
    bytes: &[u8],
    again: bool,
    before_swap: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let err = |what: &str, e: std::io::Error| format!("cannot {what}: {e}");
    let (new, mut f) = create_beside(exe, "new").map_err(|e| err("write the update", e))?;
    let r = write_checked(&mut f, bytes)
        .map_err(|e| err("write the update", e))
        .and_then(|_| mark_runnable(exe, &f).map_err(|e| err("mark the update runnable", e)));
    drop(f); // closed before any rename (Windows)
    let swap = || {
        if !again || !beside_as(exe, "prev").is_file() {
            return swap_in(exe, &new);
        }
        std::fs::rename(&new, exe).map_err(|e| ("put the update in place", e))?;
        sync_folder(exe);
        Ok(())
    };
    let r = r
        .and_then(|_| before_swap())
        .and_then(|_| swap().map_err(|(what, e)| err(what, e)));
    if r.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    r
}

/// The program's own permissions, and runnable by its owner (Unix).
fn mark_runnable(exe: &Path, f: &File) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(exe)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0o755)
            | 0o100;
        f.set_permissions(std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = (exe, f);
    Ok(())
}

/// `<name>.<ext>` beside the program.
fn beside_as(exe: &Path, ext: &str) -> PathBuf {
    let name = exe.file_name().unwrap_or_default().to_string_lossy();
    exe.with_file_name(format!("{name}.{ext}"))
}

fn swap_in(exe: &Path, new: &Path) -> Result<(), (&'static str, std::io::Error)> {
    let prev = beside_as(exe, "prev");
    if cfg!(windows) {
        swap_in_aside(exe, new, &prev)?;
    } else {
        // a second name for the program that is about to be replaced (the rename below unlinks only the old
        // name); a copy where the file system cannot link. A failure here stops the update: no way back, no update.
        let _ = std::fs::remove_file(&prev);
        if std::fs::hard_link(exe, &prev).is_err() {
            std::fs::copy(exe, &prev).map_err(|e| ("keep the old program beside it", e))?;
        }
        if let Err(e) = std::fs::rename(new, exe) {
            let _ = std::fs::remove_file(&prev);
            return Err(("put the update in place", e));
        }
    }
    sync_folder(exe);
    Ok(())
}

/// The Windows way of [`swap_in`]: the running program is renamed aside to `prev` (Windows allows that, not a
/// write or a delete), then the update takes its name. A `prev` that cannot be removed is the running program
/// itself (#215): an update this run already put in place, the wallet not restarted into it yet (an open password
/// wallet waits for the person), so the running file is `prev` and `exe` is a program that is not running. The new
/// one then goes straight over `exe`, and `prev`, the program running now, stays the way back. That is an
/// assumption: two wallets run from one program file, or a `prev` held by another program, leave `exe` running
/// too, and the rename then fails as before (nothing moved; the next look tries again).
fn swap_in_aside(exe: &Path, new: &Path, prev: &Path) -> Result<(), (&'static str, std::io::Error)> {
    let _ = std::fs::remove_file(prev);
    if std::fs::symlink_metadata(prev).is_ok() {
        return std::fs::rename(new, exe).map_err(|e| ("put the update in place", e));
    }
    std::fs::rename(exe, prev).map_err(|e| ("move the running program aside", e))?;
    if let Err(e) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(prev, exe);
        return Err(("put the update in place", e));
    }
    Ok(())
}

/// Puts the program an update replaced (`<name>.prev`) back in place of `exe`: what a wallet does when the new
/// program will not start or its release was withdrawn. The file that was `exe` is removed (Windows: it is
/// renamed aside first, as the running program may be it, and [`clean_old`] removes it at the next start). It
/// may be gone already (an antivirus took it): the old program goes back all the same.
pub fn put_back(exe: &Path) -> Result<(), String> {
    let prev = beside_as(exe, "prev");
    if !prev.is_file() {
        return Err("the program the update replaced is not beside it any more".into());
    }
    let err = |what: &str, e: std::io::Error| format!("cannot {what}: {e}");
    if cfg!(windows) {
        let old = beside_as(exe, "old");
        let _ = std::fs::remove_file(&old);
        let moved = match std::fs::rename(exe, &old) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false, // gone already: nothing to move
            Err(e) => return Err(err("move the new program aside", e)),
        };
        if let Err(e) = std::fs::rename(&prev, exe) {
            if moved {
                let _ = std::fs::rename(&old, exe);
            }
            return Err(err("put the old program back", e));
        }
    } else {
        std::fs::rename(&prev, exe).map_err(|e| err("put the old program back", e))?;
    }
    sync_folder(exe);
    Ok(())
}

/// Starts of a new program that never reached "healthy" before the wallet puts the old program back.
pub const MAX_START_TRIES: u32 = 3;

/// How the program an update put in place has fared (`launch.json` in the wallet's data folder; nothing
/// secret). The wallet counts starts of an installed version that never ran a healthy minute (or quit on
/// its own); after [`MAX_START_TRIES`] the next start puts the old program back and refuses that version.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// The version an update last put in place, and how its starts went.
    pub version: Option<Version>,
    pub starts: u32,
    pub healthy: bool,
    /// Versions that would not start on this computer: never installed again.
    pub refused: Vec<Version>,
    /// Times `version` would not even start at an update's restart, so the old program went back
    /// ([`Launch::failed_start`]). Its own count: a start that crashes is counted in `starts`.
    pub failed: u32,
    /// The version whose failed start put the old program back, until the old program's next start has said so.
    pub put_back: Option<Version>,
}

impl Launch {
    /// A missing or unreadable file is a fresh start (it only ever loses a count, never makes a refusal up).
    pub fn from_bytes(b: &[u8]) -> Launch {
        let Ok(v) = serde_json::from_slice::<Value>(b) else {
            return Launch::default();
        };
        let ver = |x: &Value| x.as_str().and_then(Version::parse);
        Launch {
            version: v.get("version").and_then(ver),
            starts: v.get("starts").and_then(Value::as_u64).unwrap_or(0).min(1000) as u32,
            healthy: v.get("healthy").and_then(Value::as_bool).unwrap_or(false),
            refused: v
                .get("refused")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(ver).take(64).collect())
                .unwrap_or_default(),
            failed: v.get("failed").and_then(Value::as_u64).unwrap_or(0).min(1000) as u32,
            put_back: v.get("put_back").and_then(ver),
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let j = json!({"version": self.version.map(|v| v.to_string()), "starts": self.starts, "healthy": self.healthy,
                       "refused": self.refused.iter().map(|v| v.to_string()).collect::<Vec<_>>(),
                       "failed": self.failed, "put_back": self.put_back.map(|v| v.to_string())});
        (serde_json::to_string_pretty(&j).unwrap() + "\n").into_bytes()
    }

    /// A version was just put in place: its starts are counted afresh. The same version put in place again after
    /// it would not start keeps its count of failed starts (`failed`), so that cannot repeat for ever.
    pub fn installed(&mut self, v: Version) {
        if self.version != Some(v) {
            self.failed = 0;
        }
        self.version = Some(v);
        self.starts = 0;
        self.healthy = false;
    }

    /// The program an update put in place (`v`) would not even start at the restart, so the old program was put
    /// back. True when that happened MAX_START_TRIES times and `v` is now refused; until then a later look installs
    /// `v` again (an antivirus holding the new file for a moment, low memory or a busy file must not cost a good
    /// release for good). A start that does happen still gets all its MAX_START_TRIES tries.
    pub fn failed_start(&mut self, v: Version) -> bool {
        if self.version != Some(v) {
            self.version = Some(v);
            self.starts = 0;
            self.failed = 0;
        }
        self.healthy = false;
        self.failed += 1;
        self.put_back = Some(v);
        if self.failed >= MAX_START_TRIES {
            self.refuse(v);
            return true;
        }
        false
    }

    /// The running program (`current`) starts. True when it is an installed version that never proved itself
    /// and has used up its tries: put the old program back.
    pub fn start(&mut self, current: Version) -> bool {
        if self.version != Some(current) || self.healthy {
            return false;
        }
        self.starts += 1;
        self.starts > MAX_START_TRIES
    }

    /// The running program has run well (a minute, or a quit of its own). True when that changed the record.
    pub fn mark_healthy(&mut self, current: Version) -> bool {
        if self.version != Some(current) || self.healthy {
            return false;
        }
        self.healthy = true;
        true
    }

    /// `v` is put back or withdrawn: never installed again by this wallet.
    pub fn refuse(&mut self, v: Version) {
        if !self.refused.contains(&v) {
            self.refused.push(v);
        }
        if self.version == Some(v) {
            self.version = None;
            self.starts = 0;
            self.failed = 0;
        }
    }
}

/// Whether [`install`] can write beside `exe`, found out before anything is downloaded (a file of its own,
/// made and removed: never one another wallet is writing).
pub fn can_install(exe: &Path) -> Result<(), String> {
    let (probe, f) = create_beside(exe, "new").map_err(|e| format!("cannot write beside the program ({e})"))?;
    drop(f);
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// Removes `<name>.<kind>-<16 hex>` files beside `path` that are more than an hour old: what a cut left
/// (a younger one may be another wallet's, still being written).
pub fn clean_beside(path: &Path, kind: &str) {
    let (Some(name), Some(dir)) = (path.file_name(), path.parent()) else {
        return;
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let prefix = format!("{}.{kind}-", name.to_string_lossy());
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        let ours = n
            .strip_prefix(&prefix)
            .is_some_and(|r| r.len() == 16 && unhex::<8>(r).is_some());
        // symlink_metadata: a link is judged (and removed) as itself, never followed
        let old = std::fs::symlink_metadata(e.path())
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age.as_secs() > 3600);
        if ours && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// At start: removes what an earlier update left beside the program.
pub fn clean_old(exe: &Path) {
    if let Some(name) = exe.file_name() {
        let name = name.to_string_lossy();
        // `.old` is a program put aside by a [`put_back`] on Windows (`.prev` stays: it is the way back)
        let _ = std::fs::remove_file(exe.with_file_name(format!("{name}.old")));
        // the one name earlier versions used
        let _ = std::fs::remove_file(exe.with_file_name(format!("{name}.new")));
        clean_beside(exe, "new");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(Version::parse("1.0.10").unwrap() > Version::parse("1.0.9").unwrap());
        for bad in ["1.0", "1.0.0.0", "01.0.0", "1.a.0", "", "1..0", "-1.0.0", "1.0.0 "] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_built_in_checkpoint_is_empty_or_well_formed() {
        assert!(official::CHECKPOINT.is_empty() || official::checkpoint().is_some());
        let h = hex(&[7; 32]);
        assert_eq!(
            Checkpoint::parse(&format!("12 {h}")),
            Some(Checkpoint { len: 12, head: [7; 32] })
        );
        for bad in [
            String::new(),
            format!("0 {h}"),
            format!("012 {h}"),
            format!("12  {h}"),
            "12 00".into(),
            format!("x {h}"),
        ] {
            assert!(Checkpoint::parse(&bad).is_none(), "{bad}");
        }
    }

    /// #215: a second update before the restart. The `.prev` the first one left cannot be removed (here a
    /// folder stands in for the running program Windows will not delete): the update goes over the program,
    /// which is not running, and `.prev` stays the way back.
    #[test]
    fn a_second_update_before_the_restart_keeps_the_running_program_as_the_way_back() {
        let dir = std::env::temp_dir().join(format!("goose-update-aside-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("goosecoin-wallet.exe");
        let prev = beside_as(&exe, "prev");
        let new = beside_as(&exe, "new");
        // the plain case first: the program goes aside, the update takes its name
        std::fs::write(&exe, b"1.0.0").unwrap();
        std::fs::write(&new, b"1.0.1").unwrap();
        swap_in_aside(&exe, &new, &prev).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"1.0.1");
        assert_eq!(std::fs::read(&prev).unwrap(), b"1.0.0");
        // `.prev` that will not go
        std::fs::remove_file(&prev).unwrap();
        std::fs::create_dir(&prev).unwrap();
        std::fs::write(prev.join("running"), b"1.0.0").unwrap();
        std::fs::write(&new, b"1.0.2").unwrap();
        swap_in_aside(&exe, &new, &prev).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"1.0.2");
        assert!(!new.exists());
        assert_eq!(std::fs::read(prev.join("running")).unwrap(), b"1.0.0");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hex_is_lower_case_only() {
        assert_eq!(unhex::<2>("0aff"), Some([0x0a, 0xff]));
        assert!(unhex::<2>("0AFF").is_none());
        assert!(unhex::<2>("0af").is_none());
    }
}
