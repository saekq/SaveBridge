"""Cross-check SaveBridge's output with the compatibility layers' own tools.

Builds synthetic saves (no game data), converts them with the savebridge
command line into every layout, and has Leonida's own Python tools read the
results:

  * tools/leonida_saves.py scan()       reads the versioned layout (ScarlettPort / Leonida D3D12)
  * tools/victory_saves.py convert()    turns that layout into gta6rt's, which SaveBridge reads back
  * tools/saves.py import               writes gta6rt's layout from loose files, compared file by file

    python -I tests/reference/xcheck.py --savebridge target/release/savebridge --tools .help/mandy-main/tools

Exit status 0 when every check passes.
"""
import argparse
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile

ok_count = 0
fail_count = 0


def check(cond, what, detail=""):
    global ok_count, fail_count
    if cond:
        ok_count += 1
        print(f"PASS  {what}")
    else:
        fail_count += 1
        print(f"FAIL  {what}  {detail}")


def run(sb, *args):
    p = subprocess.run([sb, *args, "--json"], capture_output=True, text=True, encoding="utf-8")
    try:
        out = json.loads(p.stdout) if p.stdout.strip() else {}
    except json.JSONDecodeError:
        out = {"raw": p.stdout}
    return p.returncode, out, p.stderr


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


