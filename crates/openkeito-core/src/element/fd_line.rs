//! The frequency-dependent line: modes of one constant real transformation
//! [J. Marti 1982], each with its characteristic admittance Yc(s) and its
//! propagation function A(s) = exp(-s tau) P(s) as fitted rational functions
//! [Gustavsen and Semlyen 1998].
//!
//! In mode quantities (v_mode = W v, i = W^T i_mode, currents into the line),
//! end k with the other end m:
//!
//! ```text
//! i_k(t) = (yc * v_k)(t) - g_m(t - tau)
//! f_m(t) = (yc * v_m)(t) + i_m(t)        the wave that enters at m
//! g_m    = p * f_m                       the wave on its way to k
//! ```
//!
//! The component is three elements. Each end is an `FdEnd`: Yc(s) =
//! d + sum r/(s - q) as states x' = q x + v solved with the stages of the
//! method (the conductance d + sum r/(alpha - q) depends on alpha only, as
//! that of an RC network). The `FdLink` holds g of both ends in the history
//! of a line that only delays (`BergeronLine::delays`) and injects
//! W^T g(t - tau); to know f it solves the states of Yc of both ends the
//! same way as the ends do. Its currents at a stage follow from the
//! solutions up to the start of the step, so it joins the parts of a
//! divided circuit as a `bergeron_line` does. P is solved by recursive
//! convolution [Semlyen and Dabuleanu 1975]: between two solutions f is a
//! straight line and the exponentials are integrated exactly.

use openkeito_model as model;

use super::lines::{in_phases, Waves};
use super::{
    add, both_rhs, inject, phasor, stamp_conductance_matrix, volt, Element, Mat, Node, Stage,
};
use crate::element::BergeronLine;
use crate::linalg::{Complex64, Stamp};
use crate::sim::Stages;

/// One pole of a rational function: the pole q, its residue r and the
/// weight of Re(r x) in the sum (1 for a real pole, 2 for a pair, which
/// stands for itself and its conjugate).
#[derive(Debug, Clone, Copy)]
struct Pole {
    q: Complex64,
    r: Complex64,
    weight: f64,
}

/// d + sum r / (s - q) (+ the conjugates of pairs).
#[derive(Debug, Clone)]
pub(crate) struct Rational {
    d: f64,
    poles: Vec<Pole>,
}

impl Rational {
    pub(crate) fn new(d: f64, poles: &[model::PoleValue], residues: &[model::PoleValue]) -> Self {
        let poles = poles
            .iter()
            .zip(residues)
            .map(|(q, r)| {
                let ((qr, qi), (rr, ri)) = (q.parts(), r.parts());
                Pole {
                    q: Complex64::new(qr, qi),
                    r: Complex64::new(rr, ri),
                    weight: if q.is_pair() { 2.0 } else { 1.0 },
                }
            })
            .collect();
        Rational { d, poles }
    }

    /// The value at the complex frequency `s`.
    fn at(&self, s: Complex64) -> Complex64 {
        let mut v = Complex64::new(self.d, 0.0);
        for p in &self.poles {
            v += p.r / (s - p.q);
            if p.weight == 2.0 {
                v += p.r.conj() / (s - p.q.conj());
            }
        }
        v
    }

    /// The value at the real s = `alpha`.
    fn at_real(&self, alpha: f64) -> f64 {
        self.poles
            .iter()
            .fold(self.d, |v, p| v + p.weight * (p.r / (alpha - p.q)).re)
    }
}

/// The value at t = 0 of the state x' = q x + u in the steady state of the
/// real input u with rms phasor `u` at `omega`: the sum of the responses to
/// the two exponentials of u.
pub(super) fn steady_state(q: Complex64, u: Complex64, omega: f64) -> Complex64 {
    let s = Complex64::new(0.0, omega);
    (u / (s - q) + u.conj() / (-s - q)) * std::f64::consts::FRAC_1_SQRT_2
}

/// The states of the characteristic admittances of the modes at one end,
/// solved with the stages of the method: x' = q x + v (v the voltage of the
/// mode), i = d v + sum weight Re(r x).
#[derive(Debug, Clone)]
struct AdmittanceStates {
    /// [mode][pole]: x at the start of the step.
    start: Vec<Vec<Complex64>>,
    /// [mode][pole]: x' of the previous stage.
    slope: Vec<Vec<Complex64>>,
    saved: (Vec<Vec<Complex64>>, Vec<Vec<Complex64>>),
}

impl AdmittanceStates {
    fn new(yc: &[Rational]) -> Self {
        let zero: Vec<Vec<Complex64>> = yc
            .iter()
            .map(|f| vec![Complex64::new(0.0, 0.0); f.poles.len()])
            .collect();
        AdmittanceStates {
            start: zero.clone(),
            slope: zero.clone(),
            saved: (zero.clone(), zero),
        }
    }

    fn reset(&mut self) {
        for m in self.start.iter_mut().chain(self.slope.iter_mut()) {
            m.iter_mut().for_each(|x| *x = Complex64::new(0.0, 0.0));
        }
    }

