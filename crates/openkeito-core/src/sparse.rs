//! Sparse LU with the same contract as the dense one: implicit scaled
//! partial pivoting, a singular pivot below 1e-13 of its row, and the
//! smallest scaled pivot as a condition estimate.
//!
//! It uses the left-looking (Gilbert-Peierls) LU with partial pivoting of
//! the faer crate, with the fill-reducing column order COLAMD computed once
//! for the pattern of every state of the circuit (the symbolic step). The
//! numeric factorization is repeated when values change; it picks its pivots
//! again each time. Every row is divided by its largest entry before the
//! factorization (row equilibration), so that pivoting by magnitude equals
//! the scaled pivoting of the dense LU and the smallest |u_kk| is the
//! smallest scaled pivot.

use std::cell::RefCell;
use std::sync::Mutex;

use faer::dyn_stack::{MemBuffer, MemStack, StackReq};
use faer::perm::PermRef;
use faer::sparse::linalg::colamd;
use faer::sparse::linalg::lu::simplicial;
use faer::sparse::{Argsort, Pair, SparseColMat, SymbolicSparseColMat, Triplet};
use faer::traits::ComplexField;
use faer::{Conj, MatMut, Par};

use crate::linalg::{Scalar, Stamp, LANES, SINGULAR_THRESHOLD};

/// Collects the entries of a matrix; duplicates are summed.
pub struct Triplets<T> {
    pub entries: Vec<(usize, usize, T)>,
}

impl<T: Scalar> Stamp<T> for Triplets<T> {
    fn add(&mut self, row: usize, col: usize, value: T) {
        self.entries.push((row, col, value));
    }
}

/// The column order of a pattern (the symbolic step). Computed once.
#[derive(Debug)]
pub struct SparseSymbolic {
    n: usize,
    col_fwd: Vec<usize>,
    col_inv: Vec<usize>,
    /// The places that the last factorizations were given their entries in, the one
    /// used last at the end.
    layouts: Mutex<Vec<Layout>>,
    #[cfg(test)]
    pub(crate) reused: std::sync::Arc<tests::Reused>,
}

impl Clone for SparseSymbolic {
    fn clone(&self) -> Self {
        SparseSymbolic {
            n: self.n,
            col_fwd: self.col_fwd.clone(),
            col_inv: self.col_inv.clone(),
            layouts: Mutex::default(),
            #[cfg(test)]
            reused: Default::default(),
        }
    }
}

/// The places (row, column) of a list of entries, with the columns that faer makes of
/// them and the order in which it sums the entries of one place.
struct Layout {
    places: Vec<(usize, usize)>,
    /// `None` when the places were met only once: to keep more would not pay in a circuit
    /// whose elements write into other places every time.
    columns: Option<(SymbolicSparseColMat<usize>, Argsort<usize>)>,
}

impl std::fmt::Debug for Layout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Layout of {} entries", self.places.len())
    }
}

/// The most `Layout`s of a part.
const LAYOUTS: usize = 4;

impl SparseSymbolic {
    /// COLAMD order of the pattern (row, column) of an n x n matrix.
    pub fn new(n: usize, pattern: &[(usize, usize)]) -> SparseSymbolic {
        let mut col_fwd = vec![0usize; n];
        let mut col_inv = vec![0usize; n];
        if n > 0 {
            let triplets: Vec<Triplet<usize, usize, f64>> = pattern
                .iter()
                .map(|&(r, c)| Triplet::new(r, c, 1.0))
                .collect();
            let a = SparseColMat::<usize, f64>::try_new_from_triplets(n, n, &triplets)
                .expect("pattern indices are within the matrix");
            let nnz = a.symbolic().compute_nnz();
            let mut mem = MemBuffer::new(colamd::order_scratch::<usize>(n, n, nnz));
            colamd::order(
                &mut col_fwd,
                &mut col_inv,
                a.symbolic(),
                colamd::Control::default(),
                MemStack::new(&mut mem),
            )
            .expect("the column order of a valid pattern");
        }
        SparseSymbolic {
            n,
            col_fwd,
            col_inv,
            layouts: Mutex::default(),
            #[cfg(test)]
            reused: Default::default(),
        }
    }

