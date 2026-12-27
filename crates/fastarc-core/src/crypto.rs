//! Cryptographic primitives for MetaPouch (`.mpch`) AEAD encryption and WinZip AES AE-2.
//!
//! Uses Argon2id + BLAKE3 key separation for `.mpch` containers with AES-256-GCM or
//! XChaCha20-Poly1305, and PBKDF2-HMAC-SHA1 + AES-CTR (LE counter starting at 1) +
//! HMAC-SHA1-80 for WinZip AES-128/192/256 compatibility.

use std::fs::File;
use std::path::Path;

use aes::{Aes128, Aes192, Aes256};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce as GcmNonce};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use ctr::Ctr128LE;
use ctr::cipher::{KeyIvInit, StreamCipher};
use hmac::{Hmac, Mac};
use pbkdf2::pbkdf2_hmac;
use sha1::Sha1;
use zeroize::Zeroizing;

use crate::error::{FastArcError, Result};
use crate::types::{CipherId, DecryptCredentials};

/// Authentication tag length (bytes) for AES-256-GCM and XChaCha20-Poly1305.
pub const MPCH_AEAD_TAG_LEN: usize = 16;

/// Serialized size (bytes) of the `.mpch` crypto header block.
pub const MPCH_CRYPTO_HEADER_LEN: usize = 88;

/// Nonce domain byte for encrypting the `.mpch` TOC.
pub const MPCH_DOMAIN_TOC: u8 = 0x01;

/// Nonce domain byte for encrypting `.mpch` data blocks.
pub const MPCH_DOMAIN_BLOCK: u8 = 0x02;

/// Maximum Argon2id memory parameter (KiB) allowed for `.mpch` headers (1 GiB).
pub const MPCH_MAX_ARGON2_MEM_KIB: u32 = 1_048_576;

/// Maximum Argon2id iteration count allowed for `.mpch` headers.
pub const MPCH_MAX_ARGON2_TIME_COST: u32 = 32;

/// Maximum Argon2id parallelism lanes allowed for `.mpch` headers.
pub const MPCH_MAX_ARGON2_LANES: u32 = 64;

const WINZIP_PBKDF2_ROUNDS: u32 = 1000;
const WINZIP_PVV_LEN: usize = 2;
const WINZIP_AUTH_TAG_LEN: usize = 10;
const WINZIP_AES256_SALT_LEN: usize = 16;
const WINZIP_AES256_KEY_LEN: usize = 32;

const MPCH_TOC_KEY_CONTEXT: &str = "MetaPouch MPCH v1 TOC key";
const MPCH_BLOCK_KEY_CONTEXT: &str = "MetaPouch MPCH v1 BLOCK key";

/// Argon2id and nonce parameters stored in a `.mpch` archive header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MpchCryptoParams {
    pub cipher: CipherId,
    pub mem_kib: u32,
    pub time_cost: u32,
    pub lanes: u32,
    pub salt: [u8; 32],
    pub nonce_prefix: [u8; 24],
    pub keyfile_used: bool,
}

/// Domain-separated encryption keys derived from a master Argon2id output.
pub struct MpchKeys {
    pub toc_key: Zeroizing<[u8; 32]>,
    pub block_key: Zeroizing<[u8; 32]>,
}

/// Fill and return `N` cryptographically secure random bytes.
pub fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut buf = [0u8; N];
    getrandom::getrandom(&mut buf)
        .map_err(|e| FastArcError::CryptoError(format!("OS RNG failure: {e}")))?;
    Ok(buf)
}

/// Read a keyfile and return its zeroizing BLAKE3 digest via streaming I/O.
pub fn read_keyfile_hash(keyfile: &Path) -> Result<Zeroizing<[u8; 32]>> {
    let mut file = File::open(keyfile)?;
    let mut hasher = blake3::Hasher::new();
    hasher.update_reader(&mut file)?;
    Ok(Zeroizing::new(*hasher.finalize().as_bytes()))
}

