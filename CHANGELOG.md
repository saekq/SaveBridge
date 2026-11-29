# Changelog

All notable changes to SaveBridge. Versions follow [Semantic Versioning](https://semver.org).

## [0.2.0] - 2026-11-29

### Highlights

- **Linux, Steam Deck and macOS downloads.** Releases now carry a static Linux build that also runs on the Steam Deck in desktop mode, and a universal macOS build (Apple silicon and Intel), next to Windows.
- **Finds saves inside Proton, Wine and CrossOver.** On Linux, the Steam Deck and macOS, SaveBridge looks inside every Proton (Steam), Wine, Lutris, Heroic, Bottles, CrossOver and Whisky prefix, where Windows compatibility layers keep their saves, and shows which game or bottle each save came from.
- **Name any game.** A save SaveBridge has no profile for shows its title ID with a **Name this game** link. Give the PlayStation and Xbox copies the same name and each knows the other's title ID, so the wizard can suggest the right ScarlettPort folder. Names live in game profiles: JSON files anyone can write and share ([docs/PROFILES.md](docs/PROFILES.md)), with title IDs, notes, whether cross-platform saves are confirmed to work, and field maps the hex inspector highlights.
- **No more PowerShell.** The folder dialog and remembered keys now call Windows directly (`IFileOpenDialog` and DPAPI) instead of a hidden PowerShell with `-ExecutionPolicy Bypass`. Keys remembered by 0.1.0 still open.
- **A real progress bar.** The convert step shows the bytes written as they are written (and the command line does too on a terminal), instead of a 150 ms-per-step animation.

### Fixed

- A plain-files, XCL or gta6rt write cut off part-way (a full drive, a pulled cable, an error) could leave a save half old and half new. Each file is now written under a temporary name and renamed into place only when all of them are on the drive. A new test cuts every writer off at six points and checks that every save still reads back whole.
- A power cut between the two renames of a PS5 or AnyPS5 save swap could leave the save under a hidden name. The next conversion puts the previous save back first and says so (`WRITE_RECOVERED`).
- A request that hit an internal error left the window's local server one connection short; after 64 of them the window stopped responding. Such a request now answers with `INTERNAL`, and nothing is lost.
- An SBIF export that crashed stayed "running" for ever; it now fails with `INTERNAL`.
- For a PS5 save of a game without a profile, the wizard suggested a ScarlettPort folder named after GTA VI's title ID. It now suggests none and says how to get one.
- Text in the window now has at least 4.5:1 contrast in both themes (WCAG 2.2 AA): the secondary and dimmed text colors were too faint (about 3:1), and so were green, red and amber labels in the light theme. Highlighted bytes in the hex view stay readable, and the selected byte keeps its colors inside a highlighted field.
- Screen readers now hear a name for the search-depth field and for the command palette's list of results.
- On macOS, a lock left by a SaveBridge that crashed was honoured for 30 minutes; SaveBridge now sees that its process is gone.

### Safer

- On Windows, SaveBridge refuses to replace a save that the game or another program still has open (`TARGET_IN_USE`, naming the file), instead of writing under a running game. The review step shows it before you start.
- Files that are OneDrive "online-only" placeholders are flagged in the checks and in the review (`CLOUD_PLACEHOLDER`): reading them makes Windows download them first.
- A busy folder now says who holds it: the window or the command line, its process ID, when it started and what it is converting.
- Before the first conversion, the review says once what moving a save cannot carry over: online games may treat a moved save as tampering, trophies and achievements stay where they were earned, and some games check ownership or version inside their own data.
- Staged files are flushed to the drive, and renames are synced on Linux and macOS, so a power cut cannot bring back a half-written file.

### New

- `savebridge profiles` lists the game profiles (built-in and yours) and any that were skipped, with the reason; `savebridge profiles check <file>` checks one you wrote.
- Game profiles can mark a game's cross-platform saves as confirmed; the wizard then shows that as information instead of a warning.
- On Windows, `savebridge selftest` also checks the folder dialog's plumbing (without showing it) and a DPAPI round trip.
- Release downloads come with `SHA256SUMS.txt` and GitHub build attestations: `gh attestation verify <file> --repo saekq/SaveBridge` shows which workflow built a file from which commit.
- `tests/ui/a11y.py` checks names, roles, contrast and keyboard reach of every control in both themes, from Chrome's accessibility tree.
- CI tests on macOS as well as Windows and Ubuntu.

### Known limits

- Builds are not code-signed yet, so Windows SmartScreen and macOS Gatekeeper may warn on first run. Check the download against `SHA256SUMS.txt` or its attestation.
- No one has run the window with NVDA, JAWS or Narrator yet; the automated checks cover names, roles, contrast and keyboard reach.
- Encrypted PS5 save images still need keys from your own console; SaveBridge ships none.
- Checks a game makes inside its own data (account binding, version gates, checksums) are out of reach; that is why a moved save is "unverified" until someone confirms it in a profile.

## [0.1.0] - 2026-11-28

First release: ten save layouts (PS5 save folders and encrypted images, AnyPS5, Xbox Game Pass for PC, ScarlettPort, Leonida D3D12, XCL, the Leonida runtime, plain files and SBIF), conversion with backup and read-back verification, the Library, conversion wizard and Expert workspace, English, Spanish and Hungarian, and the command line.

[0.2.0]: https://github.com/saekq/SaveBridge/compare/a721ddd...v0.2.0
[0.1.0]: https://github.com/saekq/SaveBridge/commits/a721ddd
