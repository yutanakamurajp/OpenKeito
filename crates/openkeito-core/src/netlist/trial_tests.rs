//! A part of a step that is solved and discarded leaves nothing in any
//! element (#316, and #33 and #315 before it).
//!
//! With switching instants within steps the solver solves a part, finds a
//! zero crossing in it, gives the elements back what `save` stored
//! (`restore`) and goes on from the crossing (`sim/split.rs`). Every element
//! lists by hand what it stores; what it leaves out goes unnoticed, and the
//! discarded part later acts as if it had been kept (a thyristor fired
//! without its gate, a warning about a voltage that never was).
//!
//! Every element of every component type (the catalog examples and the
//! `variants`) is built three times and driven with the same solutions, for
//! each method and kind of step. Two copies also solve a part that is then
//! discarded, as the solver does: `save`, the stages, of which the last is
//! solved but not advanced, and for one of them `restore`. All three then
//! go on alike, from a crossing within the part or at its start, and
//! everything the solver can read from an element is recorded. The copy
//! given back must record what the copy without the trial records, to the
//! bit: a value that `restore` does not give back is either read later (a
//! leak) or written before it is read (none to give back), so no list of
//! fields is needed. When no stage before the last commits and the element
//! keeps no history, the solver does not save, and the copy not given back
//! must record the same. Otherwise the copy not given back must record
//! something else for some kind of step, so that the check is not vacuous;
//! the types that cannot move are `STATELESS`, the operating points that
//! are guesses `GUESSES`.
//!
//! What it does not see: the order in which the solver calls the elements
//! (the interval it gives to `begin_part`, #33), the solution it keeps of a
//! trial (#315), and the ends of a line solved apart (`LinkEnds`).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use super::columns_tests::Unchecked;
use super::{build, Netlist, Term};
use crate::charge::{self, Charge, Written};
use crate::element::{Element, OperatingPoint, SignalResponse, Stage, Tolerance};
use crate::linalg::{Complex64, Keeping, Stamp};
use crate::sim::Stages;
use openkeito_model::{Method, Model};

const H: f64 = 1e-4;
/// Steps before the trial, and after the step of the trial.
const BEFORE: u64 = 8;
const AFTER: u64 = 8;

/// The types without a state that a stage changes: they do not override
/// `Element::advance` (checked against the source). What they take from
/// the signals or the time (`read_signals`, `pre_step`) the solver gives
/// them at grid points and instants, not between `save` and `restore`; an
/// operating point is a guess (`GUESSES`).
const STATELESS: &[(&str, &str)] = &[
    ("Resistor", "a resistance from its schedule (pre_step)"),
    ("ControlledResistor", "a resistance from its signal"),
    ("VoltageSource", "a waveform of the time"),
    ("CurrentSource", "a waveform of the time"),
    ("ControlledVoltageSource", "a value from its signal"),
    ("ControlledCurrentSource", "a value from its signal"),
    ("ConverterSource", "a value from its signals"),
    ("ConverterDcSource", "a value from its signals"),
    ("Vcvs", "a gain"),
    ("Vccs", "a gain"),
    ("Cccs", "a gain"),
    ("Ccvs", "a gain"),
    ("IdealTransformer", "a ratio from its schedule (pre_step)"),
    ("MatrixTransformer", "a ratio from its schedule (pre_step)"),
    (
        "NonlinearResistor",
        "a characteristic; its segment is a guess",
    ),
    ("Activation", "a characteristic; its line is a guess"),
    (
        "StackActivation",
        "Activation with coefficients from its signal",
    ),
    ("StackResistor", "a resistance from its signal"),
    ("StackSource", "a voltage from its signal"),
];

/// The types whose operating point (`Element::has_operating_point`) is a
/// guess that `restore` leaves as the trial left it, and what it is. These
/// are compared within `GUESS_TOLERANCE`. Restoring these values too makes
/// every record of the copies equal to the bit (tried by hand, see the
/// commit).
const GUESSES: &[(&str, &str)] = &[
    (
        "SynchronousMachine",
        "guess, pinned, last_change, found, tried, sensitivity, memory, order, reduced, eval: \
         the iteration of the dq currents of a stage",
    ),
    ("ControlledInductor", "SignalValue::stamped, guess, t"),
    ("ControlledCapacitor", "SignalValue::stamped, guess, t"),
    ("VoltageDependentLoad", "stamped, guess, seen, t"),
    ("NonlinearResistor", "search: the segment"),
    ("NonlinearInductor", "search: the segment"),
    ("GappedResistor", "search: the segment; v_seen"),
    ("Activation", "i0, slope, kept_slope: the line"),
    ("StackActivation", "Activation::i0, slope, kept_slope"),
];

/// The variants of catalog examples that build the element types the
/// examples do not (or not in every state), with what else they need.
fn variants(type_name: &str, example: &Value) -> Vec<Vec<Value>> {
    let with = |extra: Value| {
        let mut c = example.clone();
        for (k, v) in extra.as_object().unwrap() {
            c[k] = v.clone();
        }
        c
    };
    let mut out = Vec::new();
    // A resistance left to its default: what the element blocked and
    // carried is kept for W271.
    if example.get("on_resistance_ohm").is_some() {
        let mut c = example.clone();
        let fields = c.as_object_mut().unwrap();
        fields.remove("on_resistance_ohm");
        fields.remove("off_resistance_ohm");
        out.push(vec![c]);
    }
    match type_name {
        "thyristor" => out.push(vec![with(json!({"turn_off_time_s": 2e-4}))]),
        "nonlinear_resistor" => {
            out.push(vec![with(json!({"sparkover_voltage_v": 30.0}))]);
            // The corner of the example, 200 kV, is out of reach of the
            // voltages here, and in the segment before it the right-hand side
            // is 0. This one is passed.
            let low = json!({"type": "table", "current_a": [1.0, 1000.0],
                "voltage_v": [20.0, 25.0], "symmetric": true});
            out.push(vec![with(json!({"characteristic": low.clone()}))]);
            out.push(vec![with(
                json!({"characteristic": low, "sparkover_voltage_v": 30.0}),
            )]);
        }
        // Contacts that open (and close) within the steps after the trial,
        // at a current (and voltage) zero: what they keep of the currents
        // and voltages before is read then.
        "switch" => {
            out.push(vec![with(json!({"initially_closed": true,
                "open_time_s": BEFORE as f64 * H, "close_time_s": 1.0}))]);
            out.push(vec![with(
                json!({"initially_closed": false, "close_at_voltage_zero": true,
                "close_time_s": BEFORE as f64 * H, "open_time_s": 1.0}),
            )]);
        }
        "three_phase_switch" => out.push(vec![with(json!({"open_time_s": BEFORE as f64 * H,
            "close_time_s": (BEFORE + 5) as f64 * H}))]),
        "fault" => out.push(vec![with(json!({"start_time_s": 0.0,
            "clear_time_s": BEFORE as f64 * H}))]),
        "inductor" | "coupled_rl" => out.push(vec![with(json!({"artificial_line": true}))]),
        "electrolyzer_stack" => out.push(vec![with(json!({"temperature_signal": "temp",
            "minimum_temperature_c": 20.0, "maximum_temperature_c": 90.0}))]),
        // The dc side is solved in the steady state with a dc source on it.
        "grid_following_converter" | "grid_forming_converter" => out.push(vec![
            with(json!({"dc_nodes": ["dc", "gnd"]})),
            json!({"type": "voltage_source", "name": "EDC", "nodes": ["dc", "gnd"],
                   "waveform": {"type": "dc", "value": 12e3}}),
        ]),
        "synchronous_machine" => out.push(vec![with(json!({
            // Low, so that W282 reports the largest air-gap flux.
            "saturation": {"open_circuit_curve": [[0.02, 0.02], [0.03, 0.025], [0.05, 0.03]],
                           "q_axis": "same"},
            "shaft": {"masses": [{"inertia_h_s": 1.5, "torque_share": 1.0}, {}],
                      "stiffness_pu_per_electrical_rad": [50.0]},
        }))]),
        // A rotor that turns backwards just after the trial (W331).
        "induction_machine" => out.push(vec![with(json!({"initial_slip": 1.0017}))]),
        _ => {}
    }
    out
}