    /// The matrix of `entries`, duplicates summed, as `try_new_from_triplets` makes it,
    /// to the last bit: it sorts the places in the same way, but only once for each list
    /// of places. The values do not matter for the order.
    fn matrix<T: Scalar + ComplexField>(
        &self,
        entries: &[(usize, usize, T)],
    ) -> SparseColMat<usize, T> {
        let n = self.n;
        let within = "entries are within the matrix";
        let known = |l: &Layout| {
            l.places.len() == entries.len()
                && l.places.iter().zip(entries).all(|(p, e)| *p == (e.0, e.1))
        };
        // Taken out while it is used, so that nobody waits for the lock. A thread that
        // panicked with it leaves nothing half made.
        let mut layouts = self.layouts.lock().unwrap_or_else(|e| e.into_inner());
        let found = layouts.iter().rposition(known).map(|k| layouts.remove(k));
        drop(layouts);
        let (layout, matrix) = match found {
            Some(mut layout) => {
                #[cfg(test)]
                self.reused.order(layout.columns.is_some());
                let (columns, order) = layout.columns.get_or_insert_with(|| {
                    let places = entries.iter().map(|e| Pair { row: e.0, col: e.1 });
                    let places: Vec<Pair<usize, usize>> = places.collect();
                    SymbolicSparseColMat::try_new_from_indices(n, n, &places).expect(within)
                });
                let values: Vec<T> = entries.iter().map(|e| e.2).collect();
                let matrix = SparseColMat::new_from_argsort(columns.clone(), order, &values);
                (layout, matrix.expect(within))
            }
            None => {
                let triplets: Vec<Triplet<usize, usize, T>> = entries
                    .iter()
                    .map(|&(r, c, v)| Triplet::new(r, c, v))
                    .collect();
                let layout = Layout {
                    places: entries.iter().map(|e| (e.0, e.1)).collect(),
                    columns: None,
                };
                let matrix = SparseColMat::<usize, T>::try_new_from_triplets(n, n, &triplets);
                (layout, matrix.expect(within))
            }
        };
        let mut layouts = self.layouts.lock().unwrap_or_else(|e| e.into_inner());
        if layouts.len() >= LAYOUTS {
            layouts.remove(0);
        }
        layouts.push(layout);
        matrix
    }

    pub fn n(&self) -> usize {
        self.n
    }
}

/// LU factors of a sparse matrix.
pub struct SparseLu<T: ComplexField> {
    n: usize,
    col_fwd: Vec<usize>,
    col_inv: Vec<usize>,
    row_fwd: Vec<usize>,
    row_inv: Vec<usize>,
    lu: simplicial::SimplicialLu<usize, T>,
    /// 1 / largest entry of each row.
    scale: Vec<f64>,
    /// |u_jj| of the row-equilibrated matrix, for column `col_fwd[j]`.
    pivots: Vec<f64>,
    min_scaled_pivot: f64,
    /// The unknowns in the order of the factors, during `solve`.
    column: RefCell<Vec<[T; 1]>>,
    /// Workspace of `solve_transpose`.
    work: RefCell<MemBuffer>,
    /// The entries of the matrix as the elements wrote them, kept for the
    /// refinement of the solutions (`Factors::refine_kept`).
    pub(crate) kept: Option<crate::linalg::Kept<T>>,
    pub(crate) charges: Vec<crate::charge::Charge>,
}

impl<T: Scalar + ComplexField> SparseLu<T> {
    /// Factorizes the matrix given by its entries (duplicates are summed).
    /// On a singular matrix returns the index of the unknown (column) that
    /// cannot be determined.
    pub fn factor(symbolic: &SparseSymbolic, entries: &[(usize, usize, T)]) -> Result<Self, usize> {
        Self::factor_reusing(symbolic, entries, None)
    }

    /// `factor` in the vectors of L and U of `reuse`, factors no longer needed. faer makes
    /// them longer where they are too short, column by column, and writes every entry that
    /// it counts: nothing of the old values is read, and the factors are the same to the
    /// last bit. What lies behind the last column stays, and nobody looks at it. Factors of
    /// another number of unknowns are dropped: from a larger matrix faer panics.
    pub(crate) fn factor_reusing(
        symbolic: &SparseSymbolic,
        entries: &[(usize, usize, T)],
        reuse: Option<Self>,
    ) -> Result<Self, usize> {
        let reuse = reuse.filter(|old| old.n == symbolic.n);
        #[cfg(test)]
        let vectors = reuse.is_some();
        let made = Self::factor_in(symbolic, entries, reuse.map(|old| old.lu));
        #[cfg(test)]
        symbolic.compare_with_new(entries, &made, vectors);
        made
    }

