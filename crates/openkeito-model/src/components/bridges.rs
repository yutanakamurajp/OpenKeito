//! Switching converters: the two-level three-phase bridge.
//!
//! The bridge is a shorthand for twelve elements that a model could write
//! itself: a `controlled_switch` and an antiparallel `diode` in each of the
//! six arms. [`TwoLevelBridge::devices`] says which, in the order in which
//! the solver builds them, and [`TwoLevelBridge::controls`] writes the blocks
//! that derive the gates of its switches from the gates of the model (the
//! complement for the lower arms, the delay of the rising edges for the dead
//! time). Nothing is approximated: a model that writes the same elements and
//! blocks in the same order gives the same result to the last bit.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::switches::{check_resistances, default_off_resistance, default_on_resistance};
use super::three_phase::{BusRef, PHASES};
use super::{ComponentInitialization, ComponentSpec, SteadyState, Terminal, TwoStateResistance};
use crate::catalog::{name, p, ComponentInfo};
use crate::check::{self, range_error};
use crate::controls::{
    Comparator, Constant, Control, Timer, TimerMode, TimerStart, SHORT_DELAY_STEPS,
};
use crate::diagnostic::Diagnostic;
use crate::model::{Simulation, Switching};
use crate::version::FormatVersion;

/// The four elements of a phase leg, in the order of the columns: the
/// switch and the diode of the upper arm, then those of the lower arm.
pub const BRIDGE_DEVICES: [&str; 4] =
    ["upper_switch", "upper_diode", "lower_switch", "lower_diode"];

/// Two-level three-phase bridge (format "0.16"): in each phase leg a switch
/// driven by a control signal (`controlled_switch`) with an antiparallel
/// diode from `dc_nodes[0]` to the phase node (upper arm) and from the phase
/// node to `dc_nodes[1]` (lower arm).
///
/// The solver builds the twelve elements `<name>.<device>.<phase>` (device
/// one of [`BRIDGE_DEVICES`]) in this order: the upper switches of phases a,
/// b and c, the upper diodes, the lower switches, the lower diodes. A switch
/// is on while its gate is >= 0.5. The lower arms follow `lower_gates`, or
/// without them the complement of `gates` (on while the gate is < 0.5). With
/// `dead_time_s` every gate of a switch turns on only after its signal has
/// been true for that time (an on-delay `timer`); it turns off at once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TwoLevelBridge {
    pub name: String,
    /// The ac terminal: a bus, or three nodes [a, b, c].
    pub bus: BusRef,
    /// The dc terminals [positive, negative]: the upper arms connect the
    /// phases to `dc_nodes[0]`, the lower arms to `dc_nodes[1]`.
    pub dc_nodes: [String; 2],
    /// Gate signals of the upper arms of phases a, b and c (on while >= 0.5).
    pub gates: [String; 3],
    /// Gate signals of the lower arms of phases a, b and c. Omitted: the
    /// complement of `gates` (on while the gate of the upper arm is < 0.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower_gates: Option<[String; 3]>,
    /// Dead time in seconds (>= 0): the delay of the turn-on of every switch.
    /// Omitted or 0: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead_time_s: Option<f64>,
    /// Resistance of every switch and diode while conducting, in ohm. Must be
    /// > 0. Default 1e-3.
    #[serde(default = "default_on_resistance")]
    #[schemars(with = "f64")]
    pub on_resistance_ohm: TwoStateResistance,
    /// Resistance of every switch and diode while blocking, in ohm. Must be
    /// greater than on_resistance_ohm. Default 1e6.
    #[serde(default = "default_off_resistance")]
    #[schemars(with = "f64")]
    pub off_resistance_ohm: TwoStateResistance,
    /// Whether this component participates in `simulation.initialization = "steady_state"`.
    #[serde(default, skip_serializing_if = "ComponentInitialization::is_include")]
    pub initialization: ComponentInitialization,
}

/// One element of a bridge.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeDevice {
    /// The suffix of its columns and of its name: ".upper_switch.a" for the
    /// element "<bridge>.upper_switch.a".
    pub suffix: String,
    /// [from, to]: [anode, cathode] of a diode.
    pub nodes: [String; 2],
    /// The signal that drives a switch; `None` for a diode.
    pub gate: Option<String>,
}