def files_under(root):
    out = {}
    for dirpath, _, files in os.walk(root):
        for f in files:
            p = os.path.join(dirpath, f)
            out[os.path.relpath(p, root).replace(os.sep, "/")] = open(p, "rb").read()
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--savebridge", required=True)
    ap.add_argument("--tools", required=True, help="Leonida's tools folder (mandy-main/tools)")
    ap.add_argument("--keep", action="store_true")
    a = ap.parse_args()
    sys.path.insert(0, os.path.abspath(a.tools))
    import leonida_saves as L  # noqa: E402
    import saves as S  # noqa: E402
    import victory_saves as V  # noqa: E402

    sb = os.path.abspath(a.savebridge)
    w = tempfile.mkdtemp(prefix="sb-xcheck-")
    os.environ["SAVEBRIDGE_HOME"] = os.path.join(w, "home")
    try:
        # ------------------------------------------------ fixtures
        blocks = [b'{"$0x00000001":{"$0x0000000a":{"$x":1.000000}}}', b'{"$0x00000002":{"$0x0000000b":{"$v":3}}}']
        jsav = S.build_jsav(3, 1, [0xA, 0xB], [1, 1], blocks)
        story = os.path.join(w, "in", "story")
        os.makedirs(story)
        open(os.path.join(story, "SLOT0"), "wb").write(jsav)
        open(os.path.join(story, "chives.dat"), "wb").write(slayer("SLOT0", asav(1, "Story save", "SLOT0", os.urandom(64))))
        profile = os.path.join(w, "in", "profile")
        os.makedirs(profile)
        open(os.path.join(profile, "Player"), "wb").write(asav(3, "Player", "Player", b"\x0a\0\0\0\x03\0\0\0" + b"\0" * 1636))
        check(S.verify(os.path.join(story, "SLOT0")), "Leonida's saves.py rebuilds the synthetic JSAV byte for byte")

        # ------------------------------------------------ loose -> gta6rt vs saves.py import
        ours = os.path.join(w, "ours-gta6rt")
        rc, rep, err = run(sb, "convert", "--source", story, "--target", "gta6rt", "--out", ours)
        check(rc == 0 and rep.get("verified") is True, "loose → gta6rt converts and verifies", err)
        check([m["to"] for m in rep.get("mapping", [])] == ["SLOT0"], "container named from the save's own header (SLOT0)", rep.get("mapping"))
        theirs = os.path.join(w, "theirs-gta6rt")
        subprocess.run([sys.executable, "-I", os.path.join(a.tools, "saves.py"), "import", story, "--out", theirs, "--with-packed"], check=True, capture_output=True)
        o = {k: v for k, v in files_under(ours).items() if not k.endswith("/.display")}
        t = {k: v for k, v in files_under(theirs).items() if k != "import-manifest.json"}
        check(o == t, "SaveBridge's gta6rt files equal saves.py import's, path for path and byte for byte", f"ours={sorted(o)} theirs={sorted(t)}")

        # ------------------------------------------------ loose -> PS5 folder -> every layout
        ps5 = os.path.join(w, "ps5")
        rc, rep, err = run(sb, "convert", "--source", story, "--target", "ps5-folder", "--out", ps5, "--opt", "title_id=PPSA01234", "--rename", "story=SAVEDATA00")
        check(rc == 0 and rep.get("verified") is True, "loose → ps5-folder (synthesized param.sfo)", err)
        src = os.path.join(ps5, "PPSA01234", "SAVEDATA00")
        check(os.path.isfile(os.path.join(src, "sce_sys", "param.sfo")), "param.sfo written")
        rc, insp, _ = run(sb, "inspect", src)
        sem = insp.get("save", {}).get("semantic_hash")
        check(rc == 0 and insp.get("report", {}).get("level") in ("green", "yellow"), "the PS5 folder inspects", insp.get("report"))

        targets = {
            "scarlett": os.path.join(w, "sp", "data", "7952987A", "saves"),
            "leonida-d3d12": os.path.join(w, "leo", "data", "7952987A", "saves"),
            "xcl": os.path.join(w, "xcl", "TakeTwo.GTAVI", "gamesave"),
            "gta6rt": os.path.join(w, "rt"),
            "anyps5": os.path.join(w, "anyps5-game"),
            "loose": os.path.join(w, "loose-out"),
            "sbif": os.path.join(w, "out.sbif"),
        }
        for fmt, out in targets.items():
            rc, rep, err = run(sb, "convert", "--source", src, "--target", fmt, "--out", out)
            check(rc == 0 and rep.get("verified") is True, f"ps5-folder → {fmt} converts and verifies", (err or json.dumps(rep))[:400])
        rc, rep, err = run(sb, "convert", "--source", src, "--target", "wgs", "--out", os.path.join(w, "wgs", "0009000000000001_00000000000000000000000079529870"), "--opt", "package=Test.Game_abc!App")
        check(rc == 0 and rep.get("verified") is True, "ps5-folder → wgs (new store) converts and verifies", err[:400])

        # ------------------------------------------------ the versioned layout, read by Leonida's own code
        for fmt in ("scarlett", "leonida-d3d12"):
            containers = L.scan(targets[fmt])
            names = [(c.name, [b.name for b in c.blobs], c.problem) for c in containers]
            check(names == [("SAVEDATA00", ["SLOT0", "chives.dat"], "")], f"leonida_saves.scan reads SaveBridge's {fmt} output", names)
            for c in containers:
                ok = all(open(b.path, "rb").read() == open(os.path.join(src, b.name), "rb").read() for b in c.blobs)
                check(ok, f"{fmt}: every blob read by leonida_saves equals the source file")

        # ------------------------------------------------ victory_saves turns it into gta6rt's layout; we read that
        v2g = os.path.join(w, "v2g")
        n = V.convert(os.path.dirname(targets["scarlett"]), v2g, None, log=lambda *_: None)
        check(n == 1, "victory_saves.convert takes SaveBridge's ScarlettPort output", n)
        rc, back, err = run(sb, "inspect", v2g, "--from", "gta6rt")
        check(back.get("save", {}).get("semantic_hash") == sem, "SaveBridge reads victory_saves' gta6rt result back to the same semantic hash", err)

        # ------------------------------------------------ every layout reads back to the PS5 save's semantic hash
        for fmt, out in targets.items():
            root = out
            rc, back, err = run(sb, "inspect", root, "--from", fmt)
            check(back.get("save", {}).get("semantic_hash") == sem, f"{fmt} output reads back to the source's semantic hash", err[:300])

        # ------------------------------------------------ and back again: SBIF -> ps5-folder is byte-identical
        back_ps5 = os.path.join(w, "ps5-again")
        rc, rep, err = run(sb, "convert", "--source", targets["sbif"], "--target", "ps5-folder", "--out", back_ps5)
        check(rc == 0, "sbif → ps5-folder", err[:300])
        check(files_under(src) == files_under(os.path.join(back_ps5, "PPSA01234", "SAVEDATA00")), "PS5 → SBIF → PS5 gives the same files, sce_sys included")
    finally:
        if not a.keep:
            shutil.rmtree(w, ignore_errors=True)
        else:
            print("kept", w)
    print(f"\n{ok_count} passed, {fail_count} failed")
    return 1 if fail_count else 0


if __name__ == "__main__":
    sys.exit(main())
