//! The ends of a component of coupled conductors: the lines (`pi_line`,
//! `bergeron_line`) and the coupled branch (`coupled_rl`). Three phases are
//! written with `buses`; N conductors (format "0.14") with `nodes`, two lists
//! of N node names, and then the matrices of the component are N x N.

use super::three_phase::{check_series_buses, series_terminals, BusRef, Terminal, PHASES};
use crate::check::{node_name, same_node};
use crate::diagnostic::Diagnostic;
use crate::model::GROUND;
use crate::version::FormatVersion;

/// The largest number of conductors of a component written with `nodes`.
pub const MAX_CONDUCTORS: usize = 12;

/// The ends [from, to] of a component of coupled conductors, as written.
#[derive(Debug, Clone, Copy)]
pub struct Ends<'a> {
    pub buses: Option<&'a [BusRef; 2]>,
    pub nodes: Option<&'a [Vec<String>; 2]>,
}

impl Ends<'_> {
    /// The number of conductors: 3 with `buses`, the number of nodes of the
    /// first end with `nodes`, 0 without either or with both (E126).
    pub fn count(&self) -> usize {
        match (self.buses, self.nodes) {
            (Some(_), None) => 3,
            (None, Some(n)) => n[0].len(),
            _ => 0,
        }
    }

    /// True for the ends of N conductors written with `nodes`.
    pub fn by_nodes(&self) -> bool {
        self.buses.is_none() && self.nodes.is_some()
    }

    /// The nodes of both ends, in the order of the conductors.
    pub fn node_lists(&self) -> [Vec<String>; 2] {
        match (self.buses, self.nodes) {
            (Some(b), _) => [b[0].nodes().to_vec(), b[1].nodes().to_vec()],
            (None, Some(n)) => n.clone(),
            (None, None) => [Vec::new(), Vec::new()],
        }
    }

    /// What the conductors are called in the names of the columns: the
    /// phases "a", "b", "c" of buses, the numbers "1" to "N" of nodes.
    pub fn labels(&self) -> Vec<String> {
        if self.by_nodes() {
            (1..=self.count()).map(|k| k.to_string()).collect()
        } else {
            PHASES.iter().map(|p| p.to_string()).collect()
        }
    }

    /// The column suffixes "<prefix>.<label>" of every conductor at each of
    /// `prefixes`.
    pub fn suffixes(&self, prefixes: &[&str]) -> Vec<String> {
        let labels = self.labels();
        prefixes
            .iter()
            .flat_map(|t| labels.iter().map(move |l| format!("{t}.{l}")))
            .collect()
    }

    /// The terminals: the two buses, or the two lists of nodes.
    pub fn terminals(&self) -> Vec<Terminal> {
        match (self.buses, self.nodes) {
            (Some(b), _) => series_terminals(b),
            (None, Some(n)) => (0..2)
                .map(|k| Terminal {
                    name: format!("nodes[{k}]"),
                    bus: None,
                    phases: None,
                    nodes: n[k].clone(),
                })
                .collect(),
            (None, None) => Vec::new(),
        }
    }

    /// The pairs (from, to) of every conductor.
    pub fn pairs(&self) -> Vec<(String, String)> {
        let [from, to] = self.node_lists();
        from.into_iter().zip(to).collect()
    }

    /// The version of the format that has this way of writing the ends, as
    /// text ([`Ends::format_version`]).
    pub fn since(&self) -> Option<&'static str> {
        self.format_version().map(FormatVersion::name)
    }

    /// The version of the format that has this way of writing the ends:
    /// 0.14 for N conductors (`nodes`), none for three phases (`buses`).
    pub fn format_version(&self) -> Option<FormatVersion> {
        self.by_nodes().then_some(FormatVersion::V0_14)
    }

    /// E126 for ends that are not given once, or nodes that are not two
    /// lists of 1 to `MAX_CONDUCTORS` nodes of the same length; the names
    /// of the nodes and of the buses; E123 for a conductor with both ends
    /// at one node.
    pub(crate) fn check(&self, name: &str, p: &str, d: &mut Vec<Diagnostic>) {
        const HINT: &str = "Give buses [from, to] for three phases (each a bus or three node \
             names), or nodes [[from nodes], [to nodes]] with one node per conductor at each \
             end for N conductors (format \"0.14\"), with N x N matrices.";
        match (self.buses, self.nodes) {
            (Some(_), Some(_)) => d.push(Diagnostic::error(
                "E126",
                format!("{p}.nodes"),
                format!("\"{name}\" has both buses and nodes"),
                HINT,
            )),
            (None, None) => d.push(Diagnostic::error(
                "E126",
                p.to_string(),
                format!("\"{name}\" has neither buses nor nodes"),
                HINT,
            )),
            (Some(buses), None) => check_series_buses(name, buses, p, d),
            (None, Some(nodes)) => {
                let (n0, n1) = (nodes[0].len(), nodes[1].len());
                if n0 != n1 || n0 == 0 || n0 > MAX_CONDUCTORS {
                    d.push(Diagnostic::error(
                        "E126",
                        format!("{p}.nodes"),
                        format!(
                            "the ends of \"{name}\" have {n0} and {n1} nodes: both need the same \
                             number of conductors, 1 to {MAX_CONDUCTORS}"
                        ),
                        "Write one node per conductor at each end, in the same order at both \
                         ends; a conductor that is grounded at one end has \"gnd\" there (not \
                         at both: E123).",
                    ));
                    return;
                }
                for (e, end) in nodes.iter().enumerate() {
                    for (k, n) in end.iter().enumerate() {
                        node_name(d, n, format!("{p}.nodes[{e}][{k}]"));
                    }
                }
                let grounded: Vec<String> = (0..n0)
                    .filter(|&k| nodes[0][k] == GROUND && nodes[1][k] == GROUND)
                    .map(|k| (k + 1).to_string())
                    .collect();
                if !grounded.is_empty() {
                    d.push(Diagnostic::error(
                        "E123",
                        format!("{p}.nodes"),
                        format!(
                            "conductors of \"{name}\" grounded at both ends: {}",
                            grounded.join(", ")
                        ),
                        "A conductor needs a node of its own at one end at least. Connect a \
                         ground wire at each end to a node of its own and that node to \"gnd\" \
                         through the tower footing resistance (a resistor), or leave the wire \
                         out of the line and eliminate it in the matrices (phase=0 in \
                         openkeito.line_constants).",
                    ));
                }
                let shorted: Vec<String> = (0..n0)
                    .filter(|&k| nodes[0][k] == nodes[1][k] && nodes[0][k] != GROUND)
                    .map(|k| format!("{} at \"{}\"", k + 1, nodes[0][k]))
                    .collect();
                if !shorted.is_empty() {
                    same_node(
                        d,
                        format!("{p}.nodes"),
                        format!(
                            "conductors of \"{name}\" with both ends at one node: {}",
                            shorted.join(", ")
                        ),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::load_str;

    fn model(version: &str, component: &str) -> String {
        format!(
            r#"{{"format": "openkeito-model", "version": "{version}",
            "simulation": {{"time_step_s": 1e-6, "end_time_s": 1e-4}},
            "components": [
              {{"type": "voltage_source", "name": "E1", "nodes": ["s1", "gnd"], "waveform": {{"type": "dc", "value": 1.0}}}},
              {{"type": "voltage_source", "name": "E2", "nodes": ["s2", "gnd"], "waveform": {{"type": "dc", "value": 1.0}}}},
              {component}
            ]}}"#
        )
    }

    const LINE: &str = r#"{"type": "bergeron_line", "name": "L1", "nodes": [["s1", "s2"], ["r1", "r2"]], "length_km": 1.0,
        "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.0, 0.0], [0.0, 0.0]],
            "inductance_h_per_km": [[1.6e-3, 0.4e-3], [0.4e-3, 1.6e-3]],
            "capacitance_f_per_km": [[1.0e-8, -0.2e-8], [-0.2e-8, 1.0e-8]]}}"#;

    fn codes(text: &str) -> Vec<(String, String)> {
        match load_str(text) {
            Ok(loaded) => loaded
                .warnings
                .iter()
                .map(|d| (d.code.to_string(), d.path.clone()))
                .collect(),
            Err(d) => d
                .iter()
                .map(|d| (d.code.to_string(), d.path.clone()))
                .collect(),
        }
    }

    #[test]
    fn a_line_of_two_conductors_by_nodes_is_valid_from_format_0_14() {
        assert_eq!(codes(&model("0.14", LINE)), []);
        let d = load_str(&model("0.13", LINE)).unwrap_err();
        assert_eq!(d[0].code, "E102", "{d:?}");
        // The same with pi sections and a coupled branch.
        let pi = LINE.replace("bergeron_line", "pi_line");
        assert_eq!(codes(&model("0.14", &pi)), []);
        let rl = r#"{"type": "coupled_rl", "name": "Z", "nodes": [["s1", "s2"], ["gnd", "gnd"]],
            "impedance": {"type": "matrix", "resistance_ohm": [[1.0, 0.1], [0.1, 1.0]], "inductance_h": [[0.01, 0.002], [0.002, 0.01]]}}"#;
        assert_eq!(codes(&model("0.14", rl)), []);
    }

    #[test]
    fn ends_given_twice_not_at_all_or_of_different_lengths_are_e126() {
        let both = LINE.replace(r#""nodes":"#, r#""buses": ["s", "r"], "nodes":"#);
        assert_eq!(
            codes(&model("0.14", &both)),
            [("E126".to_string(), "components[2].nodes".to_string())]
        );
        let neither = LINE.replace(r#""nodes": [["s1", "s2"], ["r1", "r2"]], "#, "");
        assert_eq!(
            codes(&model("0.14", &neither)),
            [("E126".to_string(), "components[2]".to_string())]
        );
        let unequal = LINE.replace(r#"["r1", "r2"]"#, r#"["r1"]"#);
        assert_eq!(
            codes(&model("0.14", &unequal)),
            [("E126".to_string(), "components[2].nodes".to_string())]
        );
        let many: Vec<String> = (0..13).map(|k| format!("\"n{k}\"")).collect();
        let too_many = LINE.replace(
            r#"[["s1", "s2"], ["r1", "r2"]]"#,
            &format!("[[{}], [{}]]", many.join(", "), many.join(", ")),
        );
        assert!(codes(&model("0.14", &too_many))
            .contains(&("E126".to_string(), "components[2].nodes".to_string())));
        // A conductor with both ends at one node.
        let shorted = LINE.replace(r#"["r1", "r2"]"#, r#"["r1", "s2"]"#);
        assert_eq!(
            codes(&model("0.14", &shorted)),
            [("E123".to_string(), "components[2].nodes".to_string())]
        );
        // A ground wire grounded at both ends: E123 with the ways around it;
        // grounded at one end only, it is a conductor of the line.
        let grounded = LINE.replace(
            r#"[["s1", "s2"], ["r1", "r2"]]"#,
            r#"[["s1", "gnd"], ["r1", "gnd"]]"#,
        );
        assert_eq!(
            codes(&model("0.14", &grounded)),
            [("E123".to_string(), "components[2].nodes".to_string())]
        );
        let ds = load_str(&model("0.14", &grounded)).unwrap_err();
        assert!(ds[0].message.contains("grounded at both ends: 2"), "{ds:?}");
        assert!(ds[0].hint.contains("tower footing resistance"));
        assert!(ds[0].hint.contains("phase=0"));
        let one_end = LINE.replace(
            r#"[["s1", "s2"], ["r1", "r2"]]"#,
            r#"[["s1", "s2"], ["r1", "gnd"]]"#,
        );
        assert!(codes(&model("0.14", &one_end)).is_empty());
    }

    #[test]
    fn matrices_of_another_size_and_sequence_values_of_n_conductors_are_e232() {
        let three = LINE.replace(
            r#""resistance_ohm_per_km": [[0.0, 0.0], [0.0, 0.0]]"#,
            r#""resistance_ohm_per_km": [[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]]"#,
        );
        assert_eq!(
            codes(&model("0.14", &three)),
            [(
                "E232".to_string(),
                "components[2].per_km.resistance_ohm_per_km".to_string()
            )]
        );
        let ragged = LINE.replace(
            "[[1.6e-3, 0.4e-3], [0.4e-3, 1.6e-3]]",
            "[[1.6e-3, 0.4e-3], [0.4e-3]]",
        );
        assert_eq!(
            codes(&model("0.14", &ragged)),
            [(
                "E232".to_string(),
                "components[2].per_km.inductance_h_per_km".to_string()
            )]
        );
        let sequence = r#"{"type": "pi_line", "name": "L1", "nodes": [["s1", "s2"], ["r1", "r2"]], "length_km": 1.0,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.0009, "c1_f_per_km": 1.25e-8, "r0_ohm_per_km": 0.2, "l0_h_per_km": 0.003, "c0_f_per_km": 6.0e-9}}"#;
        assert_eq!(
            codes(&model("0.14", sequence)),
            [("E232".to_string(), "components[2].per_km".to_string())]
        );
        // Three phases by buses keep their 3 x 3 matrices.
        let buses = r#"{"type": "coupled_rl", "name": "Z", "buses": ["s", "gnd"],
            "impedance": {"type": "matrix", "resistance_ohm": [[1.0, 0.1], [0.1, 1.0]], "inductance_h": [[0.01, 0.002], [0.002, 0.01]]}}"#;
        let d = codes(&model("0.14", buses));
        assert!(
            d.contains(&(
                "E232".to_string(),
                "components[2].impedance.resistance_ohm".to_string()
            )),
            "{d:?}"
        );
    }

    #[test]
    fn a_matrix_of_four_conductors_that_is_not_positive_definite_is_e134() {
        let n = 4;
        let row = |k: usize, v: f64, m: f64| -> String {
            let r: Vec<String> = (0..n)
                .map(|j| if j == k { v.to_string() } else { m.to_string() })
                .collect();
            format!("[{}]", r.join(", "))
        };
        let matrix = |v: f64, m: f64| -> String {
            let rows: Vec<String> = (0..n).map(|k| row(k, v, m)).collect();
            format!("[{}]", rows.join(", "))
        };
        let nodes = r#"[["s1", "s2", "s3", "s4"], ["r1", "r2", "r3", "r4"]]"#;
        let line = |l: String| {
            format!(
                r#"{{"type": "pi_line", "name": "L1", "nodes": {nodes}, "length_km": 1.0,
                "per_km": {{"type": "matrix", "resistance_ohm_per_km": {}, "inductance_h_per_km": {l}, "capacitance_f_per_km": {}}}}}"#,
                matrix(0.0, 0.0),
                matrix(1e-8, -1e-9)
            )
        };
        assert_eq!(codes(&model("0.14", &line(matrix(1.6e-3, 0.4e-3)))), []);
        // Mutual values above the self values: the eigenvalue of the
        // difference of two conductors is below zero.
        assert_eq!(
            codes(&model("0.14", &line(matrix(1.0e-3, 1.2e-3)))),
            [(
                "E134".to_string(),
                "components[2].per_km.inductance_h_per_km".to_string()
            )]
        );
    }
}
