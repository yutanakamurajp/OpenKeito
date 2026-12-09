//! Steps with switching actions solved part by part (issue #51).
//!
//! A step in which nothing switches is solved part by part already
//! (`plain_step`): within it a part reads nothing that another part writes.
//! A step with an action, or one split at a switching instant, is solved
//! stage by stage over the whole circuit (`Simulator::step`,
//! `Simulator::step_split`): every part is split where any part switches,
//! the diode states of every part are settled with a trial solution, and
//! every line takes the second value of an action anywhere.
//!
//! Here every part solves the step on its own: the actions of its own
//! elements at the grid point, its own switching instants within the step
//! (zero crossings of its diodes, the instants of its switches and of the
//! gate signals of its elements), and the trial solutions after them. A
//! part in which nothing happens takes a regular step. What joins the parts
//! are links whose ends are solved apart (`LinkEnds`): every travel time is
//! longer than one step, so what an end reads in a step lies at or before
//! its start, in the histories of both ends, whatever the places at which
//! the other part solves the step. The result therefore does not depend on
//! the order of the parts. No approximation is added; against the run in
//! which every part is split where any part switches, the result differs by
//! the error of the method over the parts of a step that are no longer
//! split there, and by the interpolation of the lines between other
//! samples.
//!
//! The controls are evaluated at grid points on the solution of every part,
//! as before. A block that changes its state within a step on a previewed
//! gate signal (`Block::accept`, the latches, and with "interpolated" the
//! timers that count from an instant) would see the instants of the
//! parts out of their order: a model with such a block keeps the steps over
//! the whole circuit, as does a circuit with a link whose ends cannot be
//! solved apart (a travel time of one step, a frequency-dependent line, an
//! end with nodes in two parts).

use openkeito_model::Method;

use super::parts::{
    eval_terms, peak_magnitudes, Counts, Entry, PartError, PartGroup, PartRun, Plain,
};
use super::report::{cancel_reversals, push_event};
use super::split::{scheduled_times, At, Crossings, Scheduled, SAFE_PART};
use super::stages::StepKind;
use super::{
    ControllerHook, DampWatch, GridPoint, Matrix, RunStats, SimError, Simulator, Stages, Steady,
    Work, DAMPING_FLOOR, MAX_DAMPING_EXTENSIONS,
};
use crate::clock::Stopwatch;
use crate::element::{SignalResponse, Stage, SwitchAction, Tolerance};

/// What a part keeps from step to step when it takes its own switching
/// instants. Elements are numbered among those of the circuit.
pub(super) struct PartState {
    /// The ends of links in the part: link and end.
    ends: Vec<(usize, usize)>,
    /// Its elements in the order of the model.
    made: Vec<usize>,
    /// Its diodes, in the order of `Simulator::diodes`.
    diodes: Vec<usize>,
    /// Its elements that are told the time and that read control signals.
    timed: Vec<usize>,
    signal_readers: Vec<usize>,
    crossings: Crossings,
    action_times: Vec<f64>,
    next_action: usize,
    /// Largest number of switching instants placed within one step.
    instant_limit: u64,
    /// Something in the part keeps what every stage leaves (a line, or the
    /// end of a link).
    stage_history: bool,
    /// See `Simulator::damp_until`.
    damp_until: f64,
    /// See `Work::instant_time`.
    instant_time: f64,
    instant_states: Vec<i8>,
    /// The stage coefficient of the factors in use.
    alpha: f64,
    /// The entries of the links in its matrix for one stage coefficient
    /// other than that of the regular stages.
    boundary_other: (f64, Vec<Entry>),
    /// Largest voltage and current of its solutions in the present step.
    peaks: (f64, f64),
}

/// The parts that solve their switching steps on their own.
pub(super) struct Each {
    parts: Vec<PartState>,
    /// Per link: its ports at each end, within the ports of the link.
    end_ports: Vec<[Vec<usize>; 2]>,
    /// The place of the events of every element at one instant
    /// (`event_place`), by its name.
    event_order: std::collections::HashMap<String, (u8, usize)>,
}

/// What the parts of a step counted, added to the run when the step is
/// done.
#[derive(Default)]
struct Tally {
    counts: Counts,
    factorize_s: f64,
    split: bool,
    /// Stages and trial solutions of the part being solved, and the most of
    /// any part of the step: the solutions of the step (`RunStats::solves`
    /// counts the stages of the circuit).
    part_solves: u64,
    solves: u64,
    /// A part reached the limit of instants within the step (W270).
    limit: bool,
}

impl Tally {
    /// The part being solved is done.
    fn part_done(&mut self) {
        self.solves = self.solves.max(self.part_solves);
        self.part_solves = 0;
    }
}

/// Why the steps with switching actions are solved over the whole circuit.
pub(super) fn reason_for_whole(sim: &Simulator) -> Option<&'static str> {
    if sim.layout.is_whole() {
        return Some("one part");
    }
    let interpolated = sim.switching == openkeito_model::Switching::Interpolated;
    if sim.controls.accepts_within_step(interpolated) {
        return Some("a latch");
    }
    for link in &sim.layout.links {
        let e = &sim.elements[link.element];
        let Some(ends) = e.link_ends_ref() else {
            return Some("a link without separate ends");
        };
        if !ends.apart() {
            return Some("a travel time of one step");
        }
        let Some(nodes) = e.decoupled_ends() else {
            return Some("a link without separate ends");
        };
        for ports in &nodes {
            if ports.is_empty() {
                return Some("a line end without nodes");
            }
            let mut parts = ports
                .iter()
                .map(|&k| sim.layout.part_of_unknown(link.ports[k]));
            let first = parts.next();
            if parts.any(|p| Some(p) != first) {
                return Some("a line end in two parts");
            }
        }
    }
    None
}