    /// `factor` in the vectors of `lu`.
    fn factor_in(
        symbolic: &SparseSymbolic,
        entries: &[(usize, usize, T)],
        lu: Option<simplicial::SimplicialLu<usize, T>>,
    ) -> Result<Self, usize> {
        let n = symbolic.n;
        let mut a = symbolic.matrix(entries);
        // Row equilibration.
        let rows: Vec<usize> = a.symbolic().row_idx().to_vec();
        let mut largest = vec![0.0_f64; n];
        for (&r, v) in rows.iter().zip(a.val()) {
            largest[r] = largest[r].max(Scalar::magnitude(*v));
        }
        let mut scale = vec![0.0; n];
        for (i, m) in largest.iter().enumerate() {
            if *m == 0.0 || !m.is_finite() {
                return Err(i);
            }
            scale[i] = 1.0 / m;
        }
        for (&r, v) in rows.iter().zip(a.val_mut()) {
            *v = Scalar::scale(*v, scale[r]);
        }
        let mut col_max = vec![0.0_f64; n];
        {
            let ptr = a.symbolic().col_ptr();
            let val = a.val();
            for c in 0..n {
                let mut m = 0.0_f64;
                for &v in &val[ptr[c]..ptr[c + 1]] {
                    m = m.max(Scalar::magnitude(v));
                }
                col_max[c] = m.min(1.0);
            }
        }

        let mut row_fwd = vec![0usize; n];
        let mut row_inv = vec![0usize; n];
        let mut lu = lu.unwrap_or_default();
        let mut mem = MemBuffer::new(StackReq::any_of(&[
            simplicial::factorize_simplicial_numeric_lu_scratch::<usize, T>(n, n),
            simplicial::solve_transpose_in_place_scratch::<usize, T>(n, 1, Par::Seq),
        ]));
        let col_perm = PermRef::<'_, usize>::new_checked(&symbolic.col_fwd, &symbolic.col_inv, n);
        if let Err(e) = simplicial::factorize_simplicial_numeric_lu(
            &mut row_fwd,
            &mut row_inv,
            &mut lu,
            a.as_ref(),
            col_perm,
            MemStack::new(&mut mem),
        ) {
            return Err(match e {
                faer::sparse::linalg::LuError::SymbolicSingular { index } => {
                    symbolic.col_fwd[index.min(n - 1)]
                }
                faer::sparse::linalg::LuError::Generic(_) => 0,
            });
        }
        // The diagonal of U: in column j (of the permuted matrix) the entry
        // with row index j. Column j is column col_fwd[j] of the matrix.
        let mut min_scaled_pivot = f64::INFINITY;
        let mut pivots = vec![0.0; n];
        {
            let u = lu.u_factor_unsorted();
            let ptr = u.symbolic().col_ptr();
            let idx = u.symbolic().row_idx();
            let val = u.val();
            for j in 0..n {
                let pivot = (ptr[j]..ptr[j + 1])
                    .find(|&p| idx[p] == j)
                    .map_or(0.0, |p| Scalar::magnitude(val[p]));
                pivots[j] = pivot;
                let col = symbolic.col_fwd[j];
                let cm = col_max[col];
                if cm == 0.0 || pivot < SINGULAR_THRESHOLD * cm || pivot.is_nan() {
                    return Err(col);
                }
                let scaled_pivot = if pivot >= SINGULAR_THRESHOLD {
                    pivot
                } else {
                    pivot / cm
                };
                min_scaled_pivot = min_scaled_pivot.min(scaled_pivot);
            }
        }
        Ok(SparseLu {
            n,
            col_fwd: symbolic.col_fwd.clone(),
            col_inv: symbolic.col_inv.clone(),
            row_fwd,
            row_inv,
            lu,
            scale,
            pivots,
            min_scaled_pivot,
            column: RefCell::new(vec![[T::ZERO]; n]),
            work: RefCell::new(mem),
            kept: None,
            charges: Vec::new(),
        })
    }

    /// Rough condition number: the reciprocal of the smallest scaled pivot.
    pub fn condition_estimate(&self) -> f64 {
        if self.n == 0 {
            1.0
        } else {
            1.0 / self.min_scaled_pivot
        }
    }

    /// Solves A*x = b.
    pub fn solve(&self, b: &[T], x: &mut [T]) {
        let mut column = self.column.borrow_mut();
        for (v, &row) in column.iter_mut().zip(&self.row_fwd) {
            *v = [Scalar::scale(b[row], self.scale[row])];
        }
        self.substitute(&mut column);
        for (&[v], &unknown) in column.iter().zip(&self.col_fwd) {
            x[unknown] = v;
        }
    }

