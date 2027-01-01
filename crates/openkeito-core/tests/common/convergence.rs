//! The order of convergence of a run as its time step is halved (#11).
//!
//! A run of a method of order p has an error e(h) = C h^p (1 + D h + ...)
//! where the solution is smooth. Halving the step divides it by 2^p, and the
//! observed order log2(e(h) / e(h/2)) is p + log2((1 + D h)/(1 + D h/2)),
//! which differs from p by about D h / (2 ln 2): the more, the larger the
//! step is against the fastest time constant or period of the case. A case
//! states its expected order and the range the observed orders may take
//! (`Order`), with the reason for that range in its comment, and
//! `assert_order` checks every successive halving of a sequence
//! h, h/2, h/4, ... and their mean. Where the error comes from a place
//! within the step that is another one at every step (an instant, a
//! reading of a line between its samples), its constant changes from one
//! step to the next and each halving scatters around 2^p: such a case
//! allows a wider range for each halving than for the mean.
//!
//! The errors are taken at the grid points of the coarsest run, which every
//! finer run passes through, against a closed form (`error_against`) or,
//! where there is none, against a run with a much smaller step
//! (`difference_at_coarse_points`). The reference then adds its own error,
//! a fraction q = (h_ref / h)^p of the error of the run at h, which moves
//! the observed order of the halving to h by at most
//! log2((2^p + q) / (2^p (1 - q))): with p = 2, 0.03 for a reference at
//! h/8 (h/32 for h0/4); with p = 1, 0.04 for a reference at h/64 (h/256
//! for h0/4).

use super::Run;

/// What a case expects of the halvings: an order, the range around it that
/// the mean of the observed orders must stay in, and the range for each
/// one.
#[derive(Debug, Clone, Copy)]
pub struct Order {
    /// The order of the method where the solution is smooth (2 for 2S-DIRK
    /// and the trapezoidal rule), or the lower one of an error that a case
    /// makes on purpose (1 for a delay of one step).
    pub expected: f64,
    /// How far the mean of the observed orders, log2(e(h) / e(h / 2^n)) / n,
    /// may be from `expected`.
    pub band: f64,
    /// How far each observed order may be from `expected`.
    pub scatter: f64,
}

impl Order {
    /// `expected` within `band` for every halving.
    pub const fn within(expected: f64, band: f64) -> Order {
        Order {
            expected,
            band,
            scatter: band,
        }
    }

    /// `expected` within `band` on the mean and `scatter` for each halving:
    /// for an error whose constant depends on where an instant or a reading
    /// falls within the step, another place at each step.
    pub const fn scattered(expected: f64, band: f64, scatter: f64) -> Order {
        Order {
            expected,
            band,
            scatter,
        }
    }
}

/// The steps h, h/2, ..., h/2^(count - 1).
pub fn halvings(h: f64, count: usize) -> Vec<f64> {
    (0..count).map(|k| h / f64::from(1 << k)).collect()
}

/// log2(e_k / e_{k+1}) for each successive pair of errors.
pub fn observed_orders(errors: &[f64]) -> Vec<f64> {
    errors.windows(2).map(|e| (e[0] / e[1]).log2()).collect()
}

/// The table of a study: step, error, ratio to the step before and observed
/// order.
pub fn table(steps: &[f64], errors: &[f64]) -> String {
    // spaced on purpose: the header of the columns of the table.
    let mut s = String::from("h            error        ratio    order\n");
    for (k, (h, e)) in steps.iter().zip(errors).enumerate() {
        if k == 0 {
            s.push_str(&format!("{h:<12.4e} {e:<12.4e}\n"));
        } else {
            let ratio = errors[k - 1] / e;
            s.push_str(&format!(
                "{h:<12.4e} {e:<12.4e} {ratio:<8.3} {:.3}\n",
                ratio.log2()
            ));
        }
    }
    s
}

