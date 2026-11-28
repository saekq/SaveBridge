# Third-party notices

SaveBridge's own code is under the [MIT License](LICENSE). It uses no
third-party code libraries: the Rust crates use the standard library only.
These parts come from others.

## Fonts

The window embeds two fonts. Both are under the
[SIL Open Font License, Version 1.1](https://openfontlicense.org), and their
full license texts ship beside them.

| Font | Copyright | License text |
| --- | --- | --- |
| Inter | Copyright 2016 The Inter Project Authors ([rsms/inter](https://github.com/rsms/inter)) | [ui/fonts/Inter-OFL.txt](ui/fonts/Inter-OFL.txt) |
| Plus Jakarta Sans | Copyright 2020 The Plus Jakarta Sans Project Authors ([tokotype/PlusJakartaSans](https://github.com/tokotype/PlusJakartaSans)) | [ui/fonts/PlusJakartaSans-OFL.txt](ui/fonts/PlusJakartaSans-OFL.txt) |

The fonts are included unmodified, as WOFF2 files, and are not sold on their
own.

## Format knowledge

SaveBridge's readers and writers are its own implementations. What they know
about each layout was learned from the public documentation and source of the
projects that define those layouts (AnyPS5, ScarlettPort, Leonida and the
GamePassStorage format notes); no code from those projects is included.
`crates/savebridge-core/tests/fixtures/reference_names.json` holds names that
Leonida's own tools produced, so that SaveBridge's naming can be checked
against them. [docs/FORMATS.md](docs/FORMATS.md) says where each piece of
knowledge came from.

## Design

The window's visual style takes its cues from NothiToolkit by Nothi Labs. No
NothiToolkit code, artwork or icons are included; the CSS, the script and the
icons are SaveBridge's own.

## Trademarks

PlayStation, PS4, PS5, Xbox, Game Pass, Windows and Grand Theft Auto are
trademarks of their respective owners. SaveBridge is an independent project
and is not affiliated with or endorsed by Sony Interactive Entertainment,
Microsoft, Rockstar Games, Take-Two Interactive or the authors of the
compatibility layers it supports.
