//! Lines with travelling waves: the constant-parameter (Bergeron) line of
//! three phases or N conductors.

use std::cell::Cell;
use std::collections::VecDeque;

use openkeito_model::{LineModes, TRAVEL_TIME_TOLERANCE};

use super::{
    add, both_rhs, inject, phasor, stamp_conductance_matrix, volt, Element, LinkEnds, Mat, Node,
    Stage,
};
use crate::linalg::{Complex64, Stamp};
use crate::sim::Stages;

/// One mode: a lossless line with characteristic impedance Zc and travel
/// time tau, with R/4 at each end and R/2 in the middle.
#[derive(Debug, Clone, Copy)]
struct Mode {
    /// Zc + R/4: what an end looks like to its node.
    z: f64,
    /// (Zc - R/4) / (Zc + R/4).
    rho: f64,
    /// Travel time in seconds.
    tau: f64,
}

/// A travel time in time steps.
#[derive(Debug, Clone, Copy)]
enum Delay {
    /// A whole number of steps: the history is read at the same place in a
    /// step as the stage being solved, without interpolation.
    Whole(i64),
    Fraction(f64),
}

/// How a travel time of d steps that is not a whole number is read: the
/// values at the place of the stage being solved in the steps `nearest`,
/// `nearest + 1`, ... back (`count` of them), weighted by the Lagrange
/// polynomial through them at d. Four steps (a cubic, d in the middle
/// interval) from d = 2 on, two (a straight line) below.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Taps {
    nearest: i64,
    count: usize,
    weights: [f64; 4],
}

impl Taps {
    fn of(d: f64) -> Taps {
        let k = d.floor() as i64;
        let (nearest, count) = if k >= 2 { (k - 1, 4) } else { (1, 2) };
        let mut weights = [0.0; 4];
        for (i, w) in weights.iter_mut().enumerate().take(count) {
            let b = (nearest + i as i64) as f64;
            *w = (0..count)
                .filter(|&j| j != i)
                .map(|j| (nearest + j as i64) as f64)
                .fold(1.0, |w, c| w * (d - c) / (b - c));
        }
        Taps {
            nearest,
            count,
            weights,
        }
    }

    /// The straight line between the same place of the two steps around d
    /// back (one and two steps below d = 2): what the trapezoidal rule reads
    /// after `LOCK_ACTIONS` actions.
    fn straight(d: f64) -> Taps {
        let k = (d.floor() as i64).max(1);
        let u = d - k as f64;
        Taps {
            nearest: k,
            count: 2,
            weights: [1.0 - u, u, 0.0, 0.0],
        }
    }

    /// The step furthest back.
    fn furthest(&self) -> i64 {
        self.nearest + self.count as i64 - 1
    }
}

/// The values of every mode at both ends: `[end][mode]`.
pub(super) type Waves<const M: usize> = [[f64; M]; 2];

/// What both ends sent into the line at one instant: a = v + rho z i of
/// every mode (v the mode voltage at the end, i the mode current into the
/// line), from the solution of a stage.
#[derive(Debug, Clone, Copy)]
struct Sample<const M: usize> {
    /// Place in its time step, in (0, 1]; 1 is the grid point at its end.
    fraction: f64,
    a: Waves<M>,
    /// 0 for the solution of a stage. The second sample at the place of a
    /// switching action (the value just after it, a mark) has a bit for
    /// every end whose part the action took effect in (bit e for end e):
    /// only these ends see it.
    marks: u8,
    /// A bit for every end whose part took a switching action between the
    /// sample before this one and this one (marked or not): the readings
    /// of that end through the step of this sample do not use the cubic
    /// (`BergeronLine::look`).
    acts: u8,
    /// The solution of a stage that ends a step of the method
    /// (`Stage::commit`: the end of a regular step, of a part of a split
    /// step or of a half step), and t = 0: the end of a cell of
    /// `LineConst::remap`. False for a mark.
    ends: bool,
}

impl<const M: usize> Sample<M> {
    /// True when the readings of the ends in `ends` (bits as in `marks`)
    /// see this sample.
    #[inline(always)]
    fn seen_by(&self, ends: u8) -> bool {
        self.marks == 0 || self.marks & ends != 0
    }
}

/// Both ends, as bits of `Sample::marks`.
const BOTH_ENDS: u8 = 0b11;

/// After this many actions in the parts of its two ends together, a line
/// reads every delayed value in one way for the rest of the run. Each
/// action makes both ends read the old way (the straight line between
/// neighbouring samples, as up to 0.24.1) through the steps around it
/// (`BergeronLine::look`); a reading that changes between two ways again
/// and again makes a passive circuit grow, at a period of about 10 to 20
/// steps even when both ends change together (docs/numerical-method.md,
/// "Actions"), and a few changes do not. The way after the lock
/// (`LineConst::waves_in`): under 2S-DIRK the remap of the cells
/// (`LineConst::remap`) for a line that `LineConst::remap` allows, under
/// the trapezoidal rule the straight line between the same place of two
/// steps (`Taps::straight`) for a travel time that is not a whole number of
/// steps, and the old way otherwise (docs/adr/0007).
const LOCK_ACTIONS: u32 = 8;

/// The weight of the second stage of 2S-DIRK in its quadrature (b of the
/// method is (1 - gamma, gamma)): `LineConst::remap` reads a cell of two
/// stages so where a cell of one stage reads it.
const GAMMA: f64 = 1.0 - std::f64::consts::FRAC_1_SQRT_2;

/// What stage `rank` of a cell of two stages, `length` long, reads from a cell of
/// two stages `of` long, whose values are `values`: their mean by the weights b of
/// the method, and of the distance of its own value from it the share
/// `length / of`, at most all of it. A wave that rises over the long cell rises
/// over a part of it in proportion. With the whole distance every part of the long
/// cell would see the wave jump as over all of it however short it is, and a diode
/// at the end of the line would switch in every part, down to the shortest (#438).
/// The mean is the projection onto equal values that is orthogonal in the inner
/// product of the energy bound, so any share from 0 to 1 keeps the bound
/// (docs/numerical-method.md, "Remap after the lock").
#[inline(always)]
fn stage_of_part(values: [f64; 2], rank: usize, length: f64, of: f64) -> f64 {
    let share = length / of;
    // Cells of one length, but for the rounding of their ends.
    if share >= 1.0 - 1e-9 {
        return values[rank];
    }
    let mean = (1.0 - GAMMA) * values[0] + GAMMA * values[1];
    mean + share * (values[rank] - mean)
}

/// The cell that a stage reads by `LineConst::remap`: the step of the
/// method that the stage belongs to, from `t0` to `t1` (in steps from
/// t = 0), the number of the stage in it, and the number of its stages
/// (1: a half step of backward Euler; 2: a regular step or a part).
#[derive(Debug, Clone, Copy)]
struct ReadCell {
    t0: f64,
    t1: f64,
    role: usize,
    stages: usize,
}

/// Where a value of the history is found.
#[derive(Debug, Clone, Copy)]
enum Reading {
    /// Before t = 0, at this time in seconds.
    Before(f64),
    /// The sample of this number.
    At(u64),
    /// Between the samples of these numbers, with this weight of the second.
    Between(u64, u64, f64),
}

/// How a mode reads the value of an end (`BergeronLine::look`).
#[derive(Debug, Clone, Copy)]
enum Look {
    /// One travel time back.
    Old(Reading),
    /// At the same place in the steps of `Taps`.
    Taps([Reading; 4]),
    /// At the same place in the two steps of `Taps::straight`
    /// (`LineConst::straight`).
    Straight([Reading; 4]),
}

/// What is still to do about a switching action.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    None,
    /// An action took effect at the present time and no stage has been
    /// solved since: the next sample is of the circuit after it, and the
    /// ends of these bits (`Sample::marks`) get a mark.
    Taken(u8),
    /// The sample of the value just after the action has this number and
    /// place (in steps from t = 0), and holds the value of the first
    /// solution after the action, which lies at the second place. The third is
    /// the place that this solution was solved for (`History::solved_for`).
    Sampled(u64, f64, f64, f64),
}

/// The history term of the stage that was solved last, so that the right-hand
/// side, the recorded currents and `advance` compute it once.
#[derive(Debug, Clone, Copy)]
struct Cached<const M: usize> {
    alpha: u64,
    fraction: u64,
    /// E of every mode at both ends.
    e: Waves<M>,
    /// The known currents out of the line, `[end][conductor]`: W^T (E / z).
    j: Waves<M>,
}

/// Line of n conductors (n <= M; three phases are n = M = 3) with
/// distributed constant parameters [Dommel 1969].
///
/// Each mode k of `w` (v_mode = W v_phase, i_phase = W^T i_mode) is two
/// lossless half lines with R/4, R/2 and R/4 in series at the ends and in the
/// middle. Eliminating the middle gives, for the end `e` with the other end
/// `o` (currents into the line),
///
/// ```text
/// i_e(t) = (v_e(t) - E_e(t)) / z
/// E_e(t) = (1 + rho)/2 a_o(t - tau) + (1 - rho)/2 a_e(t - tau)
/// a(t)   = v(t) + rho z i(t) = (1 + rho) v(t) - rho E(t)
/// ```
///
/// with z = Zc + R/4 and rho = (Zc - R/4)/z. To the circuit an end is the
/// conductance matrix G = W^T diag(1/z) W from its nodes to gnd and the
/// current W^T (E/z) out of the line, which is known: it is at least one time
/// step old. The matrix does not depend on the stage and has no entries
/// between the two ends.
///
/// History: `a` of both ends is kept from the solution of every stage (the
/// grid points and the stages between them), and read by linear
/// interpolation between the two neighbouring samples. A travel time of a
/// whole number of steps reads the sample of the same stage of an earlier
/// step, which exists when that step had the same stages: no interpolation.
/// Before t = 0 the history is zero, or the sine of the steady state.
///
/// Ends solved apart (`LinkEnds`): E_e(t) reads both ends one travel time
/// back, which lies at or before the start of the step when the travel
/// time is longer than one step. The parts at the two ends can then solve
/// a step each on its own, with its own switching instants: each end keeps
/// its own history, and the reading interpolates in each at the same time.
pub(crate) struct BergeronLine<const M: usize = 3> {
    name: String,
    /// What does not change while the line runs (set by `new` and
    /// `prepare`).
    c: LineConst<M>,
    /// The history of both ends; when the ends are solved apart, that of
    /// end 0 (`Apart::hist` is that of end 1).
    hist: History<M>,
    /// The history terms of the regular stages of the present step, computed
    /// when the step before it ended. Every stage reads at or before the
    /// start of its step, so they are known then; the places they read are
    /// neighbours in the history, which is read once per step this way and
    /// not once per stage with everything else of the circuit in between.
    ahead: [Option<Cached<M>>; 2],
    cache: Cell<Option<Cached<M>>>,
    /// What a line whose ends are solved apart keeps besides: created upfront
    /// by `LinkEnds::split` (pinned) or on demand by `ends_apart` /
    /// `end_alone`, and dropped again once both ends have advanced together
    /// for long enough that their histories match (`record_both_apart`).
    /// `None` otherwise so that whole-circuit steps keep one history. The
    /// functions that a line solved whole runs in every step are those it had
    /// before the ends could be solved apart: the per-end ones are kept apart
    /// from them, as sharing them slowed every Bergeron line by 40 %
    /// (`bergeron_ring_per_step`).
    apart: Option<Box<Apart<M>>>,
}

/// The parts of a line that do not change while it runs, and the functions
/// that read its history from them: read by both ends of a line whose ends
/// are solved apart while each writes its own state.
pub(crate) struct LineConst<const M: usize> {
    /// The number of conductors and of modes; the arrays hold M, of which
    /// the first n are used.
    n: usize,
    ends: [[Node; M]; 2],
    /// Rows: the modes.
    w: Mat<M>,
    modes: [Mode; M],
    /// W^T diag(1/z) W.
    g: Mat<M>,
    /// The time step, from `prepare`.
    step_s: f64,
    /// The method is the trapezoidal rule (from `prepare`).
    trapezoidal: bool,
    delay: [Delay; M],
    /// How a travel time that is not a whole number of steps is read.
    taps: [Taps; M],
    /// How the trapezoidal rule reads it after `LOCK_ACTIONS` actions.
    straight: [Taps; M],
    /// Under 2S-DIRK the line reads by `remap` after `LOCK_ACTIONS`
    /// actions: a `bergeron_line`, and the delays of a
    /// `frequency_dependent_line` whose Yc and P have no poles (a pure
    /// delay; `FdLink`). Not the delays of a line whose P is convolved per
    /// stage (poles), which grew with the remap (docs/adr/0007).
    remap: bool,
    /// Time steps to keep behind the present one.
    keep: u64,
    /// The steady state before t = 0: its angular frequency and the phasors
    /// (rms) of `a`.
    steady: Option<(f64, [[Complex64; M]; 2])>,
    /// The stages of a regular step, and for each of them where every mode
    /// reads, in steps from the start of the present step and a fraction in
    /// [0, 1): these do not change during a run.
    regular: [Option<Stage>; 2],
    places: [[(i64, f64); M]; 2],
    /// The first mode with the same travel time as mode k (k itself when
    /// there is none before it): they read at the same place.
    same: [usize; M],
}

/// What a line whose ends are solved apart keeps besides the history of end
/// 0.
struct Apart<const M: usize> {
    /// The history of end 1.
    hist: History<M>,
    /// What each end keeps for itself.
    work: [EndWork<M>; 2],
    /// The history of each end as it was at the start of a step, which the
    /// other end reads during the step: `published[end][q]` for the steps
    /// of parity q. An end brings the copy of the next parity up to date
    /// when it has solved a step (`History::publish`), while the other end
    /// reads the copy of the present one.
    published: [[History<M>; 2]; 2],
    /// The line was taken whole since the copies were last brought up to
    /// date (`ends_apart` does it before it gives out the ends).
    stale: bool,
    /// The history terms of the regular stages of a step, that step, and
    /// (for the terms of one end) the `History::edits` of that end they were
    /// read at. Shared by the two ends when they are solved one at a time,
    /// and then the terms of the histories as they were at the start of the
    /// step: an end whose history changed in the step (an action) reads its
    /// own (`end_history`). With views, each end keeps its own
    /// (`end_terms`).
    terms: RegularTerms<M>,
    end_terms: [EndTerms<M>; 2],
    /// Consecutive complete regular steps pushed identically to both ends via
    /// `record_both_apart`, used to re-merge into a single history.
    synced_steps: u64,
    /// Every stage pushed in the present step via `record_both_apart` was
    /// clean (no pending action, split part, or active undo).
    step_clean: bool,
    /// Explicitly split via `LinkEnds::split`: kept apart without re-merging.
    pinned: bool,
}

/// See `Apart::terms`.
type RegularTerms<const M: usize> = Cell<(u64, u64, [Option<Cached<M>>; 2])>;

/// The terms of one end, on cache lines of their own.
#[repr(align(128))]
struct EndTerms<const M: usize>(RegularTerms<M>);

/// No terms yet.
fn no_terms<const M: usize>() -> RegularTerms<M> {
    Cell::new((u64::MAX, 0, [None; 2]))
}

/// What an end solved apart keeps for itself (on cache lines of its own:
/// the other end's thread writes its own beside it).
#[repr(align(128))]
struct EndWork<const M: usize> {
    /// The history term of the stage solved last at the end, with the step
    /// and the `History::edits` of the end.
    end_cache: Cell<Option<(u64, u64, Cached<M>)>>,
    /// The terms of the regular stages that the end read itself while the
    /// terms shared with the other end did not hold for it (its history
    /// changed in the step), for the step and its `edits`.
    own_terms: RegularTerms<M>,
    /// The currents into the line at the end at the grid point it reached
    /// last, per conductor.
    grid_current: [f64; M],
}

impl<const M: usize> EndWork<M> {
    fn new() -> Self {
        EndWork {
            end_cache: Cell::new(None),
            own_terms: no_terms(),
            grid_current: [0.0; M],
        }
    }
}

/// The history term of `stage` of the present step of `end`, whose history
/// is `hists[end]` (`hists` are those of end 0 and end 1), with the caches
/// of the end in `work` and the terms of the regular stages in `terms`:
/// shared by both ends of the line (`shared`), or the end's own.
#[inline(never)]
fn end_history<const M: usize>(
    c: &LineConst<M>,
    work: &EndWork<M>,
    terms: &RegularTerms<M>,
    shared: bool,
    hists: [&History<M>; 2],
    end: usize,
    stage: &Stage,
) -> Cached<M> {
    let h = hists[end];
    if let Some(j) = c.regular_number(h, stage) {
        // The shared terms are those of the start of the step, which an end
        // whose history changed since does not read: it keeps its own.
        let (terms, shared) = if shared && !h.unchanged_in_step() {
            (&work.own_terms, false)
        } else {
            (terms, shared)
        };
        let edits = if shared { 0 } else { h.edits };
        let (step, at, mut read) = terms.get();
        if step == h.step && at == edits {
            if let Some(cached) = read[j] {
                return cached;
            }
        } else {
            read = [None; 2];
        }
        let cached = c.read_apart(hists, stage, Some(j), end);
        read[j] = Some(cached);
        terms.set((h.step, edits, read));
        return cached;
    }
    let key = (stage.alpha.to_bits(), h.place(stage).to_bits());
    if let Some((step, edits, cached)) = work.end_cache.get() {
        if step == h.step && edits == h.edits && (cached.alpha, cached.fraction) == key {
            return cached;
        }
    }
    let cached = c.read_apart(hists, stage, None, end);
    work.end_cache.set(Some((h.step, h.edits, cached)));
    cached
}

/// `BergeronLine::ahead` and `cache`, for end 0 to forget.
type WholeCaches<'a, const M: usize> = (
    &'a mut [Option<Cached<M>>; 2],
    &'a mut Cell<Option<Cached<M>>>,
);

/// One end of a line whose ends are solved apart, for one step (from
/// `LinkEnds::ends_apart`): the end writes its own history and caches, and
/// reads the history of the other end as it was at the start of the step.
/// What one end does therefore changes nothing the other end reads, and the
/// two can be solved on two threads.
pub struct LineEnd<'a, const M: usize> {
    c: &'a LineConst<M>,
    end: usize,
    hist: &'a mut History<M>,
    work: &'a mut EndWork<M>,
    /// The other end's history at the start of the step.
    other: &'a History<M>,
    /// The copy of this end's history for the next step, and its parity
    /// (none when the end reads the other one's own history).
    publish: Option<(&'a mut History<M>, usize)>,
    /// End 0 forgets what the line computed for both ends at once
    /// (`BergeronLine::ahead` and `cache`), which a step solved apart leaves
    /// out of date.
    whole: Option<WholeCaches<'a, M>>,
    /// The terms of the regular stages (`Apart::terms`, or the end's own).
    terms: &'a mut RegularTerms<M>,
}

impl<const M: usize> LineEnd<'_, M> {
    #[inline]
    fn hists(&self) -> [&History<M>; 2] {
        if self.end == 0 {
            [&*self.hist, self.other]
        } else {
            [self.other, &*self.hist]
        }
    }

    #[inline]
    fn history(&self, stage: &Stage) -> Cached<M> {
        // An end solved on its own (no copy to bring up to date) shares the
        // terms of the line with the other end.
        let shared = self.publish.is_none();
        end_history(
            self.c,
            self.work,
            self.terms,
            shared,
            self.hists(),
            self.end,
            stage,
        )
    }

    /// Forgets the history terms of the end at its present place (and, for
    /// end 0, those of the line taken whole).
    #[inline]
    fn forget(&mut self) {
        self.work.end_cache.set(None);
        if let Some((ahead, cache)) = &mut self.whole {
            **ahead = [None; 2];
            cache.set(None);
        }
    }

    /// The currents of `stage` at the end, added to the ports of the end in
    /// `b` (the ports of the line).
    fn rhs(&self, stage: &Stage, b: &mut [f64]) {
        let j = self.history(stage).j[self.end];
        for (node, j) in self.c.ends[self.end].iter().zip(&j).take(self.c.n) {
            inject(b, *node, None, -j);
        }
    }

    /// Takes the solution `x` (at the ports of the line) of `stage` at the
    /// end.
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let end = self.end;
        let c = self.history(stage);
        let v = self.c.mode_voltages(x);
        let mut a = [[0.0; M]; 2];
        for (k, mode) in self.c.modes.iter().enumerate().take(self.c.n) {
            a[end][k] = (1.0 + mode.rho) * v[end][k] - mode.rho * c.e[end][k];
        }
        let n = self.c.n;
        if self.hist.place(stage) >= 1.0 {
            let nodes = &self.c.ends[end];
            let mut i = [0.0; M];
            for (p, i) in i.iter_mut().enumerate().take(n) {
                *i = (1..n).fold(self.c.g[p][0] * volt(x, nodes[0]), |s, q| {
                    s + self.c.g[p][q] * volt(x, nodes[q])
                }) - c.j[end][p];
            }
            self.work.grid_current = i;
        }
        self.hist.push(stage, a, self.c.keep, n);
        self.forget();
    }

    fn begin_part(&mut self, t_start: f64, t_end: f64, ends_at_grid_point: bool) {
        self.hist
            .begin_part(self.c.step_s, t_start, t_end, ends_at_grid_point);
        self.forget();
    }

    fn after_action(&mut self) {
        self.hist.act(1 << self.end);
        self.forget();
    }

    fn save(&mut self) {
        self.hist.save();
    }

    fn restore(&mut self) {
        self.hist.restore();
        self.forget();
    }

    /// Brings the copy of the end's history that the other end reads in the
    /// next step up to date: called when the end has solved its step.
    fn publish(&mut self) {
        if let Some((to, slot)) = &mut self.publish {
            self.hist.publish(to, *slot);
        }
    }

    fn stamp(&self, m: &mut dyn Stamp) {
        for nodes in &self.c.ends {
            stamp_conductance_matrix(m, nodes, &[None; M], &self.c.g, self.c.n);
        }
    }
}

