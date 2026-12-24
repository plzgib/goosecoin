//! The key file: one small JSON file a person can read, holding the wallet secret sealed with a
//! password (Argon2id, then XChaCha20-Poly1305), or, when the person chose no password, the secret
//! itself with `"protected": false` written plainly in the file. A wallet made with a BIP-39
//! passphrase says `"passphrase": true` and keeps the words' 32 bytes next to the secret (sealed the
//! same way), so the words can be shown again; the passphrase itself is never written.
//!
//! The network, the address and the Argon2 settings are bound to the seal (authenticated data), and
//! the address is made again from the opened secret and compared, so a file whose fields were
//! changed does not open. Argon2 settings read from a file are bounded, so a crafted file cannot make
//! the wallet use more than 256 MiB or eight passes.

use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use serde_json::{json, Map, Value};
use zeroize::Zeroizing;

use crate::keys::{random32, Keys};

pub const FILE_KIND: &str = "goosecoin-3 key";
pub const VERSION: u64 = 1;
/// 64 MiB, three passes, one lane: a second or less on a desktop.
pub const M_KIB: u32 = 65_536;
pub const T_COST: u32 = 3;
pub const P_COST: u32 = 1;
const M_MAX: u32 = 262_144; // 256 MiB
const T_MAX: u32 = 8;
const P_MAX: u32 = 8;

fn hex(b: &[u8]) -> String {
    goose_rules::codec::to_hex(b)
}

fn unhex(v: Option<&Value>, n: usize, what: &str) -> Result<Vec<u8>, String> {
    let s = v.and_then(Value::as_str).ok_or(format!("the key file has no {what}"))?;
    if s.len() != 2 * n || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("the key file's {what} is not {n} bytes of hex"));
    }
    Ok((0..n)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect())
}

fn aad(net: &str, addr: &str, m: u32, t: u32, p: u32, salt: &[u8], passphrase: bool) -> Vec<u8> {
    let mut a = format!("{FILE_KIND}|{VERSION}|{net}|{addr}|argon2id|{m}|{t}|{p}|{}", hex(salt));
    if passphrase {
        a.push_str("|passphrase");
    }
    a.into_bytes()
}

fn derive(password: &[u8], salt: &[u8], m: u32, t: u32, p: u32) -> Result<Zeroizing<[u8; 32]>, String> {
    let params = Params::new(m, t, p, Some(32)).map_err(|e| format!("Argon2 settings: {e}"))?;
    let mut k = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password, salt, &mut k[..])
        .map_err(|e| format!("Argon2: {e}"))?;
    Ok(k)
}

/// The file's text for `keys` on network `net`; `password` None writes the secret unprotected.
pub fn seal(keys: &Keys, net: &str, password: Option<&[u8]>) -> Result<String, String> {
    let addr = keys.address();
    let pp = keys.has_passphrase();
    // the sealed bytes: the secret, then (with a passphrase) the words' bytes
    let mut plain = Zeroizing::new(keys.secret().to_vec());
    if pp {
        plain.extend_from_slice(keys.words_bytes());
    }
    let mut v = match password {
        None => json!({"file": FILE_KIND, "version": VERSION, "net": net, "addr": addr, "protected": false,
                       "secret": hex(keys.secret())}),
        Some(pw) => {
            if pw.is_empty() {
                return Err("an empty password protects nothing: choose one, or no password".into());
            }
            let salt = random32()?;
            let salt = &salt[..16];
            let nonce = &random32()?[..24].to_vec();
            let k = derive(pw, salt, M_KIB, T_COST, P_COST)?;
            let c = XChaCha20Poly1305::new(Key::from_slice(&k[..]));
            let a = aad(net, &addr, M_KIB, T_COST, P_COST, salt, pp);
            let sealed = c
                .encrypt(
                    XNonce::from_slice(nonce),
                    Payload {
                        msg: &plain[..],
                        aad: &a,
                    },
                )
                .map_err(|_| "the secret could not be sealed".to_string())?;
            json!({"file": FILE_KIND, "version": VERSION, "net": net, "addr": addr, "protected": true,
                   "kdf": {"name": "argon2id", "m_kib": M_KIB, "t": T_COST, "p": P_COST, "salt": hex(salt)},
                   "cipher": "xchacha20poly1305", "nonce": hex(nonce), "sealed": hex(&sealed)})
        }
    };
    if pp {
        v["passphrase"] = Value::Bool(true);
        if password.is_none() {
            v["words"] = Value::from(hex(keys.words_bytes()));
        }
    }
    Ok(serde_json::to_string_pretty(&v).unwrap() + "\n")
}

