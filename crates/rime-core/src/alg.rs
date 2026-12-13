//! Signature algorithm registry and verification (5.1).
use crate::hash::{H48, h};

pub const ML_DSA_65: u16 = 0x0002;
pub const ML_DSA_87: u16 = 0x0003;
pub const SLH_DSA_128S: u16 = 0x0011;
pub const SLH_DSA_192S: u16 = 0x0012;
pub const SLH_DSA_256S: u16 = 0x0013;

/// Lattice algorithms sunset together if the lattice assumption fails.
pub const LATTICE: &[u16] = &[ML_DSA_65, ML_DSA_87];

/// Signature context (5.5).
pub(crate) const CTX: &[u8] = b"RIME/tx/v1";

#[derive(Debug, Clone, Copy)]
pub struct Alg {
    pub name: &'static str,
    pub pk_len: usize,
    pub sig_len: usize,
    pub vcost: u32,
}

/// Returns `None` for reserved or unassigned algorithms.
pub const fn info(alg: u16) -> Option<Alg> {
    let (name, pk_len, sig_len, vcost) = match alg {
        ML_DSA_65 => ("ML-DSA-65", 1952, 3309, 100),
        ML_DSA_87 => ("ML-DSA-87", 2592, 4627, 160),
        SLH_DSA_128S => ("SLH-DSA-SHAKE-128s", 32, 7856, 1000),
        SLH_DSA_192S => ("SLH-DSA-SHAKE-192s", 48, 16224, 1300),
        SLH_DSA_256S => ("SLH-DSA-SHAKE-256s", 64, 29792, 2000),
        _ => return None,
    };
    Some(Alg { name, pk_len, sig_len, vcost })
}

pub fn pk_hash(alg: u16, pk: &[u8]) -> H48 {
    h("RIME/pk", &[&alg.to_le_bytes(), pk])
}

/// Rejects invalid lengths, keys, signatures, and inactive algorithms.
pub fn verify(alg: u16, pk: &[u8], msg: &H48, sig: &[u8]) -> bool {
    macro_rules! v {
        ($krate:ident :: $m:ident) => {{
            use $krate::traits::{SerDes, Verifier};
            let (Ok(pk), Ok(sig)) = (pk.try_into(), sig.try_into()) else { return false };
            $krate::$m::PublicKey::try_from_bytes(pk).is_ok_and(|k| k.verify(msg, &sig, CTX))
        }};
    }
    match alg {
        ML_DSA_65 => v!(fips204::ml_dsa_65),
        ML_DSA_87 => v!(fips204::ml_dsa_87),
        SLH_DSA_128S => v!(fips205::slh_dsa_shake_128s),
        SLH_DSA_192S => v!(fips205::slh_dsa_shake_192s),
        SLH_DSA_256S => v!(fips205::slh_dsa_shake_256s),
        _ => false,
    }
}
