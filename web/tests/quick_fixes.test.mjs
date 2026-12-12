// The parts of the page that keep and move the model: the drafts kept in the
// browser, the model as a file, "New", the nodes of an added component, and
// the colour of the chosen face of the diagram.
//
//   node --test web/tests/quick_fixes.test.mjs

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";

import { appendAll } from "../src/dom.js";
import { DraftStore, OWN, draftsLine } from "../src/drafts.js";
import { CONNECTION_FIELDS, addItem, connectionNames, withFreshConnections } from "../src/inspector.js";
import { FORMAT_VERSION, NEW_MODEL, modelFileName, openProblem, openedKind } from "../src/model_file.js";

const root = new URL("../../", import.meta.url);
const pkg = new URL("crates/openkeito-wasm/pkg/", root);
const rlcText = readFileSync(new URL("examples/rlc.json", root), "utf8");

async function loadWasm() {
  assert.ok(
    existsSync(new URL("openkeito_wasm_bg.wasm", pkg)),
    "the WebAssembly module is not built: see crates/openkeito-wasm/README.md, \"Build\"",
  );
  const wasm = await import(new URL("openkeito_wasm.js", pkg).href);
  wasm.initSync({ module: readFileSync(new URL("openkeito_wasm_bg.wasm", pkg)) });
  return wasm;
}

/// `localStorage` as far as the page uses it.
function memoryStorage() {
  const map = new Map();
  return {
    get length() {
      return map.size;
    },
    key: (i) => [...map.keys()][i] ?? null,
    getItem: (k) => (map.has(k) ? map.get(k) : null),
    setItem: (k, v) => void map.set(k, String(v)),
    removeItem: (k) => void map.delete(k),
    map,
  };
}

test("a draft of an example is kept, and removed when the text is the example again", () => {
  const storage = memoryStorage();
  const drafts = new DraftStore(storage);
  assert.equal(drafts.get("rlc.json"), null);
  assert.equal(drafts.set("rlc.json", "edited", "original"), true);
  assert.equal(drafts.get("rlc.json"), "edited");
  assert.equal(storage.getItem("openkeito-draft:rlc.json"), "edited");
  assert.deepEqual(drafts.list(), ["rlc.json"]);
  // Back to the example: nothing to keep.
  assert.equal(drafts.set("rlc.json", "original", "original"), true);
  assert.equal(drafts.get("rlc.json"), null);
  assert.deepEqual(drafts.list(), []);
  // Other keys of the page are not drafts.
  storage.setItem("openkeito-theme", "dark");
  assert.deepEqual(drafts.list(), []);
});

test("the reader's own model is one slot with its name and the text it started from", () => {
  const storage = memoryStorage();
  const drafts = new DraftStore(storage);
  assert.equal(drafts.getOwn(), null);
  assert.equal(drafts.setOwn({ name: "grid.json", original: "{}", text: "{ }" }), true);
  assert.deepEqual(drafts.getOwn(), { name: "grid.json", original: "{}", text: "{ }" });
  assert.equal(drafts.get(OWN), "{ }");
  // A draft of an example cannot take the slot.
  assert.equal(drafts.set(OWN, "x", "y"), false);
  drafts.set("buck.json", "edited", "original");
  assert.deepEqual(drafts.list(), [OWN, "buck.json"]);
  assert.equal(draftsLine(drafts.list()), "Kept in this browser only: edits of 1 example and your own model.");
  assert.equal(drafts.clear(), 2);
  assert.deepEqual(drafts.list(), []);
  assert.equal(drafts.getOwn(), null);
  assert.equal(storage.getItem("openkeito-theme"), null);
  // A damaged slot is no model.
  storage.setItem("openkeito-draft:@own", "{not json");
  assert.equal(drafts.getOwn(), null);
});

