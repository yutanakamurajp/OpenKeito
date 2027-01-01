//! The frequency-dependent line in the phase domain [Morched, Gustavsen and
//! Tartibi 1999; Gustavsen and Nordstrom 2008]: the characteristic
//! admittance Yc(s) and the propagation function of the current waves
//! H(s) = sum_g P_g(s) exp(-s tau_g) as matrices of rational functions with
//! common poles, in the quantities of the conductors (no transformation).
//!
//! With currents into the line, end k with the other end m:
//!
//! ```text
//! i_k(t) = (yc * v_k)(t) + (yp * v_k)(t) - sum_g g_m,g(t - tau_g)
//! f_m(t) = 2 (yc * v_m)(t) - sum_g g_k,g(t - tau_g)    the wave that enters at m
//! g_m,g  = p_g * f_m                                    on its way to k
//! ```
//!
//! yp is the passivity correction, a shunt admittance at each end: it adds
//! to the conductance and the currents of the end, not to the wave f.
//!
//! The component is three elements, as the `frequency_dependent_line`: a
//! `PdEnd` at each end (Yc and Yp, solved with the stages of the method:
//! x' = q x + v per pole, the conductance D + sum Re(R / (alpha - q)) depends
//! on alpha only) and the `PdLink`, which holds g of every group in the
//! history of a line that only delays (`BergeronLine::delays`, one per group,
//! all its channels with the delay of the group) and injects the sum of
//! what arrives. Each P_g is convolved per stage as P of the
//! `frequency_dependent_line` (`FdLink::advance`).

use std::cell::{Cell, RefCell};

use openkeito_model as model;

use super::fd_line::{convolution, steady_state};
use super::lines::Waves;
use super::{
    add, both_rhs, inject, phasor, stamp_conductance_matrix, volt, Element, Mat, Node, Stage,
};
use crate::element::BergeronLine;
use crate::linalg::{Complex64, Stamp};
use crate::sim::Stages;

/// One pole of a matrix of rational functions: the pole q, its residue
/// matrix r (n x n, row by row) and the weight of Re(r x) in the sum (1 for
/// a real pole, 2 for a pair, which stands for itself and its conjugate).
#[derive(Debug, Clone)]
struct MatrixPole {
    q: Complex64,
    r: Vec<Complex64>,
    weight: f64,
}

/// d + sum r / (s - q) (+ the conjugates of pairs): an n x n matrix of
/// rational functions with common poles.
#[derive(Debug, Clone)]
pub(crate) struct MatrixRational {
    n: usize,
    /// n x n, row by row.
    d: Vec<f64>,
    poles: Vec<MatrixPole>,
}

impl MatrixRational {
    /// The function of `constant` (0 when `None` or empty), `poles` and
    /// `residues` (validated: one n x n matrix per pole).
    pub(crate) fn new(
        n: usize,
        constant: Option<&[Vec<f64>]>,
        poles: &[model::PoleValue],
        residues: &[model::ResidueMatrix],
    ) -> Self {
        let mut d = vec![0.0; n * n];
        if let Some(c) = constant.filter(|c| !c.is_empty()) {
            for i in 0..n {
                for j in 0..n {
                    d[i * n + j] = c[i][j];
                }
            }
        }
        let poles = poles
            .iter()
            .zip(residues)
            .map(|(q, r)| {
                let (qr, qi) = q.parts();
                MatrixPole {
                    q: Complex64::new(qr, qi),
                    r: r.iter()
                        .flatten()
                        .map(|v| {
                            let (a, b) = v.parts();
                            Complex64::new(a, b)
                        })
                        .collect(),
                    weight: if q.is_pair() { 2.0 } else { 1.0 },
                }
            })
            .collect();
        MatrixRational { n, d, poles }
    }

    /// The value at the complex frequency `s`, n x n row by row.
    fn at(&self, s: Complex64) -> Vec<Complex64> {
        let mut v: Vec<Complex64> = self.d.iter().map(|&d| Complex64::new(d, 0.0)).collect();
        for p in &self.poles {
            let a = (s - p.q).inv();
            let b = (s - p.q.conj()).inv();
            for (v, r) in v.iter_mut().zip(&p.r) {
                *v += r * a;
                if p.weight == 2.0 {
                    *v += r.conj() * b;
                }
            }
        }
        v
    }

    /// The value at the real s = `alpha` as a matrix of the element.
    fn at_real<const M: usize>(&self, alpha: f64) -> Mat<M> {
        let n = self.n;
        let mut m = [[0.0; M]; M];
        for i in 0..n {
            for j in 0..n {
                m[i][j] = self.d[i * n + j];
            }
        }
        for p in &self.poles {
            let a = (Complex64::new(alpha, 0.0) - p.q).inv();
            for i in 0..n {
                for j in 0..n {
                    m[i][j] += p.weight * (p.r[i * n + j] * a).re;
                }
            }
        }
        m
    }

    /// d f + sum weight Re(r z_pole) of the states `z` (pole by pole, n
    /// each), added to `out`.
    #[inline]
    fn output(&self, z: &[Complex64], f: &[f64], out: &mut [f64]) {
        let n = self.n;
        for i in 0..n {
            let mut s = 0.0;
            for j in 0..n {
                s += self.d[i * n + j] * f[j];
            }
            out[i] += s;
        }
        for (p, z) in self.poles.iter().zip(z.chunks_exact(n)) {
            for i in 0..n {
                let row = &p.r[i * n..(i + 1) * n];
                let mut s = 0.0;
                for (r, z) in row.iter().zip(z) {
                    s += r.re * z.re - r.im * z.im;
                }
                out[i] += p.weight * s;
            }
        }
    }
}