/// A model of `components`, with a constant block for every signal they
/// read.
fn model_of(components: &[Value]) -> Model {
    let mut signals: Vec<String> = Vec::new();
    for (key, value) in components.iter().flat_map(|c| c.as_object().unwrap()) {
        if key == "signal" || key == "gate" || key == "command" || key.ends_with("_signal") {
            signals.extend(value.as_str().map(str::to_owned));
        }
        if key == "signals" || key.ends_with("gates") {
            for s in value.as_array().into_iter().flatten() {
                signals.extend(s.as_str().map(str::to_owned));
            }
        }
    }
    signals.sort();
    signals.dedup();
    let controls: Vec<Value> = signals
        .iter()
        .map(|s| json!({"type": "constant", "name": s, "value": 0.0}))
        .collect();
    serde_json::from_value(json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": H, "end_time_s": 1.0, "initialization": "steady_state"},
        "components": components,
        "controls": controls,
    }))
    .expect("the model parses")
}

/// The name of a type without its path and parameters.
fn short(type_name: &str) -> &str {
    let name = type_name.split('<').next().unwrap();
    name.rsplit("::").next().unwrap()
}

/// The types that implement `Element` in `src/element`, and whether their
/// implementation has `advance`.
fn element_types() -> BTreeMap<String, bool> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/element");
    let mut types = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        let mut current: Option<String> = None;
        for line in text.lines() {
            if line.starts_with("impl") {
                // `impl Element for`, `impl crate::element::Element for`.
                let found = line
                    .split_once("Element for ")
                    .filter(|(head, _)| head.ends_with(' ') || head.ends_with(':'));
                current = found.map(|(_, rest)| {
                    let end = rest.find(|c: char| !c.is_alphanumeric() && c != '_');
                    rest[..end.unwrap_or(rest.len())].to_string()
                });
                if let Some(t) = &current {
                    types.insert(t.clone(), false);
                }
            } else if line == "}" {
                current = None;
            } else if line.trim_start().starts_with("fn advance(") {
                if let Some(t) = &current {
                    types.insert(t.clone(), true);
                }
            }
        }
    }
    types
}

/// Pseudo-random solutions, the same for every copy.
struct Rng(u64);

impl Rng {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
    /// Either sign, magnitude from 0.1 to 1e4.
    fn value(&mut self) -> f64 {
        let sign = if self.uniform() < 0.5 { -1.0 } else { 1.0 };
        sign * 10f64.powf(5.0 * self.uniform() - 1.0)
    }
    fn values(&mut self, n: usize) -> Vec<f64> {
        (0..n).map(|_| self.value()).collect()
    }
}

/// What the solver read from an element, in order: where, and the value.
#[derive(Default)]
struct Log {
    on: bool,
    entries: Vec<(String, String)>,
}

impl Log {
    fn note(&mut self, what: impl FnOnce() -> String, value: impl std::fmt::Debug) {
        if self.on {
            self.entries.push((what(), format!("{value:?}")));
        }
    }
}

/// Records what an element stamps.
struct Entries(Vec<(usize, usize, f64)>);

impl Stamp for Entries {
    fn add(&mut self, row: usize, col: usize, value: f64) {
        self.0.push((row, col, value));
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Trial {
    None,
    Restored,
    Kept,
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Regular,
    AfterEvent,
    HalfSteps,
}

impl Kind {
    fn of(self, stages: &Stages) -> &[Stage] {
        match self {
            Kind::Regular => &stages.regular,
            Kind::AfterEvent => &stages.after_event,
            Kind::HalfSteps => &stages.half_steps,
        }
    }
}

/// The stages of a part that covers `fraction` of the step.
fn part(stages: &[Stage], fraction: f64) -> Vec<Stage> {
    stages
        .iter()
        .map(|s| Stage {
            alpha: s.alpha / fraction,
            ..*s
        })
        .collect()
}

/// What is the same for the three copies of an element.
struct Scene<'a> {
    stages: &'a Stages,
    kind: Kind,
    /// The size of the solutions, and how much larger those of the trial are.
    scale: f64,
    overshoot: f64,
    /// The crossing lies at the start of the part.
    at_start: bool,
    unknowns: usize,
    signals: usize,
    /// The numbers of the currents the outputs read.
    currents: Vec<usize>,
    tol: Tolerance,
}

impl Scene<'_> {
    fn solution(&self, rng: &mut Rng) -> Vec<f64> {
        rng.values(self.unknowns)
            .iter()
            .map(|v| self.scale * v)
            .collect()
    }

    /// One stage at time `t` with the solution `x`: the operating point,
    /// then what the solver reads.
    fn solve(&self, e: &mut dyn Element, t: f64, stage: &Stage, x: &[f64], log: &mut Log) {
        if e.has_operating_point() {
            // A guess, not a state: only where it settles is read.
            let mut settled = false;
            for _ in 0..50 {
                if e.update_operating_point(t, stage, x) == OperatingPoint::Consistent {
                    settled = true;
                    break;
                }
            }
            log.note(|| format!("t {t:e}: operating point settled"), settled);
        }
        self.look(e, t, stage, x, log);
    }

