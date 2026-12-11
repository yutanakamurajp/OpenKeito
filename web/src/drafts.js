// Edits of a model kept in this browser (`localStorage`), so that a reload or
// the choice of another example does not lose them. Nothing is sent anywhere.
//
// An example has one draft, under its file name: the edited text, removed
// again when the text is the example once more. The reader's own model (opened
// from a file, or started with "New") has one slot, `OWN`: its name, the text
// it started from and the text now.
//
// Storage can be missing or full (a private window, a quota): every call then
// does nothing and says so by its return value, and the page goes on.

const PREFIX = "openkeito-draft:";

/// The source of the reader's own model.
export const OWN = "@own";

export class DraftStore {
  /// `storage`: an object with getItem, setItem, removeItem, key and length
  /// (`localStorage`), or null.
  constructor(storage) {
    this.storage = storage ?? null;
  }

  /// The edited text of an example, or null.
  get(source) {
    if (source === OWN) return this.getOwn()?.text ?? null;
    try {
      return this.storage?.getItem(PREFIX + source) ?? null;
    } catch {
      return null;
    }
  }

  /// Keeps `text` as the draft of an example, or removes the draft when the
  /// text is the example's own (`original`). True when the storage has it so.
  set(source, text, original) {
    if (!this.storage || typeof source !== "string" || source === "" || source === OWN) return false;
    try {
      if (text === original) this.storage.removeItem(PREFIX + source);
      else this.storage.setItem(PREFIX + source, text);
      return true;
    } catch {
      return false;
    }
  }

  /// The reader's own model: { name, original, text }, or null.
  getOwn() {
    try {
      const raw = this.storage?.getItem(PREFIX + OWN);
      if (!raw) return null;
      const own = JSON.parse(raw);
      if (typeof own?.text !== "string") return null;
      return {
        name: typeof own.name === "string" ? own.name : "model.json",
        original: typeof own.original === "string" ? own.original : own.text,
        text: own.text,
      };
    } catch {
      return null;
    }
  }

  /// Keeps the reader's own model. True when the storage has it.
  setOwn({ name, original, text }) {
    if (!this.storage) return false;
    try {
      this.storage.setItem(PREFIX + OWN, JSON.stringify({ name, original, text }));
      return true;
    } catch {
      return false;
    }
  }

  remove(source) {
    try {
      this.storage?.removeItem(PREFIX + source);
    } catch {
      // Nothing to do without storage.
    }
  }

  /// The sources that have a draft: example files, and `OWN`.
  list() {
    const sources = [];
    try {
      for (let i = 0; i < (this.storage?.length ?? 0); i += 1) {
        const key = this.storage.key(i);
        if (typeof key === "string" && key.startsWith(PREFIX)) sources.push(key.slice(PREFIX.length));
      }
    } catch {
      return [];
    }
    return sources.sort();
  }

  /// Removes every draft; returns how many there were.
  clear() {
    const sources = this.list();
    for (const source of sources) this.remove(source);
    return sources.length;
  }
}

/// What the line about the kept edits says, or "" when nothing is kept.
export function draftsLine(sources) {
  const examples = sources.filter((s) => s !== OWN).length;
  const parts = [];
  if (examples > 0) parts.push(`edits of ${examples} example${examples === 1 ? "" : "s"}`);
  if (sources.includes(OWN)) parts.push("your own model");
  if (parts.length === 0) return "";
  return `Kept in this browser only: ${parts.join(" and ")}.`;
}
