//! Key derivation (5.4) and default templates (5.2).
use crate::alg::*;
use crate::hash::{H48, shake256};
use crate::policy::{Expr, Policy};
use alloc::{boxed::Box, vec, vec::Vec};
use rand_core::CryptoRngCore;

/// Encodes `purpose' / account' / index' / role'` as 4 little-endian `u32` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Path {
    pub purpose: u32,
    pub account: u32,
    pub index: u32,
    pub role: u32,
}

pub struct Key {
    pub alg: u16,
    pub pk: Vec<u8>,
    sk: Vec<u8>,
}

impl Key {
    /// Derives a key deterministically from the master seed. Returns `None` for inactive algorithms.
    pub fn derive(seed: &[u8; 32], path: Path, alg: u16) -> Option<Key> {
        let mut p = [0; 16];
        for (c, v) in p.chunks_exact_mut(4).zip([path.purpose, path.account, path.index, path.role]) {
            c.copy_from_slice(&v.to_le_bytes());
        }
        let kdf = |out: &mut [u8]| shake256(&[b"RIME/kdf", seed, &p, &alg.to_le_bytes()], out);
        macro_rules! ml {
            ($m:ident) => {{
                use fips204::traits::{KeyGen, SerDes};
                let mut xi = [0; 32];
                kdf(&mut xi);
                let (pk, sk) = fips204::$m::KG::keygen_from_seed(&xi);
                (pk.into_bytes().to_vec(), sk.into_bytes().to_vec())
            }};
        }
        macro_rules! slh {
            ($m:ident, $n:literal) => {{
                use fips205::traits::{KeyGen, SerDes};
                let mut s = [0; 3 * $n];
                kdf(&mut s);
                let part = |i: usize| -> [u8; $n] { core::array::from_fn(|j| s[i * $n + j]) };
                let (pk, sk) = fips205::$m::KG::keygen_from_seed(&part(0), &part(1), &part(2));
                (pk.into_bytes().to_vec(), sk.into_bytes().to_vec())
            }};
        }
        let (pk, sk) = match alg {
            ML_DSA_65 => ml!(ml_dsa_65),
            ML_DSA_87 => ml!(ml_dsa_87),
            SLH_DSA_128S => slh!(slh_dsa_shake_128s, 16),
            SLH_DSA_192S => slh!(slh_dsa_shake_192s, 24),
            SLH_DSA_256S => slh!(slh_dsa_shake_256s, 32),
            _ => return None,
        };
        Some(Key { alg, pk, sk })
    }

    /// Produces a hedged signature. Only `rng` errors can cause failure.
    pub fn sign(&self, rng: &mut impl CryptoRngCore, msg: &H48) -> Result<Vec<u8>, &'static str> {
        macro_rules! s {
            ($krate:ident :: $m:ident $(, $hedged:literal)?) => {{
                use $krate::traits::{SerDes, Signer};
                let sk = self.sk.as_slice().try_into().map_err(|_| "bad key length")?;
                let sk = $krate::$m::PrivateKey::try_from_bytes(sk)?;
                Ok(sk.try_sign_with_rng(rng, msg, CTX $(, $hedged)?)?.to_vec())
            }};
        }
        match self.alg {
            ML_DSA_65 => s!(fips204::ml_dsa_65),
            ML_DSA_87 => s!(fips204::ml_dsa_87),
            SLH_DSA_128S => s!(fips205::slh_dsa_shake_128s, true),
            SLH_DSA_192S => s!(fips205::slh_dsa_shake_192s, true),
            SLH_DSA_256S => s!(fips205::slh_dsa_shake_256s, true),
            _ => Err("inactive algorithm"),
        }
    }

    pub fn expr(&self) -> Expr {
        Expr::Sig(self.alg, pk_hash(self.alg, &self.pk))
    }
}

/// Both templates pair a daily lattice key with a hash-based backup key.
pub struct Account {
    pub ml: Key,
    pub slh: Key,
    pub policy: Policy,
}

impl Account {
    /// Standard uses purpose 0 and Vault uses purpose 1 to keep their keys separate.
    pub fn derive(seed: &[u8; 32], index: u32, vault: bool) -> Account {
        let path = Path { purpose: vault as u32, account: 0, index, role: 0 };
        let key = |alg| Key::derive(seed, path, alg).expect("active algorithm");
        let (ml, slh) = (key(ML_DSA_65), key(SLH_DSA_128S));
        let leaves = if vault {
            vec![Expr::And(Box::new(ml.expr()), Box::new(slh.expr()))]
        } else {
            vec![ml.expr(), slh.expr()]
        };
        let policy = Policy::new(leaves).expect("template is valid");
        Account { ml, slh, policy }
    }
}