    /// The known part of the current of mode `k` for `stage`: the current is
    /// conductance(alpha) v + this.
    #[inline]
    fn known(&self, yc: &Rational, k: usize, stage: &Stage) -> f64 {
        let mut j = 0.0;
        for (i, p) in yc.poles.iter().enumerate() {
            let carried = self.start[k][i] * stage.alpha + self.slope[k][i] * stage.c;
            j += p.weight * (p.r * carried / (stage.alpha - p.q)).re;
        }
        j
    }

    /// The current of mode `k` at the voltage `v` of the mode.
    #[inline]
    fn current(&self, yc: &Rational, k: usize, stage: &Stage, v: f64) -> f64 {
        yc.at_real(stage.alpha) * v + self.known(yc, k, stage)
    }

    /// Takes the solution of `stage` with the voltage `v` of mode `k`.
    fn advance(&mut self, yc: &Rational, k: usize, stage: &Stage, v: f64) {
        for (i, p) in yc.poles.iter().enumerate() {
            let x = (self.start[k][i] * stage.alpha + self.slope[k][i] * stage.c + v)
                / (stage.alpha - p.q);
            self.slope[k][i] = p.q * x + v;
            if stage.commit {
                self.start[k][i] = x;
            }
        }
    }

    /// The steady state of the voltages (rms phasors) `v` of the modes.
    fn steady(&mut self, yc: &[Rational], omega: f64, v: &[Complex64]) {
        for (k, f) in yc.iter().enumerate() {
            let at_zero = std::f64::consts::SQRT_2 * v[k].re;
            for (i, p) in f.poles.iter().enumerate() {
                let x = steady_state(p.q, v[k], omega);
                self.start[k][i] = x;
                self.slope[k][i] = p.q * x + at_zero;
            }
        }
    }

    fn save(&mut self) {
        self.saved = (self.start.clone(), self.slope.clone());
    }

    /// `Element::keep_share` for the states.
    fn keep_share(&mut self, share: f64) {
        for (start, saved) in self.start.iter_mut().zip(&self.saved.0) {
            for (x, &x0) in start.iter_mut().zip(saved) {
                *x = x0 + (*x - x0) * share;
            }
        }
    }

    fn restore(&mut self) {
        self.start.clone_from(&self.saved.0);
        self.slope.clone_from(&self.saved.1);
    }
}

/// W v of the first n conductors of `nodes` in the solution `x`.
#[inline]
fn modal<const M: usize>(w: &Mat<M>, n: usize, nodes: &[Node; M], x: &[f64]) -> [f64; M] {
    let mut phase = [0.0; M];
    for (p, node) in nodes.iter().enumerate().take(n) {
        phase[p] = volt(x, *node);
    }
    let mut v = [0.0; M];
    for k in 0..n {
        v[k] = (1..n).fold(w[k][0] * phase[0], |s, p| s + w[k][p] * phase[p]);
    }
    v
}

/// W^T m of the first n modes.
#[inline]
fn in_conductors<const M: usize>(w: &Mat<M>, n: usize, m: &[f64; M]) -> [f64; M] {
    let mut j = [0.0; M];
    for (p, jp) in j.iter_mut().enumerate().take(n) {
        *jp = (1..n).fold(w[0][p] * m[0], |s, k| s + w[k][p] * m[k]);
    }
    j
}

/// One end of a frequency-dependent line: the characteristic admittances
/// of its modes from its nodes to gnd.
pub(crate) struct FdEnd<const M: usize> {
    name: String,
    n: usize,
    nodes: [Node; M],
    w: Mat<M>,
    yc: Vec<Rational>,
    states: AdmittanceStates,
}

impl<const M: usize> FdEnd<M> {
    pub fn new(name: String, nodes: [Node; M], w: Mat<M>, yc: Vec<Rational>) -> Self {
        let states = AdmittanceStates::new(&yc);
        FdEnd {
            name,
            n: yc.len(),
            nodes,
            w,
            yc,
            states,
        }
    }

    /// The conductance matrix W^T diag(Yc(alpha)) W.
    fn conductance(&self, alpha: f64) -> Mat<M> {
        let mut g = [0.0; M];
        for (k, f) in self.yc.iter().enumerate() {
            g[k] = f.at_real(alpha);
        }
        in_phases(&self.w, g, self.n)
    }

    /// The known currents of the conductors for `stage`.
    fn known(&self, stage: &Stage) -> [f64; M] {
        let mut j = [0.0; M];
        for (k, f) in self.yc.iter().enumerate() {
            j[k] = self.states.known(f, k, stage);
        }
        in_conductors(&self.w, self.n, &j)
    }

    fn admittance(&self, omega: f64) -> [[Complex64; M]; M] {
        let s = Complex64::new(0.0, omega);
        let mut y = [Complex64::new(0.0, 0.0); M];
        for (k, f) in self.yc.iter().enumerate() {
            y[k] = f.at(s);
        }
        in_phases(&self.w, y, self.n)
    }
}

