"""Drives SaveBridge's window in a real browser against the fixtures from
make_fixtures.py: the library (search, filter, sort, right-click), a save's
details, the three wizard stages with a real conversion and a confirmed
replacement, the Expert workspace (hex view, inspector, resizable panes,
self-test), Keys, Backups, Settings, the command palette, Spanish and
Hungarian, a batch
selection, a light theme and a narrow window. Fails on any console error,
failed request or stray "null" on screen, and checks the local API's
defenses from outside.

    python -I tests/ui/smoke.py --url "http://127.0.0.1:PORT/#t=TOKEN" --shots out/shots [--chrome /path/to/chrome]
"""
import argparse
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

from playwright.sync_api import sync_playwright, expect

problems = []


def no_stray_text(locator, where):
    """A null or undefined that reached the DOM as text."""
    text = locator.inner_text()
    for bad in ("null", "undefined", "[object Object]", "NaN"):
        if any(line.strip() == bad or f" {bad} " in f" {line} " for line in text.splitlines()):
            problems.append(f"{where} shows the text {bad!r}")


def call(base, token, path, body=None, method=None, data=None, headers=None):
    """The window's API from outside, the way app.js calls it."""
    h = {"X-SaveBridge-Token": token} if token else {}
    h.update(headers or {})
    if body is not None:
        data = json.dumps(body).encode()
        h["Content-Type"] = "application/json"
    req = urllib.request.Request(base + path, data=data, method=method or ("POST" if data is not None else "GET"), headers=h)
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status, json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            return e.code, json.loads(raw)
        except ValueError:
            return e.code, raw.decode(errors="replace")


def split_url(url):
    u = urllib.parse.urlsplit(url)
    return f"{u.scheme}://{u.netloc}", urllib.parse.parse_qs(u.fragment).get("t", [""])[0]


