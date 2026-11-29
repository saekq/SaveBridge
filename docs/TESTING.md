# Testing

Everything below runs on synthetic saves made by the tests themselves: no
game data and no console keys. Tests write only under
`%TEMP%\savebridge-tests` (`/tmp/savebridge-tests` elsewhere); the helper
that removes test folders refuses any path outside it.

## 1. Rust tests

```powershell
cargo test
```

`savebridge-core` (unit tests in each module, plus `tests/reference_names.rs`):

- crypto: SHA-256, HMAC-SHA256, AES-128, CBC and XTS against published
  vectors (XTS: IEEE 1619; it was also compared with OpenSSL);
- container and file names against `tests/fixtures/reference_names.json`,
  which Leonida's own `leonida_saves.py` and `saves.py` produced
  (`tests/reference/gen_names.py`);
- every layout: write, read back, same content hash; refusal to replace
  without `overwrite`; staged writes; the runtime's leftovers ignored;
- the Game Pass store's write rules (fresh GUIDs, manifest before index,
  FILETIME forward, ETag kept, conflicts refused);
- PlayStation: PSF round trips, keystone digests, sealed keys, and PFS images
  built and read back (plain, signed, and encrypted with a test key, which a
  wrong key or no key must fail to open);
- the conversion pipeline: mapping, backups made before anything is
  replaced (and not when the target check fails first), restore, verify.

`savebridge-core` also has `tests/adversarial.rs`: hostile inputs that must
fail cleanly (corrupted saves from every layout, hostile PS5 images, noise
into every binary parser, hostile names into every writer, two writes into
one folder at once, every writer cut off part-way as a full drive would cut
it, a power cut between the two renames of a slot swap, a busy folder that
must say who holds it, and, on Windows, a save the game still has open).
It runs a short pass by default; the long fuzz is

```powershell
$env:SB_FUZZ_ITERS = 2500; cargo test -p savebridge-core --test adversarial
```

What it found and what changed is in [SECURITY-REVIEW.md](SECURITY-REVIEW.md).
Writers also take a short-lived lock file in `%TEMP%\savebridge-locks-<user>`
while they write (see the review's finding 6); it is removed when the write
ends.

`savebridge` (`crates/savebridge/tests/server.rs`) starts the window's server
on a free port and drives it over sockets: the session key, `Host` and
`Origin` checks, the page's content security policy, then scan, inspect, hex,
preview, convert, a refused and an accepted replacement with its backup, SBIF
export, a dropped folder (including an upload path with `..`, which must be
refused), naming a game and a field map from its profile in the hex view,
the bytes-written progress, and the Key Manager returning fingerprints,
never key values.

`savebridge-core` (`tests/profiles.rs`) checks game profiles from the
profiles folder (a broken and an oversized file are skipped with a reason),
naming a game's PlayStation and Xbox copies into one profile, a profile that
confirms cross-platform saves, and finding a save inside a Wine prefix.

On Windows only, `crates/savebridge/tests/windows.rs` checks the folder
dialog's plumbing without showing it, a DPAPI round trip, and that keys
remembered by 0.1.0 (through PowerShell) still open.

## 2. Self-test of a build

```powershell
target\release\savebridge.exe selftest
```

The crypto known-answer tests, inside the program you ship (on Windows also
the folder dialog's plumbing and a DPAPI round trip). The window runs the
same from **Expert > Self-test**.

## 3. Cross-check with the layers' own tools

Needs Python 3 and Leonida's `tools` folder (in this repository's `.help`
folder: `.help\mandy-main\tools`).

```powershell
python -I tests\reference\xcheck.py --savebridge target\release\savebridge.exe --tools .help\mandy-main\tools
```

It builds synthetic saves, converts them with the command line into every
layout, and has Leonida's Python read or write the same saves:

- `leonida_saves.scan()` reads SaveBridge's ScarlettPort and Leonida D3D12
  output;
- `victory_saves.convert()` turns SaveBridge's ScarlettPort output into
  gta6rt's layout, which SaveBridge reads back to the same content hash;
- `saves.py import --with-packed` writes gta6rt's layout from loose files,
  and SaveBridge's own gta6rt output must match it byte for byte;
- every layout round-trips to the same content hash, and PS5 folder → SBIF →
  PS5 folder gives identical files.

`--keep` leaves the work folder for a look.

## 4. The window in a real browser

Needs Python 3 with Playwright (`pip install playwright`, then
`python -m playwright install chromium`, or pass `--chrome` with an
installed Chrome or Edge).

```powershell
# a throwaway "PC": ScarlettPort data, an Xbox store, a Downloads folder with
# a PS5 export, a raw encrypted image and loose GTA VI-style files
python -I tests\ui\make_fixtures.py --savebridge target\release\savebridge.exe --out C:\Temp\sb-ui

$env:LOCALAPPDATA = "C:\Temp\sb-ui\LocalAppData"
$env:SAVEBRIDGE_HOME = "C:\Temp\sb-ui\SaveBridgeHome"
$env:SAVEBRIDGE_URL_FILE = "C:\Temp\sb-ui\url.txt"
Start-Process target\release\savebridge.exe -ArgumentList "gui","--no-open","--port","47821"

python -I tests\ui\smoke.py --url (Get-Content C:\Temp\sb-ui\url.txt) --shots C:\Temp\sb-ui\shots `
    --chrome "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
```

Set those variables only in that PowerShell window: they point SaveBridge,
and anything else started from it, at the throwaway folder.

The smoke test opens the library, a save's details, the hex view, all three
wizard steps with a real conversion (the one-time "Before you move a save"
notice, and the bytes written), a second run that has to be confirmed and is
backed up, naming a game SaveBridge has no profile for, an encrypted image
with no key and then with a wrong key, Key Manager, Backups, Settings, the
built-in folder browser (skipped on Windows, where **Add saves** opens the
system's folder dialog), the self-test, Spanish and Hungarian, a batch
selection, dark theme and a narrow window. It fails on any console error,
failed request or stray `null` on screen, and repeats the API security
checks from outside. The screenshots land in `--shots`.

With the same window still open, the accessibility check:

```powershell
python -I tests\ui\a11y.py --url (Get-Content C:\Temp\sb-ui\url.txt) `
    --chrome "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"
```

It reads Chrome's accessibility tree (what NVDA and Narrator read) on the
library, the details, both wizard steps, Settings, the name-a-game dialog,
Keys, the command palette, the Expert workspace and Backups, in the dark and
the light theme, and fails on a control
or dialog without a name, a clickable element Tab can't reach, a duplicate id,
or text under 4.5:1 contrast (3:1 for large text). It doesn't replace a
person using a screen reader.

## 5. Strings

```powershell
target\release\savebridge.exe errors --json | node tests\ui\check_strings.mjs
```

Every string the window uses exists in English, Spanish and Hungarian, every
language has the same keys, and every error code has a Spanish and a
Hungarian text.

## 6. Attacks on the window's server

With a build running (`savebridge gui --no-open` prints its address):

```powershell
python -I tests/attack/http_attacks.py "http://127.0.0.1:PORT/#t=KEY"
```

It sends request lines with no end, holds hundreds of idle connections,
trickles a request one byte at a time, tries wrong keys, asks raw hex for
private files and sends a huge `Content-Length`; every attack must leave the
server answering. Pass the server's process id as a second argument on Linux
to check memory and threads too.
