//! Dense LU factorization with implicit scaled partial pivoting, for real
//! matrices (time steps) and complex ones (phasor solutions and frequency
//! scans).
//!
//! `Solver` puts it and the sparse LU (sparse.rs) behind the same two calls
//! (`factor`, `solve`).

use std::ops::{Add, Div, Mul, Neg, Sub};

pub use num_complex::Complex64;

/// The numbers a matrix can hold: f64 or Complex64.
pub trait Scalar:
    Copy
    + PartialEq
    + std::fmt::Debug
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    const ZERO: Self;
    const ONE: Self;
    /// |x|.
    fn magnitude(self) -> f64;
    /// x times a real number.
    fn scale(self, s: f64) -> Self;
    fn is_finite(self) -> bool;
    /// A zero matrix of `n` unknowns to assemble for a factorization, and
    /// its vector given back when the factorization is done (kept by the
    /// thread for the next one where the type allows it).
    fn dense_assembly(n: usize) -> DenseMatrix<Self> {
        DenseMatrix::zeros(n)
    }
    fn give_back_assembly(_m: DenseMatrix<Self>) {}
}

impl Scalar for f64 {
    const ZERO: f64 = 0.0;
    const ONE: f64 = 1.0;
    fn magnitude(self) -> f64 {
        self.abs()
    }
    fn scale(self, s: f64) -> f64 {
        self * s
    }
    fn is_finite(self) -> bool {
        f64::is_finite(self)
    }
    fn dense_assembly(n: usize) -> DenseMatrix<f64> {
        let mut a = ASSEMBLY.with(|c| std::mem::take(&mut *c.borrow_mut()));
        a.clear();
        a.resize(n * n, 0.0);
        DenseMatrix { n, a }
    }
    fn give_back_assembly(m: DenseMatrix<f64>) {
        ASSEMBLY.with(|c| *c.borrow_mut() = m.a);
    }
}

impl Scalar for Complex64 {
    const ZERO: Complex64 = Complex64::new(0.0, 0.0);
    const ONE: Complex64 = Complex64::new(1.0, 0.0);
    fn magnitude(self) -> f64 {
        self.norm()
    }
    fn scale(self, s: f64) -> Complex64 {
        self * s
    }
    fn is_finite(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }
}

/// Receives the entries of a system matrix. Elements write into it without
/// knowing how the matrix is stored.
pub trait Stamp<T = f64> {
    /// Adds `value` to the entry at `row`, `col`.
    fn add(&mut self, row: usize, col: usize, value: T);
}

/// What a known current is added to: a slice, or a [`Keeping`].
pub trait AddTo<T> {
    /// Adds `value` to entry `k`.
    fn add_to(&mut self, k: usize, value: T);
    /// Takes `value` from entry `k`.
    fn take_from(&mut self, k: usize, value: T);
}

impl<T: Scalar> AddTo<T> for [T] {
    #[inline(always)]
    fn add_to(&mut self, k: usize, value: T) {
        self[k] = self[k] + value;
    }
    #[inline(always)]
    fn take_from(&mut self, k: usize, value: T) {
        self[k] = self[k] - value;
    }
}

/// The right-hand side of a stage while the elements add to it, with the
/// rounding of every addition kept beside the sums, for `Factors::refine_kept`:
/// a capacitance within a set of nodes that little else holds writes alpha C v
/// with either sign into two of them, and refinement does not see what the
/// rounding of the sums before it made of them. The sums are those of plain
/// additions, to the last bit.
pub struct Keeping<'a> {
    sums: &'a mut [f64],
    roundings: &'a mut [f64],
}

impl<'a> Keeping<'a> {
    /// Adds to `sums`, and what each addition rounds away to `roundings`.
    pub(crate) fn new(sums: &'a mut [f64], roundings: &'a mut [f64]) -> Self {
        assert_eq!(sums.len(), roundings.len());
        Keeping { sums, roundings }
    }
}

impl AddTo<f64> for Keeping<'_> {
    #[inline(never)]
    fn add_to(&mut self, k: usize, value: f64) {
        let mut sum = Compensated {
            s: self.sums[k],
            e: self.roundings[k],
        };
        sum.add(value);
        (self.sums[k], self.roundings[k]) = (sum.s, sum.e);
    }
    #[inline]
    fn take_from(&mut self, k: usize, value: f64) {
        self.add_to(k, -value);
    }
}

impl<T: Scalar> Stamp<T> for DenseMatrix<T> {
    fn add(&mut self, row: usize, col: usize, value: T) {
        DenseMatrix::add(self, row, col, value);
    }
}

/// Passes real entries on to a complex matrix.
pub struct RealPart<'a>(pub &'a mut dyn Stamp<Complex64>);

impl Stamp for RealPart<'_> {
    fn add(&mut self, row: usize, col: usize, value: f64) {
        self.0.add(row, col, Complex64::new(value, 0.0));
    }
}

/// Square matrix, row-major.
#[derive(Debug, Clone)]
pub struct DenseMatrix<T = f64> {
    n: usize,
    a: Vec<T>,
}

impl<T: Scalar> DenseMatrix<T> {
    pub fn zeros(n: usize) -> Self {
        DenseMatrix {
            n,
            a: vec![T::ZERO; n * n],
        }
    }

    pub fn n(&self) -> usize {
        self.n
    }

    pub fn add(&mut self, row: usize, col: usize, value: T) {
        let k = row * self.n + col;
        self.a[k] = self.a[k] + value;
    }

    pub fn get(&self, row: usize, col: usize) -> T {
        self.a[row * self.n + col]
    }
}

/// LU factors of a matrix, P*A = L*U.
#[derive(Debug, Clone)]
pub struct Lu<T = f64> {
    n: usize,
    lu: Vec<T>,
    perm: Vec<usize>,
    /// Smallest pivot relative to the largest entry of its row.
    min_scaled_pivot: f64,
    /// The entries of the matrix as the elements wrote them, kept for the
    /// refinement of the solutions (`Factors::refine_kept`).
    kept: Option<Kept<T>>,
    /// The equations of the floating sets that the matrix holds in place of
    /// node equations (`crate::charge`).
    charges: Vec<crate::charge::Charge>,
}

/// What the factors of a part with a floating island keep for the
/// refinement of its solutions (`Factors::refine_kept`): the entries of the
/// matrix as the elements wrote them, and the contraction of a step of
/// refinement (the second correction over the first, NaN until a solution
/// measured it), stored as the bits of an f64 so that the factors stay
/// `Sync`.
#[derive(Debug)]
pub(crate) struct Kept<T> {
    pub entries: Vec<(usize, usize, T)>,
    steps: Steps,
    contraction: std::sync::atomic::AtomicU64,
}

/// How many steps of refinement a solution takes (`Factors::refine_kept`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Steps {
    /// One or two, by the contraction that the first solution measured: a
    /// part with a floating island.
    Measured,
    /// Until what is left is the rounding of the solution: a part that
    /// t = 0+ solved by sums (`PartLu::summed`), where one solution may hold
    /// a voltage many times that of the others.
    Settled,
    /// As `Settled`, in a common search over the segments that has not ended
    /// after `segments::WIDE_AFTER` solutions. Its bounds still take in the
    /// estimate of the rounding (`Factors::rounding_of`).
    Searched,
}

impl<T: Clone> Clone for Kept<T> {
    fn clone(&self) -> Self {
        Kept {
            entries: self.entries.clone(),
            steps: self.steps,
            contraction: std::sync::atomic::AtomicU64::new(
                self.contraction.load(std::sync::atomic::Ordering::Relaxed),
            ),
        }
    }
}

impl<T> Kept<T> {
    fn new(entries: Vec<(usize, usize, T)>, steps: Steps) -> Self {
        Kept {
            entries,
            steps,
            contraction: std::sync::atomic::AtomicU64::new(f64::NAN.to_bits()),
        }
    }

    fn contraction(&self) -> f64 {
        f64::from_bits(self.contraction.load(std::sync::atomic::Ordering::Relaxed))
    }

    fn set_contraction(&self, c: f64) {
        self.contraction
            .store(c.to_bits(), std::sync::atomic::Ordering::Relaxed);
    }
}

/// A pivot smaller than this, relative to the largest entry of its row in the
/// original matrix, means the matrix is singular to working precision. The
/// dense and the sparse LU share it.
pub(crate) const SINGULAR_THRESHOLD: f64 = 1e-13;

impl<T: Scalar> Lu<T> {
    /// Factorizes `m`. On a singular matrix returns the index of the unknown
    /// (column) that cannot be determined.
    pub fn factor(m: &DenseMatrix<T>) -> Result<Lu<T>, usize> {
        Self::factor_reusing(m, None)
    }

