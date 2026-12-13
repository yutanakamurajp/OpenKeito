//! Control DLLs with the IEEE/Cigre DLL interface (the real-code interface
//! of CIGRE TB 958), the block type `dll`.
//!
//! A DLL is loaded with the Win32 functions `LoadLibraryExW` and
//! `GetProcAddress`, only on Windows x64 and only when the solver is built
//! with the feature `dll` (off by default). Elsewhere every `dll` block is
//! reported (E321) and nothing is loaded.
//!
//! The order of the calls (what the public description of the interface
//! does not fix is OpenKeito's rule, docs/numerical-method.md):
//!
//! 1. `Model_GetInfo`: the ports, parameters, states and sample time are
//!    compared with the block (`check`, also by `openkeito validate`).
//! 2. The host allocates the instance, the buffers of the inputs, outputs
//!    and parameters (C structures of the ports and parameters in their
//!    order, natural alignment) and the state arrays; the parameters get the
//!    defaults of the DLL and then the values of the block.
//! 3. `Model_FirstCall` (when the DLL has it), `Model_CheckParameters`,
//!    `Model_Initialize`, with the outputs at 0.
//! 4. At t = 0 and every `FixedStepBaseSampleTime` (an integer multiple of
//!    the time step): `Time`, the inputs, `Model_Outputs`. The outputs are
//!    held in between.
//! 5. `Model_Terminate` at the end of the run, also after a failure.
//!
//! `Model_Iterate` and `Model_PrintInfo` are not called.

// Without the loader, the comparison of a block with a DLL is used by the
// tests only.
#![cfg_attr(
    not(all(feature = "dll", windows, target_arch = "x86_64")),
    allow(dead_code)
)]

#[cfg(all(feature = "dll", windows, target_arch = "x86_64"))]
mod ffi;
#[cfg(all(feature = "dll", windows, target_arch = "x86_64"))]
mod host;

use std::path::Path;

use openkeito_model::{self as model, Diagnostic};
use serde::Serialize;

#[cfg(all(feature = "dll", windows, target_arch = "x86_64"))]
pub(crate) use host::{Instance, Opened};

/// Without the loader there is no instance.
#[cfg(not(all(feature = "dll", windows, target_arch = "x86_64")))]
pub(crate) enum Instance {}

/// Without the loader no DLL is opened.
#[cfg(not(all(feature = "dll", windows, target_arch = "x86_64")))]
pub(crate) enum Opened {}

#[cfg(not(all(feature = "dll", windows, target_arch = "x86_64")))]
impl Opened {
    pub fn instance(self, _b: &model::Dll) -> Instance {
        match self {}
    }
}

#[cfg(not(all(feature = "dll", windows, target_arch = "x86_64")))]
impl Instance {
    pub fn every_steps(&self) -> u64 {
        match *self {}
    }
    pub fn initialize(&mut self) -> Result<(), (&'static str, String)> {
        match *self {}
    }
    pub fn call(&mut self, _t: f64, _inputs: &[f64], _out: &mut [f64]) -> Result<(), String> {
        match *self {}
    }
    pub fn keep_states(&mut self) {
        match *self {}
    }
    pub fn restore_states(&mut self) {
        match *self {}
    }
    pub fn finish(&mut self) -> DllReport {
        match *self {}
    }
}

/// True when this build loads control DLLs.
pub fn supported() -> bool {
    cfg!(all(feature = "dll", windows, target_arch = "x86_64"))
}

/// What a run tells about one dll block (in `summary.json`).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DllReport {
    /// Name of the block.
    pub block: String,
    /// `path` of the block.
    pub path: String,
    /// `ModelName` and `ModelVersion` of the DLL.
    pub model_name: String,
    pub model_version: String,
    /// `DLLInterfaceVersion`, as "1.1.0.0".
    pub interface_version: String,
    /// `FixedStepBaseSampleTime`, and the time steps from one call to the
    /// next.
    pub sample_time_s: f64,
    pub every_steps: u64,
    /// Calls of `Model_Outputs`.
    pub calls: u64,
    /// Calls that returned a message (return value 1), and the first one.
    pub messages: u64,
    pub first_message: Option<String>,
    /// What `Model_Terminate` returned when it failed.
    pub terminate_error: Option<String>,
}

