// Tests of the npm package against the cases of the Python tests (../tests). Run after build.sh: node --test test.mjs

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { gunzipSync } from "node:zlib";
import { G2P, MAX_K } from "./node.js";

const rows = (name) =>
  readFileSync(new URL(`../tests/${name}`, import.meta.url), "utf8")
    .split("\n")
    .filter((r) => r && !r.startsWith("#"))
    .map((r) => r.split("\t"));

const readers = new Map();
const reader = (lang) => readers.get(lang) ?? readers.set(lang, G2P.load(lang)).get(lang);

test("ipa gives the Python cases", async () => {
  for (const row of rows("cases.tsv")) {
    const [lang, text, want] = row.map((x) => x.replaceAll("\\r", "\r").replaceAll("\\n", "\n"));
    assert.equal((await reader(lang)).ipa(text), want, `${lang} ${text}`);
  }
});

test("the run models give the runs cases", async () => {
  // <U+XXXX> is the character of that code point. The spans count characters, start and end count UTF-16 code units.
  const unescape = (s) => s.replace(/<U\+([0-9A-Fa-f]+)>/g, (_, h) => String.fromCodePoint(parseInt(h, 16)));
  const chars = (s) => Array.from(s).length;
  // A case without words has no spans column.
  for (const [lang, raw, want, spans = ""] of rows("runs_cases.tsv")) {
    const g = await reader(lang);
    const text = unescape(raw);
    assert.equal(g.ipa(text), unescape(want), `${lang} ${text}`);
    const got = g.read(text).map((w) => `${chars(text.slice(0, w.start))}-${chars(text.slice(0, w.end))}`);
    assert.equal(got.join(" "), spans, `${lang} ${text}`);
  }
});

test("read gives the Python read cases", async () => {
  for (const [lang, text, k, want] of rows("read_cases.tsv")) {
    const [w] = (await reader(lang)).read(text, Number(k));
    assert.equal([w.ipa, ...w.alternatives.map((a) => a.ipa)].join(" "), want, `${lang} ${text}`);
  }
});

test("read agrees with ipa and keeps the probability rules", async () => {
  for (const [lang, raw] of rows("cases.tsv")) {
    const text = raw.replaceAll("\\r", "\r").replaceAll("\\n", "\n");
    const g = await reader(lang);
    const words = g.read(text, 3);
    let out = "";
    let at = 0;
    for (const w of words) {
      out += text.slice(at, w.start) + w.ipa;
      at = w.end;
      assert.equal(w.phones.join(""), w.ipa);
      assert.ok(w.p > 0 && w.p <= 1 && w.alternatives.length <= 2);
      assert.ok(w.p + w.alternatives.reduce((x, a) => x + a.p, 0) <= 1 + 1e-9);
      for (const a of w.alternatives) {
        assert.deepEqual([a.start, a.end, a.alternatives], [w.start, w.end, []]);
      }
    }
    // A model of a script without spaces writes a gap between words that touch.
    const bare = (s) => (/^(zh|yue|ja)/.test(lang) ? s.replaceAll(" ", "") : s);
    assert.equal(bare(out + text.slice(at)), bare(g.ipa(text)));
  }
});

test("start and end count UTF-16 code units", async () => {
  const g = await reader("en-US");
  assert.deepEqual(g.read("😀 the 😀 dog").map((w) => [w.start, w.end]), [[3, 6], [10, 13]]);
  const lone = g.read("a\ud800 the").map((w) => [w.start, w.end, w.ipa]);
  assert.deepEqual(lone, g.read("a� the").map((w) => [w.start, w.end, w.ipa]));
});

test("fromBytes takes a model gzipped or not, load rejects an unknown tag, k must be from 1 to MAX_K", async () => {
  const gz = readFileSync(new URL("./models/es-ES.model.gz", import.meta.url));
  for (const bytes of [gz, gunzipSync(gz)]) {
    const g = await G2P.fromBytes(bytes);
    assert.equal(g.ipa("chico"), "ˈtʃiko");
    g.free();
    assert.throws(() => g.ipa("chico"), /this G2P was freed/);
    assert.throws(() => g.read("chico"), /this G2P was freed/);
    g.free();
  }
  await assert.rejects(G2P.fromBytes(gz.subarray(0, 5000)), /the gzipped model is cut off or damaged/);
  for (const bytes of [undefined, null, "model", 5, [1, 2], new DataView(new ArrayBuffer(4))]) {
    await assert.rejects(G2P.fromBytes(bytes), TypeError);
  }
  await assert.rejects(G2P.load("tlh"), /unknown language "tlh"/);
  // A name every object inherits is no language.
  await assert.rejects(G2P.load("toString"), /unknown language "toString"/);
  const en = await reader("en-US");
  // A text that is no string is a TypeError, not a trap or a leak in the WebAssembly module.
  for (const text of [123, {}, { length: 5 }, ["the"], null]) {
    assert.throws(() => en.ipa(text), TypeError);
    assert.throws(() => en.read(text), TypeError);
  }
  assert.throws(() => en.read("a", "3"), TypeError);
  // index.js writes MAX_K again, as the browser exports it before the WebAssembly module loads.
  const rust = readFileSync(new URL("../src/lib.rs", import.meta.url), "utf8");
  assert.equal(MAX_K, Number(rust.match(/pub const MAX_K: usize = (\d+);/)[1]));
  // The Rust reader checks k: an integer from 1 to MAX_K, of any size.
  for (const k of [0, -1, 1.5, MAX_K + 1, 2 ** 32, 2 ** 32 + 3, NaN]) {
    assert.throws(() => en.read("the", k), new RangeError(`k must be an integer from 1 to ${MAX_K}`));
  }
  assert.ok(en.read("the", MAX_K).length);
});

test("load takes a path or a URL, and two loads at once give equal readers", async () => {
  const url = new URL("./models/es-ES.model.gz", import.meta.url);
  for (const u of [url, url.pathname]) assert.equal((await G2P.load("es-ES", { url: u })).ipa("chico"), "ˈtʃiko");
  await assert.rejects(G2P.load("es-ES", { url: "./no-such.model.gz" }));
  const [a, b] = await Promise.all([G2P.load("zh-CN"), G2P.load("zh-CN")]);
  assert.equal(a.ipa("我用iPhone上网"), b.ipa("我用iPhone上网"));
});

test("the demo starts a browser in its own model, else in the main model of its language", () => {
  const html = readFileSync(new URL("../demo/index.html", import.meta.url), "utf8");
  const src = html.match(/^const state = .*\n^const model = .*$/m)[0];
  const model = new Function("LANGUAGES", "location", `${src}\nreturn model;`)(["de-DE", "en-GB", "en-US", "fr-FR", "yue-HK", "zh-CN"], { hash: "" });
  for (const t of ["en", "en-US", "en-AU", "en-CA", "en-IE"]) assert.equal(model(t), "en-US", t);
  assert.equal(model("en-GB"), "en-GB");
  assert.equal(model("de-AT"), "de-DE");
  assert.equal(model("ja-JP"), undefined);
  for (const [t, want] of [["zh-HK", "yue-HK"], ["zh-TW", "zh-CN"], ["zh", "zh-CN"], ["yue", "yue-HK"]]) assert.equal(model(t), want, t);
});
