// The model as a file: the name it is saved under, the model that "New"
// starts from, and the reading of an opened file.

/// The newest version of the model format (docs/model.md): `formatVersion()`
/// of the WebAssembly module, which the tests compare it with. It is written
/// out here so that "New" needs no module.
export const FORMAT_VERSION = "0.21";

/// The model that "New" starts from: a source, a resistor and a capacitor,
/// valid and quick to run, to be changed into what the reader wants.
export const NEW_MODEL = `{
  "format": "openkeito-model",
  "version": "${FORMAT_VERSION}",
  "name": "new model",
  "description": "A 1 V step on R = 100 ohm and C = 10 uF (time constant 1 ms). Change it into your circuit.",
  "simulation": {
    "time_step_s": 1e-5,
    "end_time_s": 0.005
  },
  "components": [
    {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {"type": "dc", "value": 1.0}},
    {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 100.0},
    {"type": "capacitor", "name": "C1", "nodes": ["n2", "gnd"], "capacitance_f": 1e-5}
  ],
  "outputs": [
    {"type": "node_voltage", "node": "n2"},
    {"type": "branch_current", "component": "R1"}
  ]
}
`;

/// The file name to save `text` under: `preferred` (the example or the file
/// it came from) when there is one, else the `name` of the model made safe
/// for a file system, else `model.json`.
export function modelFileName(text, preferred = "") {
  if (typeof preferred === "string" && preferred.trim() !== "") {
    const name = safeName(preferred.trim().replace(/\.json$/i, ""));
    if (name) return `${name}.json`;
  }
  let modelName = "";
  try {
    const model = JSON.parse(text);
    if (typeof model?.name === "string") modelName = model.name;
  } catch {
    // An unreadable text is saved as it is, under the default name.
  }
  const name = safeName(modelName);
  return name ? `${name}.json` : "model.json";
}

function safeName(name) {
  return name
    .replace(/[^A-Za-z0-9._-]+/g, "_")
    .replace(/^[._]+|[._]+$/g, "")
    .slice(0, 80);
}

/// The largest file "Open" reads (a model of 10 000 components is about 2 MB).
export const MAX_OPEN_BYTES = 20 * 1024 * 1024;

/// Checks a file before it is read: null when it can be opened, else why not.
export function openProblem(file) {
  if (!file) return "No file was chosen.";
  if (file.size > MAX_OPEN_BYTES) {
    return `${file.name} is ${(file.size / 1048576).toFixed(1)} MB; this page opens models up to ${MAX_OPEN_BYTES / 1048576} MB.`;
  }
  return null;
}

/// Says what an opened text is: "model", "layout" (an openkeito-layout
/// sidecar, which belongs to "Import layout"), or "text" (anything else,
/// which the diagnostics explain).
export function openedKind(text) {
  try {
    const value = JSON.parse(text);
    if (value && typeof value === "object" && value.format === "openkeito-layout") return "layout";
    if (value && typeof value === "object" && value.format === "openkeito-model") return "model";
  } catch {
    // Not JSON: the diagnostics say where.
  }
  return "text";
}
