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
//!    rounding of the sums. The power iteration brackets rho between bounds
//!    of the computed |A^-1| E until one lies beyond `LIMIT`: an upper bound
//!    at most `LIMIT` is unique, a lower bound above it (or NaN) is not
//!    unique, and where the iterations run out between the two the
//!    examination is inconclusive (`Uniqueness::Inconclusive`): the
//!    solution is kept and W224 reports it.
//!
//! Steps 2 and 3 take only the connected sets of the matrix that hold a pivot
//! below `TRIGGER`: the matrix of a set is factorized as if it were alone.

use faer::traits::ComplexField;

use crate::linalg::{Columns, Factors, Scalar, LANES};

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

/// The limit for a part that t = 0+ solved by sums (`crate::sums`): there
/// the examination of the second solution, which would have stopped the run,
/// no longer stands before the matrices of the steps. A solution has a
/// rounding of about the condition times 1.1e-16, 1e-4 here.
pub(crate) const SUMMED_LIMIT: f64 = 1e12;

/// What an examination asks of a matrix.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Demand {
    /// The largest componentwise condition that passes.
    limit: f64,
    /// The pivots of step 1 that start the examination.
    pub trigger: f64,
    /// A matrix that the bounds cannot decide does not pass.
    certain: bool,
}

/// The solution is unique to working precision.
pub(crate) const UNIQUE: Demand = Demand {
    limit: LIMIT,
    trigger: TRIGGER,
    certain: false,
};

/// The condition is shown to be at most `SUMMED_LIMIT`. Every pivot starts
/// the examination: one in a weak row does not show a weak set (step 1).
pub(crate) const RESOLVED: Demand = Demand {
    limit: SUMMED_LIMIT,
    trigger: f64::INFINITY,
    certain: true,
};

/// An entry whose sum is below this fraction of the magnitudes written into
/// it cancels: the elements that wrote it are named in E208.
const CANCELLED: f64 = 1e-3;

/// Connected sets of up to this many unknowns hold |A^-1| in memory for
/// step 3, and so do those of a dense solver, whatever their size (its
/// matrix is in memory already); in larger sparse ones its columns are
/// solved again at every iteration.
const EXPLICIT: usize = 2000;

/// The iterations of step 3 with |A^-1| in memory, and without: where the
/// bounds have not reached a side of `LIMIT` by then, the examination is
/// inconclusive. The matrices of the tests and studies were settled within
/// four iterations.
const ITERATIONS: usize = 100;
const ITERATIONS_SOLVED: usize = 32;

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

/// Step 3 could not bound the componentwise condition rho away from
/// `LIMIT` within its iterations: the solution is kept, and reported (W224).
#[derive(Debug, Clone)]
pub(crate) struct Inconclusive {
    /// The unknown of the largest entry of the last vector of step 3.
    pub unknown: usize,
    /// Certified bounds of rho: lower <= LIMIT < upper.
    pub lower: f64,
    pub upper: f64,
    /// The unknowns of the connected set, and the iterations made.
    pub unknowns: usize,
    pub iterations: usize,
}

#[cfg(test)]
thread_local! {
    static BUDGET: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Test hook: the iterations of step 3 set by `with_budget` on this thread.
#[cfg(test)]
pub(crate) fn test_budget() -> Option<usize> {
    BUDGET.with(|b| b.get())
}

#[cfg(not(test))]
#[inline(always)]
fn test_budget() -> Option<usize> {
    None
}

/// Test hook: sets the thread to `budget` iterations of step 3 (the threads
/// of a run take it over from `pool`) while `f` runs, so that a matrix that
/// step 3 settles in a few iterations stays inconclusive.
#[cfg(test)]
pub(crate) fn with_budget<R>(budget: usize, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            BUDGET.with(|b| b.set(self.0));
        }
    }
    let _restore = Restore(BUDGET.with(|b| b.replace(Some(budget))));
    f()
}