impl<const M: usize> Element for FdEnd<M> {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn prepare(&mut self, _stages: &Stages) -> Result<(), String> {
        self.states.reset();
        Ok(())
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        let g = self.conductance(alpha);
        stamp_conductance_matrix(m, &self.nodes, &[None; M], &g, self.n);
    }
    fn structure(&self, m: &mut dyn Stamp) {
        // Every entry of W^T W, which no value of alpha can cancel.
        let g = in_phases(&self.w, [1.0; M], self.n);
        stamp_conductance_matrix(m, &self.nodes, &[None; M], &g, self.n);
    }
    both_rhs! {
        fn rhs(&self, _t, stage, b) {
            let j = self.known(stage);
            for (node, j) in self.nodes.iter().zip(&j).take(self.n) {
                inject(b, *node, None, *j);
            }
        }
    }
    /// Current p: from node p into the end.
    fn current(&self, k: usize, _t: f64, stage: &Stage, x: &[f64]) -> f64 {
        let g = self.conductance(stage.alpha);
        let j = self.known(stage);
        (0..self.n).fold(j[k], |s, q| s + g[k][q] * volt(x, self.nodes[q]))
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let v = modal(&self.w, self.n, &self.nodes, x);
        for (k, f) in self.yc.iter().enumerate() {
            self.states.advance(f, k, stage, v[k]);
        }
    }
    fn save(&mut self) {
        self.states.save();
    }
    fn keep_share(&mut self, share: f64) {
        self.states.keep_share(share);
    }
    fn restore(&mut self) {
        self.states.restore();
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        let y = self.admittance(omega);
        for p in 0..self.n {
            for q in 0..self.n {
                add(m, self.nodes[p], self.nodes[q], y[p][q]);
            }
        }
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        let y = self.admittance(omega);
        (0..self.n).fold(Complex64::new(0.0, 0.0), |s, q| {
            s + y[k][q] * phasor(x, self.nodes[q])
        })
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        let v = modal_phasors(&self.w, self.n, &self.nodes, x);
        self.states.steady(&self.yc, omega, &v);
    }
}

/// W V of the phasors of the first n conductors of `nodes`.
fn modal_phasors<const M: usize>(
    w: &Mat<M>,
    n: usize,
    nodes: &[Node; M],
    x: &[Complex64],
) -> Vec<Complex64> {
    (0..n)
        .map(|k| {
            (0..n).fold(Complex64::new(0.0, 0.0), |s, p| {
                s + phasor(x, nodes[p]) * w[k][p]
            })
        })
        .collect()
}

/// exp(q dt) and the weights of the values at the start and at the end of
/// an interval dt over which the input is a straight line:
/// z(dt) = e z(0) + a0 u(0) + a1 u(dt) for z' = q z + u.
#[inline]
pub(super) fn convolution(q: Complex64, dt: f64) -> [Complex64; 3] {
    let x = q * dt;
    let e = x.exp();
    let (i0, i1) = if x.norm() < 1e-3 {
        // Series: no cancellation of 1 + x - e.
        let i0 = (Complex64::new(1.0, 0.0) + x * (0.5 + x * (1.0 / 6.0 + x / 24.0))) * dt;
        let i1 = (Complex64::new(0.5, 0.0) + x * (1.0 / 6.0 + x * (1.0 / 24.0 + x / 120.0))) * dt;
        (i0, i1)
    } else {
        let one = Complex64::new(1.0, 0.0);
        ((e - one) / q, (e - one - x) / (q * x))
    };
    [e, i0 - i1, i1]
}

/// What a stage left for the stage at the same place of the next step
/// (`FdLink::advance`): its place in steps from t = 0, the states of P of
/// both ends after it and f.
#[derive(Debug)]
struct StageState<const M: usize> {
    position: f64,
    z: [Vec<Vec<Complex64>>; 2],
    f: Waves<M>,
}

impl<const M: usize> Clone for StageState<M> {
    fn clone(&self) -> Self {
        StageState {
            position: self.position,
            z: self.z.clone(),
            f: self.f,
        }
    }
    fn clone_from(&mut self, source: &Self) {
        self.position = source.position;
        for (z, s) in self.z.iter_mut().zip(&source.z) {
            z.clone_from(s);
        }
        self.f = source.f;
    }
}

/// The weights of `convolution` for the intervals that come again (those of
/// the regular stages), per mode and pole.
#[derive(Debug, Clone, Default)]
struct Weights {
    /// (dt, [mode][pole] weights), a few of them.
    entries: Vec<(u64, Vec<Vec<[Complex64; 3]>>)>,
}

/// The link of a frequency-dependent line: what each end receives of the
/// other, one travel time late, through the propagation functions.
pub(crate) struct FdLink<const M: usize> {
    name: String,
    n: usize,
    ends: [[Node; M]; 2],
    w: Mat<M>,
    yc: Vec<Rational>,
    propagation: Vec<Rational>,
    taus: Vec<f64>,
    /// The states of Yc of both ends, as the ends solve them.
    admittances: [AdmittanceStates; 2],
    /// [end][mode][pole]: the states of P driven by f of that end, at the
    /// time of the last sample.
    z: [Vec<Vec<Complex64>>; 2],
    /// f of both ends at the last sample, and its time in steps.
    f_last: Waves<M>,
    last: f64,
    step_s: f64,
    weights: Weights,
    /// g of both ends, delayed: what `received` gives.
    delays: BergeronLine<M>,
    /// The steady state: omega and the phasors of f of both ends.
    steady_f: Option<(f64, [Vec<Complex64>; 2])>,
    /// After the first solution after a switching action: the states of P
    /// at the action, f of that solution and the ends that got a mark.
    after: Option<States<M>>,
    saved: ([Vec<Vec<Complex64>>; 2], Waves<M>, f64, Option<States<M>>),
    /// What the stages of the last two steps or so left, for the stages at
    /// the same places after them; `spare` keeps the room of those that
    /// were let go.
    stages: Vec<StageState<M>>,
    spare: Vec<StageState<M>>,
    /// The place of the first solution after the last mark of each end:
    /// what the stages left before it is not used.
    last_action: [f64; 2],
    saved_stages: (Vec<StageState<M>>, [f64; 2]),
}

