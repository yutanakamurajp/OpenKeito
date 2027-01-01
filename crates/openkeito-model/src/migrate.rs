//! What a model means at its declared version, and the change of a model to
//! a later version: the one place for the rules of the format that changed
//! with a version ([`VersionRule`]).
//!
//! [`normalize`] runs on every model that is read (`load_str`,
//! `parse_str`): it writes into the model what the declared version leaves
//! out (the defaults that differ between versions), so that the solver needs
//! no version for them. [`migrate`] raises the version of a model and keeps
//! what it means: it writes the old default where a later version changed
//! it, and refuses a change that no field can undo.

use std::fmt;

use crate::controls::Control;
use crate::dc::dc_part;
use crate::diagnostic::{Diagnostic, Severity};
use crate::model::{Component, CurrentPriority, Initialization, Model, PrioritySetting, Switching};
use crate::validate::validate;
use crate::version::{FormatVersion, VersionRule};

/// One change that [`normalize`] or [`migrate`] made to a model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationStep {
    /// The rule that asked for it.
    pub rule: VersionRule,
    /// The JSON path of the field written.
    pub path: String,
    /// What was written, in words.
    pub change: String,
}

/// A model as its declared version means it ([`normalize`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Normalized {
    /// The model with what its version leaves out written in.
    pub model: Model,
    /// The version it declares, when that is a supported one; one that is
    /// not supported is read as [`FormatVersion::FIRST`] (and gets E101).
    pub declared: Option<FormatVersion>,
    /// What was written, in the order of the rules.
    pub steps: Vec<MigrationStep>,
}

/// A model raised to a later version ([`migrate`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Migrated {
    /// The model, with `version` set to `to`.
    pub model: Model,
    /// The version it declared.
    pub from: FormatVersion,
    /// The version it declares now.
    pub to: FormatVersion,
    /// What was written to keep its meaning (also what [`normalize`] wrote).
    pub steps: Vec<MigrationStep>,
}

/// What stops [`migrate`] for one part of a model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigrationBlocker {
    /// The rule whose change no field can undo; `None` for an error that
    /// the model of the new version would have.
    pub rule: Option<VersionRule>,
    /// The JSON path of what is affected.
    pub path: String,
    /// What would change.
    pub reason: String,
    /// What to do about it.
    pub hint: String,
}

/// Why [`migrate`] did not change a model.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum MigrateError {
    /// The model declares a version that is not supported.
    UnsupportedVersion { declared: String },
    /// The version asked for is not supported.
    UnsupportedTarget { to: FormatVersion },
    /// The version asked for is older than the declared one.
    Downgrade {
        from: FormatVersion,
        to: FormatVersion,
    },
    /// The model has errors at its own version (every error and warning of
    /// validation).
    Invalid(Vec<Diagnostic>),
    /// The model would mean something else at the new version.
    Blocked(Vec<MigrationBlocker>),
}

impl fmt::Display for MigrateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MigrateError::UnsupportedVersion { declared } => {
                write!(f, "version \"{declared}\" is not supported")
            }
            MigrateError::UnsupportedTarget { to } => {
                write!(f, "version \"{to}\" is not supported")
            }
            MigrateError::Downgrade { from, to } => write!(
                f,
                "the model has version \"{from}\"; it is not changed to the older \"{to}\""
            ),
            MigrateError::Invalid(d) => write!(
                f,
                "the model has {} error(s) at its own version",
                d.iter().filter(|e| e.severity == Severity::Error).count()
            ),
            MigrateError::Blocked(b) => {
                write!(f, "the model would change its meaning: ")?;
                let parts: Vec<String> = b
                    .iter()
                    .map(|b| format!("{}: {}", b.path, b.reason))
                    .collect();
                write!(f, "{}", parts.join("; "))
            }
        }
    }
}

impl std::error::Error for MigrateError {}

/// Writes into `model` what its declared version leaves out where versions
/// differ: "switching": "interpolated" from 0.10 on, and before 0.18 the
/// threshold 1 of the virtual impedance of a grid-forming converter. A model
/// whose version is not supported is read as the first version. Writing
/// again changes nothing.
pub fn normalize(mut model: Model) -> Normalized {
    let declared = model.format_version();
    let version = model.effective_version();
    let mut steps = Vec::new();
    if version.follows(VersionRule::InterpolatedSwitching) {
        set_switching(&mut model, Switching::Interpolated, &mut steps);
    }
    if !version.follows(VersionRule::ThresholdFromOperatingPoint) {
        fill_thresholds(&mut model, &mut steps);
    }
    Normalized {
        model,
        declared,
        steps,
    }
}