test("without storage, or with a full one, the drafts say so and nothing breaks", () => {
  const none = new DraftStore(null);
  assert.equal(none.set("rlc.json", "a", "b"), false);
  assert.equal(none.get("rlc.json"), null);
  assert.equal(none.setOwn({ name: "m.json", original: "", text: "" }), false);
  assert.deepEqual(none.list(), []);
  assert.equal(none.clear(), 0);
  const throwing = {
    length: 0,
    key: () => {
      throw new Error("denied");
    },
    getItem: () => {
      throw new Error("denied");
    },
    setItem: () => {
      throw new Error("QuotaExceededError");
    },
    removeItem: () => {
      throw new Error("denied");
    },
  };
  const full = new DraftStore(throwing);
  assert.equal(full.set("rlc.json", "a", "b"), false);
  assert.equal(full.get("rlc.json"), null);
  assert.equal(full.getOwn(), null);
  assert.equal(full.setOwn({ name: "m.json", original: "", text: "" }), false);
  full.remove("rlc.json");
});

test("the line about the kept edits", () => {
  assert.equal(draftsLine([]), "");
  assert.equal(draftsLine(["rlc.json"]), "Kept in this browser only: edits of 1 example.");
  assert.equal(draftsLine(["a.json", "b.json"]), "Kept in this browser only: edits of 2 examples.");
  assert.equal(draftsLine([OWN]), "Kept in this browser only: your own model.");
});

test("the file name a model is saved under", () => {
  assert.equal(modelFileName(rlcText, "rlc.json"), "rlc.json");
  assert.equal(modelFileName(rlcText, "My grid (v2).JSON"), "My_grid_v2.json");
  assert.equal(modelFileName(rlcText), "series_RLC_step_response.json");
  assert.equal(modelFileName('{"name": "Netz – Süd"}'), "Netz_S_d.json");
  assert.equal(modelFileName('{"name": "..."}'), "model.json");
  assert.equal(modelFileName("{ broken"), "model.json");
  assert.equal(modelFileName("{}", "   "), "model.json");
  assert.equal(modelFileName(`{"name": "${"x".repeat(200)}"}`).length, 85);
});

test("what an opened file is, and which files are not opened", () => {
  assert.equal(openedKind(rlcText), "model");
  assert.equal(openedKind('{"format": "openkeito-layout", "version": "0.1"}'), "layout");
  assert.equal(openedKind("{ broken"), "text");
  assert.equal(openedKind('{"format": "openkeito-schedule"}'), "text");
  assert.equal(openProblem(null), "No file was chosen.");
  assert.equal(openProblem({ name: "a.json", size: 1000 }), null);
  assert.match(openProblem({ name: "huge.json", size: 30 * 1024 * 1024 }), /^huge\.json is 30\.0 MB; this page opens models up to 20 MB\.$/);
});

test("New starts from a valid model of the newest format that runs", async () => {
  const wasm = await loadWasm();
  const model = JSON.parse(NEW_MODEL);
  assert.equal(model.version, FORMAT_VERSION);
  // The page writes the version that the module calls current, the newest
  // of those it reads.
  assert.equal(FORMAT_VERSION, wasm.formatVersion());
  const supported = wasm.supportedFormatVersions();
  assert.equal(supported[0], "0.1");
  assert.equal(supported.at(-1), FORMAT_VERSION);
  // The newest version the module reads is the one written in docs/model.md.
  const docs = readFileSync(new URL("docs/model.md", root), "utf8");
  assert.ok(docs.includes(`"${FORMAT_VERSION}"`), `docs/model.md names the format version ${FORMAT_VERSION}`);
  const report = JSON.parse(wasm.validate(NEW_MODEL));
  assert.equal(report.valid, true, JSON.stringify(report.errors));
  assert.deepEqual(report.warnings, []);
  const summary = JSON.parse(wasm.run(NEW_MODEL, "new_model.json").summary);
  assert.equal(summary.status, "completed");
  assert.deepEqual(summary.warnings ?? [], []);
});

