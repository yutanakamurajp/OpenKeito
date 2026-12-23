//! Floating islands (#309): parts of a circuit that reach gnd only through
//! capacitances, with conductances within them that are much larger than C /
//! time_step_s (`floating_islands`), and the warning W145 that validation
//! gives of them.

use openkeito_model::{floating_islands, load_str, Diagnostic};
use serde_json::{json, Value};

/// A delta of three sources of 200 V behind 1e-5 ohm and 1 uH, with a
/// capacitance `c` from every corner to gnd, at a step of 10 us; `more`
/// components are added.
fn delta(c: f64, more: Vec<Value>) -> Value {
    let corners = ["a", "b", "c"];
    let mut components = Vec::new();
    for i in 0..3 {
        let (p, q) = (corners[i], corners[(i + 1) % 3]);
        let (m, k) = (format!("m{i}"), format!("k{i}"));
        components.push(json!({"type": "voltage_source", "name": format!("E{i}"),
            "nodes": [p, m], "waveform": {"type": "sine", "amplitude": 200.0,
            "frequency_hz": 50.0, "phase_deg": 120.0 * i as f64}}));
        components.push(
            json!({"type": "resistor", "name": format!("R{i}"), "nodes": [m, k],
            "resistance_ohm": 1e-5}),
        );
        components.push(
            json!({"type": "inductor", "name": format!("L{i}"), "nodes": [k, q],
            "inductance_h": 1e-6}),
        );
        components.push(
            json!({"type": "capacitor", "name": format!("C{i}"), "nodes": [p, "gnd"],
            "capacitance_f": c}),
        );
    }
    components.extend(more);
    json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 0.02, "initialization": "none"},
        "components": components,
        "outputs": [{"type": "node_voltage", "node": "a"}],
    })
}

fn load(m: &Value) -> (openkeito_model::Model, Vec<Diagnostic>) {
    let loaded = load_str(&m.to_string()).unwrap_or_else(|d| panic!("{d:#?}"));
    (loaded.model.model().clone(), loaded.warnings)
}

fn w145(warnings: &[Diagnostic]) -> Vec<&Diagnostic> {
    warnings.iter().filter(|d| d.code == "W145").collect()
}

#[test]
fn a_delta_held_only_by_capacitances_is_an_island() {
    let (model, warnings) = load(&delta(1e-12, vec![]));
    let islands = floating_islands(&model);
    assert_eq!(islands.len(), 1, "{islands:?}");
    let island = &islands[0];
    assert_eq!(
        island.nodes,
        ["a", "b", "c", "k0", "k1", "k2", "m0", "m1", "m2"]
    );
    assert_eq!(island.capacitors, [3, 7, 11]);
    assert!((island.capacitance_f - 3e-12).abs() < 1e-26);
    // 1e5 S of the resistors.
    assert!(
        (island.conductance_s - 1e5).abs() < 1e-6,
        "{}",
        island.conductance_s
    );
    let w = w145(&warnings);
    assert_eq!(w.len(), 1, "{warnings:#?}");
    assert_eq!(w[0].path, "components[3]");
    assert!(
        w[0].message.contains("3.000e-12 F in all") && w[0].message.contains("3.0e-7 S"),
        "{}",
        w[0].message
    );
    assert!(w[0]
        .hint
        .contains("resistance from one of its nodes to gnd"));
}

#[test]
fn a_resistance_to_gnd_or_large_capacitances_hold_the_delta() {
    // A resistance of 1 Mohm from a corner to gnd.
    let held = json!({"type": "resistor", "name": "RG", "nodes": ["a", "gnd"],
        "resistance_ohm": 1e6});
    // Capacitances of 1 uF: C / time_step_s is 0.3 S, 3e-6 of the 1e5 S
    // within the delta, above the 1e-9 that makes an island.
    for m in [delta(1e-12, vec![held]), delta(1e-6, vec![])] {
        let (model, warnings) = load(&m);
        assert!(floating_islands(&model).is_empty());
        assert!(w145(&warnings).is_empty(), "{warnings:#?}");
    }
}

