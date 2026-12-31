//! The secrets, and the proofs that a phone holds one without sending it.
//!
//! The connection is plain HTTP, which anyone on the same Wi-Fi may be able to read: neither the
//! code of the QR nor a phone's secret is ever sent as it is. The phone answers a `nonce`, new for
//! each connection, with HMAC-SHA-256; what was read on the network proves nothing the next time.
//!
//! - Pairing: the phone sends `HMAC(code, "pair" + nonce)`. It receives its secret hidden under
//!   `HMAC(code, "secret" + nonce)`: only who saw the QR can read it.
//! - Coming back: the server keeps `hash = SHA-256(secret)`. The phone sends
//!   `secret XOR HMAC(hash, "hello" + nonce)`; the server uncovers the secret, and hashes it. It is
//!   how SCRAM (RFC 5802) goes about it: the file of hashes is not enough to come in (with it and
//!   a connection that was listened to, the secret can be found).
//! - A code for the home screen, asked for by a phone that is in, comes hidden under
//!   `HMAC(hash, "home" + nonce)`, with a nonce of its own.
//! - An icon of the home screen that came without a code has nothing in common with us yet: both
//!   sides make a key for the occasion (X25519), and what they have in common is
//!   `HMAC(X25519(ours, theirs), "join" + SHA-256(theirs + ours))`. The number that the person
//!   compares comes from it, and the code for the icon goes hidden under it. Who only listens
//!   learns neither, however long they try afterwards.
//! - A guest of a party joins as a phone pairs, and comes back as a phone does, with the code of
//!   the party and other words: `"party"`, `"party secret"` and `"party hello"`. The QR code of the
//!   party, on an owner's phone, comes hidden under blocks of `HMAC(hash, "party code n" + nonce)`.
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use std::io;
use subtle::ConstantTimeEq;
use x25519_dalek::{x25519, X25519_BASEPOINT_BYTES};

/// A nonce, a secret, a hash or a proof.
pub type Bytes32 = [u8; 32];

pub fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes)
}

/// Digits and letters that cannot be taken for one another (Crockford's base 32): a code can be
/// typed by who cannot scan it.
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// 26 characters of 5 bits: 130 bits of chance.
pub fn random_code() -> io::Result<String> {
    let letter = |byte: u8| char::from(ALPHABET[usize::from(byte % 32)]);
    Ok(random::<26>()?.into_iter().map(letter).collect())
}

pub fn hash(secret: &Bytes32) -> Bytes32 {
    Sha256::digest(secret).into()
}

pub fn sign(key: &[u8], purpose: &str, nonce: &Bytes32) -> Bytes32 {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes keys of any length");
    mac.update(purpose.as_bytes());
    mac.update(nonce);
    mac.finalize().into_bytes().into()
}

/// In a time that says nothing of where they differ.
pub fn same(a: &Bytes32, b: &Bytes32) -> bool {
    a.ct_eq(b).into()
}

pub fn xor(mut a: Bytes32, b: Bytes32) -> Bytes32 {
    a.iter_mut().zip(b).for_each(|(a, b)| *a ^= b);
    a
}

/// What we have in common with who holds the other half of `theirs`, and the half that they need.
/// None for a key made so that the result is known in advance.
pub fn agree(theirs: &Bytes32) -> io::Result<Option<(Bytes32, Bytes32)>> {
    let secret = random()?;
    let ours = x25519(secret, X25519_BASEPOINT_BYTES);
    let common = x25519(secret, *theirs);
    let both = Sha256::new().chain_update(theirs).chain_update(ours);
    let key = sign(&common, "join", &both.finalize().into());
    Ok((!same(&common, &[0; 32])).then_some((key, ours)))
}

/// Four digits, to be compared by a person.
pub fn number(key: &Bytes32) -> String {
    let [a, b, c, d, ..] = sign(key, "number", &[0; 32]);
    format!("{:04}", u32::from_be_bytes([a, b, c, d]) % 10_000)
}

/// `code`, for the phone whose secret has the hash `key` and nobody else, in hexadecimal.
pub fn hide(code: &str, key: &Bytes32, nonce: &Bytes32) -> String {
    let mask = sign(key, "home", nonce);
    let hidden: Vec<_> = code.bytes().zip(mask).map(|(a, b)| a ^ b).collect();
    // A longer code would lose its end; never the case of `random_code`.
    debug_assert_eq!(hidden.len(), code.len());
    hex(&hidden)
}

/// `bytes`, of any length, for the phone whose secret has the hash `key` and nobody else, in
/// hexadecimal. `nonce` must be new each time.
pub fn hide_bytes(bytes: &[u8], key: &Bytes32, nonce: &Bytes32) -> String {
    let masks = (0..).flat_map(|n: usize| sign(key, &format!("party code {n}"), nonce));
    let hidden: Vec<_> = bytes.iter().zip(masks).map(|(a, b)| a ^ b).collect();
    hex(&hidden)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Bytes32> {
    let mut bytes = [0; 32];
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4231, test case 2, cut where the nonce would start.
    #[test]
    fn signatures_are_hmac_sha_256() {
        let mut nonce = [0; 32];
        nonce.copy_from_slice(b"at do ya want for nothing? 45678");
        let mut whole = Hmac::<Sha256>::new_from_slice(b"Jefe").unwrap();
        whole.update(b"what do ya want for nothing? 45678");
        let whole: Bytes32 = whole.finalize().into_bytes().into();
        assert_eq!(sign(b"Jefe", "wh", &nonce), whole);
        assert_eq!(
            hex(&Sha256::digest(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn hexadecimal_goes_both_ways() {
        let bytes = random::<32>().unwrap();
        assert_eq!(unhex(&hex(&bytes)), Some(bytes));
        for wrong in ["", "00", &"g".repeat(64), &"é".repeat(32), &"0".repeat(66)] {
            assert_eq!(unhex(wrong), None);
        }
    }

    #[test]
    fn two_sides_agree_and_a_rigged_key_is_refused() {
        let secret = random().unwrap();
        let theirs = x25519(secret, X25519_BASEPOINT_BYTES);
        let (key, ours) = agree(&theirs).unwrap().unwrap();
        let both = Sha256::new().chain_update(theirs).chain_update(ours);
        let common = x25519(secret, ours);
        assert_eq!(sign(&common, "join", &both.finalize().into()), key);
        assert_eq!(number(&key).len(), 4);
        assert!(agree(&[0; 32]).unwrap().is_none());
        let mut one = [0; 32];
        one[0] = 1;
        assert!(agree(&one).unwrap().is_none());
    }

    #[test]
    fn codes_are_long_and_never_the_same() {
        let (a, b) = (random_code().unwrap(), random_code().unwrap());
        assert_ne!(a, b);
        assert_eq!(a.len(), 26);
        assert!(a.bytes().all(|c| ALPHABET.contains(&c)));
    }
}
