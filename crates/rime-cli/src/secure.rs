//! Encrypted peer connections: an anonymous handshake (like Noise NN) with a hybrid key exchange.
//!
//! The initiator sends `MAGIC || X25519 public key || ML-KEM-768 encapsulation key`; the responder
//! replies `X25519 public key || ML-KEM-768 ciphertext`. Both sides hash the chain id, both messages,
//! the X25519 shared secret and the ML-KEM shared secret into one key per direction, so the session
//! stays confidential unless both X25519 and ML-KEM fail. Peers are not authenticated: this hides
//! traffic from passive observers, including recorded traffic from future quantum computers, but an
//! active man in the middle can still relay it. Blocks and transactions are verified anyway.
//!
//! Records are `length (4 bytes, little-endian) || ChaCha20-Poly1305 ciphertext`, with the length as
//! associated data and a per-direction counter as the nonce. Each record holds one framed message.
use crate::net::{self, MAX_MSG, Msg};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use fips203::ml_kem_768::{self, CT_LEN, EK_LEN};
use fips203::traits::{Decaps, Encaps, KeyGen, SerDes};
use rand_core::OsRng;
use rime_core::hash::{H48, h};
use std::io::{self, Read, Write};
use x25519_dalek::{EphemeralSecret, PublicKey};

const MAGIC: &[u8; 8] = b"RIME-P2P";
const TAG: usize = 16;

