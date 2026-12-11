// The layout of the page: the bar at the top, the model on the left, the
// diagram over the tabs of the results on the right, and the two borders
// between them that can be moved.
//
//   node --test web/tests/layout_a.test.mjs

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { Splitter, clampFraction, dragFrame, fractionAfterKey, fractionAt, storedFraction } from "../src/splitter.js";
import { fitScale, fitsHeight } from "../src/diagram.js";

const web = new URL("../", import.meta.url);
const html = readFileSync(new URL("index.html", web), "utf8");
const main = readFileSync(new URL("src/main.js", web), "utf8");

function memoryStorage(entries = {}) {
  const map = new Map(Object.entries(entries));
  return { getItem: (k) => (map.has(k) ? map.get(k) : null), setItem: (k, v) => void map.set(k, String(v)), map };
}

/// An element as far as the splitter uses it.
function element(rect = { left: 0, top: 0, width: 1000, height: 600 }) {
  const attributes = new Map();
  const listeners = new Map();
  const classes = new Set();
  const style = new Map();
  return {
    attributes,
    style: { setProperty: (k, v) => style.set(k, v), get: (k) => style.get(k) },
    classList: { add: (c) => classes.add(c), remove: (c) => classes.delete(c), contains: (c) => classes.has(c) },
    setAttribute: (k, v) => attributes.set(k, String(v)),
    getAttribute: (k) => attributes.get(k) ?? null,
    hasAttribute: (k) => attributes.has(k),
    addEventListener: (type, fn) => listeners.set(type, [...(listeners.get(type) ?? []), fn]),
    fire(type, event = {}) {
      const ev = { preventDefault() { this.defaultPrevented = true; }, ...event };
      for (const fn of listeners.get(type) ?? []) fn(ev);
      return ev;
    },
    getBoundingClientRect: () => rect,
    setPointerCapture() {},
    releasePointerCapture() {},
  };
}

test("a fraction is held between its limits", () => {
  assert.equal(clampFraction(0.5), 0.5);
  assert.equal(clampFraction(0.05), 0.2);
  assert.equal(clampFraction(0.95), 0.8);
  assert.equal(clampFraction(Number.NaN, { fallback: 0.36 }), 0.36);
  assert.equal(clampFraction("0.5", { fallback: 0.4 }), 0.4);
  assert.equal(fractionAt(300, 100, 1000), 0.2);
  assert.equal(fractionAt(600, 100, 1000), 0.5);
  assert.equal(fractionAt(50, 100, 1000, { min: 0.15 }), 0.15);
  assert.equal(fractionAt(600, 100, 0, { fallback: 0.36 }), 0.36);
});

test("the keys move a border by 2 % and 10 %, to the limits and back", () => {
  const limits = { min: 0.2, max: 0.7, fallback: 0.36 };
  assert.equal(fractionAfterKey("ArrowRight", 0.5, limits), 0.52);
  assert.equal(fractionAfterKey("ArrowUp", 0.5, limits), 0.48);
  assert.ok(Math.abs(fractionAfterKey("PageDown", 0.5, limits) - 0.6) < 1e-12);
  assert.equal(fractionAfterKey("PageDown", 0.65, limits), 0.7);
  assert.equal(fractionAfterKey("Home", 0.5, limits), 0.2);
  assert.equal(fractionAfterKey("End", 0.5, limits), 0.7);
  assert.equal(fractionAfterKey("Enter", 0.5, limits), 0.36);
  assert.equal(fractionAfterKey("a", 0.5, limits), null);
});

test("a border is remembered in the browser, and a damaged value is not used", () => {
  assert.equal(storedFraction(memoryStorage({ k: "0.42" }), "k"), 0.42);
  assert.equal(storedFraction(memoryStorage({ k: "9" }), "k"), 0.8);
  assert.equal(storedFraction(memoryStorage({ k: "wide" }), "k"), null);
  assert.equal(storedFraction(memoryStorage(), "k"), null);
  assert.equal(storedFraction(null, "k"), null);
  const throwing = { getItem: () => { throw new Error("denied"); } };
  assert.equal(storedFraction(throwing, "k"), null);
});

