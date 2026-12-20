//! Every supported format version has a model in `tests/data/compat/`
//! (`v0_<minor>.json`) that uses what that version adds. Each is read as its
//! version means it, is refused at the version before, and migrates to the
//! current version with the same meaning.

use std::path::PathBuf;

use openkeito_model::version::SUPPORTED;
use openkeito_model::{
    load_str, migrate, CurrentLimitMethod, FormatVersion, Model, Switching, Threads, ThreadsWord,
    VersionRule,
};

fn compat_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/compat")
}

/// The file of a version: "0.10" in `v0_10.json`.
fn file_name(v: FormatVersion) -> String {
    format!("v{}_{}.json", v.major, v.minor)
}

fn fixture(v: FormatVersion) -> String {
    std::fs::read_to_string(compat_dir().join(file_name(v))).unwrap()
}

fn assert_expected_warnings(v: FormatVersion, warnings: &[openkeito_model::Diagnostic]) {
    if v == FormatVersion::V0_24 {
        let codes: Vec<&str> = warnings.iter().map(|w| w.code).collect();
        assert_eq!(
            codes,
            ["W350"],
            "{v} adds artificial_line, which emits mandatory W350: {warnings:#?}"
        );
    } else {
        assert!(warnings.is_empty(), "{v}: {warnings:#?}");
    }
}

fn load(v: FormatVersion) -> Model {
    let loaded = load_str(&fixture(v)).unwrap_or_else(|d| panic!("{v}: {d:#?}"));
    assert_expected_warnings(v, &loaded.warnings);
    loaded.model.into_model()
}

/// The text of the fixture of `v` with `version` declared instead.
fn declared_as(v: FormatVersion, version: &str) -> String {
    let mut doc: serde_json::Value = serde_json::from_str(&fixture(v)).unwrap();
    doc["version"] = serde_json::Value::String(version.to_string());
    doc.to_string()
}

fn threshold(m: &Model) -> Option<f64> {
    m.components.iter().find_map(|c| match c {
        openkeito_model::Component::GridFormingConverter(g) => match g.current_limit_method {
            CurrentLimitMethod::VirtualImpedance { threshold_pu, .. } => Some(threshold_pu?),
            CurrentLimitMethod::Saturation => None,
        },
        _ => None,
    })
}

