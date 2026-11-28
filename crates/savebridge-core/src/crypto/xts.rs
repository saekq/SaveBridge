//! XTS-AES-128 (IEEE 1619-2007 / NIST SP 800-38E), whole 16-byte blocks.
//!
//! The tweak of a data unit (sector) is its number as a 128-bit little-endian
//! value, encrypted once with the tweak key; each following 16-byte block of
//! the unit uses the previous tweak multiplied by α in GF(2^128). This is the
//! construction PFS uses with 0x1000-byte sectors (see `formats::ps5_pfs`).
//!
//! The spec draft this project started from re-encrypted `sector*16+offset`
//! for every block; that is not XTS and would not decrypt a real image.

use super::aes::Aes128;

pub struct Xts128 {
    data: Aes128,
    tweak: Aes128,
}

impl Xts128 {
    /// `data_key` is Key1 (encrypts the data), `tweak_key` is Key2.
    pub fn new(data_key: &[u8; 16], tweak_key: &[u8; 16]) -> Self {
        Xts128 { data: Aes128::new(data_key), tweak: Aes128::new(tweak_key) }
    }

    fn first_tweak(&self, sector: u128) -> [u8; 16] {
        let mut t = sector.to_le_bytes();
        self.tweak.encrypt_block(&mut t);
        t
    }

    /// Encrypts one data unit in place. `unit.len()` must be a multiple of 16.
    pub fn encrypt_sector(&self, unit: &mut [u8], sector: u128) {
        assert!(unit.len() % 16 == 0, "XTS data unit must be whole 16-byte blocks");
        let mut t = self.first_tweak(sector);
        for chunk in unit.chunks_exact_mut(16) {
            let block: &mut [u8; 16] = chunk.try_into().unwrap();
            xor16(block, &t);
            self.data.encrypt_block(block);
            xor16(block, &t);
            mul_alpha(&mut t);
        }
    }

    /// Decrypts one data unit in place. `unit.len()` must be a multiple of 16.
    pub fn decrypt_sector(&self, unit: &mut [u8], sector: u128) {
        assert!(unit.len() % 16 == 0, "XTS data unit must be whole 16-byte blocks");
        let mut t = self.first_tweak(sector);
        for chunk in unit.chunks_exact_mut(16) {
            let block: &mut [u8; 16] = chunk.try_into().unwrap();
            xor16(block, &t);
            self.data.decrypt_block(block);
            xor16(block, &t);
            mul_alpha(&mut t);
        }
    }

    /// Encrypts `buf` as consecutive units of `unit_size` bytes, the first
    /// being sector `first_sector`.
    pub fn encrypt_units(&self, buf: &mut [u8], unit_size: usize, first_sector: u128) {
        for (i, unit) in buf.chunks_mut(unit_size).enumerate() {
            self.encrypt_sector(unit, first_sector + i as u128);
        }
    }

    pub fn decrypt_units(&self, buf: &mut [u8], unit_size: usize, first_sector: u128) {
        for (i, unit) in buf.chunks_mut(unit_size).enumerate() {
            self.decrypt_sector(unit, first_sector + i as u128);
        }
    }
}

#[inline]
fn xor16(a: &mut [u8; 16], b: &[u8; 16]) {
    for i in 0..16 {
        a[i] ^= b[i];
    }
}

/// Multiplies the tweak by α (x) in GF(2^128) with the little-endian byte
/// convention of IEEE 1619: shift left one bit across bytes 0..15, and fold
/// a carry out of bit 127 back in as 0x87.
#[inline]
fn mul_alpha(t: &mut [u8; 16]) {
    let mut carry = 0u8;
    for b in t.iter_mut() {
        let next = *b >> 7;
        *b = (*b << 1) | carry;
        carry = next;
    }
    if carry != 0 {
        t[0] ^= 0x87;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::{hex, unhex};

    fn k(h: &str) -> [u8; 16] {
        unhex(h).unwrap().try_into().unwrap()
    }

    // IEEE 1619-2007 Annex B, vectors 1-3 (32-byte data units).
    #[test]
    fn ieee1619_vectors() {
        let cases = [
            (
                "00000000000000000000000000000000",
                "00000000000000000000000000000000",
                0u128,
                "0000000000000000000000000000000000000000000000000000000000000000",
                "917cf69ebd68b2ec9b9fe9a3eadda692cd43d2f59598ed858c02c2652fbf922e",
            ),
            (
                "11111111111111111111111111111111",
                "22222222222222222222222222222222",
                0x3333333333u128,
                "4444444444444444444444444444444444444444444444444444444444444444",
                "c454185e6a16936e39334038acef838bfb186fff7480adc4289382ecd6d394f0",
            ),
            (
                "fffefdfcfbfaf9f8f7f6f5f4f3f2f1f0",
                "22222222222222222222222222222222",
                0x3333333333u128,
                "4444444444444444444444444444444444444444444444444444444444444444",
                "af85336b597afc1a900b2eb21ec949d292df4c047e0b21532186a5971a227a89",
            ),
        ];
        for (k1, k2, sector, pt, ct) in cases {
            let x = Xts128::new(&k(k1), &k(k2));
            let mut buf = unhex(pt).unwrap();
            x.encrypt_sector(&mut buf, sector);
            assert_eq!(hex(&buf), ct);
            x.decrypt_sector(&mut buf, sector);
            assert_eq!(hex(&buf), pt);
        }
    }

    // Whole PFS-sized units, checked against OpenSSL's XTS through Python's
    // `cryptography` (key = Key1 || Key2, tweak = sector as 16 LE bytes).
    #[test]
    fn long_units_match_openssl() {
        let k1 = k("27182818284590452353602874713526");
        let k2 = k("31415926535897932384626433832795");
        let x = Xts128::new(&k1, &k2);
        let cases = [
            (0u128, 512usize, "11f6818cff3ee00face920de42fa67a1a8a502cbfbb89c22de3c62c9ab3db0c2"),
            (16, 4096, "e097db8f65f026838d97cad0c53ec08cb5670689209db8521bcecfe77103b913"),
            (0xf_ffff_ffff, 4096, "0cc3920880595dce751aa1d4f77ff9be515e140835d43a4898937f7a82a58500"),
        ];
        for (sector, size, want) in cases {
            let mut buf: Vec<u8> = (0..size).map(|i| (i * 7 + 3) as u8).collect();
            x.encrypt_sector(&mut buf, sector);
            assert_eq!(hex(&crate::crypto::sha256(&buf)), want, "sector {sector}");
        }
    }

    #[test]
    fn sectors_differ_and_round_trip() {
        let x = Xts128::new(&[1; 16], &[2; 16]);
        let plain: Vec<u8> = (0..0x3000).map(|i| (i % 251) as u8).collect();
        let mut a = plain.clone();
        x.encrypt_units(&mut a, 0x1000, 16);
        // the same plaintext in two sectors encrypts differently
        assert_ne!(a[..0x1000], a[0x1000..0x2000]);
        let mut b = a.clone();
        x.decrypt_units(&mut b, 0x1000, 16);
        assert_eq!(b, plain);
        // decrypting with the wrong sector number does not give the plaintext
        let mut c = a[..0x1000].to_vec();
        x.decrypt_sector(&mut c, 17);
        assert_ne!(c, plain[..0x1000]);
    }
}
