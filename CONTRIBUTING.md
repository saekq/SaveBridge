# Contributing to SaveBridge

Thanks for helping. SaveBridge handles people's only copy of a hundred hours
of play, so the bar is simple: every change keeps their saves safe, and proves
it with a test.

## Ground rules

1. **No keys, ever.** No console or vendor keys, key material, or files that
   contain them (`keys.json`, `crypto_vault.bin` and friends are ignored by
   git for a reason). Tests use synthetic keys made up for the test.
2. **No new dependencies.** The crates use the Rust standard library only, so
   `cargo build` works offline and every line that parses a save is here to
   read. A change that needs a crate needs a discussion first.
3. **No network.** SaveBridge doesn't connect anywhere, and stays that way.
4. **Never edit a game's own bytes.** Layouts, names and descriptors change;
   payloads are copied exactly.
5. **Plain words for people.** Messages say what happened and what to do
   next, in the user's terms, not the code's.

## Getting set up

```powershell
git clone https://github.com/<you>/SaveBridge.git
cd SaveBridge
cargo build
cargo test --workspace
```

Windows is the main platform; the engine and its tests also run on Linux and
macOS.

## The workflow

1. Fork the repository and create a branch: `git checkout -b feature/your-idea`.
2. Make the change, with a test that fails without it.
3. Run the checks below.
4. Push the branch and open a pull request. Say what changed, why, and how
   you tested it.

## Checks to run

| Check | Command | When |
| --- | --- | --- |
| Unit, integration and hostile-input tests | `cargo test --workspace` | Every change |
| Every UI string in every language | `cargo run --bin savebridge -- errors --json \| node tests/ui/check_strings.mjs` | UI or error-code changes |
| Long fuzz | set `SB_FUZZ_ITERS=2500`, then `cargo test -p savebridge-core --test adversarial` | Parser or writer changes |
| Window smoke test | `tests/ui/smoke.py` (Playwright and Chrome) | UI changes |
| Accessibility | `tests/ui/a11y.py` (names, keyboard reach, 4.5:1 contrast, both themes) | UI changes |
| Attacks on the window's server | `tests/attack/http_attacks.py` | Server changes |
| Cross-check with Leonida's tools | `tests/reference/xcheck.py` | Naming changes |

[docs/TESTING.md](docs/TESTING.md) explains each one.

## Good first contributions

- **A game profile.** Profiles are data ([docs/PROFILES.md](docs/PROFILES.md)):
  the game's title IDs and packages, field maps of its save files, and, once
  you have loaded a converted save in the other platform's build, a
  `"confirmed"` cross-platform note saying how you checked it. Check it with
  `savebridge profiles check <file>`.
- **A translation.** In `ui/i18n.js`, copy the `en` table and translate it,
  add the `formats`, `errors` and `checks` entries, then add the language to
  `tables` and `LANGS`, to the language filter in
  `crates/savebridge/src/settings.rs`, and to `loc()` in `ui/app.js` for dates
  and numbers. `check_strings.mjs` tells you what's missing.
- **A sharper error message**, or a missing suggestion in
  `crates/savebridge-core/src/error.rs`.
- **Another hostile-input test** in
  `crates/savebridge-core/tests/adversarial.rs`.

## Adding a layout

Implement the `Format` trait in `crates/savebridge-core/src/formats/`,
register it in `formats/mod.rs`, and add:

- a round-trip test (write, read back, compare);
- the layout to the hostile-name and corruption tests in `adversarial.rs`;
- a section in [docs/FORMATS.md](docs/FORMATS.md) saying where each fact
  about the layout comes from and how sure it is.

## Reporting bugs and security problems

Bugs and ideas go in [issues](https://github.com/saekq/SaveBridge/issues).
Security problems go privately, as [SECURITY.md](SECURITY.md) explains.

By contributing, you agree that your contribution is released under the
[MIT License](LICENSE).