    /// The unknown of every row of `solve_units`.
    pub(crate) fn unknowns(&self) -> &[usize] {
        &self.col_fwd
    }

    /// Solves for the unit vectors of `units`, at most `LANES`, together: row j of
    /// `x` holds the values of the unknown `unknowns()[j]`. Every value is that of
    /// `solve` to the last bit. Only an infinite scale of a row (its largest entry
    /// below about 5.6e-309) would tell them apart: `solve` spreads the NaN of 0
    /// times infinity.
    pub(crate) fn solve_units(&self, units: &[usize], x: &mut [[T; LANES]]) {
        x.fill([T::ZERO; LANES]);
        for (w, &k) in units.iter().enumerate() {
            x[self.row_inv[k]][w] = Scalar::scale(T::ONE, self.scale[k]);
        }
        self.substitute(x);
    }

    /// Solves A^T*x = b (the transpose, not conjugated). With the rows
    /// scaled by D, A^T = A_s^T D^-1: A_s^T w = b, x = D w.
    pub fn solve_transpose(&self, b: &[T], x: &mut [T]) {
        let mut mem = self.work.borrow_mut();
        x[..self.n].copy_from_slice(&b[..self.n]);
        let rhs = MatMut::from_column_major_slice_mut(&mut x[..self.n], self.n, 1);
        let row_perm = PermRef::<'_, usize>::new_checked(&self.row_fwd, &self.row_inv, self.n);
        let col_perm = PermRef::<'_, usize>::new_checked(&self.col_fwd, &self.col_inv, self.n);
        self.lu.solve_transpose_in_place_with_conj(
            row_perm,
            col_perm,
            Conj::No,
            rhs,
            Par::Seq,
            MemStack::new(&mut mem),
        );
        for i in 0..self.n {
            x[i] = Scalar::scale(x[i], self.scale[i]);
        }
    }

    /// Solves with L and then with U, in the order of the factors, for `W` columns
    /// together: for each the operations of `solve_in_place_with_conj` of faer in the
    /// same order, so the same bits, without its checks of the permutations at every
    /// call.
    fn substitute<const W: usize>(&self, x: &mut [[T; W]]) {
        let less = |x: &mut [[T; W]], rows: &[usize], values: &[T], xj: &[T; W]| {
            for (&i, &v) in rows.iter().zip(values) {
                for (x, xj) in x[i].iter_mut().zip(xj) {
                    *x -= v * *xj;
                }
            }
        };
        let (l, u) = (self.lu.l_factor_unsorted(), self.lu.u_factor_unsorted());
        // The first entry of a column of L is its diagonal, 1.
        let (ptr, rows, values) = (l.symbolic().col_ptr(), l.symbolic().row_idx(), l.val());
        for j in 0..self.n {
            debug_assert_eq!(rows[ptr[j]], j, "L does not begin with its diagonal");
            let (xj, column) = (x[j], ptr[j] + 1..ptr[j + 1]);
            less(x, &rows[column.clone()], &values[column], &xj);
        }
        // The last entry of a column of U is its diagonal.
        let (ptr, rows, values) = (u.symbolic().col_ptr(), u.symbolic().row_idx(), u.val());
        for j in (0..self.n).rev() {
            debug_assert_eq!(rows[ptr[j + 1] - 1], j, "U does not end with its diagonal");
            let d = T::recip_impl(&values[ptr[j + 1] - 1]);
            x[j] = x[j].map(|v| v * d);
            let (xj, column) = (x[j], ptr[j]..ptr[j + 1] - 1);
            less(x, &rows[column.clone()], &values[column], &xj);
        }
    }

    /// True when a pivot is below `trigger` times the largest entry that an
    /// element wrote into its row (`largest`), or is NaN.
    pub(crate) fn low_pivot(&self, largest: &[f64], trigger: f64) -> bool {
        (0..self.n).any(|j| {
            let row = self.row_fwd[j];
            let u = self.pivots[j];
            u.is_nan() || u < trigger * self.scale[row] * largest[row]
        })
    }