test("an added component gets nodes and buses that the model does not use yet", () => {
  const model = JSON.parse(rlcText);
  const taken = connectionNames(model);
  assert.deepEqual([...taken].sort(), ["n1", "n2", "n3"]);
  const fresh = withFreshConnections({ type: "resistor", name: "R2", nodes: ["n1", "n2"] }, taken);
  assert.deepEqual(fresh.nodes, ["n4", "n5"]);
  assert.ok(taken.has("n4") && taken.has("n5"));
  // gnd stays, a name not in use stays, the same old name gets the same new one.
  const t = new Set(["b1", "b2", "src"]);
  assert.deepEqual(
    withFreshConnections({ type: "x", nodes: ["b1", "gnd", "free"], buses: ["b1", "src"], neutral: "b2.n" }, t),
    { type: "x", nodes: ["b3", "gnd", "free"], buses: ["b3", "src2"], neutral: "b4.n" },
  );
  // Phases of a bus, and the nested windings of a transformer.
  const t2 = new Set(["p", "s"]);
  assert.deepEqual(
    withFreshConnections({ type: "transformer", windings: [["p", "gnd"], ["s", "gnd"]], bus: "p.a" }, t2),
    { type: "transformer", windings: [["p2", "gnd"], ["s2", "gnd"]], bus: "p2.a" },
  );
  // A new name is not one that the item keeps: no component on one node twice.
  const t3 = new Set(["n1"]);
  assert.deepEqual(withFreshConnections({ type: "resistor", nodes: ["n1", "n2"] }, t3).nodes, ["n3", "n2"]);
  assert.deepEqual([...t3].sort(), ["n1", "n2", "n3"]);
  // Signals are not connections.
  assert.equal(CONNECTION_FIELDS.includes("gate"), false);
  assert.equal(CONNECTION_FIELDS.includes("signal"), false);
});

test("addItem keeps the nodes of the example unless it is asked for fresh ones", () => {
  const catalog = { resistor: { category: "circuit", example: { type: "resistor", name: "R1", nodes: ["n1", "n2"], resistance_ohm: 1 } } };
  const same = JSON.parse(addItem(rlcText, "components", "resistor", catalog).text);
  assert.deepEqual(same.components[4].nodes, ["n1", "n2"]);
  const fresh = JSON.parse(addItem(rlcText, "components", "resistor", catalog, { freshConnections: true }).text);
  assert.deepEqual(fresh.components[4].nodes, ["n4", "n5"]);
  assert.equal(fresh.components[4].name, "R2");
});

test("the chosen face of the diagram has the ink of the accent, not the accent on the accent", () => {
  const css = readFileSync(new URL("web/style.css", root), "utf8");
  const rule = (selector) => {
    const at = css.indexOf(`${selector} {`);
    assert.ok(at >= 0, `style.css has ${selector}`);
    return css.slice(at, css.indexOf("}", at));
  };
  // The general rule of the bar paints the text in the accent (0,2,1)...
  assert.match(rule('.diagram-bar button[aria-pressed="true"]'), /color: var\(--accent\);/);
  // ...and the face button fills its background with it, so the face button
  // needs a rule at least as specific (0,3,0) that comes later.
  assert.match(rule('.face-button[aria-pressed="true"]'), /background: var\(--accent\);/);
  const fix = '.diagram-bar .face-button[aria-pressed="true"]';
  assert.match(rule(fix), /color: var\(--accent-ink\);/);
  assert.ok(css.indexOf(`${fix} {`) > css.indexOf('.diagram-bar button[aria-pressed="true"] {'));
});

test("200 000 children are appended without overflowing the stack (the line numbers of a 20 MB model)", () => {
  const added = [];
  const node = { append: (...items) => void added.push(items.length) };
  const children = Array.from({ length: 200000 }, (_, k) => (k % 50000 === 0 ? null : { k }));
  appendAll(node, [children, false, [[{ last: true }]]]);
  assert.equal(added.reduce((a, b) => a + b, 0), 200000 - 4 + 1);
  assert.ok(Math.max(...added) <= 2048);
});
