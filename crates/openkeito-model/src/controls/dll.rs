//! The block that calls a control DLL of the IEEE/Cigre DLL interface (the
//! real-code interface of CIGRE TB 958). The DLL holds the control; the
//! circuit is built from the components of the model.
//!
//! What can be checked without the file is checked here: the path, the
//! names of the outputs and the values of the parameters. The numbers of
//! ports, their widths and types, the parameters and the sample time of the
//! DLL are compared with the block when the DLL is loaded (`openkeito
//! validate` and `run` on Windows x64 with the feature `dll` of the solver,
//! diagnostics E321–E327).

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{input_list, ControlSpec, Scope};
use crate::catalog::{control, p, ComponentInfo};
use crate::check::finite;
use crate::diagnostic::Diagnostic;
use crate::version::FormatVersion;

/// A control DLL with the IEEE/Cigre DLL interface (Windows x64).
///
/// The DLL is called at t = 0 and then every `FixedStepBaseSampleTime` of
/// the DLL, which must be an integer multiple of `time_step_s`; its outputs
/// are held in between (zero-order hold). Its inputs are the signals at the
/// grid point of the call; its outputs act on the circuit over the next time
/// step, as those of every block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Dll {
    pub name: String,
    /// Path of the DLL, relative to the folder of the model file (for a
    /// model given as text, to the current directory). '/' or '\' separate
    /// folders; ".." and absolute paths are not allowed; the name ends with
    /// ".dll".
    pub path: String,
    /// One signal for every value of the input ports of the DLL, in the
    /// order of the ports and, within a port of width w, of its w values.
    pub inputs: Vec<String>,
    /// One name for every value of the output ports of the DLL, in the same
    /// order. The signals are `<name>.<output>`.
    pub outputs: Vec<String>,
    /// Values of parameters of the DLL by their names; the others keep the
    /// default value of the DLL. A parameter of an integer type takes an
    /// integer.
    #[serde(default)]
    pub parameters: BTreeMap<String, f64>,
}

/// The rule of the field `path` of a dll block: the reason a path is not
/// allowed, or `None`.
pub fn dll_path_problem(path: &str) -> Option<&'static str> {
    if path.trim().is_empty() {
        return Some("is empty");
    }
    let parts: Vec<&str> = path.split(['/', '\\']).collect();
    if path.starts_with(['/', '\\']) || parts[0].contains(':') {
        return Some("is absolute");
    }
    if parts.contains(&"..") {
        return Some("goes up with \"..\"");
    }
    if parts.iter().any(|p| p.is_empty()) {
        return Some("has an empty folder name");
    }
    if !path.to_ascii_lowercase().ends_with(".dll") {
        return Some("does not end with \".dll\"");
    }
    None
}

/// A name of an output: letters, digits and '_'.
fn output_name_ok(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl ControlSpec for Dll {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "dll"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_11
    }
    fn inputs(&self) -> Vec<(String, &str)> {
        input_list(&self.inputs)
    }
    fn outputs(&self) -> Vec<&str> {
        self.outputs.iter().map(String::as_str).collect()
    }
    fn check(&self, p: &str, _scope: &Scope, d: &mut Vec<Diagnostic>) {
        if let Some(problem) = dll_path_problem(&self.path) {
            d.push(Diagnostic::error(
                "E320",
                format!("{p}.path"),
                format!("the path \"{}\" of \"{}\" {problem}", self.path, self.name),
                "Give the path of the DLL relative to the folder of the model file, without \
                 \"..\", for example \"controls/plant_control.dll\": put the DLL into that \
                 folder or below it.",
            ));
        }
        if self.outputs.is_empty() {
            d.push(Diagnostic::error(
                "E322",
                format!("{p}.outputs"),
                format!("\"{}\" names no outputs", self.name),
                "List one name for every value of the output ports of the DLL, in their order \
                 (`openkeito validate` on Windows says how many the DLL has).",
            ));
        }
        let mut seen = BTreeSet::new();
        for (k, o) in self.outputs.iter().enumerate() {
            if !output_name_ok(o) {
                d.push(Diagnostic::error(
                    "E322",
                    format!("{p}.outputs[{k}]"),
                    format!("the output name \"{o}\" of \"{}\" is not valid", self.name),
                    "Use letters, digits and '_' only: the signal is <name>.<output>.",
                ));
            } else if !seen.insert(o.as_str()) {
                d.push(Diagnostic::error(
                    "E322",
                    format!("{p}.outputs[{k}]"),
                    format!(
                        "the output name \"{o}\" of \"{}\" is listed twice",
                        self.name
                    ),
                    "Give every value of the output ports its own name.",
                ));
            }
        }
        for (k, v) in &self.parameters {
            if k.trim().is_empty() {
                d.push(Diagnostic::error(
                    "E322",
                    format!("{p}.parameters"),
                    format!("\"{}\" has a parameter without a name", self.name),
                    "Write the parameters as {\"<name of the parameter in the DLL>\": value}.",
                ));
            }
            finite(d, p, &self.name, &format!("parameters.{k}"), *v);
        }
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "dll",
            category: "control",
            summary: "A control DLL with the IEEE/Cigre DLL interface (CIGRE TB 958; Windows x64, and only in a build with the feature dll). It is called at t = 0 and every FixedStepBaseSampleTime of the DLL, which must be an integer multiple of time_step_s, with the input signals at that grid point; its outputs are held in between (zero-order hold) and act on the circuit over the next time step. The DLL runs as code of the program: load only DLLs that you trust.",
            sign_convention: "The outputs are <name>.<output>, in the order of the output ports of the DLL and, within a port of width w, of its w values. `openkeito validate` on Windows compares the block with the ports, parameters and sample time of the DLL.",
            parameters: control(vec![
                p("path", "", true, "Path of the DLL relative to the folder of the model file (for a model given as text, to the current directory), ending with .dll; no \"..\", no absolute path."),
                p("inputs", "", true, "One signal for every value of the input ports of the DLL, in their order."),
                p("outputs", "", true, "One name (letters, digits, '_') for every value of the output ports of the DLL, in their order."),
                p("parameters", "", false, "Values of parameters of the DLL by name: {\"Kp\": 0.5}. The others keep the default value of the DLL; an integer type takes an integer, and the value must lie within the minimum and maximum of the DLL."),
            ]),
            example: json!({"type": "dll", "name": "ctl", "path": "controls/current_control.dll", "inputs": ["v.a", "v.b", "v.c", "i_meas.a", "i_meas.b", "i_meas.c", "id_ref", "iq_ref"], "outputs": ["ea", "eb", "ec"], "parameters": {"Kp": 13.0}}),
        }
    }
}
