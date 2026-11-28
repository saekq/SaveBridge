//! PFS, the file system inside a PlayStation save image (`sdimg_<dir>`).
//!
//! Layout as the open PS4 tools read it (`orbis-pfs`, LibOrbisPkg, shadPS4):
//! block 0 holds the header (plaintext even in an encrypted image), the
//! inode table starts at block 1, and blocks are `block_size` bytes (32 KiB
//! for saves, 64 KiB for game images; always read from the header). An
//! encrypted image is AES-128-XTS in 0x1000-byte sectors from sector
//! `block_size / 0x1000` on, the tweak being the absolute sector number; the
//! XTS keys are HMAC-SHA256(EKPFS, `01 00 00 00` ‖ seed): tweak key the first
//! 16 bytes, data key the last 16.
//!
//! ```text
//! header 0x00 u64 version (1)   0x08 u64 format 20130315 (bytes 0B 2A 33 01, not 0x20130315)
//!        0x10 u64 id  0x18 u8 fmode, clean, ronly, rsv  0x1C u16 mode (1 signed, 2 64-bit,
//!        4 encrypted, 8 always set)  0x1E u16  0x20 u32 block size  0x24 u32 nbackup
//!        0x28 u64 nblock  0x30 u64 ndinode  0x38 u64 ndblock  0x40 u64 ndinodeblock
//!        0x48 u64 superroot inode   0x370 [16] key seed
//! inode  100-byte header (u16 mode, u16 nlink, u32 flags, u64 size, u64 compressed size,
//!        4×u64 times, 4×u32 ns, u32 uid, u32 gid, 16 spare, u32 blocks), then 12 direct
//!        and 5 indirect u32 block numbers (168 bytes); signed images put a 32-byte
//!        signature before each (712 bytes). db[1] = 0xFFFFFFFF marks contiguous blocks.
//! dirent u32 inode, u32 type (2 file, 3 dir, 4 ".", 5 ".."), u32 name length,
//!        u32 entry size, name; entry size 0 ends a block
//! ```
//!
//! The super-root holds `flat_path_table` and `uroot`, the save's root.
//! Whether PS5 save images differ from this is not known publicly; a
//! version other than 1 is read with a warning. Reading needs the image's
//! key; SaveBridge never has one of its own.

use std::io::{Read, Seek, SeekFrom};

use crate::crypto::{hmac_sha256, Xts128};
use crate::error::{sb, Code, Result, SbError};
use crate::json::Value;
use crate::util::{hex, le_u16, le_u32, le_u64};

pub const FORMAT: u64 = 20_130_315;
pub const XTS_SECTOR: usize = 0x1000;
pub const MODE_SIGNED: u16 = 0x1;
pub const MODE_64BIT: u16 = 0x2;
pub const MODE_ENCRYPTED: u16 = 0x4;
pub const MODE_ALWAYS: u16 = 0x8;
pub const SEED_OFFSET: usize = 0x370;
pub const HEADER_SIZE: usize = 0x380;
const INODE_HEADER: usize = 100;
const S_IFMT: u16 = 0xF000;
const S_IFDIR: u16 = 0x4000;
const S_IFREG: u16 = 0x8000;
const DT_FILE: u32 = 2;
const DT_DIR: u32 = 3;
const DT_SELF: u32 = 4;
const DT_PARENT: u32 = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub version: u64,
    pub format: u64,
    pub id: u64,
    pub flags: [u8; 4],
    pub mode: u16,
    pub unk: u16,
    pub block_size: u32,
    pub nbackup: u32,
    pub nblock: u64,
    pub ndinode: u64,
    pub ndblock: u64,
    pub ndinodeblock: u64,
    pub superroot_ino: u64,
    pub seed: [u8; 16],
}