/// The states of a matrix of admittances at one end, solved with the stages
/// of the method: x' = q x + v per pole and conductor (v the voltages of
/// the conductors), i = d v + sum weight Re(r x).
#[derive(Debug, Clone)]
struct VectorStates {
    /// [pole * n + conductor]: x at the start of the step.
    start: Vec<Complex64>,
    /// x' of the previous stage.
    slope: Vec<Complex64>,
    saved: (Vec<Complex64>, Vec<Complex64>),
}

impl VectorStates {
    fn new(y: &MatrixRational) -> Self {
        let zero = vec![Complex64::ZERO; y.poles.len() * y.n];
        VectorStates {
            start: zero.clone(),
            slope: zero.clone(),
            saved: (zero.clone(), zero),
        }
    }

    fn reset(&mut self) {
        for x in self.start.iter_mut().chain(self.slope.iter_mut()) {
            *x = Complex64::ZERO;
        }
    }

    /// The known part of the currents for `stage`: the currents are
    /// conductance(alpha) v + this, added to `j`.
    #[inline]
    fn known<const M: usize>(&self, y: &MatrixRational, stage: &Stage, j: &mut [f64; M]) {
        let n = y.n;
        let mut u = [Complex64::ZERO; M];
        for (k, p) in y.poles.iter().enumerate() {
            let d = (Complex64::new(stage.alpha, 0.0) - p.q).inv();
            for c in 0..n {
                let carried = self.start[k * n + c] * stage.alpha + self.slope[k * n + c] * stage.c;
                u[c] = carried * d;
            }
            for (i, j) in j.iter_mut().enumerate().take(n) {
                let row = &p.r[i * n..(i + 1) * n];
                let mut s = 0.0;
                for (r, u) in row.iter().zip(&u) {
                    s += r.re * u.re - r.im * u.im;
                }
                *j += p.weight * s;
            }
        }
    }

    /// Row `row` of `known`: the same sums in the same order, added to `j`.
    #[inline]
    fn known_row<const M: usize>(
        &self,
        y: &MatrixRational,
        stage: &Stage,
        row: usize,
        j: &mut f64,
    ) {
        let n = y.n;
        let mut u = [Complex64::ZERO; M];
        for (k, p) in y.poles.iter().enumerate() {
            let d = (Complex64::new(stage.alpha, 0.0) - p.q).inv();
            for c in 0..n {
                let carried = self.start[k * n + c] * stage.alpha + self.slope[k * n + c] * stage.c;
                u[c] = carried * d;
            }
            let r = &p.r[row * n..(row + 1) * n];
            let mut s = 0.0;
            for (r, u) in r.iter().zip(&u) {
                s += r.re * u.re - r.im * u.im;
            }
            *j += p.weight * s;
        }
    }

    /// The currents at the voltages `v` of the conductors with the
    /// conductance matrix `g` of the stage, added to `i`.
    #[inline]
    fn current<const M: usize>(
        &self,
        y: &MatrixRational,
        g: &Mat<M>,
        stage: &Stage,
        v: &[f64; M],
        i: &mut [f64; M],
    ) {
        let n = y.n;
        for p in 0..n {
            i[p] += (0..n).fold(0.0, |s, q| s + g[p][q] * v[q]);
        }
        self.known(y, stage, i);
    }

    /// Row `row` of `current`, added to `i`.
    #[inline]
    fn current_row<const M: usize>(
        &self,
        y: &MatrixRational,
        g: &Mat<M>,
        stage: &Stage,
        v: &[f64; M],
        row: usize,
        i: &mut f64,
    ) {
        *i += (0..y.n).fold(0.0, |s, q| s + g[row][q] * v[q]);
        self.known_row::<M>(y, stage, row, i);
    }

    /// Takes the solution of `stage` with the voltages `v`.
    fn advance<const M: usize>(&mut self, y: &MatrixRational, stage: &Stage, v: &[f64; M]) {
        let n = y.n;
        for (k, p) in y.poles.iter().enumerate() {
            let d = (Complex64::new(stage.alpha, 0.0) - p.q).inv();
            for (c, &v) in v.iter().enumerate().take(n) {
                let i = k * n + c;
                let x = (self.start[i] * stage.alpha + self.slope[i] * stage.c + v) * d;
                self.slope[i] = p.q * x + v;
                if stage.commit {
                    self.start[i] = x;
                }
            }
        }
    }

    /// The steady state of the voltages (rms phasors) `v`.
    fn steady(&mut self, y: &MatrixRational, omega: f64, v: &[Complex64]) {
        let n = y.n;
        for (k, p) in y.poles.iter().enumerate() {
            for c in 0..n {
                let x = steady_state(p.q, v[c], omega);
                self.start[k * n + c] = x;
                self.slope[k * n + c] = p.q * x + std::f64::consts::SQRT_2 * v[c].re;
            }
        }
    }

    fn save(&mut self) {
        self.saved.0.clone_from(&self.start);
        self.saved.1.clone_from(&self.slope);
    }

    /// `Element::keep_share` for the states.
    fn keep_share(&mut self, share: f64) {
        for (x, &x0) in self.start.iter_mut().zip(&self.saved.0) {
            *x = x0 + (*x - x0) * share;
        }
    }