    /// The column of pivot `j` and the pivot relative to the largest entry
    /// that an element wrote into its row (`largest`): the row-equilibrated
    /// pivot times the largest entry of the row as assembled.
    pub(crate) fn stamped_pivot(&self, largest: &[f64], j: usize) -> (usize, f64) {
        let row = self.row_fwd[j];
        (
            self.col_fwd[j],
            self.pivots[j] / (self.scale[row] * largest[row]),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::linalg::{Complex64, DenseMatrix, Lu, Solver};

    fn pattern(entries: &[(usize, usize, f64)]) -> Vec<(usize, usize)> {
        entries.iter().map(|&(r, c, _)| (r, c)).collect()
    }

    /// How many factorizations of a solver took the order of its entries from one before,
    /// and how many the vectors of old factors.
    #[derive(Debug, Default)]
    pub(crate) struct Reused {
        orders: AtomicU64,
        vectors: AtomicU64,
    }

    impl Reused {
        pub fn order(&self, taken: bool) {
            self.orders.fetch_add(taken.into(), Ordering::Relaxed);
        }

        pub fn counts(&self) -> (u64, u64) {
            let of = |n: &AtomicU64| n.load(Ordering::Relaxed);
            (of(&self.orders), of(&self.vectors))
        }
    }

    impl SparseSymbolic {
        /// In the tests of this crate every factorization is made again by a solver that has
        /// seen nothing before and without old vectors: the two are the same to the last
        /// bit, also the unknown of a singular matrix.
        pub(super) fn compare_with_new<T: Scalar + ComplexField>(
            &self,
            entries: &[(usize, usize, T)],
            made: &Result<SparseLu<T>, usize>,
            vectors: bool,
        ) {
            self.reused
                .vectors
                .fetch_add(vectors.into(), Ordering::Relaxed);
            let new = SparseLu::factor_in(&self.clone(), entries, None);
            match (made, &new) {
                (Ok(made), Ok(new)) => {
                    let (made, new) = (all_of(made), all_of(new));
                    assert!(
                        made == new,
                        "a factorization that reuses differs:\n{made}\n{new}"
                    );
                }
                (made, new) => assert_eq!(made.as_ref().err(), new.as_ref().err()),
            }
        }
    }

    /// Everything that a solution or an examination reads from the factors. The shortest
    /// digits that give a number back tell its bits, but for those of a NaN.
    fn all_of<T: Scalar + ComplexField>(f: &SparseLu<T>) -> String {
        let of = |m: faer::sparse::SparseColMatRef<'_, usize, T>| {
            let (ptr, rows) = (m.symbolic().col_ptr(), m.symbolic().row_idx());
            let used = ptr[f.n];
            format!("{ptr:?} {:?} {:?}", &rows[..used], &m.val()[..used])
        };
        let (l, u) = (f.lu.l_factor_unsorted(), f.lu.u_factor_unsorted());
        let orders = (&f.row_fwd, &f.row_inv, &f.col_fwd, &f.col_inv);
        let (l, u, p) = (of(l), of(u), (&f.scale, &f.pivots, f.min_scaled_pivot));
        format!("{orders:?}\n{l}\n{u}\n{p:?}")
    }

    /// One symbolic step and the vectors of the last factors serve lists of entries that
    /// come again and again: other values, other places in lists of one length and with the
    /// same rows, longer and shorter lists. Every factorization has to be that of a solver
    /// that has seen nothing before, to the last bit.
    #[test]
    fn what_a_solver_keeps_never_changes_the_factors() {
        let n = 40;
        let mut seed = 7_u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as usize
        };
        // Rows and columns of branches, each place written up to three times.
        let mut lists: Vec<Vec<(usize, usize)>> = Vec::new();
        for extra in [30, 30, 90] {
            let mut places: Vec<(usize, usize)> = (0..n).map(|k| (k, k)).collect();
            for _ in 0..extra {
                let (a, b) = (next() % n, next() % n);
                places.extend([(a, a), (a, b), (b, a), (b, b)]);
            }
            lists.push(places);
        }
        // The rows of the first list, with other columns, and its columns, with other rows.
        let mut moved = lists[0].clone();
        let last = moved.len() - 1;
        (moved[last].1, moved[last - 1].1) = (moved[last - 1].1, moved[last].1);
        lists.push(moved);
        let mut moved = lists[0].clone();
        (moved[last].0, moved[last - 2].0) = (moved[last - 2].0, moved[last].0);
        assert!(moved != lists[0] && moved != lists[3] && lists[0] != lists[3]);
        lists.push(moved);
        let all: Vec<(usize, usize)> = lists.concat();
        let kept = SparseSymbolic::new(n, &all);
        let b: Vec<f64> = (0..n).map(|k| 1.0 + k as f64).collect();
        let mut old: Option<SparseLu<f64>> = None;
        // More lists than are kept in turn, and some twice in a row.
        for round in 0..60 {
            let places = &lists[[0, 3, 4, 0, 2, 1, 1, 4][round % 8]];
            let value = |k: usize, r: usize, c: usize, v: usize| {
                let v = 0.1 + v as f64 / 2e9;
                (
                    r,
                    c,
                    if k < n {
                        50.0 + v
                    } else if r == c {
                        v
                    } else {
                        -v
                    },
                )
            };
            let entries: Vec<(usize, usize, f64)> = (places.iter().enumerate())
                .map(|(k, &(r, c))| value(k, r, c, next() % 2_000_000_000))
                .collect();
            let own = SparseLu::factor(&SparseSymbolic::new(n, &all), &entries).unwrap();
            let shared = SparseLu::factor_reusing(&kept, &entries, old.take()).unwrap();
            assert_eq!(
                (&own.row_fwd, &own.col_fwd),
                (&shared.row_fwd, &shared.col_fwd)
            );
            assert_eq!(
                own.condition_estimate().to_bits(),
                shared.condition_estimate().to_bits()
            );
            let solve = |lu: &SparseLu<f64>, transposed: bool| {
                let mut x = vec![0.0; n];
                match transposed {
                    false => lu.solve(&b, &mut x),
                    true => lu.solve_transpose(&b, &mut x),
                }
                x.into_iter().map(f64::to_bits).collect::<Vec<_>>()
            };
            assert_eq!(solve(&own, false), solve(&shared, false), "round {round}");
            assert_eq!(solve(&own, true), solve(&shared, true), "round {round}");
            old = Some(shared);
        }
        let layouts = kept.layouts.lock().unwrap();
        assert!(layouts.len() <= LAYOUTS && layouts.iter().any(|l| l.columns.is_some()));
        // With one list more than are kept, some come back too late to find their order.
        let (orders, vectors) = kept.reused.counts();
        assert!((20..50).contains(&orders), "{orders}");
        assert_eq!(vectors, 59);
    }

