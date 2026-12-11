// A small helper to build elements without markup in strings.

/// Appends `children` (nested arrays flattened; null, undefined and false
/// left out) a slice at a time: spread as arguments at once, the 100 000
/// options of a large model overflow the stack.
export function appendAll(node, children) {
  const list = children.flat(Infinity).filter((c) => c !== null && c !== undefined && c !== false);
  for (let i = 0; i < list.length; i += 2048) node.append(...list.slice(i, i + 2048));
  return node;
}

/// h("button", { class: "x", onclick: f, disabled: true }, "Text", child)
export function h(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === null || value === false) continue;
    if (key === "class") node.className = value;
    else if (key === "text") node.textContent = value;
    else if (key.startsWith("on")) node.addEventListener(key.slice(2), value);
    else if (typeof value === "boolean" && key in node) node[key] = value;
    else node.setAttribute(key, value === true ? "" : String(value));
  }
  return appendAll(node, children);
}

/// Replaces the content of `node`; null, undefined and false are left out.
export function fill(node, ...children) {
  node.replaceChildren();
  return appendAll(node, children);
}