    /// `factor` in the vectors of `reuse` (factors no longer needed), with
    /// the work vectors of the thread: the same arithmetic, without
    /// allocating once the vectors are large enough (issue #19).
    pub fn factor_reusing(m: &DenseMatrix<T>, reuse: Option<Lu<T>>) -> Result<Lu<T>, usize> {
        let n = m.n;
        let (mut a, mut perm) = match reuse {
            Some(lu) => (lu.lu, lu.perm),
            None => (Vec::new(), Vec::new()),
        };
        a.clear();
        a.extend_from_slice(&m.a);
        perm.clear();
        perm.extend(0..n);
        let mut work = Work(LU_WORK.with(|c| std::mem::take(&mut *c.borrow_mut())));
        let (scale, col_max) = (&mut work.0 .0, &mut work.0 .1);
        scale.clear();
        scale.resize(n, 0.0);
        let mut min_scaled_pivot = f64::INFINITY;
        for i in 0..n {
            let max = a[i * n..(i + 1) * n]
                .iter()
                .fold(0.0_f64, |acc, v| acc.max(v.magnitude()));
            if max == 0.0 || !max.is_finite() {
                return Err(i);
            }
            scale[i] = 1.0 / max;
        }
        col_max.clear();
        col_max.resize(n, 0.0);
        for i in 0..n {
            let s = scale[i];
            for j in 0..n {
                col_max[j] = col_max[j].max(s * a[i * n + j].magnitude());
            }
        }
        for c in col_max.iter_mut() {
            *c = c.min(1.0);
        }
        for k in 0..n {
            let mut best = 0.0;
            let mut p = k;
            for i in k..n {
                let v = scale[i] * a[i * n + k].magnitude();
                if v > best {
                    best = v;
                    p = i;
                }
            }
            if col_max[k] == 0.0 || best < SINGULAR_THRESHOLD * col_max[k] || best.is_nan() {
                return Err(k);
            }
            let scaled_pivot = if best >= SINGULAR_THRESHOLD {
                best
            } else {
                best / col_max[k]
            };
            min_scaled_pivot = min_scaled_pivot.min(scaled_pivot);
            if p != k {
                for j in 0..n {
                    a.swap(k * n + j, p * n + j);
                }
                scale.swap(k, p);
                perm.swap(k, p);
            }
            let pivot = a[k * n + k];
            for i in k + 1..n {
                let f = a[i * n + k] / pivot;
                a[i * n + k] = f;
                if f != T::ZERO {
                    for j in k + 1..n {
                        a[i * n + j] = a[i * n + j] - f * a[k * n + j];
                    }
                }
            }
        }
        Ok(Lu {
            n,
            lu: a,
            perm,
            min_scaled_pivot,
            kept: None,
            charges: Vec::new(),
        })
    }

    /// Rough condition number: the reciprocal of the smallest scaled pivot.
    /// Rounding errors in a solution are about this many times the machine
    /// epsilon, relative to its largest entries.
    pub fn condition_estimate(&self) -> f64 {
        if self.n == 0 {
            1.0
        } else {
            1.0 / self.min_scaled_pivot
        }
    }

    /// Solves A*x = b. `b` is the right-hand side, `x` receives the solution.
    #[inline]
    pub fn solve(&self, b: &[T], x: &mut [T]) {
        let n = self.n;
        for i in 0..n {
            let mut s = b[self.perm[i]];
            for j in 0..i {
                s = s - self.lu[i * n + j] * x[j];
            }
            x[i] = s;
        }
        for i in (0..n).rev() {
            let mut s = x[i];
            for j in i + 1..n {
                s = s - self.lu[i * n + j] * x[j];
            }
            x[i] = s / self.lu[i * n + i];
        }
    }

    /// Solves A^T*x = b (the transpose, not conjugated). With P A = L U,
    /// A^T = U^T L^T P: U^T w = b forward, L^T v = w backward, x = P^T v.
    pub fn solve_transpose(&self, b: &[T], x: &mut [T]) {
        let n = self.n;
        let mut v = b[..n].to_vec();
        for i in 0..n {
            let mut s = v[i];
            for j in 0..i {
                s = s - self.lu[j * n + i] * v[j];
            }
            v[i] = s / self.lu[i * n + i];
        }
        for i in (0..n).rev() {
            let mut s = v[i];
            for j in i + 1..n {
                s = s - self.lu[j * n + i] * v[j];
            }
            v[i] = s;
        }
        for (i, v) in v.into_iter().enumerate() {
            x[self.perm[i]] = v;
        }
    }

    /// True when a pivot is below `trigger` times the largest entry that an
    /// element wrote into its row (`largest`), or is NaN.
    fn low_pivot(&self, largest: &[f64], trigger: f64) -> bool {
        (0..self.n).any(|k| {
            let u = self.lu[k * self.n + k].magnitude();
            u.is_nan() || u < trigger * largest[self.perm[k]]
        })
    }

    /// The column of pivot `k` and the pivot relative to the largest entry
    /// that an element wrote into its row (`largest`, of the rows of the
    /// matrix as assembled).
    fn stamped_pivot(&self, largest: &[f64], k: usize) -> (usize, f64) {
        (
            k,
            self.lu[k * self.n + k].magnitude() / largest[self.perm[k]],
        )
    }
}

/// Writes into a dense matrix and keeps the largest magnitude written into
/// each row. The matrix is the same as without it, to the last bit.
struct Largest<'a, T> {
    m: &'a mut DenseMatrix<T>,
    largest: &'a mut [f64],
}

impl<T: Scalar> Stamp<T> for Largest<'_, T> {
    #[inline]
    fn add(&mut self, row: usize, col: usize, value: T) {
        self.m.add(row, col, value);
        let a = value.magnitude();
        if a > self.largest[row] {
            self.largest[row] = a;
        }
    }
}

/// LU factors from either solver.
pub enum Factors<T: Scalar + faer::traits::ComplexField> {
    Dense(Lu<T>),
    /// Boxed: the sparse factors are much larger than the dense handle.
    Sparse(Box<crate::sparse::SparseLu<T>>),
}

impl<T: Scalar + faer::traits::ComplexField> Factors<T> {
    /// Keeps `entries`, those of the matrix as the elements wrote them, for
    /// the refinement of the solutions (`Factors::refine_kept`).
    pub(crate) fn keep(&mut self, entries: Vec<(usize, usize, T)>, steps: Steps) {
        match self {
            Factors::Dense(lu) => lu.kept = Some(Kept::new(entries, steps)),
            Factors::Sparse(lu) => lu.kept = Some(Kept::new(entries, steps)),
        }
    }

    /// Records the sums that the matrix holds (`crate::charge`).
    pub(crate) fn set_charges(&mut self, charges: Vec<crate::charge::Charge>) {
        match self {
            Factors::Dense(lu) => lu.charges = charges,
            Factors::Sparse(lu) => lu.charges = charges,
        }
    }

    #[inline]
    pub(crate) fn charges(&self) -> &[crate::charge::Charge] {
        match self {
            Factors::Dense(lu) => &lu.charges,
            Factors::Sparse(lu) => &lu.charges,
        }
    }

    /// What `keep` kept.
    #[inline]
    pub(crate) fn kept(&self) -> Option<&Kept<T>> {
        match self {
            Factors::Dense(lu) => lu.kept.as_ref(),
            Factors::Sparse(lu) => lu.kept.as_ref(),
        }
    }

    /// The entries that `keep` kept.
    pub(crate) fn kept_entries(&self) -> Option<&[(usize, usize, T)]> {
        self.kept().map(|k| &k.entries[..])
    }

    #[inline]
    pub fn solve(&self, b: &[T], x: &mut [T]) {
        match self {
            Factors::Dense(lu) => lu.solve(b, x),
            Factors::Sparse(lu) => lu.solve(b, x),
        }
    }

    pub fn condition_estimate(&self) -> f64 {
        match self {
            Factors::Dense(lu) => lu.condition_estimate(),
            Factors::Sparse(lu) => lu.condition_estimate(),
        }
    }

    /// Solves A^T*x = b (the transpose, not conjugated).
    pub fn solve_transpose(&self, b: &[T], x: &mut [T]) {
        match self {
            Factors::Dense(lu) => lu.solve_transpose(b, x),
            Factors::Sparse(lu) => lu.solve_transpose(b, x),
        }
    }

    /// True when a pivot is below `trigger` times the largest entry that an
    /// element wrote into its row (`largest`), or is NaN: `stamped_pivot`
    /// without the divisions.
    pub(crate) fn low_pivot(&self, largest: &[f64], trigger: f64) -> bool {
        match self {
            Factors::Dense(lu) => lu.low_pivot(largest, trigger),
            Factors::Sparse(lu) => lu.low_pivot(largest, trigger),
        }
    }

    /// The column of pivot `k` and the pivot relative to the largest entry
    /// that an element wrote into its row (`largest`).
    pub(crate) fn stamped_pivot(&self, largest: &[f64], k: usize) -> (usize, f64) {
        match self {
            Factors::Dense(lu) => lu.stamped_pivot(largest, k),
            Factors::Sparse(lu) => lu.stamped_pivot(largest, k),
        }
    }
}