/// Test hook: gives a thread of a run the budget of the thread that started it.
#[cfg(test)]
pub(crate) fn set_test_budget(budget: Option<usize>) {
    BUDGET.with(|b| b.set(budget));
}

/// What the examination found.
#[derive(Debug, Clone)]
pub(crate) enum Uniqueness {
    /// rho is at most `LIMIT` in every set examined (or step 1 or 2 passed).
    Unique,
    /// rho is above `LIMIT` in a set: rounding errors alone fix the solution.
    NotUnique(NotUnique),
    /// Neither, in a set; no set is not unique.
    Inconclusive(Inconclusive),
}

/// W224: `solution` (named as in E208) could not be shown unique to working
/// precision: its componentwise condition lies between `found.lower` and
/// `found.upper`, `unknown` is the name of `found.unknown`. The solution is
/// kept. `path` is the part of the model it is about.
pub(crate) fn inconclusive_warning(
    solution: &str,
    path: &str,
    unknown: &str,
    found: &Inconclusive,
) -> openkeito_model::Diagnostic {
    openkeito_model::Diagnostic::warning(
        "W224",
        path,
        format!(
            "{solution} could not be shown unique to working precision: the componentwise \
             condition of the {} unknowns around {unknown} lies between {:.1e} and {:.1e} after {} \
             iterations (limit {:.1e}); the solution is kept",
            found.unknowns, found.lower, found.upper, found.iterations, LIMIT
        ),
        "Run again with the other `linear_solver` or with the components in another order: a \
         solution that rounding errors alone fix changes, a unique one agrees to rounding. A \
         small resistance (to gnd, or in the loop of a dependent source) moves the condition \
         away from the limit.",
    )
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
/// 3) for what `demand` asks; `pivots` holds the column of every pivot and
/// its p of step 1. The limit is that of `demand` where these pages say
/// `LIMIT`.
pub(crate) fn examine<T: Scalar + ComplexField>(
    f: &Factors<T>,
    entries: &[(usize, usize, T)],
    pivots: &[(usize, f64)],
    demand: Demand,
) -> Uniqueness {
    let limit = demand.limit;
    let n = pivots.len();
    let merged = merge(entries);
    let mut sets = Sets((0..n).collect());
    for e in merged.iter().filter(|e| e.written > 0.0) {
        sets.join(e.row, e.col);
    }
    let set: Vec<usize> = (0..n).map(|k| sets.find(k)).collect();
    let mut examined = vec![false; n];
    for &(col, p) in pivots {
        if p.is_nan() || p < demand.trigger {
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
    if skeel(f, &g) * SKEEL_MARGIN <= limit {
        return Uniqueness::Unique;
    }
    // Step 3, set by set: not unique where the lower bound is above LIMIT
    // (or NaN), unique where the upper one is at most LIMIT.
    let mut worst: Option<(f64, usize)> = None;
    let mut doubt: Option<Inconclusive> = None;
    for root in (0..n).filter(|&k| set[k] == k && examined[k]) {
        let members: Vec<usize> = (0..n).filter(|&k| set[k] == root).collect();
        let r = spectral_radius(f, &members, &merged, &set, limit, test_budget());
        let rho = r.lower;
        if rho.is_nan() || rho > limit {
            let worse = match worst {
                None => true,
                Some((w, _)) => !w.is_nan() && (rho.is_nan() || rho > w),
            };
            if worse {
                worst = Some((rho, r.unknown));
            }
        } else if r.upper > limit && doubt.as_ref().is_none_or(|d| r.upper > d.upper) {
            doubt = Some(Inconclusive {
                unknown: r.unknown,
                lower: r.lower,
                upper: r.upper,
                unknowns: members.len(),
                iterations: r.iterations,
            });
        }
    }
    if demand.certain && worst.is_none() {
        worst = doubt.as_ref().map(|d| (d.upper, d.unknown));
    }
    let Some((condition, unknown)) = worst else {
        return doubt.map_or(Uniqueness::Unique, Uniqueness::Inconclusive);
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
    Uniqueness::NotUnique(NotUnique {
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

/// Certified bounds of the spectral radius rho of |A^-1| E over a connected
/// set (step 3): lower <= rho <= upper for the computed |A^-1|.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Radius {
    /// NaN where |A^-1| E holds a NaN; infinite where it overflows.
    pub lower: f64,
    pub upper: f64,
    /// The unknown of the largest entry of the last vector.
    pub unknown: usize,
    pub iterations: usize,
}

/// Bounds of the spectral radius rho of |A^-1| E within the connected set
/// `members` (step 3), by power iteration from the vector of ones, and the
/// unknown of the largest entry of the last vector. They are the bounds of
/// the computed |A^-1| E (its columns from the solutions of the factors,
/// rounding included), not interval arithmetic. Let M = |A^-1| E >= 0.
///
/// - Upper: for x > 0 every ratio (M x)_i / x_i is at most max_i (M x)_i /
///   x_i =: beta, so M x <= beta x, hence M^k x <= beta^k x and rho(M) <=
///   beta (Collatz and Wielandt).
/// - Lower: for x >= 0, x != 0, with alpha the least ratio (M x)_i / x_i over
///   the rows where x_i > 0, M x >= alpha x (a row where x_i = 0 holds
///   trivially). Then M^k x >= alpha^k x by induction, because M >= 0 keeps
///   the inequality, so ||M^k x|| >= alpha^k ||x|| for every k, and rho(M) =
///   lim ||M^k||^(1/k) >= alpha.
///
/// Every iteration multiplies three vectors: x, whose ratios give both
/// bounds; x cut to the rows whose ratio was above `LIMIT` in the iteration
/// before, whose lower bound finds the part of a reducible M that holds rho,
/// where the rows of the other parts keep the least ratio of x low; and x
/// squared, whose upper bound is not raised by the small entries of x that
/// the power iteration is still bringing down. The first iteration has no cut
/// and x squared is x. The bounds are the least upper and the greatest lower
/// of the iterations. The iteration ends as soon as the upper bound is at
/// most `LIMIT` or the lower one above it, or after `budget` iterations
/// (`ITERATIONS`, `ITERATIONS_SOLVED`; a test can set it with `with_budget`).
fn spectral_radius<T: Scalar + ComplexField>(
    f: &Factors<T>,
    members: &[usize],
    merged: &[Entry<T>],
    set: &[usize],
    limit: f64,
    budget: Option<usize>,
) -> Radius {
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
    // Dense factors hold an m x m matrix already: |A^-1| costs as much again.
    let explicit = m <= EXPLICIT || matches!(f, Factors::Dense(_));
    // |A^-1| of the set, row by row.
    let mut inverse = Vec::new();
    let budget = budget.unwrap_or(if explicit {
        ITERATIONS
    } else {
        ITERATIONS_SOLVED
    });
    // x, x cut to the rows that were above LIMIT, and x squared.
    let mut v = [vec![1.0_f64; m], vec![0.0_f64; m], vec![1.0_f64; m]];
    let mut ev = [vec![0.0_f64; m], vec![0.0_f64; m], vec![0.0_f64; m]];
    let mut y = [vec![0.0_f64; m], vec![0.0_f64; m], vec![0.0_f64; m]];
    let mut above = false;
    let mut radius = Radius {
        lower: 0.0,
        upper: f64::INFINITY,
        unknown: members[0],
        iterations: 0,
    };
    let mut columns = Columns::new(f);
    while radius.iterations < budget {
        radius.iterations += 1;
        // The cut x only after a row was above LIMIT; x squared is x in the
        // first iteration.
        let used = [true, above, radius.iterations > 1];
        for k in 0..3 {
            ev[k].fill(0.0);
            y[k].fill(0.0);
            if !used[k] {
                continue;
            }
            for &(r, c, w) in &e {
                ev[k][r] += w * v[k][c];
            }
        }
        if explicit {
            if inverse.is_empty() {
                inverse = vec![0.0; m * m];
                columns.each(members, |first, count, rows| {
                    for (u, x) in rows.filter(|(u, _)| set[*u] == root) {
                        let at = local[u] * m + first;
                        for (a, x) in inverse[at..at + count].iter_mut().zip(x) {
                            *a = x.magnitude();
                        }
                    }
                });
            }
            for i in 0..m {
                let row = &inverse[i * m..(i + 1) * m];
                for k in (0..3).filter(|&k| used[k]) {
                    y[k][i] = row.iter().zip(&ev[k]).map(|(a, b)| a * b).sum();
                }
            }
        } else {
            let asked: Vec<usize> = (0..m)
                .filter(|&j| !(ev[0][j] == 0.0 && (!used[2] || ev[2][j] == 0.0)))
                .collect();
            let unknowns: Vec<usize> = asked.iter().map(|&j| members[j]).collect();
            // Each sum goes over the columns in their order.
            columns.each(&unknowns, |first, count, rows| {
                let mut weights = [[0.0; 3]; LANES];
                for (w, &j) in weights.iter_mut().zip(&asked[first..first + count]) {
                    *w = [ev[0][j], ev[1][j], ev[2][j]];
                }
                for (u, x) in rows.filter(|(u, _)| set[*u] == root) {
                    let i = local[u];
                    let mut sums = [y[0][i], y[1][i], y[2][i]];
                    for (x, w) in x.iter().zip(&weights).take(count) {
                        let a = x.magnitude();
                        for (s, w) in sums.iter_mut().zip(w) {
                            *s += a * w;
                        }
                    }
                    [y[0][i], y[1][i], y[2][i]] = sums;
                }
            });
        }
        if !used[2] {
            let (x, squared) = y.split_at_mut(2);
            squared[0].copy_from_slice(&x[0]);
        }
        let (mut lo, mut hi) = (f64::INFINITY, 0.0_f64);
        let (mut lo_cut, mut hi_squared) = (f64::INFINITY, 0.0_f64);
        let (mut top, mut top_cut) = (0, None::<usize>);
        for i in 0..m {
            let r = y[0][i] / v[0][i];
            if r.is_nan() {
                radius.lower = f64::NAN;
                radius.unknown = members[i];
                return radius;
            }
            lo = lo.min(r);
            hi = hi.max(r);
            if v[1][i] > 0.0 {
                lo_cut = lo_cut.min(y[1][i] / v[1][i]);
                if top_cut.is_none_or(|t| y[0][i] > y[0][t]) {
                    top_cut = Some(i);
                }
            }
            let q = y[2][i] / v[2][i];
            hi_squared = if q.is_nan() {
                f64::INFINITY
            } else {
                hi_squared.max(q)
            };
            if y[0][i] > y[0][top] {
                top = i;
            }
        }
        radius.unknown = members[top];
        if !hi.is_finite() {
            // |A^-1| E x overflows: as before, not unique.
            radius.lower = hi;
            return radius;
        }
        radius.upper = radius.upper.min(hi).min(hi_squared);
        radius.lower = radius.lower.max(lo);
        if above && lo_cut.is_finite() && lo_cut > radius.lower {
            radius.lower = lo_cut;
            // The unknown of the part that holds rho, not of the vector
            // that hides it.
            if lo_cut > limit {
                radius.unknown = members[top_cut.unwrap_or(top)];
            }
        }
        if radius.upper <= limit || radius.lower > limit {
            return radius;
        }
        // The next x, its cut and its square.
        let scale = y[0][top];
        above = false;
        for i in 0..m {
            let r = y[0][i] / v[0][i];
            let x = (y[0][i] / scale).max(f64::MIN_POSITIVE);
            v[0][i] = x;
            v[1][i] = if r > limit { x } else { 0.0 };
            above |= r > limit;
            v[2][i] = (x * x).max(f64::MIN_POSITIVE);
        }
    }
    radius
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linalg::{Complex64, FactorError, Solver, Stamp};

    /// Factorizes `entries` with the dense or the sparse solver and
    /// examines the factors; an examination that cannot decide panics.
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
        let mut doubt = None;
        let factors = Solver::new(sparse, n, pattern).factor_unique(
            |m: &mut dyn Stamp<T>| {
                for &(r, c, v) in entries {
                    m.add(r, c, v);
                }
            },
            &mut doubt,
        );
        assert!(doubt.is_none(), "inconclusive: {doubt:?}");
        factors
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

    // #27: matrices on which the power iteration of step 3 is slow. A cell
    // (k, k) of 1, -1 and d has rho (2 + d) / d of |A^-1| E by itself.

    fn cell(k: usize, rho: f64, out: &mut Vec<(usize, usize, f64)>) {
        out.extend([(k, k, 1.0), (k, k, -1.0), (k, k, 2.0 / (rho - 1.0))]);
    }

    /// A well-conditioned chain of `len` unknowns from `first` that reads
    /// nothing outside itself.
    fn chain(first: usize, len: usize, out: &mut Vec<(usize, usize, f64)>) {
        for i in first..first + len {
            out.push((i, i, 4.0));
            if i > first {
                out.push((i, i - 1, -1.0));
            }
            if i + 1 < first + len {
                out.push((i, i + 1, -1.0));
            }
        }
    }

    /// rho1 at unknown 0; rho2 at unknown 1, whose vector has an entry `g`
    /// times larger at unknown 2. Unknown 0 reads 2 through 1e-30, which
    /// only joins the set. With `pad`, 2 also reads a chain of `pad`
    /// unknowns. The power iteration shows rho2 until (rho1 / rho2)^k
    /// outgrows g.
    fn hidden(rho1: f64, rho2: f64, g: f64, pad: usize) -> (Vec<(usize, usize, f64)>, usize) {
        let mut e = Vec::new();
        cell(0, rho1, &mut e);
        cell(1, rho2, &mut e);
        e.extend([(2, 1, g), (2, 2, 1.0), (0, 2, 1e-30)]);
        if pad > 0 {
            chain(3, pad, &mut e);
            e.push((2, 3, 1e-30));
        }
        (e, 3 + pad)
    }

    /// Two equal cells, the first reading the second through 1: |A^-1| E is
    /// a Jordan block of rho, and the largest ratio of the power iteration
    /// comes down like rho (1 + 1 / k).
    fn defective(rho: f64, pad: usize) -> (Vec<(usize, usize, f64)>, usize) {
        let mut e = Vec::new();
        cell(0, rho, &mut e);
        cell(1, rho, &mut e);
        e.push((0, 1, 1.0));
        if pad > 0 {
            chain(2, pad, &mut e);
            e.push((1, 2, 1e-30));
        }
        (e, 2 + pad)
    }

    /// Step 3 over the one connected set of `entries`.
    fn radius(
        entries: &[(usize, usize, f64)],
        n: usize,
        sparse: bool,
        budget: Option<usize>,
    ) -> Radius {
        let pattern = |m: &mut dyn Stamp| {
            for &(r, c, _) in entries {
                m.add(r, c, 1.0);
            }
        };
        let f = Solver::new(sparse, n, pattern)
            .factor(|m: &mut dyn Stamp<f64>| {
                for &(r, c, v) in entries {
                    m.add(r, c, v);
                }
            })
            .unwrap();
        let merged = merge(entries);
        let set = vec![0; n];
        let members: Vec<usize> = (0..n).collect();
        spectral_radius(&f, &members, &merged, &set, LIMIT, budget)
    }

    #[test]
    fn a_radius_hidden_from_the_power_iteration_is_not_unique() {
        // v0.33.1 took the last ratio, rho2, for rho: of these three it
        // passed the first (1.02 LIMIT, within 300 iterations) and stopped the
        // others with E208 at a value near rho1. The three of 2003 unknowns
        // (12 iterations) all passed (`a_hidden_radius_of_a_set_over_...`).
        for (rho1, rho2, g) in [
            (1.02 * LIMIT, 1.02 * LIMIT / 1.05, 1e12),
            (1.5 * LIMIT, 0.5 * LIMIT, 1e9),
            (18.0 * LIMIT, LIMIT, 1e18),
        ] {
            let (entries, n) = hidden(rho1, rho2, g, 0);
            for sparse in [false, true] {
                let e = not_unique(&entries, n, sparse);
                assert!((e.condition / rho1 - 1.0).abs() < 1e-6, "{e:?}");
                assert_eq!(e.unknown, 0, "{e:?}");
            }
            let r = radius(&entries, n, false, None);
            assert!(r.iterations <= 4, "{r:?}");
        }
    }

    #[test]
    fn a_hidden_radius_of_a_set_over_2000_unknowns_is_not_unique() {
        // The solved iteration (|A^-1| not in memory): 12 iterations of
        // v0.33.1 passed all three of these.
        for (rho1, rho2, g) in [
            (1.02 * LIMIT, 1.02 * LIMIT / 1.05, 1e12),
            (1.5 * LIMIT, 0.5 * LIMIT, 1e9),
            (18.0 * LIMIT, LIMIT, 1e18),
        ] {
            let (entries, n) = hidden(rho1, rho2, g, EXPLICIT);
            let e = not_unique(&entries, n, true);
            assert!((e.condition / rho1 - 1.0).abs() < 1e-6, "{e:?}");
        }
    }

    #[test]
    fn a_defective_radius_below_the_limit_is_unique() {
        // v0.33.1 passed the two of 2 unknowns at 0.95 and 0.99 LIMIT, and
        // stopped the others with E208: 0.999 LIMIT of 2 unknowns (its ratio
        // was 1.003 rho after 300 iterations) and the three of 2002 unknowns
        // (1.08 rho after 12).
        for fraction in [0.95, 0.99, 0.999] {
            let (entries, n) = defective(fraction * LIMIT, 0);
            for sparse in [false, true] {
                assert!(factor(&entries, n, sparse).is_ok(), "{fraction} {sparse}");
            }
        }
        for fraction in [0.95, 0.99, 0.999] {
            let (entries, n) = defective(fraction * LIMIT, EXPLICIT);
            assert!(factor(&entries, n, true).is_ok(), "{fraction}");
        }
    }

    /// A matrix as entries and its size.
    type Set = (Vec<(usize, usize, f64)>, usize);

    /// The sets `parts` side by side, in one matrix.
    fn side_by_side(parts: &[Set]) -> Set {
        let (mut entries, mut n) = (Vec::new(), 0);
        for (e, size) in parts {
            entries.extend(e.iter().map(|&(r, c, v)| (r + n, c + n, v)));
            n += size;
        }
        (entries, n)
    }

    /// The examination of `entries` with `budget` iterations: E208, or what
    /// it could not decide (None where it found the solution unique).
    fn verdict(
        entries: &[(usize, usize, f64)],
        n: usize,
        sparse: bool,
        budget: usize,
    ) -> Result<Option<Box<Inconclusive>>, NotUnique> {
        let pattern = |m: &mut dyn Stamp| {
            for &(r, c, _) in entries {
                m.add(r, c, 1.0);
            }
        };
        let mut doubt = None;
        let found = with_budget(budget, || {
            Solver::new(sparse, n, pattern).factor_unique(
                |m: &mut dyn Stamp<f64>| {
                    for &(r, c, v) in entries {
                        m.add(r, c, v);
                    }
                },
                &mut doubt,
            )
        });
        match found {
            Err(FactorError::NotUnique(e)) => Err(e),
            Err(FactorError::Singular(k)) => panic!("singular at {k}"),
            Ok(_) => Ok(doubt),
        }
    }

    #[test]
    fn a_set_that_is_not_unique_decides_over_one_that_is_inconclusive() {
        // A cell of 2 LIMIT (settled in the first iteration) beside a Jordan
        // block of 0.99 LIMIT (not): E208, whichever comes first.
        let mut cell_of = Vec::new();
        cell(0, 2.0 * LIMIT, &mut cell_of);
        let block = defective(0.99 * LIMIT, 0);
        for order in [
            [(cell_of.clone(), 1), block.clone()],
            [block.clone(), (cell_of, 1)],
        ] {
            let (entries, n) = side_by_side(&order);
            for sparse in [false, true] {
                let e = verdict(&entries, n, sparse, 1).expect_err("not unique");
                assert!((e.condition / (2.0 * LIMIT) - 1.0).abs() < 1e-6, "{e:?}");
                // With the iterations of the run it is the same.
                let e = verdict(&entries, n, sparse, ITERATIONS).expect_err("not unique");
                assert!((e.condition / (2.0 * LIMIT) - 1.0).abs() < 1e-6, "{e:?}");
            }
        }
    }

    #[test]
    fn of_two_inconclusive_sets_the_one_with_the_greater_upper_bound_is_reported() {
        let (small, n_small) = defective(0.9 * LIMIT, 0);
        let (large, n_large) = defective(0.99 * LIMIT, 0);
        let upper = |e: &[(usize, usize, f64)], n| radius(e, n, false, Some(1)).upper;
        let (u_small, u_large) = (upper(&small, n_small), upper(&large, n_large));
        assert!(u_large > u_small, "{u_small:e} {u_large:e}");
        for (order, first_of_large) in [
            (
                [(small.clone(), n_small), (large.clone(), n_large)],
                n_small,
            ),
            ([(large.clone(), n_large), (small.clone(), n_small)], 0),
        ] {
            let (entries, n) = side_by_side(&order);
            for sparse in [false, true] {
                let d = verdict(&entries, n, sparse, 1)
                    .expect("not E208")
                    .expect("inconclusive");
                assert!((d.upper / u_large - 1.0).abs() < 1e-9, "{d:?} {u_large:e}");
                assert!(
                    (first_of_large..first_of_large + n_large).contains(&d.unknown),
                    "{d:?}"
                );
                assert_eq!(d.unknowns, n_large);
            }
        }
    }

    #[test]
    fn a_reducible_set_is_bounded_from_below_within_two_iterations() {
        // A cancelled unknown that reads a well-conditioned chain (a
        // dependent source fed by the network): the least ratio of x stays
        // at the chain's, the cut x gives rho.
        let mut entries = Vec::new();
        cell(0, 2.0 * LIMIT, &mut entries);
        chain(1, 10, &mut entries);
        entries.push((0, 1, 0.5));
        let r = radius(&entries, 11, false, None);
        assert!(r.lower > LIMIT && r.iterations <= 2, "{r:?}");
        for sparse in [false, true] {
            let e = not_unique(&entries, 11, sparse);
            assert_eq!(e.unknown, 0, "{e:?}");
        }
    }

    #[test]
    fn the_bounds_hold_and_a_short_budget_is_inconclusive() {
        let rho1 = 1.5 * LIMIT;
        let (entries, n) = hidden(rho1, 0.5 * LIMIT, 1e9, 0);
        for budget in 1..=6 {
            let r = radius(&entries, n, false, Some(budget));
            assert!(r.lower <= rho1 * (1.0 + 1e-12), "{budget} {r:?}");
            assert!(r.upper >= rho1 * (1.0 - 1e-12), "{budget} {r:?}");
        }
        let r = radius(&entries, n, false, Some(1));
        assert!(r.lower <= LIMIT && r.upper > LIMIT, "{r:?}");
        let (entries, n) = defective(0.99 * LIMIT, 0);
        let r = radius(&entries, n, false, Some(1));
        assert!(r.lower <= LIMIT && r.upper > LIMIT, "{r:?}");
    }

    /// What `demand` says of `entries` with `budget` iterations of step 3.
    fn asked(
        entries: &[(usize, usize, f64)],
        n: usize,
        sparse: bool,
        budget: usize,
        demand: Demand,
    ) -> (Result<(), NotUnique>, Option<Box<Inconclusive>>) {
        let assemble = |m: &mut dyn Stamp| {
            for &(r, c, v) in entries {
                m.add(r, c, v);
            }
        };
        let mut doubt = None;
        let solver = Solver::new(sparse, n, assemble);
        let made = with_budget(budget, || {
            solver.factor_unique_reusing(assemble, None, None, demand, &mut doubt)
        });
        match made {
            Err(FactorError::NotUnique(e)) => (Err(e), doubt),
            Err(FactorError::Singular(k)) => panic!("singular at {k}"),
            Ok(_) => (Ok(()), doubt),
        }
    }

    #[test]
    fn a_resolved_matrix_is_examined_without_a_low_pivot() {
        // A = L L^T with 1 on the diagonal of L and -1 below: all are small
        // integers, every pivot is 1 and the largest entry of a row at most
        // n, so no pivot is below TRIGGER. The entries of L^-1 are powers of
        // two; the radius of |A^-1| |A| is from integers without rounding.
        for (n, rho) in [(20, 366_503_875_926.0), (23, 23_456_248_059_222.0)] {
            let mut entries = Vec::new();
            for i in 0..n {
                for j in 0..n {
                    let v = if i == j { i + 1 } else { i.min(j) } as f64;
                    entries.push((i, j, if i == j { v } else { v - 1.0 }));
                }
            }
            for sparse in [false, true] {
                assert!(factor(&entries, n, sparse).is_ok(), "{n} {sparse}");
                let (made, _) = asked(&entries, n, sparse, ITERATIONS, RESOLVED);
                match made {
                    Ok(()) => assert!(rho < SUMMED_LIMIT, "{n} {sparse} passed"),
                    Err(e) => {
                        assert!(rho > SUMMED_LIMIT, "{n} {sparse} {e:?}");
                        // The iteration ends at a lower bound above the limit.
                        assert!(e.condition > SUMMED_LIMIT, "{e:?}");
                        assert!(e.condition < rho * (1.0 + 1e-3), "{e:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_resolved_matrix_has_to_be_decided() {
        // One iteration leaves a radius of 0.99 of the limit undecided: that
        // is enough for `UNIQUE` (W224), not for `RESOLVED`. With the
        // iterations of a run it is decided, and passes.
        let (entries, n) = defective(0.99 * SUMMED_LIMIT, 0);
        let lenient = Demand {
            certain: false,
            ..RESOLVED
        };
        for sparse in [false, true] {
            let (made, doubt) = asked(&entries, n, sparse, 1, lenient);
            let doubt = doubt.expect("inconclusive");
            assert!(made.is_ok() && doubt.lower <= SUMMED_LIMIT, "{doubt:?}");
            assert!(doubt.upper > SUMMED_LIMIT, "{doubt:?}");
            let (made, _) = asked(&entries, n, sparse, 1, RESOLVED);
            let e = made.expect_err("undecided");
            assert_eq!(e.condition, doubt.upper);
            let (made, doubt) = asked(&entries, n, sparse, ITERATIONS, RESOLVED);
            assert!(made.is_ok() && doubt.is_none(), "{doubt:?}");
        }
    }
}
