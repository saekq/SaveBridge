# Security and robustness review

This review covers the build of 28 November 2026. Every finding below was
fixed. Findings marked *reproduced* failed a test before the fix; findings
marked *review* came from reading the code. Regression tests:

- findings 1 to 3, 6 to 9 and 11 run with `cargo test`
  (`crates/savebridge-core/tests/adversarial.rs`);
- findings 4, 5 and 10 run against a live window server with
  `tests/attack/http_attacks.py`;
- findings 12 and 13 have no automated test yet: 12 needs a person at the
  window, and 13 needs a Windows PC.

## How it was tested

| Attack | Where | Size of the run |
|---|---|---|
| Valid saves from every layout, corrupted at random: bit flips, extreme length fields, truncation, spliced chunks, deleted files, files replaced by folders, JSON with hostile numbers, paths and nesting | `crates/savebridge-core/tests/adversarial.rs`, `corrupted_saves_never_panic` | 25,000 corrupted save trees over 10 layouts (`SB_FUZZ_ITERS=2500`) |
| PS5 save images with hostile tables | `pfs_*` tests | 10,000 random images and 6 targeted ones |
| Binary parsers fed noise: PSF, wgs index and manifests, versioned manifests, AnyPS5 params, keystones, sealed keys, PFS headers, RAGE payloads, JSON | `small_parsers_survive_noise` | 200,000 inputs |
| Writers given 35 hostile names, as save names and as file names, plus 5 pairs of names that are one file on Windows | `writers_refuse_or_neutralise_hostile_names` | 640 writes: 212 refused, 428 written and then checked |
| Two writes into one folder at the same moment | `concurrent_writes_leave_one_complete_save` | 6 rounds for each of 8 writers |
| A save converted onto itself; folders that link back to themselves | `converting_a_save_onto_itself_keeps_it`, `link_loops_do_not_recurse_forever` | every writer |
| The window's local server: request lines with no end, idle connections, slow senders, wrong keys, raw reads of private files, huge bodies | `tests/attack/http_attacks.py` | 11 attacks against a running build |

A test fails on any of these:

- a panic;
- a single allocation over 256 MB caused by a small input;
- a file written outside the target folder;
- a name that Windows refuses, rewrites or opens as a device;
- a write that reports success but loses data;
- a read that pulls in a file from outside the save.

## Findings

### Crashes and denial of service

1. **A PS5 save image could close the app** (reproduced). An unencrypted `sdimg_` image with a file size of 1 TB in one inode made SaveBridge ask for 1 TB of memory, and the process aborted. A scan finds such files on its own, so one bad file in a scanned folder closed the window at every start.
   - *Cause:* the reader sized its buffer from the inode's size field before comparing that field with the image.
   - *Fix:* a file is refused when it claims more bytes than its blocks hold, or more than the image itself.
2. **Block counts from the image were trusted** (reproduced). An inode could claim 4 billion contiguous blocks when the header's block count was forged to match. Listing them took 16 GB.
   - *Fix:* block counts are bounded by the image's real length, and block runs that would wrap past block 2³² are refused.
3. **The inode table count was trusted** (reproduced). A 40 KB image that declared 16 million inodes made the reader reserve 1.7 GB up front.
   - *Fix:* the table must fit in the image before anything is sized from it.
4. **The local server could be made to run out of memory** (*review*). A request line or header line with no line end was read until memory ran out. Any local program could do this without the session key.
   - *Fix:* header lines stop at 64 KB.
5. **The local server could be tied up** (*review*). A client sending one byte every few seconds held its connection forever, and every connection got its own thread.
   - *Fix:* the first byte must arrive within 3 s and the whole request head within 10 s; at most 64 connections are served at once.
   - *Confirmed by the attack script:* a slow sender is cut off after 10 s, 400 idle sockets hold at most 64 threads for 3 s, and the window keeps answering.

### Data loss

6. **Two conversions into one folder destroyed the save** (reproduced). The window and the command line, or two windows, could write into the same target at the same moment. Each staged, swapped and pruned the other's files.
   - *Results:* a PS5 folder ended up empty even though both writes reported success. XCL, loose and Leonida targets held half of each save. A Game Pass store was emptied.
   - *Fix:* a writer takes a lock named after the target folder; a second writer gets `TARGET_BUSY`. The lock file lives in the system's temporary folder, so nothing extra lands in the save.
   - A lock left by a SaveBridge that crashed is taken over at once. On Windows the lock file stays open, exclusively, for as long as its conversion runs, and Windows closes it when the process ends, crash or not. On Linux the lock records its process, and a process that has gone, or is no longer SaveBridge, doesn't hold it. Only where neither can be checked (macOS) does a lock count as left behind after 30 minutes.
   - The first versions of this lock had three faults of their own, all caught before release:
     - A lock that had just been created could be judged stale before its text was written; the concurrency test caught this.
     - A crash left the folder refused for 30 minutes; a review caught that.
     - On Windows, asking `tasklist` whether the old process still ran didn't work on the CI machines, so Windows now relies on the open file instead; the Windows CI run caught that.
7. **Two file names could be one file** (reproduced).
   - `a/b` and `a\b` in one save wrote the same file, on every system. The second file replaced the first, and the write reported success.
   - On Windows, `Save.dat` and `save.dat`, `a` and `a.`, and `dir/f` and `DIR/f` are also one file each.
   - *Fix:* PS5 folder, AnyPS5 and Leonida writers refuse such pairs with `NAME_COLLISION` and name both files. The wizard's rename step can map one of them.