#[test]
fn there_is_one_fixture_for_every_supported_version_and_no_other() {
    let mut files: Vec<String> = std::fs::read_dir(compat_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    let mut expected: Vec<String> = SUPPORTED.iter().map(|v| file_name(*v)).collect();
    expected.sort();
    assert_eq!(
        files, expected,
        "a supported version without its fixture, or a fixture of a version that is not supported"
    );
    for v in SUPPORTED {
        let doc: serde_json::Value = serde_json::from_str(&fixture(v)).unwrap();
        assert_eq!(doc["version"], v.to_string(), "{}", file_name(v));
        assert_eq!(
            FormatVersion::supported(doc["version"].as_str().unwrap()),
            Some(v)
        );
    }
}

#[test]
fn every_fixture_is_read_without_errors_or_warnings() {
    for v in SUPPORTED {
        let m = load(v);
        assert_eq!(m.format_version(), Some(v));
        assert_eq!(m.effective_version(), v);
    }
}

#[test]
fn every_fixture_is_refused_at_the_version_before_its_own() {
    for v in SUPPORTED.into_iter().skip(1) {
        let before = v.previous().unwrap();
        let errors =
            load_str(&declared_as(v, &before.to_string())).expect_err(&format!("{v} at {before}"));
        assert_eq!(errors.len(), 1, "{v}: {errors:#?}");
        assert_eq!(errors[0].code, "E102", "{v}: {errors:#?}");
        assert!(
            errors[0]
                .hint
                .starts_with(&format!("Set \"version\": \"{v}\". Version {v} adds ")),
            "{v}: {}",
            errors[0].hint
        );
    }
}

#[test]
fn a_version_that_is_not_supported_is_refused_with_e101() {
    for text in ["0.25", "0.010", "1.0", "latest"] {
        let errors = load_str(&declared_as(FormatVersion::V0_1, text)).unwrap_err();
        assert_eq!(errors.len(), 1, "{text}: {errors:#?}");
        assert_eq!(errors[0].code, "E101");
        assert_eq!(errors[0].path, "version");
    }
}

#[test]
fn what_a_version_leaves_out_is_read_as_that_version_means_it() {
    // simulation.switching: "grid" up to 0.9 (left out), "interpolated" from
    // 0.10 on (written in when read).
    for v in SUPPORTED {
        let expected = if v.follows(VersionRule::InterpolatedSwitching) {
            Some(Switching::Interpolated)
        } else {
            None
        };
        let m = load(v);
        assert_eq!(m.simulation.switching, expected, "{v}");
        assert_eq!(
            m.simulation.switching(),
            expected.unwrap_or(Switching::Grid)
        );
    }
    // The threshold of the virtual impedance: 1 before 0.18, the operating
    // point from it on.
    assert_eq!(threshold(&load(FormatVersion::V0_13)), Some(1.0));
    assert_eq!(threshold(&load(FormatVersion::V0_17)), Some(1.0));
    assert_eq!(threshold(&load(FormatVersion::V0_18)), None);
    // "auto" threads from 0.21 on.
    assert_eq!(
        load(FormatVersion::V0_21).simulation.threads,
        Some(Threads::Word(ThreadsWord::Auto))
    );
    // The same model text means the other default at the other side of
    // 0.10.
    let at_0_10 = load_str(&declared_as(FormatVersion::V0_9, "0.10")).unwrap();
    assert_eq!(
        at_0_10.model.simulation.switching,
        Some(Switching::Interpolated)
    );
}

#[test]
fn every_fixture_migrates_to_the_current_version_with_the_same_meaning() {
    for v in SUPPORTED {
        let source = load(v);
        let m =
            migrate(source.clone(), FormatVersion::CURRENT).unwrap_or_else(|e| panic!("{v}: {e}"));
        assert_eq!((m.from, m.to), (v, FormatVersion::CURRENT));
        assert_eq!(m.model.version, FormatVersion::CURRENT.to_string());
        // What the old version left out is written in as it meant it.
        assert_eq!(
            m.model.simulation.switching(),
            source.simulation.switching()
        );
        assert!(m.model.simulation.switching.is_some(), "{v}");
        assert_eq!(threshold(&m.model), threshold(&source), "{v}");
        let wrote_grid = m
            .steps
            .iter()
            .any(|s| s.rule == VersionRule::InterpolatedSwitching);
        assert_eq!(
            wrote_grid,
            !v.follows(VersionRule::InterpolatedSwitching),
            "{v}"
        );
        // The model written out reads back as the same document, at the
        // current version.
        let text = serde_json::to_string_pretty(&m.model).unwrap();
        let again = load_str(&text).unwrap_or_else(|d| panic!("{v}: {d:#?}"));
        assert_expected_warnings(v, &again.warnings);
        assert_eq!(
            serde_json::to_value(&again.model).unwrap(),
            serde_json::to_value(&m.model).unwrap(),
            "{v}"
        );
        // Apart from the version and the fields written in, nothing changed.
        let mut back = m.model.clone();
        back.version = source.version.clone();
        back.simulation.switching = source.simulation.switching;
        assert_eq!(back, source, "{v}");
    }
}

#[test]
fn migrating_one_version_at_a_time_ends_where_one_step_does() {
    for v in SUPPORTED {
        let direct = migrate(load(v), FormatVersion::CURRENT).unwrap().model;
        let mut model = load(v);
        let mut at = v;
        while let Some(next) = at.next() {
            model = migrate(model, next).unwrap().model;
            at = next;
        }
        assert_eq!(model, direct, "{v}");
        // A model at the current version stays as it is.
        let same = migrate(direct.clone(), FormatVersion::CURRENT).unwrap();
        assert_eq!(same.model, direct);
        assert!(same.steps.is_empty(), "{v}: {:?}", same.steps);
    }
}