/// Validate `.mpch` Argon2id parameters against safe DoS bounds.
pub fn validate_mpch_argon2_params(mem_kib: u32, time_cost: u32, lanes: u32) -> Result<()> {
    if !(1..=MPCH_MAX_ARGON2_MEM_KIB).contains(&mem_kib) {
        return Err(FastArcError::CryptoError(format!(
            "Argon2id mem_kib {mem_kib} out of allowed range 1..={MPCH_MAX_ARGON2_MEM_KIB}"
        )));
    }
    if !(1..=MPCH_MAX_ARGON2_TIME_COST).contains(&time_cost) {
        return Err(FastArcError::CryptoError(format!(
            "Argon2id time_cost {time_cost} out of allowed range 1..={MPCH_MAX_ARGON2_TIME_COST}"
        )));
    }
    if !(1..=MPCH_MAX_ARGON2_LANES).contains(&lanes) {
        return Err(FastArcError::CryptoError(format!(
            "Argon2id lanes {lanes} out of allowed range 1..={MPCH_MAX_ARGON2_LANES}"
        )));
    }
    Ok(())
}

/// Derive domain-separated `.mpch` TOC and block keys using Argon2id and BLAKE3.
pub fn derive_mpch_keys(creds: &DecryptCredentials, params: &MpchCryptoParams) -> Result<MpchKeys> {
    if params.keyfile_used && creds.keyfile.is_none() {
        return Err(FastArcError::PasswordRequired("mpch keyfile".to_owned()));
    }

    let password = creds.password.as_deref().filter(|s| !s.is_empty());
    if password.is_none() && creds.keyfile.is_none() {
        return Err(FastArcError::PasswordRequired("mpch archive".to_owned()));
    }

    validate_mpch_argon2_params(params.mem_kib, params.time_cost, params.lanes)?;

    let pw_bytes = password.map(str::as_bytes);
    let pw_len = pw_bytes.map_or(0, <[u8]>::len);
    let has_kf = creds.keyfile.is_some();
    let cap = 15 + 1 + 8 + pw_len + 1 + if has_kf { 32 } else { 0 };
    let mut secret = Zeroizing::new(Vec::with_capacity(cap));
    secret.extend_from_slice(b"MPCH-v1-secret\0");
    match pw_bytes {
        Some(pw) => {
            secret.push(1);
            secret.extend_from_slice(&(pw.len() as u64).to_le_bytes());
            secret.extend_from_slice(pw);
        }
        None => {
            secret.push(0);
        }
    }
    match creds.keyfile.as_deref() {
        Some(kf_path) => {
            let kf_hash = read_keyfile_hash(kf_path)?;
            secret.push(1);
            secret.extend_from_slice(kf_hash.as_slice());
        }
        None => {
            secret.push(0);
        }
    }

    let argon_params = Params::new(params.mem_kib, params.time_cost, params.lanes, Some(32))
        .map_err(|e| FastArcError::CryptoError(format!("invalid Argon2id params: {e}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);

    let mut master = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(secret.as_slice(), &params.salt, &mut *master)
        .map_err(|e| FastArcError::CryptoError(format!("Argon2id derivation failed: {e}")))?;

    let toc_key = Zeroizing::new(blake3::derive_key(MPCH_TOC_KEY_CONTEXT, master.as_slice()));
    let block_key = Zeroizing::new(blake3::derive_key(
        MPCH_BLOCK_KEY_CONTEXT,
        master.as_slice(),
    ));

    Ok(MpchKeys { toc_key, block_key })
}

/// Cached AEAD cipher instance for encrypting or decrypting multiple `.mpch` blocks.
pub enum MpchAead {
    Aes256Gcm(Box<Aes256Gcm>),
    XChaCha20Poly1305(Box<XChaCha20Poly1305>),
}

impl MpchAead {
    /// Initialize a reusable `.mpch` AEAD cipher instance for `key`.
    pub fn new(cipher: CipherId, key: &[u8; 32]) -> Result<Self> {
        match cipher {
            CipherId::Aes256Gcm => {
                let aead = Aes256Gcm::new_from_slice(key).map_err(|e| {
                    FastArcError::CryptoError(format!("AES-256-GCM init failed: {e}"))
                })?;
                Ok(Self::Aes256Gcm(Box::new(aead)))
            }
            CipherId::XChaCha20Poly1305 => {
                let aead = XChaCha20Poly1305::new_from_slice(key).map_err(|e| {
                    FastArcError::CryptoError(format!("XChaCha20-Poly1305 init failed: {e}"))
                })?;
                Ok(Self::XChaCha20Poly1305(Box::new(aead)))
            }
            CipherId::None | CipherId::WinZipAes256 | CipherId::SevenZAes256 => Err(
                FastArcError::CryptoError(format!("unsupported MPCH AEAD cipher: {cipher:?}")),
            ),
        }
    }

    /// Encrypt plaintext with a deterministic domain+index nonce.
    pub fn encrypt(
        &self,
        nonce_prefix: &[u8; 24],
        domain: u8,
        idx: u64,
        aad: &[u8],
        plaintext: &[u8],
    ) -> Result<Vec<u8>> {
        let payload = Payload {
            msg: plaintext,
            aad,
        };
        match self {
            Self::Aes256Gcm(aead) => {
                let nonce_bytes = build_gcm_nonce(nonce_prefix, domain, idx);
                aead.encrypt(GcmNonce::from_slice(&nonce_bytes), payload)
                    .map_err(|e| {
                        FastArcError::CryptoError(format!("AES-256-GCM encrypt failed: {e}"))
                    })
            }
            Self::XChaCha20Poly1305(aead) => {
                let nonce_bytes = build_xchacha_nonce(nonce_prefix, domain, idx);
                aead.encrypt(XNonce::from_slice(&nonce_bytes), payload)
                    .map_err(|e| {
                        FastArcError::CryptoError(format!("XChaCha20-Poly1305 encrypt failed: {e}"))
                    })
            }
        }
    }

    /// Decrypt ciphertext with a deterministic domain+index nonce.
    pub fn decrypt(
        &self,
        nonce_prefix: &[u8; 24],
        domain: u8,
        idx: u64,
        aad: &[u8],
        ciphertext: &[u8],
        context: &str,
    ) -> Result<Vec<u8>> {
        let payload = Payload {
            msg: ciphertext,
            aad,
        };
        match self {
            Self::Aes256Gcm(aead) => {
                let nonce_bytes = build_gcm_nonce(nonce_prefix, domain, idx);
                aead.decrypt(GcmNonce::from_slice(&nonce_bytes), payload)
                    .map_err(|_| FastArcError::InvalidPassword(context.to_owned()))
            }
            Self::XChaCha20Poly1305(aead) => {
                let nonce_bytes = build_xchacha_nonce(nonce_prefix, domain, idx);
                aead.decrypt(XNonce::from_slice(&nonce_bytes), payload)
                    .map_err(|_| FastArcError::InvalidPassword(context.to_owned()))
            }
        }
    }
}

/// Encrypt plaintext with the specified `.mpch` AEAD cipher and deterministic domain+index nonce.
pub fn encrypt_mpch_aead(
    cipher: CipherId,
    key: &[u8; 32],
    nonce_prefix: &[u8; 24],
    domain: u8,
    idx: u64,
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    MpchAead::new(cipher, key)?.encrypt(nonce_prefix, domain, idx, aad, plaintext)
}

/// Decrypt ciphertext with the specified `.mpch` AEAD cipher and deterministic domain+index nonce.
pub fn decrypt_mpch_aead(
    cipher: CipherId,
    key: &[u8; 32],
    nonce_prefix: &[u8; 24],
    domain: u8,
    idx: u64,
    aad: &[u8],
    ciphertext: &[u8],
    context: &str,
) -> Result<Vec<u8>> {
    MpchAead::new(cipher, key)?.decrypt(nonce_prefix, domain, idx, aad, ciphertext, context)
}

/// Encrypt plaintext in WinZip AES-256 AE-2 format:
/// `[16-byte salt][2-byte PVV][AES-256-CTR ciphertext][10-byte HMAC-SHA1-80 tag]`.
pub fn encrypt_winzip_aes256(password: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let salt = random_bytes::<WINZIP_AES256_SALT_LEN>()?;
    let mut dk = Zeroizing::new([0u8; WINZIP_AES256_KEY_LEN * 2 + WINZIP_PVV_LEN]);
    pbkdf2_hmac::<Sha1>(password, &salt, WINZIP_PBKDF2_ROUNDS, &mut *dk);

    let enc_key = &dk[..WINZIP_AES256_KEY_LEN];
    let mac_key = &dk[WINZIP_AES256_KEY_LEN..WINZIP_AES256_KEY_LEN * 2];
    let pvv = &dk[WINZIP_AES256_KEY_LEN * 2..];

    let mut out = Vec::with_capacity(
        WINZIP_AES256_SALT_LEN + WINZIP_PVV_LEN + plaintext.len() + WINZIP_AUTH_TAG_LEN,
    );
    out.extend_from_slice(&salt);
    out.extend_from_slice(pvv);

    let ct_start = out.len();
    out.extend_from_slice(plaintext);
    let nonce = 1u128.to_le_bytes();
    let mut cipher = Ctr128LE::<Aes256>::new_from_slices(enc_key, &nonce)
        .map_err(|e| FastArcError::CryptoError(format!("AES-256-CTR init failed: {e}")))?;
    cipher.apply_keystream(&mut out[ct_start..]);

    let tag = compute_winzip_tag(mac_key, &out[ct_start..])?;
    out.extend_from_slice(&tag);
    Ok(out)
}

/// Decrypt a WinZip AES payload in place (`strength`: `1` = AES-128, `2` = AES-192, `3` = AES-256).
///
/// Verifies the PVV and HMAC-SHA1-80 authentication tag before mutating `payload`,
/// returning the decrypted plaintext subslice without allocating a copy.
pub fn decrypt_winzip_aes_in_place<'a>(
    password: &[u8],
    strength: u8,
    payload: &'a mut [u8],
    context: &str,
) -> Result<&'a [u8]> {
    let (salt_len, key_len) = winzip_aes_params(strength, context)?;
    let min_len = salt_len + WINZIP_PVV_LEN + WINZIP_AUTH_TAG_LEN;
    if payload.len() < min_len {
        return Err(FastArcError::InvalidArchive(format!(
            "truncated WinZip AES payload for '{context}'"
        )));
    }

    let ct_start = salt_len + WINZIP_PVV_LEN;
    let tag_start = payload.len() - WINZIP_AUTH_TAG_LEN;

    let mut dk = Zeroizing::new(vec![0u8; key_len * 2 + WINZIP_PVV_LEN]);
    {
        let salt = &payload[..salt_len];
        let pvv_stored = &payload[salt_len..ct_start];
        let ciphertext = &payload[ct_start..tag_start];
        let tag_stored = &payload[tag_start..];

        pbkdf2_hmac::<Sha1>(password, salt, WINZIP_PBKDF2_ROUNDS, dk.as_mut_slice());

        let mac_key = &dk[key_len..key_len * 2];
        let pvv_calc = &dk[key_len * 2..];

        if !ct_eq(pvv_stored, pvv_calc) {
            return Err(FastArcError::InvalidPassword(context.to_owned()));
        }

        let tag_calc = compute_winzip_tag(mac_key, ciphertext)?;
        if !ct_eq(&tag_calc, tag_stored) {
            return Err(FastArcError::InvalidPassword(context.to_owned()));
        }
    }

    let enc_key = &dk[..key_len];
    let nonce = 1u128.to_le_bytes();
    let plaintext = &mut payload[ct_start..tag_start];
    match strength {
        1 => {
            let mut cipher = Ctr128LE::<Aes128>::new_from_slices(enc_key, &nonce)
                .map_err(|e| FastArcError::CryptoError(format!("AES-128-CTR init failed: {e}")))?;
            cipher.apply_keystream(plaintext);
        }
        2 => {
            let mut cipher = Ctr128LE::<Aes192>::new_from_slices(enc_key, &nonce)
                .map_err(|e| FastArcError::CryptoError(format!("AES-192-CTR init failed: {e}")))?;
            cipher.apply_keystream(plaintext);
        }
        3 => {
            let mut cipher = Ctr128LE::<Aes256>::new_from_slices(enc_key, &nonce)
                .map_err(|e| FastArcError::CryptoError(format!("AES-256-CTR init failed: {e}")))?;
            cipher.apply_keystream(plaintext);
        }
        _ => {
            return Err(FastArcError::CryptoError(format!(
                "unsupported WinZip AES strength {strength} for '{context}'"
            )));
        }
    }

    Ok(&payload[ct_start..tag_start])
}

/// Decrypt a WinZip AES payload (`strength`: `1` = AES-128, `2` = AES-192, `3` = AES-256).
pub fn decrypt_winzip_aes(
    password: &[u8],
    strength: u8,
    payload: &[u8],
    context: &str,
) -> Result<Vec<u8>> {
    let (salt_len, _) = winzip_aes_params(strength, context)?;
    let mut buf = payload.to_vec();
    let plain_len = decrypt_winzip_aes_in_place(password, strength, &mut buf, context)?.len();
    let ct_start = salt_len + WINZIP_PVV_LEN;
    buf.drain(..ct_start);
    buf.truncate(plain_len);
    Ok(buf)
}

fn winzip_aes_params(strength: u8, context: &str) -> Result<(usize, usize)> {
    match strength {
        1 => Ok((8usize, 16usize)),
        2 => Ok((12usize, 24usize)),
        3 => Ok((16usize, 32usize)),
        _ => Err(FastArcError::CryptoError(format!(
            "unsupported WinZip AES strength {strength} for '{context}'"
        ))),
    }
}

fn build_gcm_nonce(nonce_prefix: &[u8; 24], domain: u8, idx: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[..3].copy_from_slice(&nonce_prefix[..3]);
    nonce[3] = domain;
    nonce[4..12].copy_from_slice(&idx.to_le_bytes());
    nonce
}

fn build_xchacha_nonce(nonce_prefix: &[u8; 24], domain: u8, idx: u64) -> [u8; 24] {
    let mut nonce = [0u8; 24];
    nonce[..15].copy_from_slice(&nonce_prefix[..15]);
    nonce[15] = domain;
    nonce[16..24].copy_from_slice(&idx.to_le_bytes());
    nonce
}

fn compute_winzip_tag(mac_key: &[u8], ciphertext: &[u8]) -> Result<[u8; WINZIP_AUTH_TAG_LEN]> {
    let mut mac = <Hmac<Sha1> as Mac>::new_from_slice(mac_key)
        .map_err(|e| FastArcError::CryptoError(format!("HMAC-SHA1 init failed: {e}")))?;
    mac.update(ciphertext);
    let digest = mac.finalize().into_bytes();
    let mut tag = [0u8; WINZIP_AUTH_TAG_LEN];
    tag.copy_from_slice(&digest[..WINZIP_AUTH_TAG_LEN]);
    Ok(tag)
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpch_aead_reuse_roundtrip() -> Result<()> {
        let key = [0x42u8; 32];
        let prefix = [0x11u8; 24];
        for cipher in [CipherId::Aes256Gcm, CipherId::XChaCha20Poly1305] {
            let aead = MpchAead::new(cipher, &key)?;
            for idx in 0..3u64 {
                let msg = format!("block-{idx}");
                let ct = aead.encrypt(&prefix, MPCH_DOMAIN_BLOCK, idx, b"aad", msg.as_bytes())?;
                let pt =
                    aead.decrypt(&prefix, MPCH_DOMAIN_BLOCK, idx, b"aad", &ct, "test block")?;
                assert_eq!(pt, msg.as_bytes());
            }
        }
        Ok(())
    }

    #[test]
    fn winzip_aes_in_place_verifies_before_mutating() -> Result<()> {
        let plain = b"hello winzip in-place decryption";
        let mut buf = encrypt_winzip_aes256(b"secret", plain)?;
        let snapshot = buf.clone();

        // Tamper with trailing auth tag and confirm payload is untouched on error.
        if let Some(last) = buf.last_mut() {
            *last ^= 0xFF;
        }
        let tampered_snapshot = buf.clone();
        assert!(decrypt_winzip_aes_in_place(b"secret", 3, &mut buf, "tampered").is_err());
        assert_eq!(buf, tampered_snapshot);

        // Wrong password leaves payload untouched as well.
        let mut wrong_pw = snapshot.clone();
        assert!(decrypt_winzip_aes_in_place(b"wrong", 3, &mut wrong_pw, "wrong").is_err());
        assert_eq!(wrong_pw, snapshot);

        let mut ok_buf = snapshot;
        let out = decrypt_winzip_aes_in_place(b"secret", 3, &mut ok_buf, "ok")?;
        assert_eq!(out, plain);
        Ok(())
    }
}
