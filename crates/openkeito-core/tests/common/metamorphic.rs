//! Metamorphic tests (#10): a change to a model or to the way it is solved
//! that must not change the physics, applied to a case and compared with
//! the run of the case as it is.
//!
//! A `Transform` says what is changed: the order of the components, the
//! names of the components or of the nodes (and buses), the linear solver,
//! the partitioning, the number of threads, the order in which the parts of
//! a step are solved. A `Contract` says how close the transformed run must
//! stay:
//!
//! - `Identical`: the same bits in every row, the same events at the same
//!   times and the same counts (`fingerprint`). This is what a renaming and
//!   the threads and the order of the parts of a divided run promise.
//! - `Rounding(k)`: what reordering the same equations can change. The
//!   rounding error of a solution is about kappa eps of its largest entries
//!   (kappa the condition estimate of the matrix, eps = 2.2e-16), and over N
//!   steps of a stable circuit the rounding of the steps adds up at most
//!   linearly; the bound is k (100 + N) kappa eps of the largest peak of
//!   the columns of the kind of each column (the bound of `solvers.rs`,
//!   with the scale of `largest_difference`). The events must be the same, at
//!   times within that much of a step. kappa is the largest condition
//!   estimate of the run: with diodes or thyristors (1 mohm against 1 Mohm,
//!   kappa 5e8 to 2e10) the bound is 6e-4 to 6e-3 of the peak, far above the
//!   1e-12 to 4e-8 found, and lets a regression of that size pass.
//! - `Tolerance(r)`: every column within r of its peak (with the same scale
//!   and events within r of a step), for a change that is allowed an error
//!   of the method, or a bound from recorded measurements (stated by the
//!   test).
//!
//! A case whose reference run fails (a circuit whose solution is not
//! unique, #2) must fail under every transform too, with one of the codes
//! the case accepts; `check` returns the codes so that the test can ask for
//! the one that diagnoses it.
//!
//! When a transformed run does not keep its contract, the report names the
//! case, the transform and the contract, and the first difference: the
//! column (under both names), the row and its time, the two values, or the
//! first event or count that differs.

use std::collections::HashMap;

use super::{try_run_sim, Run};
use openkeito_core::{SimError, Simulator};
use serde_json::Value;