impl Header {
    pub fn parse(b: &[u8]) -> Result<Header> {
        if b.len() < HEADER_SIZE {
            return Err(sb(Code::PFS_HEADER_INVALID, "file is shorter than a PFS header"));
        }
        let h = Header {
            version: le_u64(b, 0).unwrap(),
            format: le_u64(b, 8).unwrap(),
            id: le_u64(b, 0x10).unwrap(),
            flags: b[0x18..0x1C].try_into().unwrap(),
            mode: le_u16(b, 0x1C).unwrap(),
            unk: le_u16(b, 0x1E).unwrap(),
            block_size: le_u32(b, 0x20).unwrap(),
            nbackup: le_u32(b, 0x24).unwrap(),
            nblock: le_u64(b, 0x28).unwrap(),
            ndinode: le_u64(b, 0x30).unwrap(),
            ndblock: le_u64(b, 0x38).unwrap(),
            ndinodeblock: le_u64(b, 0x40).unwrap(),
            superroot_ino: le_u64(b, 0x48).unwrap(),
            seed: b[SEED_OFFSET..SEED_OFFSET + 16].try_into().unwrap(),
        };
        if h.format != FORMAT {
            return Err(sb(Code::PFS_HEADER_INVALID, format!("format number {} is not {FORMAT}", h.format)));
        }
        if !(1..=2).contains(&h.version) {
            return Err(sb(Code::PFS_HEADER_INVALID, format!("PFS version {} is not supported", h.version)));
        }
        let bs = h.block_size;
        if !bs.is_power_of_two() || !(0x1000..=(32 << 20)).contains(&bs) {
            return Err(sb(Code::PFS_BLOCKSZ_INVALID, format!("block size {bs:#x}")));
        }
        if h.ndinodeblock > u32::MAX as u64 || h.ndinode > 1 << 24 {
            return Err(sb(Code::PFS_HEADER_INVALID, "inode counts are out of range"));
        }
        Ok(h)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = vec![0u8; HEADER_SIZE];
        b[0..8].copy_from_slice(&self.version.to_le_bytes());
        b[8..16].copy_from_slice(&self.format.to_le_bytes());
        b[0x10..0x18].copy_from_slice(&self.id.to_le_bytes());
        b[0x18..0x1C].copy_from_slice(&self.flags);
        b[0x1C..0x1E].copy_from_slice(&self.mode.to_le_bytes());
        b[0x1E..0x20].copy_from_slice(&self.unk.to_le_bytes());
        b[0x20..0x24].copy_from_slice(&self.block_size.to_le_bytes());
        b[0x24..0x28].copy_from_slice(&self.nbackup.to_le_bytes());
        b[0x28..0x30].copy_from_slice(&self.nblock.to_le_bytes());
        b[0x30..0x38].copy_from_slice(&self.ndinode.to_le_bytes());
        b[0x38..0x40].copy_from_slice(&self.ndblock.to_le_bytes());
        b[0x40..0x48].copy_from_slice(&self.ndinodeblock.to_le_bytes());
        b[0x48..0x50].copy_from_slice(&self.superroot_ino.to_le_bytes());
        b[SEED_OFFSET..SEED_OFFSET + 16].copy_from_slice(&self.seed);
        b
    }

    pub fn is_signed(&self) -> bool {
        self.mode & MODE_SIGNED != 0
    }
    pub fn is_64bit(&self) -> bool {
        self.mode & MODE_64BIT != 0
    }
    pub fn is_encrypted(&self) -> bool {
        self.mode & MODE_ENCRYPTED != 0
    }

    pub fn to_json(&self) -> Value {
        Value::obj()
            .with("version", self.version)
            .with("block_size", self.block_size)
            .with("mode", format!("{:#06x}", self.mode))
            .with("signed", self.is_signed())
            .with("encrypted", self.is_encrypted())
            .with("bits64", self.is_64bit())
            .with("nblock", self.nblock)
            .with("ndinode", self.ndinode)
            .with("ndinodeblock", self.ndinodeblock)
            .with("superroot_ino", self.superroot_ino)
            .with("seed", hex(&self.seed))
    }
}