#[test]
fn what_connects_an_island_and_what_does_not() {
    let base = |more: Vec<Value>| {
        let mut components = vec![
            json!({"type": "voltage_source", "name": "E1", "nodes": ["p", "gnd"],
                "waveform": {"type": "sine", "amplitude": 1000.0, "frequency_hz": 50.0}}),
            json!({"type": "resistor", "name": "RP", "nodes": ["p", "gnd"], "resistance_ohm": 10.0}),
            json!({"type": "resistor", "name": "RS", "nodes": ["x", "y"], "resistance_ohm": 1e-4}),
            json!({"type": "capacitor", "name": "CX", "nodes": ["x", "gnd"], "capacitance_f": 1e-12}),
            json!({"type": "capacitor", "name": "CY", "nodes": ["y", "gnd"], "capacitance_f": 1e-12}),
        ];
        components.extend(more);
        json!({
            "format": "openkeito-model",
            "version": "0.24",
            "simulation": {"time_step_s": 1e-5, "end_time_s": 0.01, "initialization": "none"},
            "components": components,
            "outputs": [{"type": "node_voltage", "node": "x"}],
        })
    };
    let islands = |more: Vec<Value>| {
        let (model, _) = load(&base(more));
        floating_islands(&model)
            .into_iter()
            .map(|i| i.nodes)
            .collect::<Vec<_>>()
    };
    // A current source, the output of a vccs and a control port connect
    // nothing: x and y stay an island.
    assert_eq!(
        islands(vec![
            json!({"type": "current_source", "name": "J1", "nodes": ["gnd", "x"],
                "waveform": {"type": "dc", "value": 1.0}}),
            json!({"type": "vccs", "name": "G1", "control": ["x", "y"], "output": ["gnd", "y"],
                "transconductance_s": 1e-3}),
        ]),
        [["x", "y"]]
    );
    // The output of a vcvs controlled by p is an ideal branch: with its other
    // end in the island it adds that node (an ideal transformer's secondary).
    assert_eq!(
        islands(vec![
            json!({"type": "vcvs", "name": "K1", "control": ["p", "gnd"],
            "output": ["x", "z"], "gain_v_per_v": 0.01}),
            json!({"type": "capacitor", "name": "CZ", "nodes": ["z", "gnd"],
                "capacitance_f": 1e-12})
        ]),
        [["x", "y", "z"]]
    );
    // A diode that blocks still connects (its blocking resistance), here to gnd.
    assert!(islands(vec![
        json!({"type": "diode", "name": "D1", "nodes": ["y", "gnd"]})
    ])
    .is_empty());
    // The end of a line holds its node through the line.
    assert!(islands(vec![json!({"type": "bergeron_line", "name": "LN",
        "nodes": [["y"], ["p"]], "length_km": 20.0,
        "per_km": {"type": "matrix", "resistance_ohm_per_km": [[0.02]],
            "inductance_h_per_km": [[1.3e-3]], "capacitance_f_per_km": [[9e-9]]}})])
    .is_empty());
    // The point between two capacitances in series is no island.
    assert_eq!(
        islands(vec![
            json!({"type": "capacitor", "name": "C1", "nodes": ["p", "s"], "capacitance_f": 1e-12}),
            json!({"type": "capacitor", "name": "C2", "nodes": ["s", "gnd"], "capacitance_f": 1e-12}),
        ]),
        [["x", "y"]]
    );
}

/// A source of 100 V at `p` and `more` components, at a step of 10 us.
fn circuit(more: Vec<Value>) -> Value {
    let mut components = vec![
        json!({"type": "voltage_source", "name": "E1", "nodes": ["p", "gnd"],
        "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}}),
    ];
    components.extend(more);
    json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 0.01, "initialization": "none"},
        "components": components,
        "outputs": [{"type": "node_voltage", "node": "p"}],
    })
}

/// A resistance of 0.1 ohm from `a` to `b` and 2e-15 F from each to gnd.
fn secondary_load(name: &str, a: &str, b: &str) -> Vec<Value> {
    vec![
        json!({"type": "resistor", "name": format!("R{name}"), "nodes": [a, b],
            "resistance_ohm": 0.1}),
        json!({"type": "capacitor", "name": format!("C{name}{a}"), "nodes": [a, "gnd"],
            "capacitance_f": 2e-15}),
        json!({"type": "capacitor", "name": format!("C{name}{b}"), "nodes": [b, "gnd"],
            "capacitance_f": 2e-15}),
    ]
}

/// The node lists of the islands of `m`, and its W145.
fn islands_of(m: &Value) -> (Vec<Vec<String>>, usize) {
    let (model, warnings) = load(m);
    let islands = floating_islands(&model)
        .into_iter()
        .map(|i| i.nodes)
        .collect();
    (islands, w145(&warnings).len())
}