/// The states of P of both ends, a value of f and the ends that got a mark.
type States<const M: usize> = ([Vec<Vec<Complex64>>; 2], Waves<M>, u8);

impl<const M: usize> FdLink<M> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: String,
        from: [Node; M],
        to: [Node; M],
        w: Mat<M>,
        yc: Vec<Rational>,
        propagation: Vec<Rational>,
        taus: Vec<f64>,
    ) -> Self {
        let n = yc.len();
        let admittances = [AdmittanceStates::new(&yc), AdmittanceStates::new(&yc)];
        let zero: Vec<Vec<Complex64>> = propagation
            .iter()
            .map(|f| vec![Complex64::new(0.0, 0.0); f.poles.len()])
            .collect();
        let mut delays = BergeronLine::delays(format!("{name}:delays"), &taus);
        // A pure delay (no poles in Yc or P) reads as a `bergeron_line` after
        // many actions; P convolved per stage does not (docs/adr/0007).
        delays.allow_remap(
            propagation.iter().all(|p| p.poles.is_empty()) && yc.iter().all(|y| y.poles.is_empty()),
        );
        FdLink {
            name,
            n,
            ends: [from, to],
            w,
            yc,
            propagation,
            taus,
            admittances,
            z: [zero.clone(), zero.clone()],
            f_last: [[0.0; M]; 2],
            last: 0.0,
            step_s: 0.0,
            weights: Weights::default(),
            delays,
            steady_f: None,
            after: None,
            saved: ([zero.clone(), zero], [[0.0; M]; 2], 0.0, None),
            stages: Vec::new(),
            spare: Vec::new(),
            last_action: [f64::NEG_INFINITY; 2],
            saved_stages: (Vec::new(), [f64::NEG_INFINITY; 2]),
        }
    }

    /// Keeps what the stage at `position` with f leaves (the states of P are
    /// those of now), and lets go of what no stage reads any more.
    fn keep_stage(&mut self, position: f64, f: &Waves<M>) {
        let mut i = 0;
        while i < self.stages.len() {
            if self.stages[i].position <= position - 1.5 {
                let old = self.stages.swap_remove(i);
                self.spare.push(old);
            } else {
                i += 1;
            }
        }
        let mut s = self.spare.pop().unwrap_or_else(|| StageState {
            position,
            z: self.z.clone(),
            f: *f,
        });
        s.position = position;
        for (z, now) in s.z.iter_mut().zip(&self.z) {
            z.clone_from(now);
        }
        s.f = *f;
        self.stages.push(s);
    }

    /// Moves the states of P of `end` over `dt` seconds in which f goes in
    /// a straight line from `start` to `end_value`.
    fn integrate_end(&mut self, end: usize, dt: f64, start: &Waves<M>, end_value: &Waves<M>) {
        if dt <= 0.0 {
            return;
        }
        let i = self.weights(dt);
        for k in 0..self.n {
            let weights = &self.weights.entries[i].1[k];
            for (z, [e, a0, a1]) in self.z[end][k].iter_mut().zip(weights) {
                *z = *e * *z + *a0 * start[end][k] + *a1 * end_value[end][k];
            }
        }
    }

    /// The currents into the line that the link adds at each end, per
    /// conductor: -W^T g(t - tau).
    #[inline]
    fn injected(&self, stage: &Stage) -> Waves<M> {
        let e = self.delays.received(stage);
        let mut j = [[0.0; M]; 2];
        for end in 0..2 {
            let m = in_conductors(&self.w, self.n, &e[end]);
            for p in 0..self.n {
                j[end][p] = -m[p];
            }
        }
        j
    }

    /// The weights of `convolution` for an interval of `dt` seconds.
    fn weights(&mut self, dt: f64) -> usize {
        let key = dt.to_bits();
        if let Some(i) = self.weights.entries.iter().position(|(k, _)| *k == key) {
            return i;
        }
        let w: Vec<Vec<[Complex64; 3]>> = self
            .propagation
            .iter()
            .map(|f| f.poles.iter().map(|p| convolution(p.q, dt)).collect())
            .collect();
        // The intervals of the regular stages come again; those of split
        // steps rarely do.
        if self.weights.entries.len() >= 6 {
            self.weights.entries.remove(0);
        }
        self.weights.entries.push((key, w));
        self.weights.entries.len() - 1
    }

    /// g = d f + sum weight Re(c z) of mode `k` at `end`.
    #[inline]
    fn output(&self, end: usize, k: usize, f: f64) -> f64 {
        let p = &self.propagation[k];
        p.poles
            .iter()
            .zip(&self.z[end][k])
            .fold(p.d * f, |g, (pole, z)| g + pole.weight * (pole.r * z).re)
    }

    /// The two-port of mode `k` at `omega`: Yc, A and 1 - A^2.
    fn mode_response(&self, k: usize, omega: f64) -> (Complex64, Complex64, Complex64) {
        let s = Complex64::new(0.0, omega);
        let yc = self.yc[k].at(s);
        let a = self.propagation[k].at(s) * Complex64::from_polar(1.0, -omega * self.taus[k]);
        (yc, a, Complex64::new(1.0, 0.0) - a * a)
    }

    /// What the link adds to the admittances of the line at `omega`: at an
    /// end Yc (1 + A^2)/(1 - A^2) - Yc, between the ends -2 Yc A/(1 - A^2).
    #[allow(clippy::type_complexity)]
    fn admittance(&self, omega: f64) -> ([[Complex64; M]; M], [[Complex64; M]; M]) {
        let mut own = [Complex64::new(0.0, 0.0); M];
        let mut transfer = [Complex64::new(0.0, 0.0); M];
        for k in 0..self.n {
            let (yc, a, d) = self.mode_response(k, omega);
            own[k] = yc * a * a * 2.0 / d;
            transfer[k] = -(yc * a * 2.0) / d;
        }
        (
            in_phases(&self.w, own, self.n),
            in_phases(&self.w, transfer, self.n),
        )
    }
}

