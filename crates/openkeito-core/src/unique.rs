//! Whether the solution of a factorized system is unique to working
//! precision (#2, E208).
//!
//! Entries that cancel, such as the conductances of resistors and the
//! negative conductance of a dependent source that feeds them back, or the
//! admittances of an inductance and a capacitance at resonance, can leave a
//! matrix that is singular but for the rounding of the sum. Its LU
//! factorization then passes the test of its pivots: the rows are scaled by
//! their largest entry after the sum, which is itself a rounding error. The
//! solution is a number that the rounding alone fixes, and it changes with
//! the order of the components and the solver.
//!
//! The examination compares the matrix with what the elements wrote into it
//! before the sum: E holds, for every entry, the sum of the magnitudes
//! written into it. After a factorization that succeeded:
//!
//! 1. p = |u_kk| over the largest magnitude written into the row of the
//!    pivot. Where no p is below `TRIGGER`, the solution is unique (the
//!    usual case; it costs a pass over the pivots).
//! 2. Skeel's componentwise condition || |A^-1| E 1 ||_inf (Skeel, "Scaling
//!    for numerical stability in Gaussian elimination", J. ACM 26(3), 1979),
//!    estimated by Higham's 1-norm estimator ("FORTRAN codes for estimating
//!    the one-norm of a real or complex matrix", ACM Trans. Math. Softw.
//!    14(4), 1988) with solutions of A and of its transpose. The estimate is a
//!    lower bound (0.6 to 1 times the norm in random tests), so only an
//!    estimate at most `LIMIT / SKEEL_MARGIN` passes: unique.
//! 3. Bauer's componentwise condition, the spectral radius rho of
//!    |A^-1| E (Bauer, "Genauigkeitsfragen bei der Lösung linearer
//!    Gleichungssysteme", ZAMM 46(7), 1966), which does not change with a
//!    scaling of the rows or of the columns and is at most the one of step
//!    2. It measures the componentwise distance d to the nearest singular
//!    matrix, the least d with a singular A + D, |D| <= d E: 1 / rho <= d <=
//!    (3 + 2 sqrt 2) n / rho (Rump, "Ill-conditioned matrices are
//!    componentwise near to singularity", SIAM Review 41(1), 1999; the lower
//!    bound is Bauer's). With rho above `LIMIT` a singular matrix lies within
//!    about 47 n eps E of A, a perturbation of the order of n times the
//!    rounding of the sums. At most `LIMIT`: unique; otherwise (or NaN) not
//!    unique.
//!
//! Steps 2 and 3 take only the connected sets of the matrix that hold a pivot
//! below `TRIGGER`: the matrix of a set is factorized as if it were alone.

use faer::traits::ComplexField;

use crate::linalg::{Factors, Scalar};

/// The estimate of step 2 skips step 3 only when it is below `LIMIT` by this
/// factor: it can be below the norm it estimates.
const SKEEL_MARGIN: f64 = 10.0;

/// A pivot below this fraction of the largest magnitude written into its
/// row starts the examination (step 1). The solutions that rounding alone
/// fixed had pivots below 1.3e-9 of it.
pub(crate) const TRIGGER: f64 = 1e-6;

/// The componentwise condition above which the solution is not unique to
/// working precision: 1 / (8 eps), about 5.6e14.
pub(crate) const LIMIT: f64 = 1.0 / (8.0 * f64::EPSILON);

/// An entry whose sum is below this fraction of the magnitudes written into
/// it cancels: the elements that wrote it are named in E208.
const CANCELLED: f64 = 1e-3;

/// Connected sets of up to this many unknowns hold |A^-1| in memory for
/// step 3; in larger ones its columns are solved again at every iteration.
const EXPLICIT: usize = 2000;

/// The iterations of step 3 with |A^-1| in memory, and without.
const ITERATIONS: usize = 300;
const ITERATIONS_SOLVED: usize = 12;