/// Columns of the inverse that `Columns::each` gives together.
pub(crate) const LANES: usize = 8;

/// Solves for columns of the inverse, to the last bit those of `Factors::solve`
/// for a unit vector.
pub(crate) struct Columns<'a, T: Scalar + faer::traits::ComplexField> {
    factors: &'a Factors<T>,
    x: Vec<[T; LANES]>,
    /// The unknown behind every row of `x`.
    unknown: Vec<usize>,
}

impl<'a, T: Scalar + faer::traits::ComplexField> Columns<'a, T> {
    pub fn new(factors: &'a Factors<T>) -> Self {
        let unknown = match factors {
            Factors::Dense(lu) => (0..lu.n).collect(),
            Factors::Sparse(lu) => lu.unknowns().to_vec(),
        };
        Columns {
            factors,
            x: vec![[T::ZERO; LANES]; unknown.len()],
            unknown,
        }
    }

    /// Calls `take` for every `LANES` of `units`, in their order, with the place of
    /// the first, their number, and for every unknown its number and its values in
    /// their columns (the lanes beyond the number hold nothing).
    pub fn each(
        &mut self,
        units: &[usize],
        mut take: impl FnMut(usize, usize, &mut dyn Iterator<Item = (usize, &[T; LANES])>),
    ) {
        let n = self.x.len();
        let (mut unit, mut column) = match self.factors {
            Factors::Dense(_) => (vec![T::ZERO; n], vec![T::ZERO; n]),
            Factors::Sparse(_) => (Vec::new(), Vec::new()),
        };
        for (b, batch) in units.chunks(LANES).enumerate() {
            match self.factors {
                Factors::Dense(lu) => {
                    for (w, &k) in batch.iter().enumerate() {
                        unit[k] = T::ONE;
                        lu.solve(&unit, &mut column);
                        unit[k] = T::ZERO;
                        for (x, v) in self.x.iter_mut().zip(&column) {
                            x[w] = *v;
                        }
                    }
                }
                Factors::Sparse(lu) => lu.solve_units(batch, &mut self.x),
            }
            let mut rows = self.unknown.iter().copied().zip(&self.x);
            take(b * LANES, batch.len(), &mut rows);
        }
    }
}

/// The linear solver of a circuit: dense, or sparse with the column order
/// of its pattern.
pub enum Solver {
    Dense(usize),
    Sparse(crate::sparse::SparseSymbolic),
}

impl Solver {
    /// A solver for `n` unknowns. For the sparse one, `structure` writes
    /// every entry that any state of the circuit can have.
    pub fn new(sparse: bool, n: usize, structure: impl FnOnce(&mut dyn Stamp)) -> Solver {
        if !sparse {
            return Solver::Dense(n);
        }
        let mut t = crate::sparse::Triplets {
            entries: Vec::new(),
        };
        structure(&mut t);
        let pattern: Vec<(usize, usize)> = t.entries.iter().map(|&(r, c, _)| (r, c)).collect();
        Solver::Sparse(crate::sparse::SparseSymbolic::new(n, &pattern))
    }

    pub fn name(&self) -> &'static str {
        match self {
            Solver::Dense(_) => "dense",
            Solver::Sparse(_) => "sparse",
        }
    }

    /// Factorizes the matrix that `assemble` writes. On a singular matrix,
    /// returns the index of the unknown that cannot be determined.
    pub fn factor<T: Scalar + faer::traits::ComplexField>(
        &self,
        assemble: impl FnOnce(&mut dyn Stamp<T>),
    ) -> Result<Factors<T>, usize> {
        match self {
            Solver::Dense(n) => {
                let mut m = DenseMatrix::<T>::zeros(*n);
                assemble(&mut m);
                Lu::factor(&m).map(Factors::Dense)
            }
            Solver::Sparse(symbolic) => {
                let mut t = crate::sparse::Triplets {
                    entries: Vec::with_capacity(8 * symbolic.n()),
                };
                assemble(&mut t);
                crate::sparse::SparseLu::factor(symbolic, &t.entries)
                    .map(|lu| Factors::Sparse(Box::new(lu)))
            }
        }
    }

    /// `factor`, and the factors only where the solution they give is unique
    /// to working precision (`unique::examine`, E208). `assemble` writes the
    /// matrix as `factor` takes it; it is called a second time only where
    /// the pivots ask for the examination and the solver is dense. The
    /// factors are those of `factor`, to the last bit. Where the examination
    /// cannot decide (`unique::Uniqueness::Inconclusive`), the factors are
    /// given and `doubt` holds what it found (W224); otherwise `doubt` is
    /// left as it was.
    pub(crate) fn factor_unique<T: Scalar + faer::traits::ComplexField>(
        &self,
        assemble: impl Fn(&mut dyn Stamp<T>),
        doubt: &mut Option<Box<crate::unique::Inconclusive>>,
    ) -> Result<Factors<T>, FactorError> {
        self.factor_unique_reusing(assemble, None, None, crate::unique::UNIQUE, doubt)
    }

    /// `factor_unique` in the vectors of `reuse`, factors no longer needed
    /// (of the kind of this solver; others are dropped), for what `demand` asks.
    pub(crate) fn factor_unique_reusing<T: Scalar + faer::traits::ComplexField>(
        &self,
        assemble: impl Fn(&mut dyn Stamp<T>),
        reuse: Option<Factors<T>>,
        keep: Option<Steps>,
        demand: crate::unique::Demand,
        doubt: &mut Option<Box<crate::unique::Inconclusive>>,
    ) -> Result<Factors<T>, FactorError> {
        // The largest magnitude written into every row, in a buffer of the
        // thread that the factorizations share.
        let mut largest = Buffer(LARGEST.with(|c| std::mem::take(&mut *c.borrow_mut())));
        let (mut factors, entries) = match self {
            Solver::Dense(n) => {
                largest.0.clear();
                largest.0.resize(*n, 0.0);
                let reuse = match reuse {
                    Some(Factors::Dense(lu)) => Some(lu),
                    _ => None,
                };
                let mut m = T::dense_assembly(*n);
                let mut s = Largest {
                    m: &mut m,
                    largest: &mut largest.0,
                };
                assemble(&mut s);
                let lu = Lu::factor_reusing(&m, reuse);
                T::give_back_assembly(m);
                let lu = lu.map_err(FactorError::Singular)?;
                (Factors::Dense(lu), None)
            }
            Solver::Sparse(symbolic) => {
                let mut t = crate::sparse::Triplets {
                    entries: Vec::with_capacity(8 * symbolic.n()),
                };
                assemble(&mut t);
                let reuse = match reuse {
                    Some(Factors::Sparse(lu)) => Some(*lu),
                    _ => None,
                };
                let lu = crate::sparse::SparseLu::factor_reusing(symbolic, &t.entries, reuse)
                    .map_err(FactorError::Singular)?;
                largest.0.clear();
                largest.0.resize(symbolic.n(), 0.0);
                for &(row, _, v) in &t.entries {
                    let a = v.magnitude();
                    if a > largest.0[row] {
                        largest.0[row] = a;
                    }
                }
                (Factors::Sparse(Box::new(lu)), Some(t.entries))
            }
        };
        let largest = &largest.0;
        let n = largest.len();
        let low = factors.low_pivot(largest, demand.trigger);
        if !low && keep.is_none() {
            return Ok(factors);
        }
        let entries = entries.unwrap_or_else(|| {
            let mut t = crate::sparse::Triplets {
                entries: Vec::with_capacity(8 * n),
            };
            assemble(&mut t);
            t.entries
        });
        if low {
            let pivots: Vec<(usize, f64)> =
                (0..n).map(|k| factors.stamped_pivot(largest, k)).collect();
            match crate::unique::examine(&factors, &entries, &pivots, demand) {
                crate::unique::Uniqueness::Unique => {}
                crate::unique::Uniqueness::Inconclusive(d) => *doubt = Some(Box::new(d)),
                crate::unique::Uniqueness::NotUnique(e) => return Err(FactorError::NotUnique(e)),
            }
        }
        if let Some(steps) = keep {
            factors.keep(entries, steps);
        }
        Ok(factors)
    }
}