impl TwoLevelBridge {
    /// The dead time in seconds when there is one (> 0).
    fn dead_time(&self) -> Option<f64> {
        self.dead_time_s.filter(|&t| t > 0.0)
    }

    /// The signal that the lower switch of phase `k` follows before the dead
    /// time: a gate of the model, or the complement of the upper gate.
    fn lower_signal(&self, k: usize) -> String {
        match &self.lower_gates {
            Some(g) => g[k].clone(),
            None => format!("{}.complement.{}", self.name, PHASES[k]),
        }
    }

    /// The signal that drives the switch of `arm` ("upper" or "lower") in
    /// phase `k`.
    fn gate_of(&self, arm: &str, k: usize) -> String {
        if self.dead_time().is_some() {
            format!("{}.{arm}_gate.{}", self.name, PHASES[k])
        } else if arm == "upper" {
            self.gates[k].clone()
        } else {
            self.lower_signal(k)
        }
    }

    /// The twelve elements, in the order in which the solver builds them.
    pub fn devices(&self) -> Vec<BridgeDevice> {
        let phases = self.bus.nodes();
        let [plus, minus] = &self.dc_nodes;
        let mut v = Vec::with_capacity(12);
        for device in BRIDGE_DEVICES {
            for (k, ph) in phases.iter().enumerate() {
                let (nodes, gate) = match device {
                    "upper_switch" => ([plus, ph], Some(self.gate_of("upper", k))),
                    "upper_diode" => ([ph, plus], None),
                    "lower_switch" => ([ph, minus], Some(self.gate_of("lower", k))),
                    _ => ([minus, ph], None),
                };
                v.push(BridgeDevice {
                    suffix: format!(".{device}.{}", PHASES[k]),
                    nodes: nodes.map(String::clone),
                    gate,
                });
            }
        }
        v
    }

    /// The control blocks of the bridge, named `<name>.<...>`: without
    /// `lower_gates` the constant `<name>.threshold` (0.5) and the
    /// comparators `<name>.complement.<phase>` (1 while the gate is < 0.5);
    /// with a dead time the on-delay timers `<name>.upper_gate.<phase>` and
    /// `<name>.lower_gate.<phase>`, which count from the instant within a
    /// step at which the gate changed (`count_from` "instant"),
    /// also where nothing switches there (a pulse shorter than the dead
    /// time).
    pub fn controls(&self) -> Vec<Control> {
        let mut v = Vec::new();
        if self.lower_gates.is_none() {
            let threshold = format!("{}.threshold", self.name);
            v.push(Control::Constant(Constant {
                name: threshold.clone(),
                value: 0.5,
            }));
            for (k, g) in self.gates.iter().enumerate() {
                v.push(Control::Comparator(Comparator {
                    name: self.lower_signal(k),
                    inputs: [threshold.clone(), g.clone()],
                }));
            }
        }
        if let Some(delay) = self.dead_time() {
            for arm in ["upper", "lower"] {
                for k in 0..3 {
                    let input = if arm == "upper" {
                        self.gates[k].clone()
                    } else {
                        self.lower_signal(k)
                    };
                    v.push(Control::Timer(Timer {
                        name: self.gate_of(arm, k),
                        input,
                        delay_s: delay,
                        mode: TimerMode::OnDelay,
                        count_from: TimerStart::Instant,
                    }));
                }
            }
        }
        v
    }

    /// The suffixes of the columns of its currents and voltages.
    fn suffixes(&self) -> Vec<String> {
        self.devices().into_iter().map(|d| d.suffix).collect()
    }
}