    fn restore(&mut self) {
        self.start.clone_from(&self.saved.0);
        self.slope.clone_from(&self.saved.1);
    }
}

/// The voltages of the first n conductors of `nodes` in the solution `x`.
#[inline]
fn voltages<const M: usize>(n: usize, nodes: &[Node; M], x: &[f64]) -> [f64; M] {
    let mut v = [0.0; M];
    for (p, node) in nodes.iter().enumerate().take(n) {
        v[p] = volt(x, *node);
    }
    v
}

/// The phasors of the first n conductors of `nodes`.
fn phasors<const M: usize>(n: usize, nodes: &[Node; M], x: &[Complex64]) -> Vec<Complex64> {
    (0..n).map(|p| phasor(x, nodes[p])).collect()
}

/// One end of a phase-domain line: Yc and the correction from its nodes
/// to gnd.
pub(crate) struct PdEnd<const M: usize> {
    name: String,
    n: usize,
    nodes: [Node; M],
    yc: MatrixRational,
    yp: Option<MatrixRational>,
    states: VectorStates,
    correction: Option<VectorStates>,
}

impl<const M: usize> PdEnd<M> {
    pub fn new(
        name: String,
        nodes: [Node; M],
        yc: MatrixRational,
        yp: Option<MatrixRational>,
    ) -> Self {
        let states = VectorStates::new(&yc);
        let correction = yp.as_ref().map(VectorStates::new);
        PdEnd {
            name,
            n: yc.n,
            nodes,
            yc,
            yp,
            states,
            correction,
        }
    }

    /// The conductance matrix Yc(alpha) + Yp(alpha).
    fn conductance(&self, alpha: f64) -> Mat<M> {
        let mut g: Mat<M> = self.yc.at_real(alpha);
        if let Some(yp) = &self.yp {
            let c: Mat<M> = yp.at_real(alpha);
            for (g, c) in g.iter_mut().zip(&c) {
                for (g, c) in g.iter_mut().zip(c) {
                    *g += c;
                }
            }
        }
        g
    }

    /// The known currents of the conductors for `stage`.
    fn known(&self, stage: &Stage) -> [f64; M] {
        let mut j = [0.0; M];
        self.states.known(&self.yc, stage, &mut j);
        if let (Some(yp), Some(s)) = (&self.yp, &self.correction) {
            s.known(yp, stage, &mut j);
        }
        j
    }

    fn admittance(&self, omega: f64) -> Vec<Complex64> {
        let s = Complex64::new(0.0, omega);
        let mut y = self.yc.at(s);
        if let Some(yp) = &self.yp {
            for (y, c) in y.iter_mut().zip(yp.at(s)) {
                *y += c;
            }
        }
        y
    }
}

impl<const M: usize> Element for PdEnd<M> {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn prepare(&mut self, _stages: &Stages) -> Result<(), String> {
        self.states.reset();
        if let Some(c) = &mut self.correction {
            c.reset();
        }
        Ok(())
    }
    fn stamp(&self, alpha: f64, m: &mut dyn Stamp) {
        let g = self.conductance(alpha);
        stamp_conductance_matrix(m, &self.nodes, &[None; M], &g, self.n);
    }
    fn structure(&self, m: &mut dyn Stamp) {
        // Every entry between the conductors.
        let g = [[1.0; M]; M];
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
        let v = voltages(self.n, &self.nodes, x);
        self.states.advance(&self.yc, stage, &v);
        if let (Some(yp), Some(s)) = (&self.yp, &mut self.correction) {
            s.advance(yp, stage, &v);
        }
    }
    fn save(&mut self) {
        self.states.save();
        if let Some(c) = &mut self.correction {
            c.save();
        }
    }
    fn keep_share(&mut self, share: f64) {
        self.states.keep_share(share);
        if let Some(c) = &mut self.correction {
            c.keep_share(share);
        }
    }
    fn restore(&mut self) {
        self.states.restore();
        if let Some(c) = &mut self.correction {
            c.restore();
        }
    }
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        let y = self.admittance(omega);
        let n = self.n;
        for p in 0..n {
            for q in 0..n {
                add(m, self.nodes[p], self.nodes[q], y[p * n + q]);
            }
        }
    }
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        let y = self.admittance(omega);
        let n = self.n;
        (0..n).fold(Complex64::ZERO, |s, q| {
            s + y[k * n + q] * phasor(x, self.nodes[q])
        })
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        let v = phasors(self.n, &self.nodes, x);
        self.states.steady(&self.yc, omega, &v);
        if let (Some(yp), Some(s)) = (&self.yp, &mut self.correction) {
            s.steady(yp, omega, &v);
        }
    }
}

// ----------------------------------------------------- complex n x n algebra

fn identity(n: usize) -> Vec<Complex64> {
    let mut m = vec![Complex64::ZERO; n * n];
    for i in 0..n {
        m[i * n + i] = Complex64::ONE;
    }
    m
}

fn mul(n: usize, a: &[Complex64], b: &[Complex64]) -> Vec<Complex64> {
    let mut m = vec![Complex64::ZERO; n * n];
    for i in 0..n {
        for k in 0..n {
            let x = a[i * n + k];
            for j in 0..n {
                m[i * n + j] += x * b[k * n + j];
            }
        }
    }
    m
}