test("a splitter sets the custom property of its container, by pointer and by key", () => {
  // A container from 100 to 1110 with the border, 10 px, at 400: the
  // fraction is of the 1000 px that are not the border.
  const handle = element({ left: 400, top: 50, width: 10, height: 800 });
  const container = element({ left: 100, top: 50, width: 1010, height: 800 });
  const storage = memoryStorage({ "openkeito-split-x": "0.3" });
  const seen = [];
  const s = new Splitter(handle, {
    container,
    property: "--model-fraction",
    axis: "x",
    limits: { min: 0.2, max: 0.7, fallback: 0.36 },
    storage,
    storageKey: "openkeito-split-x",
    onChange: (f) => seen.push(f),
  });
  // Where it was left last time, and an accessible separator.
  assert.equal(container.style.get("--model-fraction"), "0.3");
  assert.equal(handle.getAttribute("role"), "separator");
  assert.equal(handle.getAttribute("aria-orientation"), "vertical");
  assert.equal(handle.getAttribute("aria-valuenow"), "30");
  assert.equal(handle.getAttribute("tabindex"), "0");

  // Held at its start and dragged to x = 600: a half.
  handle.fire("pointerdown", { button: 0, pointerId: 1, clientX: 400 });
  assert.equal(handle.classList.contains("dragging"), true);
  handle.fire("pointermove", { pointerId: 1, clientX: 600 });
  assert.equal(container.style.get("--model-fraction"), "0.5");
  assert.equal(storage.map.get("openkeito-split-x"), "0.3"); // kept only when let go
  handle.fire("pointerup", { pointerId: 1, clientX: 600 });
  assert.equal(handle.classList.contains("dragging"), false);
  assert.equal(storage.map.get("openkeito-split-x"), "0.5");
  // Beyond the limit, and a move without a press does nothing.
  handle.fire("pointermove", { pointerId: 1, clientX: 1090 });
  assert.equal(s.value, 0.5);
  handle.fire("pointerdown", { button: 0, pointerId: 2, clientX: 600 });
  handle.fire("pointermove", { pointerId: 2, clientX: 1090 });
  handle.fire("pointerup", { pointerId: 2 });
  assert.equal(s.value, 0.7);
  // A right button does not drag.
  handle.fire("pointerdown", { button: 2, pointerId: 3, clientX: 600 });
  handle.fire("pointermove", { pointerId: 3, clientX: 300 });
  assert.equal(s.value, 0.7);

  // Keys, and a double-click back to the default.
  const ev = handle.fire("keydown", { key: "Home" });
  assert.equal(ev.defaultPrevented, true);
  assert.equal(s.value, 0.2);
  handle.fire("keydown", { key: "ArrowRight" });
  assert.ok(Math.abs(s.value - 0.22) < 1e-12);
  assert.equal(handle.fire("keydown", { key: "Tab" }).defaultPrevented, undefined);
  handle.fire("dblclick");
  assert.equal(s.value, 0.36);
  assert.equal(storage.map.get("openkeito-split-x"), "0.36");
  assert.ok(seen.length >= 6);
});

test("the border follows the pointer: the content box less the border, and where it is held", () => {
  // 12 px of padding on either side and a border of 10 px: 1000 px of a 1034 px box.
  assert.deepEqual(dragFrame({ start: 100, size: 1034 }, [12, 12], 10), { start: 112, size: 1000 });
  // Held 4 px into the border: the pointer at 616 puts the border at 612, a half.
  const frame = dragFrame({ start: 100, size: 1034 }, [12, 12], 10, 4);
  assert.equal(fractionAt(616, frame.start, frame.size), 0.5);
});

test("a horizontal border works on the height", () => {
  const handle = element({ left: 0, top: 600, width: 800, height: 10 });
  const container = element({ left: 0, top: 100, width: 800, height: 1010 });
  const s = new Splitter(handle, { container, property: "--diagram-fraction", axis: "y", limits: { min: 0.15, max: 0.85, fallback: 0.5 } });
  assert.equal(handle.getAttribute("aria-orientation"), "horizontal");
  assert.equal(s.value, 0.5);
  handle.fire("pointerdown", { button: 0, pointerId: 1, clientY: 600 });
  handle.fire("pointermove", { pointerId: 1, clientY: 400, clientX: 999 });
  handle.fire("pointerup", { pointerId: 1 });
  assert.ok(Math.abs(s.value - 0.3) < 1e-12);
});

