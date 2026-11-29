# Notes on the briefs

SaveBridge was built from three briefs: Rev. 0 (architecture, formats, error
taxonomy, tests), Rev. 1 (PFS, XTS, XVD, STFS, SBIF-Exec) and Rev. 2 (the
window, the wizard, the Key Manager). Where the code departs from them, this
is why. Most departures come from checking a brief against the reference
projects (ScarlettPort, AnyPS5, Leonida) and against the standards it cites.

## Corrections: the brief was wrong

**PS5 saves carry `param.sfo`, not `param.json`** (Rev. 0 §3.1, Rev. 1).
Save managers' exports and AnyPS5's mounted saves keep the descriptor in
`sce_sys/param.sfo` (PSF: `CATEGORY` "sd", `TITLE_ID`, `SAVEDATA_DIRECTORY`,
…). `param.json` is the *application's* descriptor
(`app0/sce_sys/param.json`); SaveBridge reads it only for an AnyPS5 game's
title id. PlayStation targets get a `param.sfo`.

**XTS is not "re-encrypt `sector*16 + offset` per block"** (Rev. 1). IEEE
1619 encrypts the sector number once with the tweak key and multiplies the
tweak by α in GF(2^128) for each following 16-byte block. The brief's loop
would not decrypt a real image. SaveBridge's XTS passes the IEEE 1619 vectors
and matches OpenSSL.

**XTS sectors are 0x1000 bytes, not PFS blocks** (Rev. 1, "sector numbers =
block indices"). Encryption starts at sector `block_size / 0x1000` (block 0,
the header, is plaintext) and the tweak is the absolute sector number.

**The 32 bytes in `crypto_vault.bin` are not the XTS key** (Rev. 0 §6). They
are the save's EKPFS. The XTS keys come from
HMAC-SHA256(EKPFS, `01 00 00 00` ‖ seed), with the seed at header 0x370: the
first 16 bytes are the tweak key, the last 16 the data key.

**The PFS "magic" is the decimal number 20130315** (Rev. 1 says `0x20130315`).
On disk it is `0B 2A 33 01`. Images as the open tools describe them are
version 1, not 2; another version is read with a warning.

