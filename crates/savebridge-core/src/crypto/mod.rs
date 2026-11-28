//! Cryptographic primitives, implemented here so the engine has no external
//! dependencies. Every primitive has known-answer tests from its standard.
//!
//! None of these hold or derive any vendor key: keys only ever come from the
//! user (see `keys`).

pub mod aes;
pub mod cbc;
pub mod hmac;
pub mod sha256;
pub mod xts;

pub use self::aes::Aes128;
pub use self::cbc::{cbc_decrypt, cbc_encrypt};
pub use self::hmac::{ct_eq, hmac_sha256, HmacSha256};
pub use self::sha256::{sha256, sha256_file, Sha256};
pub use self::xts::Xts128;

/// Runs every known-answer check at runtime (`savebridge selftest`), so a
/// build on a new machine can prove its primitives before touching a save.
pub fn self_test() -> Vec<(&'static str, bool)> {
    use crate::util::{hex, unhex};
    let mut out = Vec::new();
    out.push((
        "SHA-256 (FIPS 180-4, \"abc\")",
        hex(&sha256(b"abc")) == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    ));
    out.push((
        "HMAC-SHA256 (RFC 4231 case 2)",
        hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?"))
            == "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
    ));
    let aes = {
        let key: [u8; 16] = unhex("000102030405060708090a0b0c0d0e0f").unwrap().try_into().unwrap();
        let a = Aes128::new(&key);
        let mut b: [u8; 16] = unhex("00112233445566778899aabbccddeeff").unwrap().try_into().unwrap();
        a.encrypt_block(&mut b);
        let enc_ok = hex(&b) == "69c4e0d86a7b0430d8cdb78070b4c55a";
        a.decrypt_block(&mut b);
        enc_ok && hex(&b) == "00112233445566778899aabbccddeeff"
    };
    out.push(("AES-128 (FIPS 197 C.1)", aes));
    let xts = {
        let k1: [u8; 16] = [0x11; 16];
        let k2: [u8; 16] = [0x22; 16];
        let x = Xts128::new(&k1, &k2);
        let mut buf = vec![0x44u8; 32];
        x.encrypt_sector(&mut buf, 0x3333333333);
        let ok = hex(&buf) == "c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0";
        x.decrypt_sector(&mut buf, 0x3333333333);
        ok && buf == vec![0x44u8; 32]
    };
    out.push(("XTS-AES-128 (IEEE 1619 vector 2)", xts));
    let cbc = {
        let key: [u8; 16] = unhex("2b7e151628aed2a6abf7158809cf4f3c").unwrap().try_into().unwrap();
        let iv: [u8; 16] = unhex("000102030405060708090a0b0c0d0e0f").unwrap().try_into().unwrap();
        let mut b = unhex("6bc1bee22e409f96e93d7e117393172a").unwrap();
        cbc_encrypt(&key, &iv, &mut b);
        hex(&b) == "7649abac8119b246cee98e9b12e9197d"
    };
    out.push(("AES-128-CBC (SP 800-38A F.2.1)", cbc));
    out
}