/// The model of a valid `model` at the later version `to`, meaning the
/// same: for every rule that `to` follows and the declared version does not,
/// the old meaning is written into the model where a field can hold it
/// (`"switching": "grid"` for a model before 0.10); where none can, the
/// model is refused ([`MigrateError::Blocked`]). The model that comes back
/// is valid at `to`; `to` may be the declared version (then only
/// [`normalize`] acts).
pub fn migrate(model: Model, to: FormatVersion) -> Result<Migrated, MigrateError> {
    let from = model
        .format_version()
        .ok_or_else(|| MigrateError::UnsupportedVersion {
            declared: model.version.clone(),
        })?;
    if !to.is_supported() {
        return Err(MigrateError::UnsupportedTarget { to });
    }
    if to < from {
        return Err(MigrateError::Downgrade { from, to });
    }
    let found = validate(&model);
    if found.iter().any(|d| d.severity == Severity::Error) {
        return Err(MigrateError::Invalid(found));
    }
    let Normalized {
        mut model,
        mut steps,
        ..
    } = normalize(model);
    let mut blockers = Vec::new();
    for rule in VersionRule::ALL {
        if from.follows(rule) || !to.follows(rule) {
            continue;
        }
        match rule {
            VersionRule::InterpolatedSwitching => {
                set_switching(&mut model, Switching::Grid, &mut steps);
            }
            VersionRule::ThresholdFromOperatingPoint => fill_thresholds(&mut model, &mut steps),
            VersionRule::ExpressionLogic => expressions_keep(&model, from, to, &mut blockers),
            VersionRule::DcInitialization => dc_part_stays_empty(&model, to, &mut blockers),
            VersionRule::SignalAsPriority => priorities_keep(&model, &mut blockers),
        }
    }
    if !blockers.is_empty() {
        return Err(MigrateError::Blocked(blockers));
    }
    model.version = to.to_string();
    let errors: Vec<MigrationBlocker> = validate(&model)
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| MigrationBlocker {
            rule: None,
            path: d.path,
            reason: format!("{} ({}) at version {to}", d.message, d.code),
            hint: d.hint,
        })
        .collect();
    if !errors.is_empty() {
        return Err(MigrateError::Blocked(errors));
    }
    Ok(Migrated {
        model,
        from,
        to,
        steps,
    })
}

/// `simulation.switching` set to `value` when the model leaves it out.
fn set_switching(model: &mut Model, value: Switching, steps: &mut Vec<MigrationStep>) {
    if model.simulation.switching.is_some() {
        return;
    }
    model.simulation.switching = Some(value);
    let rule = VersionRule::InterpolatedSwitching;
    let word = match value {
        Switching::Grid => "grid",
        Switching::Interpolated => "interpolated",
    };
    steps.push(MigrationStep {
        rule,
        path: "simulation.switching".to_string(),
        change: format!(
            "\"{word}\", the default {} {}",
            if value == Switching::Grid {
                "before"
            } else {
                "from"
            },
            rule.since()
        ),
    });
}

/// The threshold 1 of the virtual impedance of every grid-forming converter
/// that leaves it out.
fn fill_thresholds(model: &mut Model, steps: &mut Vec<MigrationStep>) {
    let rule = VersionRule::ThresholdFromOperatingPoint;
    for (i, c) in model.components.iter_mut().enumerate() {
        if let Component::GridFormingConverter(g) = c {
            let before = g.current_limit_method.clone();
            g.current_limit_method.fill_threshold();
            if g.current_limit_method != before {
                steps.push(MigrationStep {
                    rule,
                    path: format!("components[{i}].current_limit_method.threshold_pu"),
                    change: format!("1, the default before {}", rule.since()),
                });
            }
        }
    }
}

/// Every expression compiles at `to` as it does at `from`: from 0.10 on,
/// the names of the new functions are not free for signals and variables.
fn expressions_keep(
    model: &Model,
    from: FormatVersion,
    to: FormatVersion,
    blockers: &mut Vec<MigrationBlocker>,
) {
    let rule = VersionRule::ExpressionLogic;
    for (i, c) in model.controls.iter().enumerate() {
        let Control::Expression(e) = c else {
            continue;
        };
        if e.compile_in(from).ok() != e.compile_in(to).ok() {
            blockers.push(MigrationBlocker {
                rule: Some(rule),
                path: format!("controls[{i}]"),
                reason: format!(
                    "expression \"{}\" uses a name that version {} reserves",
                    e.name,
                    rule.since()
                ),
                hint: "Rename the input signals and variables named acos, asin, floor, ceil, \
                       round or trunc, then migrate again."
                    .to_string(),
            });
        }
    }
}