/// (data key, tweak key) from an EKPFS / decrypted sealed key and the seed.
pub fn keys_from_ekpfs(ekpfs: &[u8], seed: &[u8; 16]) -> ([u8; 16], [u8; 16]) {
    let mut msg = [0u8; 20];
    msg[..4].copy_from_slice(&1u32.to_le_bytes());
    msg[4..].copy_from_slice(seed);
    let s = hmac_sha256(ekpfs, &msg);
    let tweak: [u8; 16] = s[..16].try_into().unwrap();
    let data: [u8; 16] = s[16..].try_into().unwrap();
    (data, tweak)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inode {
    pub mode: u16,
    pub nlink: u16,
    pub flags: u32,
    pub size: u64,
    pub size_compressed: u64,
    pub mtime: u64,
    pub blocks: u32,
    pub db: [u32; 12],
    pub ib: [u32; 5],
}

impl Inode {
    pub fn is_dir(&self) -> bool {
        self.mode & S_IFMT == S_IFDIR
    }
    pub fn is_file(&self) -> bool {
        self.mode & S_IFMT == S_IFREG
    }
    pub fn is_compressed(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn size_on_disk(signed: bool) -> usize {
        if signed {
            INODE_HEADER + 17 * 36
        } else {
            INODE_HEADER + 17 * 4
        }
    }

    fn parse(b: &[u8], signed: bool) -> Option<Inode> {
        if b.len() < Inode::size_on_disk(signed) {
            return None;
        }
        let mut i = Inode {
            mode: le_u16(b, 0)?,
            nlink: le_u16(b, 2)?,
            flags: le_u32(b, 4)?,
            size: le_u64(b, 8)?,
            size_compressed: le_u64(b, 0x10)?,
            mtime: le_u64(b, 0x20)?,
            blocks: le_u32(b, 0x60)?,
            ..Default::default()
        };
        let (step, skip) = if signed { (36, 32) } else { (4, 0) };
        for k in 0..12 {
            i.db[k] = le_u32(b, INODE_HEADER + k * step + skip)?;
        }
        for k in 0..5 {
            i.ib[k] = le_u32(b, INODE_HEADER + (12 + k) * step + skip)?;
        }
        Some(i)
    }

    fn write(&self, out: &mut [u8], signed: bool) {
        out[0..2].copy_from_slice(&self.mode.to_le_bytes());
        out[2..4].copy_from_slice(&self.nlink.to_le_bytes());
        out[4..8].copy_from_slice(&self.flags.to_le_bytes());
        out[8..16].copy_from_slice(&self.size.to_le_bytes());
        out[0x10..0x18].copy_from_slice(&self.size_compressed.to_le_bytes());
        for t in [0x18, 0x20, 0x28, 0x30] {
            out[t..t + 8].copy_from_slice(&self.mtime.to_le_bytes());
        }
        out[0x60..0x64].copy_from_slice(&self.blocks.to_le_bytes());
        let (step, skip) = if signed { (36, 32) } else { (4, 0) };
        for k in 0..12 {
            let at = INODE_HEADER + k * step + skip;
            out[at..at + 4].copy_from_slice(&self.db[k].to_le_bytes());
        }
        for k in 0..5 {
            let at = INODE_HEADER + (12 + k) * step + skip;
            out[at..at + 4].copy_from_slice(&self.ib[k].to_le_bytes());
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dirent {
    pub ino: u32,
    pub kind: u32,
    pub name: String,
}

/// An open image; blocks are read and decrypted on demand.
pub struct Image<R: Read + Seek> {
    src: R,
    len: u64,
    pub header: Header,
    xts: Option<Xts128>,
    pub inodes: Vec<Inode>,
}

/// One file of the image's content (path relative to `uroot`, `/`-separated).
#[derive(Clone, Debug)]
pub struct PfsFile {
    pub path: String,
    pub size: u64,
    pub mtime: u64,
    pub ino: u32,
}

impl<R: Read + Seek> Image<R> {
    /// Opens an image; `keys` = (data key, tweak key) for an encrypted one.
    pub fn open(mut src: R, keys: Option<([u8; 16], [u8; 16])>) -> Result<Image<R>> {
        let len = src.seek(SeekFrom::End(0))?;
        src.seek(SeekFrom::Start(0))?;
        let mut hb = vec![0u8; HEADER_SIZE];
        src.read_exact(&mut hb).map_err(|_| sb(Code::PFS_HEADER_INVALID, "file is shorter than a PFS header"))?;
        let header = Header::parse(&hb)?;
        if header.is_64bit() {
            return Err(sb(Code::PFS_UNSUPPORTED, "64-bit inode images are not supported yet"));
        }
        let xts = if header.is_encrypted() {
            let (d, t) = keys.ok_or_else(|| SbError::code(Code::MISSING_CRYPTO_VAULT))?;
            Some(Xts128::new(&d, &t))
        } else {
            None
        };
        let mut img = Image { src, len, header, xts, inodes: Vec::new() };
        img.load_inodes()?;
        img.validate()?;
        Ok(img)
    }

    fn fail(&self, msg: &str) -> SbError {
        if self.header.is_encrypted() {
            sb(Code::PFS_DECRYPT_FAILED, msg.to_string())
        } else {
            sb(Code::PFS_HEADER_INVALID, msg.to_string())
        }
    }

    /// Reads `len` bytes at `offset`, decrypting the sectors past the header block.
    pub fn read_at(&mut self, offset: u64, len: usize) -> Result<Vec<u8>> {
        if offset.checked_add(len as u64).map_or(true, |e| e > self.len) {
            return Err(self.fail("a block lies past the end of the image"));
        }
        let first = offset / XTS_SECTOR as u64;
        let last = (offset + len as u64).div_ceil(XTS_SECTOR as u64);
        let mut buf = vec![0u8; ((last - first) as usize) * XTS_SECTOR];
        self.src.seek(SeekFrom::Start(first * XTS_SECTOR as u64))?;
        let avail = (self.len - first * XTS_SECTOR as u64).min(buf.len() as u64) as usize;
        self.src.read_exact(&mut buf[..avail])?;
        if let Some(x) = &self.xts {
            let enc_start = (self.header.block_size as u64) / XTS_SECTOR as u64;
            for (i, sector) in buf.chunks_mut(XTS_SECTOR).enumerate() {
                let n = first + i as u64;
                if n >= enc_start {
                    x.decrypt_sector(sector, n as u128);
                }
            }
        }
        let start = (offset - first * XTS_SECTOR as u64) as usize;
        Ok(buf[start..start + len].to_vec())
    }

    pub fn read_block(&mut self, n: u32) -> Result<Vec<u8>> {
        let bs = self.header.block_size as u64;
        self.read_at(n as u64 * bs, bs as usize)
    }

    fn load_inodes(&mut self) -> Result<()> {
        let signed = self.header.is_signed();
        let size = Inode::size_on_disk(signed);
        let per_block = self.header.block_size as usize / size;
        let want = self.header.ndinode as usize;
        // The table has to fit in the image: checked before anything is
        // sized from the header's counts.
        let table_bytes = (self.header.ndinodeblock as u128) * self.header.block_size as u128;
        if want > 0 && (per_block == 0 || table_bytes + self.header.block_size as u128 > self.len as u128 || want as u128 > self.header.ndinodeblock as u128 * per_block as u128) {
            return Err(self.fail("the inode table is bigger than the image"));
        }
        let mut out = Vec::with_capacity(want.min(self.len as usize / size.max(1)));
        for b in 0..self.header.ndinodeblock {
            if out.len() >= want {
                break;
            }
            let block = self.read_block((1 + b) as u32)?;
            for k in 0..per_block {
                if out.len() >= want {
                    break;
                }
                let ino = Inode::parse(&block[k * size..(k + 1) * size], signed).ok_or_else(|| self.fail("inode table is short"))?;
                out.push(ino);
            }
        }
        if out.len() < want {
            return Err(self.fail("inode table holds fewer inodes than the header says"));
        }
        self.inodes = out;
        Ok(())
    }

    fn validate(&mut self) -> Result<()> {
        let sr = self.header.superroot_ino as usize;
        let ok = self.inodes.get(sr).map(Inode::is_dir).unwrap_or(false);
        if !ok {
            return Err(self.fail(if self.header.is_encrypted() {
                "the super-root is not a directory: the key does not fit this image"
            } else {
                "the super-root is not a directory"
            }));
        }
        let entries = self.read_dir(sr as u32)?;
        if entries.is_empty() {
            return Err(self.fail("the super-root directory is empty or unreadable"));
        }
        Ok(())
    }

    fn indirect(&mut self, block: u32) -> Result<Vec<u32>> {
        let data = self.read_block(block)?;
        let (step, skip) = if self.header.is_signed() { (36, 32) } else { (4, 0) };
        Ok(data.chunks_exact(step).map(|c| u32::from_le_bytes(c[skip..skip + 4].try_into().unwrap())).collect())
    }

    /// The data blocks of an inode, in order.
    pub fn block_map(&mut self, ino: &Inode) -> Result<Vec<u32>> {
        let n = ino.blocks as usize;
        if n == 0 {
            return Ok(Vec::new());
        }
        let in_image = self.len / self.header.block_size as u64;
        if n as u64 > self.header.nblock.saturating_add(1) || n as u64 > in_image {
            return Err(self.fail("an inode claims more blocks than the image has"));
        }
        if n == 1 || ino.db[1] == 0xFFFF_FFFF {
            if ino.db[0] as u64 + n as u64 > in_image {
                return Err(self.fail("a file's blocks lie past the end of the image"));
            }
            return Ok((0..n as u32).map(|k| ino.db[0] + k).collect());
        }
        let mut out: Vec<u32> = ino.db.iter().take(n.min(12)).copied().collect();
        if out.len() < n {
            for b in self.indirect(ino.ib[0])? {
                if out.len() == n {
                    break;
                }
                out.push(b);
            }
        }
        if out.len() < n {
            for l1 in self.indirect(ino.ib[1])? {
                if out.len() == n {
                    break;
                }
                for b in self.indirect(l1)? {
                    if out.len() == n {
                        break;
                    }
                    out.push(b);
                }
            }
        }
        if out.len() < n {
            return Err(sb(Code::PFS_UNSUPPORTED, "files beyond double-indirect blocks are not supported"));
        }
        Ok(out)
    }

    pub fn read_file(&mut self, ino_num: u32) -> Result<Vec<u8>> {
        let ino = self.inodes.get(ino_num as usize).cloned().ok_or_else(|| self.fail("bad inode number"))?;
        if ino.is_compressed() {
            return Err(sb(Code::PFS_UNSUPPORTED, "compressed (PFSC) files are not supported"));
        }
        // An uncompressed file is no bigger than its blocks, nor than the image.
        let bs = self.header.block_size as u64;
        if ino.size > ino.blocks as u64 * bs || ino.size > self.len {
            return Err(self.fail("a file claims to be bigger than its blocks"));
        }
        let mut out = Vec::with_capacity(ino.size as usize);
        for b in self.block_map(&ino)? {
            out.extend_from_slice(&self.read_block(b)?);
        }
        if (out.len() as u64) < ino.size {
            return Err(self.fail("a file is shorter than its size"));
        }
        out.truncate(ino.size as usize);
        Ok(out)
    }

    pub fn read_dir(&mut self, ino_num: u32) -> Result<Vec<Dirent>> {
        let ino = self.inodes.get(ino_num as usize).cloned().ok_or_else(|| self.fail("bad inode number"))?;
        if !ino.is_dir() {
            return Err(self.fail("not a directory"));
        }
        let mut out = Vec::new();
        for b in self.block_map(&ino)? {
            let data = self.read_block(b)?;
            let mut o = 0usize;
            while o + 16 <= data.len() {
                let ent = le_u32(&data, o + 12).unwrap() as usize;
                if ent == 0 {
                    break;
                }
                let child = le_u32(&data, o).unwrap();
                let kind = le_u32(&data, o + 4).unwrap();
                let nlen = le_u32(&data, o + 8).unwrap() as usize;
                if ent < 16 + nlen || o + ent > data.len() {
                    return Err(self.fail("a directory entry is malformed"));
                }
                let name = String::from_utf8_lossy(&data[o + 16..o + 16 + nlen]).into_owned();
                if (child as usize) < self.inodes.len() {
                    out.push(Dirent { ino: child, kind, name });
                } else {
                    return Err(self.fail("a directory entry points past the inode table"));
                }
                o += ent;
            }
        }
        Ok(out)
    }

    /// Every file under the save root (`uroot`, else the super-root).
    pub fn files(&mut self) -> Result<Vec<PfsFile>> {
        let sr = self.header.superroot_ino as u32;
        let top = self.read_dir(sr)?;
        let root = top.iter().find(|d| d.kind == DT_DIR && d.name == "uroot").map(|d| d.ino).unwrap_or(sr);
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        self.walk(root, String::new(), &mut out, &mut seen, 0, root == sr)?;
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    fn walk(&mut self, dir: u32, prefix: String, out: &mut Vec<PfsFile>, seen: &mut std::collections::HashSet<u32>, depth: usize, in_superroot: bool) -> Result<()> {
        if depth > 64 || !seen.insert(dir) {
            return Err(self.fail("the directory tree loops or is too deep"));
        }
        for d in self.read_dir(dir)? {
            if d.kind == DT_SELF || d.kind == DT_PARENT || d.name == "." || d.name == ".." {
                continue;
            }
            if in_superroot && depth == 0 && d.name == "flat_path_table" {
                continue;
            }
            if d.name.is_empty() || d.name.contains('/') || d.name.contains('\0') {
                return Err(self.fail("a file name is not valid"));
            }
            let path = if prefix.is_empty() { d.name.clone() } else { format!("{prefix}/{}", d.name) };
            let ino = self.inodes[d.ino as usize].clone();
            if d.kind == DT_DIR || ino.is_dir() {
                self.walk(d.ino, path, out, seen, depth + 1, false)?;
            } else if d.kind == DT_FILE || ino.is_file() {
                out.push(PfsFile { path, size: ino.size, mtime: ino.mtime, ino: d.ino });
            }
        }
        Ok(())
    }
}

/// The flat path table hash (case-insensitive, `c + 31 * h`).
pub fn fpt_hash(name: &str) -> u32 {
    let mut h: u32 = 0;
    for c in name.bytes() {
        let c = c.to_ascii_uppercase();
        h = (c as u32).wrapping_add(h.wrapping_mul(31));
    }
    h
}

/// Builds images, for tests and fixtures: unsigned (or signed with zero
/// signatures), optionally encrypted. A console does not accept such an
/// image (it seals its own); this exists so the reader can be tested.
pub mod build {
    use super::*;

    pub struct BuildFile {
        pub path: String,
        pub data: Vec<u8>,
    }

    struct Node {
        name: String,
        parent: usize,
        is_dir: bool,
        data: Vec<u8>,
        children: Vec<usize>,
    }

    pub fn image(files: &[BuildFile], block_size: u32, seed: [u8; 16], keys: Option<([u8; 16], [u8; 16])>, signed: bool) -> Result<Vec<u8>> {
        let bs = block_size as usize;
        assert!(block_size.is_power_of_two() && bs >= 0x1000);
        // nodes: 0 super-root, 1 flat_path_table, 2 uroot
        let mut nodes = vec![
            Node { name: String::new(), parent: 0, is_dir: true, data: vec![], children: vec![1, 2] },
            Node { name: "flat_path_table".into(), parent: 0, is_dir: false, data: vec![], children: vec![] },
            Node { name: "uroot".into(), parent: 0, is_dir: true, data: vec![], children: vec![] },
        ];
        for f in files {
            let parts: Vec<&str> = f.path.split('/').filter(|p| !p.is_empty()).collect();
            let mut cur = 2;
            for (i, part) in parts.iter().enumerate() {
                let last = i + 1 == parts.len();
                let found = nodes[cur].children.iter().copied().find(|&c| nodes[c].name == *part);
                cur = match found {
                    Some(c) => c,
                    None => {
                        let id = nodes.len();
                        nodes.push(Node { name: part.to_string(), parent: cur, is_dir: !last, data: if last { f.data.clone() } else { vec![] }, children: vec![] });
                        nodes[cur].children.push(id);
                        id
                    }
                };
            }
        }
        for n in &mut nodes {
            n.children.sort();
        }
        // flat path table over uroot's tree
        let mut fpt: Vec<(u32, u32)> = Vec::new();
        fn paths(nodes: &[Node], at: usize, prefix: &str, out: &mut Vec<(u32, u32)>) {
            for &c in &nodes[at].children {
                let p = format!("{prefix}/{}", nodes[c].name);
                out.push((fpt_hash(&p), c as u32 | if nodes[c].is_dir { 0x2000_0000 } else { 0 }));
                if nodes[c].is_dir {
                    paths(nodes, c, &p, out);
                }
            }
        }
        paths(&nodes, 2, "", &mut fpt);
        fpt.sort();
        nodes[1].data = fpt.iter().flat_map(|(h, v)| h.to_le_bytes().into_iter().chain(v.to_le_bytes())).collect();

        // directory contents as dirent blocks
        let dirent = |ino: u32, kind: u32, name: &str| -> Vec<u8> {
            let ent = (16 + name.len() + 1).div_ceil(8) * 8;
            let mut e = vec![0u8; ent];
            e[0..4].copy_from_slice(&ino.to_le_bytes());
            e[4..8].copy_from_slice(&kind.to_le_bytes());
            e[8..12].copy_from_slice(&(name.len() as u32).to_le_bytes());
            e[12..16].copy_from_slice(&(ent as u32).to_le_bytes());
            e[16..16 + name.len()].copy_from_slice(name.as_bytes());
            e
        };
        let mut contents: Vec<Vec<u8>> = Vec::new();
        for (i, n) in nodes.iter().enumerate() {
            if !n.is_dir {
                contents.push(n.data.clone());
                continue;
            }
            let mut entries = vec![dirent(i as u32, DT_SELF, "."), dirent(n.parent as u32, DT_PARENT, "..")];
            for &c in &n.children {
                entries.push(dirent(c as u32, if nodes[c].is_dir { DT_DIR } else { DT_FILE }, &nodes[c].name));
            }
            let mut blocks: Vec<u8> = Vec::new();
            let mut used = 0;
            for e in entries {
                if used + e.len() > bs {
                    blocks.resize(blocks.len() + (bs - used), 0);
                    used = 0;
                }
                used += e.len();
                blocks.extend_from_slice(&e);
            }
            blocks.resize(blocks.len().div_ceil(bs).max(1) * bs, 0);
            contents.push(blocks);
        }

        let isize = Inode::size_on_disk(signed);
        let per_block = bs / isize;
        let inode_blocks = nodes.len().div_ceil(per_block) as u32;
        let mut next = 1 + inode_blocks;
        let mut inodes = Vec::new();
        let mut layout: Vec<(u32, Vec<u8>)> = Vec::new(); // (block, bytes)
        let ptrs_per_block = bs / if signed { 36 } else { 4 };
        for (i, n) in nodes.iter().enumerate() {
            let data = &contents[i];
            let nblocks = data.len().div_ceil(bs) as u32;
            let mut ino = Inode {
                mode: if n.is_dir { S_IFDIR | 0o555 } else { S_IFREG | 0o444 },
                nlink: 1,
                size: if n.is_dir { data.len() as u64 } else { n.data.len() as u64 },
                mtime: 1_700_000_000,
                blocks: nblocks,
                ..Default::default()
            };
            let blocks: Vec<u32> = (0..nblocks).map(|k| next + k).collect();
            next += nblocks;
            for (k, b) in blocks.iter().enumerate().take(12) {
                ino.db[k] = *b;
            }
            if blocks.len() > 12 {
                let rest = &blocks[12..];
                if rest.len() > ptrs_per_block {
                    return Err(sb(Code::UNSUPPORTED, "test images hold files of single-indirect size only"));
                }
                let ib = next;
                next += 1;
                ino.ib[0] = ib;
                let mut table = vec![0u8; bs];
                for (k, b) in rest.iter().enumerate() {
                    let at = k * if signed { 36 } else { 4 } + if signed { 32 } else { 0 };
                    table[at..at + 4].copy_from_slice(&b.to_le_bytes());
                }
                layout.push((ib, table));
            }
            for (k, b) in blocks.iter().enumerate() {
                let mut chunk = data[k * bs..((k + 1) * bs).min(data.len())].to_vec();
                chunk.resize(bs, 0);
                layout.push((*b, chunk));
            }
            inodes.push(ino);
        }
        let total = next as usize;
        let mut img = vec![0u8; total * bs];
        let mode = MODE_ALWAYS | if keys.is_some() { MODE_ENCRYPTED } else { 0 } | if signed { MODE_SIGNED } else { 0 };
        let header = Header {
            version: 1,
            format: FORMAT,
            id: 0,
            flags: [0; 4],
            mode,
            unk: 0,
            block_size,
            nbackup: 0,
            nblock: total as u64,
            ndinode: inodes.len() as u64,
            ndblock: (total as u64) - 1 - inode_blocks as u64,
            ndinodeblock: inode_blocks as u64,
            superroot_ino: 0,
            seed,
        };
        img[..HEADER_SIZE].copy_from_slice(&header.to_bytes());
        for (i, ino) in inodes.iter().enumerate() {
            let block = 1 + i / per_block;
            let at = block * bs + (i % per_block) * isize;
            ino.write(&mut img[at..at + isize], signed);
        }
        for (b, bytes) in layout {
            img[b as usize * bs..(b as usize + 1) * bs].copy_from_slice(&bytes);
        }
        if let Some((d, t)) = keys {
            let x = Xts128::new(&d, &t);
            let start = bs / XTS_SECTOR;
            for (s, sector) in img.chunks_mut(XTS_SECTOR).enumerate().skip(start) {
                x.encrypt_sector(sector, s as u128);
            }
        }
        Ok(img)
    }
}

#[cfg(test)]
mod tests {
    use super::build::{image, BuildFile};
    use super::*;
    use std::io::Cursor;

    fn files() -> Vec<BuildFile> {
        vec![
            BuildFile { path: "sce_sys/param.sfo".into(), data: crate::ps::sfo::Sfo::synthesize_save("PPSA01234", "SAVEDATA00", "Main", "", "", 96, 0).build() },
            BuildFile { path: "sce_sys/icon0.png".into(), data: b"\x89PNG\r\n\x1a\n".to_vec() },
            BuildFile { path: "data/big.bin".into(), data: (0..(0x8000 * 14 + 123)).map(|i| (i % 253) as u8).collect() },
            BuildFile { path: "save0.dat".into(), data: b"hello".to_vec() },
            BuildFile { path: "empty.bin".into(), data: vec![] },
        ]
    }

    fn check(img: Vec<u8>, keys: Option<([u8; 16], [u8; 16])>) {
        let mut im = Image::open(Cursor::new(img), keys).unwrap();
        let list = im.files().unwrap();
        let names: Vec<&str> = list.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, vec!["data/big.bin", "empty.bin", "save0.dat", "sce_sys/icon0.png", "sce_sys/param.sfo"]);
        for f in files() {
            let e = list.iter().find(|x| x.path == f.path).unwrap();
            assert_eq!(im.read_file(e.ino).unwrap(), f.data, "{}", f.path);
        }
    }

    #[test]
    fn header_magic_is_decimal() {
        // 20130315 decimal, as bytes 0B 2A 33 01; the draft spec's 0x20130315 is wrong
        assert_eq!(&FORMAT.to_le_bytes()[..4], &[0x0B, 0x2A, 0x33, 0x01]);
    }

    #[test]
    fn plain_and_signed_images() {
        check(image(&files(), 0x8000, [7; 16], None, false).unwrap(), None);
        check(image(&files(), 0x8000, [7; 16], None, true).unwrap(), None);
        check(image(&files(), 0x10000, [7; 16], None, false).unwrap(), None);
    }

    #[test]
    fn encrypted_image_needs_the_right_key() {
        let ekpfs = [0x42u8; 32];
        let seed = [0x13u8; 16];
        let keys = keys_from_ekpfs(&ekpfs, &seed);
        let img = image(&files(), 0x8000, seed, Some(keys), false).unwrap();
        // header block stays plaintext
        assert_eq!(Header::parse(&img).unwrap().seed, seed);
        assert!(Header::parse(&img).unwrap().is_encrypted());
        check(img.clone(), Some(keys));
        let wrong = keys_from_ekpfs(&[0x43u8; 32], &seed);
        let e = Image::open(Cursor::new(img.clone()), Some(wrong)).err().unwrap();
        assert_eq!(e.code, Code::PFS_DECRYPT_FAILED);
        assert_eq!(Image::open(Cursor::new(img), None).err().unwrap().code, Code::MISSING_CRYPTO_VAULT);
    }

    #[test]
    fn rejects_bad_headers() {
        let mut img = image(&files(), 0x8000, [0; 16], None, false).unwrap();
        img[8] ^= 1;
        assert_eq!(Image::open(Cursor::new(img.clone()), None).err().unwrap().code, Code::PFS_HEADER_INVALID);
        img[8] ^= 1;
        img[0x20..0x24].copy_from_slice(&0x3000u32.to_le_bytes());
        assert_eq!(Image::open(Cursor::new(img), None).err().unwrap().code, Code::PFS_BLOCKSZ_INVALID);
    }

    #[test]
    fn fpt_hash_is_case_insensitive() {
        assert_eq!(fpt_hash("/sce_sys/param.sfo"), fpt_hash("/SCE_SYS/PARAM.SFO"));
        assert_ne!(fpt_hash("/a"), fpt_hash("/b"));
    }
}
