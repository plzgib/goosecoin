//! A wallet's key (01 §4): a 32-byte secret, the ML-DSA-44 key pair made from it, and its address;
//! and the 32 bytes its recovery words carry (the secret itself, or with a passphrase what the secret
//! was made from, see [`crate::words`]).

use goose_rules::crypto::{self, SecretKey};
use goose_rules::hash::{address_of, Addr};
use zeroize::Zeroizing;

pub struct Keys {
    secret: Zeroizing<[u8; 32]>,
    words: Zeroizing<[u8; 32]>,
    passphrase: bool,
    pub pk: Vec<u8>,
    sk: SecretKey,
    pub addr: Addr,
}

pub fn random32() -> Result<[u8; 32], String> {
    let mut b = [0u8; 32];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut b)
        .map_err(|_| "no random numbers from the system".to_string())?;
    Ok(b)
}

impl Keys {
    /// A key whose words carry its secret (no passphrase).
    pub fn from_secret(secret: &[u8; 32]) -> Keys {
        Keys::make(secret, secret, false)
    }

    /// A key from its words' 32 bytes and, when one was chosen, a BIP-39 passphrase.
    pub fn from_words(words: &[u8; 32], passphrase: Option<&str>) -> Result<Keys, String> {
        match passphrase {
            None => Ok(Keys::from_secret(words)),
            Some(p) => {
                let s = crate::words::secret_with_passphrase(words, p)?;
                Ok(Keys::make(&s, words, true))
            }
        }
    }

    /// A key opened from a key file, which keeps both the secret and the words' bytes.
    pub(crate) fn from_parts(secret: &[u8; 32], words: &[u8; 32], passphrase: bool) -> Keys {
        Keys::make(secret, words, passphrase)
    }

    fn make(secret: &[u8; 32], words: &[u8; 32], passphrase: bool) -> Keys {
        let (pk, sk) = crypto::wallet_keys(secret);
        let addr = address_of(&pk);
        Keys {
            secret: Zeroizing::new(*secret),
            words: Zeroizing::new(*words),
            passphrase,
            pk,
            sk,
            addr,
        }
    }

    /// A new key from the system's random numbers, with a BIP-39 passphrase when one is given.
    pub fn generate(passphrase: Option<&str>) -> Result<Keys, String> {
        if let Some(p) = passphrase {
            crate::words::new_passphrase_ok(p)?;
        }
        let w = Zeroizing::new(random32()?);
        Keys::from_words(&w, passphrase)
    }

    /// True when the words need a passphrase to give this key.
    pub fn has_passphrase(&self) -> bool {
        self.passphrase
    }

    pub(crate) fn words_bytes(&self) -> &[u8; 32] {
        &self.words
    }

    pub fn secret(&self) -> &[u8; 32] {
        &self.secret
    }

    pub fn words(&self) -> Zeroizing<String> {
        crate::words::to_words(&self.words)
    }

    pub fn address(&self) -> String {
        crate::addr::encode(&self.addr)
    }

    /// A hedged signature (01 §4: signing may be randomised; verification does not depend on it).
    pub fn sign(&self, msg: &[u8], ctx: &[u8]) -> Result<Vec<u8>, String> {
        let rnd = Zeroizing::new(random32()?);
        Ok(crypto::sign(&self.sk, msg, ctx, &rnd))
    }
}

/// Shows the address only: a key never reaches a log.
impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Keys({})", self.address())
    }
}