test("every element the page script looks up is in index.html, once", () => {
  const ids = new Set([...main.matchAll(/\$\("([^"]+)"\)/g)].map((m) => m[1]));
  for (const m of main.matchAll(/\$\(`mode-\$\{name\}`\)/g)) void m;
  for (const name of ["json", "form", "diagnostics"]) ids.add(`mode-${name}`);
  assert.ok(ids.size > 40, `${ids.size} ids`);
  for (const id of ids) {
    const count = [...html.matchAll(new RegExp(`id="${id}"`, "g"))].length;
    assert.equal(count, 1, `id="${id}" in index.html`);
  }
});

test("the layout: a bar with the example, the file, the run and the state; the model tabs; the diagram over the result tabs", () => {
  const bar = html.slice(html.indexOf('<header class="app-bar">'), html.indexOf("</header>"));
  for (const id of ["example", "new-model", "open-model", "save-model", "run", "scan", "stop", "reset", "status", "diagnostics-jump", "theme"]) {
    assert.ok(bar.includes(`id="${id}"`), `${id} in the bar`);
  }
  // Every tab controls a panel that exists, and only the first of a list is selected.
  const tabLists = [...html.matchAll(/<div class="tabs[^"]*" role="tablist"[^>]*>([\s\S]*?)<\/div>/g)].map((m) => m[1]);
  assert.equal(tabLists.length, 2);
  const [modelTabs, resultTabs] = tabLists.map((list) => [...list.matchAll(/<button[^>]*role="tab"[^>]*>/g)].map((m) => m[0]));
  assert.deepEqual(modelTabs.map((t) => /id="([^"]+)"/.exec(t)[1]), ["mode-json", "mode-form", "mode-diagnostics"]);
  assert.deepEqual(
    resultTabs.map((t) => /id="([^"]+)"/.exec(t)[1]),
    ["tab-waveforms", "tab-scan", "tab-summary", "tab-events", "tab-batch"],
  );
  for (const tabs of [modelTabs, resultTabs]) {
    tabs.forEach((t, k) => {
      const panel = /aria-controls="([^"]+)"/.exec(t)[1];
      assert.ok(html.includes(`id="${panel}"`), panel);
      assert.equal(t.includes('aria-selected="true"'), k === 0, t);
    });
  }
  // The diagram is not a tab: it is above the tabs, with a border between.
  const results = html.slice(html.indexOf('id="results"'));
  assert.ok(results.indexOf('id="panel-diagram"') < results.indexOf('id="split-y"'));
  assert.ok(results.indexOf('id="split-y"') < results.indexOf('role="tablist"'));
  const workspace = html.slice(html.indexOf('id="workspace"'));
  assert.ok(workspace.indexOf('id="model"') < workspace.indexOf('id="split-x"'));
  assert.ok(workspace.indexOf('id="split-x"') < workspace.indexOf('id="results"'));
});

test("Fit fits the height only where the page gives the frame its height", () => {
  const saved = globalThis.getComputedStyle;
  try {
    delete globalThis.getComputedStyle;
    assert.equal(fitsHeight({}), false);
    globalThis.getComputedStyle = (view) => ({ getPropertyValue: (name) => (name === "--diagram-fit" ? view.fit : "") });
    assert.equal(fitsHeight({ fit: " contain" }), true);
    assert.equal(fitsHeight({ fit: "width" }), false);
    assert.equal(fitsHeight({ fit: "" }), false);
    globalThis.getComputedStyle = () => { throw new Error("not an element"); };
    assert.equal(fitsHeight({}), false);
  } finally {
    if (saved) globalThis.getComputedStyle = saved;
    else delete globalThis.getComputedStyle;
  }
  // The wide layout asks for it; the narrow one, where the frame takes the height of the diagram, does not.
  const css = readFileSync(new URL("style.css", web), "utf8");
  const narrow = css.slice(css.indexOf("@media (max-width: 1199px)"));
  assert.match(css.slice(0, css.indexOf("@media (max-width: 1199px)")), /\.diagram-area \.diagram-view \{\s*--diagram-fit: contain;/);
  assert.match(narrow, /\.diagram-area \.diagram-view \{\s*--diagram-fit: width;/);
});

test("Fit: the width and the height when the whole diagram stays readable, else the width", () => {
  // A wide diagram in a low frame: the height decides (0.8 of 400 px of 500).
  assert.equal(fitScale(1000, 400, { width: 500, height: 500 }), 0.8);
  // Not larger than 1.5, not smaller than 0.75.
  assert.equal(fitScale(1000, 2000, { width: 100, height: 100 }), 1.5);
  assert.equal(fitScale(100, 0, { width: 1000, height: 100 }), 0.75);
  // A tall diagram that would have to be smaller than 0.75: the width (it scrolls).
  assert.equal(fitScale(874, 295, { width: 835, height: 985 }), 874 / 835);
  // No height to fit, or nothing to place.
  assert.equal(fitScale(900, 0, { width: 600, height: 900 }), 1.5);
  assert.equal(fitScale(0, 300, { width: 600, height: 900 }), 1);
  assert.equal(fitScale(900, 300, null), 1);
});
