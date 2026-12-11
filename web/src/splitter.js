// The borders between the parts of the page that can be moved: between the
// model and the results (vertical), and between the diagram and the tabs
// below it (horizontal). A border keeps a fraction of its container, written
// as a CSS custom property of that container, and remembers it in the browser.
//
// Pointer: drag. Keyboard (the border is focusable, role "separator"):
// arrows move by 2 %, Page Up/Down by 10 %, Home/End to the limits, Enter
// back to the default. Double-click: back to the default.

/// `value` held between `min` and `max`; the default when it is no number.
export function clampFraction(value, { min = 0.2, max = 0.8, fallback = 0.5 } = {}) {
  if (typeof value !== "number" || !Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, value));
}

/// The fraction of the container (from `start`, of length `size`) at which
/// the pointer is (`at`), held between the limits.
export function fractionAt(at, start, size, limits = {}) {
  if (!(size > 0)) return clampFraction(undefined, limits);
  return clampFraction((at - start) / size, limits);
}

/// The fraction after a key, or null when the key does not move the border.
export function fractionAfterKey(key, value, { min = 0.2, max = 0.8, fallback = 0.5 } = {}) {
  const step = { ArrowLeft: -0.02, ArrowUp: -0.02, ArrowRight: 0.02, ArrowDown: 0.02, PageUp: -0.1, PageDown: 0.1 }[key];
  if (step !== undefined) return clampFraction(value + step, { min, max, fallback });
  if (key === "Home") return min;
  if (key === "End") return max;
  if (key === "Enter") return fallback;
  return null;
}

/// Reads a fraction kept in `storage` (null when there is none or no storage).
export function storedFraction(storage, key, limits = {}) {
  try {
    const raw = storage?.getItem(key);
    if (raw === null || raw === undefined) return null;
    const value = Number(raw);
    return Number.isFinite(value) ? clampFraction(value, limits) : null;
  } catch {
    return null;
  }
}

/// The start and the length that the fraction is of, as the CSS of the page
/// takes it: the content box of the container (`rect` less `padding`, the two
/// paddings along the axis) less the border itself (`handle` long). `grab`:
/// where the pointer holds the border, from its start, so that it does not jump.
export function dragFrame(rect, padding, handle, grab = 0) {
  const [before, after] = padding;
  return { start: rect.start + before + grab, size: rect.size - before - after - handle };
}

function paddingAlong(element, axis) {
  if (typeof getComputedStyle !== "function") return [0, 0];
  try {
    const style = getComputedStyle(element);
    const read = (name) => Number.parseFloat(style.getPropertyValue(name)) || 0;
    return axis === "x" ? [read("padding-left"), read("padding-right")] : [read("padding-top"), read("padding-bottom")];
  } catch {
    return [0, 0];
  }
}

export class Splitter {
  /// handle: the border element; container: the element whose custom
  /// property `property` holds the fraction; axis: "x" (a vertical border,
  /// moved left and right) or "y"; limits: { min, max, fallback };
  /// storage and storageKey: where it is remembered; onChange(fraction).
  constructor(handle, { container, property, axis = "x", limits = {}, storage = null, storageKey = "", onChange = () => {} }) {
    this.handle = handle;
    this.container = container;
    this.property = property;
    this.axis = axis;
    this.limits = { min: 0.2, max: 0.8, fallback: 0.5, ...limits };
    this.storage = storage;
    this.storageKey = storageKey;
    this.onChange = onChange;
    this.dragging = null;
    handle.setAttribute("role", "separator");
    handle.setAttribute("aria-orientation", axis === "x" ? "vertical" : "horizontal");
    handle.setAttribute("aria-valuemin", String(Math.round(this.limits.min * 100)));
    handle.setAttribute("aria-valuemax", String(Math.round(this.limits.max * 100)));
    if (!handle.hasAttribute("tabindex")) handle.setAttribute("tabindex", "0");
    this.set(storedFraction(storage, storageKey, this.limits) ?? this.limits.fallback, { keep: false });

    handle.addEventListener("pointerdown", (event) => this.down(event));
    handle.addEventListener("pointermove", (event) => this.move(event));
    handle.addEventListener("pointerup", (event) => this.up(event));
    handle.addEventListener("pointercancel", (event) => this.up(event));
    handle.addEventListener("dblclick", () => this.set(this.limits.fallback));
    handle.addEventListener("keydown", (event) => {
      const next = fractionAfterKey(event.key, this.value, this.limits);
      if (next === null) return;
      event.preventDefault();
      this.set(next);
    });
  }

  /// Sets the fraction; `keep`: remember it.
  set(value, { keep = true } = {}) {
    this.value = clampFraction(value, this.limits);
    this.container.style.setProperty(this.property, String(this.value));
    this.handle.setAttribute("aria-valuenow", String(Math.round(this.value * 100)));
    if (keep) {
      try {
        this.storage?.setItem(this.storageKey, String(this.value));
      } catch {
        // Without storage the border stays where it is for this visit.
      }
    }
    this.onChange(this.value);
  }

  down(event) {
    if (event.button !== undefined && event.button !== 0) return;
    const x = this.axis === "x";
    const rect = this.container.getBoundingClientRect();
    const own = this.handle.getBoundingClientRect();
    const at = x ? event.clientX : event.clientY;
    const handleStart = x ? own.left : own.top;
    this.dragging = dragFrame(
      { start: x ? rect.left : rect.top, size: x ? rect.width : rect.height },
      paddingAlong(this.container, this.axis),
      x ? own.width : own.height,
      Number.isFinite(at) ? at - handleStart : 0,
    );
    try {
      this.handle.setPointerCapture?.(event.pointerId);
    } catch {
      // A pointer that cannot be captured still drags while it is over the border.
    }
    this.handle.classList.add("dragging");
    event.preventDefault?.();
  }

  move(event) {
    if (!this.dragging) return;
    const at = this.axis === "x" ? event.clientX : event.clientY;
    this.set(fractionAt(at, this.dragging.start, this.dragging.size, this.limits), { keep: false });
  }

  up(event) {
    if (!this.dragging) return;
    this.dragging = null;
    this.handle.classList.remove("dragging");
    try {
      this.handle.releasePointerCapture?.(event.pointerId);
    } catch {
      // Released already.
    }
    this.set(this.value);
  }
}