/// Rounding errors alone fix the solution.
#[derive(Debug, Clone)]
pub(crate) struct NotUnique {
    /// The unknown that the rounding moves most (the largest entry of the
    /// eigenvector of step 3).
    pub unknown: usize,
    /// The componentwise condition rho (NaN where it is not a number).
    pub condition: f64,
    /// The entries in the row and the column of `unknown` whose sum cancels,
    /// the most cancelled first; without such an entry, every entry of the
    /// row and the column.
    pub positions: Vec<(usize, usize)>,
    /// `positions` cancel.
    pub cancelled: bool,
}

/// Finds the elements that write into `NotUnique::positions`, for the names
/// of E208: the caller sets `element` before each element writes.
pub(crate) struct Writers<'a> {
    positions: &'a [(usize, usize)],
    element: &'a std::cell::Cell<usize>,
    /// The place in `positions` and the element.
    found: Vec<(usize, usize)>,
}

impl<'a> Writers<'a> {
    pub fn new(positions: &'a [(usize, usize)], element: &'a std::cell::Cell<usize>) -> Self {
        Writers {
            positions,
            element,
            found: Vec::new(),
        }
    }

    /// The elements found, in the order of `positions`, each once.
    pub fn elements(mut self) -> Vec<usize> {
        self.found.sort_by_key(|&(k, _)| k);
        let mut elements: Vec<usize> = Vec::new();
        for (_, e) in self.found {
            if !elements.contains(&e) {
                elements.push(e);
            }
        }
        elements
    }
}

impl<T: Scalar> crate::linalg::Stamp<T> for Writers<'_> {
    fn add(&mut self, row: usize, col: usize, value: T) {
        if value == T::ZERO {
            return;
        }
        if let Some(k) = self.positions.iter().position(|&p| p == (row, col)) {
            self.found.push((k, self.element.get()));
        }
    }
}

/// An entry of the matrix: its value and the sum of the magnitudes written
/// into it.
struct Entry<T> {
    row: usize,
    col: usize,
    value: T,
    written: f64,
}

/// The entries as the elements wrote them, summed by position.
fn merge<T: Scalar>(entries: &[(usize, usize, T)]) -> Vec<Entry<T>> {
    let mut sorted = entries.to_vec();
    sorted.sort_by_key(|&(row, col, _)| (row, col));
    let mut merged: Vec<Entry<T>> = Vec::new();
    for (row, col, v) in sorted {
        match merged.last_mut() {
            Some(e) if e.row == row && e.col == col => {
                e.value = e.value + v;
                e.written += v.magnitude();
            }
            _ => merged.push(Entry {
                row,
                col,
                value: v,
                written: v.magnitude(),
            }),
        }
    }
    merged
}

/// Union-find over the unknowns.
struct Sets(Vec<usize>);

