# Save layouts

Every layout SaveBridge reads and writes, where it lives, what is on disk, and
where the description comes from. Paths use `%LOCALAPPDATA%` for
`C:\Users\<you>\AppData\Local`.

How sure each description is:

- **Checked**: SaveBridge's output was read (or written) by the layer's own
  code in `tests/reference/xcheck.py`, and the results compared.
- **From source**: taken from the layer's source code, with SaveBridge's own
  round-trip tests, but not run against the layer itself.
- **Experimental**: works on test data built to a public description; not yet
  checked on real files.

Nothing here has been tested inside a running game. A layout being right
means the layer will find the files; whether the game accepts their contents
is a separate question (see [GTA VI](#gta-vi)).

The save model in the middle is the same for all of them: a save set holds
**slots** (an Xbox container, a PlayStation save directory), each with
**blobs** (the game's files, byte for byte) and optional **system files**
(`sce_sys/param.sfo`, `keystone`, `icon0.png`), which only PlayStation
writers use.

---

## ScarlettPort, VIctory and Leonida D3D12: `scarlett`, `leonida-d3d12`

The versioned XGameSave layout that ScarlettPort's runtime (`engine/`), its
VIctory ancestor and Leonida's D3D12 runtime (`leonida.exe`) share.
**Checked.**

```text
<saves>\<XUID %016X>\<file_name(scid or "default")>\<file_name(container)[..100]>~<fnv1a64(container) %016x>\v<N>\
        0, 1, ...      the blobs, in the order the manifest lists them
        manifest       u32-LE length-prefixed UTF-8: container name, display name, blob names
```

- `<saves>` is `<data>\<TitleId %08X>\saves` (or
  `<data>\<TitleId>\slots\<slot>\saves` when `SCARLETT_SAVE_SLOT` is set).
  `<data>` is `%LOCALAPPDATA%\ScarlettPort\data` (`SCARLETT_DATA_DIR`), for
  VIctory `%LOCALAPPDATA%\victory\data`, for Leonida `%LOCALAPPDATA%\leonida\data`
  (`LEONIDA_DATA_DIR`).
- The only user is XUID `0009000000000001`.
- A container is its highest `v<N>` with a readable manifest. SaveBridge
  writes a new version the way the runtime does: it fills `v<N+1>.new`, then
  renames it to `v<N+1>` in one step. Older versions stay until the runtime
  next opens the container and removes them.
- Container names over 100 characters are cut, so the FNV-1a hash keeps them
  apart; a different name that lands in the same folder is refused
  (`NAME_COLLISION`), as the runtime refuses it.

Target options: `scid=<service config>` (default `default`), `user=<16 hex>`.

Sources: ScarlettPort `engine/crates/scarlett-hle/src/modules/xgamesave.rs`,
`engine/crates/scarlett-core/src/{saves,config}.rs`; Leonida
`d3d12/crates/leonida-hle/src/modules/xgamesave.rs`, `tools/leonida_saves.py`.
`tests/reference/xcheck.py` has `leonida_saves.scan()` read SaveBridge's
output and `victory_saves.convert()` turn it into gta6rt's layout, which
SaveBridge reads back to the same content hash.

## ScarlettPort XCL: `xcl`

ScarlettPort's second runtime (`runtime/xcl`). **From source.**

```text
%LOCALAPPDATA%\XCL\<identity>\gamesave\<enc(scid or "default")>\<enc(container)>\b\<enc(blob)>
                                                                \<enc(container)>\display
```

- `<identity>` is the package identity from `MicrosoftGame.config`, with
  anything but letters, digits, `.`, `_` and `-` turned into `_`.
  `XCL_DATA_ROOT` moves the root.
- `enc` keeps letters, digits, `.`, `_`, `-` and space and writes other bytes
  as `%XX`; it also escapes Windows device names and a trailing dot or space.
- A container folder with neither blobs nor `display` was created but never
  written, and is not listed. Files starting with `~xcltmp.` are the
  runtime's temporaries; SaveBridge writes through them too.

Target option: `scid=<service config>`.

Sources: ScarlettPort `runtime/xcl/crates/xcl/src/hle/xgameruntime/gamesave.rs`,
`runtime/xcl/crates/xcl/src/launcher.rs`.

## Leonida recompiled runtime: `gta6rt`

The save shim of Leonida's recompiled runtime. **Checked**: SaveBridge's
output is byte-identical, path for path, to Leonida's
`tools/saves.py import --with-packed`.

```text
<root>\local-user\<encode_name(container)>\<encode_name(blob)>
                  \<encode_name(container)>\.display
```

- `<root>` is `LEONIDA_SAVE_DIR`, else `%LOCALAPPDATA%\Leonida\saves`. The
  service configuration id is not part of the path.
- `encode_name` keeps letters, digits, `_`, `-`, and `.` (except first);
  every other UTF-8 byte becomes `%XX`. A file name it could not have made
  (`.display`, `name~` temporaries) is not a blob.
- An update writes `<blob>~` and renames it over the blob.

Sources: Leonida `runtime/shims/xgameruntime_gamesave.cpp`, `docs/saves.md`,
`tools/saves.py`.

## AnyPS5: `anyps5`

A PS5 executable converted by AnyPS5 keeps its saves beside its working
directory. **From source.**

```text
<game folder>\_sd\<dirName>\...              the mounted save, as the game sees /savedataN
<game folder>\_sd\<dirName>\sce_sys\icon0.png
<game folder>\_sd\<dirName>.param            SaveDataParam, 1,328 bytes
<game folder>\_sd\<dirName>.blocks           size in 64 KiB blocks, decimal + newline
```

- SaveDataParam: `char title[128]`, `char sub_title[128]`,
  `char detail[1024]`, `u32 user_param`, `i32 pad`, `i64 mtime`,
  `u8 reserved[32]`.
- Without a `.blocks` file the next mount that names a size sets it (else
  16384 blocks, 1 GiB), so SaveBridge writes one only when the source was
  AnyPS5 itself.
- The game's title id is `titleId` in `app0\sce_sys\param.json` (the
  application's descriptor, not the save's).
- `_sd_mem`, `_sd_backup` and restore folders sit beside `_sd`; files with
  `.tmp.` in the name are the library's temporaries. SaveBridge writes a save
  into a staged `.<dir>.sbnew` folder and swaps it in.
- Directory names: letters, digits, `-`, `.` and `@`, at most 31
  characters; SaveBridge maps other names and says so.

Add your AnyPS5 game folders under Settings so the library finds their saves.

Sources: AnyPS5 `core/libs/prx/libSceSaveData.native/Export.cpp`,
`SaveData.hpp`, `SceTypes.hpp`, `docs/dev/debt/libSceSaveData.native.md`,
`docs/user/USAGE.md`.

## Xbox Game Pass for PC: `wgs`

Xbox Connected Storage, the layout Game Pass for PC titles use; through cloud
sync, the way a save reaches an Xbox console. **From source** (format notes),
with read/write round trips.

```text
%LOCALAPPDATA%\Packages\<PFN>\SystemAppData\wgs\<XUID>_<SCID>\containers.index
                                                               \<folder GUID>\container.<N>
                                                               \<folder GUID>\<blob GUID>
(also <drive>:\XboxGames\GameSave\wgs\<XUID>_<SCID>\)
```

`containers.index`, little-endian:

| Field | Notes |
|---|---|
| u32 version | 14 |
| u32 count | containers |
| wstring display name | empty |
| wstring package | `PFN!App` |
| i64 FILETIME | last change |
| u32 sync flags | 1 FullyUploaded, 2 FullyDownloaded, 16 HasUnresolvedConflicts |
| wstring root GUID | |
| 8 bytes | reserved |
| per container | wstring name, wstring name again, wstring ETag, u8 N, u32 state (1 Synced, 2 Modified, 3 Deleted, 5 Created), GUID folder, i64 FILETIME, i64 reserved, i64 total size |

A wstring is a u32 count of UTF-16 units, then the units. `container.N` is
u32 `4`, u32 blob count, then per blob a 128-byte zero-padded UTF-16 name,
the cloud blob GUID and the on-disk blob GUID.

Writing follows GamePassStorage's rules:

- refuse a store with an unresolved conflict, a container in an unknown
  state, or a store that changed while SaveBridge was writing;
- write each changed blob to a fresh GUID file, then `container.<N+1>`, then
  the index, each by atomic replace; an unchanged blob keeps its GUIDs;
- a container with an ETag becomes Modified and keeps the ETag; one without
  stays Created; ETags are never invented;
- the index FILETIME becomes max(now, old + 1) and FullyUploaded is cleared,
  so the Xbox app uploads the change;
- the superseded manifest and blobs are removed last.

If `containers.index` can't be read, SaveBridge reads the container folders
directly (`WGS_INDEX_CORRUPT`, a warning) but will not write to that store.
To create a new store, give `package=<PFN!App>`.

Not verified: that the Xbox app accepts every such rewrite while a sync is in
progress. Close the game and let the Xbox app finish syncing first.

Sources: GamePassStorage `docs/wgs-format.md` (ChristopherVR); Z1ni's
XGP-save-extractor `main.py`.

## PS5/PS4 save folder: `ps5-folder`

A decrypted PlayStation save, as save managers export it once the console
has mounted the save (Apollo, garlic-savemgr, MacheteSVG and others).

```text
<DIR>\sce_sys\param.sfo     descriptor: CATEGORY "sd", TITLE_ID, SAVEDATA_DIRECTORY, MAINTITLE, ...
<DIR>\sce_sys\keystone      96 bytes, binds the save to the app's passcode
<DIR>\sce_sys\icon0.png
<DIR>\...                   the game's own files
```

SaveBridge also reads a title folder of such saves (`<TITLEID>\<DIR>`) and a
folder of title folders. PS4 saves (`CUSA…`) have the same shape. It writes
`<out>\<TITLEID>\<DIR>` (option `layout=flat` writes `<out>\<DIR>`).

`param.sfo` (PSF): `\0PSF`, version 0x0101, key table, data table, 16-byte
entries (key offset, format 0x0004/0x0204/0x0404, used length, max length,
data offset). From a PlayStation source it is copied unchanged unless the
directory name, title id or account changes; otherwise, or from an Xbox or PC
source, SaveBridge writes a fresh one.

Save directory names are letters, digits, `-`, `.` and `@`, at most 31
characters; other names are mapped (other characters become `-`) and
reported. `_` is avoided on purpose: AnyPS5's notes record a PS4 refusing it.

This folder is meant for a save manager's **dummy injection**: let the game
make a save on the console, then inject these files into it. The console
keeps that save's own keystone and descriptor, so a missing keystone here is
only a note. With your keystone keys and passcode loaded, `keystone=generate`
writes one.

Target options: `title_id=PPSA01234`, `account_id=<16 hex>`, `layout=flat`,
`keystone=generate`.

## Raw PS5/PS4 save image: `ps5-pfs` (experimental, read-only)

An `sdimg_<DIR>` image copied off the console's save data folder, still
encrypted. SaveBridge opens it only with a key you provide (order in
[KEYS.md](KEYS.md#where-a-raw-image-gets-its-key)).

- Block 0 holds the PFS header, readable without a key: version (1), format
  `20130315` (decimal), mode (1 signed, 2 64-bit, 4 encrypted), block size,
  inode and block counts, the super-root inode, and a 16-byte key seed at 0x370.
- Encrypted images are AES-128-XTS in 0x1000-byte sectors from sector
  `block_size / 0x1000` on; the tweak is the absolute sector number. The XTS
  keys are HMAC-SHA256(EKPFS, `01 00 00 00` ‖ seed): tweak key = first 16
  bytes, data key = last 16.
- Inodes are 168 bytes (712 in signed images), with 12 direct and 5 indirect
  blocks; directory entries are (inode, type 2 file / 3 dir / 4 `.` / 5 `..`,
  name length, entry size, name). The super-root holds `flat_path_table` and
  `uroot`, the save's root.

This follows the PS4 layout as open tools read it (orbis-pfs, LibOrbisPkg,
shadPS4). The reader is tested on images SaveBridge builds to that layout; no
real PS5 image has been checked against it. It never writes an image: a
console seals its own images, so the way back is `ps5-folder`.

## Plain files: `loose`

Save files with no container around them, such as files copied out of
another tool, or the GTA VI files Leonida's `tools/saves.py import` takes.

- Reading: a folder whose files are one container (named after the folder),
  or a folder of such folders.
- Writing: `<out>\<container>\<blob>`, with names made safe for Windows
  reversibly (`%XX`) and a `savebridge-loose.json` index that restores the
  exact names. PlayStation system files go to `_system\`.

## SBIF: `sbif`

One file holding a whole save set, for archiving and for other tools.

```text
0x00  8  magic "SBIF\r\n\x1a\n"
0x08  2  version major (1)        0x0A 2 version minor (0)
0x0C  4  header size (0x40)
0x10  8  manifest offset          0x18 8 manifest length (UTF-8 JSON)
0x20  8  data offset (4 KiB aligned)
0x28  8  data length
0x30 16  first 16 bytes of SHA-256(manifest)
```

The manifest is the save model as JSON; each blob is a 16-byte-aligned range
of the data region with its SHA-256. The data region can be memory-mapped,
and nothing has to be decoded to reach a blob.

---

## GTA VI

`profiles/gta6.json` holds what is known, from Leonida's `docs/saves.md`:

- Xbox title id `7952987A`. No PlayStation title id is recorded yet.
- Payloads: `JSAV` v3 story saves, `ASAV` v1 records (story, settings,
  profile), and the `SLAYER1` packed copy. SaveBridge reads only their
  headers (slot name, title, time) for the library and copies the bytes
  untouched; the `ASAV` checksum algorithm is unknown, which is one more
  reason never to rewrite them.
- **Not confirmed**: the game's real container and blob names. By default a
  container is named after the slot name in the `ASAV` header (else the save's
  folder) and a blob after its file; the wizard lets you rename both.
- **Not confirmed**: that one platform's build accepts the other platform's
  payloads. SaveBridge reports `CROSS_PLATFORM_UNVERIFIED` on such
  conversions and keeps a backup.

## What is not supported

- **Xbox XVD packages and PGS stores.** XVD is signed by Microsoft, so it
  can't be rebuilt; the PGS layout has no public description and no
  reference implementation that could be checked.
- **Xbox 360 STFS.** Out of scope for current-generation layers.
- **Encrypted PS5 output.** See `ps5-folder` above.