impl Simulator {
    /// Sets up the solution of switching steps part by part when the
    /// circuit allows it (`reason_for_whole`), after the elements were
    /// prepared: the links keep a history per end from now on.
    pub(super) fn prepare_each(&mut self, stats: &mut RunStats) {
        self.each = None;
        if std::env::var_os("OPENKEITO_WHOLE_SWITCHING").is_some() {
            self.whole_switching = true;
        }
        let reason = if self.whole_switching {
            Some("asked for")
        } else {
            reason_for_whole(self)
        };
        stats.switching_by_parts = reason.is_none();
        stats.switching_whole_reason = reason;
        if reason.is_some() {
            return;
        }
        let parts = self.layout.parts.len();
        let mut ends = vec![Vec::new(); parts];
        let mut end_ports = Vec::with_capacity(self.layout.links.len());
        for (l, link) in self.layout.links.iter().enumerate() {
            let e = &mut self.elements[link.element];
            let nodes = e.decoupled_ends().expect("a link");
            for (end, ports) in nodes.iter().enumerate() {
                if let Some(&k) = ports.first() {
                    ends[self.layout.part_of_unknown(link.ports[k])].push((l, end));
                }
            }
            e.link_ends().expect("a link").split();
            end_ports.push(nodes);
        }
        let mut state = Vec::with_capacity(parts);
        for (p, ends) in ends.into_iter().enumerate() {
            let range = self.layout.parts[p].elements.clone();
            let inside = |e: &usize| range.contains(e);
            let made: Vec<usize> = (0..self.elements.len())
                .map(|k| self.made(k))
                .filter(inside)
                .collect();
            let action_times = scheduled_times(&self.elements[range.clone()], self.h);
            let crossings = Crossings::of_some(&self.elements, range.clone());
            let two_state = self.two_state.iter().filter(|e| inside(e)).count();
            let stage_history = !ends.is_empty()
                || self.elements[range.clone()]
                    .iter()
                    .any(|e| e.decoupled_ends().is_some());
            let diodes: Vec<usize> = self.diodes.iter().copied().filter(inside).collect();
            state.push(PartState {
                instant_limit: 20 + 2 * (two_state + crossings.len()) as u64,
                ends,
                made,
                instant_states: Vec::with_capacity(diodes.len()),
                diodes,
                timed: self.timed.iter().copied().filter(inside).collect(),
                signal_readers: self.signal_readers.iter().copied().filter(inside).collect(),
                crossings,
                action_times,
                next_action: 0,
                stage_history,
                damp_until: f64::NEG_INFINITY,
                instant_time: f64::NAN,
                alpha: f64::NAN,
                boundary_other: (f64::NAN, Vec::new()),
                peaks: (0.0, 0.0),
            });
        }
        // At an instant over the whole circuit, the actions of the elements
        // that act on their own come first, then those of the elements that
        // read control signals, then the changes of the diodes; each in the
        // order of the model.
        let mut event_order = std::collections::HashMap::new();
        for k in 0..self.elements.len() {
            let e = self.made(k);
            let kind = if self.diodes.contains(&e) {
                2
            } else if self.signal_readers.contains(&e) {
                1
            } else {
                0
            };
            event_order.insert(self.elements[e].name().to_string(), (kind, k));
        }
        self.each = Some(Each {
            parts: state,
            end_ports,
            event_order,
        });
    }

    /// Makes part `p` take its steps with backward Euler up to `until`
    /// after a gap sparked over (`damping`), when the parts take their own
    /// switching actions.
    pub(super) fn damp_part(&mut self, p: usize, until: f64) {
        if let Some(each) = self.each.as_mut() {
            let state = &mut each.parts[p];
            state.damp_until = state.damp_until.max(until);
        }
    }

    fn each(&self) -> &Each {
        self.each.as_ref().expect("switching steps part by part")
    }

    fn each_mut(&mut self) -> &mut Each {
        self.each.as_mut().expect("switching steps part by part")
    }