/// A change that must not change the physics of a run.
#[derive(Debug, Clone, Copy)]
pub enum Transform {
    /// The components in the reverse order.
    ReverseComponents,
    /// The components in a fixed pseudo-random order (the seed).
    ShuffleComponents(u64),
    /// Every component renamed, the first one of the model to the name that
    /// sorts last.
    RenameComponents,
    /// Every node and bus except gnd renamed, the first one used to the name
    /// that sorts last.
    RenameNodes,
    /// `simulation.linear_solver`.
    LinearSolver(&'static str),
    /// `simulation.partitioning`.
    Partitioning(&'static str),
    /// Exactly this many threads (`Simulator::use_threads`).
    Threads(usize),
    /// The parts of a step solved in another order
    /// (`Simulator::with_part_order`: 1 the reverse, more a shuffle).
    PartOrder(u64),
    /// Any other change of the model, with its name for the report.
    Custom(&'static str, fn(&mut Value)),
}

impl Transform {
    /// The name of the transform in a report.
    pub fn describe(&self) -> String {
        match self {
            Transform::ReverseComponents => "components reversed".into(),
            Transform::ShuffleComponents(seed) => format!("components shuffled (seed {seed})"),
            Transform::RenameComponents => "components renamed".into(),
            Transform::RenameNodes => "nodes and buses renamed".into(),
            Transform::LinearSolver(s) => format!("linear_solver {s}"),
            Transform::Partitioning(p) => format!("partitioning {p}"),
            Transform::Threads(n) => format!("{n} threads"),
            Transform::PartOrder(o) => format!("parts in order {o}"),
            Transform::Custom(name, _) => (*name).into(),
        }
    }

    /// What the transform promises.
    pub fn contract(&self) -> Contract {
        match self {
            Transform::RenameComponents
            | Transform::RenameNodes
            | Transform::Threads(_)
            | Transform::PartOrder(_) => Contract::Identical,
            Transform::ReverseComponents
            | Transform::ShuffleComponents(_)
            | Transform::LinearSolver(_)
            | Transform::Partitioning(_)
            | Transform::Custom(..) => Contract::Rounding(1.0),
        }
    }
}

/// How close a transformed run must stay to the reference.
#[derive(Debug, Clone, Copy)]
pub enum Contract {
    /// The same bits, events and counts.
    Identical,
    /// Within k (100 + N) kappa eps of the peaks (`largest_difference`).
    Rounding(f64),
    /// Within this fraction of the peaks (`largest_difference`).
    Tolerance(f64),
}

/// A model and how it is solved.
#[derive(Debug, Clone)]
pub struct Case {
    pub name: String,
    pub model: Value,
    /// Exactly this many threads.
    pub threads: usize,
    /// The order of the parts of a step.
    pub part_order: u64,
    /// The steps with switching actions solved over the whole circuit.
    pub whole_switching: bool,
    /// The codes with which the reference run and every transformed run
    /// may fail; empty when they must complete.
    pub errors: Vec<&'static str>,
}

impl Case {
    /// A model run on one thread, its parts (if any) in the order of the
    /// model taking their own switching actions; the runs must complete.
    pub fn new(name: impl Into<String>, model: Value) -> Case {
        Case {
            name: name.into(),
            model,
            threads: 1,
            part_order: 0,
            whole_switching: false,
            errors: Vec::new(),
        }
    }

    /// Runs must fail, each with one of `codes`.
    pub fn failing_with(mut self, codes: &[&'static str]) -> Case {
        self.errors = codes.to_vec();
        self
    }

    pub fn with_whole_switching(mut self) -> Case {
        self.whole_switching = true;
        self
    }
}

/// The names a transform changed: old to new, components and nodes (with
/// the buses, whose phase nodes "bus.a" follow them).
#[derive(Debug, Clone, Default)]
pub struct Names {
    map: HashMap<String, String>,
}

impl Names {
    /// The new name of a node, bus, component or of a part of one
    /// ("bus.a", "line.0.a"); a name that was not changed as it is.
    pub fn forward(&self, name: &str) -> String {
        if let Some(n) = self.map.get(name) {
            return n.clone();
        }
        if let Some((head, tail)) = name.split_once('.') {
            if let Some(n) = self.map.get(head) {
                return format!("{n}.{tail}");
            }
        }
        name.to_string()
    }

    /// A column "X(name)" with the name changed.
    pub fn column(&self, column: &str) -> String {
        match (column.find('('), column.strip_suffix(')')) {
            (Some(open), Some(body)) => {
                format!("{}({})", &column[..open], self.forward(&body[open + 1..]))
            }
            _ => column.to_string(),
        }
    }

    fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
}

/// The run of a case as transformed: the model, how it is solved and the
/// names changed.
#[derive(Clone)]
struct Variant {
    model: Value,
    threads: usize,
    part_order: u64,
    whole_switching: bool,
    names: Names,
}

impl Variant {
    fn of(case: &Case) -> Variant {
        Variant {
            model: case.model.clone(),
            threads: case.threads,
            part_order: case.part_order,
            whole_switching: case.whole_switching,
            names: Names::default(),
        }
    }

    fn run(&self) -> Result<Run, SimError> {
        let loaded = openkeito_model::load_str(&self.model.to_string())
            .unwrap_or_else(|e| panic!("the model is valid: {e:#?}"));
        let mut sim = Simulator::from_model(&loaded.model)
            .unwrap_or_else(|d| panic!("the circuit builds: {d:#?}"))
            .with_whole_switching(self.whole_switching)
            .with_part_order(self.part_order);
        sim.use_threads(self.threads);
        try_run_sim(sim, loaded.model.simulation.time_step_s)
    }
}

/// `items` in a fixed pseudo-random order.
pub fn shuffled<T: Clone>(items: &[T], seed: u64) -> Vec<T> {
    let mut p = items.to_vec();
    // xorshift64; a zero state would stay zero.
    let mut state = seed ^ 0x2545_f491_4f6c_dd1d;
    for i in (1..p.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        p.swap(i, (state % (i as u64 + 1)) as usize);
    }
    p
}

/// Keys whose values are never names of components or nodes.
const NOT_NAMES: &[&str] = &[
    "type",
    "format",
    "version",
    "phases",
    "phase",
    "method",
    "signal",
    "action",
    "expression",
];

/// Replaces every string of `value` that `names` changes, except under
/// `NOT_NAMES` and in `simulation`.
fn rename_values(value: &mut Value, names: &Names) {
    match value {
        Value::String(s) => {
            let n = names.forward(s);
            if n != *s {
                *s = n;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|v| rename_values(v, names)),
        Value::Object(fields) => {
            for (key, v) in fields.iter_mut() {
                if !NOT_NAMES.contains(&key.as_str()) && key != "simulation" {
                    rename_values(v, names);
                }
            }
        }
        _ => {}
    }
}

fn topology_of(model: &Value) -> openkeito_model::Topology {
    let loaded = openkeito_model::load_str(&model.to_string())
        .unwrap_or_else(|e| panic!("the model is valid: {e:#?}"));
    openkeito_model::topology(&loaded.model, &loaded.warnings)
}

/// New names for `old` (in their order): the first gets the one that sorts
/// last, so that nothing that follows the order of the names can pass.
fn renaming(old: &[String], prefix: &str, taken: &[String]) -> HashMap<String, String> {
    let n = old.len();
    old.iter()
        .enumerate()
        .map(|(k, name)| {
            let new = format!("{prefix}{:04}", n - k);
            assert!(!taken.contains(&new), "{new} is taken");
            (name.clone(), new)
        })
        .collect()
}

/// Renames the components, or the nodes and buses, of `model`. The names of
/// control blocks and signals are kept, and a component or node that shares
/// its name with one of them keeps it too (a block named after the
/// component it measures would otherwise be renamed with it). Checks that
/// the renamed model has the same components, nodes and buses under the new
/// names.
fn rename(model: &Value, components: bool) -> (Value, Names) {
    let before = topology_of(model);
    let signals: Vec<String> = before
        .controls
        .iter()
        .map(|c| c.name.clone())
        .chain(before.signals.iter().map(|s| s.name.clone()))
        .collect();
    let keep = |name: &String| !signals.contains(name);
    let mut taken: Vec<String> = signals.clone();
    taken.extend(before.components.iter().map(|c| c.name.clone()));
    taken.extend(before.nodes.iter().map(|n| n.name.clone()));
    taken.extend(before.buses.iter().map(|b| b.name.clone()));
    let map = if components {
        let old: Vec<String> = before
            .components
            .iter()
            .map(|c| c.name.clone())
            .filter(keep)
            .collect();
        renaming(&old, "zqc", &taken)
    } else {
        let old: Vec<String> = before
            .nodes
            .iter()
            .filter(|n| !n.ground && n.bus.is_none())
            .map(|n| n.name.clone())
            .filter(keep)
            .collect();
        let buses: Vec<String> = before
            .buses
            .iter()
            .map(|b| b.name.clone())
            .filter(keep)
            .collect();
        let mut map = renaming(&old, "zqn", &taken);
        map.extend(renaming(&buses, "zqb", &taken));
        map
    };
    assert!(!map.is_empty(), "nothing to rename");
    let names = Names { map };
    let mut renamed = model.clone();
    rename_values(&mut renamed, &names);
    let after = topology_of(&renamed);
    let expect =
        |old: Vec<String>| -> Vec<String> { old.iter().map(|n| names.forward(n)).collect() };
    assert_eq!(
        after
            .components
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>(),
        expect(before.components.iter().map(|c| c.name.clone()).collect()),
        "the renaming left a component out"
    );
    assert_eq!(
        after
            .nodes
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>(),
        expect(before.nodes.iter().map(|c| c.name.clone()).collect()),
        "the renaming left a node out"
    );
    assert_eq!(
        after
            .buses
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>(),
        expect(before.buses.iter().map(|c| c.name.clone()).collect()),
        "the renaming left a bus out"
    );
    (renamed, names)
}

fn apply(transform: Transform, base: &Variant) -> Variant {
    let mut v = base.clone();
    let components = |m: &Value| -> Vec<Value> { m["components"].as_array().unwrap().clone() };
    match transform {
        Transform::ReverseComponents => {
            let mut c = components(&v.model);
            c.reverse();
            v.model["components"] = c.into();
        }
        Transform::ShuffleComponents(seed) => {
            let c = components(&v.model);
            v.model["components"] = shuffled(&c, seed).into();
        }
        Transform::RenameComponents | Transform::RenameNodes => {
            let (m, names) = rename(&v.model, matches!(transform, Transform::RenameComponents));
            v.model = m;
            v.names = names;
        }
        Transform::LinearSolver(s) => v.model["simulation"]["linear_solver"] = s.into(),
        Transform::Partitioning(p) => v.model["simulation"]["partitioning"] = p.into(),
        Transform::Threads(n) => v.threads = n,
        Transform::PartOrder(o) => v.part_order = o,
        Transform::Custom(_, f) => f(&mut v.model),
    }
    v
}

/// Everything of a run that a change of threads or of the order of the
/// parts must not change: the bits of every time and value, the events, the
/// counts, the condition estimate, the departure of the initialization and
/// the warnings.
pub fn fingerprint(r: &Run) -> (Vec<Vec<u64>>, String) {
    let bits =
        r.t.iter()
            .zip(&r.rows)
            .map(|(t, row)| {
                std::iter::once(t.to_bits())
                    .chain(row.iter().map(|v| v.to_bits()))
                    .collect()
            })
            .collect();
    (bits, counts(r, &Names::default()))
}

/// The events, counts and estimates of a run as text, the names of its
/// components as `names` changes them.
fn counts(r: &Run, names: &Names) -> String {
    let s = &r.stats;
    format!(
        "{:?} {} {} {} {} {} {} {} {} {} {} {} {} {} {:?} {:?} {:?}",
        s.events
            .iter()
            .map(|e| (
                e.time_s.to_bits(),
                names.forward(&e.component),
                e.action,
                e.interrupted_current_a.map(f64::to_bits)
            ))
            .collect::<Vec<_>>(),
        s.steps,
        s.rows,
        s.factorizations,
        s.solves,
        s.resolves,
        s.operating_point_iterations,
        s.max_operating_point_iterations,
        s.instants_within_steps,
        s.split_steps,
        s.max_resolves_per_step,
        s.cycle_fallbacks,
        s.instant_limit_steps,
        s.max_condition_estimate.to_bits(),
        s.initialization.as_ref().map(|i| (
            i.max_voltage_deviation_v.to_bits(),
            i.max_current_deviation_a.map(f64::to_bits)
        )),
        s.warnings.iter().map(|w| w.code).collect::<Vec<_>>(),
        (s.parts, s.largest_part_unknowns, s.links),
    )
}

/// The largest difference between the rows of two runs relative to the
/// peak of each column of `a`, with the column, the row and the two values
/// where it is largest. The rounding error of a solution is relative to its
/// largest entries, not to each one: a column that stays at the rounding
/// error of the others (the current to ground of a balanced fault) is
/// compared with the largest peak of the columns of its kind (the letter
/// before the parenthesis: V, I, U, S, ...), and with 1 where all are 0.
/// The price: a column much smaller than the largest of its kind (a
/// measurement current beside a fault current) is held only to the scale of
/// the larger one, so a relative error of its own can hide below it.
pub fn largest_difference(a: &Run, b: &Run) -> (f64, usize, usize, f64, f64) {
    assert_eq!(a.rows.len(), b.rows.len());
    let columns = a.rows.first().map_or(0, Vec::len);
    let peaks: Vec<f64> = (0..columns)
        .map(|c| a.rows.iter().fold(0.0_f64, |m, r| m.max(r[c].abs())))
        .collect();
    let kind = |c: usize| a.columns[c].split('(').next().unwrap_or("").to_string();
    let mut worst = (0.0, 0, 0, 0.0, 0.0);
    for c in 0..columns {
        let peak = (0..columns)
            .filter(|&o| kind(o) == kind(c))
            .map(|o| peaks[o])
            .fold(0.0_f64, f64::max);
        let scale = if peak > 0.0 { peak } else { 1.0 };
        for (k, (ra, rb)) in a.rows.iter().zip(&b.rows).enumerate() {
            let d = (ra[c] - rb[c]).abs() / scale;
            if d > worst.0 || d.is_nan() {
                worst = (d, c, k, ra[c], rb[c]);
                if d.is_nan() {
                    return worst;
                }
            }
        }
    }
    worst
}

/// What differs between the reference and a transformed run beyond the
/// contract, or None.
fn compare(reference: &Run, found: &Run, names: &Names, contract: Contract) -> Option<String> {
    let expected_columns: Vec<String> = reference.columns.iter().map(|c| names.column(c)).collect();
    if expected_columns != found.columns {
        return Some(format!(
            "the columns differ: expected {expected_columns:?}, found {:?}",
            found.columns
        ));
    }
    if reference.rows.len() != found.rows.len() {
        return Some(format!(
            "{} rows instead of {}",
            found.rows.len(),
            reference.rows.len()
        ));
    }
    let column = |c: usize| {
        if names.is_empty() {
            format!("`{}`", reference.columns[c])
        } else {
            format!("`{}` (`{}`)", reference.columns[c], found.columns[c])
        }
    };
    match contract {
        Contract::Identical => {
            for (k, (ra, rb)) in reference.rows.iter().zip(&found.rows).enumerate() {
                if reference.t[k].to_bits() != found.t[k].to_bits() {
                    return Some(format!(
                        "the time of row {k} differs: {:e} and {:e}",
                        reference.t[k], found.t[k]
                    ));
                }
                if let Some(c) = (0..ra.len()).find(|&c| ra[c].to_bits() != rb[c].to_bits()) {
                    return Some(format!(
                        "column {} differs first in row {k} (t = {:e}): {:e} and {:e}",
                        column(c),
                        reference.t[k],
                        ra[c],
                        rb[c]
                    ));
                }
            }
            let (a, b) = (counts(reference, names), counts(found, &Names::default()));
            if a != b {
                return Some(format!(
                    // spaced on purpose: the two counts are in a column.
                    "the events or counts differ:\n  reference   {a}\n  transformed {b}"
                ));
            }
            None
        }
        Contract::Rounding(_) | Contract::Tolerance(_) => {
            let bound = match contract {
                Contract::Rounding(k) => {
                    let kappa = reference
                        .stats
                        .max_condition_estimate
                        .max(found.stats.max_condition_estimate)
                        .max(1.0);
                    k * (100.0 + reference.stats.steps as f64) * kappa * f64::EPSILON
                }
                Contract::Tolerance(r) => r,
                Contract::Identical => unreachable!(),
            };
            let (d, c, k, a, b) = largest_difference(reference, found);
            if d.is_nan() || d > bound {
                return Some(format!(
                    "column {} differs by {d:.3e} of its peak (allowed {bound:.3e}), most in row \
                     {k} (t = {:e}): {a:e} and {b:e}",
                    column(c),
                    reference.t[k]
                ));
            }
            for (k, (ta, tb)) in reference.t.iter().zip(&found.t).enumerate() {
                if (ta - tb).abs() > bound * reference.h {
                    return Some(format!("the time of row {k} differs: {ta:e} and {tb:e}"));
                }
            }
            // The order of the events of one instant may follow the order
            // of the components: compare them sorted by component.
            let sorted = |r: &Run, names: &Names| {
                let mut e: Vec<(String, &'static str, f64)> = r
                    .stats
                    .events
                    .iter()
                    .map(|e| (names.forward(&e.component), e.action, e.time_s))
                    .collect();
                e.sort_by(|x, y| (&x.0, x.1).cmp(&(&y.0, y.1)).then(x.2.total_cmp(&y.2)));
                e
            };
            let (ea, eb) = (sorted(reference, names), sorted(found, &Names::default()));
            if ea.len() != eb.len() {
                return Some(format!("{} events instead of {}", eb.len(), ea.len()));
            }
            for (x, y) in ea.iter().zip(&eb) {
                if x.0 != y.0 || x.1 != y.1 || (x.2 - y.2).abs() > bound.max(1e-12) * reference.h {
                    return Some(format!("the event {x:?} became {y:?}"));
                }
            }
            None
        }
    }
}

/// What `check` found: the error codes of the runs (empty for a case whose
/// runs complete), the largest difference (`largest_difference`) of each
/// transform with a `Rounding` or `Tolerance` contract, and the largest of
/// them.
#[derive(Debug, Default)]
pub struct Outcome {
    pub codes: Vec<&'static str>,
    pub differences: Vec<(String, f64)>,
    pub largest_difference: f64,
}

/// Runs `case` as it is and under each transform with its contract, and
/// returns what all of them found, or a report of every transform that did
/// not keep its contract.
pub fn check(case: &Case, transforms: &[(Transform, Contract)]) -> Result<Outcome, String> {
    let base = Variant::of(case);
    let reference = base.run();
    let mut outcome = Outcome::default();
    let mut failures = Vec::new();
    let accepted = |e: &SimError, what: &str, failures: &mut Vec<String>| -> Option<&'static str> {
        let d = e.to_diagnostic();
        match case.errors.iter().find(|c| **c == d.code) {
            Some(c) => Some(*c),
            None => {
                failures.push(format!(
                    "{what}: the run fails with {} ({})",
                    d.code, d.message
                ));
                None
            }
        }
    };
    match &reference {
        Ok(_) if !case.errors.is_empty() => {
            return Err(format!(
                "{}: the run completes, but it must fail with one of {:?}",
                case.name, case.errors
            ))
        }
        Err(e) => match accepted(e, "as it is", &mut failures) {
            Some(code) => outcome.codes.push(code),
            None => return Err(format!("{}: {}", case.name, failures.join("\n"))),
        },
        Ok(_) => {}
    }
    for &(transform, contract) in transforms {
        let what = format!("{} ({contract:?})", transform.describe());
        let variant = apply(transform, &base);
        match (&reference, variant.run()) {
            (Ok(r), Ok(found)) => {
                if let Some(diff) = compare(r, &found, &variant.names, contract) {
                    failures.push(format!("{what}: {diff}"));
                } else if !matches!(contract, Contract::Identical) {
                    let d = largest_difference(r, &found).0;
                    outcome.differences.push((transform.describe(), d));
                    outcome.largest_difference = outcome.largest_difference.max(d);
                }
            }
            (Ok(_), Err(e)) => {
                let d = e.to_diagnostic();
                failures.push(format!(
                    "{what}: the run fails with {} ({})",
                    d.code, d.message
                ));
            }
            (Err(_), Ok(_)) => failures.push(format!(
                "{what}: the run completes, but it must fail with one of {:?}",
                case.errors
            )),
            (Err(_), Err(e)) => {
                if let Some(code) = accepted(&e, &what, &mut failures) {
                    outcome.codes.push(code);
                }
            }
        }
    }
    if failures.is_empty() {
        Ok(outcome)
    } else {
        Err(format!(
            "{}: {} of {} transforms broke their contract:\n- {}",
            case.name,
            failures.len(),
            transforms.len(),
            failures.join("\n- ")
        ))
    }
}

/// `check` with the contract of each transform, panicking with the report.
pub fn assert_metamorphic(case: &Case, transforms: &[Transform]) -> Outcome {
    let with: Vec<_> = transforms.iter().map(|t| (*t, t.contract())).collect();
    check(case, &with).unwrap_or_else(|report| panic!("{report}"))
}
