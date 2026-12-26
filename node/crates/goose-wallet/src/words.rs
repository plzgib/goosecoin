//! Recovery words: 32 bytes as 24 words of the BIP-39 English list (256 bits and an 8-bit check).
//!
//! Without a passphrase (the default) the words carry the wallet secret itself, so the same words
//! always give the same key (01 §4 derives the key from the secret). With the optional BIP-39
//! passphrase (an advanced choice at setup) the secret is made from the words and the passphrase
//! together: the BIP-39 seed (PBKDF2-HMAC-SHA512, 2048 rounds, salt "mnemonic" + passphrase, both
//! NFKD), then SHA3-256("goosecoin|bip39-seed|" || seed). The words alone then open nothing, and a
//! forgotten passphrase cannot be recovered by anyone.

use std::fmt::Write;

use bip39::{Language, Mnemonic};
use sha3::{Digest, Sha3_256};
use zeroize::{Zeroize, Zeroizing};

pub const SEED_TAG: &[u8] = b"goosecoin|bip39-seed|";
/// The shortest passphrase accepted when making a NEW wallet. Restoring or recovering an older
/// wallet with a shorter passphrase still works (`passphrase_ok`), so nobody is locked out.
pub const PASSPHRASE_MIN: usize = 10;
/// A passphrase is text a person types: at most this many bytes.
pub const PASSPHRASE_MAX: usize = 256;

/// Room for 24 words of at most 8 letters and their blanks: a string that has to grow leaves copies of the words in
/// memory.
const WORDS_ROOM: usize = 24 * 9;

/// The wallet secret made from the words' 32 bytes and a BIP-39 passphrase (not empty).
pub fn secret_with_passphrase(words: &[u8; 32], passphrase: &str) -> Result<Zeroizing<[u8; 32]>, String> {
    passphrase_ok(passphrase)?;
    let m = Mnemonic::from_entropy_in(Language::English, words).expect("32 bytes are 24 words");
    let seed = Zeroizing::new(m.to_seed(passphrase));
    let mut h = Sha3_256::new();
    h.update(SEED_TAG);
    h.update(&seed[..]);
    let mut digest = h.finalize();
    let mut s = Zeroizing::new([0u8; 32]);
    s.copy_from_slice(&digest);
    digest.as_mut_slice().zeroize();
    Ok(s)
}

pub fn passphrase_ok(passphrase: &str) -> Result<(), String> {
    if passphrase.is_empty() {
        return Err("an empty passphrase is no passphrase: type one, or leave the option off".into());
    }
    if passphrase.len() > PASSPHRASE_MAX {
        return Err(format!("a passphrase is at most {PASSPHRASE_MAX} bytes"));
    }
    Ok(())
}

/// A passphrase for a NEW wallet: `passphrase_ok`, and at least `PASSPHRASE_MIN` characters.
/// Standard BIP-39 stretches a passphrase with 2048 PBKDF2-HMAC-SHA512 rounds, so a short one can
/// be guessed quickly if the 24 words are found.
pub fn new_passphrase_ok(passphrase: &str) -> Result<(), String> {
    passphrase_ok(passphrase)?;
    if passphrase.chars().count() < PASSPHRASE_MIN {
        return Err(format!(
            "a passphrase needs at least {PASSPHRASE_MIN} characters: a short one can be guessed quickly if the 24 words are found"
        ));
    }
    Ok(())
}

pub fn to_words(secret: &[u8; 32]) -> Zeroizing<String> {
    let m = Mnemonic::from_entropy_in(Language::English, secret).expect("32 bytes are 24 words");
    let mut text = Zeroizing::new(String::with_capacity(WORDS_ROOM));
    write!(text, "{m}").expect("a string takes any text");
    text
}

/// The 32 bytes of 24 words (spaces, case and extra blanks do not matter). An error says what is wrong.
/// The invisible U+FEFF that pasted text or a saved file can carry is a blank too, as on the wallet's screens
/// (ui/app.js) and in the web wallet (wallet-core.js): the same text gives the same wallet everywhere.
pub fn from_words(text: &str) -> Result<Zeroizing<[u8; 32]>, String> {
    let mut norm = Zeroizing::new(String::with_capacity(2 * text.len()));   // a small letter can be longer than its capital
    norm.extend(text.chars().map(|c| if c == '\u{feff}' { ' ' } else { c }).flat_map(char::to_lowercase));
    let n = norm.split_whitespace().count();
    if n != 24 {
        return Err(format!("24 words are needed, not {n}"));
    }
    let m = Mnemonic::parse_in_normalized(Language::English, &norm).map_err(|e| match e {
        bip39::Error::UnknownWord(i) => format!("word {} is not on the list", i + 1),
        bip39::Error::InvalidChecksum => "the words do not check out: one is wrong or out of order".into(),
        e => format!("the words cannot be read: {e}"),
    })?;
    let (mut e, len) = m.to_entropy_array();
    if len != 32 {
        e.zeroize();
        return Err("24 words are needed".into());
    }
    let mut s = Zeroizing::new([0u8; 32]);
    s.copy_from_slice(&e[..32]);
    e.zeroize();
    Ok(s)
}