    /// One time step whose parts take their own switching actions:
    /// `Simulator::step` and `Simulator::step_split` part by part.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step_each<C: ControllerHook>(
        &mut self,
        step: u64,
        call_controller: bool,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        steady: &mut Option<Steady>,
        controller: &mut C,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let h = self.h;
        let t0 = step as f64 * h;
        let t1 = (step + 1) as f64 * h;
        let events = stats.events.len();
        let parts = self.layout.parts.len();
        let interpolated = self.places_instants();
        let mut tally = Tally::default();
        w.preview_time = f64::NAN;
        // The grid point of every part.
        let mut points = std::mem::take(&mut w.points);
        points.clear();
        points.resize(parts, GridPoint::default());
        if step > 0 {
            self.set_time(t0);
            for (p, point) in points.iter_mut().enumerate() {
                *point = self.grid_point_of(p, t0, stages, matrix, w, steady, &mut tally, stats)?;
                tally.part_done();
            }
        }
        // Nothing happens anywhere: the parts on their own as in a step
        // without actions, side by side.
        let quiet = self.plain
            && points.iter().all(|g| !g.changed)
            && (0..parts).all(|p| !self.damping_of(p, t0))
            && (!interpolated || self.nothing_scheduled(t0, t1));
        if quiet {
            w.points = points;
            self.finish_tally(&tally, stats);
            if matrix.alpha != stages.alpha() {
                self.refresh(&mut matrix.lu, stages.alpha(), t0, stats)?;
                matrix.alpha = stages.alpha();
            }
            for s in &mut self.each_mut().parts {
                s.crossings.start_valid = false;
                s.alpha = stages.alpha();
            }
            let t2 = (step + 2) as f64 * h;
            self.plain_step(&mut matrix.lu, &stages.regular, t0, t1, t2, w, stats)?;
            return self.end_of_step(t1, false, call_controller, w, steady, controller, stats);
        }
        // A part in which nothing happens solves the regular stages as in a
        // step without actions, with the currents of the links computed for
        // the whole step at its start: the same arithmetic as below, with
        // the history of the links read once for both ends.
        let quiet: Vec<bool> = (0..parts)
            .map(|p| {
                self.plain
                    && !points[p].changed
                    && !self.damping_of(p, t0)
                    && (!interpolated || self.nothing_scheduled_in(p, t0, t1))
            })
            .collect();
        let times = [
            if stages.regular.len() == 1 {
                t1
            } else {
                t0 + stages.regular[0].time_fraction * (t1 - t0)
            },
            t1,
        ];
        if quiet.iter().any(|&q| q) {
            for k in 0..stages.regular.len() {
                self.port_currents(&stages.regular[k], times[k], &mut w.ahead[k]);
            }
        }
        for p in 0..parts {
            let point = points[p];
            if quiet[p] {
                self.quiet_of(p, stages, times, matrix, w, &mut tally)?;
            } else if interpolated {
                self.split_of(p, step, point, stages, matrix, w, steady, &mut tally, stats)?;
            } else {
                self.whole_of(p, t0, t1, point, stages, matrix, w, &mut tally)?;
            }
            tally.part_done();
        }
        w.points = points;
        // Only the order of the events of different parts within the step
        // follows from the order of the parts.
        if stats.events.len() > events + 1 {
            let order = &self.each().event_order;
            // An element that acts per phase names its events after them
            // (a fault: `F1.a`): the place of the element whose name is the
            // part before the last dot.
            let place = |name: &str| {
                let mut name = name;
                loop {
                    if let Some(&place) = order.get(name) {
                        return place;
                    }
                    match name.rfind('.') {
                        Some(dot) => name = &name[..dot],
                        None => return (3, usize::MAX),
                    }
                }
            };
            stats.events[events..].sort_by(|a, b| {
                a.time_s
                    .total_cmp(&b.time_s)
                    .then_with(|| place(&a.component).cmp(&place(&b.component)))
            });
        }
        if tally.limit {
            stats.instant_limit_steps += 1;
        }
        matrix.alpha = f64::NAN;
        w.ahead_ready = false;
        self.crossings.start_valid = false;
        self.finish_tally(&tally, stats);
        if !self.diodes.is_empty() {
            // The thresholds of the diode states look at the largest values
            // of every part, as over the whole circuit: those of the parts
            // within the step, and those of every part at its end.
            let mut peaks = self.peaks;
            peaks = (
                peaks.0.max(tally.counts.peaks.0),
                peaks.1.max(tally.counts.peaks.1),
            );
            for s in &mut self.each_mut().parts {
                peaks = (peaks.0.max(s.peaks.0), peaks.1.max(s.peaks.1));
                s.peaks = (0.0, 0.0);
            }
            let (v, i) = self.magnitudes(&w.x);
            self.peaks = (peaks.0.max(v), peaks.1.max(i));
        }
        self.place_outputs(w, true);
        self.measure_signals(w);
        self.end_of_step(
            t1,
            tally.split,
            call_controller,
            w,
            steady,
            controller,
            stats,
        )
    }

    /// True when no part has zero crossings to look for, elements that read
    /// control signals, or times of actions within the step from `t0` to
    /// `t1`: a step that is split nowhere.
    fn nothing_scheduled(&self, t0: f64, t1: f64) -> bool {
        (0..self.layout.parts.len()).all(|p| self.nothing_scheduled_in(p, t0, t1))
    }

    /// `nothing_scheduled` for part `p`.
    fn nothing_scheduled_in(&self, p: usize, t0: f64, t1: f64) -> bool {
        let min_part = self.min_part(t1);
        let s = &self.each().parts[p];
        s.crossings.is_empty()
            && s.signal_readers.is_empty()
            && !s.action_times[s.next_action..]
                .iter()
                .take_while(|&&t| t < t1 - min_part)
                .any(|&t| t > t0 + min_part)
    }

    /// The regular stages of part `p`, in which nothing happens, solved as in
    /// a step without actions (`PartGroup::run`) with the currents of the
    /// links in `w.ahead`; then the ends of links in the part are advanced.
    fn quiet_of(
        &mut self,
        p: usize,
        stages: &Stages,
        times: [f64; 2],
        matrix: &mut Matrix,
        w: &mut Work,
        tally: &mut Tally,
    ) -> Result<(), SimError> {
        let alpha = stages.alpha();
        self.matrix_of(p, matrix, alpha, false, times[0], stages, tally)?;
        let outputs = self.outputs.as_ref().expect("a divided circuit");
        let part = &self.layout.parts[p];
        let unknowns = part.unknowns.clone();
        let plain = Plain {
            stages: &stages.regular,
            times,
            port_b: [&w.ahead[0], &w.ahead[1]],
            boundary: &self.boundary_regular,
            alpha_regular: self.alpha_regular,
            outputs,
            magnitudes: (!self.diodes.is_empty()).then_some(&self.magnitudes[..]),
        };
        let mut group = PartGroup {
            first_part: p,
            parts: &self.layout.parts[p..p + 1],
            elements: &mut self.elements[part.elements.clone()],
            lu: &mut matrix.lu.parts[p..p + 1],
            versions: &mut self.versions[p..p + 1],
            b: &mut w.b[unknowns.clone()],
            x_first: &mut w.x_first[unknowns.clone()],
            x: &mut w.x[unknowns.clone()],
            staged: &mut w.staged[outputs.staged_of_parts[p].clone()],
            counts: Counts::default(),
            error: None,
        };
        group.run(&plain);
        let (counts, error) = (group.counts, group.error);
        tally.counts.merge(&counts);
        if let Some((p, e, t)) = error {
            return Err(self.part_error(p, e, t));
        }
        tally.part_solves += stages.regular.len() as u64;
        let count = stages.regular.len();
        let each = self.each.as_mut().expect("switching steps part by part");
        each.parts[p].crossings.start_valid = false;
        for &(l, end) in &each.parts[p].ends {
            let link = &self.layout.links[l];
            for (k, stage) in stages.regular.iter().enumerate() {
                let from = if k + 1 == count { &w.x } else { &w.x_first };
                let x = &mut w.port_x[link.buffer.clone()];
                for &port in &each.end_ports[l][end] {
                    x[port] = from[link.ports[port]];
                }
                self.elements[link.element]
                    .link_ends()
                    .expect("a link")
                    .advance_end(end, stage, x);
            }
        }
        Ok(())
    }

    /// Adds what the parts of a step counted to the run.
    fn finish_tally(&self, tally: &Tally, stats: &mut RunStats) {
        if !tally.counts.is_empty() {
            self.count(&tally.counts, stats);
        }
        stats.timing.factorize_s += tally.factorize_s;
        stats.solves += tally.solves;
    }

    /// True when the step of part `p` from `t` follows a gap of the part
    /// that sparked over (`Simulator::damping`).
    fn damping_of(&self, p: usize, t: f64) -> bool {
        t < self.each().parts[p].damp_until - self.action_tolerance(t)
    }

    /// The step of part `p` from t0 to t1 with switching at grid points.
    #[allow(clippy::too_many_arguments)]
    fn whole_of(
        &mut self,
        p: usize,
        t0: f64,
        t1: f64,
        point: GridPoint,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        tally: &mut Tally,
    ) -> Result<(), SimError> {
        let kind = self.kind_of(p, t0, point.changed, point.opened_at_zero);
        let stages_now = stages.of(kind);
        let alpha = stages_now[0].alpha;
        let dirty = point.changed && !point.fresh;
        self.matrix_of(p, matrix, alpha, dirty, t0, stages, tally)?;
        self.attempt_of(
            p, matrix, stages_now, t0, t1, t1, false, false, None, w, tally,
        )?;
        Ok(())
    }

    /// The stages of the part of part `p` from `t` (`kind_after`).
    fn kind_of(&self, p: usize, t: f64, after_action: bool, opened_at_zero: bool) -> StepKind {
        if (opened_at_zero && self.method == Method::TwoStageDirk) || self.damping_of(p, t) {
            StepKind::HalfSteps
        } else if after_action {
            StepKind::AfterEvent
        } else {
            StepKind::Regular
        }
    }

    /// Makes the factors of part `p` those of `alpha` and its present
    /// states (`set_matrix`).
    #[allow(clippy::too_many_arguments)]
    fn matrix_of(
        &mut self,
        p: usize,
        matrix: &mut Matrix,
        alpha: f64,
        dirty: bool,
        t: f64,
        stages: &Stages,
        tally: &mut Tally,
    ) -> Result<(), SimError> {
        if dirty || self.each().parts[p].alpha != alpha {
            self.use_alpha_of(p, alpha, stages)?;
            self.refresh_of(p, matrix, alpha, t, tally)?;
        }
        Ok(())
    }

    /// `use_alpha` for the elements of part `p`.
    fn use_alpha_of(&mut self, p: usize, alpha: f64, stages: &Stages) -> Result<(), SimError> {
        if stages.alphas().contains(&alpha) {
            return Ok(());
        }
        for e in self.layout.parts[p].elements.clone() {
            let e = &mut self.elements[e];
            e.prepare_alpha(alpha)
                .map_err(|detail| SimError::IllConditioned {
                    component: e.name().to_string(),
                    detail,
                })?;
        }
        Ok(())
    }

    /// Makes the factors of part `p` for `alpha` those of its present
    /// states, and the ones in use (`refresh`).
    fn refresh_of(
        &mut self,
        p: usize,
        matrix: &mut Matrix,
        alpha: f64,
        t: f64,
        tally: &mut Tally,
    ) -> Result<(), SimError> {
        let started = Stopwatch::start();
        let each = self.each.as_mut().expect("switching steps part by part");
        let state = &mut each.parts[p];
        let other = alpha != self.alpha_regular && !self.layout.links.is_empty();
        if other && state.boundary_other.0 != alpha {
            state.boundary_other = (
                alpha,
                self.layout.boundary_of_part(&self.elements, p, alpha),
            );
        }
        let part = &self.layout.parts[p];
        let mut run = PartRun {
            part,
            elements: &mut self.elements[part.elements.clone()],
            lu: &mut matrix.lu.parts[p],
            version: &mut self.versions[p],
            boundary: if other {
                &state.boundary_other.1
            } else {
                &self.boundary_regular[p]
            },
            alpha_regular: self.alpha_regular,
        };
        let result = run.refresh(alpha, &mut tally.counts);
        state.alpha = alpha;
        tally.factorize_s += started.elapsed_s();
        result.map_err(|k| self.part_error(p, PartError::Singular(k), t))
    }

    /// Writes the currents of the ends of links in part `p` for `stage` into
    /// `w.port_b`.
    fn port_currents_of(&self, p: usize, stage: &Stage, w: &mut Work) {
        let each = self.each();
        for &(l, end) in &each.parts[p].ends {
            let link = &self.layout.links[l];
            let b = &mut w.port_b[link.buffer.clone()];
            for &k in &each.end_ports[l][end] {
                b[k] = 0.0;
            }
            self.elements[link.element]
                .link_ends_ref()
                .expect("a link")
                .rhs_end(end, stage, b);
        }
    }

    /// Advances the elements of part `p` and the ends of links in it over
    /// `stage` with the solution in `w.x`.
    fn advance_of(&mut self, p: usize, stage: &Stage, w: &mut Work) {
        let part = &self.layout.parts[p];
        let x = &w.x[part.unknowns.clone()];
        for e in &mut self.elements[part.elements.clone()] {
            e.advance(stage, x);
        }
        let each = self.each.as_ref().expect("switching steps part by part");
        for &(l, end) in &each.parts[p].ends {
            let link = &self.layout.links[l];
            let x = &mut w.port_x[link.buffer.clone()];
            for &k in &each.end_ports[l][end] {
                x[k] = w.x[link.ports[k]];
            }
            self.elements[link.element]
                .link_ends()
                .expect("a link")
                .advance_end(end, stage, x);
        }
    }

    /// `Element::begin_part` for the elements of part `p` and the ends of
    /// links in it.
    fn begin_part_of(&mut self, p: usize, ta: f64, te: f64, at_grid_point: bool) {
        for e in &mut self.elements[self.layout.parts[p].elements.clone()] {
            e.begin_part(ta, te, at_grid_point);
        }
        let each = self.each.as_ref().expect("switching steps part by part");
        for &(l, end) in &each.parts[p].ends {
            self.elements[self.layout.links[l].element]
                .link_ends()
                .expect("a link")
                .begin_part_end(end, ta, te, at_grid_point);
        }
    }

    /// `Element::after_action` for the elements of part `p` and the ends of
    /// links in it.
    /// The lines among them are told at the ends in the zones noted for
    /// the action (`Simulator::after_action_all`).
    fn after_action_of(&mut self, p: usize) {
        let any = self.acted.iter().any(|&a| a);
        let told = |acted: &[bool], z: u32| !any || acted[z as usize];
        for e in self.layout.parts[p].elements.clone() {
            match self.line_zones[e] {
                Some([a, b]) => self.elements[e]
                    .after_action_at_ends([told(&self.acted, a), told(&self.acted, b)]),
                None => self.elements[e].after_action(),
            }
        }
        let each = self.each.as_ref().expect("switching steps part by part");
        for &(l, end) in &each.parts[p].ends {
            let element = self.layout.links[l].element;
            if told(&self.acted, self.zones[element][end]) {
                self.elements[element]
                    .link_ends()
                    .expect("a link")
                    .after_action_end(end);
            }
        }
        self.acted.fill(false);
    }

    /// `Element::save` (or with `restore`, `Element::restore`) for the
    /// elements of part `p` and the ends of links in it.
    fn save_of(&mut self, p: usize, restore: bool) {
        for e in &mut self.elements[self.layout.parts[p].elements.clone()] {
            if restore {
                e.restore();
            } else {
                e.save();
            }
        }
        let each = self.each.as_ref().expect("switching steps part by part");
        for &(l, end) in &each.parts[p].ends {
            let ends = self.elements[self.layout.links[l].element]
                .link_ends()
                .expect("a link");
            if restore {
                ends.restore_end(end);
            } else {
                ends.save_end(end);
            }
        }
    }

    /// Thresholds of the diode states of part `p` (`tolerance`): its own
    /// solution `w.x` and factors, and the peaks of the run up to the start
    /// of the step and of the part within it.
    fn tolerance_of(&self, p: usize, x: &[f64], matrix: &Matrix) -> Tolerance {
        let part = &self.layout.parts[p];
        let x = &x[part.unknowns.clone()];
        let m = &self.magnitudes[p];
        let elements = &self.elements[part.elements.clone()];
        let (v, i) = peak_magnitudes(&m.voltages, &m.currents, &m.two_state, x, |e| {
            elements[e].conduction_current(x)
        });
        let own = self.each().parts[p].peaks;
        let condition = matrix.lu.parts[p].active().condition_estimate();
        let relative = 1e-6_f64.max(1e-14 * condition);
        Tolerance {
            voltage: (relative * v.max(self.peaks.0).max(own.0)).max(1e-12),
            current: (relative * i.max(self.peaks.1).max(own.1)).max(1e-12),
        }
    }

    /// The diode states of part `p` into `Each::states`.
    fn diode_states_of(&mut self, p: usize) -> Vec<i8> {
        let each = self.each.as_ref().expect("switching steps part by part");
        each.parts[p]
            .diodes
            .iter()
            .map(|&i| {
                let e = &self.elements[i];
                if e.conducting().unwrap_or(false) {
                    e.direction()
                } else {
                    0
                }
            })
            .collect()
    }

    /// The currents of the diodes of part `p` in the solution `x`.
    fn diode_currents_of(&self, p: usize, x: &[f64]) -> Vec<f64> {
        self.each().parts[p]
            .diodes
            .iter()
            .map(|&i| {
                self.layout
                    .with(i, x, |x| self.elements[i].conduction_current(x))
            })
            .collect()
    }

    /// Solves `stages` of part `p` from `ta` to `te` (`attempt_located`):
    /// with `locate`, its zero crossings are placed; the earliest fraction
    /// is returned, and the part is not advanced over its last stage when
    /// that lies before `stop_before`. The outputs of the part are taken
    /// when `te` is the end `t1` of the step.
    #[allow(clippy::too_many_arguments)]
    fn attempt_of(
        &mut self,
        p: usize,
        matrix: &mut Matrix,
        stages: &[Stage],
        ta: f64,
        te: f64,
        t1: f64,
        locate: bool,
        start_known: bool,
        stop_before: Option<f64>,
        w: &mut Work,
        tally: &mut Tally,
    ) -> Result<Option<f64>, SimError> {
        let locate = locate && !self.each().parts[p].crossings.is_empty();
        let mut found = None;
        let mut stage_fraction = None;
        if locate {
            self.located.clear();
            let each = self.each.as_mut().expect("switching steps part by part");
            let crossings = &mut each.parts[p].crossings;
            if start_known && !crossings.start_valid {
                crossings.evaluate(&self.elements, &self.layout, &w.x, None, At::Start);
            }
        } else {
            self.each_mut().parts[p].crossings.start_valid = false;
        }
        let unknowns = self.layout.parts[p].unknowns.clone();
        for (k, stage) in stages.iter().enumerate() {
            let last = k + 1 == stages.len();
            let t = if last {
                te
            } else {
                ta + stage.time_fraction * (te - ta)
            };
            self.port_currents_of(p, stage, w);
            {
                let each = self.each.as_ref().expect("switching steps part by part");
                let state = &each.parts[p];
                let part = &self.layout.parts[p];
                let other = stage.alpha != self.alpha_regular && !self.layout.links.is_empty();
                let mut run = PartRun {
                    part,
                    elements: &mut self.elements[part.elements.clone()],
                    lu: &mut matrix.lu.parts[p],
                    version: &mut self.versions[p],
                    boundary: if other && state.boundary_other.0 == stage.alpha {
                        &state.boundary_other.1
                    } else {
                        &self.boundary_regular[p]
                    },
                    alpha_regular: self.alpha_regular,
                };
                let (b, x) = (&mut w.b[unknowns.clone()], &mut w.x[unknowns.clone()]);
                tally.part_solves += 1;
                if let Err(e) = run.stage(stage, t, &w.port_b, b, x, &mut tally.counts) {
                    return Err(self.part_error(p, e, t));
                }
            }
            if locate && k == 0 && !last {
                let each = self.each.as_mut().expect("switching steps part by part");
                each.parts[p].crossings.evaluate(
                    &self.elements,
                    &self.layout,
                    &w.x,
                    None,
                    At::Stage,
                );
                stage_fraction = Some(stage.time_fraction);
            }
            if last {
                if locate {
                    let tol = self.tolerance_of(p, &w.x, matrix);
                    let each = self.each.as_mut().expect("switching steps part by part");
                    let crossings = &mut each.parts[p].crossings;
                    crossings.evaluate(&self.elements, &self.layout, &w.x, Some(&tol), At::End);
                    crossings.locate(start_known, stage_fraction, &mut self.located);
                    found = self.located.iter().map(|l| l.1).reduce(f64::min);
                    if let (Some(theta), Some(limit)) = (found, stop_before) {
                        if theta < limit {
                            return Ok(found);
                        }
                    }
                    crossings.accept();
                }
                if te == t1 {
                    self.record_of(p, t, stage, w);
                }
                if !self.each().parts[p].diodes.is_empty() && !stage.is_initial() {
                    let part = &self.layout.parts[p];
                    let x = &w.x[part.unknowns.clone()];
                    let m = &self.magnitudes[p];
                    let elements = &self.elements[part.elements.clone()];
                    let (v, i) = peak_magnitudes(&m.voltages, &m.currents, &m.two_state, x, |e| {
                        elements[e].conduction_current(x)
                    });
                    let peaks = &mut self.each_mut().parts[p].peaks;
                    *peaks = (peaks.0.max(v), peaks.1.max(i));
                }
            }
            self.advance_of(p, stage, w);
        }
        Ok(found)
    }

    /// The outputs and measured quantities of part `p` from its solution
    /// of `stage` at the end of the step, before it is advanced.
    fn record_of(&self, p: usize, t: f64, stage: &Stage, w: &mut Work) {
        let outputs = self.outputs.as_ref().expect("a divided circuit");
        let part = &self.layout.parts[p];
        let x = &w.x[part.unknowns.clone()];
        let elements = &self.elements[part.elements.clone()];
        let staged = &mut w.staged[outputs.staged_of_parts[p].clone()];
        for owned in &outputs.of_parts[p] {
            staged[owned.staged] =
                eval_terms(&owned.terms, x, |e, k| elements[e].current(k, t, stage, x));
        }
    }

    /// The switching actions of part `p` at the grid point `t0`
    /// (`grid_point`).
    #[allow(clippy::too_many_arguments)]
    fn grid_point_of(
        &mut self,
        p: usize,
        t0: f64,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        steady: &mut Option<Steady>,
        tally: &mut Tally,
        stats: &mut RunStats,
    ) -> Result<GridPoint, SimError> {
        let mut changed = false;
        // What touched the zones since the last action (the diodes settled
        // after it) is not an action now.
        self.acted.fill(false);
        let mut opened_at_zero = false;
        let mut fresh = false;
        self.extend_damping_of(p, t0, &w.x);
        let start = self.diode_states_of(p);
        let start_current = self.diode_currents_of(p, &w.x);
        let mut reversed = Vec::new();
        if !start.is_empty() {
            // The factors the step before left.
            let tol = self.tolerance_of(p, &w.x, matrix);
            for (k, &state) in start.iter().enumerate() {
                let e = self.each().parts[p].diodes[k];
                if self.inconsistent(e, &w.x, &tol) {
                    if state != 0 {
                        reversed.push(k);
                    }
                    self.elements[e].flip();
                    self.touch(e);
                    changed = true;
                }
            }
        }
        let tol = self.action_tolerance(t0);
        changed |= self.pre_step_of(p, t0, tol, &mut w.actions);
        for (name, action) in w.actions.drain(..) {
            changed = true;
            push_event(stats, t0, &name, action);
        }
        let (switched, value_changed, restamped) = self.read_signals_of(p, t0, stats);
        changed |= switched || restamped;
        if changed || value_changed {
            self.each_mut().parts[p].crossings.start_valid = false;
        }
        if changed {
            self.after_action_of(p);
            if let Some(s) = steady.as_mut() {
                s.active = false;
            }
        }
        if changed && !start.is_empty() {
            self.settle_of(p, matrix, &stages.probe, t0, w, tally, stats)?;
            fresh = true;
            self.diode_events_of(p, t0, &start, &start_current, stats);
            let state = &mut self.each_mut().parts[p];
            state.instant_time = t0;
            state.instant_states.clone_from(&start);
            let now = self.diode_states_of(p);
            opened_at_zero = reversed.iter().any(|&k| now[k] == 0);
        }
        Ok(GridPoint {
            changed,
            opened_at_zero,
            fresh,
        })
    }

    /// `pre_step` for the elements of part `p`.
    fn pre_step_of(
        &mut self,
        p: usize,
        t: f64,
        tol: f64,
        actions: &mut Vec<(String, SwitchAction)>,
    ) -> bool {
        let mut any = false;
        let made = std::mem::take(&mut self.each_mut().parts[p].made);
        for &e in &made {
            if self.elements[e].pre_step_changed(t, tol, actions) {
                self.touch(e);
                any = true;
            }
        }
        self.each_mut().parts[p].made = made;
        any
    }

    /// `read_signals` for the elements of part `p`.
    fn read_signals_of(&mut self, p: usize, t: f64, stats: &mut RunStats) -> (bool, bool, bool) {
        let (mut switched, mut value_changed, mut restamped) = (false, false, false);
        let readers = std::mem::take(&mut self.each_mut().parts[p].signal_readers);
        for &i in &readers {
            let e = &mut self.elements[i];
            match e.read_signals(&self.controls.values) {
                SignalResponse::Unchanged => {}
                SignalResponse::ValueChanged => value_changed = true,
                SignalResponse::Restamped => {
                    value_changed = true;
                    restamped = true;
                    self.touch(i);
                }
                SignalResponse::Fired => {
                    switched = true;
                    self.acted_in(i);
                }
                SignalResponse::Switched(action) => {
                    switched = true;
                    let name = e.name().to_string();
                    push_event(stats, t, &name, action);
                    self.touch(i);
                }
            }
        }
        self.each_mut().parts[p].signal_readers = readers;
        (switched, value_changed, restamped)
    }

    /// `extend_damping` for the gaps of part `p`.
    fn extend_damping_of(&mut self, p: usize, t0: f64, x: &[f64]) {
        if self.damp_watch.is_empty() {
            return;
        }
        let damping = self.damping_of(p, t0);
        let mut extend = false;
        let mut watch = std::mem::take(&mut self.damp_watch);
        let mut capped = Vec::new();
        let range = self.layout.parts[p].elements.clone();
        watch.retain_mut(|w| {
            if !range.contains(&w.element) {
                return true;
            }
            let e = &self.elements[w.element];
            if e.conducting() != Some(true) {
                return false;
            }
            let v = self.layout.with(w.element, x, |x| e.gap_voltage(x));
            let fast = w.last.abs() - v.abs() > 0.5 * v.abs()
                && v.abs() > DAMPING_FLOOR * e.sparkover_voltage();
            w.last = v;
            if damping {
                return true;
            }
            if !fast {
                return false;
            }
            if w.extensions == MAX_DAMPING_EXTENSIONS {
                capped.push(w.element);
                return false;
            }
            w.extensions += 1;
            extend = true;
            true
        });
        self.damp_watch = watch;
        for e in capped {
            match self.damp_capped.iter_mut().find(|(i, _)| *i == e) {
                Some((_, n)) => *n += 1,
                None => self.damp_capped.push((e, 1)),
            }
        }
        if extend {
            let h = self.h;
            let state = &mut self.each_mut().parts[p];
            state.damp_until = state.damp_until.max(t0 + h);
        }
    }

    /// `settle` for the diodes of part `p`.
    #[allow(clippy::too_many_arguments)]
    fn settle_of(
        &mut self,
        p: usize,
        matrix: &mut Matrix,
        probe: &Stage,
        t: f64,
        w: &mut Work,
        tally: &mut Tally,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let start = self.diode_states_of(p);
        let n = start.len();
        let limit = 20 + 2 * n as u64;
        let mut visited = vec![start.clone()];
        let mut changed = vec![false; n];
        let mut single = false;
        let mut resolves = 0;
        let t_probe = t + 1.0 / probe.alpha;
        let unknowns = self.layout.parts[p].unknowns.clone();
        loop {
            self.refresh_of(p, matrix, probe.alpha, t, tally)?;
            self.port_currents_of(p, probe, w);
            {
                let each = self.each.as_ref().expect("switching steps part by part");
                let state = &each.parts[p];
                let part = &self.layout.parts[p];
                let other = probe.alpha != self.alpha_regular && !self.layout.links.is_empty();
                let mut run = PartRun {
                    part,
                    elements: &mut self.elements[part.elements.clone()],
                    lu: &mut matrix.lu.parts[p],
                    version: &mut self.versions[p],
                    boundary: if other {
                        &state.boundary_other.1
                    } else {
                        &self.boundary_regular[p]
                    },
                    alpha_regular: self.alpha_regular,
                };
                let (b, x) = (&mut w.b[unknowns.clone()], &mut w.x[unknowns.clone()]);
                tally.part_solves += 1;
                if let Err(e) = run.stage(probe, t_probe, &w.port_b, b, x, &mut tally.counts) {
                    return Err(self.part_error(p, e, t_probe));
                }
            }
            resolves += 1;
            let tol = self.tolerance_of(p, &w.x, matrix);
            let diodes = &self.each().parts[p].diodes;
            let bad: Vec<usize> = (0..n)
                .filter(|&k| self.inconsistent(diodes[k], &w.x, &tol))
                .collect();
            if bad.is_empty() {
                stats.resolves += resolves;
                stats.max_resolves_per_step = stats.max_resolves_per_step.max(resolves);
                return Ok(());
            }
            if resolves >= limit {
                return Err(self.not_settled_of(p, t, &changed, &bad, resolves));
            }
            let flips: Vec<usize> = if single { vec![bad[0]] } else { bad.clone() };
            for &k in &flips {
                let e = self.each().parts[p].diodes[k];
                self.elements[e].flip();
                self.touch(e);
            }
            let mut state = self.diode_states_of(p);
            if visited.contains(&state) {
                if single {
                    return Err(self.not_settled_of(p, t, &changed, &bad, resolves));
                }
                for &k in &flips[1..] {
                    let e = self.each().parts[p].diodes[k];
                    self.elements[e].flip();
                    self.touch(e);
                }
                single = true;
                stats.cycle_fallbacks += 1;
                state = self.diode_states_of(p);
                if visited.contains(&state) {
                    return Err(self.not_settled_of(p, t, &changed, &bad, resolves));
                }
            }
            for (k, (now, before)) in state.iter().zip(&start).enumerate() {
                changed[k] |= now != before;
            }
            changed[bad[0]] = true;
            visited.push(state);
        }
    }

    /// `not_settled` for the diodes of part `p`.
    fn not_settled_of(
        &self,
        p: usize,
        t: f64,
        changed: &[bool],
        bad: &[usize],
        resolves: u64,
    ) -> SimError {
        let diodes = &self.each().parts[p].diodes;
        let components = (0..changed.len())
            .filter(|k| changed[*k] || bad.contains(k))
            .map(|k| self.elements[diodes[k]].name().to_string())
            .collect();
        SimError::SwitchingNotSettled {
            time_s: t,
            components,
            resolves,
        }
    }

    /// `diode_events` for the diodes of part `p`.
    fn diode_events_of(
        &mut self,
        p: usize,
        t: f64,
        start: &[i8],
        current: &[f64],
        stats: &mut RunStats,
    ) {
        let end = self.diode_states_of(p);
        let mut damp = false;
        for (k, (&now, &before)) in end.iter().zip(start).enumerate() {
            if now == before {
                continue;
            }
            let i = self.each().parts[p].diodes[k];
            let e = &self.elements[i];
            if before != 0 {
                push_event(stats, t, e.name(), SwitchAction::Open(current[k]));
            }
            if now != 0 {
                push_event(stats, t, e.name(), SwitchAction::Close);
                if e.damps_after_closing() {
                    damp = true;
                    let v = e.sparkover_voltage();
                    self.damp_watch.retain(|w| w.element != i);
                    self.damp_watch.push(DampWatch {
                        element: i,
                        last: v,
                        extensions: 0,
                    });
                }
            }
        }
        if damp {
            let h = self.h;
            let state = &mut self.each_mut().parts[p];
            state.damp_until = state.damp_until.max(t + h);
        }
    }

    /// True when an element of part `p` would switch on the control signals
    /// previewed at time `t` (`would_switch_at`). The preview of a time is
    /// kept for the other parts of the step.
    fn would_switch_of(&self, p: usize, t: f64, w: &mut Work) -> bool {
        if w.preview_time.to_bits() != t.to_bits() {
            self.controls
                .preview_with_overrides(t, &mut w.preview, &w.overrides);
            w.preview_time = t;
        }
        self.each().parts[p]
            .signal_readers
            .iter()
            .any(|&i| self.elements[i].would_switch(&w.preview))
    }

    /// `next_scheduled` for part `p`.
    fn next_scheduled_of(
        &mut self,
        p: usize,
        ta: f64,
        t1: f64,
        min_part: f64,
        w: &mut Work,
    ) -> Option<Scheduled> {
        let state = &mut self.each_mut().parts[p];
        while state
            .action_times
            .get(state.next_action)
            .is_some_and(|&t| t <= ta + min_part)
        {
            state.next_action += 1;
        }
        let mut at = state
            .action_times
            .get(state.next_action)
            .copied()
            .filter(|&t| t < t1 - min_part);
        let mut gate = None;
        if !self.each().parts[p].signal_readers.is_empty() && !self.controls.is_empty() {
            let mut end = at.unwrap_or(t1);
            let mut switches = self.would_switch_of(p, end, w);
            if !switches && self.controls.has_vertices() {
                self.controls.vertices(ta, end, &mut w.vertices);
                for k in 0..w.vertices.len() {
                    let v = w.vertices[k];
                    if self.would_switch_of(p, v, w) {
                        end = v;
                        switches = true;
                        break;
                    }
                }
            }
            if switches {
                let (mut lo, mut hi) = (ta, end);
                for _ in 0..40 {
                    let mid = 0.5 * (lo + hi);
                    if self.would_switch_of(p, mid, w) {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                if hi < t1 - min_part {
                    gate = Some(hi);
                    at = Some(if hi <= ta + min_part { ta } else { hi });
                }
            }
        }
        at.map(|at| Scheduled { at, gate })
    }

    /// `act` for part `p`.
    #[allow(clippy::too_many_arguments)]
    fn act_of(
        &mut self,
        p: usize,
        t: f64,
        t1: f64,
        theta_max: Option<f64>,
        gate: Option<f64>,
        probe: &Stage,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        steady: &mut Option<Steady>,
        tally: &mut Tally,
        stats: &mut RunStats,
    ) -> Result<GridPoint, SimError> {
        let timed = std::mem::take(&mut self.each_mut().parts[p].timed);
        for &i in &timed {
            self.elements[i].set_time(t);
        }
        self.each_mut().parts[p].timed = timed;
        let start = self.diode_states_of(p);
        let start_current = self.diode_currents_of(p, &w.x);
        {
            let state = &mut self.each_mut().parts[p];
            if state.instant_time != t {
                state.instant_time = t;
                state.instant_states.clone_from(&start);
            }
        }
        let mut changed = false;
        // What touched the zones since the last action (the diodes settled
        // after it) is not an action now.
        self.acted.fill(false);
        let mut reversed = Vec::new();
        if let Some(max) = theta_max {
            for n in 0..self.located.len() {
                let (function, theta) = self.located[n];
                if theta <= max {
                    let state = &self.each().parts[p];
                    let (i, k) = state.crossings.function(function);
                    let is_diode = if let Some(d) = state.diodes.iter().position(|&d| d == i) {
                        if start[d] != 0 {
                            reversed.push(d);
                        }
                        changed = true;
                        true
                    } else {
                        false
                    };
                    let before = w.actions.len();
                    self.elements[i].take_event(k, &mut w.actions);
                    if is_diode || w.actions.len() > before {
                        self.touch(i);
                    }
                }
            }
        }
        self.located.clear();
        let tol = self.min_part(t);
        changed |= self.pre_step_of(p, t, tol, &mut w.actions);
        for (name, action) in w.actions.drain(..) {
            changed = true;
            push_event(stats, t, &name, action);
        }
        if let Some(tg) = gate {
            if w.preview_time.to_bits() != tg.to_bits() {
                self.controls
                    .preview_with_overrides(tg, &mut w.preview, &w.overrides);
                w.preview_time = tg;
            }
            let n = self.each().parts[p].signal_readers.len();
            for k in 0..n {
                let i = self.each().parts[p].signal_readers[k];
                let e = &mut self.elements[i];
                if !e.would_switch(&w.preview) {
                    continue;
                }
                match e.read_signals(&w.preview) {
                    SignalResponse::Switched(action) => {
                        changed = true;
                        let name = e.name().to_string();
                        push_event(stats, t, &name, action);
                        self.touch(i);
                    }
                    SignalResponse::Fired => {
                        changed = true;
                        self.acted_in(i);
                    }
                    SignalResponse::ValueChanged => {
                        self.each_mut().parts[p].crossings.start_valid = false
                    }
                    SignalResponse::Restamped => {
                        self.each_mut().parts[p].crossings.start_valid = false;
                        self.touch(i);
                    }
                    SignalResponse::Unchanged => {}
                }
            }
        }
        let mut out = GridPoint {
            changed,
            ..GridPoint::default()
        };
        if changed {
            self.each_mut().parts[p].crossings.start_valid = false;
            stats.instants_within_steps += 1;
            self.after_action_of(p);
            if let Some(s) = steady.as_mut() {
                s.active = false;
            }
        }
        if changed && !start.is_empty() {
            self.use_alpha_of(p, probe.alpha, stages)?;
            if self.each().parts[p].stage_history {
                self.begin_part_of(p, t, t1, true);
            }
            self.settle_of(p, matrix, probe, t, w, tally, stats)?;
            out.fresh = true;
            self.diode_events_of(p, t, &start, &start_current, stats);
            let now = self.diode_states_of(p);
            out.opened_at_zero = reversed.iter().any(|&k| now[k] == 0);
            let state = &self.each().parts[p];
            let names: Vec<&str> = state
                .diodes
                .iter()
                .map(|&i| self.elements[i].name())
                .collect();
            cancel_reversals(stats, t, &names, &state.instant_states, &now);
        }
        Ok(out)
    }

    /// The step of part `p` with switching instants within it
    /// (`step_split`).
    #[allow(clippy::too_many_arguments)]
    fn split_of(
        &mut self,
        p: usize,
        step: u64,
        point: GridPoint,
        stages: &Stages,
        matrix: &mut Matrix,
        w: &mut Work,
        steady: &mut Option<Steady>,
        tally: &mut Tally,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let h = self.h;
        let t0 = step as f64 * h;
        let t1 = (step + 1) as f64 * h;
        let min_part = self.min_part(t1);
        let probe_at = |t: f64| {
            if t == t0 {
                stages.probe
            } else {
                stages.probe_of_part(((t1 - t) / h).max(SAFE_PART))
            }
        };
        let mut after_action = point.changed;
        let mut opened_at_zero = point.opened_at_zero;
        let mut dirty = point.changed && !point.fresh;
        let limit = self.each().parts[p].instant_limit;
        let stage_history = self.each().parts[p].stage_history;
        let has_crossings = !self.each().parts[p].crossings.is_empty();
        let mut instants = 0;
        let mut ta = t0;
        loop {
            let placing = instants < limit;
            let mut te = t1;
            let mut gate = None;
            if placing {
                if let Some(s) = self.next_scheduled_of(p, ta, t1, min_part, w) {
                    if s.at <= ta {
                        let probe = probe_at(ta);
                        let r = self.act_of(
                            p, ta, t1, None, s.gate, &probe, stages, matrix, w, steady, tally,
                            stats,
                        )?;
                        instants += 1;
                        after_action |= r.changed;
                        opened_at_zero |= r.opened_at_zero;
                        if r.changed {
                            dirty = !r.fresh;
                        }
                        continue;
                    }
                    te = s.at;
                    gate = s.gate;
                }
            } else if instants == limit {
                // Counted once per step (`step_each`), as over the circuit.
                tally.limit = true;
                instants += 1;
            }
            let whole = ta == t0 && te == t1;
            let length = te - ta;
            let kind = self.kind_of(p, ta, after_action, opened_at_zero);
            let part = stages.part(kind, if whole { 1.0 } else { length / h });
            if !whole {
                tally.split = true;
            }
            if !whole || (stage_history && instants > 0) {
                self.begin_part_of(p, ta, te, te == t1);
            }
            self.matrix_of(p, matrix, part.alpha(), dirty, ta, stages, tally)?;
            dirty = false;
            let locate = placing && has_crossings;
            let stages_now = part.stages();
            let save = locate
                && (stage_history || stages_now[..stages_now.len() - 1].iter().any(|s| s.commit));
            if save {
                self.save_of(p, false);
            }
            let stop = 1.0 - min_part / length;
            let found = self.attempt_of(
                p,
                matrix,
                stages_now,
                ta,
                te,
                t1,
                locate,
                !after_action,
                Some(stop),
                w,
                tally,
            )?;
            match found {
                Some(theta) if theta < stop => {
                    if save {
                        self.save_of(p, true);
                    }
                    let mut t_star = ta;
                    if theta * length > min_part {
                        t_star = ta + theta * length;
                        tally.split = true;
                        let first = stages.part(kind, (t_star - ta) / h);
                        self.begin_part_of(p, ta, t_star, false);
                        self.matrix_of(p, matrix, first.alpha(), false, ta, stages, tally)?;
                        self.attempt_of(
                            p,
                            matrix,
                            first.stages(),
                            ta,
                            t_star,
                            t1,
                            false,
                            false,
                            None,
                            w,
                            tally,
                        )?;
                        after_action = false;
                        opened_at_zero = false;
                    }
                    let theta_max = theta + min_part / length;
                    let probe = probe_at(t_star);
                    let r = self.act_of(
                        p,
                        t_star,
                        t1,
                        Some(theta_max),
                        None,
                        &probe,
                        stages,
                        matrix,
                        w,
                        steady,
                        tally,
                        stats,
                    )?;
                    instants += 1;
                    after_action |= r.changed;
                    opened_at_zero |= r.opened_at_zero;
                    if r.changed {
                        dirty = !r.fresh;
                    }
                    ta = t_star;
                }
                _ => {
                    if te == t1 {
                        break;
                    }
                    let probe = probe_at(te);
                    let r = self.act_of(
                        p,
                        te,
                        t1,
                        found.map(|_| 1.0),
                        gate,
                        &probe,
                        stages,
                        matrix,
                        w,
                        steady,
                        tally,
                        stats,
                    )?;
                    instants += 1;
                    after_action = r.changed;
                    opened_at_zero = r.opened_at_zero;
                    if r.changed {
                        dirty = !r.fresh;
                    }
                    ta = te;
                }
            }
        }
        Ok(())
    }
}