impl ComponentSpec for TwoLevelBridge {
    fn name(&self) -> &str {
        &self.name
    }
    fn type_name(&self) -> &'static str {
        "two_level_bridge"
    }
    fn since(&self) -> FormatVersion {
        FormatVersion::V0_16
    }
    // The order in which the elements ask for them: dc_nodes[0], the
    // phases, dc_nodes[1].
    fn node_names(&self) -> Vec<String> {
        let mut v = vec![self.dc_nodes[0].clone()];
        v.extend(self.bus.nodes());
        v.push(self.dc_nodes[1].clone());
        v
    }
    fn terminals(&self) -> Vec<Terminal> {
        vec![
            Terminal::node("dc_nodes[0]", &self.dc_nodes[0]),
            Terminal::bus("bus", &self.bus),
            Terminal::node("dc_nodes[1]", &self.dc_nodes[1]),
        ]
    }
    fn check_terminals(&self, p: &str, d: &mut Vec<Diagnostic>) {
        let name = &self.name;
        check::bus_ref(d, &self.bus, format!("{p}.bus"));
        let phases = self.bus.nodes();
        if phases[0] == phases[1] || phases[1] == phases[2] || phases[0] == phases[2] {
            check::same_node(
                d,
                format!("{p}.bus"),
                format!("two phases of \"{name}\" are the same node"),
            );
        }
        let dc = &self.dc_nodes;
        for (k, n) in dc.iter().enumerate() {
            check::node_name(d, n, format!("{p}.dc_nodes[{k}]"));
        }
        if dc[0] == dc[1] {
            check::same_node(
                d,
                format!("{p}.dc_nodes"),
                format!("both dc terminals of \"{name}\" are node \"{}\"", dc[0]),
            );
        } else if let Some(n) = dc.iter().find(|n| phases.contains(*n)) {
            check::same_node(
                d,
                format!("{p}.dc_nodes"),
                format!("a dc terminal of \"{name}\" is the phase node \"{n}\" of its bus"),
            );
        }
    }
    fn check_parameters(&self, p: &str, d: &mut Vec<Diagnostic>) {
        check_resistances(
            &self.name,
            self.on_resistance_ohm.ohm(),
            self.off_resistance_ohm.ohm(),
            p,
            d,
        );
        if let Some(t) = self.dead_time_s {
            if !t.is_finite() || t < 0.0 {
                range_error(
                    d,
                    p,
                    &self.name,
                    "dead_time_s",
                    t,
                    "The dead time must be >= 0 s (0 or omitted: none).",
                );
            }
        }
    }
    fn check_simulation(&self, sim: &Simulation, p: &str, d: &mut Vec<Diagnostic>) {
        // With switching "grid" the timers of the dead time count whole
        // steps: a dead time between multiples of the step is rounded up.
        // Non-positive or non-finite values are already reported by
        // `check_parameters` (E130); do not add W273 on top of them.
        let h = sim.time_step_s;
        let Some(t) = self.dead_time_s.filter(|&t| t.is_finite() && t > 0.0) else {
            return;
        };
        let steps = t / h;
        if sim.switching() != Switching::Grid
            || (steps - steps.round()).abs() <= 1e-9
            || steps >= SHORT_DELAY_STEPS
        {
            return;
        }
        let whole = (steps - 1e-9).ceil();
        d.push(Diagnostic::warning(
            "W273",
            format!("{p}.dead_time_s"),
            format!(
                "the dead time of \"{}\" ({t:e} s) is {steps:.2} time steps: with switching \
                 \"grid\" the timers of the bridge count whole steps, and it is {:e} s",
                self.name,
                whole * h
            ),
            format!(
                "Set simulation.switching to \"interpolated\": the dead time then counts from \
                 the instant within the step at which the gate changed and is dead_time_s. Or \
                 choose dead_time_s as a multiple of time_step_s ({h:e} s), or a time step of at \
                 most {:e} s (a tenth of the dead time).",
                t / SHORT_DELAY_STEPS
            ),
        ));
    }
    fn connections(&self) -> Vec<(String, String)> {
        let [plus, minus] = &self.dc_nodes;
        let phases = self.bus.nodes();
        let upper = phases.iter().map(|ph| (plus.clone(), ph.clone()));
        let lower = phases.iter().map(|ph| (ph.clone(), minus.clone()));
        upper.chain(lower).collect()
    }
    fn current_suffixes(&self) -> Option<Vec<String>> {
        Some(self.suffixes())
    }
    fn voltage_suffixes(&self) -> Option<Vec<String>> {
        Some(self.suffixes())
    }
    fn signals(&self) -> Vec<(&'static str, &str)> {
        const UPPER: [&str; 3] = ["gates[0]", "gates[1]", "gates[2]"];
        const LOWER: [&str; 3] = ["lower_gates[0]", "lower_gates[1]", "lower_gates[2]"];
        let mut v: Vec<(&'static str, &str)> = UPPER
            .into_iter()
            .zip(self.gates.iter().map(String::as_str))
            .collect();
        if let Some(lower) = &self.lower_gates {
            v.extend(LOWER.into_iter().zip(lower.iter().map(String::as_str)));
        }
        v
    }
    fn steady_state(&self) -> SteadyState {
        SteadyState::NoPhasor
    }
    fn info() -> ComponentInfo {
        ComponentInfo {
            type_name: "two_level_bridge",
            category: "circuit",
            summary: "Two-level three-phase bridge (version 0.16): in each phase leg a controlled_switch with an antiparallel diode from dc_nodes[0] to the phase (upper arm) and from the phase to dc_nodes[1] (lower arm). It is the twelve elements <name>.<device>.<phase> (device upper_switch, upper_diode, lower_switch, lower_diode), built in the order upper switches a, b, c, upper diodes, lower switches, lower diodes; a model that writes them and the blocks of the bridge in that order gives the same result to the last bit. The lower arms follow lower_gates, or the complement of gates (the constant <name>.threshold 0.5 and the comparators <name>.complement.<phase>). With dead_time_s every switch turns on only after its gate has been true for that time (on-delay timers <name>.upper_gate.<phase> and <name>.lower_gate.<phase>, count_from \"instant\": with switching \"interpolated\" the delay starts at the instant within the step at which the gate changed, also after a pulse shorter than the dead time, so that the dead time is dead_time_s to the shortest part of a step; with \"grid\" it is rounded up to whole steps, and a dead time of fewer than 10 steps that is not a whole number of them gives warning W273). A bridge with a dead time and switching \"interpolated\" switches over the whole circuit, not part by part.",
            sign_convention: "Currents I(<name>.<device>.<phase>) and voltages U(<name>.<device>.<phase>) of the twelve elements, each positive from its first node to its second: an upper switch from dc_nodes[0] to the phase, an upper diode from the phase to dc_nodes[0] (anode, cathode), a lower switch from the phase to dc_nodes[1], a lower diode from dc_nodes[1] to the phase.",
            parameters: vec![
                name(),
                p("bus", "", true, "The ac terminal: a bus name, which stands for the nodes <bus>.a, <bus>.b and <bus>.c, or three node names [a, b, c]."),
                p("dc_nodes", "", true, "[positive, negative] dc node names."),
                p("gates", "", true, "Names of the gate signals of the upper arms of phases a, b and c; a switch is on while its gate is >= 0.5."),
                p("lower_gates", "", false, "Names of the gate signals of the lower arms. Omitted: the complement of gates (on while the gate is < 0.5)."),
                p("dead_time_s", "s", false, "Delay of the turn-on of every switch, >= 0. Omitted or 0: none. With switching \"grid\" it is rounded up to whole time steps (W273 below 10 steps)."),
                p("on_resistance_ohm", "ohm", false, "Resistance of every switch and diode while conducting, > 0. Default 1e-3."),
                p("off_resistance_ohm", "ohm", false, "Resistance of every switch and diode while blocking, > on_resistance_ohm. Default 1e6. Elements left at the defaults that block more than 10 kV give warning W271."),
            ],
            example: json!({"type": "two_level_bridge", "name": "VSC1", "bus": "b2", "dc_nodes": ["dcp", "dcn"], "gates": ["gate_a", "gate_b", "gate_c"], "lower_gates": ["gate_a_low", "gate_b_low", "gate_c_low"], "dead_time_s": 2e-6, "on_resistance_ohm": 1e-3, "off_resistance_ohm": 1e6}),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use crate::{expanded, load_str, signal_names};

    /// A bridge "B" between dc sources and a star of resistors, gated by
    /// three comparators, with `edit` applied to the bridge and `controls`
    /// added after the gates.
    fn model(version: &str, edit: impl Fn(&mut Value), controls: Vec<Value>) -> String {
        let mut bridge = json!({"type": "two_level_bridge", "name": "B", "bus": "ac",
            "dc_nodes": ["p", "n"], "gates": ["ga", "gb", "gc"]});
        edit(&mut bridge);
        let mut blocks =
            vec![json!({"type": "triangle_wave", "name": "carrier", "frequency_hz": 1e3})];
        for ph in ["a", "b", "c"] {
            blocks.push(json!({"type": "constant", "name": format!("m{ph}"), "value": 0.5}));
            blocks.push(json!({"type": "comparator", "name": format!("g{ph}"), "inputs": [format!("m{ph}"), "carrier"]}));
        }
        blocks.extend(controls);
        let mut components = vec![
            json!({"type": "voltage_source", "name": "EP", "nodes": ["p", "gnd"], "waveform": {"type": "dc", "value": 1.0}}),
            json!({"type": "voltage_source", "name": "EN", "nodes": ["gnd", "n"], "waveform": {"type": "dc", "value": 1.0}}),
            bridge,
        ];
        for ph in ["a", "b", "c"] {
            components.push(json!({"type": "resistor", "name": format!("R{ph}"), "nodes": [format!("ac.{ph}"), "gnd"], "resistance_ohm": 1.0}));
        }
        json!({"format": "openkeito-model", "version": version,
            "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-3},
            "components": components, "controls": blocks})
        .to_string()
    }

    fn codes(text: &str) -> Vec<(String, String)> {
        match load_str(text) {
            Ok(l) => l.warnings,
            Err(d) => d,
        }
        .into_iter()
        .map(|d| (d.code.to_string(), d.path))
        .collect()
    }

    fn code(c: &str, path: &str) -> (String, String) {
        (c.to_string(), path.to_string())
    }

    #[test]
    fn a_bridge_is_valid_from_version_0_16() {
        assert_eq!(codes(&model("0.16", |_| {}, vec![])), vec![]);
        let d = codes(&model("0.15", |_| {}, vec![]));
        assert_eq!(d.len(), 1, "{d:?}");
        assert_eq!(d[0].0, "E102");
    }

    #[test]
    fn its_blocks_follow_those_of_the_model() {
        let with_dead_time = |b: &mut Value| b["dead_time_s"] = json!(2e-6);
        let m = load_str(&model("0.16", with_dead_time, vec![]))
            .unwrap()
            .model;
        let names = signal_names(&expanded(&m).controls);
        let own = signal_names(&m.controls).len();
        assert_eq!(
            names[own..],
            [
                "B.threshold",
                "B.complement.a",
                "B.complement.b",
                "B.complement.c",
                "B.upper_gate.a",
                "B.upper_gate.b",
                "B.upper_gate.c",
                "B.lower_gate.a",
                "B.lower_gate.b",
                "B.lower_gate.c",
            ]
        );
        // With the lower gates and no dead time the switches read the gates
        // of the model: the bridge adds no block.
        let lower = |b: &mut Value| b["lower_gates"] = json!(["gc", "ga", "gb"]);
        let m = load_str(&model("0.16", lower, vec![])).unwrap().model;
        assert_eq!(expanded(&m).controls.len(), m.controls.len());
    }

    #[test]
    fn wrong_terminals_parameters_and_names_are_reported() {
        let dc_at_a_phase = |b: &mut Value| b["dc_nodes"] = json!(["p", "ac.b"]);
        assert!(codes(&model("0.16", dc_at_a_phase, vec![]))
            .contains(&code("E123", "components[2].dc_nodes")));
        let same_dc = |b: &mut Value| b["dc_nodes"] = json!(["p", "p"]);
        assert!(codes(&model("0.16", same_dc, vec![]))
            .contains(&code("E123", "components[2].dc_nodes")));
        let same_phase = |b: &mut Value| b["bus"] = json!(["x", "y", "x"]);
        assert!(
            codes(&model("0.16", same_phase, vec![])).contains(&code("E123", "components[2].bus"))
        );
        let negative = |b: &mut Value| b["dead_time_s"] = json!(-1e-6);
        assert_eq!(
            codes(&model("0.16", negative, vec![])),
            vec![code("E130", "components[2].dead_time_s")]
        );
        let off_below_on = |b: &mut Value| b["off_resistance_ohm"] = json!(1e-4);
        assert_eq!(
            codes(&model("0.16", off_below_on, vec![])),
            vec![code("E132", "components[2].off_resistance_ohm")]
        );
        let missing = |b: &mut Value| b["lower_gates"] = json!(["ga", "gb", "nothing"]);
        assert_eq!(
            codes(&model("0.16", missing, vec![])),
            vec![code("E170", "components[2].lower_gates[2]")]
        );
        // A block of the model with the name of a block of the bridge.
        let block = json!({"type": "constant", "name": "B.threshold", "value": 1.0});
        assert!(
            codes(&model("0.16", |_| {}, vec![block])).contains(&code("E290", "controls[7].name"))
        );
    }
}
