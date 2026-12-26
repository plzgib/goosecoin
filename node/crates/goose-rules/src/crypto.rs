//! 01 §3 and §4: ML-DSA-44 keys, signatures and the wallet key derivation, over `goose-ffi`.
//! Mirrors `chain3/goose3/crypto.py`.

use goose_ffi::mldsa44;
use sha3::{Digest, Sha3_256};
use zeroize::{Zeroize, Zeroizing};

pub use goose_ffi::mldsa44::SecretKey;

pub const PK_BYTES: usize = mldsa44::PUBLIC_KEY_BYTES;
pub const SK_BYTES: usize = mldsa44::SECRET_KEY_BYTES;
pub const SIG_BYTES: usize = mldsa44::SIGNATURE_BYTES;

/// 01 §4: xi = SHA3-256("goosecoin|mldsa44|" || secret); (pk, sk) = ML-DSA.KeyGen_internal(xi).
pub fn wallet_keys(secret: &[u8; 32]) -> (Vec<u8>, SecretKey) {
    let mut digest = Sha3_256::new()
        .chain_update(b"goosecoin|mldsa44|")
        .chain_update(secret)
        .finalize();
    let mut xi = Zeroizing::new([0u8; 32]);
    xi.copy_from_slice(&digest);
    digest.as_mut_slice().zeroize();
    let (pk, sk) = mldsa44::keypair_from_seed(&xi);
    (pk.0.to_vec(), sk)
}

/// A signature over `msg` with context `ctx`. `rnd` zero gives the reproducible signature the
/// test vectors use (01 §4).
pub fn sign(sk: &SecretKey, msg: &[u8], ctx: &[u8], rnd: &[u8; 32]) -> Vec<u8> {
    mldsa44::sign(sk, msg, ctx, rnd).0.to_vec()
}

/// ML-DSA.Verify (FIPS 204, pure, with context). Wrong lengths are false.
pub fn verify(pk: &[u8], msg: &[u8], ctx: &[u8], sig: &[u8]) -> bool {
    mldsa44::verify_bytes(pk, msg, ctx, sig)
}