/// What a key file says before it is opened.
pub struct Head {
    pub net: String,
    pub addr: String,
    pub protected: bool,
    /// The words need a BIP-39 passphrase to give this key.
    pub passphrase: bool,
    obj: Map<String, Value>,
}

pub fn read_head(text: &str) -> Result<Head, String> {
    let v: Value = serde_json::from_str(text).map_err(|_| "this is not a key file".to_string())?;
    let obj = v.as_object().ok_or("this is not a key file")?.clone();
    if obj.get("file").and_then(Value::as_str) != Some(FILE_KIND) {
        return Err("this is not a goosecoin-3 key file".into());
    }
    if obj.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Err("this key file was written by a newer wallet".into());
    }
    let net = obj
        .get("net")
        .and_then(Value::as_str)
        .ok_or("the key file names no network")?
        .to_string();
    let addr = obj
        .get("addr")
        .and_then(Value::as_str)
        .ok_or("the key file names no address")?
        .to_string();
    let protected = obj
        .get("protected")
        .and_then(Value::as_bool)
        .ok_or("the key file does not say if it is protected")?;
    let passphrase = match obj.get("passphrase") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err("the key file's passphrase field is not true or false".into()),
    };
    Ok(Head {
        net,
        addr,
        protected,
        passphrase,
        obj,
    })
}

/// Opens a key file; `password` is needed when it is protected.
pub fn open(text: &str, password: Option<&[u8]>) -> Result<(Head, Keys), String> {
    let h = read_head(text)?;
    let o = &h.obj;
    let mut secret = Zeroizing::new([0u8; 32]);
    let mut words = Zeroizing::new([0u8; 32]);
    let n = if h.passphrase { 64 } else { 32 };
    if h.protected {
        let pw = password.ok_or("this key file is protected by a password")?;
        let kdf = o
            .get("kdf")
            .and_then(Value::as_object)
            .ok_or("the key file has no Argon2 settings")?;
        if kdf.get("name").and_then(Value::as_str) != Some("argon2id")
            || o.get("cipher").and_then(Value::as_str) != Some("xchacha20poly1305")
        {
            return Err("the key file uses a seal this wallet does not know".into());
        }
        let num = |k: &str, max: u32| -> Result<u32, String> {
            match kdf.get(k).and_then(Value::as_u64) {
                Some(x) if x >= 1 && x <= max as u64 => Ok(x as u32),
                _ => Err(format!("the key file's Argon2 setting {k} is out of bounds")),
            }
        };
        let (m, t, p) = (num("m_kib", M_MAX)?, num("t", T_MAX)?, num("p", P_MAX)?);
        let salt = unhex(kdf.get("salt"), 16, "salt")?;
        let nonce = unhex(o.get("nonce"), 24, "nonce")?;
        let sealed = unhex(o.get("sealed"), n + 16, "sealed secret")?;
        let k = derive(pw, &salt, m, t, p)?;
        let c = XChaCha20Poly1305::new(Key::from_slice(&k[..]));
        let a = aad(&h.net, &h.addr, m, t, p, &salt, h.passphrase);
        let opened = Zeroizing::new(
            c.decrypt(XNonce::from_slice(&nonce), Payload { msg: &sealed, aad: &a })
                .map_err(|_| "wrong password, or the key file was changed".to_string())?,
        );
        secret.copy_from_slice(&opened[..32]);
        words.copy_from_slice(&opened[n - 32..n]);
    } else {
        let s = Zeroizing::new(unhex(o.get("secret"), 32, "secret")?);
        secret.copy_from_slice(&s);
        let w = Zeroizing::new(if h.passphrase {
            unhex(o.get("words"), 32, "words")?
        } else {
            s.to_vec()
        });
        words.copy_from_slice(&w);
    }
    let keys = Keys::from_parts(&secret, &words, h.passphrase);
    if keys.address() != h.addr {
        return Err("the key file's address is not the address of its secret".into());
    }
    Ok((h, keys))
}

