"""Accessibility checks for SaveBridge's window, against the fixtures from
make_fixtures.py, on every screen (library, details, wizard, Settings, naming
a game, Keys, the command palette, Expert, Backups) in dark and light themes:

- every control a screen reader reaches has a name (from Chrome's own
  accessibility tree, the one NVDA and Narrator read), and so does every
  dialog and image that is not decoration;
- no two elements share an id;
- text contrast is at least 4.5:1 (3:1 for large text), as WCAG 2.2 AA asks;
- everything that can be clicked can be reached with Tab.

It is no substitute for a person with a screen reader, but it catches the
mistakes that keep one from working at all.

    python -I tests/ui/a11y.py --url "http://127.0.0.1:PORT/#t=TOKEN" [--chrome /path/to/chrome]
"""
import argparse
import sys

from playwright.sync_api import expect, sync_playwright

INTERACTIVE = {"button", "link", "textbox", "searchbox", "checkbox", "switch", "radio", "combobox", "menuitem", "menuitemradio", "tab", "slider", "spinbutton", "listbox", "treeitem"}

CONTRAST_JS = r"""
() => {
  const parse = (c) => {
    let m = /rgba?\(([^)]+)\)/.exec(c);
    if (m) {
      const p = m[1].split(/[\s,\/]+/).filter(Boolean).map(Number);
      return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1];
    }
    m = /color\(srgb ([^)]+)\)/.exec(c);
    if (m) {
      const p = m[1].split(/[\s\/]+/).filter(Boolean).map(Number);
      return [p[0] * 255, p[1] * 255, p[2] * 255, p.length > 3 ? p[3] : 1];
    }
    return null;
  };
  const over = (top, under) => {
    const a = top[3];
    return [0, 1, 2].map((i) => top[i] * a + under[i] * (1 - a)).concat(1);
  };
  const bgOf = (el) => {
    const layers = [];
    for (let e = el; e; e = e.parentElement) {
      const cs = getComputedStyle(e);
      if (cs.backgroundImage && cs.backgroundImage !== "none") return null;
      const c = parse(cs.backgroundColor);
      if (c && c[3] > 0) {
        layers.push(c);
        if (c[3] >= 1) break;
      }
    }
    let bg = [255, 255, 255, 1];
    if (layers.length && layers[layers.length - 1][3] >= 1) bg = layers.pop();
    for (const l of layers.reverse()) bg = over(l, bg);
    return bg;
  };
  const lum = (c) => {
    const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); };
    return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
  };
  const out = [];
  // With a dialog open, the page behind it is covered by its backdrop on
  // purpose; only the dialog is read.
  const scrims = document.querySelectorAll(".scrim");
  const root = scrims.length ? scrims[scrims.length - 1] : document.body;
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const seen = new Set();
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const el = n.parentElement;
    if (!el || seen.has(el) || !n.textContent.trim()) continue;
    seen.add(el);
    if (el.closest("[aria-hidden='true'], [hidden], .tip, script, style, button:disabled, input:disabled, [aria-disabled='true']")) continue;
    const r = el.getBoundingClientRect();
    if (!r.width || !r.height || r.bottom < 0 || r.top > innerHeight) continue;
    const cs = getComputedStyle(el);
    if (cs.visibility === "hidden" || Number(cs.opacity) === 0) continue;
    let fg = parse(cs.color);
    const bg = bgOf(el);
    if (!fg || !bg) continue;
    let alpha = 1;
    for (let e = el; e; e = e.parentElement) alpha *= Number(getComputedStyle(e).opacity);
    fg = over([fg[0], fg[1], fg[2], fg[3] * alpha], bg);
    const L1 = lum(fg), L2 = lum(bg);
    const ratio = (Math.max(L1, L2) + 0.05) / (Math.min(L1, L2) + 0.05);
    const size = parseFloat(cs.fontSize);
    const bold = Number(cs.fontWeight) >= 700;
    const large = size >= 24 || (bold && size >= 18.66);
    const need = large ? 3 : 4.5;
    if (ratio + 0.005 < need) out.push({ text: n.textContent.trim().slice(0, 50), ratio: Math.round(ratio * 100) / 100, need, cls: el.className && typeof el.className === "string" ? el.className : el.tagName.toLowerCase() });
  }
  const ids = {};
  for (const e of document.querySelectorAll("[id]")) ids[e.id] = (ids[e.id] || 0) + 1;
  const dup = Object.entries(ids).filter(([, n]) => n > 1).map(([id]) => id);
  return { contrast: out, duplicateIds: dup };
}
"""