/// a^-1 b (n x n each) by elimination with partial pivoting; `None` when a
/// is singular to rounding.
fn solve(n: usize, a: &[Complex64], b: &[Complex64]) -> Option<Vec<Complex64>> {
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    let scale = a
        .iter()
        .fold(0.0_f64, |s, x| s.max(x.norm()))
        .max(f64::MIN_POSITIVE);
    for col in 0..n {
        let pivot =
            (col..n).max_by(|&i, &j| a[i * n + col].norm().total_cmp(&a[j * n + col].norm()))?;
        if a[pivot * n + col].norm() <= 1e-12 * scale {
            return None;
        }
        if pivot != col {
            for j in 0..n {
                a.swap(col * n + j, pivot * n + j);
                b.swap(col * n + j, pivot * n + j);
            }
        }
        let inv = a[col * n + col].inv();
        for i in col + 1..n {
            let f = a[i * n + col] * inv;
            if f == Complex64::ZERO {
                continue;
            }
            for j in col..n {
                let t = a[col * n + j];
                a[i * n + j] -= f * t;
            }
            for j in 0..n {
                let t = b[col * n + j];
                b[i * n + j] -= f * t;
            }
        }
    }
    for col in (0..n).rev() {
        let inv = a[col * n + col].inv();
        for j in 0..n {
            let mut v = b[col * n + j];
            for k in col + 1..n {
                v -= a[col * n + k] * b[k * n + j];
            }
            b[col * n + j] = v * inv;
        }
    }
    Some(b)
}

/// The states of P_g of one end for every group: [group][pole * n + conductor].
type GroupStates = Vec<Vec<Complex64>>;

/// What a stage left for the stage at the same place of the next step
/// (`PdLink::advance`): its place in steps from t = 0, the states of every
/// P_g of both ends after it and f.
#[derive(Debug)]
struct StageState<const M: usize> {
    position: f64,
    z: [GroupStates; 2],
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
            for (z, s) in z.iter_mut().zip(s) {
                z.clone_from(s);
            }
        }
        self.f = source.f;
    }
}

/// The weights of `convolution` for the intervals that come again (those of
/// the regular stages), per group and pole.
#[derive(Debug, Clone, Default)]
struct Weights {
    /// (dt, [group][pole] weights), a few of them.
    entries: Vec<(u64, Vec<Vec<[Complex64; 3]>>)>,
}

/// The states of every P_g of both ends, a value of f and the ends that got
/// a mark.
type States<const M: usize> = ([GroupStates; 2], Waves<M>, u8);

/// The link of a phase-domain line: what each end receives of the other,
/// one travel time of each group late, through the propagation functions.
pub(crate) struct PdLink<const M: usize> {
    name: String,
    n: usize,
    ends: [[Node; M]; 2],
    yc: MatrixRational,
    yp: Option<MatrixRational>,
    /// P_g of every group.
    propagation: Vec<MatrixRational>,
    taus: Vec<f64>,
    /// The states of Yc and of the correction of both ends, as the ends
    /// solve them.
    admittances: [VectorStates; 2],
    corrections: [Option<VectorStates>; 2],
    /// [end][group][pole * n + conductor]: the states of P_g driven by f of
    /// that end, at the time of the last sample.
    z: [GroupStates; 2],
    /// f of both ends at the last sample, and its time in steps.
    f_last: Waves<M>,
    last: f64,
    step_s: f64,
    weights: Weights,
    /// g of both ends, delayed: one line per group, each conductor a
    /// channel with the delay of the group.
    delays: Vec<BergeronLine<M>>,
    /// The steady state: omega and the phasors of f of both ends.
    steady_f: Option<(f64, [Vec<Complex64>; 2])>,
    /// After the first solution after a switching action: the states of
    /// every P_g at the action, f of that solution and the ends that got a
    /// mark.
    after: Option<States<M>>,
    saved: ([GroupStates; 2], Waves<M>, f64, Option<States<M>>),
    /// What the stages of the last two steps or so left, for the stages at
    /// the same places after them; `spare` keeps the room of those that
    /// were let go.
    stages: Vec<StageState<M>>,
    spare: Vec<StageState<M>>,
    /// The place of the first solution after the last mark of each end:
    /// what the stages left before it is not used.
    last_action: [f64; 2],
    saved_stages: (Vec<StageState<M>>, [f64; 2]),
    /// The conductance matrices of Yc and of the correction at a few stage
    /// coefficients (alpha as bits): they depend on alpha only.
    conductances: RefCell<Vec<(u64, Mat<M>, Mat<M>)>>,
    /// What `received` gave for a stage (its coefficients as bits), so that
    /// the columns of `current` compute it once. Every method that changes
    /// the link (`&mut self`) lets it go.
    received_last: Cell<Option<([u64; 4], Waves<M>)>>,
}

impl<const M: usize> PdLink<M> {
    pub fn new(
        name: String,
        from: [Node; M],
        to: [Node; M],
        yc: MatrixRational,
        yp: Option<MatrixRational>,
        propagation: Vec<MatrixRational>,
        taus: Vec<f64>,
    ) -> Self {
        let n = yc.n;
        let admittances = [VectorStates::new(&yc), VectorStates::new(&yc)];
        let corrections = [
            yp.as_ref().map(VectorStates::new),
            yp.as_ref().map(VectorStates::new),
        ];
        let zero: GroupStates = propagation
            .iter()
            .map(|p| vec![Complex64::ZERO; p.poles.len() * n])
            .collect();
        let delays = taus
            .iter()
            .enumerate()
            .map(|(g, &tau)| BergeronLine::delays(format!("{name}:delays{}", g + 1), &vec![tau; n]))
            .collect();
        PdLink {
            name,
            n,
            ends: [from, to],
            yc,
            yp,
            propagation,
            taus,
            admittances,
            corrections,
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
            conductances: RefCell::new(Vec::new()),
            received_last: Cell::new(None),
        }
    }