8. **Device and trailing-dot names were written as they were** (reproduced, against a model of Windows naming rules). PS5 folder, AnyPS5 and Leonida targets wrote names such as `CON`, `nul`, `Aux.txt`, `COM1`, `LPT9.dat`, `COM¹`, `CONIN$`, `CONOUT$`, `trail.` and `dots...` unchanged.
   - On Windows these names open a device, so the data goes nowhere, or the name is silently rewritten.
   - *Fix:* one rule set (`names::windows_name_problem`) refuses them with the reason.
   - Layouts that encode names (XCL, loose) or hash them (ScarlettPort, Leonida D3D12, Game Pass) were already safe, and their encodings are unchanged.

### Reading outside a save

9. **A loose-files index could reach outside its save** (reproduced). `savebridge-loose.json` names a folder for each container. A folder of `..` or an absolute path made SaveBridge read files from outside the save, such as a private document.
   - Exporting that save to SBIF would then have packed the file into a file meant for sharing.
   - *Fix:* index folders must stay inside the save, or the index is refused.
10. **Raw hex reads were open to any file** (*review*). The Expert view's raw mode read any path it was given, behind the session key. A script that got the key (no such path is known) could have read any file the user can.
    - *Fix:* raw mode only opens PS5 save images (`sdimg_*`). Everything else is read through its save.
11. **The hex view read a whole blob for every page** (*review*). Paging through a 2 GB blob read 2 GB per 4 KB page, so the window froze and memory jumped.
    - *Fix:* a page is read alone, and the summary uses only the first megabyte.

### Window

12. **Rows moved while checks finished** (*review*). Under the default sort (needs attention first), every finished check re-sorted the library. A row could move away under the pointer, so a double-click could open the wizard on another save.
    - *Fix:* rows stay put until the last check is in, and never move while the pointer is over the list.
13. **Show in Explorer and commas** (*review*, Windows only, not run here). Explorer splits its arguments at commas. A path such as `D:\Saves\GTA,old\SLOT0` would have opened another folder.
    - *Fix:* the path is passed quoted, without a `\\?\` prefix.

## What was checked and found sound

- **No embedded keys.** `savebridge selftest` lists the only constants in the crypto, which are public test vectors.
- **No outbound connections.** The window's server listens on `127.0.0.1` only, and no code opens a connection out.
- **Every API call needs the session key**, compared in constant time. Requests with another `Host` or `Origin` are refused, which blocks DNS rebinding and cross-site requests.
- **The page cannot run injected script.** The CSP allows only the app's own scripts, and text from disk is always inserted as text.
- **Dropped files stay in their import folder.** Upload paths are joined safely, and `..` is refused.
- **JSON nesting is capped at 256.** 200,000 levels fail cleanly on a 1 MB stack.
- **Directory walks do not follow links**, so link loops end.

## 0.2.0: what changed after this review

- **No PowerShell.** The folder dialog (`IFileOpenDialog`) and remembered keys (`CryptProtectData`, `CryptUnprotectData`) are called directly. That needs `unsafe` code, all of it in `crates/savebridge/src/win.rs`: documented signatures only, every pointer Windows returns is released before the function returns, and the decrypted copy is overwritten before its memory is freed. `savebridge selftest` and the Windows CI tests check the dialog's interface slots (without showing it) and a DPAPI round trip, and that keys remembered through PowerShell by 0.1.0 still open. SaveBridge now starts only Edge or Chrome (the window) and Explorer (Show in Explorer).
- **A crashing request no longer costs a connection.** A panic in a request handler used to end its thread before the connection count was given back; 64 of them would have locked the window out of its own server. The handler now runs under `catch_unwind` and answers `INTERNAL`, and the count is returned by a guard whatever happens. SBIF exports got the same treatment.
- **Writes cut off part-way.** A new test cuts every writer off at six points (as a full drive would) and checks that every save reads back whole: entirely the old version or entirely the new one. Plain files, XCL and gta6rt failed it (a save could end up half old, half new). They now write every file under a temporary name first and rename them into place only when all are on the drive. A power cut between the two renames of a PS5 or AnyPS5 slot swap is put right by the next write (`WRITE_RECOVERED`), and renames are synced to the drive on Linux and macOS.
- **Open files.** On Windows, a file the game (or anything else) still has open stops the write with `TARGET_IN_USE` before anything is backed up or replaced; a CI test holds a file open and checks this.
- **OneDrive placeholders** are flagged (`CLOUD_PLACEHOLDER`) from their attributes, without reading them.
- **Busy folders** say who holds them (window or command line, process ID, start time, source). The lock file is readable, but not writable or deletable, by others while it is held.
- **Game profiles** from the profiles folder are untrusted input: at most 500 files of 64 KB, every field checked (ids, title IDs, lengths, field-map offsets and sizes), and a bad file is skipped with its reason, never half-used.
- **Prefix discovery** on Linux and macOS reads only folder names, Steam's `libraryfolders.vdf` and `appmanifest_*.acf` (at most 1 MB each) and Whisky's `Metadata.plist`, and visits at most 400 prefixes.

## Known limits

- **Local programs can still slow the window.** A program on the same PC that keeps reopening idle connections can delay it, but no longer exhaust memory or threads. Programs running as the same user can read the same files as SaveBridge anyway.
- **Some Windows behaviour is still only tested in CI or by reading the code:** folders with per-directory case sensitivity (names that differ only by case are refused either way), antivirus locks (short ones are retried), and the folder dialog itself, which CI cannot click.
- **Not code-signed.** Releases come with SHA-256 sums and GitHub build attestations instead.
