// Every string key app.js uses exists in English, Spanish and Hungarian, and every
// error code SaveBridge can report has a Spanish text.
//
//   savebridge errors --json | node tests/ui/check_strings.mjs
//
// (Without input on stdin only the string keys are checked.)
import { readFileSync, writeFileSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const ui = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "ui");
const tmp = mkdtempSync(join(tmpdir(), "sb-strings-"));
const copy = join(tmp, "i18n.mjs");
writeFileSync(copy, readFileSync(join(ui, "i18n.js"), "utf8") + "\nexport { en, es, hu, formats, errors };\n");
globalThis.document = { documentElement: {} };
const m = await import(pathToFileURL(copy).href);
rmSync(tmp, { recursive: true, force: true });

const src = readFileSync(join(ui, "app.js"), "utf8");
const used = new Set([...src.matchAll(/\bt\(\s*"([a-z0-9_]+)"/g)].map((r) => r[1]));
for (const r of src.matchAll(/\btn\(\s*"([a-z0-9_]+)"/g)) for (const s of ["_one", "_other"]) used.add(r[1] + s);
const SORTS = ["status", "name", "modified", "size"].map((s) => "sort_" + s);
const dynamic = {
  "stage_${s}": ["detect", "read", "map", "plan", "backup", "write", "verify"].map((s) => "stage_" + s),
  "k_${x.name}": ["pfs_ekpfs", "pfs_data_key", "pfs_tweak_key", "sealed_key_enc_key", "sealed_key_sign_key", "keystone_passcode_secret", "keystone_ks_secret"].map((s) => "k_" + s),
  "sort_${by}": SORTS,
  "sort_${sortState().by}": SORTS,
};
// keys kept in tables and passed to t() through a variable
for (const r of src.matchAll(/"((?:fam|st|sort|tab|stage|theme|grp|why)_[a-z0-9_]+|stage[123](?:_sub)?)"/g)) used.add(r[1]);
let failed = 0;
for (const r of src.matchAll(/\bt\(\s*`([^`]+)`/g)) {
  if (!dynamic[r[1]]) {
    console.log(`FAIL  app.js builds a key this check doesn't know: ${r[1]}`);
    failed++;
    continue;
  }
  for (const k of dynamic[r[1]]) used.add(k);
}
for (const lang of ["en", "es", "hu"]) {
  const missing = [...used].filter((k) => !(k in m[lang]));
  if (missing.length) {
    console.log(`FAIL  ${lang} is missing: ${missing.join(", ")}`);
    failed++;
  }
  const fm = Object.keys(m.formats.en).filter((k) => !(k in (m.formats[lang] || {})));
  if (fm.length) {
    console.log(`FAIL  ${lang} has no layout name for: ${fm.join(", ")}`);
    failed++;
  }
}
for (const lang of ["es", "hu"]) {
  const onlyEn = Object.keys(m.en).filter((k) => !(k in m[lang]));
  const extra = Object.keys(m[lang]).filter((k) => !(k in m.en));
  if (onlyEn.length) {
    console.log(`FAIL  ${lang} lacks: ${onlyEn.join(", ")}`);
    failed++;
  }
  if (extra.length) {
    console.log(`FAIL  ${lang} has keys English doesn't: ${extra.join(", ")}`);
    failed++;
  }
}
let input = "";
try {
  input = readFileSync(0, "utf8");
} catch {
  /* no stdin */
}
if (input.trim()) {
  const codes = JSON.parse(input).map((e) => e.code);
  for (const [lang, name] of [["es", "Spanish"], ["hu", "Hungarian"]]) {
    const missing = codes.filter((c) => !(c in m.errors[lang]));
    if (missing.length) {
      console.log(`FAIL  no ${name} text for: ${missing.join(", ")}`);
      failed++;
    } else console.log(`PASS  ${name} text for all ${codes.length} error codes`);
  }
}
if (failed) process.exit(1);
console.log(`PASS  ${used.size} string keys in English, Spanish and Hungarian`);