**XTS has no IV** (Rev. 0 §8.3: "PFS encryption is non-deterministic due to
random IVs"). Given the keys, XTS is deterministic; an image differs from
another through the key seed in its header.

**Keystone type** (Rev. 0: "always 2"; Rev. 1: "2 for PS4, 3 for PS5").
SaveBridge accepts both. That PS5 uses 3 is reported, not verified on real
saves; anything else is `KEYSTONE_TYPE_MISMATCH`.

**ScarlettPort's save path** (Rev. 0 §6, Rev. 2 mock-ups:
`%LOCALAPPDATA%\ScarlettPort\data\saves\<title id>\`). ScarlettPort runs Xbox
builds, and its runtime keeps saves under the Xbox title id:
`data\<TitleId>\saves\<XUID>\<scid>\<container>~<hash>\v<N>\`. See
[FORMATS.md](FORMATS.md).

**`containers.index` is not encrypted** (Rev. 0 §6). When it can't be
parsed, SaveBridge reads the containers from their folders, for reading only,
and refuses to write to that store.

**Splitting blobs** (Rev. 1 "must split large blobs into 16 MB chunks"; Rev. 2
"Split large blobs" option). A game reads back the blobs it wrote, by name;
chunks it never wrote are data it can't use. SaveBridge never splits.
`BLOB_SIZE_EXCEEDED` (over 16 MB) and `QUOTA_EXCEEDED` (over 256 MB) are
warnings: the game could not have written such a container in one update, but
may still read it.

**Semantic hash** (Rev. 0: hash of the concatenated blobs in order; Rev. 1:
XOR of per-file FNV-1a 64). XOR cancels identical files and ignores names; the
concatenation ignores names and depends on order. SaveBridge hashes, with
SHA-256, every slot name and every blob's name, size and SHA-256, sorted by
name. Renaming changes it; reordering does not.

## Not built, and why

**No encrypted PS5 output** (Rev. 0 §6 example 2, Rev. 1 "Xbox → PS5
synthesis", Rev. 2 scenario B). A save image is sealed with keys of the
console that will mount it, and `psid_hmac` needs that console's OpenPSID and
a Sony key. An image made on a PC would only work with keys of that same
console. The route save managers use instead is dummy injection: the console
makes a save, and the manager puts decrypted files into it, keeping the
console's own keystone and descriptor. SaveBridge writes exactly that folder
(`ps5-folder`), and a keystone only when you load the keystone keys.

**No XVD** (Rev. 1). XVD packages are signed by Microsoft, so a modified one
can't be made valid. Game Pass for PC keeps saves in the `wgs` store, which
SaveBridge reads and writes, and which reaches an Xbox console through cloud
sync. (The brief's XVD table also puts the 0x200-byte signature and the magic
at the same offset; with no XVD support, that was not looked into.)

**No STFS** (Rev. 1). Xbox 360 packages are out of scope for current
compatibility layers.

**No PGS** (Rev. 0 §4.2). The header shown is one racing game's tune file,
not a container format, and there was no reference to check a PGS reader
against.

**No raw-image writer, and no flat-path-table fast path** (Rev. 1). Reading
is read-only (see above), and saves are small enough to walk the whole tree;
the FPT hash is implemented and used when SaveBridge builds test images.

**No `psid_hmac`** (Rev. 0 §3.1, Rev. 1). See "No encrypted PS5 output".
`PSID_HMAC_MISMATCH` and `PARAM_JSON_INVALID` are in the error catalog so the
brief's codes exist, but nothing raises them yet.

**No fault codes for XVD, STFS and XTS overflow** (Rev. 1 taxonomy). Without
XVD and STFS there is nothing to raise `HASH_TREE_DEPTH_EXCEEDED` or
`STFS_BLOCKNUM_OVERFLOW`, and a 64-bit sector number can't overflow a 128-bit
tweak (`XTS_TWEAK_OVERFLOW`).

**No "known key hash" compliance scan** (Rev. 1). Scanning a build for known
keys means shipping fingerprints of those keys. Instead the repository holds
no key material, the self-test uses public test vectors, and the tests make
their own keys.

**No key provider that reads a console** (Rev. 1 "hardware-derived"). That
runs on the console. Keys come from a keys.json, the Key Manager, or
`SAVEBRIDGE_KEYS` (a path, not keys in environment variables, which child
processes and process listings can see).

**No XTP** (Rev. 0, Rev. 2). It was not among the reference projects. Leonida's
three runtimes, XCL and VIctory were, and are supported.

## Done differently

**The window** (Rev. 2: Tauri with React). SaveBridge is one Rust program
with no external crates; the window is a small HTML/CSS/JS app embedded in
the program, served on `127.0.0.1` with a per-session key, and shown in an
Edge or Chrome app window. It builds offline and installs nothing besides
itself. Requests need the session key, the right `Host` and no foreign
`Origin`, and the page runs under a strict content security policy.

**Watching for new saves** (Rev. 2: a resident tray icon). Watched folders
are checked every 20 seconds while the window is open, with a "New save
found" notice. A tray icon would need Win32 calls outside the standard
library; it was left out.

**Remembered keys** (Rev. 2: Windows Credential Manager). Opt-in, encrypted
with DPAPI for the Windows user, in `%LOCALAPPDATA%\SaveBridge\keys.dpapi`.
Same protection, no size limit. (0.1.0 called DPAPI through PowerShell;
0.2.0 calls it directly, in the one file that holds unsafe code.) See
[KEYS.md](KEYS.md).

**SBIF** (Rev. 0: JSON or CBOR with base64 blobs; Rev. 1: binary SBIF-Exec
with a fixed entry table). SBIF v1 joins them: a 64-byte binary header, the
save model as JSON, and a 4 KiB-aligned data region of raw blobs with their
SHA-256. It can be memory-mapped like SBIF-Exec, is readable like the Rev. 0
JSON, and does not inflate blobs by a third as base64 would. Rev. 1's table
kept only a hash of each path, which loses the names a game opens files by.

**The wizard's targets** (Rev. 2: "Xbox Series (XVD)", "PS5 (PFS)"). They are
"Xbox Game Pass" (the PC store) and "PS5 save folder", for the reasons above.
There is no "estimated time"; conversions of save-sized data take well under
a second, and the bridge shows each stage instead (detect, read, map, plan,
back up, write, verify).

**Ambiguous folders** (Rev. 2: a disambiguation dialog). A folder that two
layouts claim appears once per layout in the library, each labeled; you
convert from the one you mean. ScarlettPort and Leonida D3D12 share one
layout, so their tie is resolved by location, not reported.

**The confidence number** (Rev. 2: "98% confidence"). It is a score of the
checks SaveBridge can run on the files (structure, descriptors, hashes,
digests with your keys), not a probability that the game loads the save. A
fatal finding caps it at 30, an error at 69; a check skipped for want of a key
costs 2 points and says so. The window shows it as a label: Ready (95 and
up), Warning (70 to 94) or Error (below 70, or unreadable); the number itself
is under the save's technical details, and in `savebridge inspect --json`.

**Testing against the layers** (Rev. 0 §8.4: a mock wrapper). SaveBridge's
output is fed to the layers' own code where that code is runnable here:
Leonida's `leonida_saves.py`, `victory_saves.py` and `saves.py`
(`tests/reference/xcheck.py`). Layouts known only from source have round-trip
tests. See [TESTING.md](TESTING.md).

**No "how to extract keys" guide** (Rev. 2 Key Manager). SaveBridge loads
keys you have; it does not explain how to get them from a console.
