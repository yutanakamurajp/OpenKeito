//! Watching the output columns for a growth that does not stop (W223).
//!
//! A run whose values grow without bound stops with E201 once they are no
//! longer finite, but a growth that is still finite at the end of the run
//! leaves a completed run with meaningless values. The rows are split into
//! `WINDOWS` windows of equal length, and a column is reported when the
//! largest value doubles at least from window to window over the last
//! `RISING` + 1 windows and the largest |value| of the last window is above
//! `RATIO` times that of the first window (before the rise) in which the
//! column is not 0: a growth that is still on at the end and has grown by
//! that much since the column started. Comparing with the first window
//! that is not 0 (rather than the largest before the rise) reports a growth
//! of 2 to 6 times per window too, which takes the whole run to get 1e3
//! above the largest early value, and still passes over a column that is 0
//! until an action. Beats of an undamped circuit, the fronts of waves and
//! an action late in the run (its window may be far above the ones before,
//! but the next windows do not keep doubling) are not reported. The status
//! of the run does not change.
//!
//! 0 is twice 0, so a column that is 0 until the last windows passes the
//! doubling without having grown (#341): at least `NONZERO` of the windows
//! compared must not be 0, which leaves two doublings of a value. The price:
//! a divergence of a column that is exactly 0 until the last tenth of the
//! run is not reported, however fast; one that starts from 0 before that is.

/// The windows the rows are split into.
const WINDOWS: usize = 20;
/// The last windows over which the largest value must keep doubling.
const RISING: usize = 4;
/// How many of these `RISING` + 1 windows must not be 0.
const NONZERO: usize = 3;
/// How far the last window must be above the first window that is not 0.
const RATIO: f64 = 1e3;
/// The factor by which the largest value must grow from window to window.
const STEP: f64 = 2.0;

/// The largest |value| of every column in every window.
pub(in crate::sim) struct Growth {
    rows: u64,
    seen: u64,
    columns: usize,
    largest: Vec<f64>,
}

impl Growth {
    /// For `rows` rows (the first one at t = 0 included) of `columns`
    /// columns.
    pub(in crate::sim) fn new(rows: u64, columns: usize) -> Self {
        Self {
            rows,
            seen: 0,
            columns,
            largest: vec![0.0; WINDOWS * columns],
        }
    }

    /// Takes the next row.
    pub(in crate::sim) fn note(&mut self, row: &[f64]) {
        if self.columns == 0 || self.rows == 0 {
            return;
        }
        let window = ((self.seen.min(self.rows - 1) * WINDOWS as u64) / self.rows) as usize;
        self.seen += 1;
        let largest = &mut self.largest[window * self.columns..(window + 1) * self.columns];
        for (m, v) in largest.iter_mut().zip(row) {
            let a = v.abs();
            // A value that is not finite stops the run on its own (E201).
            if a > *m {
                *m = a;
            }
        }
    }

