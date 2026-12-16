//! Wallet files and recovery phrases.
//!
//! A wallet file holds a 32-byte master seed, either as 64 hex digits or encrypted as
//! `rime-wallet-1 <salt> <nonce> <ciphertext>` in hex: Argon2id (64 MiB, 3 passes) derives the key
//! and XChaCha20-Poly1305 seals the seed. `RIME_PASSPHRASE` supplies the passphrase to scripts and services,
//! and `RIME_NEW_PASSPHRASE` the replacement when changing it.
//!
//! A recovery phrase spells the seed in 24 words from the BIP-39 English list (`words.txt`): 256 seed
//! bits followed by an 8-bit SHA3 checksum. The checksum differs from BIP-39 on purpose, so other
//! wallets reject a Rime phrase instead of deriving unrelated keys from it.
use crate::Res;
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand_core::{OsRng, RngCore};
use rime_core::hash::h;
use std::io::{IsTerminal, Write};
use std::{env, fs};

pub type Seed = [u8; 32];

const MAGIC: &str = "rime-wallet-1";
const WORDS: &str = include_str!("words.txt");
const PHRASE_WORDS: usize = 24;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

fn cipher(pass: &str, salt: &[u8]) -> Res<XChaCha20Poly1305> {
    let params = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|e| e.to_string())?;
    let mut key = [0; 32];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(pass.as_bytes(), salt, &mut key)
        .map_err(|e| e.to_string())?;
    Ok(XChaCha20Poly1305::new(&key.into()))
}

/// Encodes a seed as wallet file text, encrypted unless the passphrase is absent or empty.
pub fn encode(seed: &Seed, pass: Option<&str>) -> Res<String> {
    let Some(pass) = pass.filter(|p| !p.is_empty()) else { return Ok(hex(seed)) };
    let (mut salt, mut nonce) = ([0; 16], [0; 24]);
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce);
    let sealed = cipher(pass, &salt)?
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: seed, aad: MAGIC.as_bytes() })
        .map_err(|_| "encryption failed")?;
    Ok(format!("{MAGIC} {} {} {}", hex(&salt), hex(&nonce), hex(&sealed)))
}

/// Returns whether `text` is an encrypted wallet file.
pub fn is_encrypted(text: &str) -> bool {
    text.split_whitespace().next() == Some(MAGIC)
}

/// Decodes wallet file text, calling `pass` only if the seed is encrypted.
pub fn decode(text: &str, pass: impl FnOnce() -> Res<String>) -> Res<Seed> {
    let invalid = || -> Box<dyn std::error::Error> { "invalid wallet file".into() };
    match text.split_whitespace().collect::<Vec<_>>()[..] {
        [s] => unhex(s).and_then(|v| v.try_into().ok()).ok_or_else(invalid),
        [MAGIC, salt, nonce, sealed] => {
            let (salt, nonce, sealed) = (unhex(salt).ok_or_else(invalid)?, unhex(nonce).ok_or_else(invalid)?, unhex(sealed).ok_or_else(invalid)?);
            if nonce.len() != 24 {
                return Err(invalid());
            }
            let seed = cipher(&pass()?, &salt)?
                .decrypt(XNonce::from_slice(&nonce), Payload { msg: &sealed, aad: MAGIC.as_bytes() })
                .map_err(|_| "wrong passphrase")?;
            seed.try_into().map_err(|_| invalid())
        }
        _ => Err(invalid()),
    }
}

/// Returns the passphrase of an encrypted wallet from `RIME_PASSPHRASE` or the terminal.
pub fn passphrase(file: &str) -> Res<String> {
    if let Ok(p) = env::var("RIME_PASSPHRASE") {
        return Ok(p);
    }
    if !std::io::stdin().is_terminal() {
        return Err(format!("encrypted; set RIME_PASSPHRASE to read {file} without a terminal").into());
    }
    Ok(rpassword::prompt_password(format!("passphrase for {file}: "))?)
}

