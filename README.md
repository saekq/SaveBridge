<div align="center">

<img src="ui/icon.svg" alt="SaveBridge logo: a white bridge arc over a black rounded square" width="128" height="128">

# SaveBridge

### Your progress, carried across platforms. Offline. Verified. Yours.

<p>
  <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-2ea44f?style=for-the-badge"></a>
  <img alt="Version 0.2.0" src="https://img.shields.io/badge/version-0.2.0-7c3aed?style=for-the-badge">
  <a href="https://github.com/saekq/SaveBridge/actions/workflows/ci.yml"><img alt="Build status" src="https://img.shields.io/github/actions/workflow/status/saekq/SaveBridge/ci.yml?branch=main&style=for-the-badge&label=build"></a>
  <img alt="Platforms: Windows, Linux, Steam Deck, macOS" src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20Steam%20Deck%20%7C%20macOS-0078D4?style=for-the-badge">
  <img alt="Rust standard library only" src="https://img.shields.io/badge/rust-std%20only-B7410E?style=for-the-badge&logo=rust&logoColor=white">
  <img alt="Telemetry: none" src="https://img.shields.io/badge/telemetry-none-111111?style=for-the-badge">
</p>

**[✨ Features](#-what-it-can-do) · [🖼️ Screenshots](#%EF%B8%8F-how-it-looks) · [🧠 Under the hood](#-under-the-hood) · [🚀 Get started](#-get-started) · [🤝 Contribute](#-contributing)**

</div>

---

## 🌉 Why SaveBridge exists

A save file is the most personal thing a game writes: a hundred hours of choices, unlocks and near misses. Moving one between a console and a PC usually means handing it to a third-party platform, a closed tool or an online service, and hoping it comes back whole.

**SaveBridge takes that hand-off out of the picture.** It reads a save in the layout one platform wrote and writes it in the layout another platform reads: PlayStation 5 save-manager exports, the Xbox app on PC, and the PC compatibility layers that run console builds on Windows. It never uploads, never phones home, and never needs an account. Your saves stay files on your own disk, from the first byte read to the last byte checked.

<table>
<tr>
<td width="33%" valign="top">

### 🛡️ Data sovereignty
Saves never leave your PC. No account, no cloud, no server between you and your files. Everything SaveBridge keeps (settings, backups, imports) sits in one folder you can open in Explorer.

</td>
<td width="33%" valign="top">

### ⚡ Speed
A native engine of about 2 MB, written in Rust with nothing but the standard library. It finds saves where the layers keep them and converts in seconds, with nothing running in the background.

</td>
<td width="33%" valign="top">

### 🔒 Privacy
No telemetry and no internet use at all. It ships no console keys; the keys you load stay in memory unless you ask Windows to protect them for you.

</td>
</tr>
</table>

> [!IMPORTANT]
> SaveBridge moves your files exactly and proves it by reading them back. Whether a game accepts a save made by its version on another platform is up to the game. SaveBridge says so when it applies, always keeps a backup of what it replaces, and you should test a converted save before you rely on it.
>
> **Before you move a save:** online games can treat a moved save as tampering and ban the account, so move story and offline saves. Trophies, achievements and cloud history stay where they were earned; only the save files move. And some games check ownership or version inside their own data, which no file tool can change.

---

> [!TIP]
> **New in 0.2.0:** Linux, Steam Deck and macOS downloads; saves found inside Proton, Wine and CrossOver; name any game and link its PlayStation and Xbox copies; no PowerShell; a progress bar that counts bytes; and writes that survive a full drive. See the [changelog](CHANGELOG.md).

## ✨ What it can do

- ⚡ **Instant and offline.** Scans the folders each layer uses, checks every save and lists it as **Ready**, **Warning** or **Error** before you have finished reading the screen. No network, so no waiting on one.
- 🔐 **Secure by construction.** The window talks to the engine through a server bound to `127.0.0.1` that answers only requests carrying a per-session key. Foreign `Host` and `Origin` headers are refused, and a strict content policy runs only the app's own scripts. Every parser has been attacked with tens of thousands of corrupted saves ([security review](docs/SECURITY-REVIEW.md)).
- 🔁 **Ten layouts, any direction.** PS5 save folders, AnyPS5, the Xbox Game Pass store, ScarlettPort, Leonida D3D12, XCL, the Leonida runtime, loose files and SBIF, plus read-only encrypted PS5 images.
- 📦 **One-file sharing with SBIF.** Pack every save, file and platform file into a single `.sbif` with a readable JSON manifest. Archive it, send it, or convert from it later, and it is checked on the way out.
- 🐧 **Windows, Linux, Steam Deck and macOS.** On Linux, the Deck and macOS it looks inside every Proton (Steam), Wine, Lutris, Heroic, Bottles, CrossOver and Whisky prefix, where Windows compatibility layers keep their saves, and says which game or bottle each one came from.
- 🏷️ **Any game, not one game.** Layouts don't care what game wrote a save. A game SaveBridge doesn't know shows its title ID until you name it; name its PlayStation and Xbox copies the same and they find each other. Game profiles are shareable JSON with title IDs, notes, confirmed cross-platform results and field maps for the hex view ([docs/PROFILES.md](docs/PROFILES.md)).
- 🛟 **Hard to lose a save.** Anything a conversion would replace is backed up first. What was written is read back and compared, and **Backups** puts the previous state back in one click. A write cut off by a full drive or a pulled cable leaves the old save whole, two conversions can't write into the same folder at once, and on Windows SaveBridge won't replace a save the game still has open.
- 🔬 **Expert workspace.** A resizable hex view with a byte inspector (u8, u16, u32, i32, u64 and f32, little-endian), known header fields, payload headers, command-line equivalents, every error code and a crypto self-test.
- 🗝️ **Your keys, your rules.** The Key Manager loads keys from your own console, shows only their fingerprints, and forgets them when you close the app unless you choose otherwise.
- 🌍 **Speaks your language.** English, Español and Magyar, light and dark themes with WCAG AA contrast, full keyboard control and a `Ctrl+K` command palette.
- 🪶 **Featherweight.** No installer, no runtime, no service. One executable for the window and one for the command line; the window borrows the Edge that Windows already has.

### 🗺️ Supported layouts

| Layout | What it is | Read | Write |
| --- | --- | :---: | :---: |
| `ps5-folder` | Decrypted PS5/PS4 save folder (`sce_sys/param.sfo`, keystone and the game's files), as save managers export it | ✅ | ✅ |
| `ps5-pfs` | Raw encrypted `sdimg_` save image, opened with your own key (experimental) | ✅ | ❌ |
| `anyps5` | AnyPS5's `_sd\<dir>` folder beside a converted PS5 game | ✅ | ✅ |
| `wgs` | Xbox Game Pass for PC store (`containers.index`) | ✅ | ✅ |
| `scarlett` | ScarlettPort runtime saves | ✅ | ✅ |
| `leonida-d3d12` | Leonida D3D12 runtime saves | ✅ | ✅ |
| `xcl` | ScarlettPort XCL runtime saves | ✅ | ✅ |
| `gta6rt` | Leonida recompiled runtime saves | ✅ | ✅ |
| `loose` | Plain files, one folder per save | ✅ | ✅ |
| `sbif` | SaveBridge Intermediate Format: a whole save in one file | ✅ | ✅ |

Where each one lives, its exact on-disk layout and how sure each part is: [docs/FORMATS.md](docs/FORMATS.md).

---

## 🖼️ How it looks

![The SaveBridge Library: saves grouped by platform with Ready and Error labels; the AnyPS5 copy of Driftwood Odyssey, a made-up game, is selected, showing its game art, ScarlettPort as the suggested destination, two passed checks and the saves inside it with one save's files listed](docs/images/library.png)
<p align="center"><sub><b>The Library.</b> Saves found on their own, grouped by platform, and judged at a glance. Technical details stay folded away until you want them.</sub></p>

![The conversion wizard on its Review stage: two saves will be written and one existing save replaced, the names they will have at the destination, a switch to replace the save already there after backing it up, the findings to know about, and switches for backup and the read-back check](docs/images/wizard.png)
<p align="center"><sub><b>Three named stages: Destination, Review, Convert.</b> Review shows exactly what will change before a single byte is written.</sub></p>

![The Expert workspace: a PS5 save folder's files on the left, a hex view of its param.sfo in the middle with the header fields highlighted, and an inspector on the right decoding the selected byte as the key table offset](docs/images/expert.png)
<p align="center"><sub><b>The Expert workspace.</b> A resizable hex view with a byte inspector, known fields and payload headers.</sub></p>

<sub>Screenshots use synthetic test saves for Driftwood Odyssey, a game made up for them; no real game or player data is shown.</sub>

---

## 🧠 Under the hood

SaveBridge is a small **client–server application that never leaves your machine**. The window is a local web page; the engine is a Rust library; the two speak JSON over HTTP on a private loopback address.

```mermaid
flowchart LR
  subgraph pc["Your PC (nothing leaves it)"]
    direction LR
    win["🪟 Window<br/>HTML, CSS and JS<br/>in an Edge app window"]
    srv["🔐 Local server<br/>127.0.0.1 only<br/>per-session key, strict CSP"]
    cli["⌨️ Command line<br/>same engine, --json output"]
    core["⚙️ savebridge-core<br/>formats, SBIF, crypto,<br/>checks, conversion"]
    disk[("💾 Save layouts<br/>PS5, Game Pass, PC layers, SBIF")]
    win -- "JSON over HTTP" --> srv
    srv --> core
    cli --> core
    core <--> disk
  end
```

Every conversion runs the same seven-step pipeline, and the window shows each step as it happens:

1. **Detect** which layouts a path holds, scoring each candidate.
2. **Read** it into one neutral model: a save set of slots, their blobs and the platform's system files.
3. **Map** names to what the destination allows (it never edits the game's own bytes).
4. **Plan** every path it will touch, and stop early on collisions, reserved names or a busy folder.
5. **Back up** whatever would be replaced.
6. **Write** every file under a temporary name first, then swap them into place once all are on the drive.
7. **Verify** by reading the result back and comparing it with the source.

A few deliberate choices:

- 🧱 **No database.** Saves stay files. SaveBridge's own state is a `settings.json` and the `backups`, `imports` and `profiles` folders.
- 🔁 **No sockets kept open.** The window polls short JSON endpoints for job progress, so there is no long-lived connection to keep safe.
- 🧮 **Crypto in plain sight.** SHA-256, HMAC, AES-128, XTS and CBC are implemented in this repository and checked by known-answer tests that you can run from the app.
- 📴 **No dependencies.** Not a single third-party crate: `cargo build` works offline, and every line that parses your files is here to read.

```text
crates/savebridge-core/   the engine: layouts, SBIF, crypto, checks, conversion
crates/savebridge/        command line, local server, window launcher
ui/                       the window (HTML, CSS, JS, fonts), embedded in the .exe
profiles/                 game knowledge as data (profiles/gta6.json)
docs/                     formats, keys, game profiles, spec notes, testing, security review
tests/                    UI smoke and accessibility tests, reference cross-check, attack scripts
```

---

## 🚀 Get started

### 1️⃣ Download

Tagged versions are built by GitHub Actions and attached to **[Releases](https://github.com/saekq/SaveBridge/releases)**:

| System | File | Then |
| --- | --- | --- |
| 🪟 Windows 10 and 11 | `SaveBridge-<version>-windows-x64.zip` | Unzip anywhere and run `savebridge-gui.exe`. |
| 🐧 Linux, Steam Deck (desktop mode) | `SaveBridge-<version>-linux-x64.tar.gz` | A static build that runs on any x86-64 Linux: unpack and run `./savebridge`. The window opens in your browser. |
| 🍎 macOS (Apple silicon and Intel) | `SaveBridge-<version>-macos-universal.tar.gz` | Unpack and run `./savebridge`; the window opens in your browser. |

<details>
<summary>🔏 <b>Check a download before you run it</b></summary>

Every release has a `SHA256SUMS.txt` and a GitHub build attestation that records which workflow built each file, from which commit.

```text
sha256sum -c SHA256SUMS.txt --ignore-missing                   Linux, Steam Deck
shasum -a 256 -c SHA256SUMS.txt --ignore-missing               macOS
Get-FileHash SaveBridge-*-windows-x64.zip                      Windows, compare with SHA256SUMS.txt
gh attestation verify <file> --repo saekq/SaveBridge           any system with the GitHub CLI
```

</details>

> [!NOTE]
> Builds aren't code-signed yet, so Windows SmartScreen may warn on first run (**More info → Run anyway**) and macOS may ask you to allow it under **Privacy & Security**. Check the download as above, or build it yourself below.

### 2️⃣ Docker: the command line in one line 🐳

For batch conversions on Linux, a NAS or a build server, the command line runs in a container. Build it straight from this repository and scan the current folder:

```bash
docker build -t savebridge https://github.com/saekq/SaveBridge.git && docker run --rm -v "$PWD:/saves" savebridge scan /saves
```

Then convert, for example a PS5 export into ScarlettPort's layout. The `savebridge-data` volume keeps the backups of anything a conversion replaces:

```bash
docker run --rm -v "$PWD:/saves" -v savebridge-data:/data savebridge convert --source /saves/PPSA01234/SAVEDATA00 --target scarlett --out /saves/converted
```

The window needs a desktop browser, so the image carries the command line only.

### 3️⃣ Manual installation

**Prerequisites**

| | Windows | Linux and macOS |
| --- | --- | --- |
| Rust | [rustup](https://rustup.rs) with the stable MSVC toolchain | rustup, stable |
| C++ build tools | Visual Studio Build Tools, "Desktop development with C++" | the system compiler |
| Git | ✅ | ✅ |
| Window | Microsoft Edge (built into Windows) or Chrome | any modern browser |

**Clone, build, run**

```powershell
git clone https://github.com/saekq/SaveBridge.git
cd SaveBridge
cargo build --release
.\target\release\savebridge-gui.exe
```

That builds two programs in `target/release`:

- `savebridge-gui` opens the window: an app window on a private local address, which quits about 20 seconds after you close it.
- `savebridge` is the command line. Run it with no arguments to open the window too.

**Check your build**

```powershell
cargo test --workspace
.\target\release\savebridge.exe selftest
```

### 4️⃣ Configure

Most people never need to: **Settings** in the window covers the language, the theme, folders to watch (where your save manager exports or your USB drive appears), AnyPS5 game folders and how deep to scan. For scripts and unusual setups, these environment variables are read at start:

| Variable | What it changes | Default |
| --- | --- | --- |
| `SAVEBRIDGE_HOME` | SaveBridge's own folder: settings, backups, imports, game profiles | `%LOCALAPPDATA%\SaveBridge` |
| `SAVEBRIDGE_KEYS` | A `keys.json` the command line loads by itself | none |
| `SAVEBRIDGE_URL_FILE` | A file to write the window's local address to, for scripts and tests | none |
| `SAVEBRIDGE_QUIET` | Set to anything to silence the server's console log | unset |
| `SCARLETT_DATA_DIR` | Where ScarlettPort keeps saves | `%LOCALAPPDATA%\ScarlettPort\data` |
| `LEONIDA_DATA_DIR` | Where Leonida D3D12 keeps saves | `%LOCALAPPDATA%\leonida\data` |
| `LEONIDA_SAVE_DIR` | Where the Leonida runtime keeps saves | `%LOCALAPPDATA%\Leonida\saves` |
| `XCL_DATA_ROOT` | Where XCL keeps saves | `%LOCALAPPDATA%\XCL` |

Keys are never part of SaveBridge. If you have them from your own console, [docs/KEYS.md](docs/KEYS.md) describes the `keys.json` format.

### 5️⃣ Your first conversion

1. Open SaveBridge. It lists the saves it finds; drop a folder on the window, or use **Add saves**, for anything else.
2. Pick a save and press **Convert**. The recommended destinations come first.
3. Read the **Review** stage, then press **Convert**. When it says **Converted**, the files are in place and have been read back.

<details>
<summary>⌨️ <b>Command-line quick reference</b></summary>

```text
savebridge scan                                   saves in the known places
savebridge inspect <save>                         slots, files and the check report
savebridge convert --source <save> --target scarlett --out <folder>
savebridge convert ... --dry-run                  the plan, nothing written
savebridge export-sbif --source <save> --output save.sbif
savebridge backups / restore <backup folder>
savebridge profiles                               game profiles, and any that were skipped
savebridge profiles check my-game.json            check a profile you wrote
savebridge errors                                 every error code and what to do
savebridge help
```

Add `--json` to any command for machine-readable output; errors come out as `{"error", "severity", "message", "context", "suggestion"}`.

</details>

---

## 🎯 Use cases

- 🎮 **Continuing a console playthrough on PC.** Export the save with a save manager, then convert it for ScarlettPort, Leonida, XCL or AnyPS5.
- 🔄 **Switching between the Xbox app and a compatibility layer**, in either direction, without starting over.
- 🗄️ **Archiving a collection.** Every save in one verified `.sbif` per game, with a readable JSON manifest inside.
- 🔬 **Save research and modding.** Inspect bytes, header fields and payload versions without reaching for a separate hex editor.
- 🐧 **Steam Deck, Linux and Mac players** running Windows builds through Proton, Wine or CrossOver: their saves are found inside the prefixes.
- 🛠️ **Repair shops, gaming cafés and LAN organisers** moving saves for other people, with a backup of everything replaced.
- 🧪 **Compatibility-layer developers** checking their naming and container rules against an independent implementation.
- 🔒 **Privacy-minded players** who would rather their saves never touch traditional cloud-based solutions.

### 🚫 What it deliberately doesn't do

- It ships no keys and derives none; anything that needs a console vendor's keys uses keys you load yourself. Laws on decrypting console data differ from country to country (anti-circumvention rules among them); check yours before you open an encrypted image, even with your own console's keys. This is not legal advice.
- It writes no encrypted PS5 image and no Xbox package, because both are sealed by the console vendor. The PS5 route ends at a decrypted folder for a save manager; the Xbox route ends at the PC store and its cloud sync.
- It doesn't decode, edit or "fix" a game's own data: names, descriptors and layouts change, the game's bytes don't.

---

## 🤝 Contributing

Contributions are welcome, from a typo fix to a new layout. 💜

1. 🍴 **Fork** the repository.
2. 🌿 **Create a feature branch:** `git checkout -b feature/amazing-idea`
3. 🧪 **Run the tests:** `cargo test --workspace`
4. 💾 **Commit** with a message that says what changed and why.
5. 🚀 **Push** the branch and **open a pull request**.

Good first contributions: a **game profile** (data only, see `profiles/`), a **translation** (copy one table in `ui/i18n.js`), a sharper **error message**, or another **hostile-input test**. Read **[CONTRIBUTING.md](CONTRIBUTING.md)** for the ground rules (no keys, no new dependencies, no network) and the full test list.

Found a security problem? Please report it privately, as **[SECURITY.md](SECURITY.md)** describes, rather than in a public issue.

---

## 📜 License

SaveBridge is released under the **[MIT License](LICENSE)**. The window's fonts, Inter and Plus Jakarta Sans, are under the SIL Open Font License; see **[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)**.

PlayStation, PS5, Xbox, Game Pass and Grand Theft Auto are trademarks of their owners. SaveBridge is an independent project and is not affiliated with or endorsed by Sony Interactive Entertainment, Microsoft, Rockstar Games or the authors of the compatibility layers it supports. Use it with saves and keys that are yours.

The window's look takes its cues from the dark, hairline style of Nothi Labs' NothiToolkit; no NothiToolkit code or artwork is included.

---

## ⭐ Star history

<a href="https://star-history.com/#saekq/SaveBridge&Date">
  <img alt="Star history of SaveBridge" src="https://api.star-history.com/svg?repos=saekq/SaveBridge&type=Date" width="600">
</a>

---

<div align="center">

### 🌉 Built for players who refuse to start over.

**[🐞 Report a bug](https://github.com/saekq/SaveBridge/issues/new?template=bug_report.md)** · **[💡 Request a feature](https://github.com/saekq/SaveBridge/issues/new?template=feature_request.md)**

<sub>If SaveBridge carried your progress somewhere new, a ⭐ helps others find it.</sub>

</div>