    /// The conductance matrices of Yc and of the correction (zero without
    /// one) at the coefficient `alpha`, as `MatrixRational::at_real` gives
    /// them.
    fn conductance(&self, alpha: f64) -> (Mat<M>, Mat<M>) {
        let key = alpha.to_bits();
        let mut cache = self.conductances.borrow_mut();
        if let Some((_, g, c)) = cache.iter().find(|(k, _, _)| *k == key) {
            return (*g, *c);
        }
        let g: Mat<M> = self.yc.at_real(alpha);
        let c: Mat<M> = match &self.yp {
            Some(yp) => yp.at_real(alpha),
            None => [[0.0; M]; M],
        };
        // The coefficients of the regular stages come again; those of split
        // steps rarely do.
        if cache.len() >= 8 {
            cache.remove(0);
        }
        cache.push((key, g, c));
        (g, c)
    }

    /// `received` for `stage`, computed once until the link changes.
    #[inline]
    fn received_once(&self, stage: &Stage) -> Waves<M> {
        let key = [
            stage.alpha.to_bits(),
            stage.c.to_bits(),
            stage.time_fraction.to_bits(),
            u64::from(stage.commit),
        ];
        if let Some((k, r)) = self.received_last.get() {
            if k == key {
                return r;
            }
        }
        let r = self.received(stage);
        self.received_last.set(Some((key, r)));
        r
    }

    /// Lets go of what `received_once` kept: the link is about to change.
    #[inline]
    fn changed(&mut self) {
        *self.received_last.get_mut() = None;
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
            for (z, now) in z.iter_mut().zip(now) {
                z.clone_from(now);
            }
        }
        s.f = *f;
        self.stages.push(s);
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
            .map(|p| p.poles.iter().map(|p| convolution(p.q, dt)).collect())
            .collect();
        // The intervals of the regular stages come again; those of split
        // steps rarely do.
        if self.weights.entries.len() >= 6 {
            self.weights.entries.remove(0);
        }
        self.weights.entries.push((key, w));
        self.weights.entries.len() - 1
    }

    /// Moves the states of every P_g of `end` over `dt` seconds in which f
    /// goes in a straight line from `start` to `end_value`.
    fn integrate_end(&mut self, end: usize, dt: f64, start: &Waves<M>, end_value: &Waves<M>) {
        if dt <= 0.0 {
            return;
        }
        let i = self.weights(dt);
        let n = self.n;
        for (z, weights) in self.z[end].iter_mut().zip(&self.weights.entries[i].1) {
            for (z, [e, a0, a1]) in z.chunks_exact_mut(n).zip(weights) {
                for (c, z) in z.iter_mut().enumerate() {
                    *z = *e * *z + *a0 * start[end][c] + *a1 * end_value[end][c];
                }
            }
        }
    }

    /// g of group `g` at `end` for the wave `f` of that end: P_g f from the
    /// states of now.
    #[inline]
    fn output(&self, end: usize, g: usize, f: &[f64; M]) -> [f64; M] {
        let mut out = [0.0; M];
        self.propagation[g].output(&self.z[end][g], f, &mut out);
        out
    }

    /// What arrives at each end for `stage`: the sum over the groups of
    /// what the other end recorded one travel time of the group earlier.
    #[inline]
    fn received(&self, stage: &Stage) -> Waves<M> {
        let mut r = [[0.0; M]; 2];
        for d in &self.delays {
            let e = d.received(stage);
            for end in 0..2 {
                for p in 0..self.n {
                    r[end][p] += e[end][p];
                }
            }
        }
        r
    }

    /// Records g of every group (`g[group]`) for `stage`.
    fn record(&mut self, stage: &Stage, g: &[Waves<M>]) {
        for (d, g) in self.delays.iter_mut().zip(g) {
            d.record(stage, *g);
        }
    }

    /// The currents of Yc (and those of the correction, with `correction`)
    /// at `end` for `stage` with the voltages `v`.
    fn end_currents(&self, end: usize, stage: &Stage, v: &[f64; M], correction: bool) -> [f64; M] {
        let (g, c) = self.conductance(stage.alpha);
        let mut i = [0.0; M];
        self.admittances[end].current(&self.yc, &g, stage, v, &mut i);
        if correction {
            if let (Some(yp), Some(s)) = (&self.yp, &self.corrections[end]) {
                s.current(yp, &c, stage, v, &mut i);
            }
        }
        i
    }

    /// Current `row` of `end_currents` with the correction, alone.
    fn end_current(&self, end: usize, stage: &Stage, v: &[f64; M], row: usize) -> f64 {
        let (g, c) = self.conductance(stage.alpha);
        let mut i = 0.0;
        self.admittances[end].current_row(&self.yc, &g, stage, v, row, &mut i);
        if let (Some(yp), Some(s)) = (&self.yp, &self.corrections[end]) {
            s.current_row(yp, &c, stage, v, row, &mut i);
        }
        i
    }

    /// The two-port of the line without the correction at `omega` (n x n
    /// each): the currents into the line at an end are `own` times its
    /// voltages plus `transfer` times those of the other end, with
    /// own = (I - H^2)^-1 (I + H^2) Yc and transfer = -2 (I - H^2)^-1 H Yc;
    /// and Yc. `None` where I - H^2 is singular.
    #[allow(clippy::type_complexity)]
    fn two_port(&self, omega: f64) -> Option<(Vec<Complex64>, Vec<Complex64>, Vec<Complex64>)> {
        let n = self.n;
        let s = Complex64::new(0.0, omega);
        let yc = self.yc.at(s);
        let mut h = vec![Complex64::ZERO; n * n];
        for (p, &tau) in self.propagation.iter().zip(&self.taus) {
            let delay = Complex64::from_polar(1.0, -omega * tau);
            for (h, v) in h.iter_mut().zip(p.at(s)) {
                *h += v * delay;
            }
        }
        let h2 = mul(n, &h, &h);
        let i = identity(n);
        let lhs: Vec<Complex64> = i.iter().zip(&h2).map(|(a, b)| a - b).collect();
        let plus: Vec<Complex64> = i.iter().zip(&h2).map(|(a, b)| a + b).collect();
        let own = solve(n, &lhs, &mul(n, &plus, &yc))?;
        let hy = mul(n, &h, &yc);
        let mut transfer = solve(n, &lhs, &hy)?;
        for t in &mut transfer {
            *t *= -2.0;
        }
        Some((own, transfer, yc))
    }

    fn correction_at(&self, omega: f64) -> Vec<Complex64> {
        match &self.yp {
            Some(yp) => yp.at(Complex64::new(0.0, omega)),
            None => vec![Complex64::ZERO; self.n * self.n],
        }
    }
}

