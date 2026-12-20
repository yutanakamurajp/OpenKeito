//! Shared helpers for property-based tests in `openkeito-core`.
//!
//! All property tests use [`proptest_config`] so that `PROPTEST_CASES` and
//! `PROPTEST_RNG_SEED` override the defaults while `proptest-regressions/`
//! files are never created.
#![allow(dead_code)]

use openkeito_core::Simulator;
use openkeito_model::{Component, Method, Model};
use proptest::prelude::*;

use super::{run_sim, Run};

/// Default case count per property test when `PROPTEST_CASES` is unset.
pub const DEFAULT_CASES: u32 = 64;

/// Builds a `ProptestConfig` that honors `PROPTEST_CASES` and
/// `PROPTEST_RNG_SEED` while disabling `proptest-regressions/` persistence.
pub fn proptest_config(default_cases: u32) -> ProptestConfig {
    proptest::test_runner::contextualize_config(ProptestConfig {
        cases: default_cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    })
}

/// Samples a positive floating-point value log-uniformly on `[min, max]`.
pub fn log_uniform(min: f64, max: f64) -> impl Strategy<Value = f64> {
    let lo = min.ln();
    let hi = max.ln();
    (lo..=hi).prop_map(f64::exp)
}

/// Samples an integration method (`2s-dirk` or `trapezoidal`).
pub fn arb_method() -> impl Strategy<Value = Method> {
    prop_oneof![Just(Method::TwoStageDirk), Just(Method::Trapezoidal)]
}

/// Builds and runs a structurally valid `Model` on one thread in model order.
pub fn run_valid_model(model: &Model) -> Run {
    let sim = Simulator::from_model(model)
        .unwrap_or_else(|diags| panic!("structurally valid model failed to build: {diags:#?}"));
    run_sim(sim, model.simulation.time_step_s)
}

/// Builds and runs a structurally valid `Model` with explicit thread count and
/// part-solving order.
pub fn run_valid_model_with(model: &Model, threads: usize, part_order: u64) -> Run {
    let mut sim = Simulator::from_model(model)
        .unwrap_or_else(|diags| panic!("structurally valid model failed to build: {diags:#?}"))
        .with_part_order(part_order);
    sim.use_threads(threads);
    run_sim(sim, model.simulation.time_step_s)
}

/// Verifies that every timestamp and every recorded value in `run` is finite.
pub fn assert_all_finite(run: &Run, label: &str) {
    for (row_idx, (&t, row)) in run.t.iter().zip(&run.rows).enumerate() {
        assert!(
            t.is_finite(),
            "{label}: non-finite time at row {row_idx}: {t:?}"
        );
        for (col_idx, &v) in row.iter().enumerate() {
            assert!(
                v.is_finite(),
                "{label}: non-finite value at row {row_idx} (t={t:e}), col `{}`: {v:?}",
                run.columns[col_idx],
            );
        }
    }
}

/// Maximum capacitance across all `Capacitor` components in `model`.
pub fn max_capacitance(model: &Model) -> f64 {
    model
        .components
        .iter()
        .filter_map(|c| match c {
            Component::Capacitor(cap) => Some(cap.capacitance_f),
            _ => None,
        })
        .fold(0.0_f64, f64::max)
}

/// Maximum absolute voltage seen across all `V(...)` and `U(...)` columns in
/// `run`, plus initial capacitor voltages in `model`.
pub fn max_voltage_scale(model: &Model, run: &Run) -> f64 {
    let mut vmax = model
        .components
        .iter()
        .filter_map(|c| match c {
            Component::Capacitor(cap) => Some(cap.initial_voltage_v.abs()),
            _ => None,
        })
        .fold(0.0_f64, f64::max);

    for (col_idx, name) in run.columns.iter().enumerate() {
        if name.starts_with("V(") || name.starts_with("U(") {
            for row in &run.rows {
                vmax = vmax.max(row[col_idx].abs());
            }
        }
    }
    vmax
}