/// Asks for a new passphrase twice; empty means none.
/// Without a terminal, `RIME_NEW_PASSPHRASE` or else `RIME_PASSPHRASE` sets it; the wallet stays unencrypted otherwise.
pub fn new_passphrase() -> Res<Option<String>> {
    if let Ok(p) = env::var("RIME_NEW_PASSPHRASE").or_else(|_| env::var("RIME_PASSPHRASE")) {
        return Ok(Some(p).filter(|p| !p.is_empty()));
    }
    if !std::io::stdin().is_terminal() {
        return Ok(None);
    }
    let p = rpassword::prompt_password("new passphrase (empty for none): ")?;
    if p.is_empty() {
        return Ok(None);
    }
    if rpassword::prompt_password("repeat the passphrase: ")? != p {
        return Err("the passphrases differ".into());
    }
    Ok(Some(p))
}

/// Writes a wallet file that only its owner can read. With `replace`, swaps it in atomically.
pub fn write(file: &str, text: &str, replace: bool) -> Res {
    let path = if replace { format!("{file}.tmp") } else { file.to_string() };
    if replace {
        let _ = fs::remove_file(&path);
    }
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&path).map_err(|e| format!("failed to create {path}: {e}"))?;
    writeln!(f, "{text}")?;
    f.sync_all()?;
    if replace {
        fs::rename(&path, file)?;
    }
    Ok(())
}

fn checksum(seed: &Seed) -> u8 {
    h("RIME/phrase", &[seed])[0]
}

/// Spells a seed as 24 words.
pub fn phrase(seed: &Seed) -> String {
    let words: Vec<&str> = WORDS.lines().collect();
    let bits = [&seed[..], &[checksum(seed)]].concat();
    let bit = |k: usize| (bits[k / 8] >> (7 - k % 8)) as usize & 1;
    (0..PHRASE_WORDS).map(|i| words[(0..11).fold(0, |v, b| v << 1 | bit(i * 11 + b))]).collect::<Vec<_>>().join(" ")
}

/// Reads a seed back from its 24 words, in any letter case.
pub fn from_phrase(s: &str) -> Res<Seed> {
    let words: Vec<&str> = WORDS.lines().collect();
    let given: Vec<String> = s.split_whitespace().map(str::to_lowercase).collect();
    if given.len() != PHRASE_WORDS {
        return Err(format!("a recovery phrase has {PHRASE_WORDS} words, not {}", given.len()).into());
    }
    let mut bits = [0u8; 33];
    for (i, g) in given.iter().enumerate() {
        let v = words.binary_search(&g.as_str()).map_err(|_| format!("not a recovery phrase word: {g}"))?;
        for b in 0..11 {
            let k = i * 11 + b;
            bits[k / 8] |= ((v >> (10 - b)) as u8 & 1) << (7 - k % 8);
        }
    }
    let seed: Seed = bits[..32].try_into().expect("33 > 32");
    if checksum(&seed) != bits[32] {
        return Err("the recovery phrase checksum does not match; check the words and their order".into());
    }
    Ok(seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_list_is_sorted_and_complete() {
        let words: Vec<&str> = WORDS.lines().collect();
        assert_eq!(words.len(), 2048);
        assert!(words.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn phrases_round_trip_and_catch_typos() {
        let seed: Seed = std::array::from_fn(|i| i as u8 * 37);
        let p = phrase(&seed);
        assert_eq!(from_phrase(&p.to_uppercase()).unwrap(), seed);
        let mut w: Vec<&str> = p.split(' ').collect();
        w.swap(0, 1);
        assert!(w[0] == w[1] || from_phrase(&w.join(" ")).is_err());
        assert!(from_phrase(&p.replacen(' ', "  ", 3)).is_ok());
        assert!(from_phrase("abandon abandon").is_err());
    }

    #[test]
    fn encrypted_files_need_the_passphrase() {
        let seed = [9; 32];
        assert_eq!(decode(&encode(&seed, None).unwrap(), || unreachable!()).unwrap(), seed);
        let text = encode(&seed, Some("correct horse")).unwrap();
        assert!(text.starts_with(MAGIC) && !text.contains(&hex(&seed)));
        assert_eq!(decode(&text, || Ok("correct horse".into())).unwrap(), seed);
        assert!(decode(&text, || Ok("wrong".into())).is_err());
        assert!(decode("zz", || unreachable!()).is_err());
    }
}