impl<'a, const M: usize> LineEnd<'a, M> {
    /// The end as an `EndView`.
    fn into_view(self) -> EndView<'a> {
        /// `LineEnd<'a, M>` as `LineEnd<'a, N>` when M == N.
        ///
        /// # Safety
        ///
        /// `A` and `B` are one type (`LineEnd<'a, M>` and `LineEnd<'a, N>`
        /// with M == N).
        unsafe fn same<A, B>(a: A) -> B {
            debug_assert_eq!(std::mem::size_of::<A>(), std::mem::size_of::<B>());
            let a = std::mem::ManuallyDrop::new(a);
            // SAFETY: `B` is `A` (the contract of the function), so the bytes
            // of `a` are a valid `B` of the same size and alignment. The
            // copy takes the value over: `a` is not dropped (`ManuallyDrop`)
            // nor used again, so nothing it owns is dropped twice.
            unsafe { std::mem::transmute_copy(&*a) }
        }
        match M {
            // SAFETY: M == 3 in this arm: `LineEnd<'a, M>` is
            // `LineEnd<'a, 3>`.
            3 => EndView::Three(unsafe { same(self) }),
            // SAFETY: M == 6 in this arm.
            6 => EndView::Six(unsafe { same(self) }),
            // SAFETY: M == 12 in this arm.
            12 => EndView::Twelve(unsafe { same(self) }),
            _ => unreachable!("lines have 3, 6 or 12 conductors in their arrays"),
        }
    }
}