thread_local! {
    /// The work vectors of `Lu::factor_reusing` (the scales of the rows and
    /// the largest scaled entries of the columns).
    static LU_WORK: std::cell::RefCell<(Vec<f64>, Vec<f64>)> =
        const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
    /// The dense matrix that `Solver::factor_unique_reusing` assembles.
    static ASSEMBLY: std::cell::RefCell<Vec<f64>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Gives the work vectors back to `LU_WORK` on every way out.
struct Work((Vec<f64>, Vec<f64>));

impl Drop for Work {
    fn drop(&mut self) {
        let v = std::mem::take(&mut self.0);
        LU_WORK.with(|c| *c.borrow_mut() = v);
    }
}

thread_local! {
    /// The buffer of `Solver::factor_unique` for the largest magnitude
    /// written into every row: no allocation per factorization.
    static LARGEST: std::cell::RefCell<Vec<f64>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Gives the buffer back to `LARGEST` on every way out.
struct Buffer(Vec<f64>);

impl Drop for Buffer {
    fn drop(&mut self) {
        let v = std::mem::take(&mut self.0);
        LARGEST.with(|c| *c.borrow_mut() = v);
    }
}

/// Why `Solver::factor_unique` gave no factors.
#[derive(Debug, Clone)]
pub(crate) enum FactorError {
    /// The matrix is singular: the unknown (column) that cannot be
    /// determined.
    Singular(usize),
    /// The matrix can be factorized, but rounding errors alone fix its
    /// solution.
    NotUnique(crate::unique::NotUnique),
}

/// How the refinement of a solution ended.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Refinement {
    /// Solutions with the factors.
    pub solves: u64,
    /// `None` when the corrections shrank to the rounding of the solution.
    /// Otherwise they stopped shrinking before: the unknown with the largest
    /// correction relative to its scale, and that ratio (NaN when it is not a
    /// number).
    pub stopped: Option<(usize, f64)>,
}

/// A sum that keeps the rounding of its additions: the value is s + e.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Compensated {
    s: f64,
    e: f64,
}

impl Compensated {
    /// Adds `v` (the error of the addition: Knuth's two-sum).
    pub(crate) fn add(&mut self, v: f64) {
        let s = self.s + v;
        let z = s - self.s;
        self.e += (self.s - (s - z)) + (v - z);
        self.s = s;
    }

    /// The sum, rounded once.
    pub(crate) fn value(&self) -> f64 {
        self.s + self.e
    }
}

/// The connected sets of a circuit, for the scales of its unknowns.
pub(crate) struct Scales {
    /// The set of every unknown (and of its equation), from 0.
    pub set: Vec<usize>,
    /// True for a node voltage, whose equation is a sum of currents; false
    /// for the current of a branch, whose equation is a sum of voltages.
    pub is_voltage: Vec<bool>,
}

impl Scales {
    /// The largest voltage and current of every set among the unknowns `x`:
    /// the entry 2 set + 1 for voltages, 2 set for currents.
    pub fn largest(&self, x: &[f64]) -> Vec<f64> {
        let mut largest = vec![0.0_f64; 2 * self.set.len()];
        for (k, v) in x.iter().enumerate() {
            let of = self.of(k);
            largest[of] = largest[of].max(v.abs());
        }
        largest
    }

    /// The entry of unknown `k` in `largest`.
    pub fn of(&self, k: usize) -> usize {
        2 * self.set[k] + usize::from(self.is_voltage[k])
    }

    /// `largest` with what the equations sum: the currents also count the
    /// terms of the node equations and the current that the largest voltage
    /// gives through the largest resistance, and the voltages the one that
    /// the largest current gives across the smallest resistance. Where every
    /// voltage (or current) of a set is 0, these are what its rounding is
    /// relative to. A set without a source, which is all 0, gets the rounding
    /// of the other sets through the pivots of a dependent source that reads
    /// it: no entry is below 1e-14 of the largest.
    pub fn terms(&self, entries: &[(usize, usize, f64)], b: &[f64], x: &[f64]) -> Vec<f64> {
        self.terms_with(&self.range(entries), entries, b, x)
    }

    /// The smallest and the largest conductance at a node of every set.
    fn range(&self, entries: &[(usize, usize, f64)]) -> Vec<(f64, f64)> {
        let mut range = vec![(f64::INFINITY, 0.0_f64); self.set.len()];
        for &(row, col, a) in entries {
            if row == col && a != 0.0 && self.is_voltage[row] {
                let r = &mut range[self.set[row]];
                *r = (r.0.min(a.abs()), r.1.max(a.abs()));
            }
        }
        range
    }

    /// `terms` with the `range` of the entries.
    fn terms_with(
        &self,
        range: &[(f64, f64)],
        entries: &[(usize, usize, f64)],
        b: &[f64],
        x: &[f64],
    ) -> Vec<f64> {
        let mut largest = self.largest(x);
        for &(row, col, a) in entries {
            if self.is_voltage[row] {
                let s = self.set[row];
                largest[2 * s] = largest[2 * s].max((a * x[col]).abs());
            }
        }
        for (row, b) in b.iter().enumerate() {
            let of = 2 * self.set[row] + usize::from(!self.is_voltage[row]);
            largest[of] = largest[of].max(b.abs());
        }
        for (s, &(least, most)) in range.iter().enumerate() {
            if most > 0.0 {
                largest[2 * s] = largest[2 * s].max(largest[2 * s + 1] * least);
                largest[2 * s + 1] = largest[2 * s + 1].max(largest[2 * s] / most);
            }
        }
        let rounding = 1e-14 * largest.iter().fold(0.0_f64, |m, v| m.max(*v));
        for v in &mut largest {
            *v = v.max(rounding);
        }
        largest
    }

    /// The largest |d| relative to its entry in `largest`, with its unknown.
    fn worst(&self, d: &[f64], largest: &[f64]) -> (usize, f64) {
        let mut worst = (0, 0.0);
        for (k, d) in d.iter().enumerate() {
            if *d != 0.0 {
                let c = d.abs() / largest[self.of(k)];
                if c.is_nan() {
                    return (k, c);
                }
                if c > worst.1 {
                    worst = (k, c);
                }
            }
        }
        worst
    }
}

/// r = b - A x into `r`, of twice the precision: every product and sum keeps
/// its rounding (`Compensated`, and the product by a fused multiply-add).
/// `entries` are those of A as the elements wrote them; `b` is a sum with the
/// `roundings` of its additions, or without (empty); `sums` is work space.
fn residual(
    entries: &[(usize, usize, f64)],
    b: &[f64],
    roundings: &[f64],
    x: &[f64],
    sums: &mut Vec<Compensated>,
    r: &mut Vec<f64>,
) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("fma") {
        // SAFETY: the processor has the instructions that the function is made of.
        return unsafe { residual_by_fma(entries, b, roundings, x, sums, r) };
    }
    residual_of(entries, b, roundings, x, sums, r);
}

/// `residual_of` with the fused multiply-add of the processor in line. A build for
/// every x86-64 calls a function for each one, which gives the same bits: the
/// result of the operation is rounded once wherever it is made.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "fma")]
unsafe fn residual_by_fma(
    entries: &[(usize, usize, f64)],
    b: &[f64],
    roundings: &[f64],
    x: &[f64],
    sums: &mut Vec<Compensated>,
    r: &mut Vec<f64>,
) {
    residual_of(entries, b, roundings, x, sums, r);
}

#[inline(always)]
fn residual_of(
    entries: &[(usize, usize, f64)],
    b: &[f64],
    roundings: &[f64],
    x: &[f64],
    sums: &mut Vec<Compensated>,
    r: &mut Vec<f64>,
) {
    sums.clear();
    sums.extend(b.iter().map(|&s| Compensated { s, e: 0.0 }));
    for (sum, &e) in sums.iter_mut().zip(roundings) {
        sum.e = e;
    }
    for &(row, col, a) in entries {
        let (x, sum) = (x[col], &mut sums[row]);
        let p = -a * x;
        sum.add(p);
        // The rounding of the product.
        sum.e += (-a).mul_add(x, -p);
    }
    r.clear();
    r.extend(sums.iter().map(|r| r.s + r.e));
}

/// The solution of A x = b beyond the rounding of `x`: the part `lo` that `x`, as it is,
/// leaves out, with the last correction of it for every unknown, which bounds what
/// `lo` misses. `None` where the corrections do not shrink. Counts its solutions in `solves`.
pub(crate) fn beyond(
    lu: &Factors<f64>,
    entries: &[(usize, usize, f64)],
    b: &[f64],
    roundings: &[f64],
    x: &[f64],
    solves: &mut u64,
) -> Option<(Vec<f64>, Vec<f64>)> {
    let n = x.len();
    let (mut lo, mut d, mut r) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    let largest = |d: &[f64]| d.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
    let mut sums: Vec<Compensated> = Vec::new();
    let mut before = f64::INFINITY;
    for step in 0..12 {
        sums.clear();
        sums.extend(b.iter().zip(roundings).map(|(&s, &e)| Compensated { s, e }));
        for &(row, col, a) in entries {
            let sum = &mut sums[row];
            for x in [x[col], lo[col]] {
                let p = -a * x;
                sum.add(p);
                sum.e += (-a).mul_add(x, -p);
            }
        }
        for (r, s) in r.iter_mut().zip(&sums) {
            *r = s.value();
        }
        lu.solve(&r, &mut d);
        *solves += 1;
        for (lo, d) in lo.iter_mut().zip(&d) {
            *lo += d;
        }
        let size = largest(&d);
        if !size.is_finite() || step > 1 && size > 0.5 * before {
            // The corrections are the rounding of `lo`, or they do not shrink.
            let ended = size <= 1e-9 * largest(&lo).max(f64::EPSILON * largest(x));
            return ended.then_some((lo, d));
        }
        if size <= 1e-14 * largest(&lo) {
            return Some((lo, d));
        }
        before = size;
    }
    None
}

