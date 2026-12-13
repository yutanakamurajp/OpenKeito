//! A model migrated to the current format version gives the same result
//! files, byte for byte, as the model at its own version: for the model of
//! every supported version in `openkeito-model/tests/data/compat/`.

use std::path::PathBuf;

use openkeito_cli::{load_text, run_texts};
use openkeito_model::version::SUPPORTED;
use openkeito_model::{migrate, FormatVersion};

fn fixture(v: FormatVersion) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../openkeito-model/tests/data/compat")
        .join(format!("v{}_{}.json", v.major, v.minor));
    std::fs::read_to_string(path).unwrap()
}

/// The result files of a run of the model `text`.
fn results(label: &str, text: &str) -> Vec<(&'static str, String)> {
    let (loaded, sha256) = load_text(text).unwrap_or_else(|d| panic!("{label}: {d:#?}"));
    let out = run_texts(label, &loaded, &sha256, Some(1));
    assert_eq!(
        out.summary["status"], "completed",
        "{label}: {}",
        out.summary
    );
    out.texts
}

#[test]
fn a_migrated_model_gives_the_same_results() {
    for v in SUPPORTED {
        let text = fixture(v);
        let (loaded, _) = load_text(&text).unwrap();
        let migrated = migrate(loaded.model.into_model(), FormatVersion::CURRENT)
            .unwrap_or_else(|e| panic!("{v}: {e}"));
        let migrated_text = serde_json::to_string_pretty(&migrated.model).unwrap();
        let before = results(&v.to_string(), &text);
        let after = results(&format!("{v} migrated"), &migrated_text);
        assert!(before.iter().any(|(name, _)| *name == "result.csv"), "{v}");
        assert_eq!(before, after, "{v}");
    }
}

#[test]
fn raising_the_version_by_hand_can_change_the_results() {
    // The thyristor of the model of 0.9 is fired between grid points: at the
    // next one at 0.9, at the instant from 0.10 on. `migrate` keeps the
    // first; changing only the version does not.
    let text = fixture(FormatVersion::V0_9);
    let raised = text.replace("\"version\": \"0.9\"", "\"version\": \"0.21\"");
    assert_ne!(text, raised);
    let events = |label: &str, t: &str| {
        results(label, t)
            .into_iter()
            .find(|(name, _)| *name == "events.csv")
            .map(|(_, e)| e)
            .unwrap()
    };
    assert_ne!(events("0.9", &text), events("0.9 raised", &raised));
}