#[test]
fn the_secondary_windings_of_a_transformer_float() {
    // The ideal transformer of a winding fixes only the voltage across it:
    // a secondary that reaches gnd only through capacitances is an island,
    // also when its winding is one of three.
    let two = json!({"type": "transformer", "name": "T1", "windings": [["p", "gnd"], ["a", "q"]],
        "rated_voltage_kv": [0.2, 0.2], "rated_power_mva": 0.1, "rated_frequency_hz": 50.0,
        "impedance_percent": 4.0, "resistance_percent": 1.0});
    let mut more = vec![two];
    more.extend(secondary_load("1", "a", "q"));
    assert_eq!(
        islands_of(&circuit(more)),
        (vec![vec!["T1:x".into(), "a".into(), "q".into()]], 1)
    );
    let three = json!({"type": "transformer", "name": "T3",
        "windings": [["p", "gnd"], ["a", "q"], ["c", "d"]],
        "rated_voltage_kv": [0.2, 0.1, 0.05], "rated_power_mva": 0.1, "rated_frequency_hz": 50.0,
        "short_circuit": [
            {"windings": [0, 1], "impedance_percent": 4.0, "resistance_percent": 1.0},
            {"windings": [0, 2], "impedance_percent": 6.0, "resistance_percent": 1.0},
            {"windings": [1, 2], "impedance_percent": 3.0, "resistance_percent": 1.0}]});
    let mut more = vec![three];
    more.extend(secondary_load("1", "a", "q"));
    more.extend(secondary_load("2", "c", "d"));
    let (found, warned) = islands_of(&circuit(more));
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found
        .iter()
        .any(|i| i.contains(&"a".to_string()) && i.contains(&"q".to_string())));
    assert!(found
        .iter()
        .any(|i| i.contains(&"c".to_string()) && i.contains(&"d".to_string())));
    assert_eq!(warned, 2);
    // The same secondary held at gnd at one end is no island.
    let grounded = json!({"type": "transformer", "name": "T1", "windings": [["p", "gnd"], ["a", "gnd"]],
        "rated_voltage_kv": [0.2, 0.2], "rated_power_mva": 0.1, "rated_frequency_hz": 50.0,
        "impedance_percent": 4.0, "resistance_percent": 1.0});
    let mut more = vec![grounded];
    more.extend(secondary_load("1", "a", "gnd").into_iter().take(2));
    assert_eq!(islands_of(&circuit(more)), (vec![], 0));
}

#[test]
fn the_delta_or_ungrounded_star_of_a_three_phase_transformer_floats() {
    let source = json!({"type": "three_phase_source", "name": "G1", "bus": "h",
        "line_voltage_rms_v": 400.0, "frequency_hz": 50.0});
    let transformer = |group: &str, lv_neutral: Option<&str>| {
        let mut t = json!({"type": "three_phase_transformer", "name": "T1", "buses": ["h", "l"],
            "vector_group": group, "rated_voltage_kv": [0.4, 0.4], "rated_power_mva": 0.1,
            "rated_frequency_hz": 50.0, "impedance_percent": 4.0, "hv_neutral": "gnd"});
        if let Some(n) = lv_neutral {
            t["lv_neutral"] = n.into();
        }
        t
    };
    let mut loads = Vec::new();
    for (k, (a, b)) in [("l.a", "l.b"), ("l.b", "l.c"), ("l.c", "l.a")]
        .into_iter()
        .enumerate()
    {
        loads.push(
            json!({"type": "resistor", "name": format!("R{k}"), "nodes": [a, b],
            "resistance_ohm": 1.0}),
        );
        loads.push(
            json!({"type": "capacitor", "name": format!("C{k}"), "nodes": [a, "gnd"],
            "capacitance_f": 2e-15}),
        );
    }
    let with = |t: Value| {
        let mut more = vec![source.clone(), t];
        more.extend(loads.clone());
        let mut m = circuit(more);
        m["components"].as_array_mut().unwrap().remove(0);
        m["outputs"] = json!([{"type": "node_voltage", "node": "l.a"}]);
        m
    };
    for (t, what) in [
        (transformer("YNd1", None), "delta"),
        (transformer("YNy0", None), "ungrounded star"),
    ] {
        let (found, warned) = islands_of(&with(t));
        println!("{what}: {found:?}");
        assert_eq!(found.len(), 1, "{what}: {found:?}");
        assert!(
            ["l.a", "l.b", "l.c"]
                .iter()
                .all(|n| found[0].contains(&n.to_string())),
            "{what}: {found:?}"
        );
        assert_eq!(warned, 1, "{what}");
    }
    // A grounded star point holds the secondary.
    let (found, warned) = islands_of(&with(transformer("YNyn0", Some("gnd"))));
    assert_eq!((found.len(), warned), (0, 0), "{found:?}");
}

#[test]
fn an_ideal_three_phase_transformer_holds_its_secondary() {
    // V(side 1) = N V(side 0) holds the potentials to gnd of both sides:
    // no island, even with only capacitances at the secondary.
    let mut more = vec![
        json!({"type": "three_phase_source", "name": "G1", "bus": "h",
            "line_voltage_rms_v": 400.0, "frequency_hz": 50.0}),
        json!({"type": "three_phase_ideal_transformer", "name": "PST", "buses": ["h", "l"],
            "rated_voltage_kv": [0.4, 0.4]}),
    ];
    for (k, (a, b)) in [("l.a", "l.b"), ("l.b", "l.c"), ("l.c", "l.a")]
        .into_iter()
        .enumerate()
    {
        more.push(
            json!({"type": "resistor", "name": format!("R{k}"), "nodes": [a, b],
            "resistance_ohm": 1.0}),
        );
        more.push(
            json!({"type": "capacitor", "name": format!("C{k}"), "nodes": [a, "gnd"],
            "capacitance_f": 2e-15}),
        );
    }
    let mut m = circuit(more);
    m["components"].as_array_mut().unwrap().remove(0);
    m["outputs"] = json!([{"type": "node_voltage", "node": "l.a"}]);
    assert_eq!(islands_of(&m), (vec![], 0));
}
