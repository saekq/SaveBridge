//! AES-128-CBC without padding (the sealed key's 32-byte payload is two
//! whole blocks).

use super::aes::Aes128;

pub fn cbc_encrypt(key: &[u8; 16], iv: &[u8; 16], data: &mut [u8]) {
    assert!(data.len() % 16 == 0, "CBC input must be whole 16-byte blocks");
    let aes = Aes128::new(key);
    let mut prev = *iv;
    for chunk in data.chunks_exact_mut(16) {
        let block: &mut [u8; 16] = chunk.try_into().unwrap();
        for i in 0..16 {
            block[i] ^= prev[i];
        }
        aes.encrypt_block(block);
        prev = *block;
    }
}

pub fn cbc_decrypt(key: &[u8; 16], iv: &[u8; 16], data: &mut [u8]) {
    assert!(data.len() % 16 == 0, "CBC input must be whole 16-byte blocks");
    let aes = Aes128::new(key);
    let mut prev = *iv;
    for chunk in data.chunks_exact_mut(16) {
        let block: &mut [u8; 16] = chunk.try_into().unwrap();
        let cipher = *block;
        aes.decrypt_block(block);
        for i in 0..16 {
            block[i] ^= prev[i];
        }
        prev = cipher;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::{hex, unhex};

    // NIST SP 800-38A F.2.1 / F.2.2
    #[test]
    fn sp800_38a() {
        let key: [u8; 16] = unhex("2b7e151628aed2a6abf7158809cf4f3c").unwrap().try_into().unwrap();
        let iv: [u8; 16] = unhex("000102030405060708090a0b0c0d0e0f").unwrap().try_into().unwrap();
        let pt = "6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51\
                  30c81c46a35ce411e5fbc1191a0a52eff69f2445df4f9b17ad2b417be66c3710";
        let ct = "7649abac8119b246cee98e9b12e9197d5086cb9b507219ee95db113a917678b2\
                  73bed6b8e3c1743b7116e69e222295163ff1caa1681fac09120eca307586e1a7";
        let mut buf = unhex(pt).unwrap();
        cbc_encrypt(&key, &iv, &mut buf);
        assert_eq!(hex(&buf), ct);
        cbc_decrypt(&key, &iv, &mut buf);
        assert_eq!(hex(&buf), pt);
    }
}
