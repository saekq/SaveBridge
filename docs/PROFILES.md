# Game profiles

SaveBridge moves any game's saves between layouts without knowing the game:
a layout is about folders, descriptors and containers, not about what the
game wrote inside them. A **game profile** adds what is known about one
game: its name, its title IDs on each platform, notes, whether its saves are
confirmed to work across platforms, and maps of its own save files for the
hex inspector.

One profile ships with SaveBridge (`profiles/gta6.json`). Yours live in the
`profiles` folder inside SaveBridge's own folder:

| System | Folder |
| --- | --- |
| Windows | `%LOCALAPPDATA%\SaveBridge\profiles` |
| Linux, Steam Deck | `~/.local/share/SaveBridge/profiles` |
| macOS | `~/.local/share/SaveBridge/profiles` |

(`SAVEBRIDGE_HOME` moves it. **Settings → Game profiles → Open profiles
folder** opens it.)

## The quick way: name a game

A save SaveBridge has no profile for is listed by its title ID
(`PPSA77821`, `4D7F0D1E`). Select it and choose **Name this game** under its
title. SaveBridge writes a profile with that name and the save's title ID or
package. Name the game's PlayStation copy and its Xbox copy the same, and
both IDs end up in one profile: the PlayStation save then knows its Xbox
title ID, so the wizard can suggest the right ScarlettPort folder.

## Writing one by hand

A profile is one JSON file, at most 64 KB. A full example:

```json
{
  "id": "driftwood-odyssey",
  "name": "Driftwood Odyssey",
  "ps": { "title_ids": ["PPSA77821"] },
  "xbox": { "title_id": "4D7F0D1E", "package": "SampleStudio.DriftwoodOdyssey_c8w4m2k6r9t1y" },
  "targets": ["scarlett", "anyps5"],
  "notes": "Chapter saves are SAVEDATA00-09; SAVEDATA99 holds settings.",
  "cross_platform": {
    "status": "confirmed",
    "note": "PS5 saves load in the Game Pass PC build (checked with version 1.4 on both)."
  },
  "fields": [
    { "file": "progress.sav", "at": 0, "size": 4, "type": "str", "name": "magic" },
    { "file": "progress.sav", "at": 4, "type": "u16", "name": "format version" },
    { "file": "progress.sav", "at": 8, "type": "u32", "name": "chapter" },
    { "file": "progress.sav", "at": 12, "type": "f32", "name": "completion", "note": "0.0 to 1.0" },
    { "file": "slot*.dat", "at": 0, "size": 32, "type": "bytes", "name": "header" }
  ]
}
```

| Key | Required | What it holds |
| --- | --- | --- |
| `id` | no | 1-64 lower-case letters, digits, `-` or `_`. Without it, the file name is the id. Must be unique. |
| `name` | yes | The game's name, 1-100 characters, shown everywhere instead of a title ID. |
| `ps.title_ids` | one of these three | PlayStation title IDs, like `PPSA77821` or `CUSA01234` (at most 32). |
| `xbox.title_id` | one of these three | The Xbox title ID: 8 hex digits, the folder name under ScarlettPort's `data`. |
| `xbox.package` | one of these three | The package family name the Xbox app stores the game's saves under. |
| `targets` | no | Layout ids this game is played through, like `["scarlett", "ps5-folder"]`. |
| `notes` | no | Up to 2000 characters, shown under **About <game>** in the details. |
| `cross_platform.status` | no | `"unverified"` (the default) or `"confirmed"`: someone loaded a save converted from the other platform in this game. |
| `cross_platform.note` | no | What was checked, and how. Shown in the wizard. |
| `fields` | no | Up to 256 field maps (below). |

`payloads` is reserved for the built-in profiles: it names a payload
recognizer compiled into SaveBridge.

### Field maps

Each entry labels a range of bytes in one of the game's own files. The hex
inspector highlights it and decodes the value under the cursor.

| Key | What it holds |
| --- | --- |
| `file` | The file's name, or its path inside the save; `*` matches any text and `?` one character. Letter case is ignored. |
| `at` | Byte offset from the start of the file. |
| `type` | `u8`, `u16`, `u32`, `u64`, `i32`, `i64`, `f32`, `f64` (little-endian), `str`, `utf16` or `bytes`. |
| `size` | Bytes covered, 1-4096. Taken from `type` for the number types; needed for `str`, `utf16` and `bytes`. |
| `name` | A label, up to 64 characters. |
| `note` | Optional, up to 200 characters. |

## Checking a profile

```text
savebridge profiles                       every profile, and any that were skipped, with why
savebridge profiles check my-game.json    one file, as SaveBridge will read it
```

A profile that does not pass is skipped, never half-used: the window lists
it under **Settings → Game profiles** with the reason, and the rest keep
working.

## How a save finds its profile

Your profiles are asked first, then the built-in ones. A save belongs to a
profile when its PlayStation title ID is in `ps.title_ids`, its Xbox title
ID is `xbox.title_id`, or its package starts with `xbox.package`.

## Sharing profiles

Profiles hold names, IDs and notes, never save data or keys, so they are
safe to share. If you confirm that a game's saves work across platforms,
please open an issue or a pull request with its profile.