    /// What the solver reads of a stage.
    fn look(&self, e: &dyn Element, t: f64, stage: &Stage, x: &[f64], log: &mut Log) {
        let mut b = vec![0.0; self.unknowns];
        e.rhs(t, stage, &mut b);
        // `rhs_keeping` adds the same, to the last bit.
        let (mut kept, mut roundings) = (vec![0.0; b.len()], vec![0.0; b.len()]);
        e.rhs_keeping(t, stage, &mut Keeping::new(&mut kept, &mut roundings));
        let bits = |v: &[f64]| v.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&b), bits(&kept), "rhs_keeping of {}", e.name());
        log.note(|| format!("t {t:e}: rhs"), &b);
        let mut m = Entries(Vec::new());
        e.stamp(stage.alpha, &mut m);
        log.note(|| format!("t {t:e}: stamp"), &m.0);
        for &k in &self.currents {
            log.note(
                || format!("t {t:e}: current {k}"),
                e.current(k, t, stage, x),
            );
        }
        log.note(
            || format!("t {t:e}: conduction current"),
            e.conduction_current(x),
        );
    }

    /// The stages of a part from `t0` to `t1`, all advanced.
    fn run(
        &self,
        e: &mut dyn Element,
        stages: &[Stage],
        t0: f64,
        t1: f64,
        rng: &mut Rng,
        log: &mut Log,
    ) -> Vec<f64> {
        let mut x = Vec::new();
        for (k, stage) in stages.iter().enumerate() {
            let t = if k + 1 == stages.len() {
                t1
            } else {
                t0 + stage.time_fraction * (t1 - t0)
            };
            x = self.solution(rng);
            self.solve(e, t, stage, &x, log);
            e.advance(stage, &x);
        }
        x
    }

    /// What the solver reads at the end of a part, and the change of a
    /// contradicted state.
    fn check(&self, e: &mut dyn Element, t: f64, x: &[f64], grid: bool, log: &mut Log) {
        e.note_rounding_hold(t, x, &self.tol);
        self.observe(e, t, x, grid, log);
        if e.inconsistent(x, &self.tol) {
            e.flip();
        }
    }

    /// What the solver reads of the state at the end of a part; the
    /// derivatives only at a grid point (W225).
    fn observe(&self, e: &dyn Element, t: f64, x: &[f64], grid: bool, log: &mut Log) {
        let mut g = vec![[0.0; 2]; e.event_count()];
        if !g.is_empty() {
            e.event_functions(x, &self.tol, &mut g);
        }
        log.note(|| format!("t {t:e}: event functions"), &g);
        let inconsistent = e.inconsistent(x, &self.tol);
        log.note(|| format!("t {t:e}: inconsistent"), inconsistent);
        log.note(
            || format!("t {t:e}: state"),
            (
                e.conducting(),
                e.direction(),
                e.last_current(),
                e.waiting_to_open(),
                e.watching_events(),
            ),
        );
        if grid {
            let mut d = vec![0.0; e.derivative_count()];
            e.derivatives(&mut d);
            log.note(|| format!("t {t:e}: derivatives"), &d);
        }
        let signals: Vec<f64> = (0..e.signal_names().len()).map(|k| e.signal(k)).collect();
        log.note(|| format!("t {t:e}: signals"), &signals);
        log.note(
            || format!("t {t:e}: records"),
            (
                e.default_stress(),
                e.limited_signal(),
                e.negative_power_points(),
                e.frequency_limited_points(),
                e.rounding_hold(),
                e.operating_point_departure(),
            ),
        );
        log.note(|| format!("t {t:e}: run warning"), e.run_warning());
    }

    /// The actions at a grid point or an instant `t`: those of the
    /// schedules, and at a grid point those of the signals. True when the
    /// element acted.
    fn act(&self, e: &mut dyn Element, t: f64, signals: Option<&[f64]>, log: &mut Log) -> bool {
        if e.needs_time() {
            e.set_time(t);
        }
        let mut actions = Vec::new();
        let mut acted = e.pre_step_changed(t, 1e-9 * H, &mut actions);
        log.note(|| format!("t {t:e}: pre_step"), (acted, &actions));
        if let Some(signals) = signals.filter(|_| e.reads_signals()) {
            let response = e.read_signals(signals);
            log.note(|| format!("t {t:e}: read_signals"), response);
            acted |= response != SignalResponse::Unchanged;
        }
        acted
    }

    /// One whole step from grid point `step`.
    fn step(&self, e: &mut dyn Element, step: u64, rng: &mut Rng, log: &mut Log) {
        let (t0, t1) = (step as f64 * H, (step + 1) as f64 * H);
        let signals = rng.values(self.signals);
        let acted = self.act(e, t0, Some(&signals), log);
        if acted {
            e.after_action();
        }
        let stages = if acted {
            &self.stages.after_event
        } else {
            &self.stages.regular
        };
        let x = self.run(e, stages, t0, t1, rng, log);
        self.check(e, t1, &x, true, log);
    }

    /// Drives a copy of an element through the steps before, the step with
    /// the trial and the steps after. Returns what was read right after the
    /// trial, and from there on.
    fn drive(&self, e: &mut dyn Element, trial: Trial, seed: u64) -> (Log, Log) {
        let mut rng = Rng(seed);
        let mut log = Log::default();
        e.prepare(self.stages).expect("the element is prepared");
        let x: Vec<Complex64> = (0..self.unknowns)
            .map(|_| Complex64::new(rng.value(), rng.value()))
            .collect();
        e.init_from_phasor(2.0 * std::f64::consts::PI * 50.0, &x);
        for step in 0..BEFORE {
            self.step(e, step, &mut rng, &mut log);
        }
        let (t0, t1) = (BEFORE as f64 * H, (BEFORE + 1) as f64 * H);
        // The grid point of the step of the trial. The stages after an
        // action follow an action of some element.
        let signals = rng.values(self.signals);
        let acted = self.act(e, t0, Some(&signals), &mut log);
        if acted || !matches!(self.kind, Kind::Regular) {
            e.after_action();
        }
        // The trial: a part to 0.6 of the step, solved up to its last stage
        // and discarded there (`Simulator::attempt_located`). Its solutions
        // are larger than the others, as a trial that overshoots: what it
        // leaves in a largest value then shows.
        let tried = part(self.kind.of(self.stages), 0.6);
        let te = t0 + 0.6 * H;
        e.begin_part(t0, te, false);
        e.prepare_alpha(tried[0].alpha).expect("a part is prepared");
        let solutions: Vec<Vec<f64>> = tried
            .iter()
            .map(|_| {
                self.solution(&mut rng)
                    .iter()
                    .map(|v| self.overshoot * v)
                    .collect()
            })
            .collect();
        if trial != Trial::None {
            e.save();
            let mut off = Log::default();
            for (k, (stage, x)) in tried.iter().zip(&solutions).enumerate() {
                let last = k + 1 == tried.len();
                let t = if last {
                    te
                } else {
                    t0 + stage.time_fraction * (te - t0)
                };
                self.solve(e, t, stage, x, &mut off);
                if !last {
                    e.advance(stage, x);
                }
            }
            if trial == Trial::Restored {
                e.restore();
            }
        }
        // The crossing: at the start of the part (nothing is solved before
        // the instant), or at 0.3 of the step, up to which the part is
        // solved again and kept.
        let ts = if self.at_start { t0 } else { t0 + 0.3 * H };
        let first = part(self.kind.of(self.stages), 0.3);
        let probe = Stage {
            alpha: self.stages.probe.alpha / ((t1 - ts) / H),
            ..self.stages.probe
        };
        let (from, to, look) = if self.at_start {
            (ts, t1, probe)
        } else {
            (t0, ts, first[0])
        };
        e.begin_part(from, to, to == t1);
        e.prepare_alpha(look.alpha).expect("a part is prepared");
        // What the trial left, read before anything else is solved.
        let mut left = Log {
            on: true,
            ..Log::default()
        };
        let x = self.solution(&mut rng);
        self.look(e, ts, &look, &x, &mut left);
        self.observe(e, ts, &x, true, &mut left);
        log.on = true;
        if !self.at_start {
            let x = self.run(e, &first, t0, ts, &mut rng, &mut log);
            self.check(e, ts, &x, false, &mut log);
        }
        // The actions at the instant, the trial solution that settles the
        // diode states (not advanced), and the rest of the step
        // (`split::act`).
        self.act(e, ts, None, &mut log);
        e.after_action();
        e.begin_part(ts, t1, true);
        e.prepare_alpha(probe.alpha).expect("a part is prepared");
        let x = self.solution(&mut rng);
        self.solve(e, ts + 1.0 / probe.alpha, &probe, &x, &mut log);
        self.check(e, ts, &x, false, &mut log);
        let rest = part(&self.stages.after_event, (t1 - ts) / H);
        e.begin_part(ts, t1, true);
        e.prepare_alpha(rest[0].alpha).expect("a part is prepared");
        let x = self.run(e, &rest, ts, t1, &mut rng, &mut log);
        self.check(e, t1, &x, true, &mut log);
        for step in BEFORE + 1..BEFORE + 1 + AFTER {
            self.step(e, step, &mut rng, &mut log);
        }
        (left, log)
    }
}