fn bad(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

fn nonce(n: u64) -> Nonce {
    let mut b = [0; 12];
    b[4..].copy_from_slice(&n.to_le_bytes());
    b.into()
}

/// Encrypts outgoing messages.
pub struct Sealer {
    aead: ChaCha20Poly1305,
    n: u64,
}

/// Decrypts incoming messages.
pub struct Opener {
    aead: ChaCha20Poly1305,
    n: u64,
}

impl Sealer {
    pub fn write(&mut self, w: &mut impl Write, m: &Msg) -> io::Result<()> {
        let frame = net::frame(m);
        let len = ((frame.len() + TAG) as u32).to_le_bytes();
        let sealed = self.aead.encrypt(&nonce(self.n), Payload { msg: &frame, aad: &len }).map_err(|_| bad("seal failed"))?;
        self.n = self.n.checked_add(1).ok_or_else(|| bad("nonce exhausted"))?;
        w.write_all(&[&len[..], &sealed].concat())
    }
}

impl Opener {
    pub fn read(&mut self, r: &mut impl Read) -> io::Result<Msg> {
        let mut len = [0; 4];
        r.read_exact(&mut len)?;
        let n = u32::from_le_bytes(len) as usize;
        if !(TAG..=MAX_MSG + 8 + TAG).contains(&n) {
            return Err(bad("bad record length"));
        }
        let mut sealed = vec![0; n];
        r.read_exact(&mut sealed)?;
        let frame = self.aead.decrypt(&nonce(self.n), Payload { msg: &sealed, aad: &len }).map_err(|_| bad("bad record"))?;
        self.n = self.n.checked_add(1).ok_or_else(|| bad("nonce exhausted"))?;
        net::read(&mut &frame[..])
    }
}

fn keys(chain_id: &H48, m1: &[u8], m2: &[u8], dh: &[u8], kem: &[u8], initiator: bool) -> (Sealer, Opener) {
    let key = |dir: &str| {
        let k: [u8; 32] = h(dir, &[chain_id, m1, m2, dh, kem])[..32].try_into().expect("48 > 32");
        ChaCha20Poly1305::new(&k.into())
    };
    let (a, b) = (key("RIME/p2p-initiator"), key("RIME/p2p-responder"));
    let (send, recv) = if initiator { (a, b) } else { (b, a) };
    (Sealer { aead: send, n: 0 }, Opener { aead: recv, n: 0 })
}

/// Runs the handshake on a fresh connection. The caller bounds it with socket timeouts.
pub fn handshake(s: &mut (impl Read + Write), chain_id: &H48, initiator: bool) -> io::Result<(Sealer, Opener)> {
    let secret = EphemeralSecret::random_from_rng(OsRng);
    let public = PublicKey::from(&secret);
    let mut m1 = vec![0; MAGIC.len() + 32 + EK_LEN];
    let mut m2 = vec![0; 32 + CT_LEN];
    let (dh, kem) = if initiator {
        let (ek, dk) = ml_kem_768::KG::try_keygen().map_err(|_| bad("keygen failed"))?;
        m1 = [&MAGIC[..], public.as_bytes(), &ek.into_bytes()].concat();
        s.write_all(&m1)?;
        s.read_exact(&mut m2)?;
        let theirs: [u8; 32] = m2[..32].try_into().expect("32 bytes");
        let ct = ml_kem_768::CipherText::try_from_bytes(m2[32..].try_into().expect("CT_LEN")).map_err(|_| bad("bad ciphertext"))?;
        let kem = dk.try_decaps(&ct).map_err(|_| bad("decapsulation failed"))?;
        (secret.diffie_hellman(&theirs.into()), kem)
    } else {
        s.read_exact(&mut m1)?;
        if &m1[..MAGIC.len()] != MAGIC {
            return Err(bad("not a rime peer, or an older version"));
        }
        let theirs: [u8; 32] = m1[MAGIC.len()..MAGIC.len() + 32].try_into().expect("32 bytes");
        let ek_bytes: [u8; EK_LEN] = m1[MAGIC.len() + 32..].try_into().expect("EK_LEN");
        let ek = ml_kem_768::EncapsKey::try_from_bytes(ek_bytes).map_err(|_| bad("bad encapsulation key"))?;
        let (kem, ct) = ek.try_encaps().map_err(|_| bad("encapsulation failed"))?;
        m2 = [&public.as_bytes()[..], &ct.into_bytes()].concat();
        s.write_all(&m2)?;
        (secret.diffie_hellman(&theirs.into()), kem)
    };
    if !dh.was_contributory() {
        return Err(bad("low-order X25519 key"));
    }
    Ok(keys(chain_id, &m1, &m2, dh.as_bytes(), &kem.into_bytes(), initiator))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    fn pair(a_chain: H48, b_chain: H48) -> ((Sealer, Opener, TcpStream), (Sealer, Opener, TcpStream)) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut s = l.accept().unwrap().0;
            let (w, r) = handshake(&mut s, &b_chain, false).unwrap();
            (w, r, s)
        });
        let mut c = TcpStream::connect(addr).unwrap();
        let (w, r) = handshake(&mut c, &a_chain, true).unwrap();
        ((w, r, c), server.join().unwrap())
    }

    #[test]
    fn messages_cross_both_ways() {
        let ((mut cw, mut cr, mut c), (mut sw, mut sr, mut s)) = pair([1; 48], [1; 48]);
        for i in 0..3 {
            cw.write(&mut c, &Msg::GetPuzzle(i)).unwrap();
            assert_eq!(sr.read(&mut s).unwrap(), Msg::GetPuzzle(i));
            sw.write(&mut s, &Msg::Done(format!("{i}"))).unwrap();
            assert_eq!(cr.read(&mut c).unwrap(), Msg::Done(format!("{i}")));
        }
    }

    #[test]
    fn other_chains_and_tampering_fail() {
        let ((mut cw, _, mut c), (_, mut sr, mut s)) = pair([1; 48], [2; 48]);
        cw.write(&mut c, &Msg::GetPuzzle(1)).unwrap();
        assert!(sr.read(&mut s).is_err());
        // Flip one ciphertext bit on the wire.
        let ((mut cw, _, _), (_, mut sr, _)) = pair([3; 48], [3; 48]);
        let mut buf = vec![];
        cw.write(&mut buf, &Msg::GetPuzzle(1)).unwrap();
        buf[6] ^= 1;
        assert!(sr.read(&mut &buf[..]).is_err());
    }
}