/// The residual b - A x of twice the precision, and for every row the sum of
/// the magnitudes |A| |x| + |b|.
pub(crate) fn residual_and_terms(
    entries: &[(usize, usize, f64)],
    b: &[f64],
    x: &[f64],
) -> (Vec<f64>, Vec<f64>) {
    let (mut sums, mut r) = (Vec::new(), Vec::new());
    residual(entries, b, &[], x, &mut sums, &mut r);
    let mut terms: Vec<f64> = b.iter().map(|b| b.abs()).collect();
    for &(row, col, a) in entries {
        terms[row] += (a * x[col]).abs();
    }
    (r, terms)
}

/// Above this contraction of a step of refinement, every solution of the
/// factors takes two steps (`Factors::refine_kept`): measured 2.7e-3 and
/// 4.7e-3 in a secondary of 2e-15 F at 10 us beside 1e5 S, which one step left
/// at 1.8 V and 3.6 V of 200 V; 3e-7 to 6e-7 in the transformer and the delta
/// of `tests/floating_secondary.rs`, which one step leaves at their floor.
const TWO_STEPS_ABOVE: f64 = 1e-6;

thread_local! {
    /// The work vectors of `Factors::refine_kept`: the sums of the residual,
    /// the residual and the correction.
    static REFINE: std::cell::RefCell<(Vec<Compensated>, Vec<f64>, Vec<f64>)> =
        const { std::cell::RefCell::new((Vec::new(), Vec::new(), Vec::new())) };
}

impl Factors<f64> {
    /// Iterative refinement of the solution `x` of A x = b, with a residual
    /// of twice the precision from the entries the factors keep (`keep`),
    /// where they keep them: the factors of a part of the circuit that holds
    /// a floating island (`openkeito_model::floating_islands`, #309). The
    /// rounding of the factors and of the sums of the entries would
    /// otherwise move the common potential of the island at every step; the
    /// refinement reduces that error by orders of magnitude but does not
    /// remove it (`docs/numerical-method.md`, Floating parts). Nothing where
    /// the factors keep no entries. `roundings` are those of `b`
    /// (`Keeping`), or empty.
    ///
    /// A step multiplies the error by about the componentwise condition of
    /// the factors times the machine epsilon: the contraction, a property of
    /// the factors that does not depend on b. Factors with low pivots are
    /// examined, and those whose solution that condition leaves to rounding
    /// alone are refused (E208, `crate::unique`); the others have no low
    /// pivot. So with the factors that are kept a step shrinks the error.
    /// The first solution with new factors takes two steps and measures the
    /// contraction, the second correction over the first; every later one
    /// takes one step, or two where the contraction is above
    /// `TWO_STEPS_ABOVE` (one step would leave more than 1e-6 of the error of
    /// the factors, which adds up over the steps of a run). Checking each
    /// solution instead would cost a second residual, as much as a step.
    #[inline]
    pub(crate) fn refine_kept(&self, b: &[f64], roundings: &[f64], x: &mut [f64]) {
        let Some(kept) = self.kept() else {
            return;
        };
        if kept.steps != Steps::Measured {
            return self.refine_settled(&kept.entries, b, roundings, x);
        }
        let contraction = kept.contraction();
        if contraction.is_nan() {
            let first = self.refine_step(&kept.entries, b, roundings, x);
            let second = self.refine_step(&kept.entries, b, roundings, x);
            if first > 0.0 {
                kept.set_contraction(second / first);
            }
        } else {
            self.refine_step(&kept.entries, b, roundings, x);
            if contraction > TWO_STEPS_ABOVE {
                self.refine_step(&kept.entries, b, roundings, x);
            }
        }
    }

    /// True for factors whose solutions are refined (`refine_kept`).
    #[inline]
    pub(crate) fn keeps(&self) -> bool {
        self.kept().is_some()
    }

    /// True for factors whose solutions are refined until they settle, from a
    /// right-hand side that keeps its rounding.
    #[inline]
    pub(crate) fn settles(&self) -> bool {
        self.kept().is_some_and(|k| k.steps != Steps::Measured)
    }

    /// Steps of refinement until what the next one would correct, by the
    /// ratio of the last two corrections, is the rounding of the largest
    /// entry of `x`, or until they no longer shrink by half. Every solution
    /// is judged by its own corrections: the error of the factors is their
    /// condition times the rounding of this `x`, which after an action can
    /// hold L i / h of an interrupted current.
    ///
    /// Always two steps: the first correction over `x` is no measure of the
    /// contraction where the largest entry of `x` is a current. The first
    /// correction is the contraction q times the largest voltage V, and with
    /// q V / I in place of q a current I of 1e8 A ended the refinement at
    /// corrections below sqrt(eps) I = 1.5 V.
    fn refine_settled(
        &self,
        entries: &[(usize, usize, f64)],
        b: &[f64],
        roundings: &[f64],
        x: &mut [f64],
    ) {
        let largest = |x: &[f64]| x.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
        let mut before = self.refine_step(entries, b, roundings, x);
        loop {
            let d = self.refine_step(entries, b, roundings, x);
            // Also ends where a number is not finite.
            if !(d <= 0.5 * before && d * (d / before) > f64::EPSILON * largest(x)) {
                return;
            }
            before = d;
        }
    }

    /// About how far the rounding of the terms of A x = b moves the voltage
    /// c^T x of a solution, refined or not: every term of an equation is
    /// rounded by up to ε of its magnitude, and c^T A^-1 carries the sum to
    /// the voltage. A is taken as symmetric (one solution with the factors in
    /// use, A y = c), which a dependent source makes wrong: an estimate, not a
    /// bound. 0 where the factors keep no entries (`keep`), and where they
    /// are those of a part solved by sums (`Steps::Settled`): what is left
    /// there is the rounding of the solution itself, and the estimate, which
    /// grows with the condition of a set of nodes that little holds, would let
    /// any segment pass.
    #[cold]
    pub(crate) fn rounding_of(&self, c: &[f64], b: &[f64], x: &[f64]) -> f64 {
        let Some(kept) = self.kept().filter(|k| k.steps != Steps::Settled) else {
            return 0.0;
        };
        let mut terms: Vec<f64> = b.iter().map(|b| b.abs()).collect();
        for &(row, col, a) in &kept.entries {
            terms[row] += (a * x[col]).abs();
        }
        let mut y = vec![0.0; x.len()];
        self.solve(c, &mut y);
        let moved = y.iter().zip(&terms).map(|(y, t)| (y * t).abs());
        f64::EPSILON * moved.sum::<f64>()
    }

    /// One step of refinement; the largest magnitude of its correction.
    #[inline(never)]
    fn refine_step(
        &self,
        entries: &[(usize, usize, f64)],
        b: &[f64],
        roundings: &[f64],
        x: &mut [f64],
    ) -> f64 {
        REFINE.with(|w| {
            let (sums, r, d) = &mut *w.borrow_mut();
            residual(entries, b, roundings, x, sums, r);
            d.clear();
            d.resize(x.len(), 0.0);
            self.solve(r, d);
            let mut largest = 0.0_f64;
            for (x, d) in x.iter_mut().zip(d.iter()) {
                *x += d;
                largest = largest.max(d.abs());
            }
            largest
        })
    }
}

/// `refine_settled` for a phasor solution: its residual is that of the real
/// and imaginary parts, 2 n real equations.
pub(crate) fn refine_phasor(
    factors: &Factors<Complex64>,
    entries: &[(usize, usize, Complex64)],
    b: &[Complex64],
    x: &mut [Complex64],
) {
    let n = x.len();
    let parts = |v: &[Complex64]| -> Vec<f64> {
        (v.iter().map(|z| z.re).chain(v.iter().map(|z| z.im))).collect()
    };
    let real: Vec<(usize, usize, f64)> = (entries.iter())
        .flat_map(|&(r, c, z)| {
            [
                (r, c, z.re),
                (n + r, n + c, z.re),
                (r, n + c, -z.im),
                (n + r, c, z.im),
            ]
        })
        .filter(|e| e.2 != 0.0)
        .collect();
    let (b, mut sums, mut r) = (parts(b), Vec::new(), Vec::new());
    let mut d = vec![Complex64::ZERO; n];
    let mut before = f64::INFINITY;
    loop {
        residual(&real, &b, &[], &parts(x), &mut sums, &mut r);
        let rest: Vec<Complex64> = (0..n).map(|k| Complex64::new(r[k], r[n + k])).collect();
        factors.solve(&rest, &mut d);
        let largest = d.iter().fold(0.0_f64, |m, v| m.max(v.norm()));
        // Also ends where a number is not finite.
        if !(largest > 0.0 && largest <= 0.5 * before) {
            return;
        }
        for (x, &d) in x.iter_mut().zip(&d) {
            *x += d;
        }
        before = largest;
    }
}