/// A port of the DLL as `Model_GetInfo` gives it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Port {
    pub name: String,
    pub data_type: i32,
    pub width: i32,
}

/// A parameter of the DLL. `min` and `max` are read as numbers of its type.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Parameter {
    pub name: String,
    pub data_type: i32,
    pub min: f64,
    pub max: f64,
}

/// What `Model_GetInfo` gives, as Rust values.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Info {
    pub interface_version: [u8; 4],
    pub model_name: String,
    pub model_version: String,
    pub sample_time_s: f64,
    pub emt_rms_mode: u8,
    pub inputs: Vec<Port>,
    pub outputs: Vec<Port>,
    pub parameters: Vec<Parameter>,
    pub states: [i32; 3],
}

impl Info {
    pub fn version_text(&self) -> String {
        let v = self.interface_version;
        format!("{}.{}.{}.{}", v[0], v[1], v[2], v[3])
    }
}

/// The name of a data type, its size in bytes and the range of an integer
/// type.
pub(crate) type TypeInfo = (&'static str, usize, Option<(f64, f64)>);

/// The data types by their numbers in the interface (1 char_T to 9
/// real64_T; 10 is c_string_T, which is not passed as a number): name, size
/// in bytes (also the alignment), and the range of an integer type.
pub(crate) fn data_type(t: i32) -> Option<TypeInfo> {
    Some(match t {
        1 => ("char_T", 1, Some((-128.0, 127.0))),
        2 => ("int8_T", 1, Some((-128.0, 127.0))),
        3 => ("uint8_T", 1, Some((0.0, 255.0))),
        4 => ("int16_T", 2, Some((-32768.0, 32767.0))),
        5 => ("uint16_T", 2, Some((0.0, 65535.0))),
        6 => ("int32_T", 4, Some((-2147483648.0, 2147483647.0))),
        7 => ("uint32_T", 4, Some((0.0, 4294967295.0))),
        8 => ("real32_T", 4, None),
        9 => ("real64_T", 8, None),
        _ => return None,
    })
}

/// The number of c_string_T, a pointer to a string (8 bytes on x64).
pub(crate) const C_STRING: i32 = 10;

/// The name of a data type, also of one that is not read.
fn type_name(t: i32) -> String {
    match (t, data_type(t)) {
        (_, Some((name, _, _))) => name.to_string(),
        (10, None) => "c_string_T".to_string(),
        _ => format!("unknown data type {t}"),
    }
}

/// The size in bytes of a value of the data type `t` in a structure: that
/// of a type of the interface, 8 for a c_string_T (a pointer on x64). A type
/// outside the interface, which `compare` refuses (E325, E326) before a
/// structure is laid out, takes 8 bytes, as `put` and `get` of the host
/// write and read it.
pub(crate) fn type_size(t: i32) -> usize {
    data_type(t).map_or(8, |(_, size, _)| size)
}

/// The offsets of the values of a C structure whose fields are the given
/// (data type, count) in order: arrays of `count` values, each field at a
/// multiple of the size of its type (`type_size`). Returns the (offset, data
/// type) of every value and the size of the structure (a multiple of its
/// largest field).
pub(crate) fn layout(fields: &[(i32, usize)]) -> (Vec<(usize, i32)>, usize) {
    let mut slots = Vec::new();
    let (mut offset, mut align) = (0usize, 1usize);
    for &(t, count) in fields {
        let size = type_size(t);
        offset = offset.div_ceil(size) * size;
        align = align.max(size);
        for k in 0..count {
            slots.push((offset + k * size, t));
        }
        offset += count * size;
    }
    (slots, offset.div_ceil(align) * align)
}

/// The number of time steps from one call to the next, when the sample time
/// is an integer multiple of `h`.
pub(crate) fn steps_per_call(sample_time_s: f64, h: f64) -> Option<u64> {
    if !(sample_time_s.is_finite() && sample_time_s > 0.0 && h > 0.0) {
        return None;
    }
    let ratio = sample_time_s / h;
    let m = ratio.round();
    (m >= 1.0 && (ratio - m).abs() <= 1e-9 * m).then_some(m as u64)
}

fn ports_text(ports: &[Port]) -> String {
    if ports.is_empty() {
        return "none".to_string();
    }
    ports
        .iter()
        .map(|p| {
            if p.width == 1 {
                p.name.clone()
            } else {
                format!("{}[{}]", p.name, p.width)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The total width of the ports.
fn width(ports: &[Port]) -> i64 {
    ports.iter().map(|p| i64::from(p.width.max(0))).sum()
}

/// Compares a block with what its DLL says (E324–E327). `p` is the path of
/// the block, `h` the time step. Returns the number of time steps from one
/// call of the DLL to the next (`steps_per_call`), `None` with E327.
pub(crate) fn compare(
    block: &model::Dll,
    p: &str,
    info: &Info,
    h: f64,
    d: &mut Vec<Diagnostic>,
) -> Option<u64> {
    let name = &block.name;
    if info.interface_version[0] != 1 {
        d.push(Diagnostic::error(
            "E324",
            format!("{p}.path"),
            format!(
                "the DLL of \"{name}\" has the interface version {}; OpenKeito reads version 1 \
                 (1.x.y.z) of the IEEE/Cigre DLL interface",
                info.version_text()
            ),
            "Use a build of the DLL for version 1 of the interface (V1.1), or ask its \
             supplier for one.",
        ));
    }
    if info.emt_rms_mode == 2 {
        d.push(Diagnostic::error(
            "E324",
            format!("{p}.path"),
            format!("the DLL of \"{name}\" is a model for RMS simulations only (EMT_RMS_Mode 2)"),
            "OpenKeito is an EMT simulator: use the EMT version of the model (EMT_RMS_Mode 1 \
             or 3).",
        ));
    }
    for (field, ports, given, what) in [
        ("inputs", &info.inputs, block.inputs.len(), "signals"),
        ("outputs", &info.outputs, block.outputs.len(), "names"),
    ] {
        for port in ports.iter() {
            if port.width < 1 {
                d.push(Diagnostic::error(
                    "E325",
                    format!("{p}.{field}"),
                    format!(
                        "the {} port \"{}\" of the DLL of \"{name}\" has the width {}",
                        &field[..field.len() - 1],
                        port.name,
                        port.width
                    ),
                    "A port carries at least one value: the DLL is not usable as it is; ask \
                     its supplier.",
                ));
            }
            if data_type(port.data_type).is_none() {
                d.push(Diagnostic::error(
                    "E325",
                    format!("{p}.{field}"),
                    format!(
                        "the {} port \"{}\" of the DLL of \"{name}\" has the type {}, which \
                         OpenKeito does not pass",
                        &field[..field.len() - 1],
                        port.name,
                        type_name(port.data_type)
                    ),
                    "Ports carry numbers: char_T, the integer types (int8_T to uint32_T), \
                     real32_T and real64_T. Use a version of the DLL without string ports.",
                ));
            }
        }
        let total = width(ports);
        if total != given as i64 {
            d.push(Diagnostic::error(
                "E325",
                format!("{p}.{field}"),
                format!(
                    "\"{name}\" gives {given} {what} in {field}, but the {} ports of its DLL \
                     ({} \"{}\") carry {total} values: {}",
                    &field[..field.len() - 1],
                    info.model_name,
                    block.path,
                    ports_text(ports)
                ),
                format!(
                    "List one entry in {field} for every value of these ports, in this order \
                     (a port [w] takes w entries)."
                ),
            ));
        }
    }
    // Every parameter of the DLL has a place in the structure of the
    // parameters, also one that the block leaves out: a type that the
    // interface does not define has no known size, and the parameters after
    // it would be written at the wrong places.
    for param in &info.parameters {
        if data_type(param.data_type).is_none() && param.data_type != C_STRING {
            d.push(Diagnostic::error(
                "E326",
                format!("{p}.path"),
                format!(
                    "the parameter \"{}\" of the DLL of \"{name}\" has the {}, so OpenKeito \
                     cannot lay out the structure of its parameters",
                    param.name,
                    type_name(param.data_type)
                ),
                "The interface defines the data types 1 (char_T) to 10 (c_string_T): the DLL is \
                 not usable as it is. Use a build of the DLL that follows the interface, or ask \
                 its supplier.",
            ));
        }
    }
    for (key, &value) in &block.parameters {
        let path = format!("{p}.parameters.{key}");
        let Some(param) = info.parameters.iter().find(|q| &q.name == key) else {
            let names: Vec<&str> = info.parameters.iter().map(|q| q.name.as_str()).collect();
            d.push(Diagnostic::error(
                "E326",
                path,
                format!("the DLL of \"{name}\" has no parameter \"{key}\""),
                format!(
                    "Its parameters are: {}. Names are compared as written (upper and lower \
                     case).",
                    if names.is_empty() {
                        "none".to_string()
                    } else {
                        names.join(", ")
                    }
                ),
            ));
            continue;
        };
        let Some((type_text, _, range)) = data_type(param.data_type) else {
            if param.data_type != C_STRING {
                // Said above for the DLL.
                continue;
            }
            d.push(Diagnostic::error(
                "E326",
                path,
                format!(
                    "the parameter \"{key}\" of the DLL of \"{name}\" has the type {}, which \
                     cannot be given in a model",
                    type_name(param.data_type)
                ),
                "Leave it out: the DLL keeps its default value.",
            ));
            continue;
        };
        if let Some((lo, hi)) = range {
            if value.fract() != 0.0 || value < lo || value > hi {
                d.push(Diagnostic::error(
                    "E326",
                    path,
                    format!(
                        "the parameter \"{key}\" of the DLL of \"{name}\" is of type \
                         {type_text}, which does not hold {value}"
                    ),
                    format!("Give an integer from {lo} to {hi}."),
                ));
                continue;
            }
        } else if param.data_type == 8 && value.abs() > f64::from(f32::MAX) {
            d.push(Diagnostic::error(
                "E326",
                path,
                format!(
                    "the parameter \"{key}\" of the DLL of \"{name}\" is of type real32_T, \
                     which does not hold {value}"
                ),
                "Give a value within +/-3.4e38.",
            ));
            continue;
        }
        // A range is checked where the DLL gives one (minimum below maximum).
        if param.min < param.max && !(param.min..=param.max).contains(&value) {
            d.push(Diagnostic::error(
                "E326",
                path,
                format!(
                    "the parameter \"{key}\" of the DLL of \"{name}\" is {value}, outside its \
                     range from {} to {}",
                    param.min, param.max
                ),
                "Give a value within the range of the DLL.",
            ));
        }
    }
    let every = steps_per_call(info.sample_time_s, h);
    if every.is_none() {
        let t = info.sample_time_s;
        d.push(Diagnostic::error(
            "E327",
            format!("{p}.path"),
            if t.is_finite() && t > 0.0 {
                format!(
                    "the sample time of the DLL of \"{name}\" (FixedStepBaseSampleTime = {t:e} \
                     s) is not an integer multiple of time_step_s ({h:e} s): their ratio is {}",
                    t / h
                )
            } else {
                format!(
                    "the DLL of \"{name}\" gives the sample time {t:e} s \
                     (FixedStepBaseSampleTime), which is not a positive number"
                )
            },
            "The DLL is called every sample time and its outputs are held in between, so the \
             sample time must be time_step_s times an integer (1, 2, 3, ...). Set \
             time_step_s to the sample time of the DLL or to an integer fraction of it.",
        ));
    }
    every
}

/// E321 for every dll block of a model, in a build that does not load DLLs.
#[cfg(not(all(feature = "dll", windows, target_arch = "x86_64")))]
fn not_supported(m: &model::Model) -> Vec<Diagnostic> {
    let blocks = dll_blocks(m);
    blocks
        .iter()
        .map(|(i, b)| {
            Diagnostic::error(
                "E321",
                format!("controls[{i}]"),
                format!(
                    "\"{}\" is a dll block, and this build of OpenKeito does not load control \
                     DLLs",
                    b.name
                ),
                if cfg!(all(windows, target_arch = "x86_64")) {
                    "Control DLLs are loaded by the command built with the feature dll: `cargo \
                     build --release -p openkeito-cli --features dll` (Windows x64). The browser \
                     page and the MCP server never load them."
                } else {
                    "Control DLLs are loaded on Windows x64 only, by the command built with the \
                     feature dll. The browser page and the MCP server never load them."
                },
            )
        })
        .collect()
}

/// The dll blocks of a model, with their indices among the controls.
fn dll_blocks(m: &model::Model) -> Vec<(usize, &model::Dll)> {
    m.controls
        .iter()
        .enumerate()
        .filter_map(|(i, c)| match c {
            model::Control::Dll(b) => Some((i, b)),
            _ => None,
        })
        .collect()
}

/// The diagnostics of the dll blocks of a validated model that the DLLs
/// themselves give: a file that cannot be loaded or lacks a function (E323),
/// and the comparison of the block with the DLL (E324–E327). Paths are
/// relative to `dir`. Without the loader, E321 for every block. Nothing for a
/// model without dll blocks. The DLLs are loaded and released again
/// (`PreparedModel::new` keeps them).
pub fn check(validated: &model::ValidatedModel, dir: &Path) -> Vec<Diagnostic> {
    open(validated.model(), dir).err().unwrap_or_default()
}

/// Loads the DLLs of the dll blocks of a validated model and compares them
/// with their blocks: by the index of the block among the controls, the
/// opened DLL of a dll block and `None` for the other blocks (an empty list
/// for a model without dll blocks). Or the diagnostics of `check`.
pub(crate) fn open(m: &model::Model, dir: &Path) -> Result<Vec<Option<Opened>>, Vec<Diagnostic>> {
    let blocks = dll_blocks(m);
    if blocks.is_empty() {
        return Ok(Vec::new());
    }
    #[cfg(not(all(feature = "dll", windows, target_arch = "x86_64")))]
    {
        let _ = dir;
        Err(not_supported(m))
    }
    #[cfg(all(feature = "dll", windows, target_arch = "x86_64"))]
    {
        let mut d = Vec::new();
        let mut opened: Vec<Option<Opened>> = (0..m.controls.len()).map(|_| None).collect();
        for (i, b) in blocks {
            match host::Library::load_checked(b, &format!("controls[{i}]"), dir, m) {
                Ok(o) => opened[i] = Some(o),
                Err(e) => d.extend(e),
            }
        }
        if d.is_empty() {
            Ok(opened)
        } else {
            Err(d)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(name: &str, data_type: i32, width: i32) -> Port {
        Port {
            name: name.to_string(),
            data_type,
            width,
        }
    }

    fn info() -> Info {
        Info {
            interface_version: [1, 1, 0, 0],
            model_name: "test".to_string(),
            model_version: "1".to_string(),
            sample_time_s: 200e-6,
            emt_rms_mode: 1,
            inputs: vec![port("Vabc", 9, 3), port("enable", 6, 1)],
            outputs: vec![port("E", 9, 3)],
            parameters: vec![
                Parameter {
                    name: "Kp".to_string(),
                    data_type: 9,
                    min: 0.0,
                    max: 100.0,
                },
                Parameter {
                    name: "mode".to_string(),
                    data_type: 3,
                    min: 0.0,
                    max: 0.0,
                },
                Parameter {
                    name: "label".to_string(),
                    data_type: 10,
                    min: 0.0,
                    max: 0.0,
                },
            ],
            states: [0, 0, 4],
        }
    }

    fn block(json: serde_json::Value) -> model::Dll {
        serde_json::from_value(json).unwrap()
    }

    fn codes(b: &model::Dll, info: &Info, h: f64) -> Vec<(String, String)> {
        let mut d = Vec::new();
        compare(b, "controls[0]", info, h, &mut d);
        d.into_iter()
            .map(|d| (d.code.to_string(), d.path))
            .collect()
    }

    #[test]
    fn a_block_that_matches_its_dll_has_no_diagnostic() {
        let b = block(serde_json::json!({"name": "c", "path": "c.dll",
            "inputs": ["a", "b", "c", "e"], "outputs": ["ea", "eb", "ec"],
            "parameters": {"Kp": 12.5, "mode": 255}}));
        assert!(codes(&b, &info(), 50e-6).is_empty());
        assert!(codes(&b, &info(), 200e-6).is_empty());
    }

    #[test]
    fn counts_types_parameters_and_the_sample_time_are_compared() {
        let b = block(serde_json::json!({"name": "c", "path": "c.dll",
            "inputs": ["a", "b", "c"], "outputs": ["ea", "eb", "ec", "x"],
            "parameters": {"kp": 1.0, "Kp": 101.0, "mode": 1.5, "label": 1.0}}));
        let found = codes(&b, &info(), 30e-6);
        let expected = [
            ("E325", "controls[0].inputs"),
            ("E325", "controls[0].outputs"),
            ("E326", "controls[0].parameters.Kp"),
            ("E326", "controls[0].parameters.kp"),
            ("E326", "controls[0].parameters.label"),
            ("E326", "controls[0].parameters.mode"),
            ("E327", "controls[0].path"),
        ];
        let expected: Vec<(String, String)> = expected
            .iter()
            .map(|(c, p)| (c.to_string(), p.to_string()))
            .collect();
        assert_eq!(found, expected);
        // A string port, a width of 0, version 2 and an RMS model.
        let mut i = info();
        i.inputs[1] = port("name", 10, 1);
        i.outputs[0].width = 0;
        i.interface_version = [2, 0, 0, 0];
        i.emt_rms_mode = 2;
        let b = block(serde_json::json!({"name": "c", "path": "c.dll",
            "inputs": ["a", "b", "c", "e"], "outputs": []}));
        let found: Vec<String> = codes(&b, &i, 200e-6).into_iter().map(|c| c.0).collect();
        assert_eq!(found, ["E324", "E324", "E325", "E325"]);
    }

    #[test]
    fn a_parameter_of_an_unknown_type_is_refused_also_when_the_block_leaves_it_out() {
        // A type after which the places of the others are not known.
        let mut i = info();
        i.parameters.insert(
            1,
            Parameter {
                name: "odd".to_string(),
                data_type: 11,
                min: 0.0,
                max: 0.0,
            },
        );
        let b = block(serde_json::json!({"name": "c", "path": "c.dll",
            "inputs": ["a", "b", "c", "e"], "outputs": ["ea", "eb", "ec"]}));
        let mut d = Vec::new();
        compare(&b, "controls[0]", &i, 50e-6, &mut d);
        assert_eq!(d.len(), 1, "{d:#?}");
        assert_eq!(
            (d[0].code, d[0].path.as_str()),
            ("E326", "controls[0].path")
        );
        assert!(d[0].message.contains("\"odd\""), "{}", d[0].message);
        assert!(
            d[0].message.contains("unknown data type 11"),
            "{}",
            d[0].message
        );
        // Given a value, it is said once; the string parameter is still known.
        let b = block(serde_json::json!({"name": "c", "path": "c.dll",
            "inputs": ["a", "b", "c", "e"], "outputs": ["ea", "eb", "ec"],
            "parameters": {"odd": 1.0, "Kp": 1.0}}));
        assert_eq!(
            codes(&b, &i, 50e-6),
            [("E326".to_string(), "controls[0].path".to_string())]
        );
        i.parameters[1].data_type = -1;
        assert_eq!(codes(&b, &i, 50e-6).len(), 1);
        i.parameters[1].data_type = C_STRING;
        assert_eq!(
            codes(&b, &i, 50e-6),
            [("E326".to_string(), "controls[0].parameters.odd".to_string())]
        );
    }

    #[test]
    fn the_layout_is_that_of_a_c_structure() {
        // char, double[2], uint16, float: 0, 8, 16, 24, 28 (size 32).
        let (slots, size) = layout(&[(1, 1), (9, 2), (5, 1), (8, 1)]);
        assert_eq!(slots, [(0, 1), (8, 9), (16, 9), (24, 5), (28, 8)]);
        assert_eq!(size, 32);
        let (slots, size) = layout(&[(3, 3)]);
        assert_eq!(slots, [(0, 3), (1, 3), (2, 3)]);
        assert_eq!(size, 3);
        assert_eq!(layout(&[]), (vec![], 0));
    }

    #[test]
    fn a_sample_time_is_an_integer_number_of_steps() {
        assert_eq!(steps_per_call(50e-6, 50e-6), Some(1));
        assert_eq!(steps_per_call(200e-6, 50e-6), Some(4));
        // 1e-4 / 2e-5 is 4.999999999999999 in binary.
        assert_eq!(steps_per_call(1e-4, 2e-5), Some(5));
        assert_eq!(steps_per_call(50e-6, 20e-6), None);
        assert_eq!(steps_per_call(10e-6, 50e-6), None);
        assert_eq!(steps_per_call(0.0, 50e-6), None);
        assert_eq!(steps_per_call(f64::NAN, 50e-6), None);
    }
}
