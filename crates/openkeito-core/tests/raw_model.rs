//! A model that does not come through `load_str` (deserialized with serde,
//! or built in code) means what its declared version says, as one read from
//! a file: `Simulator::from_model` and `FrequencyScanner::from_model` write
//! in what the version leaves out (`openkeito_model::normalize`) before they
//! validate and build it.

use std::path::PathBuf;

use openkeito_core::{FrequencyScanner, Simulator};
use openkeito_model::version::SUPPORTED;
use openkeito_model::Model;

fn read(path: &str) -> String {
    std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}

/// The rows of a run, with the events.
fn run(m: &Model) -> (Vec<(f64, Vec<f64>)>, usize) {
    let sim = Simulator::from_model(m).unwrap_or_else(|d| panic!("{}: {d:#?}", m.name));
    let mut rows = Vec::new();
    let stats = sim
        .run(|t, row| {
            rows.push((t, row.to_vec()));
            Ok(())
        })
        .unwrap();
    (rows, stats.events.len())
}

/// The model of `text` as `load_str` reads it, and as serde reads it.
fn both(text: &str) -> (Model, Model) {
    let loaded = openkeito_model::load_str(text).unwrap().model.into_model();
    let raw: Model = serde_json::from_str(text).unwrap();
    (loaded, raw)
}

#[test]
fn a_deserialized_model_runs_as_a_loaded_one() {
    for v in SUPPORTED {
        let text = read(&format!(
            "../openkeito-model/tests/data/compat/v{}_{}.json",
            v.major, v.minor
        ));
        let (loaded, raw) = both(&text);
        assert_eq!(run(&loaded), run(&raw), "{v}");
    }
}

/// The buck converter switches between grid points: with "switching" left
/// out, a model of 0.10 or later switches at the instants, one before at the
/// grid points, also when it is not read by `load_str`.
#[test]
fn the_switching_of_a_deserialized_model_follows_its_version() {
    let mut doc: serde_json::Value =
        serde_json::from_str(&read("../../examples/buck.json")).unwrap();
    assert_eq!(doc["version"], "0.2");
    assert!(doc["simulation"].get("switching").is_none());
    let grid = both(&doc.to_string());
    doc["version"] = "0.21".into();
    let interpolated = both(&doc.to_string());
    assert_eq!(run(&grid.0), run(&grid.1));
    assert_eq!(run(&interpolated.0), run(&interpolated.1));
    assert_ne!(run(&grid.1).0, run(&interpolated.1).0);
}

#[test]
fn a_deserialized_model_scans_as_a_loaded_one() {
    for path in [
        "../../examples/three_phase_fault.json",
        "../../examples/line_energization.json",
    ] {
        let (loaded, raw) = both(&read(path));
        let scan = |m: &Model| {
            let mut rows = Vec::new();
            FrequencyScanner::from_model(m)
                .unwrap()
                .run(|f, v| {
                    rows.push((f, v.to_vec()));
                    Ok(())
                })
                .unwrap();
            rows
        };
        assert_eq!(scan(&loaded), scan(&raw), "{path}");
    }
}

/// A model built from a `ValidatedModel` (`Simulator::new`,
/// `FrequencyScanner::new`) is the one that `from_model` builds; a scan of a
/// model without `frequency_scan` ends with E190, after the errors of an
/// invalid model.
#[test]
fn the_entries_of_a_validated_model_build_the_same() {
    let text = read("../../examples/three_phase_fault.json");
    let raw: Model = serde_json::from_str(&text).unwrap();
    let validated = openkeito_model::ValidatedModel::new(raw.clone()).unwrap();
    let rows = |sim: Simulator| {
        let mut rows = Vec::new();
        sim.run(|t, row| {
            rows.push((t, row.to_vec()));
            Ok(())
        })
        .unwrap();
        rows
    };
    assert_eq!(
        rows(Simulator::new(&validated).unwrap()),
        rows(Simulator::from_model(&raw).unwrap())
    );

    let codes = |d: Vec<openkeito_model::Diagnostic>| -> Vec<String> {
        d.into_iter().map(|d| d.code.to_string()).collect()
    };
    let mut without = raw.clone();
    without.frequency_scan = None;
    let validated = openkeito_model::ValidatedModel::new(without.clone()).unwrap();
    let from_validated = codes(FrequencyScanner::new(&validated).unwrap_err());
    assert_eq!(from_validated.last().map(String::as_str), Some("E190"));
    assert_eq!(
        from_validated,
        codes(FrequencyScanner::from_model(&without).unwrap_err())
    );
    without.simulation.time_step_s = -1.0;
    let invalid = codes(FrequencyScanner::from_model(&without).unwrap_err());
    assert!(invalid.contains(&"E110".to_string()), "{invalid:?}");
    assert_eq!(invalid.last().map(String::as_str), Some("E190"));
}

/// `Simulator::prepared` builds from a `PreparedModel` what `Simulator::new`
/// builds; a DLL that cannot be loaded is refused by `PreparedModel::new` as
/// by `dll::check` (E323, or E321 in a build without the loader).
#[test]
fn a_prepared_model_builds_the_same() {
    let raw: Model = serde_json::from_str(&read("../../examples/three_phase_fault.json")).unwrap();
    let validated = openkeito_model::ValidatedModel::new(raw).unwrap();
    let prepared =
        openkeito_core::PreparedModel::new(&validated, std::path::Path::new("")).unwrap();
    assert!(std::ptr::eq(prepared.model(), &validated));
    let rows = |sim: Simulator| {
        let mut rows = Vec::new();
        sim.run(|t, row| {
            rows.push((t, row.to_vec()));
            Ok(())
        })
        .unwrap();
        rows
    };
    assert_eq!(
        rows(Simulator::prepared(prepared).unwrap()),
        rows(Simulator::new(&validated).unwrap())
    );

    let mut doc: serde_json::Value =
        serde_json::from_str(&read("../../examples/rlc.json")).unwrap();
    doc["version"] = "0.11".into();
    doc["controls"] = serde_json::json!([
        {"type": "constant", "name": "one", "value": 1.0},
        {"type": "dll", "name": "ctl", "path": "no-such.dll", "inputs": ["one"], "outputs": ["y"]}
    ]);
    let validated =
        openkeito_model::ValidatedModel::new(serde_json::from_value(doc).unwrap()).unwrap();
    let dir = std::path::Path::new("");
    let codes = |d: Vec<openkeito_model::Diagnostic>| -> Vec<&'static str> {
        d.into_iter().map(|d| d.code).collect()
    };
    let expected = if openkeito_core::dll::supported() {
        "E323"
    } else {
        "E321"
    };
    let refused = codes(openkeito_core::PreparedModel::new(&validated, dir).unwrap_err());
    assert_eq!(refused, [expected]);
    assert_eq!(codes(openkeito_core::dll::check(&validated, dir)), refused);
    assert_eq!(codes(Simulator::new(&validated).unwrap_err()), refused);
}