    /// A tridiagonal matrix of `n` unknowns.
    fn chain<T: Scalar>(n: usize, value: impl Fn(f64) -> T) -> Vec<(usize, usize, T)> {
        let mut entries: Vec<_> = (0..n)
            .map(|k| (k, k, value(4.0 + k as f64 / 7.0)))
            .collect();
        for k in 1..n {
            entries.extend([(k - 1, k, value(-1.1)), (k, k - 1, value(-0.9))]);
        }
        entries
    }

    #[test]
    fn factors_of_another_size_are_dropped() {
        let (large, small) = (chain(40, |v| v), chain(20, |v| v));
        let solver = |e: &[_]| SparseSymbolic::new(e.len().div_ceil(3), &pattern(e));
        let (of_large, of_small) = (solver(&large), solver(&small));
        assert_eq!((of_large.n(), of_small.n()), (40, 20));
        // `factor_reusing` compares each with a new one. From large to small faer panics
        // where the old vectors are taken.
        let old = SparseLu::factor_reusing(&of_large, &large, None).unwrap();
        let old = SparseLu::factor_reusing(&of_small, &small, Some(old)).unwrap();
        let old = SparseLu::factor_reusing(&of_large, &large, Some(old)).unwrap();
        assert_eq!(
            (of_large.reused.counts().1, of_small.reused.counts().1),
            (0, 0)
        );
        let old = SparseLu::factor_reusing(&of_large, &large, Some(old)).unwrap();
        assert_eq!((old.n, of_large.reused.counts().1), (40, 1));
        // Through the solver of a part, too.
        let factor = |e: &[(usize, usize, f64)], reuse| {
            let solver = Solver::new(true, e.len().div_ceil(3), |m| write(e, m));
            let demand = crate::unique::UNIQUE;
            let made =
                solver.factor_unique_reusing(|m| write(e, m), reuse, None, demand, &mut None);
            made.unwrap()
        };
        let old = factor(&large, None);
        let old = factor(&small, Some(old));
        factor(&large, Some(old));
    }

    fn write<T: Scalar>(entries: &[(usize, usize, T)], m: &mut dyn Stamp<T>) {
        entries.iter().for_each(|&(r, c, v)| m.add(r, c, v));
    }