/// The ending of a side file, kept for this use alone: no key file may have it, so what is found under
/// such a name is a leftover of ours. A plain `.new` could be somebody's own file.
const SIDE_ENDING: &str = ".goosecoin-new";

/// Where a key file is written before it takes its name: the whole name, then the side file ending
/// (`wallet.key.goosecoin-new` for `wallet.key`).
pub fn side_file(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(SIDE_ENDING);
    p.into()
}

/// Writes `text` next to `path` (its [`side_file`]), readable by its owner only, flushed to the disk.
/// Returns the side file's path; on an error nothing is left there.
fn write_aside(path: &Path, text: &str) -> Result<PathBuf, String> {
    let name = path.file_name().ok_or("the key file needs a name")?.to_string_lossy();
    // Windows drops dots and blanks at the end of a name
    if name.trim_end_matches(['.', ' ']).to_ascii_lowercase().ends_with(SIDE_ENDING) {
        return Err(format!("a key file's name cannot end in {SIDE_ENDING}: choose another name"));
    }
    let tmp = side_file(path);
    // a leftover from a write that was cut short (a crash, a power cut) is never the key file: it goes,
    // or a new wallet could never be made here (and an unprotected one would leave a secret lying there)
    let _ = std::fs::remove_file(&tmp);
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o
        .open(&tmp)
        .map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    if let Err(e) = f.write_all(text.as_bytes()).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("cannot write the key file: {e}"));
    }
    Ok(tmp)
}

/// Writes a new key file: never over an existing file, readable by its owner only, and complete or
/// not there at all (written aside, then renamed).
pub fn write_new(path: &Path, text: &str) -> Result<(), String> {
    if path.exists() {
        return Err(format!(
            "{} exists already: a key file is never overwritten",
            path.display()
        ));
    }
    let tmp = write_aside(path, text)?;
    let taken = || format!("{} exists already: a key file is never overwritten", path.display());
    // a hard link is refused when the name is taken, so nothing written in between is replaced; a
    // folder without hard links (a FAT memory stick) gets the rename after one more look
    let r = match std::fs::hard_link(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(taken()),
        Err(_) if path.exists() => Err(taken()),
        Err(_) => std::fs::rename(&tmp, path).map_err(|e| format!("cannot write the key file: {e}")),
    };
    let _ = std::fs::remove_file(&tmp);
    sync_folder(path);
    r
}

/// Flushes the folder that holds `path` to the disk (Windows has no such call), so a power cut cannot take back the
/// name a key file just got. A folder that cannot be flushed is no error: the key file in it is whole and stays, and
/// an error would say that there is none.
fn sync_folder(path: &Path) {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if cfg!(unix) {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
}

/// Renames `tmp` over `path`. Windows refuses that ("Access is denied", or a sharing violation) while another program
/// has one of the two open, as a virus scan, the search indexer or a backup does for a moment: it is tried again for
/// up to 2 seconds.
fn rename_over(tmp: &Path, path: &Path) -> std::io::Result<()> {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match std::fs::rename(tmp, path) {
            Err(e) if cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32)) && std::time::Instant::now() < end => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            r => return r,
        }
    }
}

/// Seals the key file at `path` again (a new password, or the same key brought back from its words):
/// the only way a key file is ever written over. `text` must be a key file for the same network and
/// the same address as the one there now, or nothing is written. The new file is complete before it
/// takes the old one's place (written aside, then renamed over it), so a cut-short write leaves the
/// old file as it was.
pub fn replace(path: &Path, text: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|_| "there is no key file to seal again".to_string())?;
    let (old, new) = (read_head(&old)?, read_head(text)?);
    if old.addr != new.addr || old.net != new.net || old.passphrase != new.passphrase {
        return Err("that key is not the key in this PC's key file: nothing changed".into());
    }
    let tmp = write_aside(path, text)?;
    rename_over(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot write the key file: {e}")
    })?;
    sync_folder(path); // so a power cut cannot bring the old file back
    Ok(())
}

impl std::fmt::Debug for Head {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Head({}, {}, protected {})", self.net, self.addr, self.protected)
    }
}