/// From 0.16 on, the priority of a grid-following converter may name a
/// control signal. A model before 0.16 cannot write a signal there (E102),
/// but it may write a fixed priority, "active" or "reactive", and have a
/// block of that name: from 0.16 on the word would name both, which is an
/// error (E292).
fn priorities_keep(model: &Model, blockers: &mut Vec<MigrationBlocker>) {
    for (i, c) in model.components.iter().enumerate() {
        let Component::GridFollowingConverter(g) = c else {
            continue;
        };
        let Some(PrioritySetting::Fixed(p)) = &g.priority else {
            continue;
        };
        let word = match p {
            CurrentPriority::Active => "active",
            CurrentPriority::Reactive => "reactive",
        };
        if model.controls.iter().any(|b| b.name() == word) {
            blockers.push(MigrationBlocker {
                rule: Some(VersionRule::SignalAsPriority),
                path: format!("components[{i}].priority"),
                reason: format!(
                    "\"priority\": \"{word}\" of \"{}\" would also name the control block \
                     \"{word}\" from version {} on",
                    g.name,
                    VersionRule::SignalAsPriority.since()
                ),
                hint: format!(
                    "Give the block \"{word}\" another name (for example \"{word}_priority\"), \
                     then migrate again."
                ),
            });
        }
    }
}