    #[test]
    fn a_singular_matrix_and_complex_numbers_leave_nothing_behind() {
        let real = chain(30, |v| v);
        let complex = chain(30, |v| Complex64::new(v, 0.3 * v));
        // The same places: only the values are those of a singular matrix.
        let mut singular = real.clone();
        singular
            .iter_mut()
            .filter(|e| e.1 == 11)
            .for_each(|e| e.2 = 0.0);
        let solver = SparseSymbolic::new(30, &pattern(&real));
        let mut old = None;
        let mut old_complex = None;
        for round in 0..6 {
            old = SparseLu::factor_reusing(&solver, &real, old).ok();
            old_complex = SparseLu::factor_reusing(&solver, &complex, old_complex).ok();
            assert!(old.is_some() && old_complex.is_some());
            if round % 2 == 1 {
                let refused = SparseLu::factor_reusing(&solver, &singular, old.take());
                assert_eq!(refused.err(), Some(11));
            }
        }
        // 15 factorizations with one list of places: the third is the first that finds
        // its order made.
        assert_eq!(solver.reused.counts().0, 13);
    }

    #[test]
    fn solves_like_the_dense_lu() {
        // A three-phase ladder: coupled 3x3 blocks between neighbouring
        // sections, as in a line of pi sections.
        let sections = 40;
        let n = 3 * sections;
        let mut e = Vec::new();
        for k in 0..sections {
            for p in 0..3 {
                for q in 0..3 {
                    let g = if p == q { 2.0 } else { -0.3 };
                    let (i, j) = (3 * k + p, 3 * k + q);
                    e.push((i, j, g + if p == q { 0.01 } else { 0.0 }));
                    if k + 1 < sections {
                        let (i2, j2) = (3 * (k + 1) + p, 3 * (k + 1) + q);
                        e.push((i2, j2, g));
                        e.push((i, j2, -g));
                        e.push((i2, j, -g));
                    }
                }
            }
        }
        let symbolic = SparseSymbolic::new(n, &pattern(&e));
        let sparse = SparseLu::factor(&symbolic, &e).unwrap();
        let mut d = DenseMatrix::zeros(n);
        for &(r, c, v) in &e {
            d.add(r, c, v);
        }
        let dense = Lu::factor(&d).unwrap();
        let b: Vec<f64> = (0..n).map(|i| (i as f64).sin()).collect();
        let (mut xs, mut xd) = (vec![0.0; n], vec![0.0; n]);
        sparse.solve(&b, &mut xs);
        dense.solve(&b, &mut xd);
        let scale = xd.iter().fold(0.0_f64, |a, v| a.max(v.abs()));
        let diff = xs
            .iter()
            .zip(&xd)
            .fold(0.0_f64, |a, (s, d)| a.max((s - d).abs()));
        assert!(diff < 1e-12 * scale, "{diff:e} of {scale:e}");
        // Both condition estimates are reciprocals of scaled pivots.
        assert!(sparse.condition_estimate() >= 1.0 && sparse.condition_estimate().is_finite());
    }

    #[test]
    fn badly_scaled_rows_are_not_called_singular() {
        let e = [(0, 0, 1e9), (0, 1, -1e9), (1, 0, -1e-9), (1, 1, 3e-9)];
        let lu = SparseLu::factor(&SparseSymbolic::new(2, &pattern(&e)), &e).unwrap();
        let mut x = [0.0; 2];
        lu.solve(&[0.0, 2e-9], &mut x);
        assert!(
            (x[0] - 1.0).abs() < 1e-9 && (x[1] - 1.0).abs() < 1e-9,
            "{x:?}"
        );
    }

    #[test]
    fn reports_the_undetermined_unknown() {
        // Column 1 is zero in every row.
        let e = [(0, 0, 1.0), (1, 0, 2.0), (1, 1, 0.0)];
        let err = SparseLu::factor(&SparseSymbolic::new(2, &pattern(&e)), &e).err();
        assert_eq!(err, Some(1));
        // Two equal rows: the second pivot vanishes.
        let e = [(0, 0, 1.0), (0, 1, 1.0), (1, 0, 1.0), (1, 1, 1.0)];
        assert!(SparseLu::factor(&SparseSymbolic::new(2, &pattern(&e)), &e).is_err());
    }