/// An end of a line solved apart, for one step (`LineEnd` of the size of
/// the line).
pub enum EndView<'a> {
    Three(LineEnd<'a, 3>),
    Six(LineEnd<'a, 6>),
    Twelve(LineEnd<'a, 12>),
}

macro_rules! on_end {
    ($view:expr, $end:ident => $body:expr) => {
        match $view {
            EndView::Three($end) => $body,
            EndView::Six($end) => $body,
            EndView::Twelve($end) => $body,
        }
    };
}

impl EndView<'_> {
    /// The currents of `stage` at the end, added to the ports of the end in
    /// `b`, the buffer of the ports of the link (`LinkEnds`).
    pub fn rhs(&self, stage: &Stage, b: &mut [f64]) {
        on_end!(self, e => e.rhs(stage, b))
    }
    /// Takes the solution `x` of `stage` at the end (`x` as `b`).
    pub fn advance(&mut self, stage: &Stage, x: &[f64]) {
        on_end!(self, e => e.advance(stage, x))
    }
    /// `Element::begin_part`, `after_action`, `save` and `restore` at the
    /// end.
    pub fn begin_part(&mut self, t_start: f64, t_end: f64, ends_at_grid_point: bool) {
        on_end!(self, e => e.begin_part(t_start, t_end, ends_at_grid_point))
    }
    pub fn after_action(&mut self) {
        on_end!(self, e => e.after_action())
    }
    pub fn save(&mut self) {
        on_end!(self, e => e.save())
    }
    pub fn restore(&mut self) {
        on_end!(self, e => e.restore())
    }
    /// The end has solved its step: the other end reads it in the next one.
    pub fn publish(&mut self) {
        on_end!(self, e => e.publish())
    }
    /// The entries of the line (both ends) in the matrix of the circuit.
    pub fn stamp(&self, m: &mut dyn Stamp) {
        on_end!(self, e => e.stamp(m))
    }
}

/// The samples of a line in the order of time, and the place the solution
/// has come to. A line keeps one; a line whose ends are solved apart keeps
/// one per end, each with the solutions of the part of its end at the
/// places where that part was solved, of which only the values of its own
/// end are read.
#[derive(Clone)]
struct History<const M: usize> {
    /// The samples from t = 0 on, in the order of time. Sample number 0 (of
    /// all, `dropped` counts those removed at the front) is t = 0.
    samples: VecDeque<Sample<M>>,
    dropped: u64,
    /// Number of the first sample of every time step from `first_step` to
    /// the present one; the sample before it is the grid point at the start
    /// of the step.
    first: VecDeque<u64>,
    first_step: u64,
    /// The time step being solved (grid point `step` is its start).
    step: u64,
    action: Action,
    /// The place (in steps from t = 0) of the last mark of each end; minus
    /// infinity before the first.
    last_mark: [f64; 2],
    /// The ends whose part took an action since the last sample, for the
    /// next one (`Sample::acts`).
    acted: u8,
    /// The time step of the last action in the part of each end; minus 1
    /// before the first.
    last_act: [i64; 2],
    /// The number of actions in the part of each end so far.
    actions: [u32; 2],
    /// The cell being solved (`LineConst::remap`): the place (in steps
    /// from t = 0) of the last sample that ends a step of the method
    /// (`Sample::ends`), where it starts, and the number of samples of
    /// stages in it so far (marks left out).
    cell: (f64, usize),
    /// (number of samples, step, `action`, `last_mark`, `acted`,
    /// `last_act`, `actions`, `cell`) stored by `save`.
    saved: Saved,
    /// The samples that the next solution changes (`Action::Sampled`), as `save`
    /// found them: the number of the first, and their values.
    saved_samples: Option<(u64, [Option<Waves<M>>; 2])>,
    /// The time step (s), known once a step is split (`begin_part`).
    step_s: f64,
    /// The part of the present time step being solved, when the step is
    /// split at a switching instant (`begin_part`): its start and its length
    /// as fractions of the time step, and whether it ends at the grid point.
    part: Option<(f64, f64, bool)>,
    /// The places in a time step of the stages of a regular step
    /// (`BergeronLine::regular`).
    places: [Option<f64>; 2],
    /// For every complete time step kept (from `first_step` on), `a` of
    /// both ends at the places of `places` in it, as `at_place` finds them
    /// and `BergeronLine::value_at` reads them, taken when the step was
    /// completed; `None` for a step with a mark. Such a step does not change
    /// afterwards: `restore` removes it, and the samples that `push` and
    /// `BergeronLine::amend_after_action` set again after an action lie in
    /// a step with a mark (the first solution after it is in the step of
    /// the mark). Without a mark every end finds the same samples. The
    /// cubic reading (`BergeronLine::tap_values`), which reads four steps
    /// per stage and mode, takes them from here.
    ///
    /// Kept in a ring indexed by the number of the step (`step & mask`),
    /// with room for every step kept: an entry holds for the steps from
    /// `first_step` to the present one, which `at_places_of` checks.
    at_places: Vec<Option<[Waves<M>; 2]>>,
    /// Beside `at_places` (the same ring): the complete time step is one
    /// cell of two stages (`LineConst::remap`): a regular step of 2S-DIRK
    /// without a mark, whose two samples are its stages and whose grid
    /// point before it ends a cell. Its values at `places` are then those of
    /// its stages, which the remap takes from `at_places` without searching
    /// the samples.
    one_cell: Vec<bool>,
    /// Per copy of the history for the other end (`Apart::published`, by
    /// the parity of the step): the number of the first sample changed since
    /// the copy was last brought up to date.
    changed: [u64; 2],
    /// `actions` at the start of the steps of each parity: the other end
    /// counts them as they were at the start of its step.
    start_actions: [[u32; 2]; 2],
    /// A sample of an earlier step that the second solution after an action
    /// changed during the step: the step, the number of the sample and its
    /// value before. The other end reads that value during the step.
    undone: Option<(u64, u64, Waves<M>)>,
    /// The number of changes to what a reading of earlier times sees (an
    /// action, the samples after it, a restore), and that number when the
    /// present step began: the history terms read before a change do not
    /// hold after it (`end_history`).
    edits: u64,
    start_edits: u64,
}

/// See `History::saved`.
type Saved = (
    u64,
    u64,
    Action,
    [f64; 2],
    u8,
    [i64; 2],
    [u32; 2],
    (f64, usize),
);

/// `History::saved` before anything is saved.
const NOTHING_SAVED: Saved = (
    0,
    0,
    Action::None,
    [f64::NEG_INFINITY; 2],
    0,
    [-1; 2],
    [0; 2],
    (0.0, 0),
);

impl<const M: usize> History<M> {
    fn new() -> Self {
        History {
            samples: VecDeque::new(),
            dropped: 0,
            first: VecDeque::from([1]),
            first_step: 0,
            step: 0,
            action: Action::None,
            last_mark: [f64::NEG_INFINITY; 2],
            acted: 0,
            last_act: [-1; 2],
            actions: [0; 2],
            cell: (0.0, 0),
            saved: NOTHING_SAVED,
            saved_samples: None,
            step_s: 0.0,
            part: None,
            places: [None; 2],
            at_places: Vec::new(),
            one_cell: Vec::new(),
            changed: [0; 2],
            start_actions: [[0; 2]; 2],
            undone: None,
            edits: 0,
            start_edits: 0,
        }
    }

    /// Starts the history at t = 0 with `a`.
    fn begin(&mut self, a: Waves<M>) {
        self.action = Action::None;
        self.samples.clear();
        self.samples.push_back(Sample {
            fraction: 1.0,
            a,
            marks: 0,
            acts: 0,
            ends: true,
        });
        self.dropped = 0;
        self.first.clear();
        self.first.push_back(1);
        self.first_step = 0;
        self.step = 0;
        self.last_mark = [f64::NEG_INFINITY; 2];
        self.acted = 0;
        self.last_act = [-1; 2];
        self.actions = [0; 2];
        self.cell = (0.0, 0);
        self.changed = [0; 2];
        self.start_actions = [[0; 2]; 2];
        self.undone = None;
        self.edits += 1;
        self.start_edits = self.edits;
    }

    /// Nothing changed what a reading of earlier times sees since the
    /// present step began.
    #[inline(always)]
    fn unchanged_in_step(&self) -> bool {
        self.edits == self.start_edits
    }

    /// A switching action took effect at the present time in the parts of
    /// the ends in `ends` (bits as in `Sample::marks`): they get a mark.
    /// True when there is any.
    fn act(&mut self, ends: u8) -> bool {
        self.edits += 1;
        self.acted |= ends;
        for e in 0..2 {
            if ends & (1 << e) != 0 {
                self.last_act[e] = self.step as i64;
                self.actions[e] += 1;
            }
        }
        let marks = ends & BOTH_ENDS;
        if marks == 0 {
            return false;
        }
        self.action = match self.action {
            Action::Taken(before) => Action::Taken(before | marks),
            _ => Action::Taken(marks),
        };
        true
    }

    /// True when a mark that `end` sees lies at a place in [lo, hi) (in
    /// steps from t = 0).
    fn marked_in(&self, lo: f64, hi: f64, end: usize) -> bool {
        if self.last_mark[end] < lo - 1e-9 || self.samples.is_empty() {
            return false;
        }
        let bit = 1 << end;
        let total = self.dropped + self.samples.len() as u64;
        let first = (lo.floor().max(0.0) as u64).max(self.first_step);
        let last = (hi.floor().max(0.0) as u64).min(self.step);
        for step in first..=last {
            let i = (step - self.first_step) as usize;
            let end_of_step = self.first.get(i + 1).copied().unwrap_or(total);
            for number in self.first[i]..end_of_step.min(total) {
                let s = self.sample(number);
                if s.marks & bit != 0 {
                    let t = step as f64 + s.fraction;
                    if lo <= t + 1e-9 && t < hi - 1e-9 {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// True when the part of `end` took an action in one of the time steps
    /// from `first` to `last` (by `Sample::acts`).
    fn acted_in(&self, first: i64, last: i64, end: usize) -> bool {
        if self.last_act[end] < first || self.samples.is_empty() {
            return false;
        }
        let bit = 1 << end;
        let total = self.dropped + self.samples.len() as u64;
        let first = first.max(self.first_step as i64).max(0) as u64;
        let last = last.min(self.step as i64);
        if last < first as i64 {
            return false;
        }
        for step in first..=last as u64 {
            let i = (step - self.first_step) as usize;
            let end_of_step = self.first.get(i + 1).copied().unwrap_or(total);
            if (self.first[i]..end_of_step.min(total)).any(|n| self.sample(n).acts & bit != 0) {
                return true;
            }
        }
        false
    }

    /// True when no mark (of either end) lies at or after the place `from`.
    #[inline(always)]
    fn unmarked_from(&self, from: f64) -> bool {
        self.last_mark[0] < from && self.last_mark[1] < from
    }

    /// Keeps `a` as the value of the solution of `stage`, which is not a
    /// stage of t = 0+. True when it ends the time step.
    #[inline]
    fn push(&mut self, stage: &Stage, a: Waves<M>, keep: u64, n: usize) -> bool {
        let before = self.dropped + self.samples.len() as u64;
        self.changed = self.changed.map(|c| c.min(before));
        let place = self.place(stage);
        let position = self.step as f64 + place;
        match self.action {
            Action::None => {}
            Action::Taken(marks) => {
                // The first solution after an action. The circuit changed at
                // the start of this part, where the last sample (of the
                // solution before the action) lies: a second sample there
                // holds the value just after it, for the ends that got a
                // mark. Their readings up to that place see the old circuit
                // and later ones the new one, so the front of the action is
                // not spread over the stage, and a travel time of whole
                // steps reads it without a step of delay. Until the next
                // solution is known the value is that of this one.
                let total = self.dropped + self.samples.len() as u64;
                let in_step = total > self.first[(self.step - self.first_step) as usize];
                let fraction = if in_step {
                    self.samples.back().map_or(0.0, |s| s.fraction)
                } else {
                    0.0
                };
                self.edits += 1;
                self.samples.push_back(Sample {
                    fraction,
                    a,
                    marks,
                    acts: 0,
                    ends: false,
                });
                let at = self.step as f64 + fraction;
                for (e, last) in self.last_mark.iter_mut().enumerate() {
                    if marks & (1 << e) != 0 {
                        *last = at;
                    }
                }
                self.action =
                    Action::Sampled(total, at, position, self.solved_for(stage, at, position));
            }
            Action::Sampled(number, at, first, solved_for) => {
                // The second solution after the action: the value just
                // after it is on the straight line through the two. A wave
                // that jumps with the action and is then level stays as it
                // is; one that starts to rise from the old value (a source
                // behind an inductance) is taken back to it, to second
                // order.
                self.action = Action::None;
                if number >= self.dropped && position > first && position > solved_for {
                    self.edits += 1;
                    self.changed = self.changed.map(|c| c.min(number));
                    // A sample of an earlier step: the other end reads its
                    // value before during this step.
                    let start = self.first[(self.step - self.first_step) as usize];
                    let kept =
                        matches!(self.undone, Some((s, k, _)) if s == self.step && k == number);
                    if number < start && !kept {
                        let before = self.samples[(number - self.dropped) as usize].a;
                        self.undone = Some((self.step, number, before));
                    }
                    let back = (solved_for - at) / (position - solved_for);
                    let after = &mut self.samples[(number - self.dropped) as usize].a;
                    for end in 0..2 {
                        for k in 0..n {
                            after[end][k] += (after[end][k] - a[end][k]) * back;
                        }
                    }
                }
            }
        }
        self.samples.push_back(Sample {
            fraction: place,
            a,
            marks: 0,
            acts: self.acted,
            ends: stage.commit,
        });
        self.cell = if stage.commit {
            (position, 0)
        } else {
            (self.cell.0, self.cell.1 + 1)
        };
        self.acted = 0;
        if place >= 1.0 {
            // The step is complete; the next one is whole unless
            // `begin_part` says otherwise.
            self.part = None;
            self.step += 1;
            self.start_actions[(self.step % 2) as usize] = self.actions;
            self.start_edits = self.edits;
            self.forget(keep);
            self.first
                .push_back(self.dropped + self.samples.len() as u64);
            let values = self.values_at_places(self.step - 1);
            let one_cell = values.is_some() && self.is_one_cell(self.step - 1);
            let mask = self.at_places.len().wrapping_sub(1);
            if let Some(slot) = self.at_places.get_mut((self.step - 1) as usize & mask) {
                *slot = values;
            }
            if let Some(slot) = self.one_cell.get_mut((self.step - 1) as usize & mask) {
                *slot = one_cell;
            }
            return true;
        }
        false
    }

    /// True when the complete time step `step`, which has no mark, is one
    /// cell of two stages (`one_cell`).
    #[inline(never)]
    fn is_one_cell(&self, step: u64) -> bool {
        let i = (step - self.first_step) as usize;
        let (start, end) = (self.first[i], self.first[i + 1]);
        let (Some(first), Some(1.0)) = (self.places[0], self.places[1]) else {
            return false;
        };
        end == start + 2
            && start > self.dropped
            && self.sample(start - 1).ends
            && !self.sample(start).ends
            && self.sample(start).fraction == first
            && self.sample(start + 1).ends
            && self.sample(start + 1).fraction == 1.0
    }

    /// The ring entry of `at_places` of the time step `step` when that step
    /// is complete, kept and one cell of two stages (`one_cell`).
    #[inline(always)]
    fn one_cell_of(&self, step: u64) -> Option<&[Waves<M>; 2]> {
        let mask = self.at_places.len().wrapping_sub(1);
        if !*self.one_cell.get(step as usize & mask)? {
            return None;
        }
        self.at_places_of(step as i64)
    }

    /// The place that the first solution after an action at `at` was solved for,
    /// in a part that ends at `position`. A part whose matrix is refused is solved
    /// by one stage of backward Euler with the coefficient of a longer part
    /// (`Stages::stiff_part`): what it gives lies as far from the action as that
    /// one is long. Any other first stage reaches `position`.
    fn solved_for(&self, stage: &Stage, at: f64, position: f64) -> f64 {
        if self.part.is_some() && stage.time_fraction == 1.0 && stage.c == 0.0 {
            position.max(at + 1.0 / (stage.alpha * self.step_s))
        } else {
            position
        }
    }

    fn begin_part(&mut self, h: f64, t_start: f64, t_end: f64, ends_at_grid_point: bool) {
        self.step_s = h;
        self.part = Some((
            t_start / h - self.step as f64,
            (t_end - t_start) / h,
            ends_at_grid_point,
        ));
    }

    #[inline(always)]
    fn save(&mut self) {
        self.saved = (
            self.dropped + self.samples.len() as u64,
            self.step,
            self.action,
            self.last_mark,
            self.acted,
            self.last_act,
            self.actions,
            self.cell,
        );
        self.saved_samples = match self.action {
            Action::Sampled(number, ..) if number >= self.dropped => {
                let i = (number - self.dropped) as usize;
                Some((number, [i, i + 1].map(|i| self.samples.get(i).map(|s| s.a))))
            }
            _ => None,
        };
    }

    fn restore(&mut self) {
        let (samples, step, action, last_mark, acted, last_act, actions, cell) = self.saved;
        self.edits += 1;
        self.actions = actions;
        self.cell = cell;
        self.action = action;
        self.last_mark = last_mark;
        self.acted = acted;
        self.last_act = last_act;
        self.samples
            .truncate(samples.saturating_sub(self.dropped) as usize);
        // The solution given up may have been the second one after an action.
        if let Some((number, values)) = self.saved_samples.filter(|s| s.0 >= self.dropped) {
            let from = (number - self.dropped) as usize;
            for (sample, a) in self.samples.range_mut(from..).zip(values) {
                if let Some(a) = a {
                    sample.a = a;
                }
            }
            self.changed = self.changed.map(|c| c.min(number));
        }
        let total = self.dropped + self.samples.len() as u64;
        self.changed = self.changed.map(|c| c.min(total));
        self.step = step;
        self.first
            .truncate((step.saturating_sub(self.first_step) + 1) as usize);
    }

    /// Brings `to`, the copy of this history for the steps of parity `slot`
    /// (`Apart::published`), up to date: the samples changed since it was
    /// last, and the rest of what this history keeps.
    fn publish(&mut self, to: &mut History<M>, slot: usize) {
        let total = self.dropped + self.samples.len() as u64;
        while to.dropped < self.dropped && !to.samples.is_empty() {
            to.samples.pop_front();
            to.dropped += 1;
        }
        let from = if to.dropped == self.dropped {
            let have = to.dropped + to.samples.len() as u64;
            self.changed[slot].max(self.dropped).min(have)
        } else {
            to.samples.clear();
            to.dropped = self.dropped;
            self.dropped
        };
        to.samples.truncate((from - to.dropped) as usize);
        to.samples.extend(
            self.samples
                .range((from - self.dropped) as usize..)
                .copied(),
        );
        // The entries of `first` of the steps complete in both stay.
        while to.first_step < self.first_step && !to.first.is_empty() {
            to.first.pop_front();
            to.first_step += 1;
        }
        if to.first_step == self.first_step {
            let same = to.step.min(self.step).saturating_sub(self.first_step) as usize;
            let same = same.min(to.first.len()).min(self.first.len());
            to.first.truncate(same);
            to.first.extend(self.first.range(same..).copied());
        } else {
            to.first.clone_from(&self.first);
        }
        if to.at_places.len() == self.at_places.len()
            && to.one_cell.len() == self.one_cell.len()
            && to.step <= self.step
        {
            // The values of the steps completed since, capped to the ring
            // length so a reset target slot stays O(ring_len).
            let mask = self.at_places.len().wrapping_sub(1);
            let start_step = to
                .step
                .max(self.step.saturating_sub(self.at_places.len() as u64));
            for step in start_step..self.step {
                let k = step as usize & mask;
                to.at_places[k] = self.at_places[k];
                to.one_cell[k] = self.one_cell[k];
            }
        } else {
            to.at_places.clone_from(&self.at_places);
            to.one_cell.clone_from(&self.one_cell);
        }
        // What the other end reads besides (`LineConst::look`,
        // `tap_values`): not the state of a step being solved.
        to.first_step = self.first_step;
        to.step = self.step;
        to.last_mark = self.last_mark;
        to.last_act = self.last_act;
        to.actions = self.actions;
        to.start_actions = self.start_actions;
        self.changed[slot] = total;
    }

    /// Removes the time steps that no travel time reaches back to.
    #[inline(always)]
    fn forget(&mut self, keep: u64) {
        if self.step <= self.first_step + keep {
            return;
        }
        let first_step = self.step - keep;
        // The grid point at the start of the first step kept stays.
        let first_sample = self.first[(first_step - self.first_step) as usize] - 1;
        while self.dropped < first_sample {
            self.samples.pop_front();
            self.dropped += 1;
        }
        while self.first_step < first_step {
            self.first.pop_front();
            self.first_step += 1;
        }
    }

    /// The place of `stage` in the present time step, in (0, 1]: its
    /// `time_fraction`, which is a fraction of the part being solved when
    /// the step is split.
    #[inline(always)]
    fn place(&self, stage: &Stage) -> f64 {
        match self.part {
            None => stage.time_fraction,
            Some((_, _, true)) if stage.time_fraction >= 1.0 => 1.0,
            // Below 1: only the grid point ends the step.
            Some((start, length, _)) => {
                (start + length * stage.time_fraction).min(1.0 - f64::EPSILON)
            }
        }
    }

    /// Where the history holds the place `fraction` in [0, 1) of the time
    /// step `step` >= 0, which lies at or before the start of the present
    /// step, for the ends `ends` (bits as in `Sample::marks`: the marks of
    /// other ends are passed over).
    #[inline(always)]
    fn find(&self, step: u64, fraction: f64, ends: u8) -> Reading {
        debug_assert!(step < self.step || (step == self.step && fraction == 0.0));
        if self.samples.is_empty() {
            return Reading::Before(0.0);
        }
        if step > self.step || step < self.first_step {
            // Not reached: the travel time is at least one step, and the
            // steps it reaches back are kept.
            return Reading::At(self.dropped + self.samples.len() as u64 - 1);
        }
        let start = self.first[(step - self.first_step) as usize];
        let mut before = start - 1;
        if fraction == 0.0 || step == self.step {
            // The grid point at the start of the step. After an action
            // there, the value after it (the first sample of the step, at
            // 0): what the grid point sent on is what the circuit was from
            // then on.
            let after = start < self.dropped + self.samples.len() as u64 && {
                let s = self.sample(start);
                s.fraction == 0.0 && s.seen_by(ends)
            };
            return Reading::At(if after { start } else { before });
        }
        let end = self.first[(step + 1 - self.first_step) as usize];
        let mut from = 0.0;
        for number in start..end {
            let s = self.sample(number);
            if !s.seen_by(ends) {
                continue;
            }
            let at = s.fraction;
            if fraction <= at {
                // Weights 0 and 1 at a sample: its value to the last bit.
                return Reading::Between(before, number, (fraction - from) / (at - from));
            }
            from = at;
            before = number;
        }
        // Not reached: the last sample of a step is its grid point.
        Reading::At(before)
    }

    #[inline(always)]
    fn sample(&self, number: u64) -> &Sample<M> {
        &self.samples[(number - self.dropped) as usize]
    }

    /// Where the history holds the place `x` in (0, 1] of the complete time
    /// step `step`, for the ends `ends`: at 1 its grid point at the end, the
    /// value before an action there.
    #[inline(always)]
    fn at_place(&self, step: u64, x: f64, ends: u8) -> Reading {
        if x >= 1.0 && step >= self.first_step && step < self.step {
            return Reading::At(self.first[(step + 1 - self.first_step) as usize] - 1);
        }
        self.find(step, x.min(1.0 - f64::EPSILON), ends)
    }

    /// `at_places` of the time step `step`: `None` unless it is complete,
    /// kept and without a mark.
    #[inline(always)]
    fn at_places_of(&self, step: i64) -> Option<&[Waves<M>; 2]> {
        if step < self.first_step as i64 || step >= self.step as i64 {
            return None;
        }
        let mask = self.at_places.len().wrapping_sub(1);
        self.at_places.get(step as usize & mask)?.as_ref()
    }

    /// `at_places` of the complete time step `step`: `a` of both ends at
    /// `places`, unless the step has a mark.
    #[inline(never)]
    fn values_at_places(&self, step: u64) -> Option<[Waves<M>; 2]> {
        let i = (step - self.first_step) as usize;
        let total = self.dropped + self.samples.len() as u64;
        let end_of_step = self.first.get(i + 1).copied().unwrap_or(total);
        if (self.first[i]..end_of_step.min(total)).any(|n| self.sample(n).marks != 0) {
            return None;
        }
        let mut values = [[[0.0; M]; 2]; 2];
        for (v, x) in values.iter_mut().zip(self.places) {
            let Some(x) = x else { continue };
            // As `BergeronLine::value_at` reads them.
            match self.at_place(step, x, BOTH_ENDS) {
                Reading::Before(_) => return None,
                Reading::At(number) => *v = self.sample(number).a,
                Reading::Between(before, after, weight) => {
                    let (p, q) = (self.sample(before), self.sample(after));
                    for end in 0..2 {
                        for k in 0..M {
                            v[end][k] = (1.0 - weight) * p.a[end][k] + weight * q.a[end][k];
                        }
                    }
                }
            }
        }
        Some(values)
    }
}

/// W^T diag(d) W of the first n modes.
pub(super) fn in_phases<T, const M: usize>(w: &Mat<M>, d: [T; M], n: usize) -> [[T; M]; M]
where
    T: crate::linalg::Scalar,
{
    let mut m = [[T::ZERO; M]; M];
    for i in 0..n {
        for j in 0..n {
            for k in 0..n {
                m[i][j] = m[i][j] + d[k].scale(w[k][i] * w[k][j]);
            }
        }
    }
    m
}

impl<const M: usize> LineConst<M> {
    /// The actions of both ends that a reading at the place of `at` (one of
    /// `hists`) counts: those of its own end so far, and those of the other
    /// end, when it has a history of its own, at the start of the step.
    #[inline(always)]
    fn actions_read(hists: [&History<M>; 2], at: &History<M>) -> u32 {
        if std::ptr::eq(hists[0], hists[1]) {
            return hists[0].actions[0] + hists[0].actions[1];
        }
        let own = usize::from(!std::ptr::eq(at, hists[0]));
        let other = 1 - own;
        hists[own].actions[own] + hists[other].start_actions[(at.step % 2) as usize][other]
    }

    /// For the values of end `e` read at the place of `at`: the step at whose
    /// start the other end is read (`History::undone`), when `hists[e]` is
    /// the history of the other end.
    #[inline(always)]
    fn undo(hists: [&History<M>; 2], at: &History<M>, e: usize) -> Option<u64> {
        (!std::ptr::eq(hists[0], hists[1]) && !std::ptr::eq(hists[e], at)).then_some(at.step)
    }

    /// `read` with the ends solved apart, at the place of `end`: each end's
    /// own wave from its own history (`hists`, of end 0 and end 1), at the
    /// same time.
    #[inline(never)]
    fn read_apart(
        &self,
        hists: [&History<M>; 2],
        stage: &Stage,
        regular: Option<usize>,
        end: usize,
    ) -> Cached<M> {
        let at = hists[end];
        let e = self.waves_in(hists, at, stage, regular);
        Cached {
            alpha: stage.alpha.to_bits(),
            fraction: at.place(stage).to_bits(),
            e,
            j: [self.sources(&e[0]), self.sources(&e[1])],
        }
    }

    /// The voltages of the modes at both ends in the solution `x`.
    #[inline(always)]
    fn mode_voltages(&self, x: &[f64]) -> Waves<M> {
        let n = self.n;
        let mut v = [[0.0; M]; 2];
        for (end, nodes) in self.ends.iter().enumerate() {
            let mut phase = [0.0; M];
            for (p, node) in nodes.iter().enumerate().take(n) {
                phase[p] = volt(x, *node);
            }
            for k in 0..n {
                v[end][k] =
                    (1..n).fold(self.w[k][0] * phase[0], |s, p| s + self.w[k][p] * phase[p]);
            }
        }
        v
    }
    /// `a` of mode `k` at both ends at the time `t` < 0.
    pub(super) fn before_start(&self, k: usize, t: f64) -> [f64; 2] {
        match &self.steady {
            Some((omega, a)) => {
                let turn = Complex64::from_polar(std::f64::consts::SQRT_2, omega * t);
                [(a[0][k] * turn).re, (a[1][k] * turn).re]
            }
            None => [0.0; 2],
        }
    }
    /// The place one travel time `delay` before the place `fraction` of a
    /// step: whole steps from the start of that step and a fraction in
    /// [0, 1).
    #[inline(always)]
    fn back(delay: Delay, fraction: f64) -> (i64, f64) {
        let (mut step, mut fraction) = match delay {
            Delay::Whole(n) => (-n, fraction),
            Delay::Fraction(d) => {
                let place = fraction - d;
                let whole = place.floor();
                (whole as i64, place - whole)
            }
        };
        if fraction >= 1.0 {
            step += 1;
            fraction = 0.0;
        }
        (step, fraction)
    }
    /// E of every mode at both ends for `stage` of the present step of
    /// `at` (one of `hists`, the histories of end 0 and end 1, which may be
    /// one). `regular` is the number of the stage in a regular step.
    #[inline(always)]
    fn waves_in(
        &self,
        hists: [&History<M>; 2],
        at: &History<M>,
        stage: &Stage,
        regular: Option<usize>,
    ) -> Waves<M> {
        let mut looks: [Option<[Look; 2]>; M] = [None; M];
        let mut e = [[0.0; M]; 2];
        let cell = self.remap_cell(hists, at, stage, regular);
        for (k, mode) in self.modes.iter().enumerate().take(self.n) {
            if let Some(cell) = cell {
                let a = [
                    self.remap(hists[0], k, 0, cell),
                    self.remap(hists[1], k, 1, cell),
                ];
                let (across, back) = (0.5 * (1.0 + mode.rho), 0.5 * (1.0 - mode.rho));
                e[0][k] = across * a[1] + back * a[0];
                e[1][k] = across * a[0] + back * a[1];
                continue;
            }
            let a = match self.tap_values(hists, at, k, stage, regular) {
                Some(a) => a,
                None => {
                    // A mode read alike (`same`) has its look already: it
                    // did not have `tap_values` either.
                    let look = match looks[self.same[k]] {
                        Some(look) if self.same[k] < k => look,
                        _ => self.look(hists, at, k, stage, regular),
                    };
                    looks[k] = Some(look);
                    [
                        self.value_of(hists[0], k, 0, &look[0], Self::undo(hists, at, 0)),
                        self.value_of(hists[1], k, 1, &look[1], Self::undo(hists, at, 1)),
                    ]
                }
            };
            let (across, back) = (0.5 * (1.0 + mode.rho), 0.5 * (1.0 - mode.rho));
            e[0][k] = across * a[1] + back * a[0];
            e[1][k] = across * a[0] + back * a[1];
        }
        e
    }
    /// The cell of `stage` (`ReadCell`) when the line reads it by `remap`:
    /// under 2S-DIRK, after `LOCK_ACTIONS` actions, in a line that allows it
    /// (`LineConst::remap`). The cell runs from the end of the last step of
    /// the method (`History::cell`) to the end of the step of the method of
    /// the stage: the stage itself when it commits (the end of a regular
    /// step, of a part or of a half step), else the end of its part.
    #[inline(always)]
    fn remap_cell(
        &self,
        hists: [&History<M>; 2],
        at: &History<M>,
        stage: &Stage,
        regular: Option<usize>,
    ) -> Option<ReadCell> {
        if !self.remap
            || self.trapezoidal
            || stage.is_initial()
            || at.samples.is_empty()
            || Self::actions_read(hists, at) < LOCK_ACTIONS
        {
            return None;
        }
        let (start, length) = match at.part {
            Some((start, length, _)) => (start, length),
            None => (0.0, 1.0),
        };
        let t1 = if stage.commit {
            at.step as f64 + at.place(stage)
        } else {
            at.step as f64 + start + length
        };
        let (t0, count) = at.cell;
        let role = regular.unwrap_or(count);
        // A stage that commits as the first of its cell is a cell of one
        // stage (a half step of backward Euler); else of two.
        let stages = if stage.commit && role == 0 { 1 } else { 2 };
        Some(ReadCell {
            t0,
            t1: t1.max(t0 + 1e-12),
            role,
            stages,
        })
    }
    /// `a` of mode `k` at `end` for the stage of `cell`, one travel time
    /// back, by the remap of the cells of `h` (docs/adr/0007): every cell
    /// of the history (a regular step, a part of a split step or a half
    /// step: the samples up to one that ends a step of the method, marks
    /// left out) that overlaps the cell moved back by the travel time,
    /// weighted by the length of the overlap over that of the cell, with
    /// its value of the same stage, nearer to the mean of the two where the cell
    /// that reads is the shorter (`stage_of_part`). From a cell of two stages to one of one
    /// the weights b of the method, (1 - gamma) and gamma; from one of one
    /// to one of two its value for both stages. The weights are not
    /// negative, the same for every stage, add up to 1 for a cell read, and
    /// weighted by the length of the cells that read add up to at most the
    /// length of a cell read: a `bergeron_line` (or passive pole-free
    /// `frequency_dependent_line`) between linear passive terminations with
    /// switches does not grow after the lock, whatever the actions
    /// (docs/numerical-method.md, "Remap after the lock"). On regular steps
    /// this is the straight line between the same place of two steps; on
    /// cells of unequal lengths it is of first order.
    #[inline(never)]
    fn remap(&self, h: &History<M>, k: usize, end: usize, cell: ReadCell) -> f64 {
        let q = self.modes[k].tau / self.step_s;
        let (a, b) = (cell.t0 - q, cell.t1 - q);
        let length = cell.t1 - cell.t0;
        let mut total = 0.0;
        if a < 0.0 {
            // Before t = 0: the value of each step at the place of the stage.
            let c = self.regular[cell.role.min(1)]
                .or(self.regular[0])
                .map_or(1.0, |s| s.time_fraction);
            let mut j = a.floor();
            while j < b.min(0.0) {
                let lo = a.max(j);
                let hi = b.min(j + 1.0).min(0.0);
                if hi > lo {
                    total += (hi - lo) / length * self.before_start(k, (j + c) * self.step_s)[end];
                }
                j += 1.0;
            }
            if b <= 0.0 {
                return total;
            }
        }
        let a = a.max(0.0);
        match Self::remap_kept(h, k, end, cell, a, b, total) {
            Some(kept) => {
                debug_assert!(
                    !kept.is_finite()
                        || kept.to_bits()
                            == Self::remap_samples(h, k, end, cell, a, b, total).to_bits(),
                    "the remap from `at_places` differs from that of the samples"
                );
                kept
            }
            None => Self::remap_samples(h, k, end, cell, a, b, total),
        }
    }
    /// `remap` from `total` (what lies before t = 0) over the cells of `h`
    /// that overlap [a, b] (in steps from t = 0, a >= 0), when every one of
    /// them is a complete time step of one cell of two stages
    /// (`History::one_cell`): from `History::at_places`, the same numbers in
    /// the same order as `remap_samples`, without searching the samples.
    /// `None` otherwise.
    #[inline(always)]
    fn remap_kept(
        h: &History<M>,
        k: usize,
        end: usize,
        cell: ReadCell,
        a: f64,
        b: f64,
        mut total: f64,
    ) -> Option<f64> {
        let length = cell.t1 - cell.t0;
        let mut step = a.floor() as u64;
        loop {
            let v = h.one_cell_of(step)?;
            let x = if cell.stages == 1 {
                (1.0 - GAMMA) * v[0][end][k] + GAMMA * v[1][end][k]
            } else {
                let values = [v[0][end][k], v[1][end][k]];
                stage_of_part(values, cell.role.min(1), length, 1.0)
            };
            let (start, stop) = (step as f64, step as f64 + 1.0);
            let (lo, hi) = (a.max(start), b.min(stop));
            if hi > lo {
                total += (hi - lo) / length * x;
            }
            if stop >= b - 1e-12 {
                return Some(total);
            }
            step += 1;
        }
    }
    /// `remap` from `total` over the cells of `h` that overlap [a, b],
    /// from the samples.
    #[inline(never)]
    fn remap_samples(
        h: &History<M>,
        k: usize,
        end: usize,
        cell: ReadCell,
        a: f64,
        b: f64,
        mut total: f64,
    ) -> f64 {
        let length = cell.t1 - cell.t0;
        let first_step = (a.floor() as u64).max(h.first_step).min(h.step);
        // From the grid point at the start of the first step, which ends a
        // cell.
        let start = h.first[(first_step - h.first_step) as usize] - 1;
        let count_all = h.dropped + h.samples.len() as u64;
        let mut cell_start = first_step as f64;
        // The values of the first two stages of a cell and of its last.
        let mut values = [0.0_f64; 2];
        let mut count = 0usize;
        let mut last;
        let mut step = first_step;
        for number in start + 1..count_all {
            while let Some(&next) = h.first.get((step + 1 - h.first_step) as usize) {
                if number < next {
                    break;
                }
                step += 1;
            }
            let sample = h.sample(number);
            if sample.marks != 0 {
                continue;
            }
            let v = sample.a[end][k];
            if count < 2 {
                values[count] = v;
            }
            last = v;
            count += 1;
            if sample.ends {
                let place = step as f64 + sample.fraction;
                let (lo, hi) = (a.max(cell_start), b.min(place));
                if hi > lo {
                    let x = match (count, cell.stages) {
                        (2, 1) => (1.0 - GAMMA) * values[0] + GAMMA * values[1],
                        (2, _) => {
                            stage_of_part(values, cell.role.min(1), length, place - cell_start)
                        }
                        (1, _) => values[0],
                        _ => last,
                    };
                    total += (hi - lo) / length * x;
                }
                cell_start = place;
                count = 0;
                if place >= b - 1e-12 {
                    break;
                }
            }
        }
        total
    }
    /// `a` of mode `k` at both ends where `look` reads the cubic through
    /// four steps (`Look::Taps`) for the stage `regular` of a regular step,
    /// from the values those steps keep at its place
    /// (`History::at_places`): the same numbers in the same order as
    /// `value_of`, without searching the samples. `None` where `look` reads
    /// otherwise, or a step read has no such values (a mark in it, not
    /// complete at the other end): `look` then reads.
    #[inline(always)]
    fn tap_values(
        &self,
        hists: [&History<M>; 2],
        at: &History<M>,
        k: usize,
        stage: &Stage,
        regular: Option<usize>,
    ) -> Option<[f64; 2]> {
        let j = regular?;
        if !matches!(self.delay[k], Delay::Fraction(_))
            || stage.is_initial()
            || at.samples.is_empty()
            || Self::actions_read(hists, at) >= LOCK_ACTIONS
        {
            return None;
        }
        // The conditions of `look` for the cubic.
        let x = at.place(stage);
        let m = at.step as i64;
        let taps = &self.taps[k];
        let (first, last) = (m - taps.furthest(), m - taps.nearest);
        let (lo, hi) = (first as f64 + x, last as f64 + x);
        if (lo <= 1e-9 && hi > 1e-9)
            || (0..2).any(|e| hists[e].acted_in(first, last, e) || hists[e].marked_in(lo, hi, e))
        {
            return None;
        }
        // As `value_of` adds them up, end by end.
        let mut a = [0.0; 2];
        let weights = taps.weights.iter().take(taps.count);
        if std::ptr::eq(hists[0], hists[1]) {
            for (back, w) in (0..).zip(weights) {
                let v = &hists[0].at_places_of(last - back)?[j];
                a[0] += w * v[0][k];
                a[1] += w * v[1][k];
            }
        } else {
            for (e, a) in a.iter_mut().enumerate() {
                for (back, w) in (0..).zip(weights.clone()) {
                    let v = &hists[e].at_places_of(last - back)?[j];
                    *a += w * v[e][k];
                }
            }
        }
        Some(a)
    }
    /// Where mode `k` reads `a` of each end for `stage` of the present step
    /// of `at` (one of `hists`, the histories of end 0 and end 1, which may
    /// be one), one travel time earlier. `regular` is the number of the
    /// stage in a regular step.
    ///
    /// A travel time of d steps that is not a whole number reads the place
    /// of the stage in the steps around d back, by `Taps`: the same weights
    /// for every stage, which keeps the growth of a line between passive
    /// terminations bounded under 2S-DIRK (docs/numerical-method.md). Where
    /// those steps reach t = 0 or an action in the part of either end, both
    /// ends read one travel time back by linear interpolation between the
    /// neighbouring samples (the old way), which keeps the jump of an action
    /// sharp. A whole number of steps reads that place directly; at a grid
    /// point with an action, 2S-DIRK reads the value before the action and
    /// the trapezoidal rule the one after it. After `LOCK_ACTIONS` actions
    /// the trapezoidal rule reads a travel time that is not a whole number
    /// of steps by the straight line between the same place of two steps
    /// (`Taps::straight`), through the steps with actions too, and the rest
    /// (that `remap` does not read) the old way.
    #[inline]
    fn look(
        &self,
        hists: [&History<M>; 2],
        at: &History<M>,
        k: usize,
        stage: &Stage,
        regular: Option<usize>,
    ) -> [Look; 2] {
        let one_back = |e: usize| {
            Look::Old(match self.place_back(at, k, stage, regular) {
                Err(t) => Reading::Before(t),
                Ok((step, fraction)) => hists[e].find(step, fraction, 1 << e),
            })
        };
        if stage.is_initial() || at.samples.is_empty() {
            return [one_back(0), one_back(1)];
        }
        let locked = Self::actions_read(hists, at) >= LOCK_ACTIONS;
        let straight = locked && self.trapezoidal;
        if locked && !(straight && matches!(self.delay[k], Delay::Fraction(_))) {
            return [one_back(0), one_back(1)];
        }
        let x = at.place(stage);
        let m = at.step as i64;
        match self.delay[k] {
            Delay::Whole(n) => {
                if x >= 1.0 && !self.trapezoidal && m - n >= 0 {
                    let j = (m - n) as u64;
                    return [0, 1].map(|e| Look::Old(hists[e].at_place(j, 1.0, 1 << e)));
                }
                [one_back(0), one_back(1)]
            }
            Delay::Fraction(_) => {
                let taps = if straight {
                    &self.straight[k]
                } else {
                    &self.taps[k]
                };
                let lo = (m - taps.furthest()) as f64 + x;
                let hi = (m - taps.nearest) as f64 + x;
                if lo <= 1e-9 && hi > 1e-9 {
                    // t = 0 lies among the places read.
                    return [one_back(0), one_back(1)];
                }
                let read = |e: usize, ends: u8| {
                    let mut r = [Reading::Before(0.0); 4];
                    for (i, r) in r.iter_mut().enumerate().take(taps.count) {
                        let j = m - taps.nearest - i as i64;
                        *r = if j < 0 {
                            Reading::Before((j as f64 + x) * self.step_s)
                        } else {
                            hists[e].at_place(j as u64, x, ends)
                        };
                    }
                    if straight {
                        Look::Straight(r)
                    } else {
                        Look::Taps(r)
                    }
                };
                // An action in the part of an end among the steps read: the
                // samples of those steps are not at the same places, and
                // the cubic through them is not the filter whose growth is
                // bounded. Both ends read the old way there: one end by the
                // cubic and the other the old way is a filter that can grow.
                // The straight line after the lock reads through them.
                let (first, last) = (m - taps.furthest(), m - taps.nearest);
                if !straight
                    && (0..2)
                        .any(|e| hists[e].acted_in(first, last, e) || hists[e].marked_in(lo, hi, e))
                {
                    return [one_back(0), one_back(1)];
                }
                if std::ptr::eq(hists[0], hists[1])
                    && hists[0].unmarked_from((m - taps.furthest()) as f64 - 1e-9)
                {
                    // No mark of either end among the steps read.
                    let r = read(0, BOTH_ENDS);
                    return [r, r];
                }
                [read(0, 1), read(1, 2)]
            }
        }
    }
    /// `a` of mode `k` at `end` as `look` says, in `h`.
    #[inline]
    /// With `undo`, `h` is read as it was at the start of step `undo`
    /// (`History::undone`).
    fn value_of(
        &self,
        h: &History<M>,
        k: usize,
        end: usize,
        look: &Look,
        undo: Option<u64>,
    ) -> f64 {
        let (r, taps) = match look {
            Look::Old(r) => return self.value_at(h, k, end, *r, undo),
            Look::Taps(r) => (r, &self.taps[k]),
            Look::Straight(r) => (r, &self.straight[k]),
        };
        (0..taps.count).fold(0.0, |s, i| {
            s + taps.weights[i] * self.value_at(h, k, end, r[i], undo)
        })
    }
    /// `a` of mode `k` at `end` at `reading` of `h` (`undo` as in
    /// `value_of`).
    #[inline(always)]
    fn value_at(
        &self,
        h: &History<M>,
        k: usize,
        end: usize,
        reading: Reading,
        undo: Option<u64>,
    ) -> f64 {
        let a = |number: u64| match (undo, &h.undone) {
            (Some(step), Some((s, n, before))) if *s == step && *n == number => before[end][k],
            _ => h.sample(number).a[end][k],
        };
        match reading {
            Reading::Before(t) => self.before_start(k, t)[end],
            Reading::At(number) => a(number),
            Reading::Between(before, after, weight) => {
                (1.0 - weight) * a(before) + weight * a(after)
            }
        }
    }
    /// Where mode `k` reads for `stage` of the present step of `h`, one
    /// travel time earlier: a step and a place in it, or a time before
    /// t = 0. `regular` is the number of the stage in a regular step.
    #[inline]
    fn place_back(
        &self,
        h: &History<M>,
        k: usize,
        stage: &Stage,
        regular: Option<usize>,
    ) -> Result<(u64, f64), f64> {
        if stage.is_initial() {
            let tau = self.modes[k].tau;
            return Err(stage.time_fraction / stage.alpha - tau);
        }
        let (back, fraction) = match regular {
            Some(j) => self.places[j][k],
            None => Self::back(self.delay[k], h.place(stage)),
        };
        let step = h.step as i64 + back;
        if step < 0 {
            Err((step as f64 + fraction) * self.step_s)
        } else {
            Ok((step as u64, fraction))
        }
    }
    /// The number of `stage` among the stages of a regular step, when the
    /// present step of `h` is not split.
    #[inline]
    fn regular_number(&self, h: &History<M>, stage: &Stage) -> Option<usize> {
        let key = (stage.alpha.to_bits(), stage.time_fraction.to_bits());
        match h.part {
            Some(_) => None,
            None => self.regular.iter().position(|s| {
                s.is_some_and(|s| (s.alpha.to_bits(), s.time_fraction.to_bits()) == key)
            }),
        }
    }
    /// The known currents out of the line at an end, per conductor:
    /// W^T (E / z).
    #[inline(always)]
    fn sources(&self, e: &[f64; M]) -> [f64; M] {
        let n = self.n;
        let mut m = [0.0; M];
        for k in 0..n {
            m[k] = e[k] / self.modes[k].z;
        }
        let mut j = [0.0; M];
        for (p, jp) in j.iter_mut().enumerate().take(n) {
            *jp = (1..n).fold(self.w[0][p] * m[0], |s, k| s + self.w[k][p] * m[k]);
        }
        j
    }
}

impl<const M: usize> BergeronLine<M> {
    /// `a` of mode `k` at both ends at the time `t` < 0
    /// (`LineConst::before_start`).
    pub(super) fn before_start(&self, k: usize, t: f64) -> [f64; 2] {
        self.c.before_start(k, t)
    }

    /// The line of `modes` between the nodes `from` and `to`, of which the
    /// first `modes.modes.len()` (at most M) are its conductors.
    pub fn new(name: String, from: [Node; M], to: [Node; M], modes: &LineModes) -> Self {
        let n = modes.modes.len();
        assert!(n <= M, "a line of {n} conductors in an element of {M}");
        // The modes beyond n are never read.
        let mut m = [Mode {
            z: 1.0,
            rho: 0.0,
            tau: 0.0,
        }; M];
        for (mode, given) in m.iter_mut().zip(&modes.modes) {
            let z = given.surge_impedance_ohm + given.resistance_ohm / 4.0;
            *mode = Mode {
                z,
                rho: (given.surge_impedance_ohm - given.resistance_ohm / 4.0) / z,
                tau: given.travel_time_s,
            };
        }
        let mut w = [[0.0; M]; M];
        for (row, given) in w.iter_mut().zip(&modes.transform) {
            for (v, x) in row.iter_mut().zip(given) {
                *v = *x;
            }
        }
        BergeronLine {
            name,
            c: LineConst {
                n,
                ends: [from, to],
                w,
                modes: m,
                g: in_phases(&w, m.map(|m| 1.0 / m.z), n),
                step_s: 0.0,
                trapezoidal: false,
                delay: [Delay::Whole(1); M],
                taps: [Taps::of(1.5); M],
                straight: [Taps::straight(1.5); M],
                remap: true,
                keep: 3,
                steady: None,
                regular: [None; 2],
                places: [[(0, 0.0); M]; 2],
                same: std::array::from_fn(|k| k),
            },
            hist: History::new(),
            apart: None,
            ahead: [None; 2],
            cache: Cell::new(None),
        }
    }

    /// Materializes `Apart` from the single synchronized history on demand.
    #[cold]
    #[inline(never)]
    fn init_apart(&mut self, pinned: bool) {
        let mut empty = History::new();
        empty.places = self.hist.places;
        let published = if pinned {
            std::array::from_fn(|_| std::array::from_fn(|_| self.hist.clone()))
        } else {
            std::array::from_fn(|_| std::array::from_fn(|_| empty.clone()))
        };
        let terms = if self.ahead.iter().any(Option::is_some) {
            Cell::new((self.hist.step, 0, self.ahead))
        } else {
            no_terms()
        };
        self.apart = Some(Box::new(Apart {
            hist: self.hist.clone(),
            work: [EndWork::new(), EndWork::new()],
            published,
            stale: true,
            terms,
            end_terms: [EndTerms(no_terms()), EndTerms(no_terms())],
            synced_steps: 0,
            step_clean: true,
            pinned,
        }));
    }

    /// Re-merges the separate history of end 1 into `self.hist` and drops
    /// `Apart` once both ends have advanced identically long enough that all
    /// retained samples, step boundaries, and cell caches match bit for bit.
    #[cold]
    #[inline(never)]
    fn remerge_apart(&mut self) {
        let n = self.c.n;
        let apart = self.apart.as_ref().expect("ends solved apart");
        debug_assert_eq!(self.hist.step, apart.hist.step);
        debug_assert_eq!(self.hist.first_step, apart.hist.first_step);
        debug_assert_eq!(self.hist.samples.len(), apart.hist.samples.len());
        debug_assert_eq!(self.hist.first.len(), apart.hist.first.len());
        debug_assert_eq!(self.hist.cell, apart.hist.cell);
        debug_assert!(self
            .hist
            .first
            .iter()
            .zip(apart.hist.first.iter())
            .all(|(&f0, &f1)| f0 - self.hist.dropped == f1 - apart.hist.dropped));
        debug_assert!(self
            .hist
            .samples
            .iter()
            .zip(apart.hist.samples.iter())
            .all(|(s0, s1)| s0.fraction.to_bits() == s1.fraction.to_bits()
                && s0.marks == 0
                && s1.marks == 0
                && s0.acts == 0
                && s1.acts == 0
                && s0.ends == s1.ends
                && (0..n).all(|k| s0.a[1][k].to_bits() == s1.a[1][k].to_bits())));
        debug_assert!((self.hist.first_step..self.hist.step).all(|s| {
            self.hist.one_cell_of(s).is_some() == apart.hist.one_cell_of(s).is_some()
                && match (
                    self.hist.at_places_of(s as i64),
                    apart.hist.at_places_of(s as i64),
                ) {
                    (Some(v0), Some(v1)) => (0..2)
                        .all(|j| (0..n).all(|k| v0[j][1][k].to_bits() == v1[j][1][k].to_bits())),
                    (None, None) => true,
                    _ => false,
                }
        }));
        debug_assert!(!matches!(self.hist.undone, Some((s, _, _)) if s >= self.hist.first_step));
        debug_assert!(!matches!(apart.hist.undone, Some((s, _, _)) if s >= apart.hist.first_step));
        self.hist.actions[1] = apart.hist.actions[1];
        self.hist.start_actions[0][1] = apart.hist.start_actions[0][1];
        self.hist.start_actions[1][1] = apart.hist.start_actions[1][1];
        self.hist.last_act[1] = apart.hist.last_act[1];
        self.hist.last_mark[1] = apart.hist.last_mark[1];
        self.hist.undone = None;
        self.apart = None;
    }

    /// End `end` on its own, reading the other end's own history (as it was
    /// at the start of the step: `LineConst::actions_read`, `undo`); the
    /// copies for the other end are then out of date.
    fn end_alone(&mut self, end: usize) -> LineEnd<'_, M> {
        if self.apart.is_none() {
            self.init_apart(false);
        }
        let BergeronLine {
            c,
            hist,
            apart,
            ahead,
            cache,
            ..
        } = self;
        let apart = apart.as_mut().expect("ends solved apart");
        apart.stale = true;
        apart.synced_steps = 0;
        apart.step_clean = true;
        let Apart {
            hist: hist1,
            work: [work0, work1],
            terms,
            ..
        } = &mut **apart;
        let (own, other, work) = if end == 0 {
            (hist, &*hist1, work0)
        } else {
            (hist1, &*hist, work1)
        };
        LineEnd {
            c,
            end,
            hist: own,
            work,
            other,
            publish: None,
            whole: Some((ahead, cache)),
            terms,
        }
    }

    /// Forgets the history terms of the ends solved apart, at the present
    /// place (`clear`), or all of them (`all`): the history starts again.
    #[inline(never)]
    fn clear_apart(&mut self, all: bool) {
        if let Some(apart) = &mut self.apart {
            for work in &apart.work {
                work.end_cache.set(None);
            }
            if all {
                apart.terms = no_terms();
                apart.end_terms = [EndTerms(no_terms()), EndTerms(no_terms())];
            }
        }
    }

    /// The history term of `stage` of the present step.
    #[inline]
    fn history(&self, stage: &Stage) -> Cached<M> {
        // A regular step that is solved whole: computed when the step
        // before it ended. `begin_part` and `after_action` empty this, so
        // nothing here belongs to a step that is split.
        let key = (stage.alpha.to_bits(), stage.time_fraction.to_bits());
        if let Some(apart) = &self.apart {
            // When the ends are solved apart, an end whose history changed in
            // the present step sees its own action while the other end still
            // sees the start of the step. Read each end from its own history
            // when either end changed; when neither changed both ends share
            // the same cached term.
            if self.hist.unchanged_in_step() && apart.hist.unchanged_in_step() {
                for c in self.ahead.iter().flatten() {
                    if (c.alpha, c.fraction) == key {
                        return *c;
                    }
                }
                return self.history_of_end(0, stage);
            }
            let c0 = self.history_of_end(0, stage);
            let c1 = self.history_of_end(1, stage);
            return Cached {
                alpha: c0.alpha,
                fraction: c0.fraction,
                e: [c0.e[0], c1.e[1]],
                j: [c0.j[0], c1.j[1]],
            };
        }
        for c in self.ahead.iter().flatten() {
            if (c.alpha, c.fraction) == key {
                return *c;
            }
        }
        self.history_of_stage(stage)
    }

    /// The history term of `stage` of the present step for `end`.
    #[inline]
    fn history_for_end(&self, end: usize, stage: &Stage) -> Cached<M> {
        let key = (stage.alpha.to_bits(), stage.time_fraction.to_bits());
        if let Some(apart) = &self.apart {
            let unchanged = if end == 0 {
                self.hist.unchanged_in_step()
            } else {
                apart.hist.unchanged_in_step()
            };
            if unchanged {
                for c in self.ahead.iter().flatten() {
                    if (c.alpha, c.fraction) == key {
                        return *c;
                    }
                }
            }
            return self.history_of_end(end, stage);
        }
        for c in self.ahead.iter().flatten() {
            if (c.alpha, c.fraction) == key {
                return *c;
            }
        }
        self.history_of_stage(stage)
    }

    /// The history term of a stage that was not computed ahead: read on its
    /// own, and kept until the next solution is taken.
    #[inline(never)]
    fn history_of_stage(&self, stage: &Stage) -> Cached<M> {
        let key = (stage.alpha.to_bits(), self.hist.place(stage).to_bits());
        if let Some(c) = self.cache.get() {
            if (c.alpha, c.fraction) == key {
                return c;
            }
        }
        // The stages of a part of a split step lie elsewhere in the step
        // than those of a regular one.
        let regular = match self.hist.part {
            Some(_) => None,
            None => self.c.regular.iter().position(|s| {
                s.is_some_and(|s| (s.alpha.to_bits(), s.time_fraction.to_bits()) == key)
            }),
        };
        let cached = self.read(stage, regular);
        self.cache.set(Some(cached));
        cached
    }

    /// The history term of `stage` of the present step, from the history.
    /// `regular` is the number of the stage in a regular step.
    fn read(&self, stage: &Stage, regular: Option<usize>) -> Cached<M> {
        let hists = [&self.hist, &self.hist];
        let e = self.c.waves_in(hists, &self.hist, stage, regular);
        Cached {
            alpha: stage.alpha.to_bits(),
            fraction: self.hist.place(stage).to_bits(),
            e,
            j: [self.c.sources(&e[0]), self.c.sources(&e[1])],
        }
    }

    /// With the ends solved apart: the history term of `stage` of the
    /// present step of `end`.
    #[inline]
    fn history_of_end(&self, end: usize, stage: &Stage) -> Cached<M> {
        let apart = self.apart.as_ref().expect("ends solved apart");
        end_history(
            &self.c,
            &apart.work[end],
            &apart.terms,
            true,
            [&self.hist, &apart.hist],
            end,
            stage,
        )
    }

    /// Starts the history at t = 0 with `a`.
    fn begin(&mut self, a: Waves<M>) {
        self.cache.set(None);
        self.ahead = [None; 2];
        self.hist.begin(a);
        if let Some(apart) = &mut self.apart {
            apart.hist.begin(a);
            apart.stale = true;
            apart.synced_steps = 0;
            apart.step_clean = true;
        }
        self.clear_apart(true);
    }

    /// A line that only delays, between no nodes: mode k passes what one
    /// end records (`record`) to the other end after `taus[k]` (rho = 1, no
    /// resistance), read with `received`. The history of a
    /// frequency-dependent line.
    pub(crate) fn delays(name: String, taus: &[f64]) -> Self {
        let n = taus.len();
        let modes = LineModes {
            modes: taus
                .iter()
                .map(|&tau| openkeito_model::LineMode {
                    surge_impedance_ohm: 1.0,
                    travel_time_s: tau,
                    resistance_ohm: 0.0,
                })
                .collect(),
            transform: (0..n)
                .map(|i| (0..n).map(|j| if i == j { 1.0 } else { 0.0 }).collect())
                .collect(),
            resistance_coupling: 0.0,
        };
        let mut line = Self::new(name, [None; M], [None; M], &modes);
        // A line with poles (`allow_remap`) reads as before the remap.
        line.c.remap = false;
        line
    }

    /// Lets a line that only delays (`delays`) read by the remap after
    /// `LOCK_ACTIONS` actions under 2S-DIRK (`LineConst::remap`): the delays
    /// of a `frequency_dependent_line` whose Yc and P have no poles.
    pub(crate) fn allow_remap(&mut self, allow: bool) {
        self.c.remap = allow;
    }

    /// `allow_remap` as set (for the tests of `FdLink`).
    #[cfg(test)]
    pub(crate) fn remap_allowed(&self) -> bool {
        self.c.remap
    }

    /// What every mode receives at each end for `stage` of the present
    /// step: for a line that only delays, what the other end recorded one
    /// travel time earlier.
    #[inline]
    pub(crate) fn received(&self, stage: &Stage) -> Waves<M> {
        self.history(stage).e
    }

    /// The time of `stage` of the present step in time steps from t = 0.
    #[inline]
    pub(crate) fn position(&self, stage: &Stage) -> f64 {
        self.hist.step as f64 + self.hist.place(stage)
    }

    /// For the first solution after a switching action, the ends that got a
    /// mark (bits as in `Sample::marks`); 0 otherwise.
    #[inline]
    pub(crate) fn action_taken(&self) -> u8 {
        match self.hist.action {
            Action::Taken(marks) => marks,
            _ => 0,
        }
    }

    /// The places (in time steps from t = 0) of the action, of the first
    /// solution after it and that this was solved for (`Action::Sampled`),
    /// while the value just after the action waits for the second solution
    /// (see `record`).
    #[inline]
    pub(crate) fn action_sampled(&self) -> Option<(f64, f64, f64)> {
        match self.hist.action {
            Action::Sampled(_, at, first, solved_for) => Some((at, first, solved_for)),
            _ => None,
        }
    }

    /// Replaces what was recorded for the first solution after an action
    /// by the value just after the action (`just_after`) and the value of
    /// that solution (`first`), before the second solution is recorded:
    /// both are known, so `record` does not take the value just after the
    /// action back along the straight line through the two solutions. Only
    /// the ends in `ends` (bits as in `Sample::marks`) are replaced.
    pub(crate) fn amend_after_action(&mut self, ends: u8, just_after: Waves<M>, first: Waves<M>) {
        if let Action::Sampled(number, ..) = self.hist.action {
            self.hist.edits += 1;
            for (k, a) in [(number, just_after), (number + 1, first)] {
                if k >= self.hist.dropped {
                    if let Some(sample) =
                        self.hist.samples.get_mut((k - self.hist.dropped) as usize)
                    {
                        for end in 0..2 {
                            if ends & (1 << end) != 0 {
                                sample.a[end] = a[end];
                            }
                        }
                    }
                }
            }
            self.hist.action = Action::None;
            self.cache.set(None);
            self.ahead = [None; 2];
        }
    }

    /// The steady state before t = 0 of what is recorded: its angular
    /// frequency and the phasors (rms) at both ends.
    pub(crate) fn set_steady(&mut self, omega: f64, a: [[Complex64; M]; 2]) {
        self.c.steady = Some((omega, a));
        self.cache.set(None);
        self.ahead = [None; 2];
        self.clear_apart(true);
    }

    /// Keeps `a` of both ends as the value of the solution of `stage`:
    /// what `advance` does after it has computed `a` from the solution.
    /// The frequency-dependent line keeps its own waves in a line of this
    /// kind (`FdLink`).
    pub(crate) fn record(&mut self, stage: &Stage, mut a: Waves<M>) {
        self.cache.set(None);
        if stage.is_initial() {
            // The solutions at t = 0+ are the values at t = 0, whether the
            // other states keep them or not; the last one is the first
            // output row. Its sources are those of the end of the
            // negligible step: it is taken back to t = 0 along the steady
            // state (nothing without one), which leaves a run that starts on
            // the steady state on it to rounding.
            let t = stage.time_fraction / stage.alpha;
            for k in 0..self.c.n {
                let (late, at_zero) = (self.c.before_start(k, t), self.c.before_start(k, 0.0));
                a[0][k] -= late[0] - at_zero[0];
                a[1][k] -= late[1] - at_zero[1];
            }
            self.begin(a);
            return;
        }
        if self.hist.samples.is_empty() {
            let n = self.c.n;
            let at_zero: [[f64; 2]; M] = std::array::from_fn(|k| {
                if k < n {
                    self.c.before_start(k, 0.0)
                } else {
                    [0.0; 2]
                }
            });
            self.begin([0, 1].map(|end| at_zero.map(|a| a[end])));
        }
        if self.apart.is_some() {
            self.record_both_apart(stage, a);
            return;
        }
        if self.hist.push(stage, a, self.c.keep, self.c.n) {
            let regular = self.c.regular;
            for (j, stage) in regular.iter().enumerate() {
                self.ahead[j] = stage.map(|stage| self.read(&stage, Some(j)));
            }
        }
    }

    /// `record` of both ends at once, when they are solved apart.
    #[inline(never)]
    fn record_both_apart(&mut self, stage: &Stage, a: Waves<M>) {
        let (keep, n) = (self.c.keep, self.c.n);
        let apart = self.apart.as_mut().expect("ends solved apart");
        let clean = self.hist.action == Action::None
            && apart.hist.action == Action::None
            && self.hist.acted == 0
            && apart.hist.acted == 0
            && self.hist.part.is_none()
            && apart.hist.part.is_none()
            && !matches!(self.hist.undone, Some((s, _, _)) if s >= self.hist.step)
            && !matches!(apart.hist.undone, Some((s, _, _)) if s >= apart.hist.step)
            && self.hist.step == apart.hist.step;
        if !clean {
            apart.synced_steps = 0;
            apart.step_clean = false;
        }
        let complete0 = self.hist.push(stage, a, keep, n);
        let complete = apart.hist.push(stage, a, keep, n);
        for work in &apart.work {
            work.end_cache.set(None);
        }
        if complete {
            let regular = self.c.regular;
            let mut terms = [None; 2];
            for (j, stage) in regular.iter().enumerate() {
                terms[j] = stage.map(|stage| {
                    self.c
                        .read_apart([&self.hist, &apart.hist], &stage, Some(j), 0)
                });
            }
            let step = self.hist.step;
            apart.terms = Cell::new((step, 0, terms));
            // Both ends are at this step: `history` takes them from `ahead`
            // until an end is advanced on its own. The copies for the other
            // end are made when the ends are next solved apart.
            apart.stale = true;
            self.ahead = terms;
            if clean && complete0 && apart.step_clean && self.hist.step == apart.hist.step {
                apart.synced_steps += 1;
                if !apart.pinned
                    && apart.synced_steps >= keep + 2
                    && self.hist.first_step == apart.hist.first_step
                    && self.hist.samples.len() == apart.hist.samples.len()
                    && self.hist.cell == apart.hist.cell
                {
                    self.remerge_apart();
                }
            } else {
                apart.synced_steps = 0;
                apart.step_clean = true;
            }
        }
    }

    /// (1 - p)/(1 + p rho) and (1 + p rho)/(1 - p rho^2) with
    /// p = e^{-j omega tau}: z times the admittance of mode `k` to equal
    /// voltages at both ends and to opposite ones. `None` at a resonance of a
    /// line without losses, where one of them is infinite.
    fn mode_response(&self, k: usize, omega: f64) -> Option<(Complex64, Complex64)> {
        let Mode { rho, tau, .. } = self.c.modes[k];
        let p = Complex64::from_polar(1.0, -omega * tau);
        let common = Complex64::ONE + p * rho;
        let opposite = Complex64::ONE - p * (rho * rho);
        if common.norm() < 1e-12 || opposite.norm() < 1e-12 {
            return None;
        }
        Some(((Complex64::ONE - p) / common, common / opposite))
    }

    /// The admittance matrices of the two-port per conductor: the currents
    /// into the line at an end are `own` times its voltages plus `transfer`
    /// times those of the other end. The same circuit as in the time domain:
    /// E(t) becomes e^{-j omega tau} ((1 + rho)/2 A_o + (1 - rho)/2 A_e).
    #[allow(clippy::type_complexity)]
    fn admittance(&self, omega: f64) -> ([[Complex64; M]; M], [[Complex64; M]; M]) {
        let mut own = [Complex64::ZERO; M];
        let mut transfer = [Complex64::ZERO; M];
        for k in 0..self.c.n {
            let (common, opposite) = self
                .mode_response(k, omega)
                .expect("phasor_singular was checked before the phasor solution");
            own[k] = (common + opposite) / (2.0 * self.c.modes[k].z);
            transfer[k] = (common - opposite) / (2.0 * self.c.modes[k].z);
        }
        (
            in_phases(&self.c.w, own, self.c.n),
            in_phases(&self.c.w, transfer, self.c.n),
        )
    }

    /// The phasors of the currents into the line at both ends, per
    /// conductor.
    fn currents_phasor(&self, omega: f64, x: &[Complex64]) -> [[Complex64; M]; 2] {
        let (own, transfer) = self.admittance(omega);
        let v = self.c.ends.map(|nodes| nodes.map(|n| phasor(x, n)));
        let mut i = [[Complex64::ZERO; M]; 2];
        for end in 0..2 {
            for p in 0..self.c.n {
                for q in 0..self.c.n {
                    i[end][p] += own[p][q] * v[end][q] + transfer[p][q] * v[1 - end][q];
                }
            }
        }
        i
    }
}

impl<const M: usize> Element for BergeronLine<M> {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        let h = stages.time_step_s;
        let mut longest = 1.0_f64;
        for (k, mode) in self.c.modes.iter().enumerate().take(self.c.n) {
            let steps = mode.tau / h;
            if steps < 1.0 - TRAVEL_TIME_TOLERANCE {
                return Err(format!(
                    "the travel time of mode {} is {:e} s, shorter than the time step {h:e} s",
                    k + 1,
                    mode.tau
                ));
            }
            // Decimal numbers whose quotient is a whole number to rounding.
            let whole = steps.round();
            if (steps - whole).abs() <= TRAVEL_TIME_TOLERANCE * steps {
                self.c.delay[k] = Delay::Whole(whole as i64);
                longest = longest.max(whole);
            } else {
                self.c.delay[k] = Delay::Fraction(steps);
                self.c.taps[k] = Taps::of(steps);
                self.c.straight[k] = Taps::straight(steps);
                longest = longest
                    .max(steps.ceil())
                    .max(self.c.taps[k].furthest() as f64);
            }
        }
        self.c.step_s = h;
        self.c.trapezoidal = stages.method == openkeito_model::Method::Trapezoidal;
        self.apart = None;
        // One more than the reach, for a step that is solved again after
        // `restore`.
        self.c.keep = longest as u64 + 1;
        // Room for the steps kept with two samples each and the grid point
        // before them, and no more: the samples go round in it, so all of
        // it is in use.
        let room = 2 * self.c.keep as usize + 3;
        self.hist.samples = VecDeque::with_capacity(room);
        self.hist.first = VecDeque::with_capacity(self.c.keep as usize + 2);
        self.hist.at_places = vec![None; (self.c.keep as usize + 2).next_power_of_two()];
        self.hist.one_cell = vec![false; self.hist.at_places.len()];
        // No sample yet: the solution at t = 0+ brings the first.
        self.begin([[0.0; M]; 2]);
        self.hist.samples.clear();
        self.c.steady = None;
        self.hist.saved = NOTHING_SAVED;
        self.c.regular = [None; 2];
        self.hist.places = [None; 2];
        for (j, stage) in stages.regular.iter().enumerate().take(2) {
            self.c.regular[j] = Some(*stage);
            self.hist.places[j] = Some(stage.time_fraction);
            for k in 0..self.c.n {
                self.c.places[j][k] = LineConst::<M>::back(self.c.delay[k], stage.time_fraction);
            }
        }
        let read_alike = |a: usize, b: usize| {
            self.c.modes[a].tau.to_bits() == self.c.modes[b].tau.to_bits()
                && match (self.c.delay[a], self.c.delay[b]) {
                    (Delay::Whole(m), Delay::Whole(n)) => m == n,
                    (Delay::Fraction(c), Delay::Fraction(d)) => c.to_bits() == d.to_bits(),
                    _ => false,
                }
        };
        let n = self.c.n;
        self.c.same = std::array::from_fn(|k| {
            if k < n {
                (0..k).find(|&first| read_alike(first, k)).unwrap_or(k)
            } else {
                k
            }
        });
        Ok(())
    }
    fn stamp(&self, _alpha: f64, m: &mut dyn Stamp) {
        for nodes in &self.c.ends {
            stamp_conductance_matrix(m, nodes, &[None; M], &self.c.g, self.c.n);
        }
    }
    both_rhs! {
        fn rhs(&self, _t, stage, b) {
            let j = self.history(stage).j;
            for (nodes, j) in self.c.ends.iter().zip(&j) {
                for (node, j) in nodes.iter().zip(j).take(self.c.n) {
                    inject(b, *node, None, -j);
                }
            }
        }
    }
    /// Currents 0 to n - 1: into the line at end 0, phases a, b, c (the
    /// conductors); n to 2n - 1: at end 1.
    fn current(&self, k: usize, _t: f64, stage: &Stage, x: &[f64]) -> f64 {
        let n = self.c.n;
        let (end, p) = (k / n, k % n);
        let nodes = &self.c.ends[end];
        let j = self.history_for_end(end, stage).j[end];
        (1..n).fold(self.c.g[p][0] * volt(x, nodes[0]), |s, q| {
            s + self.c.g[p][q] * volt(x, nodes[q])
        }) - j[p]
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let e = self.history(stage).e;
        let v = self.c.mode_voltages(x);
        let mut a = [[0.0; M]; 2];
        for end in 0..2 {
            for (k, mode) in self.c.modes.iter().enumerate().take(self.c.n) {
                a[end][k] = (1.0 + mode.rho) * v[end][k] - mode.rho * e[end][k];
            }
        }
        self.record(stage, a);
    }
    fn begin_part(&mut self, t_start: f64, t_end: f64, ends_at_grid_point: bool) {
        let h = self.c.step_s;
        self.hist.begin_part(h, t_start, t_end, ends_at_grid_point);
        if let Some(apart) = &mut self.apart {
            apart.hist.begin_part(h, t_start, t_end, ends_at_grid_point);
            apart.synced_steps = 0;
            apart.step_clean = false;
        }
        self.cache.set(None);
        // What was computed ahead is for a step that is solved whole.
        self.ahead = [None; 2];
        self.clear_apart(false);
    }
    fn after_action(&mut self) {
        self.after_action_at_ends([true, true]);
    }
    fn after_action_at_ends(&mut self, ends: [bool; 2]) {
        let bits = ends[0] as u8 | (ends[1] as u8) << 1;
        if bits == 0 {
            return;
        }
        match &mut self.apart {
            None => {
                self.hist.act(bits);
            }
            Some(apart) => {
                apart.synced_steps = 0;
                apart.step_clean = false;
                if ends[0] {
                    self.hist.act(1);
                }
                if ends[1] {
                    apart.hist.act(2);
                }
            }
        }
        // What was computed ahead for this step may read the grid point at
        // its start, which gets a second value.
        self.ahead = [None; 2];
        self.cache.set(None);
        self.clear_apart(false);
    }
    fn save(&mut self) {
        self.hist.save();
        if let Some(apart) = &mut self.apart {
            apart.hist.save();
        }
    }
    fn restore(&mut self) {
        self.hist.restore();
        if let Some(apart) = &mut self.apart {
            apart.hist.restore();
            apart.synced_steps = 0;
            apart.step_clean = false;
        }
        self.cache.set(None);
        self.ahead = [None; 2];
        self.clear_apart(false);
    }
    fn phasor_singular(&self, omega: f64) -> Option<usize> {
        if (0..self.c.n).all(|k| self.mode_response(k, omega).is_some()) {
            return None;
        }
        // Any of its nodes names the place; gnd has no unknown.
        Some(self.c.ends.iter().flatten().find_map(|n| *n).unwrap_or(0))
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        let (own, transfer) = self.admittance(omega);
        for end in 0..2 {
            let (here, there) = (&self.c.ends[end], &self.c.ends[1 - end]);
            for p in 0..self.c.n {
                for q in 0..self.c.n {
                    add(m, here[p], here[q], own[p][q]);
                    add(m, here[p], there[q], transfer[p][q]);
                }
            }
        }
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        self.currents_phasor(omega, x)[k / self.c.n][k % self.c.n]
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        // A = V + rho z I of every mode, with the mode currents
        // I_mode = W^-T I_phase written through the admittances of the modes.
        let n = self.c.n;
        let mut a = [[Complex64::ZERO; M]; 2];
        let v = self.c.ends.map(|nodes| nodes.map(|n| phasor(x, n)));
        for k in 0..n {
            let (common, opposite) = self
                .mode_response(k, omega)
                .expect("phasor_singular was checked before the phasor solution");
            let mode =
                |end: usize| (0..n).fold(Complex64::ZERO, |s, p| s + v[end][p] * self.c.w[k][p]);
            let (v0, v1) = (mode(0), mode(1));
            // z times the mode currents into the line.
            let (sum, difference) = (common * (v0 + v1), opposite * (v0 - v1));
            let rho = self.c.modes[k].rho;
            a[0][k] = v0 + (sum + difference) * (0.5 * rho);
            a[1][k] = v1 + (sum - difference) * (0.5 * rho);
        }
        self.c.steady = Some((omega, a));
        self.cache.set(None);
        self.ahead = [None; 2];
        self.clear_apart(true);
    }
    fn decoupled_ends(&self) -> Option<[Vec<usize>; 2]> {
        Some(self.c.ends.map(|nodes| {
            let mut unknowns: Vec<usize> = nodes.iter().flatten().copied().collect();
            unknowns.sort_unstable();
            unknowns.dedup();
            unknowns
        }))
    }
    fn link_ends(&mut self) -> Option<&mut dyn LinkEnds> {
        Some(self)
    }
    fn link_ends_ref(&self) -> Option<&dyn LinkEnds> {
        Some(self)
    }
}

impl<const M: usize> LinkEnds for BergeronLine<M> {
    fn apart(&self) -> bool {
        // A travel time of one step reads, at the end of a step, the start
        // of the same step, where the other end keeps a second value after
        // an action of its own part (`History::push`).
        self.c.delay[..self.c.n]
            .iter()
            .all(|d| !matches!(d, Delay::Whole(1)))
    }
    fn min_travel_steps(&self) -> u64 {
        self.c.delay[..self.c.n]
            .iter()
            .map(|d| match *d {
                Delay::Whole(w) => w.max(0) as u64,
                Delay::Fraction(s) => s.floor().max(0.0) as u64,
            })
            .min()
            .unwrap_or(1)
    }
    fn max_chunk_steps(&self) -> u64 {
        let min_steps = self.min_travel_steps();
        // After `LOCK_ACTIONS`, 2S-DIRK reads only unmarked cell samples via
        // `remap` up to `step + 1 - tau/h`, so `min_steps - 1` steps never
        // depend on step `S` (even within `TRAVEL_TIME_TOLERANCE`). Under the
        // trapezoidal rule (or without remap), a whole-step delay reads
        // `(step - m + 1, 0.0)` and an action at step `S - 1` can be amended on
        // step `S`, so `min_steps - 2` keeps every read strictly before `S - 1`.
        let margin = if !self.c.trapezoidal && self.c.remap {
            1
        } else {
            2
        };
        min_steps.saturating_sub(margin).max(1)
    }
    fn extend_keep(&mut self, extra: u64) {
        if extra == 0 {
            return;
        }
        self.c.keep += extra;
        let ring_len = (self.c.keep as usize + 2).next_power_of_two();
        let resize_hist = |h: &mut History<M>| {
            if h.at_places.len() < ring_len {
                h.at_places = vec![None; ring_len];
                h.one_cell = vec![false; ring_len];
            }
        };
        resize_hist(&mut self.hist);
        if let Some(apart) = &mut self.apart {
            resize_hist(&mut apart.hist);
            for copies in &mut apart.published {
                for c in copies {
                    resize_hist(c);
                }
            }
            apart.stale = true;
        }
    }
    fn both_ends_locked(&self) -> bool {
        match &self.apart {
            Some(apart) => {
                let min0 = self.hist.start_actions[0][0].min(self.hist.start_actions[1][0]);
                let min1 = apart.hist.start_actions[0][1].min(apart.hist.start_actions[1][1]);
                self.hist.actions[0] + min1 >= LOCK_ACTIONS
                    && apart.hist.actions[1] + min0 >= LOCK_ACTIONS
            }
            None => {
                let min0 = self.hist.start_actions[0][0].min(self.hist.start_actions[1][0]);
                let min1 = self.hist.start_actions[0][1].min(self.hist.start_actions[1][1]);
                self.hist.actions[0] + min1 >= LOCK_ACTIONS
                    && self.hist.actions[1] + min0 >= LOCK_ACTIONS
            }
        }
    }
    fn split(&mut self) {
        debug_assert!(self.hist.samples.is_empty());
        self.init_apart(true);
        self.cache.set(None);
        self.ahead = [None; 2];
    }
    fn ends_apart(&mut self) -> [EndView<'_>; 2] {
        if self.apart.is_none() {
            self.init_apart(false);
        }
        // Both ends are at the start of the same step.
        let BergeronLine {
            c,
            hist,
            apart,
            ahead,
            cache,
            ..
        } = self;
        let c = &*c;
        let Apart {
            hist: hist1,
            work: [work0, work1],
            published: [copies0, copies1],
            stale,
            end_terms: [EndTerms(terms0), EndTerms(terms1)],
            synced_steps,
            step_clean,
            ..
        } = &mut **apart.as_mut().expect("ends solved apart");
        *synced_steps = 0;
        *step_clean = true;
        let q = if std::mem::take(stale) {
            // Taken whole since: each end as it is now, for the other.
            hist.publish(&mut copies0[0], 0);
            hist1.publish(&mut copies1[0], 0);
            copies0[1].step = 0;
            copies1[1].step = 0;
            hist.changed[1] = 0;
            hist1.changed[1] = 0;
            0
        } else {
            debug_assert_eq!(copies0[0].step, copies1[0].step);
            debug_assert_eq!(copies0[1].step, copies1[1].step);
            usize::from(copies0[1].step > copies0[0].step)
        };
        debug_assert_eq!(copies0[q].step, hist.step);
        debug_assert_eq!(copies1[q].step, hist1.step);
        let [even0, odd0] = copies0;
        let [even1, odd1] = copies1;
        let ((read0, write0), (read1, write1)) = if q == 0 {
            ((&*even0, odd0), (&*even1, odd1))
        } else {
            ((&*odd0, even0), (&*odd1, even1))
        };
        let end0 = LineEnd {
            c,
            end: 0,
            hist,
            work: work0,
            other: read1,
            publish: Some((write0, 1 - q)),
            whole: Some((ahead, cache)),
            terms: terms0,
        };
        let end1 = LineEnd {
            c,
            end: 1,
            hist: hist1,
            work: work1,
            other: read0,
            publish: Some((write1, 1 - q)),
            whole: None,
            terms: terms1,
        };
        [end0.into_view(), end1.into_view()]
    }
    fn current_at_grid(&self, k: usize) -> f64 {
        let n = self.c.n;
        self.apart.as_ref().expect("ends solved apart").work[k / n].grid_current[k % n]
    }
    fn rhs_end(&mut self, end: usize, stage: &Stage, b: &mut [f64]) {
        self.end_alone(end).rhs(stage, b);
    }
    fn advance_end(&mut self, end: usize, stage: &Stage, x: &[f64]) {
        self.end_alone(end).advance(stage, x);
    }
    fn begin_part_end(&mut self, end: usize, t_start: f64, t_end: f64, ends_at_grid_point: bool) {
        self.end_alone(end)
            .begin_part(t_start, t_end, ends_at_grid_point);
    }
    fn after_action_end(&mut self, end: usize) {
        self.end_alone(end).after_action();
    }
    fn save_end(&mut self, end: usize) {
        self.end_alone(end).save();
    }
    fn restore_end(&mut self, end: usize) {
        self.end_alone(end).restore();
    }
}

#[cfg(test)]
mod tests {
    use openkeito_model::{LineMode, Method};

    use super::*;

    const GAMMA: f64 = 1.0 - std::f64::consts::FRAC_1_SQRT_2;

    /// A line whose three modes are the phases, each with Zc = 100 ohm and
    /// travel time `tau`, between the unknowns 0..3 and 3..6.
    fn line(tau: f64, resistance: f64) -> BergeronLine {
        let mode = LineMode {
            surge_impedance_ohm: 100.0,
            travel_time_s: tau,
            resistance_ohm: resistance,
        };
        let modes = LineModes {
            modes: vec![mode; 3],
            transform: vec![
                vec![1.0, 0.0, 0.0],
                vec![0.0, 1.0, 0.0],
                vec![0.0, 0.0, 1.0],
            ],
            resistance_coupling: 0.0,
        };
        BergeronLine::new(
            "L".into(),
            [Some(0), Some(1), Some(2)],
            [Some(3), Some(4), Some(5)],
            &modes,
        )
    }

    /// The solution of a stage with `v` on phase a of end 0, and end 1
    /// terminated so that nothing comes back (v = E/2 gives a = 0): what the
    /// near end sends is then a = 2 v, and the far end receives E = a one
    /// travel time later.
    fn solution(l: &BergeronLine, stage: &Stage, v: f64) -> [f64; 6] {
        let mut x = [0.0; 6];
        x[0] = v;
        x[3] = 0.5 * l.history(stage).e[1][0];
        x
    }

    /// Advances `l` over one step of `stages` with the voltage `v(place)`
    /// (place in steps from t = 0).
    fn step(l: &mut BergeronLine, stages: &[Stage], v: impl Fn(f64) -> f64) {
        let start = l.hist.step as f64;
        for stage in stages {
            let x = solution(l, stage, v(start + stage.time_fraction));
            l.advance(stage, &x);
        }
    }

    /// The line at rest with the solution at t = 0+ taken.
    fn started(tau: f64, method: Method, v0: f64) -> (BergeronLine, Stages) {
        let stages = Stages::new(method, 1e-5);
        let mut l = line(tau, 0.0);
        l.prepare(&stages).unwrap();
        l.save();
        for stage in &stages.initial {
            let x = solution(&l, stage, v0);
            l.advance(stage, &x);
        }
        (l, stages)
    }

    /// E at end 1, phase a: what the far end receives.
    fn received(l: &BergeronLine, stage: &Stage) -> f64 {
        l.history(stage).e[1][0]
    }

    #[test]
    fn a_whole_number_of_steps_reads_the_same_stage_without_interpolation() {
        // tau = 3 steps, written so that tau / h is not 3 to the last bit.
        let (mut l, stages) = started(3e-5 * (1.0 + 1e-13), Method::TwoStageDirk, 0.3);
        assert!(matches!(l.c.delay[0], Delay::Whole(3)));
        // An irregular sequence: any interpolation would show.
        let v = |place: f64| (place * 1.7).sin() + 0.3;
        for s in 0..12_i64 {
            for stage in &stages.regular {
                let got = received(&l, stage);
                let expected = if s == 2 && stage.time_fraction == 1.0 {
                    // The value of t = 0 is the one of the solution at 0+.
                    2.0 * 0.3
                } else if s < 3 {
                    // Nothing arrives before one travel time.
                    0.0
                } else {
                    2.0 * v((s - 3) as f64 + stage.time_fraction)
                };
                assert_eq!(got, expected, "step {s}, at {}", stage.time_fraction);
            }
            step(&mut l, &stages.regular, v);
        }
        // 3 steps of travel time and 1 more are kept: 2 samples a step and
        // the grid point before them.
        assert_eq!(l.hist.samples.len(), 2 * 4 + 1);
    }

    #[test]
    fn a_fraction_of_a_step_reads_the_cubic_through_the_same_place_of_four_steps() {
        // tau = 2.4 steps, trapezoidal rule: samples at the grid points only.
        // The end of step 4 reads the grid points 1 to 4 (one to four steps
        // back from 5) with the weights of the cubic through them at 2.6:
        // exact for a polynomial of degree 3.
        let (mut l, stages) = started(2.4e-5, Method::Trapezoidal, 1.0);
        assert_eq!(
            l.c.taps[0],
            Taps {
                nearest: 1,
                count: 4,
                weights: Taps::of(2.4).weights
            }
        );
        let v = |place: f64| 1.0 + place * place * place;
        for _ in 0..4 {
            step(&mut l, &stages.regular, v);
        }
        let got = received(&l, &stages.regular[0]);
        assert!((got - 2.0 * v(2.6)).abs() < 1e-12, "{got}");
        // The first half step after an action reads the same place (0.5 of
        // the step) of the steps 1 to 4 back, between the grid points: a ramp
        // is read exactly.
        let (mut l, stages) = started(2.4e-5, Method::Trapezoidal, 1.0);
        let ramp = |place: f64| 1.0 + place;
        for _ in 0..4 {
            step(&mut l, &stages.regular, ramp);
        }
        let got = received(&l, &stages.half_steps[0]);
        assert!((got - 2.0 * ramp(2.1)).abs() < 1e-13, "{got}");
        // For place^4 the error is that of the cubic through 1, 2, 3 and 4:
        // (2.6 - 1)(2.6 - 2)(2.6 - 3)(2.6 - 4).
        let (mut l, stages) = started(2.4e-5, Method::Trapezoidal, 0.0);
        for _ in 0..4 {
            step(&mut l, &stages.regular, |place| place.powi(4));
        }
        let got = received(&l, &stages.regular[0]);
        let error = 1.6 * 0.6 * -0.4 * -1.4;
        assert!(
            (got - 2.0 * (2.6_f64.powi(4) - error)).abs() < 1e-11,
            "{got}"
        );
    }

    /// The values that the cubic takes from `History::at_places` are those
    /// that `look` and `value_of` read from the samples, to the last bit,
    /// for a line solved whole and one whose ends are solved apart, before
    /// and after an action (whose steps it leaves to `look`).
    #[test]
    fn the_cubic_reads_the_kept_values_as_the_samples() {
        for apart in [false, true] {
            let stages = Stages::new(Method::TwoStageDirk, 1e-5);
            let mut l = line(3.4e-5, 2.0);
            l.prepare(&stages).unwrap();
            if apart {
                l.split();
            }
            for stage in &stages.initial {
                let x = solution(&l, stage, 0.3);
                l.advance(stage, &x);
            }
            let v = |place: f64| (place * 1.7).sin() + 0.3 * (place * 0.31).cos();
            let (mut kept, mut searched) = (0, 0);
            for s in 0..60 {
                if s == 25 {
                    l.after_action();
                }
                for (j, stage) in stages.regular.iter().enumerate() {
                    let hists = match &l.apart {
                        Some(apart) => [&l.hist, &apart.hist],
                        None => [&l.hist, &l.hist],
                    };
                    for at in hists {
                        for k in 0..l.c.n {
                            let look = l.c.look(hists, at, k, stage, Some(j));
                            let read = [
                                l.c.value_of(hists[0], k, 0, &look[0], None),
                                l.c.value_of(hists[1], k, 1, &look[1], None),
                            ];
                            match l.c.tap_values(hists, at, k, stage, Some(j)) {
                                Some(a) => {
                                    kept += 1;
                                    assert_eq!(
                                        a.map(f64::to_bits),
                                        read.map(f64::to_bits),
                                        "apart {apart}, step {s}, stage {j}, mode {k}"
                                    );
                                }
                                None => searched += 1,
                            }
                        }
                    }
                }
                step(&mut l, &stages.regular, v);
            }
            // The steps near t = 0 and the action are searched.
            assert!(kept > 500 && searched > 20, "{kept} {searched}");
        }
    }

    #[test]
    fn stages_read_the_same_place_of_earlier_steps() {
        // tau = 1.5 steps with 2S-DIRK: a stage reads its own place one and
        // two steps back, half of each (a straight line: below 2 steps there
        // are not four steps to read).
        let (mut l, stages) = started(1.5e-5, Method::TwoStageDirk, 0.0);
        assert_eq!((l.c.taps[0].nearest, l.c.taps[0].count), (1, 2));
        // 0 V at the grid points and 0.5 V at the first stages.
        let v = |place: f64| if place.fract() == 0.0 { 0.0 } else { 0.5 };
        for _ in 0..3 {
            step(&mut l, &stages.regular, v);
        }
        // The end of the step reads the grid points 2 and 3, the first stage
        // the stages of steps 2 and 3: no value of one place is mixed into
        // another.
        assert_eq!(received(&l, &stages.regular[1]), 0.0);
        assert_eq!(received(&l, &stages.regular[0]), 1.0);
    }

    #[test]
    fn a_travel_time_of_one_step_reads_only_what_exists() {
        for method in [Method::TwoStageDirk, Method::Trapezoidal] {
            let (mut l, stages) = started(1e-5, method, 1.0);
            let v = |place: f64| 1.0 + place;
            for _ in 0..3 {
                step(&mut l, &stages.regular, v);
            }
            // The last sample is the grid point 3, the start of the present
            // step. The stage at its end reads exactly that one; the stages
            // before it read earlier (a ramp: interpolation is exact).
            let latest = l.hist.samples.back().unwrap().a[0][0];
            assert_eq!(latest, 2.0 * v(3.0));
            let kinds = [&stages.regular, &stages.after_event, &stages.half_steps];
            for stage in kinds.into_iter().flatten().chain([&stages.probe]) {
                let got = received(&l, stage);
                if stage.time_fraction == 1.0 {
                    assert_eq!(got, latest);
                } else {
                    let expected = 2.0 * v(2.0 + stage.time_fraction);
                    assert!((got - expected).abs() < 1e-14, "{method:?} {stage:?}");
                    assert!(got < latest);
                }
            }
            // Reading does not move the history (the trial solution of the
            // diode states is read, never advanced).
            assert_eq!(l.hist.samples.back().unwrap().a[0][0], latest);
            assert_eq!(l.hist.step, 3);
        }
        // A shorter travel time is refused.
        let mut short = line(0.99e-5, 0.0);
        let error = short
            .prepare(&Stages::new(Method::TwoStageDirk, 1e-5))
            .unwrap_err();
        assert!(error.contains("shorter than the time step"), "{error}");
    }

    #[test]
    fn ends_solved_apart_read_what_both_ends_sent_one_travel_time_before() {
        // Only a travel time longer than one step lets the ends be solved
        // apart.
        let stages = Stages::new(Method::TwoStageDirk, 1e-5);
        let mut one = line(1e-5, 0.0);
        one.prepare(&stages).unwrap();
        assert!(!one.apart());
        // 2.4 steps: the ends are solved apart, end 0 split at 0.3 of every
        // other step and end 1 whole. What end 1 receives is what end 0
        // sent, interpolated in the history of end 0 at its own places,
        // and the same as when both ends are taken at once (a ramp, which
        // the interpolation takes exactly).
        let v = |place: f64| 1.0 + place;
        let mut apart = line(2.4e-5, 0.0);
        apart.prepare(&stages).unwrap();
        assert!(apart.apart());
        apart.split();
        let mut joint = line(2.4e-5, 0.0);
        joint.prepare(&stages).unwrap();
        for l in [&mut apart, &mut joint] {
            for stage in &stages.initial {
                let x = solution(l, stage, 1.0);
                l.advance(stage, &x);
            }
        }
        let h = 1e-5;
        for s in 0..8 {
            let t0 = s as f64 * h;
            // End 0 of `apart`: its own places.
            let parts: Vec<(f64, f64)> = if s % 2 == 0 {
                vec![(t0, t0 + 0.3 * h), (t0 + 0.3 * h, t0 + h)]
            } else {
                vec![(t0, t0 + h)]
            };
            // The ends for this step: each reads the other as it was at the
            // start of the step, and gives its step to the other at the end.
            let [mut end0, mut end1] = apart.ends_apart();
            for (ta, te) in &parts {
                let split = parts.len() > 1;
                if split {
                    end0.begin_part(*ta, *te, *te == t0 + h);
                }
                let part = Stages::new(Method::TwoStageDirk, te - ta);
                let these = if split {
                    &part.regular
                } else {
                    &stages.regular
                };
                for stage in these {
                    let place = (ta + stage.time_fraction * (te - ta)) / h;
                    let mut x = [0.0; 6];
                    x[0] = v(place);
                    end0.advance(stage, &x);
                }
            }
            // End 1 of `apart` and both ends of `joint`, whole steps.
            for stage in &stages.regular {
                let mut b = [0.0; 6];
                end1.rhs(stage, &mut b);
                let EndView::Three(view) = &end1 else {
                    unreachable!("three conductors")
                };
                let received = view.history(stage).e[1][0];
                let expected = joint.history(stage).e[1][0];
                // The current at end 1 only, as the line taken whole gives.
                let mut whole = [0.0; 6];
                joint.rhs(0.0, stage, &mut whole);
                assert!((b[3] - whole[3]).abs() < 1e-12, "{b:?} {whole:?}");
                assert_eq!(b[..3], [0.0; 3]);
                assert!(
                    (received - expected).abs() < 1e-12,
                    "step {s} at {}: {received} {expected}",
                    stage.time_fraction
                );
                let mut x = [0.0; 6];
                x[3] = 0.5 * received;
                end1.advance(stage, &x);
                let mut y = [0.0; 6];
                y[0] = v(s as f64 + stage.time_fraction);
                y[3] = 0.5 * expected;
                joint.advance(stage, &y);
            }
            end0.publish();
            end1.publish();
            assert_eq!(
                (apart.hist.step, apart.apart.as_ref().unwrap().hist.step),
                (s + 1, s + 1)
            );
        }
    }

    #[test]
    fn an_end_reads_its_own_currents_as_the_line_read_at_both_ends_gives_them() {
        // Issue #19: on the threads, a part in which nothing happens in a
        // step reads the currents of its own line ends (`EndView::rhs`),
        // where it took those that the thread of the time loop computed for
        // both ends at once (`Element::rhs`, `Simulator::port_currents`).
        // Two lines taken through the same steps through their ends, end 0
        // split at 0.3 of every third step and acting there every sixth;
        // at the start of every step the first is read at both ends at
        // once, the second end by end: the same bits.
        let h = 1e-5;
        let v = |place: f64| (1.3 * place).sin() + 0.2 * place;
        for method in [Method::TwoStageDirk, Method::Trapezoidal] {
            for (tau, resistance) in [(2.4e-5, 0.0), (3.7e-5, 4.0), (3e-5 * (1.0 + 1e-13), 0.0)] {
                let stages = Stages::new(method, h);
                let mut lines = [line(tau, resistance), line(tau, resistance)];
                for l in &mut lines {
                    l.prepare(&stages).unwrap();
                    assert!(l.apart());
                    l.split();
                    for stage in &stages.initial {
                        let x = solution(l, stage, 1.0);
                        l.advance(stage, &x);
                    }
                }
                for s in 0..30 {
                    let t0 = s as f64 * h;
                    for stage in &stages.regular {
                        let mut both = [0.0; 6];
                        lines[0].rhs(t0, stage, &mut both);
                        let [end0, end1] = lines[1].ends_apart();
                        let mut each = [0.0; 6];
                        end0.rhs(stage, &mut each);
                        end1.rhs(stage, &mut each);
                        assert_eq!(
                            each.map(f64::to_bits),
                            both.map(f64::to_bits),
                            "{method:?}, tau {tau}, step {s} at {}",
                            stage.time_fraction
                        );
                    }
                    let parts: Vec<(f64, f64)> = if s % 3 == 0 {
                        vec![(t0, t0 + 0.3 * h), (t0 + 0.3 * h, t0 + h)]
                    } else {
                        vec![(t0, t0 + h)]
                    };
                    for l in &mut lines {
                        let [mut end0, mut end1] = l.ends_apart();
                        for (k, &(ta, te)) in parts.iter().enumerate() {
                            let split = parts.len() > 1;
                            if split {
                                end0.begin_part(ta, te, k + 1 == parts.len());
                            }
                            if k == 1 && s % 6 == 0 {
                                end0.after_action();
                            }
                            let part = Stages::new(method, te - ta);
                            let these = if split {
                                &part.regular
                            } else {
                                &stages.regular
                            };
                            for stage in these {
                                let place = (ta + stage.time_fraction * (te - ta)) / h;
                                let mut x = [0.0; 6];
                                x[0] = v(place);
                                end0.advance(stage, &x);
                            }
                        }
                        for stage in &stages.regular {
                            let mut x = [0.0; 6];
                            x[3] = 0.5 * v(s as f64 + 0.5 * stage.time_fraction);
                            end1.advance(stage, &x);
                        }
                        end0.publish();
                        end1.publish();
                    }
                }
            }
        }
    }

    #[test]
    fn restore_returns_to_the_saved_history() {
        let (mut l, stages) = started(2e-5, Method::TwoStageDirk, 1.0);
        // Solving t = 0+ again replaces the value at t = 0.
        l.restore();
        assert!(l.hist.samples.is_empty());
        for stage in &stages.initial {
            let x = solution(&l, stage, 2.0);
            l.advance(stage, &x);
        }
        assert_eq!(l.hist.samples.len(), 1);
        assert_eq!(l.hist.samples[0].a[0][0], 4.0);
        // A step solved again from its start.
        let v = |place: f64| place;
        for _ in 0..6 {
            step(&mut l, &stages.regular, v);
        }
        l.save();
        let read = |l: &BergeronLine| -> Vec<f64> {
            stages
                .regular
                .iter()
                .map(|stage| received(l, stage))
                .collect()
        };
        let reads = read(&l);
        let latest = l.hist.samples.back().unwrap().a;
        for _ in 0..2 {
            step(&mut l, &stages.half_steps, |_| 100.0);
            assert_eq!(l.hist.step, 7);
            l.restore();
            assert_eq!(l.hist.step, 6);
            assert_eq!(l.hist.samples.back().unwrap().a, latest);
            let again = read(&l);
            assert_eq!(again, reads);
        }
        step(&mut l, &stages.regular, v);
        assert_eq!(l.hist.step, 7);
        // What the step read two travel times later is the ramp, not the
        // values of the steps that were given up.
        step(&mut l, &stages.regular, v);
        assert_eq!(received(&l, &stages.regular[1]), 2.0 * v(7.0));
    }

    /// An action 0.04 of a step before grid point 3, on a line of 2 steps at
    /// 1 V. The part up to the grid point is solved with the coefficient of one
    /// of 0.05 and gives 3 V; every step after it, in half steps, `v(place)`.
    /// The solutions of the first step after it that are in `given_up` come
    /// before the last one and are taken back.
    fn after_a_short_part(given_up: &[f64], v: impl Fn(f64) -> f64) -> (BergeronLine, Stages) {
        after_a_part_solved_as(0.05, given_up, v)
    }

    /// `after_a_short_part` with the coefficient of a part of `wide` of a step.
    fn after_a_part_solved_as(
        wide: f64,
        given_up: &[f64],
        v: impl Fn(f64) -> f64,
    ) -> (BergeronLine, Stages) {
        let (mut l, stages) = started(2e-5, Method::TwoStageDirk, 1.0);
        let h = stages.time_step_s;
        for _ in 0..2 {
            step(&mut l, &stages.regular, |_| 1.0);
        }
        l.begin_part(2.0 * h, 2.96 * h, false);
        for stage in &stages.regular {
            let x = solution(&l, stage, 1.0);
            l.advance(stage, &x);
        }
        l.after_action();
        l.begin_part(2.96 * h, 3.0 * h, true);
        let wide = Stage {
            alpha: 1.0 / (wide * h),
            c: 0.0,
            time_fraction: 1.0,
            commit: true,
        };
        let x = solution(&l, &wide, 3.0);
        l.advance(&wide, &x);
        l.save();
        for &v in given_up {
            step(&mut l, &stages.half_steps, |_| v);
            l.restore();
        }
        step(&mut l, &stages.half_steps, &v);
        (l, stages)
    }

    #[test]
    fn a_solution_given_up_after_an_action_leaves_no_trace() {
        // Bit by bit, whatever was tried before.
        let samples = |given_up: &[f64]| {
            let (l, _) = after_a_short_part(given_up, |place| place);
            let all = l.hist.samples.iter();
            all.map(|s| (s.fraction, s.marks, s.a.map(|a| a.map(f64::to_bits))))
                .collect::<Vec<_>>()
        };
        let alone = samples(&[]);
        for given_up in [&[100.0][..], &[100.0, -7.0], &[1e9]] {
            assert_eq!(samples(given_up), alone, "{given_up:?}");
        }
    }

    #[test]
    fn the_value_after_an_action_is_taken_back_from_where_the_first_solution_belongs() {
        // The circuit gives 3 V + 2 V per step from 2.96 + 0.05 = 3.01 on: a
        // straight line that begins at the action with 3 - 2 * 0.05 = 2.9 V. The
        // wave of an open end is twice its voltage.
        let (l, _) = after_a_short_part(&[], |place| 3.0 + 2.0 * (place - 3.01));
        let mark = l.hist.samples.iter().find(|s| s.marks != 0).unwrap();
        assert!((mark.fraction - 0.96).abs() < 1e-12, "{}", mark.fraction);
        assert!((mark.a[0][0] - 5.8).abs() < 1e-12, "{}", mark.a[0][0]);
    }

    #[test]
    fn a_second_solution_before_the_place_of_the_first_leaves_it() {
        // The first solution belongs to 2.96 + 0.8 = 3.76, the second one to 3.5:
        // the straight line through the two does not lead back to the action.
        let (l, _) = after_a_part_solved_as(0.8, &[], |_| 7.0);
        let mark = l.hist.samples.iter().find(|s| s.marks != 0).unwrap();
        assert_eq!(mark.a[0][0], 6.0);
    }

    #[test]
    fn restore_takes_back_what_a_frequency_dependent_line_replaced() {
        // Such a line replaces both samples, the value just after the action and
        // the first solution (`amend_after_action`), before the second solution.
        let (mut l, _) = after_a_short_part(&[], |place| place);
        l.after_action();
        let h = 1e-5;
        let part = Stages::new(Method::TwoStageDirk, h);
        l.begin_part(4.0 * h, 4.3 * h, false);
        let x = solution(&l, &part.regular[1], 5.0);
        l.advance(&part.regular[1], &x);
        l.save();
        let values = |l: &BergeronLine| l.hist.samples.iter().map(|s| s.a).collect::<Vec<_>>();
        let before = values(&l);
        l.amend_after_action(BOTH_ENDS, [[7.0; 3]; 2], [[8.0; 3]; 2]);
        assert_eq!(
            values(&l)
                .iter()
                .zip(&before)
                .filter(|(a, b)| a != b)
                .count(),
            2
        );
        l.restore();
        assert_eq!(values(&l), before);
    }

    #[test]
    fn an_action_leaves_the_values_before_and_after_it_at_its_grid_point() {
        // tau = 2 steps. 1 V up to grid point 3, where an action takes
        // effect; afterwards 3 V at the first stage and at the end of the
        // step (a jump), or 2 V and 4.83 V (a line through 1.17 V at the
        // grid point: no jump but a slope).
        for (first, second, after) in [
            (3.0, 3.0, 3.0),
            (2.0, 4.0, 2.0 - 2.0 * GAMMA / (1.0 - GAMMA)),
        ] {
            let (mut l, stages) = started(2e-5, Method::TwoStageDirk, 1.0);
            for _ in 0..3 {
                step(&mut l, &stages.regular, |_| 1.0);
            }
            l.save();
            for _ in 0..2 {
                l.after_action();
                step(&mut l, &stages.regular, |place| {
                    if place.fract() == 0.0 {
                        second
                    } else {
                        first
                    }
                });
                // The step that ends at grid point 5 reads values before the
                // action at its first stage (at 2 + gamma), and under 2S-DIRK
                // the value before it at its end (grid point 3) too. The
                // value after it is kept beside, marked for both ends.
                assert_eq!(received(&l, &stages.regular[0]), 2.0);
                assert_eq!(received(&l, &stages.regular[1]), 2.0);
                let mark = l.hist.samples.iter().find(|s| s.marks != 0).unwrap();
                assert_eq!((mark.fraction, mark.marks), (0.0, BOTH_ENDS));
                let kept = mark.a[0][0];
                assert!((kept - 2.0 * after).abs() < 1e-14, "{kept} {after}");
                // The next one reads the first solution after the action.
                step(&mut l, &stages.regular, |_| second);
                assert_eq!(received(&l, &stages.regular[0]), 2.0 * first);
                // Solved again from before the action: the same.
                l.restore();
            }
        }
    }

    #[test]
    fn the_steady_state_is_read_before_t_0() {
        let stages = Stages::new(Method::TwoStageDirk, 1e-5);
        let mut l = line(2.5e-5, 8.0);
        l.prepare(&stages).unwrap();
        let omega = 2.0 * std::f64::consts::PI * 50.0;
        let mut x = [Complex64::ZERO; 6];
        x[0] = Complex64::from_polar(100.0, 0.3);
        x[3] = Complex64::from_polar(90.0, -0.2);
        l.init_from_phasor(omega, &x);
        // The equation of the time domain holds with the phasors:
        // z I = V - e^{-j w tau} ((1 + rho)/2 A_other + (1 - rho)/2 A_own).
        let i = l.currents_phasor(omega, &x);
        let (_, a) = l.c.steady.unwrap();
        let Mode { z, rho, tau } = l.c.modes[0];
        let p = Complex64::from_polar(1.0, -omega * tau);
        for end in 0..2 {
            let e = p * (a[1 - end][0] * (0.5 * (1.0 + rho)) + a[end][0] * (0.5 * (1.0 - rho)));
            let residual = i[end][0] * z - (x[3 * end] - e);
            assert!(residual.norm() < 1e-12, "{residual}");
            assert!((a[end][0] - (x[3 * end] + i[end][0] * (rho * z))).norm() < 1e-12);
        }
        // The first stage of the first step reads the sine at gamma h - tau.
        let got = l.history(&stages.regular[0]).e[0][0];
        let t = GAMMA * 1e-5 - tau;
        let wave = |a: Complex64| (a * Complex64::from_polar(2.0_f64.sqrt(), omega * t)).re;
        let expected = 0.5 * (1.0 + rho) * wave(a[1][0]) + 0.5 * (1.0 - rho) * wave(a[0][0]);
        assert!((got - expected).abs() < 1e-12, "{got} {expected}");
    }

    #[test]
    fn the_ends_have_no_common_matrix_entry() {
        struct Entries(Vec<(usize, usize)>);
        impl Stamp for Entries {
            fn add(&mut self, row: usize, col: usize, _value: f64) {
                self.0.push((row, col));
            }
        }
        let l = line(2e-5, 8.0);
        let mut m = Entries(Vec::new());
        l.structure(&mut m);
        let [from, to] = l.decoupled_ends().unwrap();
        assert_eq!(
            (from.as_slice(), to.as_slice()),
            (&[0, 1, 2][..], &[3, 4, 5][..])
        );
        assert!(!m.0.is_empty());
        for (row, col) in m.0 {
            assert_eq!(from.contains(&row), from.contains(&col), "({row}, {col})");
        }
    }

    #[test]
    fn place_stays_at_the_stage_fraction_when_a_grid_time_rounds_down() {
        // (27.0 * 1e-5) / 1e-5 < 27.0 in IEEE 754: a part spanning [t0, t1]
        // must place its stages at their fractions, not collapse to zero.
        let h = 1e-5;
        let step_num = 27_u64;
        assert!((step_num as f64 * h) / h < step_num as f64);
        let (mut l, stages) = started(h, Method::TwoStageDirk, 1.0);
        for _ in 0..step_num {
            step(&mut l, &stages.regular, |_| 1.0);
        }
        let t0 = step_num as f64 * h;
        let t1 = (step_num + 1) as f64 * h;
        l.begin_part(t0, t1, true);
        let p0 = l.hist.place(&stages.regular[0]);
        let p1 = l.hist.place(&stages.regular[1]);
        assert!((p0 - GAMMA).abs() < 1e-14, "p0 = {p0}");
        assert_eq!(p1, 1.0);
    }

    /// Advances `l` over one part [a, b] of the present step (fractions of
    /// the step) with the regular stages and `v(place)`.
    fn part(l: &mut BergeronLine, stages: &Stages, a: f64, b: f64, v: impl Fn(f64) -> f64) {
        let (h, s) = (stages.time_step_s, l.hist.step as f64);
        l.begin_part((s + a) * h, (s + b) * h, b >= 1.0);
        for stage in &stages.regular {
            let x = solution(l, stage, v(s + l.hist.place(stage)));
            l.advance(stage, &x);
        }
    }

    /// A line of 2S-DIRK (h = 10 us, travel time `q` steps) whose history
    /// holds cells of every kind: regular steps, steps split into parts of
    /// 0.37 and 0.63 and of 0.21 and 0.79, and half steps of backward Euler,
    /// with `v(place)` at end 0 (it sends 2 v).
    fn varied_cells(q: f64, steps: u64, v: impl Fn(f64) -> f64) -> (BergeronLine, Stages) {
        let (mut l, stages) = started(q * 1e-5, Method::TwoStageDirk, v(0.0));
        for s in 0..steps {
            match s % 6 {
                1 => {
                    part(&mut l, &stages, 0.0, 0.37, &v);
                    part(&mut l, &stages, 0.37, 1.0, &v);
                }
                3 => step(&mut l, &stages.half_steps, &v),
                4 => {
                    part(&mut l, &stages, 0.0, 0.21, &v);
                    part(&mut l, &stages, 0.21, 1.0, &v);
                }
                _ => step(&mut l, &stages.regular, &v),
            }
        }
        (l, stages)
    }

    /// The cells of `h` (`LineConst::remap`): for every sample kept, the
    /// number of its cell (counted from the first kept; `None` for the
    /// sample that ends the cell before them), and the place where each cell
    /// ends (in steps from t = 0).
    fn cells_of(h: &History<3>) -> (Vec<Option<usize>>, Vec<f64>, f64) {
        let count = h.dropped + h.samples.len() as u64;
        let (mut cell, mut ends, mut start) = (Vec::new(), Vec::new(), None);
        for number in h.dropped..count {
            let i = h.first.partition_point(|&f| f <= number);
            let step = h.first_step as f64 + i as f64 - 1.0;
            let s = h.sample(number);
            assert_eq!(s.marks, 0);
            if start.is_none() {
                assert!(s.ends);
                start = Some(step + s.fraction);
                cell.push(None);
                continue;
            }
            cell.push(Some(ends.len()));
            if s.ends {
                ends.push(step + s.fraction);
            }
        }
        (cell, ends, start.unwrap())
    }

    #[test]
    fn the_remap_on_regular_steps_is_the_straight_line_of_the_same_place() {
        // tau = 7.3 steps: a stage of a regular step reads its own place in
        // the steps 7 and 8 back, by 0.7 and 0.3, as the trapezoidal rule
        // reads after the lock (`Taps::straight`).
        let q = 7.3;
        let (mut l, stages) = started(q * 1e-5, Method::TwoStageDirk, 0.4);
        let v = |place: f64| (place * 0.83).sin() + 0.4 * (place * 0.21).cos();
        for _ in 0..20 {
            step(&mut l, &stages.regular, v);
        }
        let straight = Taps::straight(q);
        assert_eq!((straight.nearest, straight.count), (7, 2));
        let m = l.hist.step as f64;
        for (j, stage) in stages.regular.iter().enumerate() {
            let x = stage.time_fraction;
            let cell = ReadCell {
                t0: m,
                t1: m + 1.0,
                role: j,
                stages: 2,
            };
            let got = l.c.remap(&l.hist, 0, 0, cell);
            let expected = straight.weights[0] * 2.0 * v(m - 7.0 + x)
                + straight.weights[1] * 2.0 * v(m - 8.0 + x);
            assert!(
                (got - expected).abs() < 1e-14,
                "stage {j}: {got} {expected}"
            );
            // Read from the kept values, to the bit as from the samples.
            let kept = LineConst::remap_kept(&l.hist, 0, 0, cell, m - q, m + 1.0 - q, 0.0);
            let searched = LineConst::remap_samples(&l.hist, 0, 0, cell, m - q, m + 1.0 - q, 0.0);
            assert_eq!(kept.map(f64::to_bits), Some(searched.to_bits()));
        }
    }

    #[test]
    fn the_remap_reads_every_cell_by_weights_that_cannot_make_a_line_grow() {
        // On cells of every kind and length, read by cells of other lengths
        // (half steps of one stage among them), the weight w_nj with which
        // the cell n reads the cell j (`remap` of a history that holds 1 in
        // the cell j and 0 elsewhere) is not negative, the weights of a cell
        // read add up to 1, and those of a cell j weighted by the lengths L_n
        // of the cells that read it add up to at most its length L_j.
        let q = 23.37;
        let (l, _) = varied_cells(q, 40, |p| p.sin());
        let (cell, ends, start) = cells_of(&l.hist);
        let lengths: Vec<f64> = (0..ends.len())
            .map(|j| ends[j] - if j == 0 { start } else { ends[j - 1] })
            .collect();
        assert!(lengths.contains(&0.5) && lengths.iter().any(|&x| x < 0.3));
        // Cells that read, from 1 step after the first kept to the present
        // step, moved back by the travel time.
        let (from, to) = (l.hist.first_step as f64 + 1.0, l.hist.step as f64);
        let mut read = Vec::new();
        let mut t = from;
        for length in [0.5, 0.5, 1.0, 0.43, 0.57, 1.0, 0.11, 0.89, 1.0]
            .iter()
            .cycle()
        {
            if t + length > to {
                break;
            }
            // A half step of one stage, else two.
            read.push((t, t + length, if *length == 0.5 { 1 } else { 2 }));
            t += length;
        }
        assert!(read.len() > 15);
        // columns[j][n] = w_nj.
        let columns: Vec<Vec<f64>> = (0..lengths.len())
            .map(|j| {
                let mut h = l.hist.clone();
                // Read from the samples alone.
                h.one_cell.fill(false);
                for (s, c) in h.samples.iter_mut().zip(&cell) {
                    s.a[0][0] = if *c == Some(j) { 1.0 } else { 0.0 };
                }
                read.iter()
                    .map(|&(t0, t1, stages)| {
                        let by_role: Vec<f64> = (0..stages)
                            .map(|role| {
                                let c = ReadCell {
                                    t0: t0 + q,
                                    t1: t1 + q,
                                    role,
                                    stages,
                                };
                                l.c.remap(&h, 0, 0, c)
                            })
                            .collect();
                        // The same weights for every stage.
                        assert!(by_role.iter().all(|&x| x == by_role[0]), "{by_role:?}");
                        by_role[0]
                    })
                    .collect()
            })
            .collect();
        let weights: Vec<Vec<f64>> = (0..read.len())
            .map(|n| columns.iter().map(|column| column[n]).collect())
            .collect();
        for (n, row) in weights.iter().enumerate() {
            assert!(row.iter().all(|&w| w >= 0.0), "cell {n}: {row:?}");
            let sum: f64 = row.iter().sum();
            assert!((sum - 1.0).abs() < 1e-12, "cell {n}: {sum}");
        }
        for (j, &length) in lengths.iter().enumerate() {
            let column: f64 = read
                .iter()
                .zip(&weights)
                .map(|(&(t0, t1, _), row)| (t1 - t0) * row[j])
                .sum();
            assert!(column <= length + 1e-12, "cell {j}: {column} > {length}");
        }
    }

    #[test]
    fn the_remap_maps_two_stages_to_one_by_the_weights_of_the_method() {
        // A half step of backward Euler (one stage) that lies within a
        // regular step one travel time back reads (1 - gamma) x_gamma +
        // gamma x_1 of its two stages; both stages of a cell that lies
        // within a half step read its one value.
        let q = 10.1;
        let v = |place: f64| 1.0 + place * place;
        let (mut l, stages) = started(q * 1e-5, Method::TwoStageDirk, v(0.0));
        for _ in 0..12 {
            step(&mut l, &stages.regular, v);
        }
        step(&mut l, &stages.half_steps, v);
        for _ in 0..2 {
            step(&mut l, &stages.regular, v);
        }
        let m = l.hist.step as f64;
        // [m + 0.2, m + 0.7] reads [m - 9.9, m - 9.4], within the regular
        // step m - 10.
        let cell = ReadCell {
            t0: m + 0.2,
            t1: m + 0.7,
            role: 0,
            stages: 1,
        };
        let got = l.c.remap(&l.hist, 0, 0, cell);
        let s = m - 10.0;
        let expected = 2.0 * ((1.0 - GAMMA) * v(s + GAMMA) + GAMMA * v(s + 1.0));
        assert!(
            (got - expected).abs() < 1e-13 * expected,
            "{got} {expected}"
        );
        // The half step was step 12: its first half [12, 12.5] holds
        // 2 v(12.5).
        for role in 0..2 {
            let cell = ReadCell {
                t0: 12.1 + q,
                t1: 12.4 + q,
                role,
                stages: 2,
            };
            let got = l.c.remap(&l.hist, 0, 0, cell);
            assert!((got - 2.0 * v(12.5)).abs() < 1e-13 * got, "{role}: {got}");
        }
    }

    #[test]
    fn a_part_of_a_cell_sees_its_share_of_the_change_over_the_cell() {
        // A wave a + b t on regular steps, read by parts within one of them: the
        // two stages of a part differ by the change over the part, however short it
        // is (#438), and their mean by the weights b is that of the step. A part as
        // long as the step reads its values themselves, to the bit.
        let q = 10.1;
        let v = |place: f64| 1.0 + 0.25 * place;
        let (mut l, stages) = started(q * 1e-5, Method::TwoStageDirk, v(0.0));
        for _ in 0..14 {
            step(&mut l, &stages.regular, v);
        }
        // The whole step 5 one travel time back.
        let read = |t0: f64, t1: f64| {
            [0, 1].map(|role| {
                let cell = ReadCell {
                    t0: t0 + q,
                    t1: t1 + q,
                    role,
                    stages: 2,
                };
                l.c.remap(&l.hist, 0, 0, cell)
            })
        };
        for (t0, length) in [(5.0, 0.6), (5.3, 0.3), (5.3, 1e-3), (5.999, 1e-6)] {
            let [first, second] = read(t0, t0 + length);
            let change = 2.0 * 0.25 * (1.0 - GAMMA) * length;
            assert!(
                (second - first - change).abs() < 1e-13,
                "{length}: {first} {second}"
            );
            let mean = (1.0 - GAMMA) * first + GAMMA * second;
            assert!((mean - 2.0 * v(5.5)).abs() < 1e-13, "{length}: {mean}");
        }
        let whole = read(5.0, 6.0);
        assert!((whole[0] - 2.0 * v(5.0 + GAMMA)).abs() < 1e-13);
        assert!((whole[1] - 2.0 * v(6.0)).abs() < 1e-13);
        assert_eq!(super::stage_of_part([3.0, 7.0], 0, 0.4, 0.4), 3.0);
        assert_eq!(super::stage_of_part([3.0, 7.0], 1, 0.9, 0.4), 7.0);
    }

    #[test]
    fn no_cut_of_a_cell_reads_more_than_the_cell_holds() {
        // The norm of the energy bound, |x|^2 = x' M x with M = [[2 g, 1 - 3 g],
        // [1 - 3 g, 4 g - 1]]: the parts of a cell, weighted by their lengths,
        // read at most what the cell holds, for any values and any cut.
        let g = GAMMA;
        let norm = |x: [f64; 2]| {
            2.0 * g * x[0] * x[0]
                + 2.0 * (1.0 - 3.0 * g) * x[0] * x[1]
                + (4.0 * g - 1.0) * x[1] * x[1]
        };
        for k in 0..200 {
            let angle = 0.0314 * f64::from(k);
            let values = [angle.cos(), angle.sin()];
            for cut in [
                vec![1.0],
                vec![0.5, 0.5],
                vec![0.9, 0.1],
                vec![0.2, 0.7, 0.1],
            ] {
                let read: f64 = cut
                    .iter()
                    .map(|&r| {
                        r * norm([0, 1].map(|rank| super::stage_of_part(values, rank, r, 1.0)))
                    })
                    .sum();
                assert!(read <= norm(values) + 1e-14, "{values:?} {cut:?}");
            }
        }
    }

    #[test]
    fn the_remap_reads_the_kept_values_as_the_samples() {
        // On a history of cells of every kind, `remap_kept` reads what
        // `remap_samples` does, to the bit, wherever every cell it reads is
        // a regular step, and declines elsewhere.
        let q = 13.6;
        let (l, _) = varied_cells(q, 60, |p| (p * 0.7).sin() + 0.1 * p);
        let (mut kept, mut declined) = (0, 0);
        let mut t0 = l.hist.first_step as f64 + 0.5;
        while t0 + 1.0 < l.hist.step as f64 {
            for (length, role, stages) in [(1.0, 0, 2), (1.0, 1, 2), (0.5, 0, 1), (0.37, 1, 2)] {
                let cell = ReadCell {
                    t0: t0 + q,
                    t1: t0 + q + length,
                    role,
                    stages,
                };
                let (a, b) = (t0, t0 + length);
                let searched = LineConst::remap_samples(&l.hist, 0, 0, cell, a, b, 0.25);
                match LineConst::remap_kept(&l.hist, 0, 0, cell, a, b, 0.25) {
                    Some(x) => {
                        kept += 1;
                        assert_eq!(x.to_bits(), searched.to_bits(), "{t0} {length}");
                    }
                    None => declined += 1,
                }
            }
            t0 += 0.29;
        }
        assert!(kept > 30 && declined > 30, "{kept} {declined}");
    }

    #[derive(Clone, Copy)]
    struct ApartStep {
        use_views: bool,
        split_end0: bool,
        act_end0: bool,
        act_end1: bool,
        half_end1: bool,
    }

    /// Runs one step apart on `l` using either `ends_apart` (`use_views = true`)
    /// or `end_alone` (`rhs_end` / `advance_end` / `begin_part_end` /
    /// `after_action_end`), returning the `rhs` samples read at both ends and
    /// the currents recorded at the grid point.
    fn step_apart_case(
        l: &mut BergeronLine,
        method: Method,
        stages: &Stages,
        h: f64,
        cfg: ApartStep,
        v: impl Fn(f64) -> f64,
    ) -> (Vec<[u64; 6]>, [u64; 6]) {
        let s = l.hist.step;
        let t0 = s as f64 * h;
        let parts: Vec<(f64, f64)> = if cfg.split_end0 {
            vec![(t0, t0 + 0.3 * h), (t0 + 0.3 * h, t0 + h)]
        } else {
            vec![(t0, t0 + h)]
        };
        let end1_stages = if cfg.half_end1 {
            &stages.half_steps
        } else {
            &stages.regular
        };
        let mut reads = Vec::new();
        if cfg.use_views {
            let [mut end0, mut end1] = l.ends_apart();
            for (k, &(ta, te)) in parts.iter().enumerate() {
                let split = parts.len() > 1;
                if split {
                    end0.begin_part(ta, te, k + 1 == parts.len());
                }
                if cfg.act_end0 && ((!split && k == 0) || (split && k == 1)) {
                    end0.after_action();
                }
                let part = Stages::new(method, te - ta);
                let these = if split {
                    &part.regular
                } else {
                    &stages.regular
                };
                for stage in these {
                    let mut b = [0.0; 6];
                    end0.rhs(stage, &mut b);
                    reads.push(b.map(f64::to_bits));
                    let place = (ta + stage.time_fraction * (te - ta)) / h;
                    let mut x = [0.0; 6];
                    x[0] = v(place);
                    x[1] = 0.5 * v(place + 0.25);
                    end0.advance(stage, &x);
                }
            }
            if cfg.act_end1 {
                end1.after_action();
            }
            for stage in end1_stages {
                let mut b = [0.0; 6];
                end1.rhs(stage, &mut b);
                reads.push(b.map(f64::to_bits));
                let place = s as f64 + stage.time_fraction;
                let mut x = [0.0; 6];
                x[3] = 0.6 * v(place + 0.5);
                x[4] = -0.3 * v(place);
                end1.advance(stage, &x);
            }
            end0.publish();
            end1.publish();
        } else {
            for (k, &(ta, te)) in parts.iter().enumerate() {
                let split = parts.len() > 1;
                if split {
                    l.begin_part_end(0, ta, te, k + 1 == parts.len());
                }
                if cfg.act_end0 && ((!split && k == 0) || (split && k == 1)) {
                    l.after_action_end(0);
                }
                let part = Stages::new(method, te - ta);
                let these = if split {
                    &part.regular
                } else {
                    &stages.regular
                };
                for stage in these {
                    let mut b = [0.0; 6];
                    l.rhs_end(0, stage, &mut b);
                    reads.push(b.map(f64::to_bits));
                    let place = (ta + stage.time_fraction * (te - ta)) / h;
                    let mut x = [0.0; 6];
                    x[0] = v(place);
                    x[1] = 0.5 * v(place + 0.25);
                    l.advance_end(0, stage, &x);
                }
            }
            if cfg.act_end1 {
                l.after_action_end(1);
            }
            for stage in end1_stages {
                let mut b = [0.0; 6];
                l.rhs_end(1, stage, &mut b);
                reads.push(b.map(f64::to_bits));
                let place = s as f64 + stage.time_fraction;
                let mut x = [0.0; 6];
                x[3] = 0.6 * v(place + 0.5);
                x[4] = -0.3 * v(place);
                l.advance_end(1, stage, &x);
            }
        }
        let currents = std::array::from_fn(|k| l.current_at_grid(k).to_bits());
        (reads, currents)
    }

    /// Runs one whole-circuit regular step on `l`, returning the `rhs` bits of
    /// every stage.
    fn step_whole_case(
        l: &mut BergeronLine,
        stages: &Stages,
        h: f64,
        v: impl Fn(f64) -> f64,
    ) -> Vec<[u64; 6]> {
        let s = l.hist.step;
        let t0 = s as f64 * h;
        let mut reads = Vec::new();
        for stage in &stages.regular {
            let mut b = [0.0; 6];
            l.rhs(t0, stage, &mut b);
            reads.push(b.map(f64::to_bits));
            let place = s as f64 + stage.time_fraction;
            let mut x = [0.0; 6];
            x[0] = v(place);
            x[1] = 0.5 * v(place + 0.25);
            x[3] = 0.6 * v(place + 0.5);
            x[4] = -0.3 * v(place);
            l.advance(stage, &x);
        }
        reads
    }

    #[test]
    fn lazy_apart_remerges_and_matches_pinned_to_the_bit() {
        let h = 1e-5;
        let v = |place: f64| (1.3 * place).sin() + 0.25 * (0.41 * place).cos() + 0.1 * place;
        for method in [Method::TwoStageDirk, Method::Trapezoidal] {
            for use_views in [false, true] {
                for (tau, resistance) in [(2.4e-5, 0.0), (3.7e-5, 4.0), (3e-5 * (1.0 + 1e-13), 0.0)]
                {
                    let stages = Stages::new(method, h);
                    let mut lazy = line(tau, resistance);
                    let mut pinned = line(tau, resistance);
                    lazy.prepare(&stages).unwrap();
                    pinned.prepare(&stages).unwrap();
                    assert!(lazy.apart());
                    pinned.split();
                    assert!(lazy.apart.is_none());
                    assert!(pinned.apart.as_ref().is_some_and(|a| a.pinned));
                    for l in [&mut lazy, &mut pinned] {
                        for stage in &stages.initial {
                            let x = solution(l, stage, 1.0);
                            l.advance(stage, &x);
                        }
                    }
                    let keep = lazy.c.keep;
                    // Phase 1: synchronized whole steps stay on a single history.
                    for s in 0..5 {
                        assert_eq!(
                            step_whole_case(&mut lazy, &stages, h, v),
                            step_whole_case(&mut pinned, &stages, h, v),
                            "phase 1 {method:?} views={use_views} tau={tau} step={s}"
                        );
                        assert!(lazy.apart.is_none());
                    }
                    // Phase 2: apart steps with actions and splits materialize `Apart` lazily.
                    for (split_end0, act_end0, act_end1) in
                        [(true, true, false), (false, false, true)]
                    {
                        let cfg = ApartStep {
                            use_views,
                            split_end0,
                            act_end0,
                            act_end1,
                            half_end1: false,
                        };
                        assert_eq!(
                            step_apart_case(&mut lazy, method, &stages, h, cfg, v),
                            step_apart_case(&mut pinned, method, &stages, h, cfg, v),
                            "phase 2 {method:?} views={use_views} tau={tau}"
                        );
                        assert!(lazy.apart.as_ref().is_some_and(|a| !a.pinned));
                    }
                    // Phase 3: synchronized whole steps re-merge after `keep + 2` clean steps.
                    // Trapezoidal leaves `Action::Sampled` for the first step after an action,
                    // so allow one extra step before the clean run begins.
                    let extra = u64::from(method == Method::Trapezoidal);
                    for s in 0..keep + 2 + extra {
                        assert_eq!(
                            step_whole_case(&mut lazy, &stages, h, v),
                            step_whole_case(&mut pinned, &stages, h, v),
                            "phase 3 {method:?} views={use_views} tau={tau} step={s}"
                        );
                        if s + 1 < keep + 2 {
                            assert!(lazy.apart.is_some());
                        }
                    }
                    assert!(
                        lazy.apart.is_none(),
                        "{method:?} views={use_views} tau={tau} did not re-merge"
                    );
                    assert!(pinned.apart.is_some());
                    // Phase 4: continued single-history steps match pinned to the bit.
                    for s in 0..5 {
                        assert_eq!(
                            step_whole_case(&mut lazy, &stages, h, v),
                            step_whole_case(&mut pinned, &stages, h, v),
                            "phase 4 {method:?} views={use_views} tau={tau} step={s}"
                        );
                        assert!(lazy.apart.is_none());
                    }
                    // Phase 5: a second apart action re-materializes `Apart`, then re-merges again.
                    let resplit = ApartStep {
                        use_views,
                        split_end0: true,
                        act_end0: false,
                        act_end1: true,
                        half_end1: false,
                    };
                    assert_eq!(
                        step_apart_case(&mut lazy, method, &stages, h, resplit, v),
                        step_apart_case(&mut pinned, method, &stages, h, resplit, v),
                        "phase 5 {method:?} views={use_views} tau={tau}"
                    );
                    assert!(lazy.apart.as_ref().is_some_and(|a| !a.pinned));
                    for s in 0..keep + 2 + extra {
                        assert_eq!(
                            step_whole_case(&mut lazy, &stages, h, v),
                            step_whole_case(&mut pinned, &stages, h, v),
                            "phase 6 {method:?} views={use_views} tau={tau} step={s}"
                        );
                    }
                    assert!(lazy.apart.is_none());
                    for s in 0..4 {
                        assert_eq!(
                            step_whole_case(&mut lazy, &stages, h, v),
                            step_whole_case(&mut pinned, &stages, h, v),
                            "phase 7 {method:?} views={use_views} tau={tau} step={s}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn lazy_apart_remerges_and_resplits_under_cell_remap() {
        let h = 1e-5;
        let stages = Stages::new(Method::TwoStageDirk, h);
        let v = |place: f64| (0.9 * place).sin() - 0.3 * (0.27 * place).cos() + 0.05 * place;
        let mut lazy = line(3.6e-5, 3.0);
        let mut pinned = line(3.6e-5, 3.0);
        lazy.prepare(&stages).unwrap();
        pinned.prepare(&stages).unwrap();
        assert!(lazy.hist.places.iter().all(Option::is_some));
        pinned.split();
        for l in [&mut lazy, &mut pinned] {
            for stage in &stages.initial {
                let x = solution(l, stage, 0.5);
                l.advance(stage, &x);
            }
        }
        // Drive both ends past `LOCK_ACTIONS` with mixed split steps and half steps
        // so 2S-DIRK cell remap is active on both ends.
        for s in 0..LOCK_ACTIONS {
            let cfg = ApartStep {
                use_views: true,
                split_end0: s % 2 == 0,
                act_end0: s % 2 == 0,
                act_end1: s % 2 == 1,
                half_end1: s % 3 == 1,
            };
            assert_eq!(
                step_apart_case(&mut lazy, Method::TwoStageDirk, &stages, h, cfg, v),
                step_apart_case(&mut pinned, Method::TwoStageDirk, &stages, h, cfg, v),
                "lock step {s}"
            );
        }
        let apart_hist = &lazy.apart.as_ref().unwrap().hist;
        assert!(lazy
            .c
            .remap_cell(
                [&lazy.hist, apart_hist],
                &lazy.hist,
                &stages.regular[0],
                Some(0)
            )
            .is_some());
        // `keep + 2` clean steps re-merge while keeping remap active and `one_cell` intact.
        let keep = lazy.c.keep;
        for s in 0..keep + 2 {
            assert_eq!(
                step_whole_case(&mut lazy, &stages, h, v),
                step_whole_case(&mut pinned, &stages, h, v),
                "remerge step {s}"
            );
        }
        assert!(lazy.apart.is_none());
        assert!(lazy.hist.actions[0] + lazy.hist.actions[1] >= LOCK_ACTIONS);
        assert!(lazy.hist.one_cell_of(lazy.hist.step - 1).is_some());
        assert!(lazy
            .c
            .remap_cell(
                [&lazy.hist, &lazy.hist],
                &lazy.hist,
                &stages.regular[0],
                Some(0)
            )
            .is_some());
        // Whole steps under single-history remap match pinned bit for bit.
        for s in 0..6 {
            assert_eq!(
                step_whole_case(&mut lazy, &stages, h, v),
                step_whole_case(&mut pinned, &stages, h, v),
                "single-history remap step {s}"
            );
            assert!(lazy.apart.is_none());
        }
        // Re-split on demand under active remap (using both `ends_apart` and `end_alone`),
        // then re-merge once more.
        for use_views in [true, false] {
            let cfg = ApartStep {
                use_views,
                split_end0: true,
                act_end0: true,
                act_end1: true,
                half_end1: true,
            };
            assert_eq!(
                step_apart_case(&mut lazy, Method::TwoStageDirk, &stages, h, cfg, v),
                step_apart_case(&mut pinned, Method::TwoStageDirk, &stages, h, cfg, v),
                "resplit views={use_views}"
            );
            assert!(lazy.apart.is_some());
            for s in 0..keep + 2 {
                assert_eq!(
                    step_whole_case(&mut lazy, &stages, h, v),
                    step_whole_case(&mut pinned, &stages, h, v),
                    "second remerge views={use_views} step={s}"
                );
            }
            assert!(lazy.apart.is_none());
            for s in 0..4 {
                assert_eq!(
                    step_whole_case(&mut lazy, &stages, h, v),
                    step_whole_case(&mut pinned, &stages, h, v),
                    "after second remerge views={use_views} step={s}"
                );
            }
        }
    }

    #[test]
    fn explicit_split_is_pinned_and_does_not_remerge() {
        let h = 1e-5;
        let stages = Stages::new(Method::TwoStageDirk, h);
        let v = |place: f64| (0.7 * place).sin() + 1.0;
        let mut l = line(2.4e-5, 0.0);
        l.prepare(&stages).unwrap();
        l.split();
        assert!(l.apart.as_ref().is_some_and(|a| a.pinned));
        for stage in &stages.initial {
            let x = solution(&l, stage, 1.0);
            l.advance(stage, &x);
        }
        let keep = l.c.keep;
        for _ in 0..keep + 10 {
            step_whole_case(&mut l, &stages, h, v);
            assert!(l.apart.as_ref().is_some_and(|a| a.pinned));
        }
        step_apart_case(
            &mut l,
            Method::TwoStageDirk,
            &stages,
            h,
            ApartStep {
                use_views: true,
                split_end0: true,
                act_end0: true,
                act_end1: false,
                half_end1: false,
            },
            v,
        );
        for _ in 0..keep + 10 {
            step_whole_case(&mut l, &stages, h, v);
            assert!(l.apart.as_ref().is_some_and(|a| a.pinned));
        }
    }

    /// Time of `rhs` and `advance` per line and step in a ring of n lines,
    /// against the three elements of a pi section (not run in CI; pin it to
    /// one core, see `bergeron_ring_per_step` in tests/benchmark.rs):
    ///
    /// cargo test --release -p openkeito-core --lib -- --ignored --nocapture --test-threads=1 time_of_the_elements
    #[test]
    #[ignore = "run by hand with --release"]
    fn time_of_the_elements_of_a_ring() {
        use crate::clock::Stopwatch;

        use crate::element::{CapacitanceMatrix, CoupledRl};
        use openkeito_model::{line_modes, LineParameters};

        let per_km = LineParameters::Sequence {
            r1_ohm_per_km: 0.03,
            l1_h_per_km: 0.9e-3,
            c1_f_per_km: 12.7e-9,
            r0_ohm_per_km: 0.2,
            l0_h_per_km: 3e-3,
            c0_f_per_km: 7e-9,
        };
        let stages = Stages::new(Method::TwoStageDirk, 1e-5);
        let steps = 20_000;
        println!("| Lines | Elements | rhs (ns/line/step) | advance (ns/line/step) |");
        println!("|---|---|---|---|");
        for n in [10, 30, 100, 300, 1000] {
            let bus = |k: usize| {
                let k = k % n;
                [Some(3 * k), Some(3 * k + 1), Some(3 * k + 2)]
            };
            let modes = line_modes(&per_km, 10.0).unwrap();
            let (r, l, c) = per_km.matrices();
            let scale = |m: &Vec<Vec<f64>>, f: f64| -> super::super::Mat3 {
                std::array::from_fn(|i| std::array::from_fn(|j| m[i][j] * f))
            };
            for kind in ["bergeron", "pi"] {
                let mut elements: Vec<Box<dyn Element>> = Vec::new();
                for k in 0..n {
                    if kind == "bergeron" {
                        elements.push(Box::new(BergeronLine::new(
                            format!("L{k}"),
                            bus(k),
                            bus(k + 1),
                            &modes,
                        )));
                    } else {
                        elements.push(Box::new(CoupledRl::new(
                            format!("L{k}"),
                            3,
                            bus(k),
                            bus(k + 1),
                            scale(&r, 10.0),
                            scale(&l, 10.0),
                        )));
                        for end in [k, k + 1] {
                            elements.push(Box::new(CapacitanceMatrix::new(
                                format!("C{k}"),
                                3,
                                bus(end),
                                [None; 3],
                                scale(&c, 5.0),
                            )));
                        }
                    }
                }
                for e in elements.iter_mut() {
                    e.prepare(&stages).unwrap();
                }
                let mut x = vec![0.0; 3 * n];
                let mut b = vec![0.0; 3 * n];
                for stage in &stages.initial {
                    for e in elements.iter_mut() {
                        e.advance(stage, &x);
                    }
                }
                let mut best = (f64::INFINITY, f64::INFINITY);
                for _ in 0..5 {
                    let (mut in_rhs, mut in_advance) = (0.0, 0.0);
                    for step in 0..steps {
                        for stage in &stages.regular {
                            b.fill(0.0);
                            let started = Stopwatch::start();
                            for e in &elements {
                                e.rhs(0.0, stage, &mut b);
                            }
                            in_rhs += started.elapsed_s();
                            // Any solution: a sine and what the sources hold.
                            for (k, v) in x.iter_mut().enumerate() {
                                *v = (0.003 * step as f64 + k as f64).sin() + 1e-3 * b[k];
                            }
                            let started = Stopwatch::start();
                            for e in elements.iter_mut() {
                                e.advance(stage, &x);
                            }
                            in_advance += started.elapsed_s();
                        }
                    }
                    best = (best.0.min(in_rhs), best.1.min(in_advance));
                }
                let per = 1e9 / (steps as f64 * n as f64);
                println!(
                    "| {n} | {kind} | {:.1} | {:.1} |",
                    best.0 * per,
                    best.1 * per
                );
            }
        }
    }

    /// The ring of tests/benchmark.rs with lines of `line_type`.
    fn ring(n: usize, line_type: &str) -> openkeito_model::Model {
        let w = 2.0 * std::f64::consts::PI * 50.0;
        let mut c = Vec::new();
        for k in 0..n {
            let next = (k + 1) % n;
            c.push(format!(
                r#"{{"type": "{line_type}", "name": "L{k}", "buses": ["b{k}", "b{next}"], "length_km": 10.0,
                "per_km": {{"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3, "c1_f_per_km": 12.7e-9,
                "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}}}"#
            ));
            let (p, q, v) = (10e6_f64, 3e6_f64, 66e3_f64);
            let s2 = p * p + q * q;
            let (r, l) = (v * v * p / s2, v * v * q / s2 / w);
            c.push(format!(
                r#"{{"type": "coupled_rl", "name": "LD{k}", "buses": ["b{k}", "gnd"],
                "impedance": {{"type": "sequence", "r1_ohm": {r}, "l1_h": {l}, "r0_ohm": {r}, "l0_h": {l}}}}}"#
            ));
            if k % 10 == 0 {
                let ls = 0.1 / w;
                c.push(format!(
                    r#"{{"type": "three_phase_source", "name": "G{k}", "bus": "g{k}", "line_voltage_rms_v": 11e3,
                    "frequency_hz": 50.0, "impedance": {{"type": "sequence", "r1_ohm": 0.01, "l1_h": {ls}, "r0_ohm": 0.01, "l0_h": {ls}}}}}"#
                ));
                c.push(format!(
                    r#"{{"type": "three_phase_transformer", "name": "T{k}", "buses": ["b{k}", "g{k}"],
                    "vector_group": "YNd11", "rated_voltage_kv": [66.0, 11.0], "rated_power_mva": 100.0,
                    "rated_frequency_hz": 50.0, "impedance_percent": 12.0, "resistance_percent": 0.3,
                    "no_load_current_percent": 0.2, "no_load_loss_kw": 50.0}}"#
                ));
            }
        }
        let text = format!(
            r#"{{"format": "openkeito-model", "version": "0.5",
            "simulation": {{"time_step_s": 1e-5, "end_time_s": 0.2}},
            "components": [{}]}}"#,
            c.join(",\n")
        );
        openkeito_model::load_str(&text).unwrap().model.into_model()
    }

    /// Where a step of the ring spends its time, per kind of line (not run
    /// in CI; pin it to one core, see `bergeron_ring_per_step` in
    /// tests/benchmark.rs):
    ///
    /// cargo test --release -p openkeito-core --lib -- --ignored --nocapture --test-threads=1 time_of_a_step
    #[test]
    #[ignore = "run by hand with --release"]
    fn time_of_a_step_of_the_ring_by_part() {
        use crate::clock::Stopwatch;

        let stages = Stages::new(Method::TwoStageDirk, 1e-5);
        let steps = 20_000;
        println!("| Buses | Line | Unknowns | rhs | solve | advance | sum (us/step) |");
        println!("|---|---|---|---|---|---|---|");
        for n in [10, 30, 100, 300] {
            for line_type in ["pi_line", "bergeron_line"] {
                let model = ring(n, line_type);
                let validated = openkeito_model::ValidatedModel::new(model.clone()).unwrap();
                let mut net = crate::netlist::build(&validated);
                for e in net.elements.iter_mut() {
                    e.prepare(&stages).unwrap();
                }
                let solver = net.solver(model.simulation.linear_solver);
                let elements = &mut net.elements;
                let lu = solver
                    .factor(|m| {
                        for e in elements.iter() {
                            e.stamp(stages.alpha(), m);
                        }
                    })
                    .unwrap();
                let unknowns = net.labels.len();
                let mut x = vec![0.0; unknowns];
                let mut b = vec![0.0; unknowns];
                for stage in &stages.initial {
                    for e in elements.iter_mut() {
                        e.advance(stage, &x);
                    }
                }
                let mut best = [f64::INFINITY; 3];
                for _ in 0..5 {
                    let mut spent = [0.0; 3];
                    for step in 0..steps {
                        let t = step as f64 * 1e-5;
                        for stage in &stages.regular {
                            let started = Stopwatch::start();
                            b.fill(0.0);
                            for e in elements.iter() {
                                e.rhs(t, stage, &mut b);
                            }
                            let after_rhs = Stopwatch::start();
                            lu.solve(&b, &mut x);
                            let after_solve = Stopwatch::start();
                            for e in elements.iter_mut() {
                                e.advance(stage, &x);
                            }
                            spent[0] += after_rhs.since(&started);
                            spent[1] += after_solve.since(&after_rhs);
                            spent[2] += after_solve.elapsed_s();
                        }
                    }
                    for (b, s) in best.iter_mut().zip(spent) {
                        *b = b.min(s);
                    }
                }
                let us = best.map(|s| s * 1e6 / steps as f64);
                println!(
                    "| {n} | {line_type} | {unknowns} | {:.2} | {:.2} | {:.2} | {:.2} |",
                    us[0],
                    us[1],
                    us[2],
                    us.iter().sum::<f64>()
                );
            }
        }
    }
}
