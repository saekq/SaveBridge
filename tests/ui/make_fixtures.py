"""Builds a throwaway PC for trying SaveBridge's window: synthetic saves
(no game data, no keys) in the places SaveBridge looks.

    python -I tests/ui/make_fixtures.py --savebridge target/release/savebridge --out <empty folder>

Prints the environment variables to start SaveBridge with, as JSON:
LOCALAPPDATA (ScarlettPort, Xbox app store), SAVEBRIDGE_HOME (settings
with a watched "Downloads" folder) and the folders it made.
"""
import argparse
import json
import os
import struct
import subprocess
import sys


def asav(kind, title, slot, payload=b"\0" * 16):
    d = bytearray(0x170)
    d[0:4] = b"ASAV"
    struct.pack_into("<IIIII", d, 4, 1, kind, 1, 0, 0x170)
    struct.pack_into("<I", d, 0x1C, 0x170 + len(payload))
    struct.pack_into("<Q", d, 0x20, 1_764_000_000)
    t = title.encode("utf-16-le")[:254]
    d[0x28:0x28 + len(t)] = t
    s = slot.encode("ascii")[:55]
    d[0x128:0x128 + len(s)] = s
    return bytes(d) + payload


def slayer(name, inner):
    n = name.encode("ascii")
    return b"SLAYER1\0" + struct.pack("<II", 1, len(n)) + n + struct.pack("<Q", len(inner)) + inner


def jsav(blocks):
    """A JSAV v3 story save with every block a code block, in the framing
    Leonida's tools/saves.py build_jsav() writes (20-byte index entries)."""
    align = lambda n: (n + 15) // 16 * 16  # noqa: E731
    body_off = align(16 + 20 * len(blocks))
    body = bytearray(b'{"CodeSaveBlocks":[\r\n')
    offs = []
    for b in blocks:
        offs.append(body_off + len(body))
        body += b + b",\r\n"
    body[-3:] = b""
    body += b'],\r\n"ScriptSaveBlocks":[\r\n]\r\n}'
    out = bytearray(struct.pack("<4sIII", b"JSAV", 3, len(blocks), 0))
    for i, (o, b) in enumerate(zip(offs, blocks)):
        out += struct.pack("<IIIII", 0xA + i, 1, 0, o, len(b))
    out += b"\0" * (body_off - len(out)) + body
    out += b"\0" * (align(len(out)) - len(out))
    return bytes(out)


def pfs_header(seed):
    h = bytearray(0x380)
    struct.pack_into("<QQQ", h, 0, 1, 20_130_315, 0)
    struct.pack_into("<H", h, 0x1C, 0x1 | 0x4)  # signed, encrypted
    struct.pack_into("<IIQQQQQ", h, 0x20, 0x10000, 0, 16, 8, 6, 1, 0)
    h[0x370:0x380] = seed
    return bytes(h)


def sb(exe, env, *args):
    p = subprocess.run([exe, *args, "--json"], capture_output=True, text=True, env=env, encoding="utf-8")
    if p.returncode != 0:
        sys.exit(f"savebridge {' '.join(args)} failed:\n{p.stdout}\n{p.stderr}")
    return json.loads(p.stdout)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--savebridge", required=True)
    ap.add_argument("--out", required=True)
    a = ap.parse_args()
    w = os.path.abspath(a.out)
    exe = os.path.abspath(a.savebridge)
    lad = os.path.join(w, "LocalAppData")
    home = os.path.join(w, "SaveBridgeHome")
    downloads = os.path.join(w, "Downloads")
    for d in (lad, home, downloads):
        os.makedirs(d, exist_ok=True)
    env = dict(os.environ, LOCALAPPDATA=lad, SAVEBRIDGE_HOME=home, SAVEBRIDGE_QUIET="1")
    for k in ("SCARLETT_DATA_DIR", "LEONIDA_DATA_DIR", "LEONIDA_SAVE_DIR", "XCL_DATA_ROOT"):
        env.pop(k, None)

    # a GTA VI save as loose files: a story slot and the profile
    loose = os.path.join(w, "work", "gta6-loose")
    story = os.path.join(loose, "story")
    os.makedirs(story, exist_ok=True)
    blocks = [b'{"$0x00000001":{"$0x0000000a":{"$x":1.000000}}}', b'{"$0x00000002":{"$0x0000000b":{"$v":3}}}']
    open(os.path.join(story, "SLOT0"), "wb").write(jsav(blocks))
    open(os.path.join(story, "chives.dat"), "wb").write(slayer("SLOT0", asav(1, "Vice City Beach, 34%", "SLOT0", os.urandom(4096))))
    profile = os.path.join(loose, "profile")
    os.makedirs(profile, exist_ok=True)
    open(os.path.join(profile, "Player"), "wb").write(asav(3, "Player", "Player", b"\x0a\0\0\0\x03\0\0\0" + b"\0" * 1636))

    # 1. a PS5 save-manager export in Downloads (decrypted folder with param.sfo)
    ps5_out = os.path.join(downloads, "PS5 export")
    sb(exe, env, "convert", "--source", story, "--target", "ps5-folder", "--out", ps5_out, "--opt", "title_id=PPSA01234", "--rename", "story=SAVEDATA00", "--no-backup")
    sb(exe, env, "convert", "--source", profile, "--target", "ps5-folder", "--out", ps5_out, "--opt", "title_id=PPSA01234", "--rename", "profile=SAVEDATA01", "--no-backup")
    ps5_src = os.path.join(ps5_out, "PPSA01234", "SAVEDATA00")

    # 2. a raw, still-encrypted PS5 image (header only; needs the owner's keys)
    raw = os.path.join(downloads, "PS5 raw", "PPSA01234")
    os.makedirs(raw, exist_ok=True)
    with open(os.path.join(raw, "sdimg_SAVEDATA00"), "wb") as f:
        f.write(pfs_header(bytes(range(16))))
        f.write(os.urandom(0x10000 * 2 - 0x380))

    # 3. ScarlettPort already has a save for the title
    scarlett = os.path.join(lad, "ScarlettPort", "data", "7952987A", "saves")
    sb(exe, env, "convert", "--source", ps5_src, "--target", "scarlett", "--out", scarlett, "--no-backup")

    # 4. the Xbox app's store for the game (Game Pass PC)
    store = os.path.join(lad, "Packages", "TakeTwoInteractive.GTAVI_8wekyb3d8bbwe", "SystemAppData", "wgs", "0009000000000001_0000000000000000000000007952987A")
    sb(exe, env, "convert", "--source", ps5_src, "--target", "wgs", "--out", store, "--opt", "package=TakeTwoInteractive.GTAVI_8wekyb3d8bbwe!App", "--no-backup")

    # 5. the loose files themselves, in Downloads too
    loose_dl = os.path.join(downloads, "gta6 loose files")
    sb(exe, env, "convert", "--source", loose, "--target", "loose", "--out", loose_dl, "--no-backup")

    settings = {"language": "en", "watch_folders": [downloads], "anyps5_games": [], "scan_depth": 4, "theme": "dark"}
    with open(os.path.join(home, "settings.json"), "w", encoding="utf-8") as f:
        json.dump(settings, f, indent=2)
    print(json.dumps({"LOCALAPPDATA": lad, "SAVEBRIDGE_HOME": home, "downloads": downloads, "ps5_export": ps5_src, "scarlett": scarlett, "wgs_store": store}, indent=2))


if __name__ == "__main__":
    main()