impl<const M: usize> Element for PdLink<M> {
    fn acts_at_steps(&self) -> bool {
        false
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn prepare(&mut self, stages: &Stages) -> Result<(), String> {
        self.changed();
        for d in &mut self.delays {
            d.prepare(stages)?;
        }
        self.step_s = stages.time_step_s;
        self.weights = Weights::default();
        for a in &mut self.admittances {
            a.reset();
        }
        for c in self.corrections.iter_mut().flatten() {
            c.reset();
        }
        for z in self.z.iter_mut().flatten() {
            z.iter_mut().for_each(|x| *x = Complex64::ZERO);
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
            // -sum_g g(t - tau_g) of the other end into the line: a current
            // out of the line, as the end of a bergeron_line.
            let r = self.received_once(stage);
            for (nodes, r) in self.ends.iter().zip(&r) {
                for (node, r) in nodes.iter().zip(r).take(self.n) {
                    inject(b, *node, None, -r);
                }
            }
        }
    }
    /// Currents 0 to n - 1: into the line at end 0, n to 2n - 1 at end 1;
    /// those of the end (from the same states of Yc and of the correction)
    /// and of the link together, so that a column has one owner when the
    /// circuit is divided.
    fn current(&self, k: usize, _t: f64, stage: &Stage, x: &[f64]) -> f64 {
        let (end, p) = (k / self.n, k % self.n);
        let v = voltages(self.n, &self.ends[end], x);
        self.end_current(end, stage, &v, p) - self.received_once(stage)[end][p]
    }
    fn advance(&mut self, stage: &Stage, x: &[f64]) {
        let received = self.received_once(stage);
        self.changed();
        let n = self.n;
        let groups = self.propagation.len();
        // f = 2 (yc * v) - sum_g g(t - tau_g) at both ends.
        let mut f = [[0.0; M]; 2];
        for end in 0..2 {
            let v = voltages(n, &self.ends[end], x);
            let i = self.end_currents(end, stage, &v, false);
            for p in 0..n {
                f[end][p] = 2.0 * i[p] - received[end][p];
            }
            self.admittances[end].advance(&self.yc, stage, &v);
            if let (Some(yp), Some(s)) = (&self.yp, &mut self.corrections[end]) {
                s.advance(yp, stage, &v);
            }
        }
        let mut g = vec![[[0.0; M]; 2]; groups];
        if stage.is_initial() {
            // At t = 0, as `FdLink::advance`: the states of P stay those of
            // t = 0, f is taken back to t = 0 along the steady state, and
            // what `record` takes back along the steady state of g is added.
            let mut f0 = f;
            if let Some((omega, phasors)) = &self.steady_f {
                let t = stage.time_fraction / stage.alpha;
                for end in 0..2 {
                    for p in 0..n {
                        let at = |t: f64| {
                            (phasors[end][p]
                                * Complex64::from_polar(std::f64::consts::SQRT_2, omega * t))
                            .re
                        };
                        f0[end][p] -= at(t) - at(0.0);
                    }
                }
            }
            let t = stage.time_fraction / stage.alpha;
            for (k, g) in g.iter_mut().enumerate() {
                for end in 0..2 {
                    g[end] = self.output(end, k, &f0[end]);
                }
                for p in 0..n {
                    let (late, at_zero) = (
                        self.delays[k].before_start(p, t),
                        self.delays[k].before_start(p, 0.0),
                    );
                    for (end, g) in g.iter_mut().enumerate() {
                        g[p] += late[end] - at_zero[end];
                    }
                }
            }
            self.f_last = f0;
            self.last = 0.0;
            self.spare.append(&mut self.stages);
            self.last_action = [f64::NEG_INFINITY; 2];
            self.record(stage, &g);
            return;
        }
        let position = self.delays[0].position(stage);
        // A switching action can make f jump: as `FdLink::advance`, the value
        // of f just after it is taken back from the two solutions after it,
        // and the interval integrated again from it, for every group.
        if let (Some((at, first, solved_for)), Some(after)) =
            (self.delays[0].action_sampled(), self.after.take())
        {
            let marks = after.2;
            if position > solved_for && first > at {
                let back = (solved_for - at) / (position - solved_for);
                let mut start = [[0.0; M]; 2];
                for end in 0..2 {
                    for p in 0..n {
                        let f1 = self.f_last[end][p];
                        start[end][p] = f1 + (f1 - f[end][p]) * back;
                    }
                }
                let mut just_after = vec![[[0.0; M]; 2]; groups];
                let mut g1 = vec![[[0.0; M]; 2]; groups];
                for end in (0..2).filter(|e| marks & (1 << e) != 0) {
                    self.z[end].clone_from(&after.0[end]);
                    for (k, j) in just_after.iter_mut().enumerate() {
                        j[end] = self.output(end, k, &start[end]);
                    }
                    self.integrate_end(end, (first - at) * self.step_s, &start, &after.1);
                    for (k, g1) in g1.iter_mut().enumerate() {
                        g1[end] = self.output(end, k, &after.1[end]);
                    }
                }
                for (k, d) in self.delays.iter_mut().enumerate() {
                    d.amend_after_action(marks, just_after[k], g1[k]);
                }
            }
        }
        let taken = self.delays[0].action_taken();
        if taken != 0 {
            self.after = Some((self.z.clone(), f, taken));
            for (end, last) in self.last_action.iter_mut().enumerate() {
                if taken & (1 << end) != 0 {
                    *last = position;
                }
            }
        }
        // Each P_g is convolved per stage, as P of `FdLink::advance`.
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
            for (z, s) in self.z[end].iter_mut().zip(&self.stages[one].z[end]) {
                z.clone_from(s);
            }
            for (z, weights) in self.z[end].iter_mut().zip(&self.weights.entries[line].1) {
                for (z, [e, a0, a1]) in z.chunks_exact_mut(n).zip(weights) {
                    for (c, z) in z.iter_mut().enumerate() {
                        *z = *e * *z + *a0 * f1[c] + *a1 * f[end][c];
                    }
                }
            }
        }
        for (k, g) in g.iter_mut().enumerate() {
            for end in 0..2 {
                g[end] = self.output(end, k, &f[end]);
            }
        }
        self.keep_stage(position, &f);
        self.f_last = f;
        self.last = position;
        self.record(stage, &g);
    }
    fn begin_part(&mut self, t_start: f64, t_end: f64, ends_at_grid_point: bool) {
        self.changed();
        for d in &mut self.delays {
            d.begin_part(t_start, t_end, ends_at_grid_point);
        }
    }
    fn after_action(&mut self) {
        self.changed();
        for d in &mut self.delays {
            d.after_action();
        }
    }
    fn after_action_at_ends(&mut self, ends: [bool; 2]) {
        self.changed();
        for d in &mut self.delays {
            d.after_action_at_ends(ends);
        }
    }
    fn save(&mut self) {
        for d in &mut self.delays {
            d.save();
        }
        for a in &mut self.admittances {
            a.save();
        }
        for c in self.corrections.iter_mut().flatten() {
            c.save();
        }
        for (s, z) in self.saved.0.iter_mut().zip(&self.z) {
            for (s, z) in s.iter_mut().zip(z) {
                s.clone_from(z);
            }
        }
        self.saved.1 = self.f_last;
        self.saved.2 = self.last;
        self.saved.3.clone_from(&self.after);
        self.saved_stages.0.clone_from(&self.stages);
        self.saved_stages.1 = self.last_action;
    }
    fn keep_share(&mut self, share: f64) {
        let corrections = self.corrections.iter_mut().flatten();
        for states in self.admittances.iter_mut().chain(corrections) {
            states.keep_share(share);
        }
    }
    fn restore(&mut self) {
        self.changed();
        for d in &mut self.delays {
            d.restore();
        }
        for a in &mut self.admittances {
            a.restore();
        }
        for c in self.corrections.iter_mut().flatten() {
            c.restore();
        }
        for (z, s) in self.z.iter_mut().zip(&self.saved.0) {
            for (z, s) in z.iter_mut().zip(s) {
                z.clone_from(s);
            }
        }
        self.f_last = self.saved.1;
        self.last = self.saved.2;
        self.after.clone_from(&self.saved.3);
        self.stages.clone_from(&self.saved_stages.0);
        self.last_action = self.saved_stages.1;
    }
    fn phasor_singular(&self, omega: f64) -> Option<usize> {
        if self.two_port(omega).is_some() {
            return None;
        }
        Some(self.ends.iter().flatten().find_map(|n| *n).unwrap_or(0))
    }
    /// What the link adds to the admittances of the ends: own - Yc at an end
    /// (the end stamps Yc and the correction), transfer between them.
    fn stamp_phasor(&self, omega: f64, m: &mut dyn Stamp<Complex64>) {
        let (own, transfer, yc) = self
            .two_port(omega)
            .expect("phasor_singular was checked before the phasor solution");
        let n = self.n;
        for end in 0..2 {
            let (here, there) = (&self.ends[end], &self.ends[1 - end]);
            for p in 0..n {
                for q in 0..n {
                    let k = p * n + q;
                    add(m, here[p], here[q], own[k] - yc[k]);
                    add(m, here[p], there[q], transfer[k]);
                }
            }
        }
    }
    /// The currents into the line, those of the end included (`current`).
    fn current_phasor(&self, k: usize, omega: f64, x: &[Complex64]) -> Complex64 {
        let (own, transfer, _) = self
            .two_port(omega)
            .expect("phasor_singular was checked before the phasor solution");
        let yp = self.correction_at(omega);
        let n = self.n;
        let (end, p) = (k / n, k % n);
        let (here, there) = (&self.ends[end], &self.ends[1 - end]);
        (0..n).fold(Complex64::ZERO, |s, q| {
            let j = p * n + q;
            s + (own[j] + yp[j]) * phasor(x, here[q]) + transfer[j] * phasor(x, there[q])
        })
    }
    fn init_from_phasor(&mut self, omega: f64, x: &[Complex64]) {
        self.changed();
        let n = self.n;
        let (own, transfer, yc) = self
            .two_port(omega)
            .expect("phasor_singular was checked before the phasor solution");
        let v = [0, 1].map(|end| phasors(n, &self.ends[end], x));
        // The waves f = Yc V + I of both ends, I the currents into the line
        // without the correction.
        let mut f = [vec![Complex64::ZERO; n], vec![Complex64::ZERO; n]];
        for (end, f) in f.iter_mut().enumerate() {
            let (here, there) = (&v[end], &v[1 - end]);
            for (p, f) in f.iter_mut().enumerate() {
                *f = (0..n).fold(Complex64::ZERO, |s, q| {
                    let j = p * n + q;
                    s + (yc[j] + own[j]) * here[q] + transfer[j] * there[q]
                });
            }
        }
        let s = Complex64::new(0.0, omega);
        for end in 0..2 {
            self.admittances[end].steady(&self.yc, omega, &v[end]);
            if let (Some(yp), Some(c)) = (&self.yp, &mut self.corrections[end]) {
                c.steady(yp, omega, &v[end]);
            }
            for p in 0..n {
                self.f_last[end][p] = std::f64::consts::SQRT_2 * f[end][p].re;
            }
        }
        for (k, prop) in self.propagation.iter().enumerate() {
            let pm = prop.at(s);
            let mut g = [[Complex64::ZERO; M]; 2];
            for end in 0..2 {
                for p in 0..n {
                    g[end][p] = (0..n).fold(Complex64::ZERO, |s, q| s + pm[p * n + q] * f[end][q]);
                }
                for (i, pole) in prop.poles.iter().enumerate() {
                    for c in 0..n {
                        self.z[end][k][i * n + c] = steady_state(pole.q, f[end][c], omega);
                    }
                }
            }
            self.delays[k].set_steady(omega, g);
        }
        self.last = 0.0;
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
    fn a_share_of_a_part_is_kept_of_the_states_of_both_ends() {
        // Yc and the correction with one pole each, held at v for one stage of
        // backward Euler of the length w: x' = q x + v from x0 gives
        // x1 = (x0/w + v)/(1/w - q). A part of the length l keeps
        // x0 + l/w (x1 - x0), in the two ends and in the link between them.
        let (q, x0, v) = ([-3e4, -8e4], [2e-3, -5e-3], [40.0, -70.0]);
        let (w, l) = (5e-6, 1.5e-6);
        let one = |q: f64, r: f64| {
            let residue: model::ResidueMatrix = vec![vec![model::PoleValue::Real(r)]];
            MatrixRational::new(
                1,
                Some(&[vec![0.01]]),
                &[model::PoleValue::Real(q)],
                &[residue],
            )
        };
        let (yc, yp) = (one(q[0], 1e2), one(q[1], 3e1));
        let mut link = PdLink::<1>::new(
            "L".into(),
            [Some(0)],
            [Some(1)],
            yc.clone(),
            Some(yp.clone()),
            vec![MatrixRational::new(1, Some(&[vec![1.0]]), &[], &[])],
            vec![1e-4],
        );
        let ends = [0, 1]
            .map(|node| PdEnd::<1>::new("E".into(), [Some(node)], yc.clone(), Some(yp.clone())));
        let stages = Stages::new(model::Method::TwoStageDirk, 1e-4);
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
        let right = |states: &VectorStates, q: f64, end: usize| {
            let x1 = (x0[end] / w + v[end]) / (1.0 / w - q);
            let expected = x0[end] + l / w * (x1 - x0[end]);
            let x = states.start[0];
            assert!(
                (x - expected).norm() < 1e-12 * expected.abs(),
                "end {end}: {x} {expected}"
            );
        };
        link.prepare(&stages).unwrap();
        for (end, x0) in x0.into_iter().enumerate() {
            link.admittances[end].start[0] = Complex64::new(x0, 0.0);
            link.corrections[end].as_mut().unwrap().start[0] = Complex64::new(x0, 0.0);
        }
        part(&mut link);
        for end in 0..2 {
            right(&link.admittances[end], q[0], end);
            right(link.corrections[end].as_ref().unwrap(), q[1], end);
        }
        for (end, mut e) in ends.into_iter().enumerate() {
            e.prepare(&stages).unwrap();
            e.states.start[0] = Complex64::new(x0[end], 0.0);
            e.correction.as_mut().unwrap().start[0] = Complex64::new(x0[end], 0.0);
            part(&mut e);
            right(&e.states, q[0], end);
            right(e.correction.as_ref().unwrap(), q[1], end);
        }
    }
}