def ax_problems(page):
    cdp = page.context.new_cdp_session(page)
    tree = cdp.send("Accessibility.getFullAXTree")["nodes"]
    out = []
    for n in tree:
        if n.get("ignored"):
            continue
        role = (n.get("role") or {}).get("value", "")
        name = ((n.get("name") or {}).get("value") or "").strip()
        if role in INTERACTIVE and not name:
            out.append(f"{role} without a name (DOM node {n.get('backendDOMNodeId')})")
        if role in ("dialog", "alertdialog") and not name:
            out.append(f"{role} without a name")
        if role == "image" and not name:
            out.append("image without alt text")
    cdp.detach()
    return out


def describe_unnamed(page):
    """Outer HTML of unnamed controls, for the report."""
    return page.evaluate(
        """() => [...document.querySelectorAll('button, a[href], input, select, textarea, [role=button], [role=switch], [role=radio], [role=tab], [role=menuitem]')]
            .filter((e) => e.offsetParent !== null && !(e.getAttribute('aria-label') || e.getAttribute('aria-labelledby') || e.title || e.textContent.trim() || e.labels?.length || e.getAttribute('placeholder')))
            .map((e) => e.outerHTML.slice(0, 140))"""
    )


def unreachable(page):
    """Clickable things Tab cannot reach (a click handler on a div)."""
    return page.evaluate(
        """() => [...document.querySelectorAll('[onclick], .row, .dest, .opt')]
            .filter((e) => e.offsetParent !== null && e.tabIndex < 0 && !e.closest('button, a[href], [tabindex]') && !e.matches('button, a[href], input, select, textarea, label'))
            .map((e) => e.outerHTML.slice(0, 120))"""
    )


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--url", required=True)
    ap.add_argument("--chrome")
    a = ap.parse_args()
    findings = []

    def audit(page, screen):
        page.wait_for_timeout(450)  # let any opening transition finish
        for p in ax_problems(page):
            findings.append(f"[{screen}] {p}")
        for h in describe_unnamed(page):
            findings.append(f"[{screen}] unnamed control: {h}")
        for h in unreachable(page):
            findings.append(f"[{screen}] not reachable with Tab: {h}")
        r = page.evaluate(CONTRAST_JS)
        for c in r["contrast"]:
            findings.append(f"[{screen}] contrast {c['ratio']}:1 < {c['need']}:1 for {c['text']!r} ({c['cls']})")
        for d in r["duplicateIds"]:
            findings.append(f"[{screen}] duplicate id {d!r}")
        print(f"checked {screen}")

    with sync_playwright() as p:
        b = p.chromium.launch(executable_path=a.chrome) if a.chrome else p.chromium.launch()
        page = b.new_page(viewport={"width": 1440, "height": 900}, reduced_motion="reduce")
        page.goto(a.url)
        expect(page.locator("#library .row").first).to_be_visible(timeout=15000)
        expect(page.locator("#library .pill.busy")).to_have_count(0, timeout=20000)
        for theme in ("dark", "light"):
            page.evaluate(f"document.documentElement.dataset.theme = {theme!r}")
            page.locator("#library .row").first.click()
            page.wait_for_timeout(500)
            audit(page, f"{theme}: library and details")
            page.locator('#library .row[data-key^="ps5-folder|"]').first.click()
            page.wait_for_timeout(400)
            page.locator("#details .head-actions .b.main").click()
            expect(page.locator(".sheet table.map, .sheet .dests").first).to_be_visible(timeout=10000)
            audit(page, f"{theme}: wizard, destination")
            page.locator(".sheet-foot .b.main").click()
            expect(page.locator(".sheet table.map")).to_be_visible(timeout=15000)
            audit(page, f"{theme}: wizard, review")
            page.keyboard.press("Escape")
            page.locator("button[aria-label='Settings'], button[data-tip='Settings']").first.click()
            expect(page.locator(".sheet")).to_be_visible()
            audit(page, f"{theme}: settings")
            page.keyboard.press("Escape")
            name = page.locator("#details .linkish")
            if name.count():
                name.first.click()
                expect(page.locator(".sheet #game-name")).to_be_visible()
                audit(page, f"{theme}: name this game")
                page.keyboard.press("Escape")
            page.locator("#keys-btn").click()
            expect(page.locator(".sheet")).to_be_visible()
            audit(page, f"{theme}: keys")
            page.keyboard.press("Escape")
            page.locator(".palette-btn").click()
            expect(page.locator(".pal-box")).to_be_visible()
            page.keyboard.type("conv")
            audit(page, f"{theme}: command palette")
            page.keyboard.press("Escape")
            page.locator("#tab-expert").click()
            page.wait_for_timeout(800)
            audit(page, f"{theme}: expert")
            page.locator("#tab-backups").click()
            page.wait_for_timeout(600)
            audit(page, f"{theme}: backups")
            page.locator("#tab-library").click()
            page.wait_for_timeout(300)
        b.close()

    for f in findings:
        print("FAIL", f)
    print(f"{'PASS' if not findings else 'FAIL'}  accessibility: {len(findings)} finding(s)")
    sys.exit(1 if findings else 0)


if __name__ == "__main__":
    main()