    #[test]
    fn solves_a_complex_system() {
        let j = Complex64::new(0.0, 1.0);
        let one = Complex64::new(1.0, 0.0);
        let e = [
            (0, 0, one + j),
            (0, 1, -j),
            (1, 0, -j),
            (1, 1, 2.0 * one + 0.5 * j),
        ];
        let p: Vec<(usize, usize)> = e.iter().map(|&(r, c, _)| (r, c)).collect();
        let lu = SparseLu::factor(&SparseSymbolic::new(2, &p), &e).unwrap();
        let x0 = [Complex64::new(1.0, 2.0), Complex64::new(-3.0, 0.5)];
        let b = [
            e[0].2 * x0[0] + e[1].2 * x0[1],
            e[2].2 * x0[0] + e[3].2 * x0[1],
        ];
        let mut x = [Complex64::new(0.0, 0.0); 2];
        lu.solve(&b, &mut x);
        for (a, b) in x.iter().zip(x0) {
            assert!((a - b).norm() < 1e-14, "{x:?}");
        }
    }

    /// A*x = b as faer solves it.
    fn solve_by_faer<T: Scalar + ComplexField>(lu: &SparseLu<T>, b: &[T]) -> Vec<T> {
        let n = lu.n;
        let mut x: Vec<T> = b
            .iter()
            .zip(&lu.scale)
            .map(|(&b, &s)| Scalar::scale(b, s))
            .collect();
        let scratch = simplicial::solve_in_place_scratch::<usize, T>(n, 1, Par::Seq);
        lu.lu.solve_in_place_with_conj(
            PermRef::new_checked(&lu.row_fwd, &lu.row_inv, n),
            PermRef::new_checked(&lu.col_fwd, &lu.col_inv, n),
            Conj::No,
            MatMut::from_column_major_slice_mut(&mut x, n, 1),
            Par::Seq,
            MemStack::new(&mut MemBuffer::new(scratch)),
        );
        x
    }

    /// `solve` against faer, for a matrix with random entries of very different
    /// sizes, most of them off the diagonal, and random right-hand sides, every
    /// other one with a single entry among 0 and -0 (a column of 0 is not left out:
    /// it can turn a -0 into 0). Then `solve_units` against `solve`.
    fn solutions_are_those_of_faer<T: Scalar + ComplexField>(
        n: usize,
        value: impl Fn(f64, f64) -> T,
    ) {
        let mut seed = 444_u64;
        let mut random = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1_u64 << 53) as f64
        };
        let mut e = Vec::new();
        for k in 0..n {
            e.push((k, (k + 7) % n, value(1.0 + random(), random())));
            for _ in 0..3 {
                let (r, c) = (
                    (random() * n as f64) as usize,
                    (random() * n as f64) as usize,
                );
                let size = 10_f64.powf(8.0 * random() - 6.0);
                e.push((r, c, value(size * (random() - 0.5), size * random())));
            }
        }
        let places: Vec<_> = e.iter().map(|&(r, c, _)| (r, c)).collect();
        let lu = SparseLu::factor(&SparseSymbolic::new(n, &places), &e).unwrap();
        let mut x = vec![T::ZERO; n];
        for k in 0..100 {
            let b: Vec<T> = (0..n)
                .map(|i| match k % 2 == 0 || i == (7 * k + 3) % n {
                    true => value(random() - 0.5, random() - 0.5),
                    false if i % 2 == 0 => T::ZERO,
                    false => -T::ZERO,
                })
                .collect();
            lu.solve(&b, &mut x);
            // The text of a number tells its bits, and -0 from 0.
            assert_eq!(format!("{x:?}"), format!("{:?}", solve_by_faer(&lu, &b)));
        }
        // What an earlier batch left is no part of the next one.
        let (mut b, mut rows) = (vec![T::ZERO; n], vec![[T::ONE; LANES]; n]);
        let order: Vec<usize> = (0..61).map(|k| (7 * k + 3) % n).collect();
        for units in order.chunks(LANES).chain(order.chunks(3)) {
            lu.solve_units(units, &mut rows);
            for (w, &k) in units.iter().enumerate() {
                b[k] = T::ONE;
                lu.solve(&b, &mut x);
                b[k] = T::ZERO;
                for (row, &u) in rows.iter().zip(lu.unknowns()) {
                    assert_eq!(format!("{:?}", row[w]), format!("{:?}", x[u]));
                }
            }
        }
    }

    #[test]
    fn solutions_are_those_of_faer_to_the_last_bit() {
        solutions_are_those_of_faer(61, |re, _| re);
        solutions_are_those_of_faer(61, Complex64::new);
        // Large enough to show a way of faer for large matrices.
        solutions_are_those_of_faer(600, |re, _| re);
        solutions_are_those_of_faer(600, Complex64::new);
    }
}