/// From 0.16 on, the steady-state initialization also solves the dc part;
/// no field gives the start of an older version to a model that has one.
fn dc_part_stays_empty(model: &Model, to: FormatVersion, blockers: &mut Vec<MigrationBlocker>) {
    if model.simulation.initialization != Initialization::SteadyState {
        return;
    }
    let mut later = model.clone();
    later.version = to.to_string();
    let part = dc_part(&later);
    for (i, _) in part.component.iter().enumerate().filter(|(_, &dc)| dc) {
        blockers.push(MigrationBlocker {
            rule: Some(VersionRule::DcInitialization),
            path: format!("components[{i}]"),
            reason: format!(
                "\"{}\" is in the dc part, which the steady-state initialization of version {} \
                 solves (before, the phasor solution alone, without dc, starts it)",
                model.components[i].name(),
                VersionRule::DcInitialization.since()
            ),
            hint: "Keep the declared version, or raise it by hand and check the start of the \
                   run."
                .to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(version: &str, rest: &str) -> Model {
        let text = format!(
            r#"{{"format": "openkeito-model", "version": "{version}",
                "simulation": {{"time_step_s": 1e-5, "end_time_s": 1e-3{rest}}},
                "components": [
                  {{"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"], "waveform": {{"type": "dc", "value": 1.0}}}},
                  {{"type": "resistor", "name": "R1", "nodes": ["n1", "gnd"], "resistance_ohm": 1.0}}
                ]}}"#
        );
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn normalizing_writes_the_default_of_the_declared_version_once() {
        let n = normalize(model("0.10", ""));
        assert_eq!(n.declared, Some(FormatVersion::V0_10));
        assert_eq!(n.model.simulation.switching, Some(Switching::Interpolated));
        assert_eq!(n.steps.len(), 1);
        assert_eq!(n.steps[0].path, "simulation.switching");
        assert_eq!(n.steps[0].rule, VersionRule::InterpolatedSwitching);
        let again = normalize(n.model.clone());
        assert_eq!(again.model, n.model);
        assert!(again.steps.is_empty());
        // Before 0.10 the default stays "grid", which the solver takes for a
        // field left out.
        let old = normalize(model("0.9", ""));
        assert_eq!(old.model.simulation.switching, None);
        assert!(old.steps.is_empty());
        // A version that is not supported is read as the first one.
        let unknown = normalize(model("0.99", ""));
        assert_eq!(unknown.declared, None);
        assert_eq!(unknown.model.simulation.switching, None);
    }

    #[test]
    fn a_model_before_0_10_keeps_grid_switching_at_a_later_version() {
        let m = migrate(model("0.9", ""), FormatVersion::CURRENT).unwrap();
        assert_eq!(m.from, FormatVersion::V0_9);
        assert_eq!(m.to, FormatVersion::CURRENT);
        assert_eq!(m.model.version, FormatVersion::CURRENT.to_string());
        assert_eq!(m.model.simulation.switching, Some(Switching::Grid));
        assert_eq!(m.steps.len(), 1);
        assert!(m.steps[0].change.contains("\"grid\""), "{:?}", m.steps);
        // Below 0.10 nothing changes.
        let m = migrate(model("0.5", ""), FormatVersion::V0_9).unwrap();
        assert_eq!(m.model.simulation.switching, None);
        assert!(m.steps.is_empty());
        // A switching written stays.
        let m = migrate(
            model("0.9", r#", "switching": "interpolated""#),
            FormatVersion::CURRENT,
        )
        .unwrap();
        assert_eq!(m.model.simulation.switching, Some(Switching::Interpolated));
        assert!(m.steps.is_empty());
    }

    #[test]
    fn a_model_is_not_migrated_down_or_to_a_version_that_is_not_supported() {
        assert_eq!(
            migrate(model("0.10", ""), FormatVersion::V0_9),
            Err(MigrateError::Downgrade {
                from: FormatVersion::V0_10,
                to: FormatVersion::V0_9
            })
        );
        let to = FormatVersion::new(0, 99);
        assert_eq!(
            migrate(model("0.10", ""), to),
            Err(MigrateError::UnsupportedTarget { to })
        );
        assert_eq!(
            migrate(model("0.99", ""), FormatVersion::CURRENT),
            Err(MigrateError::UnsupportedVersion {
                declared: "0.99".to_string()
            })
        );
        let mut invalid = model("0.10", "");
        invalid.simulation.time_step_s = -1.0;
        let Err(MigrateError::Invalid(d)) = migrate(invalid, FormatVersion::CURRENT) else {
            panic!("an invalid model is not migrated");
        };
        assert!(d.iter().any(|d| d.code == "E110"), "{d:?}");
    }

    #[test]
    fn an_expression_with_a_name_that_0_10_reserves_is_not_migrated() {
        let mut m = model("0.9", "");
        m.controls = serde_json::from_str(
            r#"[{"type": "constant", "name": "floor", "value": 1.0},
                {"type": "expression", "name": "y", "inputs": ["floor"], "expression": "2 * floor"}]"#,
        )
        .unwrap();
        assert!(validate(&m).is_empty(), "{:?}", validate(&m));
        let Err(MigrateError::Blocked(b)) = migrate(m.clone(), FormatVersion::CURRENT) else {
            panic!("the expression changes");
        };
        assert_eq!(b.len(), 1);
        assert_eq!(b[0].rule, Some(VersionRule::ExpressionLogic));
        assert_eq!(b[0].path, "controls[1]");
        // Up to 0.9 the name is free.
        assert!(migrate(m, FormatVersion::V0_9).is_ok());
    }

    #[test]
    fn a_dc_part_that_0_16_would_solve_at_the_start_is_not_migrated() {
        // The dc side of a converter with a capacitor: before 0.16 the
        // phasor solution starts it without dc (W294), from 0.16 on a dc solution.
        let m: Model = serde_json::from_str(
            r#"{"format": "openkeito-model", "version": "0.15",
                "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3, "initialization": "steady_state"},
                "components": [
                  {"type": "three_phase_source", "name": "G1", "bus": "b3", "neutral": "gnd",
                   "line_voltage_rms_v": 6600.0, "frequency_hz": 50.0, "angle_deg": 0.0,
                   "impedance": {"type": "sequence", "r1_ohm": 0.05, "l1_h": 0.001, "r0_ohm": 0.1, "l0_h": 0.003}},
                  {"type": "grid_following_converter", "name": "PV1", "bus": "b3", "neutral": "gnd",
                   "dc_nodes": ["p", "m"], "current_limit_pu": 1.1, "current_time_constant_s": 0.001,
                   "dc_voltage_kv": 12.0, "modulation_limit": 1.155,
                   "operating_point": {"active_power_mw": 1.5, "angle_deg": -3.2, "reactive_power_mvar": 0.2, "voltage_kv": 6.55},
                   "pll_damping": 0.707, "pll_natural_frequency_hz": 20.0, "priority": "reactive",
                   "rated_frequency_hz": 50.0, "rated_power_mva": 2.0, "rated_voltage_kv": 6.6,
                   "reactor_reactance_pu": 0.15, "reactor_resistance_pu": 0.005,
                   "reference": {"type": "power", "active_power_mw": 1.5, "reactive_power_mvar": 0.2,
                                 "minimum_voltage_pu": 0.1, "voltage_filter_time_constant_s": 0.02},
                   "voltage_feedforward_time_constant_s": 0.0},
                  {"type": "capacitor", "name": "Cdc", "nodes": ["p", "m"], "capacitance_f": 0.01, "initial_voltage_v": 12000.0},
                  {"type": "resistor", "name": "Rg", "nodes": ["m", "gnd"], "resistance_ohm": 1e6}
                ]}"#,
        )
        .unwrap();
        let found = validate(&m);
        assert!(
            found.iter().all(|d| d.severity == Severity::Warning),
            "{found:?}"
        );
        let Err(MigrateError::Blocked(b)) = migrate(m.clone(), FormatVersion::CURRENT) else {
            panic!("the start changes");
        };
        assert!(!b.is_empty());
        assert!(b
            .iter()
            .all(|b| b.rule == Some(VersionRule::DcInitialization)));
        assert!(b.iter().any(|b| b.path == "components[2]"), "{b:?}");
        // Up to 0.15 nothing changes; without the steady-state start neither.
        assert!(migrate(m.clone(), FormatVersion::V0_15).is_ok());
        let mut at_rest = m;
        at_rest.simulation.initialization = Initialization::None;
        assert!(migrate(at_rest, FormatVersion::CURRENT).is_ok());
    }

    #[test]
    fn a_fixed_priority_with_a_block_of_its_name_is_not_migrated_past_0_16() {
        // Before 0.16 "reactive" is the fixed priority and the block of
        // that name is another thing; from 0.16 on the word would name both
        // (E292).
        let m: Model = serde_json::from_str(
            r#"{"format": "openkeito-model", "version": "0.15",
                "simulation": {"time_step_s": 1e-5, "end_time_s": 1e-3},
                "components": [
                  {"type": "three_phase_source", "name": "G1", "bus": "b3", "neutral": "gnd",
                   "line_voltage_rms_v": 6600.0, "frequency_hz": 50.0, "angle_deg": 0.0,
                   "impedance": {"type": "sequence", "r1_ohm": 0.05, "l1_h": 0.001, "r0_ohm": 0.1, "l0_h": 0.003}},
                  {"type": "grid_following_converter", "name": "PV1", "bus": "b3", "neutral": "gnd",
                   "current_limit_pu": 1.1, "current_time_constant_s": 0.001,
                   "dc_voltage_kv": 12.0, "modulation_limit": 1.155,
                   "operating_point": {"active_power_mw": 1.5, "angle_deg": -3.2, "reactive_power_mvar": 0.2, "voltage_kv": 6.55},
                   "pll_damping": 0.707, "pll_natural_frequency_hz": 20.0, "priority": "reactive",
                   "rated_frequency_hz": 50.0, "rated_power_mva": 2.0, "rated_voltage_kv": 6.6,
                   "reactor_reactance_pu": 0.15, "reactor_resistance_pu": 0.005,
                   "reference": {"type": "power", "active_power_mw": 1.5, "reactive_power_mvar": 0.2,
                                 "minimum_voltage_pu": 0.1, "voltage_filter_time_constant_s": 0.02},
                   "voltage_feedforward_time_constant_s": 0.0}
                ],
                "controls": [{"type": "constant", "name": "reactive", "value": 1.0}]}"#,
        )
        .unwrap();
        let found = validate(&m);
        assert!(
            found.iter().all(|d| d.severity == Severity::Warning),
            "{found:?}"
        );
        let mut at_0_16 = m.clone();
        at_0_16.version = "0.16".to_string();
        assert!(
            validate(&at_0_16).iter().any(|d| d.code == "E292"),
            "the case the rule is about"
        );
        let Err(MigrateError::Blocked(b)) = migrate(m.clone(), FormatVersion::CURRENT) else {
            panic!("the priority changes");
        };
        assert_eq!(b.len(), 1, "{b:?}");
        assert_eq!(b[0].rule, Some(VersionRule::SignalAsPriority));
        assert_eq!(b[0].path, "components[1].priority");
        assert!(b[0].hint.contains("\"reactive_priority\""), "{}", b[0].hint);
        // Up to 0.15 nothing changes; with the block renamed the model
        // migrates.
        assert!(migrate(m.clone(), FormatVersion::V0_15).is_ok());
        let mut renamed = m;
        renamed.controls = serde_json::from_str(
            r#"[{"type": "constant", "name": "reactive_priority", "value": 1.0}]"#,
        )
        .unwrap();
        assert!(migrate(renamed, FormatVersion::CURRENT).is_ok());
    }

    #[test]
    fn the_steps_and_blockers_say_what_they_are_about() {
        let e = MigrateError::Blocked(vec![MigrationBlocker {
            rule: None,
            path: "controls[0]".to_string(),
            reason: "r".to_string(),
            hint: "h".to_string(),
        }]);
        assert_eq!(
            e.to_string(),
            "the model would change its meaning: controls[0]: r"
        );
    }
}
