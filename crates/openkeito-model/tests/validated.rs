//! What a `ValidatedModel` holds of its validation (the expanded model, the
//! order of evaluation of the blocks, the compiled expressions, the modes of
//! the lines, the vector groups and the generator masses of the shafts) is
//! what the functions of the model crate give for the model.

use std::path::PathBuf;

use openkeito_model::{
    evaluation_plan, expanded, load_str, Component, Control, ValidatedModel, VectorGroup,
};

fn example(name: &str) -> ValidatedModel {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    load_str(&std::fs::read_to_string(path).unwrap())
        .unwrap()
        .model
}

#[test]
fn the_facts_are_those_of_the_model() {
    let mut seen = [0; 5];
    for name in [
        "data_center.json",
        "ground_wire_line.json",
        "three_phase_fault.json",
        "torsional_shaft.json",
        "expression_control.json",
        "grid_forming_lc.json",
        "buck.json",
    ] {
        let v = example(name);
        let m = v.model();
        let with_blocks = expanded(m);
        assert_eq!(v.expanded(), &*with_blocks, "{name}");
        assert_eq!(
            v.evaluation_plan(),
            evaluation_plan(&with_blocks.controls, m.simulation.time_step_s)
                .unwrap()
                .as_slice(),
            "{name}"
        );
        if with_blocks.controls.len() > m.controls.len() {
            seen[4] += 1;
        }
        for (i, c) in with_blocks.controls.iter().enumerate() {
            if let Control::Expression(e) = c {
                assert_eq!(
                    v.compiled_expression(i),
                    &e.compile_in(v.version()).unwrap(),
                    "{name}"
                );
                seen[0] += 1;
            }
        }
        for (i, c) in m.components.iter().enumerate() {
            match c {
                Component::BergeronLine(l) => {
                    assert_eq!(v.line_modes(i), &l.modes().unwrap(), "{name}");
                    seen[1] += 1;
                }
                Component::ThreePhaseTransformer(t) => {
                    let g = VectorGroup::parse(&t.vector_group).unwrap();
                    assert_eq!(v.vector_group(i), (g, g.kind().unwrap()), "{name}");
                    seen[2] += 1;
                }
                Component::SynchronousMachine(s) => {
                    let shaft = v.shaft(i);
                    assert_eq!(shaft.is_some(), s.shaft.is_some(), "{name}");
                    if let (Some((held, generator)), Some(own)) = (shaft, &s.shaft) {
                        assert_eq!(held, own, "{name}");
                        assert_eq!(Some(generator), own.generator(), "{name}");
                        seen[3] += 1;
                    }
                }
                _ => assert!(v.shaft(i).is_none(), "{name}"),
            }
        }
    }
    // Every kind of fact is seen at least once.
    assert!(seen.iter().all(|&n| n > 0), "{seen:?}");
}

#[test]
fn every_supported_vector_group_has_a_kind() {
    for name in openkeito_model::VECTOR_GROUPS {
        for (hv, lv) in [("", ""), ("N", ""), ("", "n"), ("N", "n")] {
            let mut chars = name.chars();
            let h = chars.next().unwrap();
            let l = chars.next().unwrap();
            let clock: String = chars.collect();
            let text = match (h, l) {
                ('Y', 'y') => format!("Y{hv}y{lv}{clock}"),
                ('Y', 'd') => format!("Y{hv}d{clock}"),
                ('D', 'y') => format!("Dy{lv}{clock}"),
                _ => format!("Dd{clock}"),
            };
            let g = VectorGroup::parse(&text).unwrap_or_else(|| panic!("{text}"));
            assert!(g.kind().is_some(), "{text}");
        }
    }
}

/// The accessors of one kind of fact name the component they are asked for
/// when it is of another kind (an error of the caller).
#[test]
#[should_panic(expected = "components[0] is not a bergeron_line")]
fn the_modes_of_another_component_are_refused() {
    let v = example("buck.json");
    let _ = v.line_modes(0);
}

/// The circuit of a blocked grid-following converter: "diodes" with its dc
/// nodes, "open", and no circuit at all for "diodes" without dc nodes (E291),
/// whose diodes would have nothing to conduct into.
#[test]
fn a_converter_blocked_onto_diodes_needs_its_dc_nodes() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/frt.json");
    let doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let circuit_of = |behavior: &str, dc: bool| {
        let mut doc = doc.clone();
        for c in doc["components"].as_array_mut().unwrap() {
            if c["type"] == "grid_following_converter" {
                c["blocked_behavior"] = behavior.into();
                if dc {
                    c["dc_nodes"] = serde_json::json!(["dcp", "dcn"]);
                }
            }
        }
        let m: openkeito_model::Model = serde_json::from_value(doc).unwrap();
        let c = m
            .components
            .iter()
            .find(|c| matches!(c, Component::GridFollowingConverter(_)))
            .unwrap()
            .clone();
        openkeito_model::converter_circuit(&c).map(|k| match k.block {
            Some(openkeito_model::BlockedCircuit::Diodes { dc_nodes }) => {
                format!("diodes {}", dc_nodes.join(" "))
            }
            Some(openkeito_model::BlockedCircuit::Open) => "open".to_string(),
            None => "none".to_string(),
        })
    };
    assert_eq!(
        circuit_of("diodes", true).as_deref(),
        Some("diodes dcp dcn")
    );
    assert_eq!(circuit_of("open", true).as_deref(), Some("open"));
    assert_eq!(circuit_of("open", false).as_deref(), Some("open"));
    assert_eq!(circuit_of("diodes", false), None);
}