    /// The columns whose values were still growing at the end, with the
    /// ratio of the last window to the first window that is not 0.
    pub(in crate::sim) fn growing(&self) -> Vec<(usize, f64)> {
        // Too few rows for the windows to mean anything.
        if self.seen < 2 * WINDOWS as u64 {
            return Vec::new();
        }
        let at = |window: usize, c: usize| self.largest[window * self.columns + c];
        let first_rising = WINDOWS - RISING;
        (0..self.columns)
            .filter_map(|c| {
                let before = (0..first_rising)
                    .map(|k| at(k, c))
                    .find(|v| *v > 0.0)
                    .unwrap_or(0.0);
                let last = at(WINDOWS - 1, c);
                let rising =
                    (first_rising - 1..WINDOWS - 1).all(|k| at(k + 1, c) >= STEP * at(k, c));
                let nonzero = (first_rising - 1..WINDOWS)
                    .filter(|&k| at(k, c) > 0.0)
                    .count();
                (rising && nonzero >= NONZERO && last > RATIO * before).then(|| {
                    let ratio = if before > 0.0 {
                        last / before
                    } else {
                        f64::INFINITY
                    };
                    (c, ratio)
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch(rows: u64, value: impl Fn(u64) -> f64) -> Vec<(usize, f64)> {
        let mut g = Growth::new(rows, 1);
        for k in 0..rows {
            g.note(&[value(k)]);
        }
        g.growing()
    }

    #[test]
    fn a_growth_that_is_still_on_at_the_end_is_reported() {
        // 1.001 per row over 100 001 rows: a factor of 1.5e2 per window of
        // 5000 rows.
        let found = watch(100_001, |k| 1.001_f64.powi(k as i32) * (k as f64).sin());
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].1 > 1e3, "{found:?}");
        // From a value that is 0 before it starts.
        let found = watch(10_001, |k| {
            if k < 8100 {
                0.0
            } else {
                1.01_f64.powi(k as i32 - 8100)
            }
        });
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].1.is_infinite());
    }

    #[test]
    fn a_growth_of_a_few_times_per_window_is_reported() {
        // 3 times per window of 500 rows (1e9 over the run): the last window
        // is only 81 times the largest before the rise.
        let found = watch(10_001, |k| {
            3f64.powf(k as f64 / 500.0) * (k as f64 * 0.3).sin()
        });
        assert_eq!(found.len(), 1, "{found:?}");
        // A large first transient, then a growth of 2.5 per window from a
        // small value: 1e3 above the first window only at the end.
        let found = watch(10_001, |k| {
            if k < 500 {
                1.0
            } else {
                1e-6 * 2.5f64.powf(k as f64 / 500.0)
            }
        });
        assert_eq!(found.len(), 0, "{found:?}");
    }

    #[test]
    fn beats_fronts_and_late_actions_are_not() {
        // A beat of an undamped circuit.
        assert!(watch(100_001, |k| (k as f64 * 0.01).sin()
            * (k as f64 * 1e-4).sin())
        .is_empty());
        // A value that is 0 until 90 % of the run and then constant, and one
        // that rises to a new level at 85 % and settles there.
        assert!(watch(10_001, |k| if k < 9000 { 0.0 } else { 5.0 }).is_empty());
        assert!(watch(10_001, |k| if k < 8500 {
            1e-6
        } else {
            1e3 * (1.0 - (-((k - 8500) as f64) / 50.0).exp())
        })
        .is_empty());
        // A slow growth: a factor of 10 over the run.
        assert!(watch(10_001, |k| 10f64.powf(k as f64 / 10_000.0)).is_empty());
        // Too few rows.
        assert!(watch(30, |k| 10f64.powi(k as i32)).is_empty());
    }

    #[test]
    fn a_step_or_a_straight_line_from_0_in_the_last_windows_is_not() {
        // A step is constant from its first row and a straight line grows
        // evenly: neither doubles again and again, wherever it starts (#341).
        for percent in 75..100 {
            let start = percent * 100;
            let step = watch(10_001, |k| if k < start { 0.0 } else { 100.0 });
            assert!(step.is_empty(), "step at {percent} %: {step:?}");
            let line = watch(10_001, |k| k.saturating_sub(start) as f64);
            assert!(line.is_empty(), "line from {percent} %: {line:?}");
        }
    }

    #[test]
    fn a_divergence_from_0_is_reported_up_to_the_last_tenth() {
        // 10 times per window of 500 rows. From 86 or 89 % it is in three
        // windows, two doublings; from 91 % on it is in two or one, too few
        // to tell it from an action (the limit that `NONZERO` accepts).
        let from = |start: u64| {
            watch(10_001, |k| {
                if k < start {
                    0.0
                } else {
                    10f64.powf((k - start) as f64 / 500.0)
                }
            })
        };
        for start in [7600, 8100, 8600, 8900] {
            assert_eq!(from(start).len(), 1, "from row {start}");
        }
        for start in [9100, 9600] {
            assert!(from(start).is_empty(), "from row {start}");
        }
    }
}