/// How far apart the copies of an element whose operating point follows
/// from the solution (`Element::has_operating_point`) may record the same
/// value, relative to it. Their operating point is a guess for the next
/// solution, not a state (`Element::update_operating_point`): `restore` does
/// not give it back, and what it leaves is within the tolerance to which it
/// is iterated. What they stamp follows the guess and is not compared.
const GUESS_TOLERANCE: f64 = 1e-6;

/// The largest difference of the numbers of two records that differ only
/// in their numbers, relative to the largest number of the records.
fn distance(x: &str, y: &str) -> Option<f64> {
    let words = |s| -> Vec<&str> { str::split(s, ['[', ']', '(', ')', ',', ' ']).collect() };
    let (a, b) = (words(x), words(y));
    if a.len() != b.len() {
        return None;
    }
    let (mut largest, mut worst) = (0.0_f64, 0.0_f64);
    for (p, q) in a.iter().zip(&b) {
        match (p.parse::<f64>(), q.parse::<f64>()) {
            (Ok(u), Ok(v)) => {
                largest = largest.max(u.abs()).max(v.abs());
                worst = worst.max((u - v).abs());
            }
            _ if p == q => {}
            _ => return None,
        }
    }
    Some(worst / largest)
}

/// The first entry at which two logs differ, and the largest difference
/// allowed by `GUESS_TOLERANCE` when `guess`.
fn difference(a: &Log, b: &Log, guess: bool) -> (Option<String>, f64) {
    let mut worst = 0.0_f64;
    for (x, y) in a.entries.iter().zip(&b.entries) {
        if x.0 != y.0 {
            return (Some(format!("{} against {}", x.0, y.0)), worst);
        }
        if x.1 == y.1 || (guess && (x.0.ends_with(": rhs") || x.0.ends_with(": stamp"))) {
            continue;
        }
        match distance(&x.1, &y.1) {
            Some(d) if guess && d <= GUESS_TOLERANCE => worst = worst.max(d),
            _ => return (Some(format!("{}: {} against {}", x.0, x.1, y.1)), worst),
        }
    }
    let lengths = (a.entries.len() != b.entries.len())
        .then(|| format!("{} entries against {}", a.entries.len(), b.entries.len()));
    (lengths, worst)
}

fn netlist(m: &Model) -> Netlist {
    build(&Unchecked::of(m))
}