/// Theoretical `t = 0+` capacitor-current rounding floor:
/// `tau_t0 = 100 * (C_max * V_max / (1e-6 * h)) * eps`.
///
/// At `t = 0+`, the solver takes an initial backward-Euler stage of length
/// `eps_t = 1e-6 * h`. Rounding of `C * V / eps_t` introduces an error of
/// `O(C_max * V_max * eps_mach / (1e-6 * h))` in capacitor currents. Under
/// `2s-dirk`, `t = 0+` is not committed, so this floor applies only at row 0;
/// under `trapezoidal`, `R(inf) = -1` propagates that derivative error without
/// damping across all subsequent steps.
pub fn t0_current_floor(c_max: f64, v_max: f64, h: f64) -> f64 {
    if c_max == 0.0 || v_max == 0.0 {
        return 0.0;
    }
    100.0 * (c_max * v_max / (1e-6 * h)) * f64::EPSILON
}

/// Extracts the column kind prefix (the letters before `'('`, e.g. `"V"`, `"I"`).
pub fn column_kind(name: &str) -> &str {
    name.split('(').next().unwrap_or("")
}

/// Returns the relative tolerance bound derived from step count `steps` and
/// worst condition estimate `kappa`.
pub fn step_rel_tol(steps: u64, kappa: f64) -> f64 {
    let kappa = kappa.max(1.0);
    (1e-8_f64).max(10.0 * (100.0 + steps as f64) * kappa * f64::EPSILON)
}

/// Computes the peak magnitude per column kind (`"V"`, `"I"`, etc.) across a
/// slice of `(run, weight)` pairs, summing weighted peaks so that near-total
/// cancellation in linear combinations still uses the uncancelled scale.
pub fn kind_peak(runs: &[(&Run, f64)], kind: &str) -> f64 {
    let mut total = 0.0_f64;
    for &(run, weight) in runs {
        let mut run_peak = 0.0_f64;
        for (col_idx, name) in run.columns.iter().enumerate() {
            if column_kind(name) == kind {
                for row in &run.rows {
                    run_peak = run_peak.max(row[col_idx].abs());
                }
            }
        }
        total += weight.abs() * run_peak;
    }
    total
}

/// Compares two runs column-by-column using the column-kind peak scaling and
/// the `t = 0+` current rounding floor `tau_t0`.
///
/// `col_map` maps each column index `c` in `expected` to `(col_in_actual, sign)`
/// so that `actual[row][col_in_actual]` is compared against `sign * expected[row][c]`.
pub fn assert_runs_close(
    label: &str,
    expected: &Run,
    actual: &Run,
    method: Method,
    tau_t0: f64,
    col_map: &[(usize, f64)],
) {
    assert_eq!(
        expected.rows.len(),
        actual.rows.len(),
        "{label}: row count mismatch ({} vs {})",
        expected.rows.len(),
        actual.rows.len()
    );
    assert_eq!(
        expected.columns.len(),
        col_map.len(),
        "{label}: column map length mismatch"
    );

    let kappa = expected
        .stats
        .max_condition_estimate
        .max(actual.stats.max_condition_estimate)
        .max(1.0);
    let rel_tol = step_rel_tol(expected.stats.steps, kappa);

    for (c_exp, &(c_act, sign)) in col_map.iter().enumerate() {
        let col_name = &expected.columns[c_exp];
        let kind = column_kind(col_name);
        let peak = kind_peak(&[(expected, 1.0)], kind).max(kind_peak(&[(actual, 1.0)], kind));
        let is_current = kind == "I";

        for (row_idx, (r_exp, r_act)) in expected.rows.iter().zip(&actual.rows).enumerate() {
            let v_exp = sign * r_exp[c_exp];
            let v_act = r_act[c_act];
            assert!(
                v_exp.is_finite() && v_act.is_finite(),
                "{label}: non-finite at row {row_idx}, col `{col_name}`: exp={v_exp:?}, act={v_act:?}"
            );
            let floor = if is_current && (method == Method::Trapezoidal || row_idx == 0) {
                tau_t0
            } else {
                0.0
            };
            let bound = (rel_tol * peak).max(floor);
            let diff = (v_exp - v_act).abs();
            assert!(
                diff <= bound,
                "{label}: col `{col_name}` row {row_idx} (t={:e}, method={method:?}): \
                 expected={v_exp:e}, actual={v_act:e}, diff={diff:e} > bound={bound:e} \
                 (rel_tol={rel_tol:e}, peak={peak:e}, floor={floor:e}, kappa={kappa:e})",
                expected.t[row_idx],
            );
        }
    }
}