/// Checks that every halving of `steps` divides `errors` as `order` says,
/// and that the smallest error is far above `floor` (the size of the
/// rounding errors of the quantity, below which a ratio means nothing).
/// Returns the observed orders.
pub fn assert_order(
    what: &str,
    steps: &[f64],
    errors: &[f64],
    order: Order,
    floor: f64,
) -> Vec<f64> {
    assert_eq!(steps.len(), errors.len(), "{what}");
    assert!(steps.len() >= 3, "{what}: h, h/2 and h/4 at least");
    for w in steps.windows(2) {
        assert!(
            (w[0] / w[1] - 2.0).abs() < 1e-12,
            "{what}: the steps must halve: {steps:?}"
        );
    }
    let report = table(steps, errors);
    eprintln!("{what} (expected order {}):\n{report}", order.expected);
    assert!(
        errors.iter().all(|e| e.is_finite() && *e > 0.0),
        "{what}: errors must be finite and positive:\n{report}"
    );
    let smallest = errors.iter().copied().fold(f64::INFINITY, f64::min);
    assert!(
        smallest > 100.0 * floor,
        "{what}: the smallest error {smallest:.3e} is within 100 times the rounding floor \
         {floor:.1e}; take larger steps:\n{report}"
    );
    let orders = observed_orders(errors);
    for (k, p) in orders.iter().enumerate() {
        assert!(
            (p - order.expected).abs() <= order.scatter,
            "{what}: from h = {:.4e} to {:.4e} the observed order is {p:.3}, more than {} from \
             {}:\n{report}",
            steps[k],
            steps[k + 1],
            order.scatter,
            order.expected
        );
    }
    let mean = orders.iter().sum::<f64>() / orders.len() as f64;
    assert!(
        (mean - order.expected).abs() <= order.band,
        "{what}: the mean observed order is {mean:.3}, more than {} from {}:\n{report}",
        order.band,
        order.expected
    );
    orders
}

/// The rows of `run` at the grid points of a run with the step `coarse`:
/// every (coarse / run.h)-th row, from the first.
pub fn at_coarse_points(run: &Run, coarse: f64) -> impl Iterator<Item = (f64, &Vec<f64>)> {
    let every = (coarse / run.h).round() as usize;
    assert!(
        every >= 1 && ((every as f64) * run.h - coarse).abs() < 1e-9 * coarse,
        "{coarse} is not a multiple of the step {}",
        run.h
    );
    run.t
        .iter()
        .zip(&run.rows)
        .step_by(every)
        .map(|(t, r)| (*t, r))
}

/// The largest |value - exact(t)| of the column `col` over the grid points
/// of the step `coarse` from `from` on.
pub fn error_against(
    run: &Run,
    col: usize,
    coarse: f64,
    from: f64,
    exact: impl Fn(f64) -> f64,
) -> f64 {
    at_coarse_points(run, coarse)
        .filter(|(t, _)| *t >= from - 1e-12)
        .map(|(t, r)| (r[col] - exact(t)).abs())
        .fold(0.0, f64::max)
}

/// The largest difference of the column `col` between `run` and
/// `reference` (a run with a smaller step that passes through the same grid
/// points) over the grid points of the step `coarse` from `from` on.
pub fn difference_at_coarse_points(
    run: &Run,
    reference: &Run,
    col: usize,
    coarse: f64,
    from: f64,
) -> f64 {
    let a: Vec<_> = at_coarse_points(run, coarse).collect();
    let b: Vec<_> = at_coarse_points(reference, coarse).collect();
    assert_eq!(a.len(), b.len(), "the runs must end at the same time");
    a.iter()
        .zip(&b)
        .filter(|((t, _), _)| *t >= from - 1e-12)
        .map(|((ta, ra), (tb, rb))| {
            assert!((ta - tb).abs() < 1e-9 * coarse, "{ta} and {tb}");
            (ra[col] - rb[col]).abs()
        })
        .fold(0.0, f64::max)
}

/// The largest absolute value of the column `col`.
pub fn peak(run: &Run, col: usize) -> f64 {
    run.rows.iter().fold(0.0_f64, |m, r| m.max(r[col].abs()))
}