def api_checks(url):
    """The session key, Host checks, and a dropped folder going through the upload endpoints."""
    base, token = split_url(url)
    if call(base, None, "/api/info")[0] != 403:
        problems.append("the API answered without the session key")
    if call(base, "wrong" + token, "/api/info")[0] != 403:
        problems.append("the API answered a wrong session key")
    if call(base, token, "/api/info", headers={"Host": "attacker.example"})[0] != 403:
        problems.append("the API answered a request for another host name (DNS rebinding)")
    if call(base, token, "/api/info", headers={"Origin": "https://attacker.example"})[0] != 403:
        problems.append("the API answered a cross-origin request")
    st, items = call(base, token, "/api/scan", {})
    ps5 = next((i for i in items if i["format"] == "ps5-folder"), None) if st == 200 else None
    if not ps5:
        problems.append("no PS5 folder to drop")
        return
    st, up = call(base, token, "/api/upload/start", {"name": "drop test"})
    sess = up["session"]
    st, _ = call(base, token, f"/api/upload/file?session={sess}&path=" + urllib.parse.quote("../../escape.bin"), data=b"x", method="PUT")
    if st == 200:
        problems.append("an upload path with .. was accepted")
    root = ps5["root"].rstrip("/\\")
    parent = os.path.dirname(root)
    n = 0
    for dirpath, _, files in os.walk(root):
        for f in files:
            full = os.path.join(dirpath, f)
            rel = os.path.relpath(full, parent).replace(os.sep, "/")
            with open(full, "rb") as fh:
                st, _ = call(base, token, f"/api/upload/file?session={sess}&path=" + urllib.parse.quote(rel), data=fh.read(), method="PUT")
            n += 1
            if st != 200:
                problems.append(f"upload of {rel} failed: HTTP {st}")
    st, res = call(base, token, "/api/upload/finish", {"session": sess})
    found = [x["format"] for x in res.get("found", [])] if st == 200 else []
    print(f"drop: {n} files uploaded, found {found}")
    if "ps5-folder" not in found:
        problems.append(f"a dropped PS5 folder was not recognized: {res}")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--url", required=True)
    ap.add_argument("--shots", required=True)
    ap.add_argument("--chrome", default=None, help="a Chrome/Edge executable (default: Playwright's Chromium)")
    a = ap.parse_args()
    os.makedirs(a.shots, exist_ok=True)
    shot = lambda page, name: page.screenshot(path=os.path.join(a.shots, f"{name}.png"))  # noqa: E731
    base, token = split_url(a.url)
    # start from no keys loaded, English, dark, default layout
    call(base, token, "/api/keys", {"action": "clear"})
    _, info = call(base, token, "/api/info")
    st = info["settings"]
    st.update({"language": "en", "theme": "dark", "ui": {}})
    call(base, token, "/api/settings", st)

    with sync_playwright() as p:
        browser = p.chromium.launch(executable_path=a.chrome) if a.chrome else p.chromium.launch()
        ctx = browser.new_context(viewport={"width": 1440, "height": 900}, color_scheme="dark")
        page = ctx.new_page()
        page.on("console", lambda m: m.type == "error" and problems.append(f"console: {m.text}"))
        page.on("pageerror", lambda e: problems.append(f"page error: {e}"))
        page.on("requestfailed", lambda r: problems.append(f"request failed: {r.url} {r.failure}"))
        page.on("response", lambda r: r.status >= 500 and problems.append(f"HTTP {r.status}: {r.url}"))

        page.goto(a.url)
        rows = page.locator("#library .row")
        expect(rows.first).to_be_visible(timeout=15000)
        expect(page.locator("#library .pill.busy")).to_have_count(0, timeout=15000)
        n = rows.count()
        print(f"library: {n} saves")
        if n < 5:
            problems.append(f"expected at least 5 saves in the library, saw {n}")
        labels = set(page.locator("#library .pill").all_inner_texts())
        if not labels <= {"Ready", "Warning", "Error"}:
            problems.append(f"status labels other than Ready/Warning/Error: {labels}")
        shot(page, "01-library")

        # right-click a save: its actions; Escape closes the menu
        rows.first.click(button="right")
        menu = page.locator(".pop")
        expect(menu.locator(".opt").first).to_be_visible()
        if menu.locator(".opt").count() < 3:
            problems.append("the right-click menu has fewer than 3 actions")
        page.keyboard.press("Escape")
        expect(menu).to_have_count(0)

        # search, filter, sort
        page.locator("#lib-q").fill("zzzz-no-such-save")
        expect(page.locator("#library .lib-empty")).to_be_visible()
        page.locator("#lib-q").fill("")
        page.locator("#filter-btn").click()
        page.locator(".pop .opt", has_text="Xbox").click()
        page.keyboard.press("Escape")
        expect(page.locator("#lib-chips .chip")).to_have_count(1)
        fams = page.locator("#library .group").count()
        if fams != 1:
            problems.append(f"the Xbox filter left {fams} platform groups")
        page.locator("#lib-chips .chip").click()
        expect(page.locator("#lib-chips .chip")).to_have_count(0)
        page.locator("#sort-btn").click()
        page.locator(".pop .opt", has_text="Name").click()
        page.locator("#sort-btn").click()
        page.locator(".pop .opt", has_text="Needs attention first").click()

        # details of the PS5 export: compact verification, grouped findings, technical info closed
        page.locator('#library .row[data-key^="ps5-folder|"]').first.click()
        expect(page.locator("#details .verify .pill")).to_be_visible()
        if page.locator("#details .tech dl").is_visible():
            problems.append("technical information is open by default")
        page.locator("#details .verify .disclose").click()
        expect(page.locator("#details .checklist")).to_be_visible()
        page.locator("#details .tech > button").click()
        expect(page.locator("#details .tech dl")).to_be_visible()
        no_stray_text(page.locator("#details"), "details")
        shot(page, "02-details")
        page.locator("#details .verify .disclose").click()
        page.locator("#details .tech > button").click()

        # a file in the Expert workspace: hex view, inspector, resizable panes
        page.locator("#details .save-row .exp").first.click()
        page.locator("#details .blobs:not([hidden]) .blob .b").first.click()
        expect(page.locator("#tab-expert")).to_have_attribute("aria-selected", "true")
        expect(page.locator(".hex .hex-row").first).to_be_visible()
        expect(page.locator(".inspector dl")).to_be_visible()
        hexbox = page.locator(".hex").bounding_box()
        if hexbox and hexbox["width"] < 1440 * 0.45:
            problems.append(f"the hex view is only {hexbox['width']:.0f}px wide")
        page.locator(".hex .by").nth(5).click()
        expect(page.locator(".inspector dd").first).to_contain_text("0x00000005")
        handle = page.locator(".split-handle").first
        before = handle.get_attribute("aria-valuenow")
        handle.focus()
        page.keyboard.press("ArrowRight")
        if handle.get_attribute("aria-valuenow") == before:
            problems.append("the pane handle didn't move with the arrow key")
        hb = handle.bounding_box()
        page.mouse.move(hb["x"] + 3, hb["y"] + 200)
        page.mouse.down()
        page.mouse.move(hb["x"] + 60, hb["y"] + 200, steps=4)
        page.mouse.up()
        after = int(handle.get_attribute("aria-valuenow"))
        if abs(after - int(before) - 60) > 24:
            problems.append(f"dragging the pane handle moved it from {before} to {after}")
        handle.focus()
        page.keyboard.press("Enter")
        shot(page, "03-expert-hex")
        page.locator(".xp-tabs .seg button", has_text="Self-test").click()
        page.locator(".xp-panel .b.main").click()
        expect(page.locator(".st-list li.pass").first).to_be_visible()
        if page.locator(".st-list li.fail").count():
            problems.append("self-test reported a failure")
        page.locator(".xp-tabs .seg button", has_text="Hex").click()
        page.locator("#tab-library").click()

        # wizard: three named stages
        page.locator('#library .row[data-key^="ps5-folder|"]').first.click()
        page.locator("#details .head-actions .b.main").click()
        sheet = page.locator(".sheet")
        expect(sheet.locator(".stage")).to_have_count(3)
        expect(sheet.locator(".stage.current")).to_contain_text("Destination")
        if not sheet.locator(".subsec .cap", has_text="Recommended").count():
            problems.append("no recommended destinations")
        shot(page, "04-wizard-1")
        sheet.locator("details.more summary", has_text="Other destinations").click()
        sheet.locator(".dest", has_text="Leonida (D3D12)").click()
        path = sheet.locator(".field .input-row .in")
        default = path.input_value()
        base_dir = os.path.dirname(os.path.dirname(os.path.dirname(default)))
        target = os.path.join(base_dir, f"smoke-{int(time.time())}", "7952987A", "saves")
        path.fill(target)
        print(f"target: {target}")
        sheet.locator(".sheet-foot .b.main").click()

        expect(sheet.locator("table.map")).to_be_visible(timeout=15000)
        expect(sheet.locator(".stage.current")).to_contain_text("Review")
        no_stray_text(sheet, "wizard stage 2")
        # the first conversion says, once, what moving a save cannot carry over
        notice = sheet.locator(".callout.info", has_text="Before you move a save")
        if not notice.count():
            problems.append("the first review did not show the before-you-move notice")
        shot(page, "05-wizard-2")
        if notice.count():
            notice.locator("button").click()
            expect(notice).to_have_count(0)
        go = sheet.locator(".sheet-foot .b.main")
        expect(go).to_be_enabled()
        go.click()

        expect(sheet.locator(".result")).to_be_visible(timeout=30000)
        page.wait_for_timeout(400)
        shot(page, "06-wizard-3")
        if not sheet.locator(".result.ok").count():
            problems.append("conversion did not finish OK: " + sheet.locator(".result").inner_text())
        if "written" not in sheet.locator(".meter").inner_text():
            problems.append("the convert step did not report the bytes written: " + sheet.locator(".meter").inner_text())
        sheet.locator(".sheet-foot .b.main").click()
        expect(sheet).to_have_count(0)

        # the same place again: replacing has to be confirmed, and is backed up
        page.locator("#details .head-actions .b.main").click()
        sheet.locator("details.more summary", has_text="Other destinations").click()
        sheet.locator(".dest", has_text="Leonida (D3D12)").click()
        sheet.locator(".field .input-row .in").fill(target)
        sheet.locator(".sheet-foot .b.main").click()
        expect(sheet.locator("table.map")).to_be_visible(timeout=15000)
        if sheet.locator(".callout.info", has_text="Before you move a save").count():
            problems.append("the before-you-move notice came back after Got it")
        go = sheet.locator(".sheet-foot .b.main")
        if sheet.locator(".callout .switch input").count():
            expect(go).to_be_disabled()
            sheet.locator(".callout .switch input").check()
            expect(go).to_be_enabled()
        else:
            problems.append("re-running into an existing save did not ask to replace it")
        shot(page, "07-wizard-2-replace")
        go.click()
        expect(sheet.locator(".result")).to_be_visible(timeout=30000)
        page.wait_for_timeout(400)
        if "backup" not in sheet.locator(".result").inner_text().lower():
            problems.append("replacing did not report a backup")
        shot(page, "08-wizard-3-replaced")
        sheet.locator(".sheet-foot .b.main").click()

        # a game SaveBridge has no profile for can be named, and the name sticks
        ps5 = page.locator('#library .row[data-key^="ps5-folder|"]')
        ps5.first.click()
        name_link = page.locator("#details .linkish")
        if name_link.count():
            name_link.click()
            page.fill("#game-name", "Smoke Test Game")
            page.keyboard.press("Enter")
            expect(page.locator("#details h1")).to_have_text("Smoke Test Game", timeout=10000)
            expect(ps5.first).to_contain_text("Smoke Test Game")
            expect(page.locator("#details .linkish")).to_have_count(0)
        else:
            problems.append("a save SaveBridge has no profile for offered no way to name its game")

        # the encrypted image: needs a key; then a wrong key
        raw = page.locator('#library .row[data-key^="ps5-pfs|"]')
        raw.first.click()
        expect(raw.first.locator(".sub")).to_contain_text("key needed")
        expect(page.locator("#details .callout")).to_be_visible()
        shot(page, "09-needs-keys")
        page.locator("#keys-btn").click()
        no_stray_text(sheet, "Keys")
        shot(page, "10-keys")
        sheet.locator(".keys li").first.locator("input").fill("00" * 32)
        sheet.locator(".sheet-foot .b.main").click()
        expect(page.locator("#keys-btn")).to_have_class("ib dotted")
        page.keyboard.press("Escape")
        raw.first.click()
        expect(raw.first.locator(".sub")).to_contain_text("key doesn't fit", timeout=10000)
        expect(page.locator("#details")).to_contain_text("PFS_DECRYPT_FAILED")
        shot(page, "09b-wrong-key")
        page.locator("#keys-btn").click()
        sheet.locator(".sheet-foot .b.danger").click()
        expect(page.locator("#keys-btn")).to_have_class("ib")
        page.keyboard.press("Escape")

        # Backups, Settings
        page.locator("#tab-backups").click()
        expect(page.locator(".bk-row").first).to_be_visible(timeout=10000)
        shot(page, "11-backups")
        page.locator("#tab-library").click()
        page.locator("#settings-btn").click()
        expect(sheet).to_be_visible()
        shot(page, "12-settings")
        page.keyboard.press("Escape")

        # "Add saves > Choose a folder": the built-in folder browser. On Windows the
        # system's folder dialog opens instead, which a test can't answer: skipped there.
        if not info.get("can_pick_folder"):
            page.locator("#add-btn").click()
            page.locator(".pop .opt", has_text="Choose a folder").click()
            expect(page.locator(".sheet .fb-list")).to_be_visible(timeout=5000)
            sheet.locator(".fb-path input").fill(target)
            sheet.locator(".fb-path input").press("Enter")
            expect(sheet.locator(".fb-found")).not_to_be_empty(timeout=5000)
            shot(page, "13-folder-browser")
            sheet.get_by_role("button", name="Use this folder").click()
            expect(page.locator('#library .row[aria-selected="true"] .sub')).to_contain_text("Leonida (D3D12)")

        # the command palette
        page.keyboard.press("Control+k")
        expect(page.locator(".pal")).to_be_visible()
        page.keyboard.type("backups")
        shot(page, "14-palette")
        page.keyboard.press("Enter")
        expect(page.locator("#tab-backups")).to_have_attribute("aria-selected", "true")
        page.keyboard.press("Control+1")
        expect(page.locator("#tab-library")).to_have_attribute("aria-selected", "true")

        # Spanish, then back
        page.locator("#settings-btn").click()
        sheet.locator(".seg button", has_text="Español").click()
        sheet.locator(".sheet-foot .b.main").click()
        expect(page.locator("#tab-library")).to_contain_text("Biblioteca")
        rows.first.click()
        expect(page.locator("#details .verify")).to_be_visible()
        no_stray_text(page.locator("#app"), "Spanish window")
        shot(page, "15-spanish")
        # Hungarian, from the command palette, then back
        page.keyboard.press("Control+k")
        page.locator(".pal input").fill("Magyar")
        page.keyboard.press("Enter")
        expect(page.locator("#tab-library")).to_contain_text("Könyvtár")
        rows.first.click()
        expect(page.locator("#details .verify")).to_be_visible()
        no_stray_text(page.locator("#app"), "Hungarian window")
        shot(page, "15b-hungarian")
        page.locator("#settings-btn").click()
        sheet.locator(".seg button", has_text="English").click()
        sheet.locator(".sheet-foot .b.main").click()
        expect(page.locator("#tab-library")).to_contain_text("Library")

        # multi-select (batch)
        rows.nth(2).click()
        rows.nth(3).click(modifiers=["Control"])
        expect(page.locator("#details .head h1")).to_contain_text("2")
        shot(page, "16-batch")

        # light theme and a narrow window
        light = browser.new_context(viewport={"width": 1440, "height": 900}, color_scheme="light")
        lp = light.new_page()
        lp.on("pageerror", lambda e: problems.append(f"page error (light): {e}"))
        call(base, token, "/api/settings", {**st, "theme": "light", "ui": {}})
        lp.goto(a.url)
        expect(lp.locator("#library .row").first).to_be_visible(timeout=15000)
        lp.locator("#library .row").nth(1).click()
        expect(lp.locator("#details .verify")).to_be_visible(timeout=15000)
        shot(lp, "17-light")
        call(base, token, "/api/settings", {**st, "theme": "dark", "ui": {}})
        narrow = browser.new_context(viewport={"width": 760, "height": 820}, color_scheme="dark")
        npg = narrow.new_page()
        npg.on("pageerror", lambda e: problems.append(f"page error (narrow): {e}"))
        npg.goto(a.url)
        expect(npg.locator("#library .row").first).to_be_visible(timeout=15000)
        npg.locator("#library .row").first.click()
        expect(npg.locator("#details .head")).to_be_visible(timeout=15000)
        db = npg.locator("#details").bounding_box()
        if not db or db["height"] < 200:
            problems.append("the details pane is squeezed out in a narrow window")
        shot(npg, "18-narrow")
        browser.close()

    api_checks(a.url)
    if problems:
        print("\n".join(f"FAIL  {x}" for x in problems))
        sys.exit(1)
    print("PASS  UI smoke test")


if __name__ == "__main__":
    main()
