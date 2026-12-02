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
use super::{add, inject, phasor, stamp_conductance_matrix, volt, Element, Mat, Node, Stage};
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
fn steady_state(q: Complex64, u: Complex64, omega: f64) -> Complex64 {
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
    fn rhs(&self, _t: f64, stage: &Stage, b: &mut [f64]) {
        let j = self.known(stage);
        for (node, j) in self.nodes.iter().zip(&j).take(self.n) {
            inject(b, *node, None, *j);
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
fn convolution(q: Complex64, dt: f64) -> [Complex64; 3] {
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
    /// at the action and f of that solution.
    after: Option<States<M>>,
    saved: ([Vec<Vec<Complex64>>; 2], Waves<M>, f64, Option<States<M>>),
}

/// The states of P of both ends and a value of f.
type States<const M: usize> = ([Vec<Vec<Complex64>>; 2], Waves<M>);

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
        let delays = BergeronLine::delays(format!("{name}:delays"), &taus);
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

    /// Moves the states of P over `dt` seconds in which f goes in a
    /// straight line from `start` to `end`.
    fn integrate(&mut self, dt: f64, start: &Waves<M>, end_value: &Waves<M>) {
        if dt <= 0.0 {
            return;
        }
        let i = self.weights(dt);
        for end in 0..2 {
            for k in 0..self.n {
                let weights = &self.weights.entries[i].1[k];
                for (z, [e, a0, a1]) in self.z[end][k].iter_mut().zip(weights) {
                    *z = *e * *z + *a0 * start[end][k] + *a1 * end_value[end][k];
                }
            }
        }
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
        Ok(())
    }
    fn stamp(&self, _alpha: f64, _m: &mut dyn Stamp) {}
    fn rhs(&self, _t: f64, stage: &Stage, b: &mut [f64]) {
        let j = self.injected(stage);
        for (nodes, j) in self.ends.iter().zip(&j) {
            for (node, j) in nodes.iter().zip(j).take(self.n) {
                inject(b, *node, None, *j);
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
        // poles of P bend.
        if let (Some((at, first)), Some(after)) = (self.delays.action_sampled(), self.after.take())
        {
            if position > first && first > at {
                let back = (first - at) / (position - first);
                let mut start = [[0.0; M]; 2];
                for end in 0..2 {
                    for k in 0..n {
                        let f1 = self.f_last[end][k];
                        start[end][k] = f1 + (f1 - f[end][k]) * back;
                    }
                }
                self.z.clone_from(&after.0);
                let mut just_after = [[0.0; M]; 2];
                for end in 0..2 {
                    for k in 0..n {
                        just_after[end][k] = self.output(end, k, start[end][k]);
                    }
                }
                self.integrate((first - at) * self.step_s, &start, &after.1);
                let mut g1 = [[0.0; M]; 2];
                for end in 0..2 {
                    for k in 0..n {
                        g1[end][k] = self.output(end, k, after.1[end][k]);
                    }
                }
                self.delays.amend_after_action(just_after, g1);
            }
        }
        let taken = self.delays.action_taken();
        self.after = taken.then(|| (self.z.clone(), f));
        let start = if taken { f } else { self.f_last };
        self.integrate((position - self.last) * self.step_s, &start, &f);
        for end in 0..2 {
            for k in 0..n {
                g[end][k] = self.output(end, k, f[end][k]);
            }
        }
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
    fn save(&mut self) {
        self.delays.save();
        for a in &mut self.admittances {
            a.save();
        }
        self.saved = (self.z.clone(), self.f_last, self.last, self.after.clone());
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