/// Improves the solution `x` of A x = b from the factors of A by iterative
/// refinement with a residual of twice the precision: r = b - A x, A d = r,
/// x + d (Moler, "Iterative refinement in floating point", J. ACM 14(2),
/// 1967; Demmel et al., "Error bounds from extra-precise iterative
/// refinement", ACM Trans. Math. Softw. 32(2), 2006). `entries` are those of
/// A as the elements wrote them, not summed: a small conductance beside a
/// large one is not rounded away.
///
/// The corrections shrink by the rounding error of the factors times the
/// condition number of the matrix. They go on until they no longer shrink by
/// half (or are 0). They have then either reached the rounding of the terms
/// of the equations (`Scales::terms`), or they are the error that is left,
/// relative to the largest voltage or current of the set
/// (`Scales::largest`).
pub(crate) fn refine(
    lu: &Factors<f64>,
    entries: &[(usize, usize, f64)],
    b: &[f64],
    x: &mut [f64],
    scales: &Scales,
) -> Refinement {
    let mut d = vec![0.0; x.len()];
    let mut before = f64::INFINITY;
    let mut solves = 0;
    let (mut sums, mut r) = (Vec::new(), Vec::new());
    let range = scales.range(entries);
    loop {
        residual(entries, b, &[], x, &mut sums, &mut r);
        lu.solve(&r, &mut d);
        solves += 1;
        for (x, d) in x.iter_mut().zip(&d) {
            *x += d;
        }
        let (_, correction) = scales.worst(&d, &scales.terms_with(&range, entries, b, x));
        if correction > 0.0 && correction <= 0.5 * before && correction.is_finite() {
            before = correction;
            continue;
        }
        // Also an error when it is infinite or NaN.
        let settled = correction <= f64::EPSILON;
        let stopped = (!settled).then(|| scales.worst(&d, &scales.largest(x)));
        return Refinement { solves, stopped };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_residual_by_the_fused_operation_of_the_processor_has_the_same_bits() {
        let number = |k: usize| (k as f64 * 0.7391).sin() * 10f64.powi(k as i32 % 17 - 8);
        let entries: Vec<_> = (0..400)
            .map(|k| (k % 7, (k * 5) % 9 % 7, number(k)))
            .collect();
        let x: Vec<f64> = (0..7).map(|k| number(k + 500)).collect();
        let b: Vec<f64> = (0..7).map(|k| number(k + 600)).collect();
        let (mut sums, mut one, mut other) = (Vec::new(), Vec::new(), Vec::new());
        residual(&entries, &b, &[1e-20; 7], &x, &mut sums, &mut one);
        residual_of(&entries, &b, &[1e-20; 7], &x, &mut sums, &mut other);
        let bits = |r: &[f64]| r.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&one), bits(&other));
    }

    /// 1/3 in two parts: the double next to it is short by 1 / (3 * 2^54).
    #[test]
    fn a_solution_goes_on_beyond_its_rounding() {
        let factors = |a: f64| {
            let mut m = DenseMatrix::zeros(1);
            m.add(0, 0, a);
            Factors::Dense(Lu::factor(&m).unwrap())
        };
        let (entries, mut solves) = ([(0, 0, 1.0), (0, 0, 2.0)], 0);
        let mut of = |lu: &Factors<f64>, lost: f64| {
            beyond(lu, &entries, &[1.0], &[lost], &[1.0 / 3.0], &mut solves).map(|(lo, _)| lo[0])
        };
        let short = 1.0 / (3.0 * 2f64.powi(54));
        let lo = of(&factors(3.0), 0.0).unwrap();
        assert!((lo / short - 1.0).abs() < 1e-12, "{lo:e}");
        // What the right-hand side leaves out by rounding belongs to it.
        let lo = of(&factors(3.0), 3e-20).unwrap();
        assert!((lo / (short + 1e-20) - 1.0).abs() < 1e-12, "{lo:e}");
        // Factors a little off cost steps and no digits, those of another matrix find nothing.
        let lo = of(&factors(3.1), 0.0).unwrap();
        assert!((lo / short - 1.0).abs() < 1e-12, "{lo:e}");
        assert!(of(&factors(1.0), 0.0).is_none());
        assert!(solves > 4);
    }

    #[test]
    fn solves_a_system_that_needs_pivoting() {
        let mut m = DenseMatrix::zeros(3);
        let rows = [[0.0, 2.0, 1.0], [1.0, 1.0, 1.0], [2.0, 1.0, 3.0]];
        for (i, r) in rows.iter().enumerate() {
            for (j, v) in r.iter().enumerate() {
                m.add(i, j, *v);
            }
        }
        let lu = Lu::factor(&m).unwrap();
        let expected = [1.0, -2.0, 3.0];
        let b: Vec<f64> = rows
            .iter()
            .map(|r| r.iter().zip(expected).map(|(a, x)| a * x).sum())
            .collect();
        let mut x = [0.0; 3];
        lu.solve(&b, &mut x);
        for (a, e) in x.iter().zip(expected) {
            assert!((a - e).abs() < 1e-12, "{x:?}");
        }
    }

    #[test]
    fn reports_the_undetermined_unknown() {
        let mut m = DenseMatrix::zeros(2);
        m.add(0, 0, 1.0);
        m.add(1, 0, 2.0);
        assert_eq!(Lu::factor(&m).unwrap_err(), 1);
    }

    #[test]
    fn badly_scaled_rows_are_not_called_singular() {
        let mut m = DenseMatrix::zeros(2);
        m.add(0, 0, 1e9);
        m.add(0, 1, -1e9);
        m.add(1, 0, -1e-9);
        m.add(1, 1, 3e-9);
        let lu = Lu::factor(&m).unwrap();
        let mut x = [0.0; 2];
        lu.solve(&[0.0, 2e-9], &mut x);
        assert!((x[0] - 1.0).abs() < 1e-9 && (x[1] - 1.0).abs() < 1e-9);
    }

    /// `n` node voltages in one set, followed by currents.
    fn one_set(size: usize, n: usize) -> Scales {
        Scales {
            set: vec![0; size],
            is_voltage: (0..size).map(|k| k < n).collect(),
        }
    }

    #[test]
    fn the_scales_take_the_smallest_and_the_largest_conductance_of_each_set() {
        // Set 0: nodes of 4 S and 0.5 S and the current 2 of a branch at node
        // 0, whose own 9 ohm is no conductance. Set 1: a node of 100 S. Set 2:
        // a node without a conductance.
        let entries = [
            (0, 0, 4.0),
            (1, 1, 0.5),
            (0, 2, 1.0),
            (2, 0, 1.0),
            (2, 2, -9.0),
            (3, 3, 100.0),
            (4, 4, 0.0),
        ];
        let scales = Scales {
            set: vec![0, 0, 0, 1, 2],
            is_voltage: vec![true, true, false, true, true],
        };
        let none = (f64::INFINITY, 0.0);
        assert_eq!(
            scales.range(&entries),
            [(0.5, 4.0), (100.0, 100.0), none, none, none]
        );
        // The entries of set 0: the current, then the voltage.
        let terms = |x: [f64; 5]| scales.terms(&entries, &[0.0; 5], &x)[..2].to_vec();
        // 3 A across the smallest resistance, 1/4 ohm.
        assert_eq!(terms([0.0, 0.0, 3.0, 0.0, 0.0]), [3.0, 0.75]);
        // 2 V at node 1, and through the largest resistance, 2 ohm.
        assert_eq!(terms([0.0, 2.0, 0.0, 0.0, 0.0]), [1.0, 2.0]);
    }

    fn refined(entries: &[(usize, usize, f64)], b: &[f64], n: usize) -> (Vec<f64>, Refinement) {
        let solver = Solver::new(false, b.len(), |_| {});
        let lu = solver
            .factor(|m| entries.iter().for_each(|&(r, c, v)| m.add(r, c, v)))
            .unwrap();
        let mut x = vec![0.0; b.len()];
        lu.solve(b, &mut x);
        let r = refine(&lu, entries, b, &mut x, &one_set(b.len(), n));
        (x, r)
    }

    #[test]
    fn factors_that_keep_their_entries_refine_each_solution_once() {
        // The two nodes of 1e6 S, each with 1.1e-6 S to gnd and 1 A into
        // node 0 (as above): a floating pair whose common potential only the
        // small conductances hold. Rounded, the diagonal loses 1e-4 of them.
        let (g, small) = (1e6, 1.1e-6);
        let entries = [
            (0, 0, g),
            (1, 1, g),
            (0, 1, -g),
            (1, 0, -g),
            (0, 0, small),
            (1, 1, small),
        ];
        let b = [1.0, 0.0];
        let exact = 0.5 / small;
        for sparse in [false, true] {
            let solver = Solver::new(sparse, 2, |m| {
                entries.iter().for_each(|&(r, c, _)| m.add(r, c, 1.0))
            });
            let assemble = |m: &mut dyn Stamp| entries.iter().for_each(|&(r, c, v)| m.add(r, c, v));
            let mut doubt = None;
            let plain = solver
                .factor_unique_reusing(assemble, None, None, crate::unique::UNIQUE, &mut doubt)
                .unwrap();
            let kept = solver
                .factor_unique_reusing(
                    assemble,
                    None,
                    Some(Steps::Measured),
                    crate::unique::UNIQUE,
                    &mut doubt,
                )
                .unwrap();
            assert!(plain.kept().is_none());
            assert_eq!(kept.kept().map(|k| k.entries.len()), Some(entries.len()));
            let (mut x, mut y) = ([0.0; 2], [0.0; 2]);
            plain.solve(&b, &mut x);
            // Without kept entries nothing changes.
            let before = x;
            plain.refine_kept(&b, &[], &mut x);
            assert_eq!(before.map(f64::to_bits), x.map(f64::to_bits));
            kept.solve(&b, &mut y);
            kept.refine_kept(&b, &[], &mut y);
            let error = |v: [f64; 2]| v.iter().fold(0.0_f64, |m, v| m.max((v - exact).abs()));
            println!(
                "sparse {sparse}: error {:e} unrefined, {:e} refined",
                error(x),
                error(y)
            );
            // One step takes the error from 7.6e-6 to 5.9e-11 of the value
            // (dense) and from 9.3e-5 to 8.6e-9 (sparse, rows scaled).
            assert!(error(x) > 1e-6 * exact, "{x:?}");
            assert!(
                error(y) < 1e-8 * exact && error(y) < 1e-4 * error(x),
                "{y:?}"
            );
        }
    }

    #[test]
    fn the_rounding_of_a_voltage_is_that_of_the_equations_carried_to_it() {
        // The floating pair above: its common potential V = 0.5 A / small.
        // Each node has two terms of g V, and A^-1 carries a rounding there
        // to V by 0.5 / small, to the difference of the nodes by 0.5 / g.
        let (g, small) = (1e6, 1.1e-6);
        let entries = [
            (0, 0, g),
            (1, 1, g),
            (0, 1, -g),
            (1, 0, -g),
            (0, 0, small),
            (1, 1, small),
        ];
        let b = [1.0, 0.0];
        let v = 0.5 / small;
        for sparse in [false, true] {
            let solver = Solver::new(sparse, 2, |m| {
                entries.iter().for_each(|&(r, c, _)| m.add(r, c, 1.0))
            });
            let mut lu = solver
                .factor(|m| entries.iter().for_each(|&(r, c, a)| m.add(r, c, a)))
                .unwrap();
            assert_eq!(lu.rounding_of(&[1.0, 0.0], &b, &[v, v]), 0.0);
            lu.keep(entries.to_vec(), Steps::Measured);
            let terms = f64::EPSILON * 4.0 * g * v;
            for (c, carried) in [([1.0, 0.0], 0.5 / small), ([1.0, -1.0], 0.5 / g)] {
                let found = lu.rounding_of(&c, &b, &[v, v]);
                let expected = terms * carried;
                assert!((found / expected - 1.0).abs() < 1e-3, "{found} {expected}");
            }
            // What settles is off by its own rounding only.
            lu.keep(entries.to_vec(), Steps::Settled);
            assert_eq!(lu.rounding_of(&[1.0, 0.0], &b, &[v, v]), 0.0);
        }
    }

    #[test]
    fn factors_that_settle_refine_every_solution_to_its_rounding() {
        // 1e4 S between two nodes that 1e-8 S alone holds: a condition of
        // 2e12, and a contraction of about 1e-4. The second solution is 1e9
        // times the first.
        let (g, small) = (1e4 / 3.0, 1e-8 / 3.0);
        let entries = [(0, 0, g), (1, 1, g), (0, 1, -g), (1, 0, -g), (0, 0, small)];
        for sparse in [false, true] {
            let assemble = |m: &mut dyn Stamp| entries.iter().for_each(|&(r, c, v)| m.add(r, c, v));
            let solver = Solver::new(sparse, 2, assemble);
            let mut f = solver.factor(assemble).unwrap();
            f.keep(entries.to_vec(), Steps::Settled);
            for i in [1e-9, 1.0] {
                let mut x = [0.0; 2];
                f.solve(&[i, 0.0], &mut x);
                f.refine_kept(&[i, 0.0], &[], &mut x);
                for v in x {
                    assert!(
                        (v * small / i - 1.0).abs() < 1e-15,
                        "sparse {sparse}: {x:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_large_current_beside_a_set_does_not_end_its_refinement() {
        // The nodes of the test above at 0.3 V, and a source of 1 V across
        // 1e9 S: its current is the largest entry of x.
        let (g, small) = (1e4 / 3.0, 1e-8 / 3.0);
        let set = [(0, 0, g), (1, 1, g), (0, 1, -g), (1, 0, -g), (0, 0, small)];
        let entries = [&set[..], &[(2, 2, 1e9), (2, 3, 1.0), (3, 2, 1.0)]].concat();
        let assemble = |m: &mut dyn Stamp| entries.iter().for_each(|&(r, c, v)| m.add(r, c, v));
        for sparse in [false, true] {
            let solver = Solver::new(sparse, 4, assemble);
            let mut f = solver.factor(assemble).unwrap();
            f.keep(entries.clone(), Steps::Settled);
            let (b, mut x) = ([1e-9, 0.0, 0.0, 1.0], [0.0; 4]);
            f.solve(&b, &mut x);
            f.refine_kept(&b, &[], &mut x);
            assert_eq!(x[3], -1e9);
            let off = (x[0] * small / 1e-9 - 1.0).abs();
            assert!(off < 1e-11, "sparse {sparse}: {off:e}");
        }
    }

    #[test]
    fn a_right_hand_side_that_keeps_its_rounding_cancels_in_a_set() {
        use crate::element::inject;
        // The nodes of the test above. 0.1 A flows from node 0 to node 1
        // beside 3e8 A and 3e7 A that enter and leave them, and 1e-9 A comes
        // in from outside: x is 1e-9 A over the small conductance.
        // Rounded, 0.1 A is off by up to 3e-8 A in either sum.
        let (g, small) = (1e4 / 3.0, 1e-8 / 3.0);
        let entries = [(0, 0, g), (1, 1, g), (0, 1, -g), (1, 0, -g), (0, 0, small)];
        let assemble = |m: &mut dyn Stamp| entries.iter().for_each(|&(r, c, v)| m.add(r, c, v));
        let solver = Solver::new(false, 2, assemble);
        let mut f = solver.factor(assemble).unwrap();
        f.keep(entries.to_vec(), Steps::Settled);
        fn write<B: AddTo<f64> + ?Sized>(rhs: &mut B) {
            rhs.add_to(0, 1e9 / 3.0);
            rhs.add_to(1, 1e8 / 3.0);
            inject(rhs, Some(0), Some(1), 0.1);
            rhs.add_to(0, 1e-9);
            rhs.add_to(0, -1e9 / 3.0);
            rhs.add_to(1, -1e8 / 3.0);
        }
        let (mut plain, mut kept, mut roundings) = ([0.0; 2], [0.0; 2], [0.0; 2]);
        write(&mut plain[..]);
        write(&mut Keeping::new(&mut kept, &mut roundings));
        // The sums themselves are the same bits.
        assert_eq!(plain.map(f64::to_bits), kept.map(f64::to_bits));
        let off = |roundings: &[f64]| {
            let mut x = [0.0; 2];
            f.solve(&kept, &mut x);
            f.refine_kept(&kept, roundings, &mut x);
            (x[0] * small / 1e-9 - 1.0).abs()
        };
        assert!(off(&[]) > 1.0, "{:e}", off(&[]));
        assert!(off(&roundings) < 1e-3, "{:e}", off(&roundings));
    }

    #[test]
    fn refinement_keeps_a_small_conductance_beside_a_large_one() {
        // 1 A into node 0, 1e6 S from there to node 1, 1e-6 S to gnd at both:
        // the diagonal 1e6 + 1e-6 loses 1e-4 of the small one.
        let (g, small) = (1e6, 1.1e-6);
        let entries = [
            (0, 0, g),
            (1, 1, g),
            (0, 1, -g),
            (1, 0, -g),
            (0, 0, small),
            (1, 1, small),
        ];
        let (x, r) = refined(&entries, &[1.0, 0.0], 2);
        assert!(r.stopped.is_none(), "{r:?}");
        let exact = 0.5 / small;
        for v in x {
            assert!((v - exact).abs() < 1e-11 * exact, "{v} {exact}");
        }
    }

    #[test]
    fn refinement_finds_a_small_current_beside_large_products() {
        // 1.1 MV behind 1.3 uohm and 2.9 uohm, each with a short circuit to
        // one node with 1.7 Mohm: g v is 8e11 A, the currents are below 1 A.
        // Unknowns: the nodes s, a, b and m, the currents of the source and of
        // the short circuits.
        let (e, g1, g2, gl) = (1.1e6, 1.0 / 1.3e-6, 1.0 / 2.9e-6, 1.0 / 1.7e6);
        let mut entries = vec![(3, 3, gl)];
        for (g, a, b) in [(g1, 0, 1), (g2, 0, 2)] {
            entries.extend([(a, a, g), (b, b, g), (a, b, -g), (b, a, -g)]);
        }
        for (k, a, b) in [(5, 1, 3), (6, 2, 3)] {
            entries.extend([(a, k, 1.0), (b, k, -1.0), (k, a, 1.0), (k, b, -1.0)]);
        }
        entries.extend([(0, 4, 1.0), (4, 0, 1.0)]);
        let (x, r) = refined(&entries, &[0.0, 0.0, 0.0, 0.0, e, 0.0, 0.0], 4);
        assert!(r.stopped.is_none(), "{r:?}");
        let i = e / (1.7e6 + 1.0 / (g1 + g2));
        for (x, exact) in [(x[5], i * g1 / (g1 + g2)), (x[6], i * g2 / (g1 + g2))] {
            assert!((x - exact).abs() < 1e-14, "{x} {exact}");
        }
    }

    #[test]
    fn refinement_finds_equations_that_contradict_each_other() {
        // The second row is the first but for a rounding that lets the
        // factorization pass; the right-hand side is not.
        let entries = [
            (0, 0, 1.0),
            (0, 1, -1.0),
            (1, 0, 1.0),
            (1, 1, -1.0),
            (1, 1, 5e-13),
            (1, 1, -5e-13),
        ];
        let perturbed = [(0, 0, 1.0), (0, 1, -1.0), (1, 0, 1.0), (1, 1, -1.0 + 5e-13)];
        let solver = Solver::new(false, 2, |_| {});
        let lu = solver
            .factor(|m| perturbed.iter().for_each(|&(r, c, v)| m.add(r, c, v)))
            .unwrap();
        let b = [1.0, 2.0];
        let mut x = [0.0; 2];
        lu.solve(&b, &mut x);
        let r = refine(&lu, &entries, &b, &mut x, &one_set(2, 2));
        assert!(r.stopped.is_some_and(|(_, c)| c > 1e-3), "{r:?}");
    }

    #[test]
    fn refinement_ends_where_every_voltage_is_zero() {
        // 5 A through a short circuit to gnd beside 0.1 S: the voltage is 0.
        let entries = [(0, 0, 0.1), (0, 1, 1.0), (1, 0, 1.0)];
        let (x, r) = refined(&entries, &[5.0, 0.0], 1);
        assert!(r.stopped.is_none() && r.solves < 5, "{r:?}");
        assert_eq!(x, [0.0, 5.0]);
    }

    #[test]
    fn solves_a_complex_system() {
        let j = Complex64::new(0.0, 1.0);
        let one = Complex64::new(1.0, 0.0);
        let rows = [[one + j, -j], [-j, 2.0 * one + 0.5 * j]];
        let mut m = DenseMatrix::<Complex64>::zeros(2);
        for (i, r) in rows.iter().enumerate() {
            for (k, v) in r.iter().enumerate() {
                m.add(i, k, *v);
            }
        }
        let expected = [Complex64::new(1.0, 2.0), Complex64::new(-3.0, 0.5)];
        let b: Vec<Complex64> = rows
            .iter()
            .map(|r| r[0] * expected[0] + r[1] * expected[1])
            .collect();
        let mut x = [Complex64::ZERO; 2];
        Lu::factor(&m).unwrap().solve(&b, &mut x);
        for (a, e) in x.iter().zip(expected) {
            assert!((a - e).norm() < 1e-14, "{x:?}");
        }
    }
    /// A matrix of `n` unknowns of pseudo-random entries (a generator of
    /// its own: the same matrices on every run).
    fn random_matrix(n: usize, seed: &mut u64) -> DenseMatrix<f64> {
        let mut m = DenseMatrix::zeros(n);
        for i in 0..n {
            for j in 0..n {
                *seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let u = (*seed >> 11) as f64 / (1u64 << 53) as f64;
                // Entries of widely different sizes, some of them zero.
                let v = if u < 0.2 {
                    0.0
                } else {
                    (u - 0.6) * 10f64.powi((j % 5) as i32 - 2)
                };
                m.add(i, j, v);
            }
        }
        m
    }

    /// Whether the factors are the same to the last bit (the shortest text
    /// that reads back as a number tells two numbers apart).
    fn same_bits<T: Scalar>(a: &Lu<T>, b: &Lu<T>) -> bool {
        a.n == b.n
            && a.perm == b.perm
            && a.min_scaled_pivot.to_bits() == b.min_scaled_pivot.to_bits()
            && format!("{:?}", a.lu) == format!("{:?}", b.lu)
    }

    #[test]
    fn factoring_in_reused_vectors_is_bit_for_bit_the_factorization() {
        let mut seed = 7;
        // Sizes that grow, shrink and repeat, so that the vectors of the
        // factors and of the thread are too large, too small and just right.
        let mut spare: Option<Lu<f64>> = None;
        for n in [4, 9, 9, 2, 17, 1, 17, 6, 0, 5] {
            let m = random_matrix(n, &mut seed);
            let fresh = Lu::factor(&m);
            let reused = Lu::factor_reusing(&m, spare.take());
            match (fresh, reused) {
                (Ok(a), Ok(b)) => {
                    assert!(same_bits(&a, &b), "n = {n}");
                    let rhs: Vec<f64> = (0..n).map(|i| 1.0 + i as f64).collect();
                    let (mut xa, mut xb) = (vec![0.0; n], vec![0.0; n]);
                    a.solve(&rhs, &mut xa);
                    b.solve(&rhs, &mut xb);
                    assert!(xa.iter().zip(&xb).all(|(p, q)| p.to_bits() == q.to_bits()));
                    spare = Some(b);
                }
                (Err(a), Err(b)) => assert_eq!(a, b, "n = {n}"),
                (a, b) => panic!("n = {n}: {:?} against {:?}", a.is_ok(), b.is_ok()),
            }
        }
    }

    #[test]
    fn factors_reused_after_a_singular_matrix_carry_nothing_of_it() {
        let mut seed = 99;
        let first = random_matrix(6, &mut seed);
        let spare = Lu::factor(&first).unwrap();
        // Singular: two equal rows. The factors given for reuse are gone,
        // and the vectors of the thread must be back for the next one.
        let mut singular = DenseMatrix::zeros(6);
        for i in 0..6 {
            // Rows 4 and 5 are the same.
            let r = i.min(4);
            for j in 0..6 {
                singular.add(i, j, 1.0 + ((r + 1) * (j + 2) % 7) as f64);
            }
        }
        let err = Lu::factor_reusing(&singular, Some(spare)).unwrap_err();
        assert_eq!(err, Lu::factor(&singular).unwrap_err());
        // The next factorizations, in no reused factors and in those of an
        // earlier one, are those of a fresh thread.
        let m = random_matrix(8, &mut seed);
        let expected = Lu::factor(&m).unwrap();
        let again = Lu::factor_reusing(&m, None).unwrap();
        assert!(same_bits(&expected, &again));
        let third = Lu::factor_reusing(&m, Some(again)).unwrap();
        assert!(same_bits(&expected, &third));
    }

    #[test]
    fn the_assembly_matrix_of_the_thread_comes_back_zero() {
        let mut m = f64::dense_assembly(5);
        assert_eq!(m.n(), 5);
        for i in 0..5 {
            for j in 0..5 {
                m.add(i, j, 1.0 + (i + j) as f64);
            }
        }
        f64::give_back_assembly(m);
        // Smaller, larger and equal in size: all zero, of the right size.
        for n in [3, 8, 5, 0] {
            let m = f64::dense_assembly(n);
            assert_eq!((m.n(), m.a.len()), (n, n * n));
            assert!(m.a.iter().all(|&v| v.to_bits() == 0.0_f64.to_bits()));
            let mut m = m;
            if n > 0 {
                m.add(n - 1, n - 1, 3.0);
            }
            f64::give_back_assembly(m);
        }
    }

    #[test]
    fn complex_factors_are_made_in_reused_vectors_too() {
        let j = Complex64::new(0.0, 1.0);
        let mut m = DenseMatrix::<Complex64>::zeros(3);
        for i in 0..3 {
            for k in 0..3 {
                m.add(
                    i,
                    k,
                    Complex64::new(1.0 + (i * k) as f64, (i + 2 * k) as f64) * j,
                );
            }
            m.add(i, i, Complex64::new(5.0, 1.0));
        }
        let a = Lu::factor(&m).unwrap();
        let b = Lu::factor_reusing(&m, Some(a.clone())).unwrap();
        assert!(same_bits(&a, &b));
    }
}