#[test]
fn a_discarded_part_leaves_nothing_in_any_element() {
    let mut models = Vec::new();
    for info in openkeito_model::component_catalog() {
        if info.category != "circuit" {
            continue;
        }
        // A machine of 400 V whose rotor the solutions of other components
        // would turn backwards before the trial (W331).
        let scale = if info.type_name == "induction_machine" {
            0.01
        } else {
            1.0
        };
        models.push((
            info.type_name.to_string(),
            model_of(std::slice::from_ref(&info.example)),
            scale,
            10.0,
        ));
        for (n, v) in variants(info.type_name, &info.example).iter().enumerate() {
            models.push((
                format!("{} variant {n}", info.type_name),
                model_of(v),
                scale,
                10.0,
            ));
            // A trial so large that a current after it counts as negligible
            // against the peak it leaves (`Breaker::i_peak`).
            if info.type_name == "switch" && n == 0 {
                models.push((
                    format!("switch variant {n}, 1e10"),
                    model_of(v),
                    scale,
                    1e10,
                ));
            }
        }
    }
    let mut reached = BTreeSet::new();
    let mut moved = BTreeSet::new();
    let mut leaks = Vec::new();
    let mut guessed = BTreeMap::new();
    let mut scenes = 0;
    for (origin, m, scale, overshoot) in &models {
        for method in [Method::Trapezoidal, Method::TwoStageDirk] {
            let stages = Stages::new(method, H);
            for (kind, at_start) in [Kind::Regular, Kind::AfterEvent, Kind::HalfSteps]
                .into_iter()
                .flat_map(|k| [(k, false), (k, true)])
            {
                let mut copies = [netlist(m), netlist(m), netlist(m)];
                let unknowns = copies[0].labels.len();
                let signals = copies[0].signal_index.len();
                for i in 0..copies[0].elements.len() {
                    let mut currents: Vec<usize> = copies[0]
                        .currents
                        .values()
                        .flatten()
                        .flat_map(|q| &q.terms)
                        .filter_map(|t| match *t {
                            Term::Current(e, k, _) if e == i => Some(k),
                            _ => None,
                        })
                        .collect();
                    currents.sort_unstable();
                    currents.dedup();
                    let scene = Scene {
                        stages: &stages,
                        kind,
                        scale: *scale,
                        overshoot: *overshoot,
                        at_start,
                        unknowns,
                        signals,
                        currents,
                        tol: Tolerance {
                            voltage: 1e-3,
                            current: 1e-6,
                            rounding: 0.0,
                        },
                    };
                    let seed = 0x9e37_79b9_7f4a_7c15 ^ (i as u64 + 1);
                    let [a, b, c] = &mut copies;
                    let label = short(a.elements[i].type_label()).to_string();
                    let name = a.elements[i].name().to_string();
                    let (left, none) = scene.drive(&mut *a.elements[i], Trial::None, seed);
                    let (_, restored) = scene.drive(&mut *b.elements[i], Trial::Restored, seed);
                    let (left_kept, kept) = scene.drive(&mut *c.elements[i], Trial::Kept, seed);
                    // What the solver does: it saves before a part in which
                    // a stage before the last commits, or before every part
                    // when an element keeps a history.
                    let tried = kind.of(&stages);
                    let saved = tried[..tried.len() - 1].iter().any(|s| s.commit)
                        || a.elements[i].decoupled_ends().is_some();
                    let guess = GUESSES.iter().any(|g| g.0 == label);
                    assert!(
                        !guess || a.elements[i].has_operating_point(),
                        "{label} has no operating point"
                    );
                    // A model with a line saves every element
                    // (`stage_history`): the copy given back is compared
                    // in every scene.
                    for (after, how) in [(&restored, "restored"), (&kept, "not saved")] {
                        if saved && how == "not saved" {
                            continue;
                        }
                        let (found, worst) = difference(after, &none, guess);
                        if guess {
                            let w = guessed.entry(label.clone()).or_insert(0.0_f64);
                            *w = w.max(worst);
                        }
                        if let Some(d) = found {
                            leaks.push(format!(
                                "{origin}, {method:?}, {kind:?}{}: {label} \"{name}\" ({how}): {d}",
                                if at_start { " at its start" } else { "" },
                            ));
                        }
                    }
                    if saved
                        && (difference(&left_kept, &left, false).0.is_some()
                            || difference(&kept, &none, false).0.is_some())
                    {
                        moved.insert(label.clone());
                    }
                    reached.insert(label);
                    scenes += 1;
                }
            }
        }
    }
    // What the guesses left (shown with --nocapture).
    for (label, worst) in &guessed {
        println!("{label}: guess left a relative difference of {worst:.1e}");
    }
    let types = element_types();
    let missing: Vec<&String> = types.keys().filter(|t| !reached.contains(*t)).collect();
    assert!(
        missing.is_empty(),
        "element types no model builds: {missing:?}; add a variant that builds them"
    );
    // The types without `advance` are those of STATELESS; every other type
    // has a state that some trial moved.
    let without: BTreeSet<&str> = types
        .iter()
        .filter(|t| !*t.1)
        .map(|t| t.0.as_str())
        .collect();
    let listed: BTreeSet<&str> = STATELESS.iter().map(|s| s.0).collect();
    assert_eq!(
        without, listed,
        "STATELESS must list the types without advance, with the reason"
    );
    let unmoved: Vec<&String> = types
        .iter()
        .filter(|t| *t.1 && !moved.contains(t.0))
        .map(|t| t.0)
        .collect();
    assert!(
        leaks.is_empty() && unmoved.is_empty(),
        "{} leaks in {scenes} scenes:\n{}\nno trial moved the state of {unmoved:?}: add a \
         variant in which a trial moves it",
        leaks.len(),
        leaks.join("\n")
    );
}

/// The sum of the node equations of a set in the solution `x`, less its right-hand
/// side: from the rows as the element `e` writes them for `stage` at `t`, and from
/// the one row that `crate::charge` puts in their place. With both the size of what
/// was added up, and whether the element writes a current out of the set that its
/// entries do not show.
fn balances(
    (e, t, stage): (&dyn Element, f64, &Stage),
    members: &[usize],
    is_voltage: &[bool],
    x: &mut [f64],
) -> ([f64; 2], f64, bool) {
    let n = is_voltage.len();
    let mut m = Entries(Vec::new());
    e.stamp(stage.alpha, &mut m);
    let (mut b, mut roundings) = (vec![0.0; n], vec![0.0; n]);
    e.rhs_keeping(t, stage, &mut Keeping::new(&mut b, &mut roundings));
    let mut written = Written {
        groups: vec![m.0.len()],
        conductive: m.0.len(),
        entries: m.0.clone(),
    };
    let mut charges = [Charge {
        row: members[0],
        members: members.to_vec(),
        fixed: Vec::new(),
    }];
    charge::replace(&mut written, &mut charges, is_voltage);
    // A current that its own equation fixes has the value that this one gives.
    for &(k, _) in &charges[0].fixed {
        let own = m.0.iter().filter(|c| c.0 == k && c.1 == k);
        x[k] = b[k] / own.map(|c| c.2).sum::<f64>();
    }
    let of = |entries: &[(usize, usize, f64)], rows: &[usize]| -> (f64, f64) {
        let terms = entries.iter().filter(|c| rows.contains(&c.0));
        terms.fold((0.0, 0.0), |(sum, size), c| {
            (sum + c.2 * x[c.1], size + (c.2 * x[c.1]).abs())
        })
    };
    let (left, size) = of(&m.0, members);
    let (given, given_size) = members.iter().fold((0.0, 0.0), |(sum, size), &r| {
        (sum + b[r] + roundings[r], size + b[r].abs())
    });
    let hidden = left == 0.0 && given.abs() > 1e-9 * given_size;
    charge::put(&charges, &mut b, &mut roundings);
    let of_set = of(&written.entries, &members[..1]).0 - b[members[0]] - roundings[members[0]];
    ([left - given, of_set], size + given_size, hidden)
}