impl Sets {
    fn find(&mut self, mut k: usize) -> usize {
        while self.0[k] != k {
            self.0[k] = self.0[self.0[k]];
            k = self.0[k];
        }
        k
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

/// Examines the factors `f` of the matrix that `entries` wrote (steps 2 and
/// 3); `pivots` holds the column of every pivot and its p of step 1.
pub(crate) fn examine<T: Scalar + ComplexField>(
    f: &Factors<T>,
    entries: &[(usize, usize, T)],
    pivots: &[(usize, f64)],
) -> Result<(), NotUnique> {
    let n = pivots.len();
    let merged = merge(entries);
    let mut sets = Sets((0..n).collect());
    for e in merged.iter().filter(|e| e.written > 0.0) {
        sets.join(e.row, e.col);
    }
    let set: Vec<usize> = (0..n).map(|k| sets.find(k)).collect();
    let mut examined = vec![false; n];
    for &(col, p) in pivots {
        if p.is_nan() || p < TRIGGER {
            examined[set[col]] = true;
        }
    }
    // Step 2 over the sets examined: g = E 1 in their rows, 0 elsewhere.
    let mut g = vec![0.0; n];
    for e in &merged {
        if examined[set[e.row]] {
            g[e.row] += e.written;
        }
    }
    if skeel(f, &g) * SKEEL_MARGIN <= LIMIT {
        return Ok(());
    }
    // Step 3, set by set.
    let mut worst: Option<(f64, usize)> = None;
    for root in (0..n).filter(|&k| set[k] == k && examined[k]) {
        let members: Vec<usize> = (0..n).filter(|&k| set[k] == root).collect();
        let (rho, unknown) = spectral_radius(f, &members, &merged, &set);
        let worse = match worst {
            None => true,
            Some((w, _)) => !w.is_nan() && (rho.is_nan() || rho > w),
        };
        if (rho.is_nan() || rho > LIMIT) && worse {
            worst = Some((rho, unknown));
        }
    }
    let Some((condition, unknown)) = worst else {
        return Ok(());
    };
    let mut around: Vec<(f64, (usize, usize))> = merged
        .iter()
        .filter(|e| (e.row == unknown || e.col == unknown) && e.written > 0.0)
        .map(|e| (e.value.magnitude() / e.written, (e.row, e.col)))
        .collect();
    around.sort_by(|a, b| a.0.total_cmp(&b.0));
    let cancelled = around.iter().any(|a| a.0 < CANCELLED);
    if cancelled {
        around.retain(|a| a.0 < CANCELLED);
    }
    Err(NotUnique {
        unknown,
        condition,
        positions: around.into_iter().map(|a| a.1).collect(),
        cancelled,
    })
}

/// Higham's estimate of || |A^-1| g ||_inf for g >= 0 (step 2): the 1-norm of
/// C = D_g A^-T, whose products C x and C^H x are solutions of A^T and of A.
/// It is a lower bound of the norm, and usually the norm itself.
fn skeel<T: Scalar + ComplexField>(f: &Factors<T>, g: &[f64]) -> f64 {
    let n = g.len();
    if n == 0 {
        return 0.0;
    }
    let conj = |v: T| T::conj_impl(&v);
    let apply = |x: &[T]| -> Vec<T> {
        let mut y = vec![T::ZERO; n];
        f.solve_transpose(x, &mut y);
        for (y, g) in y.iter_mut().zip(g) {
            *y = y.scale(*g);
        }
        y
    };
    let apply_adjoint = |x: &[T]| -> Vec<T> {
        let t: Vec<T> = x.iter().zip(g).map(|(x, g)| conj(*x).scale(*g)).collect();
        let mut y = vec![T::ZERO; n];
        f.solve(&t, &mut y);
        y.into_iter().map(conj).collect()
    };
    let norm = |y: &[T]| y.iter().map(|v| v.magnitude()).sum::<f64>();
    let sign = |y: &[T]| -> Vec<T> {
        y.iter()
            .map(|&v| {
                let a = v.magnitude();
                if a > 0.0 && a.is_finite() {
                    v.scale(1.0 / a)
                } else {
                    T::ONE
                }
            })
            .collect()
    };
    let largest = |z: &[T]| {
        let mut j = 0;
        for (k, v) in z.iter().enumerate() {
            if v.magnitude() > z[j].magnitude() {
                j = k;
            }
        }
        j
    };
    let mut x = vec![T::ONE.scale(1.0 / n as f64); n];
    let y = apply(&x);
    let mut estimate = norm(&y);
    if n == 1 || !estimate.is_finite() {
        return estimate;
    }
    let mut xi = sign(&y);
    let mut j = largest(&apply_adjoint(&xi));
    for iteration in 2..=5 {
        x.fill(T::ZERO);
        x[j] = T::ONE;
        let y = apply(&x);
        let before = estimate;
        let next = norm(&y);
        if !next.is_finite() {
            return next;
        }
        estimate = estimate.max(next);
        let s = sign(&y);
        if s == xi || next <= before {
            break;
        }
        xi = s;
        let z = apply_adjoint(&xi);
        let last = j;
        j = largest(&z);
        if z[last].magnitude() == z[j].magnitude() || iteration == 5 {
            break;
        }
    }
    // The alternating vector of the estimator, for matrices that mislead
    // the iteration.
    for (i, x) in x.iter_mut().enumerate() {
        let s = if i % 2 == 0 { 1.0 } else { -1.0 };
        *x = T::ONE.scale(s * (1.0 + i as f64 / (n - 1) as f64));
    }
    let other = 2.0 * norm(&apply(&x)) / (3.0 * n as f64);
    if other.is_nan() {
        return other;
    }
    estimate.max(other)
}

/// The spectral radius of |A^-1| E within the connected set `members` (step
/// 3), by power iteration from the vector of ones, and the unknown of the
/// largest entry of its vector. For x > 0 the ratios (|A^-1| E x)_i / x_i
/// bound it from below and from above (Collatz-Wielandt): the iteration ends
/// as soon as they lie on one side of `LIMIT`, or within 1e-3 of each other.
fn spectral_radius<T: Scalar + ComplexField>(
    f: &Factors<T>,
    members: &[usize],
    merged: &[Entry<T>],
    set: &[usize],
) -> (f64, usize) {
    let n = set.len();
    let m = members.len();
    let root = set[members[0]];
    let mut local = vec![usize::MAX; n];
    for (l, &k) in members.iter().enumerate() {
        local[k] = l;
    }
    let e: Vec<(usize, usize, f64)> = merged
        .iter()
        .filter(|e| set[e.row] == root && e.written > 0.0)
        .map(|e| (local[e.row], local[e.col], e.written))
        .collect();
    let mut unit = vec![T::ZERO; n];
    let mut column = vec![T::ZERO; n];
    let mut solve = |k: usize, column: &mut [T]| {
        unit[k] = T::ONE;
        f.solve(&unit, column);
        unit[k] = T::ZERO;
    };
    let explicit = m <= EXPLICIT;
    // |A^-1| of the set, row by row.
    let mut inverse = Vec::new();
    if explicit {
        inverse = vec![0.0; m * m];
        for (j, &k) in members.iter().enumerate() {
            solve(k, &mut column);
            for (i, &u) in members.iter().enumerate() {
                inverse[i * m + j] = column[u].magnitude();
            }
        }
    }
    let mut x = vec![1.0_f64; m];
    let mut y = vec![0.0_f64; m];
    let mut ex = vec![0.0_f64; m];
    let mut ratio = f64::NAN;
    let mut top = 0;
    let iterations = if explicit {
        ITERATIONS
    } else {
        ITERATIONS_SOLVED
    };
    for _ in 0..iterations {
        ex.fill(0.0);
        for &(r, c, w) in &e {
            ex[r] += w * x[c];
        }
        y.fill(0.0);
        if explicit {
            for (i, y) in y.iter_mut().enumerate() {
                *y = inverse[i * m..(i + 1) * m]
                    .iter()
                    .zip(&ex)
                    .map(|(a, b)| a * b)
                    .sum();
            }
        } else {
            for (j, &k) in members.iter().enumerate() {
                if ex[j] == 0.0 {
                    continue;
                }
                solve(k, &mut column);
                for (i, &u) in members.iter().enumerate() {
                    y[i] += column[u].magnitude() * ex[j];
                }
            }
        }
        let (mut lo, mut hi) = (f64::INFINITY, 0.0_f64);
        top = 0;
        for i in 0..m {
            let r = y[i] / x[i];
            if r.is_nan() {
                return (f64::NAN, members[i]);
            }
            lo = lo.min(r);
            hi = hi.max(r);
            if y[i] > y[top] {
                top = i;
            }
        }
        if !hi.is_finite() {
            return (hi, members[top]);
        }
        let largest_x = x.iter().fold(0.0_f64, |a, v| a.max(*v));
        ratio = y[top] / largest_x;
        if hi <= LIMIT || hi - lo <= 1e-3 * hi {
            return (hi, members[top]);
        }
        if lo > LIMIT {
            return (lo, members[top]);
        }
        let scale = y[top];
        for (x, y) in x.iter_mut().zip(&y) {
            *x = (y / scale).max(f64::MIN_POSITIVE);
        }
    }
    (ratio, members[top])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linalg::{Complex64, FactorError, Solver, Stamp};

    /// Factorizes `entries` with the dense or the sparse solver and
    /// examines the factors.
    fn factor<T: Scalar + ComplexField>(
        entries: &[(usize, usize, T)],
        n: usize,
        sparse: bool,
    ) -> Result<Factors<T>, FactorError> {
        let pattern = |m: &mut dyn Stamp| {
            for &(r, c, _) in entries {
                m.add(r, c, 1.0);
            }
        };
        Solver::new(sparse, n, pattern).factor_unique(|m: &mut dyn Stamp<T>| {
            for &(r, c, v) in entries {
                m.add(r, c, v);
            }
        })
    }

    fn not_unique<T: Scalar + ComplexField>(
        entries: &[(usize, usize, T)],
        n: usize,
        sparse: bool,
    ) -> NotUnique {
        match factor(entries, n, sparse) {
            Err(FactorError::NotUnique(e)) => e,
            Err(FactorError::Singular(k)) => panic!("singular at {k}"),
            Ok(_) => panic!("passed"),
        }
    }

    #[test]
    fn transposed_solutions_agree_with_the_matrix() {
        // A nonsymmetric matrix that needs pivoting, real and complex.
        let rows = [
            [0.0, 2.0, 1.0, 0.5],
            [1.0, 1.0, -3.0, 0.0],
            [2.0, 0.0, 3.0, 1.0],
            [0.0, 4.0, 0.0, -1.0],
        ];
        let entries: Vec<(usize, usize, f64)> = (0..4)
            .flat_map(|i| (0..4).map(move |j| (i, j)))
            .filter(|&(i, j)| rows[i][j] != 0.0)
            .map(|(i, j)| (i, j, rows[i][j]))
            .collect();
        let b = [1.0, -2.0, 0.5, 3.0];
        for sparse in [false, true] {
            let f = factor(&entries, 4, sparse).unwrap();
            let mut x = [0.0; 4];
            f.solve_transpose(&b, &mut x);
            for j in 0..4 {
                let s: f64 = (0..4).map(|i| rows[i][j] * x[i]).sum();
                assert!((s - b[j]).abs() < 1e-14, "{sparse} {x:?}");
            }
        }
        let j = Complex64::new(0.0, 1.0);
        let complex: Vec<(usize, usize, Complex64)> = entries
            .iter()
            .map(|&(r, c, v)| (r, c, v + j * (r as f64 - c as f64)))
            .collect();
        let bc: Vec<Complex64> = b.iter().map(|&v| v * (1.0 + j)).collect();
        for sparse in [false, true] {
            let f = factor(&complex, 4, sparse).unwrap();
            let mut x = vec![Complex64::new(0.0, 0.0); 4];
            f.solve_transpose(&bc, &mut x);
            let mut sum = [Complex64::new(0.0, 0.0); 4];
            for &(r, c, v) in &complex {
                sum[c] += v * x[r];
            }
            for (s, b) in sum.iter().zip(&bc) {
                assert!((s - b).norm() < 1e-14, "{sparse} {x:?}");
            }
        }
    }

    #[test]
    fn stamped_pivots_of_the_two_solvers_agree() {
        // A permuted diagonal: every pivot is the only entry of its row, the
        // sum of what two elements wrote. Columns 2, 0 and 1 (rows 0, 1 and
        // 2) keep 0.5, 0.1 and 0.8 of the larger one.
        let entries = [
            (0, 2, 4.0),
            (0, 2, -2.0),
            (1, 0, 3e-8),
            (1, 0, -2.7e-8),
            (2, 1, 5.0),
            (2, 1, -1.0),
        ];
        let largest = [4.0, 3e-8, 5.0];
        let expected = [0.1, 0.8, 0.5];
        for sparse in [false, true] {
            let f = factor(&entries, 3, sparse).unwrap();
            for k in 0..3 {
                let (c, v) = f.stamped_pivot(&largest, k);
                assert!((v - expected[c]).abs() < 1e-9, "{sparse} {c} {v}");
            }
        }
    }

    #[test]
    fn a_conductance_cancelled_by_a_dependent_source_is_not_unique() {
        // 10 ohm and 5 ohm to gnd and a vccs of -0.3 S: the sum is
        // 5.6e-17 S, a rounding error.
        let entries = [(0, 0, 0.1), (0, 0, 0.2), (0, 0, -0.3)];
        for sparse in [false, true] {
            let e = not_unique(&entries, 1, sparse);
            assert_eq!(e.unknown, 0);
            assert!(e.condition > 1e16, "{e:?}");
            assert!(e.cancelled && e.positions == [(0, 0)], "{e:?}");
        }
        // The same beside a circuit that is unique: only the set of node 0
        // is reported.
        let mut entries = entries.to_vec();
        entries.extend([(1, 1, 2.0), (1, 2, -1.0), (2, 1, -1.0), (2, 2, 3.0)]);
        for sparse in [false, true] {
            let e = not_unique(&entries, 3, sparse);
            assert_eq!(e.unknown, 0, "{e:?}");
        }
    }

    #[test]
    fn a_common_mode_fixed_by_rounding_is_not_unique() {
        // Two nodes joined by 1 S, each with a conductance to gnd that a
        // dependent source cancels: the difference of the voltages is fixed,
        // their sum is not.
        let (g1, g2) = (0.7, 1.3);
        let entries = [
            (0, 0, 1.0),
            (1, 1, 1.0),
            (0, 1, -1.0),
            (1, 0, -1.0),
            (0, 0, g1),
            (0, 0, 0.1),
            (0, 0, -(g1 + 0.1)),
            (1, 1, g2),
            (1, 1, 0.2),
            (1, 1, -(g2 + 0.2)),
        ];
        for sparse in [false, true] {
            match factor(&entries, 2, sparse) {
                Err(FactorError::NotUnique(e)) => assert!(e.condition > LIMIT, "{e:?}"),
                Err(FactorError::Singular(_)) => {}
                Ok(_) => panic!("passed ({sparse})"),
            }
        }
    }

    #[test]
    fn a_lossless_resonance_is_not_unique() {
        // j w C + 1 / (j w L) at w = 1 / sqrt(L C), to rounding.
        let (l, c) = (10e-3_f64, 5e-6_f64);
        let w = 1.0 / (l * c).sqrt();
        let entries = [
            (0, 0, Complex64::new(0.0, w * c)),
            (0, 0, Complex64::new(0.0, -1.0 / (w * l))),
        ];
        for sparse in [false, true] {
            match factor(&entries, 1, sparse) {
                Err(FactorError::NotUnique(e)) => assert!(e.cancelled, "{e:?}"),
                Err(FactorError::Singular(_)) => {}
                Ok(_) => panic!("passed ({sparse})"),
            }
        }
    }

    #[test]
    fn a_loop_gain_of_one_is_not_unique_without_cancelled_entries() {
        // A vcvs v0 = 2 v1 and a divider v1 = v0 / 2 (1 ohm and 1 ohm to
        // gnd): unknowns v0, v1 and the current i of the vcvs. No entry
        // cancels; the determinant does.
        let entries = [
            // Node 0: 1 S to node 1, and the current of the vcvs.
            (0, 0, 1.0),
            (0, 1, -1.0),
            (0, 2, 1.0),
            // Node 1: 1 S to node 0 and 1 S to gnd.
            (1, 1, 1.0),
            (1, 0, -1.0),
            (1, 1, 1.0),
            // The vcvs: v0 - 2 v1 = 0.
            (2, 0, 1.0),
            (2, 1, -2.0),
        ];
        for sparse in [false, true] {
            match factor(&entries, 3, sparse) {
                Err(FactorError::NotUnique(e)) => assert!(!e.cancelled, "{e:?}"),
                Err(FactorError::Singular(_)) => {}
                Ok(_) => panic!("passed ({sparse})"),
            }
        }
    }

    #[test]
    fn the_dc_matrix_of_144_before_v0_28_is_not_unique() {
        // The dc solution of `dc_inductors.rs` "#144" (J9, L7, R1, A5, L3, G2,
        // L6 in this order) with the output of A5 left out of the forest of
        // the inductors, as before v0.28.0 (five node voltages, then
        // currents). The current round its loop through the output and L3 is
        // undetermined; the dense LU passed it and gave -10 A in 25 of 40
        // orders, the sparse one found it singular.
        let entries = [
            (2, 2, 0.001),
            (1, 1, 0.001),
            (2, 1, -0.001),
            (1, 2, -0.001),
            (4, 5, 1.0),
            (5, 4, 1.0),
            (1, 5, -1.0),
            (5, 1, -1.0),
            (5, 0, 0.62),
            (5, 3, -0.62),
            (0, 6, 1.0),
            (6, 0, 1.0),
            (4, 6, -1.0),
            (6, 4, -1.0),
            (4, 6, -6.3),
            (2, 6, 6.3),
            (2, 7, -1.0),
            (7, 2, -1.0),
            (0, 8, 1.0),
            (8, 0, 1.0),
            (1, 8, -1.0),
            (8, 1, -1.0),
            (4, 9, 1.0),
            (9, 4, 1.0),
            (3, 9, -1.0),
            (9, 3, -1.0),
        ];
        let e = not_unique(&entries, 10, false);
        assert!(e.condition > LIMIT, "{e:?}");
        match factor(&entries, 10, true) {
            Err(FactorError::NotUnique(e)) => assert!(e.condition > LIMIT, "{e:?}"),
            Err(FactorError::Singular(_)) => {}
            Ok(_) => panic!("passed (sparse)"),
        }
    }

    #[test]
    fn a_weakly_supported_node_is_unique() {
        // 1e6 S between two nodes and 1e-6 S to gnd: the pivot of node 1 is
        // 1e-12 of its row, but the solution is unique (rho about 4e12).
        let (g, small) = (1e6, 1e-6);
        let entries = [(0, 0, g), (1, 1, g), (0, 1, -g), (1, 0, -g), (1, 1, small)];
        for sparse in [false, true] {
            assert!(factor(&entries, 2, sparse).is_ok());
        }
    }

    #[test]
    fn gains_off_by_1e_10_are_unique() {
        // The common mode of `a_common_mode_fixed_by_rounding_is_not_unique`
        // with the dependent sources 1e-10 below the conductances.
        let (g1, g2) = (0.7, 1.3);
        let k = 1.0 - 1e-10;
        let entries = [
            (0, 0, 1.0),
            (1, 1, 1.0),
            (0, 1, -1.0),
            (1, 0, -1.0),
            (0, 0, g1),
            (0, 0, -k * g1),
            (1, 1, g2),
            (1, 1, -k * g2),
        ];
        for sparse in [false, true] {
            assert!(factor(&entries, 2, sparse).is_ok());
        }
    }

    #[test]
    fn skeel_estimate_is_the_norm_of_small_matrices() {
        // || |A^-1| g ||_inf of a 3x3 matrix, against its inverse.
        let rows = [[4.0, -2.0, 1.0], [3.0, 6.0, -4.0], [2.0, 1.0, 8.0]];
        let entries: Vec<(usize, usize, f64)> = (0..3)
            .flat_map(|i| (0..3).map(move |j| (i, j, rows[i][j])))
            .collect();
        let g = [1.0, 2.0, 0.5];
        for sparse in [false, true] {
            let f = factor(&entries, 3, sparse).unwrap();
            let mut exact = 0.0_f64;
            let mut inverse = [[0.0; 3]; 3];
            for j in 0..3 {
                let mut e = [0.0; 3];
                e[j] = 1.0;
                let mut col = [0.0; 3];
                f.solve(&e, &mut col);
                for i in 0..3 {
                    inverse[i][j] = col[i];
                }
            }
            for row in inverse {
                exact = exact.max(row.iter().zip(&g).map(|(a, g)| a.abs() * g).sum());
            }
            let estimate = skeel(&f, &g);
            assert!(
                estimate <= exact * (1.0 + 1e-12) && estimate >= 0.3 * exact,
                "{estimate} {exact}"
            );
        }
    }
}