impl<const M: usize> Element for FdLink<M> {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        self.delays.prepare(stages)?;
        self.step_s = stages.time_step_s;
        self.weights = Weights::default();
        for a in &mut self.admittances {
            a.reset();
        }
        for z in self.z.iter_mut().flatten() {
            z.iter_mut().for_each(|x| *x = Complex64::new(0.0, 0.0));
        }
        self.f_last = [[0.0; M]; 2];
        self.last = 0.0;
        self.steady_f = None;
        self.after = None;
        self.spare.append(&mut self.stages);
        self.last_action = [f64::NEG_INFINITY; 2];
        Ok(())
    }
    fn stamp(&self, _alpha: f64, _m: &mut dyn Stamp) {}
    both_rhs! {
        fn rhs(&self, _t, stage, b) {
            let j = self.injected(stage);
            for (nodes, j) in self.ends.iter().zip(&j) {
                for (node, j) in nodes.iter().zip(j).take(self.n) {
                    inject(b, *node, None, *j);
                }
            }
        }
    }
    /// Currents 0 to n - 1: into the line at end 0, n to 2n - 1 at end 1;
    /// those of the end (from the same states of Yc) and of the link
    /// together, so that a column has one owner when the circuit is
    /// divided.
    fn current(&self, k: usize, _t: f64, stage: &Stage, x: &[f64]) -> f64 {
        let (end, p) = (k / self.n, k % self.n);
        let v = modal(&self.w, self.n, &self.ends[end], x);
        let mut i = [0.0; M];
        for (q, f) in self.yc.iter().enumerate() {
            i[q] = self.admittances[end].current(f, q, stage, v[q]);
        }
        in_conductors(&self.w, self.n, &i)[p] + self.injected(stage)[end][p]
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let received = self.delays.received(stage);
        let n = self.n;
        // f = 2 (yc * v) - g(t - tau) of every mode at both ends.
        let mut f = [[0.0; M]; 2];
        for end in 0..2 {
            let v = modal(&self.w, n, &self.ends[end], x);
            for k in 0..n {
                let admittance = self.admittances[end].current(&self.yc[k], k, stage, v[k]);
                f[end][k] = 2.0 * admittance - received[end][k];
                self.admittances[end].advance(&self.yc[k], k, stage, v[k]);
            }
        }
        let mut g = [[0.0; M]; 2];
        if stage.is_initial() {
            // At t = 0: the states of P stay those of t = 0 and the values
            // of f are taken back to t = 0 along the steady state, so g is
            // that of t = 0. `record` takes what it is given back along the
            // steady state of g: that is added here, so that it takes
            // nothing back.
            let mut f0 = f;
            if let Some((omega, phasors)) = &self.steady_f {
                let t = stage.time_fraction / stage.alpha;
                for end in 0..2 {
                    for k in 0..n {
                        let at = |t: f64| {
                            (phasors[end][k]
                                * Complex64::from_polar(std::f64::consts::SQRT_2, omega * t))
                            .re
                        };
                        f0[end][k] -= at(t) - at(0.0);
                    }
                }
            }
            let t = stage.time_fraction / stage.alpha;
            for k in 0..n {
                let (late, at_zero) = (
                    self.delays.before_start(k, t),
                    self.delays.before_start(k, 0.0),
                );
                for end in 0..2 {
                    g[end][k] = self.output(end, k, f0[end][k]) + (late[end] - at_zero[end]);
                }
            }
            self.f_last = f0;
            self.last = 0.0;
            self.spare.append(&mut self.stages);
            self.last_action = [f64::NEG_INFINITY; 2];
            self.delays.record(stage, g);
            return;
        }
        let position = self.delays.position(stage);
        // A switching action can make f jump. The value just after it is not
        // known before the second solution after it: until then the first
        // solution stands for the interval from the action on (as the
        // value just after the action that the delays keep); with the
        // second one the value of f just after the action is on the
        // straight line through the two [the second-order estimate of the
        // delays], and the interval is integrated again from it. g just
        // after the action follows from that f and the states of P at the
        // action (which do not jump), so the delays keep it as it is
        // instead of taking g back along a straight line, which the fast
        // poles of P bend. All this for the ends that got a mark only: at
        // the other ends f is taken as it comes.
        if let (Some((at, first, solved_for)), Some(after)) =
            (self.delays.action_sampled(), self.after.take())
        {
            let marks = after.2;
            if position > solved_for && first > at {
                let back = (solved_for - at) / (position - solved_for);
                let mut start = [[0.0; M]; 2];
                for end in 0..2 {
                    for k in 0..n {
                        let f1 = self.f_last[end][k];
                        start[end][k] = f1 + (f1 - f[end][k]) * back;
                    }
                }
                let mut just_after = [[0.0; M]; 2];
                let mut g1 = [[0.0; M]; 2];
                for end in (0..2).filter(|e| marks & (1 << e) != 0) {
                    self.z[end].clone_from(&after.0[end]);
                    for k in 0..n {
                        just_after[end][k] = self.output(end, k, start[end][k]);
                    }
                    self.integrate_end(end, (first - at) * self.step_s, &start, &after.1);
                    for k in 0..n {
                        g1[end][k] = self.output(end, k, after.1[end][k]);
                    }
                }
                self.delays.amend_after_action(marks, just_after, g1);
            }
        }
        let taken = self.delays.action_taken();
        if taken != 0 {
            self.after = Some((self.z.clone(), f, taken));
            for (end, last) in self.last_action.iter_mut().enumerate() {
                if taken & (1 << end) != 0 {
                    *last = position;
                }
            }
        }
        // H is convolved per stage: the states of P at this stage follow from
        // those that the stage at the same place one step earlier left, over
        // a whole step in which f is the straight line between the values of
        // f at that place one step apart. That is the exact convolution of P
        // with f drawn as a broken line through the values at that place (a
        // triangle of a step on each side of every value), whose weights in
        // frequency are positive and sum to 1: |P_d| stays at most sup |P|
        // for any sum of poles. Where no such stage is (a step that was
        // split, the first steps, a mark), from the last solution, with f
        // straight between the two.
        let h = self.step_s;
        for end in 0..2 {
            let marked = taken & (1 << end) != 0;
            let one = if marked {
                None
            } else {
                self.stages.iter().position(|s| {
                    (s.position - (position - 1.0)).abs() < 1e-9
                        && s.position > self.last_action[end] + 1e-9
                })
            };
            let Some(one) = one else {
                let start = if marked { f } else { self.f_last };
                self.integrate_end(end, (position - self.last) * h, &start, &f);
                continue;
            };
            let line = self.weights(h);
            let f1 = self.stages[one].f[end];
            self.z[end].clone_from(&self.stages[one].z[end]);
            for k in 0..n {
                let z = &mut self.z[end][k];
                for (z, [e, a0, a1]) in z.iter_mut().zip(&self.weights.entries[line].1[k]) {
                    *z = *e * *z + *a0 * f1[k] + *a1 * f[end][k];
                }
            }
        }
        for end in 0..2 {
            for k in 0..n {
                g[end][k] = self.output(end, k, f[end][k]);
            }
        }
        self.keep_stage(position, &f);
        self.f_last = f;
        self.last = position;
        self.delays.record(stage, g);
    }
    fn begin_part(&mut self, t_start: f64, t_end: f64, ends_at_grid_point: bool) {
        self.delays.begin_part(t_start, t_end, ends_at_grid_point);
    }
    fn after_action(&mut self) {
        self.delays.after_action();
    }
    fn after_action_at_ends(&mut self, ends: [bool; 2]) {
        self.delays.after_action_at_ends(ends);
    }
    fn save(&mut self) {
        self.delays.save();
        for a in &mut self.admittances {
            a.save();
        }
        self.saved.0.clone_from(&self.z);
        self.saved.1 = self.f_last;
        self.saved.2 = self.last;
        self.saved.3.clone_from(&self.after);
        self.saved_stages.0.clone_from(&self.stages);
        self.saved_stages.1 = self.last_action;
    }
    fn keep_share(&mut self, share: f64) {
        for a in &mut self.admittances {
            a.keep_share(share);
        }
    }
    fn restore(&mut self) {
        self.delays.restore();
        for a in &mut self.admittances {
            a.restore();
        }
        self.z.clone_from(&self.saved.0);
        self.f_last = self.saved.1;
        self.last = self.saved.2;
        self.after.clone_from(&self.saved.3);
        self.stages.clone_from(&self.saved_stages.0);
        self.last_action = self.saved_stages.1;
    }
    fn phasor_singular(&self, omega: f64) -> Option<usize> {
        if (0..self.n).all(|k| self.mode_response(k, omega).2.norm() > 1e-12) {
            return None;
        }
        Some(self.ends.iter().flatten().find_map(|n| *n).unwrap_or(0))
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        let (own, transfer) = self.admittance(omega);
        for end in 0..2 {
            let (here, there) = (&self.ends[end], &self.ends[1 - end]);
            for p in 0..self.n {
                for q in 0..self.n {
                    add(m, here[p], here[q], own[p][q]);
                    add(m, here[p], there[q], transfer[p][q]);
                }
            }
        }
    }
    /// The currents into the line, those of the end included (`current`).
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        let (own, transfer) = self.admittance(omega);
        let s = Complex64::new(0.0, omega);
        let mut y = [Complex64::new(0.0, 0.0); M];
        for (q, f) in self.yc.iter().enumerate() {
            y[q] = f.at(s);
        }
        let yc = in_phases(&self.w, y, self.n);
        let (end, p) = (k / self.n, k % self.n);
        let (here, there) = (&self.ends[end], &self.ends[1 - end]);
        (0..self.n).fold(Complex64::new(0.0, 0.0), |s, q| {
            s + (own[p][q] + yc[p][q]) * phasor(x, here[q]) + transfer[p][q] * phasor(x, there[q])
        })
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        let n = self.n;
        let v = [0, 1].map(|end| modal_phasors(&self.w, n, &self.ends[end], x));
        // The mode currents into the line and the waves f = Yc V + I.
        let mut f = [
            vec![Complex64::new(0.0, 0.0); n],
            vec![Complex64::new(0.0, 0.0); n],
        ];
        let mut g = [[Complex64::new(0.0, 0.0); M]; 2];
        let s = Complex64::new(0.0, omega);
        for k in 0..n {
            let (yc, a, d) = self.mode_response(k, omega);
            for end in 0..2 {
                let (here, there) = (v[end][k], v[1 - end][k]);
                let i = yc * ((Complex64::new(1.0, 0.0) + a * a) * here - a * there * 2.0) / d;
                f[end][k] = yc * here + i;
                g[end][k] = self.propagation[k].at(s) * f[end][k];
            }
        }
        for end in 0..2 {
            self.admittances[end].steady(&self.yc, omega, &v[end]);
            for k in 0..n {
                for (z, p) in self.z[end][k].iter_mut().zip(&self.propagation[k].poles) {
                    *z = steady_state(p.q, f[end][k], omega);
                }
                self.f_last[end][k] = std::f64::consts::SQRT_2 * f[end][k].re;
            }
        }
        self.last = 0.0;
        self.delays.set_steady(omega, g);
        self.steady_f = Some((omega, f));
    }
    fn decoupled_ends(&self) -> Option<[Vec<usize>; 2]> {
        Some(self.ends.map(|nodes| {
            let mut unknowns: Vec<usize> = nodes.iter().flatten().copied().collect();
            unknowns.sort_unstable();
            unknowns.dedup();
            unknowns
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_line_without_poles_in_yc_and_p_reads_by_the_remap() {
        // After the lock under 2S-DIRK the delays of a line read by the
        // remap of the cells only when Yc and P are constants (a pure delay,
        // a `bergeron_line` in effect); a pole in either keeps the reading
        // of 0.24.1 (docs/adr/0007).
        let (pole, residue) = (
            [model::PoleValue::Real(-1e4)],
            [model::PoleValue::Real(1e2)],
        );
        let constant = || Rational::new(0.01, &[], &[]);
        let fitted = || Rational::new(0.01, &pole, &residue);
        for (yc, p, remap) in [
            (constant(), constant(), true),
            (fitted(), constant(), false),
            (constant(), fitted(), false),
            (fitted(), fitted(), false),
        ] {
            let link = FdLink::<1>::new(
                "L".into(),
                [Some(0)],
                [Some(1)],
                [[1.0]],
                vec![yc],
                vec![p],
                vec![1e-5],
            );
            assert_eq!(link.delays.remap_allowed(), remap);
        }
    }

    /// Poles q h of P: real from -0.001 to -100, and pairs.
    fn poles() -> Vec<Complex64> {
        let mut q: Vec<Complex64> = (-30..=20)
            .map(|k| Complex64::new(-(10f64.powf(k as f64 / 10.0)), 0.0))
            .collect();
        for a in [0.01, 0.1, 1.0, 10.0] {
            for b in [0.1, 1.0, 3.0, 10.0] {
                q.push(Complex64::new(-a, b));
            }
        }
        q
    }

    #[test]
    fn the_straight_line_is_exact_for_a_ramp_and_its_weights_are_positive() {
        // z' = q z + u with u = 1 + 2 t from z(0) = 0.5 over a step of 0.7.
        let h = 0.7;
        let u = |t: f64| 1.0 + 2.0 * t;
        for q in poles() {
            let q = q / h;
            let [e, a0, a1] = convolution(q, h);
            let got = e * 0.5 + a0 * u(0.0) + a1 * u(h);
            let n = 200_000;
            let dt = h / n as f64;
            let exact = (0..n).fold(Complex64::new(0.0, 0.0), |s, k| {
                let t = (k as f64 + 0.5) * dt;
                s + (q * (h - t)).exp() * u(t) * dt
            }) + (q * h).exp() * 0.5;
            assert!(
                (got - exact).norm() < 1e-8 * (1.0 + exact.norm()),
                "{q}: {got} {exact}"
            );
            // The dc value is exact: (a0 + a1)/(1 - e) = -1/q.
            let dc = (a0 + a1) / (Complex64::new(1.0, 0.0) - e);
            assert!((dc + q.inv()).norm() < 1e-12 * dc.norm(), "{q}: {dc}");
            if q.im == 0.0 {
                // Both weights are integrals of e^{q (h - t)} against the
                // triangle halves (h - t)/h and t/h: positive.
                assert!(a0.re > 0.0 && a1.re > 0.0, "{q}: {a0} {a1}");
            }
        }
    }

    /// P_d at e^{i theta} for P(s) = d + sum c/(s - q) (pairs written out),
    /// with the straight line over steps of h.
    fn discrete(d: f64, terms: &[(Complex64, Complex64)], h: f64, theta: f64) -> Complex64 {
        let z = Complex64::new(0.0, -theta).exp();
        terms.iter().fold(Complex64::new(d, 0.0), |sum, &(c, q)| {
            let [e, a0, a1] = convolution(q, h);
            sum + c * (a0 * z + a1) / (Complex64::new(1.0, 0.0) - e * z)
        })
    }

    #[test]
    fn the_convolution_of_a_stage_does_not_amplify_an_all_pass() {
        // P with |P(j w)| = 1 at every w and residues of both signs: the first
        // order all-pass (a - s)/(a + s) = -1 + 2a/(s + a), and the second
        // order (s^2 - b s + c)/(s^2 + b s + c) = 1 - 2 b s/(s^2 + b s + c).
        // The straight line convolves P with f drawn as a broken line (a
        // triangle kernel, positive, summing to 1 over the aliases), so
        // |P_d| <= sup |P| = 1. The parabola through three steps, tried in
        // its place, reached 1.15 here and grew in the time domain.
        let h = 1.0;
        let one = Complex64::new(1.0, 0.0);
        let mut cases: Vec<(f64, Vec<(Complex64, Complex64)>)> = Vec::new();
        for k in -30..=20 {
            let a = 10f64.powf(k as f64 / 10.0);
            cases.push((-1.0, vec![(one * 2.0 * a, -one * a)]));
        }
        for b in [0.05, 0.3, 1.0, 3.0] {
            for c in [0.01, 0.3, 1.0, 4.0, 30.0] {
                // Poles of s^2 + b s + c and the residues of -2 b s/(...).
                let root = Complex64::new(b * b - 4.0 * c, 0.0).sqrt();
                let (p1, p2) = ((-root - b) * 0.5, (root - b) * 0.5);
                let r1 = p1 * (-2.0 * b) / (p1 - p2);
                let r2 = p2 * (-2.0 * b) / (p2 - p1);
                cases.push((1.0, vec![(r1, p1), (r2, p2)]));
            }
        }
        for (d, terms) in &cases {
            for k in 0..=2000 {
                let theta = std::f64::consts::PI * k as f64 / 2000.0;
                let p = discrete(*d, terms, h, theta).norm();
                assert!(p <= 1.0 + 1e-9, "{d} {terms:?} at {theta}: {p}");
            }
        }
    }

    #[test]
    fn a_share_of_a_part_is_kept_of_the_states_of_both_ends() {
        // Yc = d + r/(s - q), held at v for one stage of backward Euler of the
        // length w: x' = q x + v from x0 gives x1 = (x0/w + v)/(1/w - q). A part
        // of the length l keeps x0 + l/w (x1 - x0).
        let (q, x0, v) = (-3e4, [2e-3, -5e-3], [40.0, -70.0]);
        let (w, l) = (5e-6, 1.5e-6);
        let yc = Rational::new(
            0.01,
            &[model::PoleValue::Real(q)],
            &[model::PoleValue::Real(1e2)],
        );
        let mut link = FdLink::<1>::new(
            "L".into(),
            [Some(0)],
            [Some(1)],
            [[1.0]],
            vec![yc.clone()],
            vec![Rational::new(1.0, &[], &[])],
            vec![1e-4],
        );
        let ends =
            [0, 1].map(|node| FdEnd::<1>::new("E".into(), [Some(node)], [[1.0]], vec![yc.clone()]));
        let stages = Stages::new(model::Method::TwoStageDirk, 1e-4);
        link.prepare(&stages).unwrap();
        for (a, x0) in link.admittances.iter_mut().zip(x0) {
            a.start[0][0] = Complex64::new(x0, 0.0);
        }
        let wide = Stage {
            alpha: 1.0 / w,
            c: 0.0,
            time_fraction: 1.0,
            commit: true,
        };
        let part = |e: &mut dyn Element| {
            e.begin_part(0.0, l, false);
            e.save();
            e.advance(&wide, &v);
            e.keep_share(l / w);
        };
        let right = |states: &AdmittanceStates, end: usize| {
            let x1 = (x0[end] / w + v[end]) / (1.0 / w - q);
            let expected = x0[end] + l / w * (x1 - x0[end]);
            let x = states.start[0][0];
            assert!(
                (x - expected).norm() < 1e-12 * expected.abs(),
                "end {end}: {x} {expected}"
            );
        };
        part(&mut link);
        for (end, mut e) in ends.into_iter().enumerate() {
            right(&link.admittances[end], end);
            e.prepare(&stages).unwrap();
            e.states.start[0][0] = Complex64::new(x0[end], 0.0);
            part(&mut e);
            right(&e.states, end);
        }
    }
}