#[test]
fn nothing_that_an_element_writes_is_missing_in_the_sum_over_a_set() {
    // Every element type in the states that its steps bring, with its nodes within
    // and without the set in every way: a floating part lost the current of a
    // characteristic where it is constant, whose entries are 0. Which elements a
    // sum asks must not follow from their entries.
    let mut models = Vec::new();
    for info in openkeito_model::component_catalog() {
        if info.category == "circuit" {
            models.push(model_of(std::slice::from_ref(&info.example)));
            let variants = variants(info.type_name, &info.example);
            models.extend(variants.iter().map(|v| model_of(v)));
        }
        // Segments with a slope of 0, that of an inductance refused by the validation.
        if info.type_name == "nonlinear_inductor" {
            let mut c = info.example.clone();
            c["current_a"] = json!([2.0, 2.0]);
            c["flux_linkage_wb"] = json!([1e-6, 1e9]);
            models.push(model_of(&[c]));
        }
        if info.type_name == "nonlinear_resistor" {
            for gap in [None, Some(30.0)] {
                let mut c = info.example.clone();
                c["characteristic"] = json!({"type": "table", "voltage_v": [1.0, 1e9],
                    "current_a": [2.0, 2.0], "symmetric": true});
                if let Some(v) = gap {
                    c["sparkover_voltage_v"] = json!(v);
                }
                models.push(model_of(&[c]));
            }
        }
    }
    let (mut asked, mut hidden, mut wrong) = (BTreeSet::new(), BTreeSet::new(), Vec::new());
    for m in &models {
        for (method, scale) in [Method::Trapezoidal, Method::TwoStageDirk]
            .into_iter()
            .flat_map(|m| [0.01, 1.0].map(|s| (m, s)))
        {
            let stages = Stages::new(method, H);
            let mut net = netlist(m);
            let is_voltage: Vec<bool> = net.labels.iter().map(|l| l.starts_with("V(")).collect();
            let signals = net.signal_index.len();
            for (i, e) in net.elements.iter_mut().enumerate() {
                let label = short(e.type_label()).to_string();
                let scene = Scene {
                    stages: &stages,
                    kind: Kind::Regular,
                    scale,
                    overshoot: 1.0,
                    at_start: false,
                    unknowns: is_voltage.len(),
                    signals,
                    currents: Vec::new(),
                    tol: Tolerance {
                        voltage: 1e-3,
                        current: 1e-6,
                        rounding: 0.0,
                    },
                };
                let (mut rng, mut log) = (Rng(310 + i as u64), Log::default());
                e.prepare(&stages).expect("the element is prepared");
                let x: Vec<Complex64> = (0..is_voltage.len())
                    .map(|_| Complex64::new(rng.value(), rng.value()))
                    .collect();
                e.init_from_phasor(2.0 * std::f64::consts::PI * 50.0, &x);
                for step in 0..2 * BEFORE {
                    scene.step(&mut **e, step, &mut rng, &mut log);
                    let (stage, t) = (&stages.regular[0], (step + 1) as f64 * H);
                    // The nodes of the element: where it writes anything.
                    let (mut m, mut b) = (Entries(Vec::new()), vec![0.0; is_voltage.len()]);
                    e.stamp(stage.alpha, &mut m);
                    e.rhs(t, stage, &mut b);
                    let mut nodes: Vec<usize> = m.0.iter().map(|c| c.0).collect();
                    nodes.extend((0..b.len()).filter(|&k| b[k] != 0.0));
                    nodes.retain(|&k| is_voltage[k]);
                    nodes.sort_unstable();
                    nodes.dedup();
                    // All sets of a few nodes, some of many.
                    let sets = 1_u64 << nodes.len().min(16);
                    for k in 1..sets.min(64) {
                        let bits = if sets > 64 {
                            rng.0.rotate_left(k as u32)
                        } else {
                            k
                        };
                        let within = |j: usize| bits >> j & 1 == 1;
                        let members: Vec<usize> = (0..nodes.len())
                            .filter(|&j| within(j))
                            .map(|j| nodes[j])
                            .collect();
                        if members.is_empty() {
                            continue;
                        }
                        let mut x = scene.solution(&mut rng);
                        let (found, size, unseen) =
                            balances((&**e, t, stage), &members, &is_voltage, &mut x);
                        asked.insert(label.clone());
                        if unseen {
                            hidden.insert(label.clone());
                        }
                        if (found[0] - found[1]).abs() > 1e-12 * size {
                            wrong.push(format!("{label}, {method:?}, {members:?}: {found:?}"));
                        }
                    }
                }
            }
        }
    }
    let first = wrong.iter().take(20).cloned().collect::<Vec<_>>();
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), first.join("\n"));
    let all: BTreeSet<String> = element_types().into_keys().collect();
    assert_eq!(asked, all);
    println!("a current without an entry: {hidden:?}");
    // Those that write a current where their entries are 0 or none.
    let expected = [
        "ControlledCurrentSource",
        "CurrentSource",
        "GappedResistor",
        "NonlinearInductor",
        "NonlinearResistor",
    ];
    for t in expected {
        assert!(hidden.contains(t), "{t} never did: {hidden:?}");
    }
}

/// The types with `Element::advance` but without `keep_share`, and why the
/// default (which changes nothing) is right for them.
const NO_SHARE: &[(&str, &str)] = &[
    ("BergeronLine", "waves, kept at the times of the solutions"),
    ("Fault", "what the contacts carried last"),
    ("GappedResistor", "the last voltages and current"),
    ("Switch", "what the contact carried last"),
    ("TwoState", "the last current, records"),
];

/// The types that implement `method` of `Element` in `src/element`.
fn implementing(method: &str) -> BTreeSet<String> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/element");
    let mut found = BTreeSet::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        let mut current = None;
        for line in text.lines() {
            if line.starts_with("impl") {
                current = line.split_once("Element for ").map(|(_, t)| short(t));
            } else if line == "}" {
                current = None;
            } else if let Some(t) = current {
                if line.trim_start().starts_with(&format!("fn {method}(")) {
                    found.insert(t.trim_end_matches(" {").to_string());
                }
            }
        }
    }
    found
}

#[test]
fn a_share_of_a_part_is_kept_of_every_state() {
    // A part solved with the stage coefficient of a longer one: with the share
    // 0 of its change an element goes on as if the part had not been solved.
    let mut models = Vec::new();
    for info in openkeito_model::component_catalog() {
        if info.category == "circuit" {
            models.push(model_of(std::slice::from_ref(&info.example)));
            let variants = variants(info.type_name, &info.example);
            models.extend(variants.iter().map(|v| model_of(v)));
        }
    }
    let with_share = implementing("keep_share");
    let mut shared = BTreeSet::new();
    let mut wrong = Vec::new();
    for m in &models {
        for method in [Method::Trapezoidal, Method::TwoStageDirk] {
            let stages = Stages::new(method, H);
            let mut copies = [netlist(m), netlist(m), netlist(m)];
            let unknowns = copies[0].labels.len();
            for i in 0..copies[0].elements.len() {
                let label = short(copies[0].elements[i].type_label()).to_string();
                // The waves of a line are read at the times of the solutions.
                if !with_share.contains(&label) || copies[0].elements[i].decoupled_ends().is_some()
                {
                    continue;
                }
                let scene = Scene {
                    stages: &stages,
                    kind: Kind::Regular,
                    scale: 0.01,
                    overshoot: 1.0,
                    at_start: false,
                    unknowns,
                    signals: copies[0].signal_index.len(),
                    currents: Vec::new(),
                    tol: Tolerance {
                        voltage: 1e-3,
                        current: 1e-6,
                        rounding: 0.0,
                    },
                };
                let logs = [None, Some(0.0), Some(1.0)].map(|share| {
                    let k = share.map_or(0, |s| 1 + s as usize);
                    let e = &mut *copies[k].elements[i];
                    let mut rng = Rng(77 + i as u64);
                    let mut off = Log::default();
                    e.prepare(&stages).expect("the element is prepared");
                    let x: Vec<Complex64> = (0..unknowns)
                        .map(|_| Complex64::new(rng.value(), rng.value()))
                        .collect();
                    e.init_from_phasor(2.0 * std::f64::consts::PI * 50.0, &x);
                    for step in 0..3 {
                        scene.step(e, step, &mut rng, &mut off);
                    }
                    let (t0, te, t1) = (3.0 * H, 3.002 * H, 4.0 * H);
                    let x = scene.solution(&mut rng);
                    if let Some(share) = share {
                        let wide = Stage {
                            alpha: 1.0 / (0.05 * H),
                            c: 0.0,
                            time_fraction: 1.0,
                            commit: true,
                        };
                        e.begin_part(t0, te, false);
                        e.prepare_alpha(wide.alpha).expect("a part is prepared");
                        e.save();
                        scene.solve(e, te, &wide, &x, &mut off);
                        e.advance(&wide, &x);
                        e.keep_share(share);
                    }
                    let next = stages.half_steps[0];
                    e.begin_part(te, t1, true);
                    let mut log = Log {
                        on: true,
                        ..Log::default()
                    };
                    let x = scene.solution(&mut rng);
                    // The guess first, which is no state.
                    for _ in 0..50 {
                        if !e.has_operating_point()
                            || e.update_operating_point(t1, &next, &x) == OperatingPoint::Consistent
                        {
                            break;
                        }
                    }
                    let mut b = vec![0.0; unknowns];
                    e.rhs(t1, &next, &mut b);
                    log.note(|| "rhs".into(), &b);
                    log
                });
                let far = |a: &Log, b: &Log| distance(&a.entries[0].1, &b.entries[0].1);
                if far(&logs[0], &logs[1]).is_none_or(|d| d > 1e-9) {
                    wrong.push(format!(
                        "{label}: {} against {}",
                        logs[0].entries[0].1, logs[1].entries[0].1
                    ));
                }
                if far(&logs[0], &logs[2]).is_some_and(|d| d > 1e-6) {
                    shared.insert(label);
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let without: BTreeSet<String> = implementing("advance")
        .difference(&with_share)
        .cloned()
        .collect();
    let listed: BTreeSet<String> = NO_SHARE.iter().map(|s| s.0.to_string()).collect();
    assert_eq!(
        without, listed,
        "NO_SHARE must list the types with advance and without keep_share, with the reason"
    );
    let lines = ["FdLink", "PdLink"].map(String::from);
    let unmoved: Vec<_> = with_share.difference(&shared).cloned().collect();
    assert_eq!(unmoved, lines, "types whose state no part moved");
}

/// The types with `keep_share` but without `share_of_current`, and why the
/// current of the solution is right for them.
const NO_SHARE_OF_CURRENT: &[(&str, &str)] = &[
    ("Capacitor", FOLLOWS_VOLTAGE),
    ("CapacitanceMatrix", FOLLOWS_VOLTAGE),
    ("ControlledCapacitor", FOLLOWS_VOLTAGE),
    (
        "FdEnd",
        "no currents of its own: those of the line are of FdLink",
    ),
    ("FdLink", FOLLOWS_VOLTAGE),
    (
        "PdEnd",
        "no currents of its own: those of the line are of PdLink",
    ),
    ("PdLink", FOLLOWS_VOLTAGE),
    ("VoltageDependentLoad", FOLLOWS_VOLTAGE),
];
const FOLLOWS_VOLTAGE: &str = "follows the voltage, which is that of the solution";

#[test]
fn the_current_of_a_coil_after_a_share_of_a_part_is_that_of_its_state() {
    // The row at the end of a part that was solved with the stage coefficient of a
    // longer one gives the current that the element then goes on from: that of its
    // state after `keep_share`, read over a stage so short that no voltage changes it.
    let with = implementing("share_of_current");
    let mut without: BTreeSet<String> = implementing("keep_share");
    without.retain(|t| !with.contains(t));
    let listed: BTreeSet<String> = (NO_SHARE_OF_CURRENT.iter())
        .map(|s| s.0.to_string())
        .collect();
    assert_eq!(
        without, listed,
        "NO_SHARE_OF_CURRENT must list the types without share_of_current, with the reason"
    );
    let mut models = Vec::new();
    for info in openkeito_model::component_catalog() {
        if info.category == "circuit" {
            models.push(model_of(std::slice::from_ref(&info.example)));
            let variants = variants(info.type_name, &info.example);
            models.extend(variants.iter().map(|v| model_of(v)));
        }
    }
    let share = 0.3;
    let (mut seen, mut wrong) = (BTreeSet::new(), Vec::new());
    for m in &models {
        let stages = Stages::new(Method::TwoStageDirk, H);
        let mut net = netlist(m);
        let unknowns = net.labels.len();
        let signals = net.signal_index.len();
        for i in 0..net.elements.len() {
            let label = short(net.elements[i].type_label()).to_string();
            if !with.contains(&label) {
                continue;
            }
            let count = match label.as_str() {
                "CoupledRl" => net.elements[i].derivative_count(),
                "SynchronousMachine" => 3,
                _ => 1,
            };
            let scene = Scene {
                stages: &stages,
                kind: Kind::Regular,
                scale: 0.01,
                overshoot: 1.0,
                at_start: false,
                unknowns,
                signals,
                currents: Vec::new(),
                tol: Tolerance {
                    voltage: 1e-3,
                    current: 1e-6,
                    rounding: 0.0,
                },
            };
            let e = &mut *net.elements[i];
            let mut rng = Rng(177 + i as u64);
            let mut off = Log::default();
            e.prepare(&stages).expect("the element is prepared");
            let x: Vec<Complex64> = (0..unknowns)
                .map(|_| Complex64::new(rng.value(), rng.value()))
                .collect();
            e.init_from_phasor(2.0 * std::f64::consts::PI * 50.0, &x);
            for step in 0..3 {
                scene.step(e, step, &mut rng, &mut off);
            }
            let (t0, te) = (3.0 * H, 3.3 * H);
            let stage = |length: f64| Stage {
                alpha: 1.0 / length,
                c: 0.0,
                time_fraction: 1.0,
                commit: true,
            };
            let wide = stage(H);
            e.begin_part(t0, te, false);
            e.prepare_alpha(wide.alpha).expect("a part is prepared");
            e.save();
            let x = scene.solution(&mut rng);
            scene.solve(e, te, &wide, &x, &mut off);
            let solved: Vec<f64> = (0..count).map(|k| e.current(k, te, &wide, &x)).collect();
            let shown: Vec<f64> = (0..count)
                .map(|k| e.share_of_current(k, solved[k], share))
                .collect();
            e.advance(&wide, &x);
            e.keep_share(share);
            let still = stage(1e-9 * H);
            e.prepare_alpha(still.alpha).expect("a part is prepared");
            let x = vec![0.0; unknowns];
            scene.solve(e, te, &still, &x, &mut off);
            for k in 0..count {
                let state = e.current(k, te, &still, &x);
                let size = state.abs().max(solved[k].abs());
                if (shown[k] - state).abs() > 1e-6 * size {
                    wrong.push(format!("{label} {k}: {} for {state}", shown[k]));
                }
                // The solution itself is another value.
                if (solved[k] - state).abs() > 1e-4 * size {
                    seen.insert(label.clone());
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert_eq!(seen, with, "types whose current no part moved");
}

/// `Element::states` for every element that has states: the end of a stage is
/// its start and the derivatives by the formula of the stage, the derivative
/// before is that of the stage before, and the next step starts from the end.
#[test]
fn the_states_of_an_element_follow_its_stages() {
    // The segment that turns the flux into a current, or the inductance, can
    // be another one in the next stage: only the formula is checked for these.
    const SCALED: &[&str] = &[
        "NonlinearInductor",
        "ControlledInductor",
        "ControlledCapacitor",
    ];
    let mut seen = BTreeSet::new();
    for info in openkeito_model::component_catalog() {
        if info.category != "circuit" {
            continue;
        }
        let scale = match info.type_name {
            "induction_machine" => 0.01,
            // Fluxes on both sides of its breakpoints.
            "nonlinear_inductor" => 2e6,
            _ => 1.0,
        };
        let mut models = vec![model_of(std::slice::from_ref(&info.example))];
        models.extend(
            variants(info.type_name, &info.example)
                .iter()
                .map(|v| model_of(v)),
        );
        for m in &models {
            for method in [Method::Trapezoidal, Method::TwoStageDirk] {
                let stages = Stages::new(method, H);
                let mut n = netlist(m);
                let unknowns = n.labels.len();
                for (i, e) in n.elements.iter_mut().enumerate() {
                    if !e.has_states() {
                        continue;
                    }
                    let label = short(e.type_label()).to_string();
                    let what = format!("{} {method:?} {label}", info.type_name);
                    let scene = Scene {
                        stages: &stages,
                        kind: Kind::Regular,
                        scale,
                        overshoot: 1.0,
                        at_start: true,
                        unknowns,
                        signals: 0,
                        currents: Vec::new(),
                        tol: Tolerance {
                            voltage: 1e-3,
                            current: 1e-6,
                            rounding: 0.0,
                        },
                    };
                    let mut rng = Rng(i as u64 + 1);
                    e.prepare(&stages).expect("the element is prepared");
                    let x = vec![Complex64::new(0.0, 0.0); unknowns];
                    e.init_from_phasor(2.0 * std::f64::consts::PI * 50.0, &x);
                    let mut ends: Option<Vec<f64>> = None;
                    let mut rates: Option<Vec<f64>> = None;
                    for step in 0..4 {
                        let t0 = step as f64 * H;
                        for stage in &stages.regular {
                            let t = t0 + stage.time_fraction * H;
                            let x = scene.solution(&mut rng);
                            scene.solve(&mut **e, t, stage, &x, &mut Log::default());
                            let mut states = Vec::new();
                            e.states(stage, &x, &mut |s| states.push(s));
                            assert!(!states.is_empty(), "{what}");
                            for (k, s) in states.iter().enumerate() {
                                let size = s.start.abs().max(s.end.abs()).max(1e-9);
                                let end = s.start + (s.f + stage.c * s.f_prev) / stage.alpha;
                                assert!((s.end - end).abs() < 1e-6 * size, "{what} {k}: {s:?}");
                                assert_eq!(s.is_current, !label.contains("Capacit"), "{what}");
                                if SCALED.contains(&&*label) {
                                    continue;
                                }
                                if let Some(b) = ends.as_ref().map(|e| e[k]) {
                                    assert!(
                                        (s.start - b).abs() < 1e-6 * size,
                                        "{what} {k}: {b} {s:?}"
                                    );
                                }
                                // The derivative before is that of the last stage.
                                if let Some(b) = rates.as_ref().map(|r| r[k]) {
                                    let size =
                                        s.f_prev.abs().max(b.abs()).max(1e-3 * stage.alpha * size);
                                    assert!(
                                        (s.f_prev - b).abs() < 1e-6 * size,
                                        "{what} {k}: {b} {s:?}"
                                    );
                                }
                            }
                            rates = Some(states.iter().map(|s| s.f).collect());
                            e.advance(stage, &x);
                            if stage.commit {
                                ends = Some(states.iter().map(|s| s.end).collect());
                            }
                        }
                    }
                    seen.insert(label);
                }
            }
        }
    }
    let all = [
        "Capacitor",
        "CapacitanceMatrix",
        "ControlledCapacitor",
        "ControlledInductor",
        "CoupledRl",
        "Inductor",
        "NonlinearInductor",
        "SynchronousMachine",
    ];
    assert_eq!(seen, all.map(String::from).into());
}
