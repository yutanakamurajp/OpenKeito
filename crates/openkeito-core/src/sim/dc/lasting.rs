//! Whether the voltages of the dc solution last while the converters draw
//! constant powers, and the second search for a start where the iteration of
//! `sim/dc.rs` finds none (ADR 0045). Whether they last is judged with the
//! inductances of the dc side as short circuits.
//!
//! Constant powers give a circuit steady states at several voltages. Only one
//! that comes back after a small disturbance is a start. The iteration from the
//! rated voltages usually ends there, but not always, and now and then it ends
//! nowhere (E206). Then, and only then, the powers are raised from 0, where the
//! circuit has one steady state. A start that the iteration does find is never
//! moved: warnings tell of one that does not last (W299) or that is far above
//! the range of a converter (W298).

use super::{DcStart, Equation, Phasors, Settled, SAME_POINT};
use crate::element::{volt, DcSide, DcState};
use crate::linalg::Stamp;
use crate::sim::{RunStats, Simulator};
use crate::sums;
use openkeito_model::Diagnostic;

/// A dc voltage of a converter above this many times its limit is above its
/// range. The limit is its rated dc voltage or, where that is higher, the
/// voltage that the voltage sources give it without the powers and the current
/// sources: sources in series, or a rated voltage left out below that of the dc
/// side. A converter works a few tens of percent around its dc voltage.
const HIGHEST_DC_VOLTAGE: f64 = 2.0;

/// The smallest step of the powers on the way from none to all of them, as a
/// part of them.
const LEAST_POWER_STEP: f64 = 1.0 / 32.0;

/// Halvings of the logarithm of the time constant that W299 reports: from the
/// time step to the end of the run, to better than 1 % of it over 15 decades.
const TIME_CONSTANT_HALVINGS: usize = 12;

/// Adds a row to the Cholesky factor `l` of the symmetric part of `m`, from the rows
/// and columns up to it; false where that part is not positive definite.
fn next_row(l: &mut Vec<Vec<f64>>, m: &[Vec<f64>]) -> bool {
    let i = l.len();
    let mut row = vec![0.0; i + 1];
    for j in 0..=i {
        let other = l.get(j).unwrap_or(&row);
        let sum: f64 = (0..j).map(|k| row[k] * other[k]).sum();
        let rest = 0.5 * (m[i][j] + m[j][i]) - sum;
        if i > j {
            row[j] = rest / other[j];
        } else if rest > 0.0 {
            row[i] = rest.sqrt();
        } else {
            return false;
        }
    }
    l.push(row);
    true
}

impl Simulator {
    /// The dc sides of the converters in the dc part, each with its element and
    /// with the unknowns of the run as its nodes.
    fn dc_sides(&self) -> Vec<(usize, DcSide)> {
        (0..self.elements.len())
            .filter(|&i| self.dc_part[i])
            .filter_map(|i| {
                let side = self.elements[i].dc_side()?;
                let [a, b] = [side.a, side.b].map(|n| n.map(|k| self.layout.unknown(i, k)));
                Some((i, DcSide { a, b, ..side }))
            })
            .collect()
    }

    /// The parts of their values that the converters and the current sources
    /// give in the dc solution.
    fn set_dc_shares(&mut self, powers: f64, currents: f64) {
        for (e, _) in (self.elements.iter_mut().zip(&self.dc_part)).filter(|e| *e.1) {
            let part = e.dc_side().map_or(currents, |_| powers);
            if let Some(share) = e.dc_share() {
                *share = part;
            }
        }
    }

    fn set_dc_states(&mut self, states: &[DcState]) {
        for (e, state) in self.elements.iter_mut().zip(states) {
            e.set_dc_state(state);
        }
    }

    /// The dc side with the largest voltage in `x` over its limit, that voltage
    /// and the limit, where it is above the range (`HIGHEST_DC_VOLTAGE`).
    fn dc_above_range(&self, x: &[f64], limits: &[f64]) -> Option<(usize, f64, f64)> {
        (self.dc_sides().iter().zip(limits))
            .map(|((i, side), &limit)| (*i, volt(x, side.a) - volt(x, side.b), limit))
            .filter(|(_, v, limit)| *v > HIGHEST_DC_VOLTAGE * limit)
            .max_by(|a, b| (a.1 / a.2).total_cmp(&(b.1 / b.2)))
    }

    /// The voltages of the dc sides without the powers of the converters, with the
    /// part `currents` of the current sources. The elements keep the states of that
    /// solution and the shares.
    fn dc_unloaded(
        &mut self,
        currents: f64,
        ac: &Phasors,
        stats: &mut RunStats,
    ) -> Option<Vec<f64>> {
        self.set_dc_shares(0.0, currents);
        let warnings = stats.warnings.len();
        let found = self.dc_attempt(DcStart::Origin, None, ac, stats);
        stats.warnings.truncate(warnings);
        let x = found.ok()?.solution.x;
        let sides = self.dc_sides();
        let across = |(_, s): &(usize, DcSide)| volt(&x, s.a) - volt(&x, s.b);
        Some(sides.iter().map(across).collect())
    }

    /// The limits of the dc voltages (`HIGHEST_DC_VOLTAGE`), with the voltages
    /// `unloaded` that the voltage sources give.
    fn dc_limits(&self, unloaded: Option<Vec<f64>>) -> Vec<f64> {
        let given = |k: usize| unloaded.as_ref().map_or(0.0, |v| v[k]);
        (self.dc_sides().iter().enumerate())
            .map(|(k, (_, side))| side.rated_v.max(given(k)))
            .collect()
    }

    /// The second search for a dc solution, where the iteration of `dc_settled`
    /// found none: the powers of the converters rise from 0 together,
    /// every step from the states of the one before. `None` where a solution on
    /// the way does not last within the range of the dc voltages, and beside a
    /// dependent source, with which the matrix is not symmetric and the look at
    /// whether a solution lasts does not hold.
    ///
    /// Without powers the voltages are the highest that the sources give, and a
    /// power drawn lowers them: from there the first solution met is the
    /// highest one, which lasts.
    pub(super) fn dc_search(&mut self, ac: &Phasors, stats: &mut RunStats) -> Option<Settled> {
        let sides = self.dc_sides();
        if self.dc_beside_dependent_source() || sides.iter().all(|(_, s)| s.power_w == 0.0) {
            return None;
        }
        let unloaded = self.dc_unloaded(0.0, ac, stats);
        let limits = self.dc_limits(unloaded);
        self.dc_unloaded(1.0, ac, stats)?;
        let warnings = stats.warnings.len();
        let mut states: Vec<DcState> = self.elements.iter().map(|e| e.dc_state()).collect();
        let (mut at, mut step) = (0.0, 1.0);
        while step >= LEAST_POWER_STEP {
            let to = f64::min(at + step, 1.0);
            self.set_dc_shares(to, 1.0);
            stats.warnings.truncate(warnings);
            let mut settled = self.dc_attempt(DcStart::Near, None, ac, stats).ok();
            if to >= 1.0 {
                settled = settled.map(|s| self.leave_steeper(s, ac, stats));
            }
            let settled = settled.filter(|s| {
                self.dc_above_range(&s.solution.x, &limits).is_none()
                    && self.dc_lasts(&s.solution.x, 0.0, ac, stats)
            });
            if settled.is_some() && to >= 1.0 {
                return settled;
            } else if settled.is_some() {
                states = self.elements.iter().map(|e| e.dc_state()).collect();
                at = to;
                step *= 2.0;
            } else {
                step /= 2.0;
                self.set_dc_states(&states);
            }
        }
        stats.warnings.truncate(warnings);
        None
    }

    /// The attempts at the dc solution once more, from the states `states`, with points of
    /// the path as wide as `SAME_POINT`: where a path has ended without a solution and
    /// `dc_search` found none either.
    ///
    /// A wide point can take in a breakpoint at which there is no solution. A converter
    /// that draws power is a negative conductance, and with it the solutions of the two
    /// segments can point at each other. So a start found in this way has to last also
    /// with every element at a breakpoint in the flatter segment. Beside a dependent
    /// source that look does not hold, and nothing is tried.
    pub(super) fn dc_again(
        &mut self,
        states: &[DcState],
        ac: &Phasors,
        stats: &mut RunStats,
    ) -> Option<Settled> {
        if !ac.path_ended.get() || self.dc_beside_dependent_source() {
            return None;
        }
        // `dc_search` leaves the shares of its last step.
        self.set_dc_shares(1.0, 1.0);
        self.set_dc_states(states);
        ac.same_point.set(SAME_POINT);
        let warnings = stats.warnings.len();
        if let Ok(found) = self.dc_settled(ac, stats) {
            let found = self.leave_steeper(found, ac, stats);
            if self.dc_lasts_when_flatter(&found.solution.x, ac, stats) {
                return Some(found);
            }
        }
        stats.warnings.truncate(warnings);
        None
    }

    /// `dc_lasts` with every element at a breakpoint of the path put into the flatter of
    /// the two segments.
    fn dc_lasts_when_flatter(&mut self, x: &[f64], ac: &Phasors, stats: &mut RunStats) -> bool {
        let Ok(shape) = self.dc_shape(ac) else {
            return false;
        };
        let widths = self.path_widths(x, &shape, ac);
        let states: Vec<DcState> = self.elements.iter().map(|e| e.dc_state()).collect();
        for i in (0..self.elements.len()).filter(|&i| self.dc_part[i]) {
            let Some(e) = self.elements[i].segmented_mut() else {
                continue;
            };
            let v = self.layout.with(i, x, |x| e.branch_voltage(x));
            let width = shape.set_of(i).map_or(0.0, |set| widths[set]);
            if let Some(next) = e.curve().flatter_beside(e.segment(), v, width) {
                e.set_segment(next);
            }
        }
        let lasts = self.dc_lasts(x, 0.0, ac, stats);
        self.set_dc_states(&states);
        lasts
    }

    /// Whether every small disturbance of the dc solution `x` grows more slowly
    /// than exp(`rate` t); with a rate of 0, whether the voltages come back.
    fn dc_lasts(&mut self, x: &[f64], rate: f64, ac: &Phasors, stats: &mut RunStats) -> bool {
        self.dc_margins(x, rate, true, ac, stats).is_some()
    }

    /// What the circuit leaves over for the converters that draw power, a matrix
    /// over them in the order of `dc_drawing`; `None` where it cannot be solved.
    ///
    /// The capacitors take the current that the conductances do not carry, so a
    /// small disturbance v of the solution `x` moves as C dv/dt = -M v, where a
    /// converter that draws the constant power P at the voltage V adds the
    /// conductance -P/V^2 to M. It grows more slowly than exp(rate t) where
    /// M + rate C is positive definite, with a rate of 0 whatever the
    /// capacitances. Without those converters M + rate C is positive definite,
    /// so with them it is where I - S Z S is, with the resistances Z that the
    /// rest shows at their nodes and S = diag(sqrt(P)/V): one converter lasts
    /// below V^2/P. The inductors are short circuits in it: an oscillation of an
    /// inductor with a capacitor that a converter feeds is not seen.
    ///
    /// `lasting`: `None` also where the matrix is not positive definite, without
    /// the columns after the one that shows it.
    fn dc_margins(
        &mut self,
        x: &[f64],
        rate: f64,
        lasting: bool,
        ac: &Phasors,
        stats: &mut RunStats,
    ) -> Option<Vec<Vec<f64>>> {
        let loads = self.dc_drawing();
        if loads.is_empty() {
            return Some(Vec::new());
        }
        let shape = self.dc_shape(ac).ok()?;
        let size = shape.at_rest.len();
        let mut touched = vec![false; size];
        let give = |sim: &mut Simulator, k: usize, part: f64| {
            let share = sim.elements[loads[k].0].dc_share();
            share.map_or(1.0, |share| std::mem::replace(share, part))
        };
        let shares: Vec<f64> = (0..loads.len()).map(|k| give(self, k, 0.0)).collect();
        let Equation {
            mut matrix,
            islands,
            sums,
            ..
        } = self.dc_entries(&shape.inductors, &shape.at_rest, &mut touched);
        for (k, &share) in shares.iter().enumerate() {
            give(self, k, share);
        }
        let sets_of = sums::sets_of(&sums, size);
        let mut replaced = vec![false; size];
        (sums.iter().map(|s| s.row))
            .chain(islands.iter().map(|i| i.row))
            .for_each(|row| replaced[row] = true);
        if rate > 0.0 {
            let mut joined = vec![false; size];
            let mut added = Vec::new();
            for (i, e) in self.elements.iter().enumerate() {
                let Some((a, b, c)) = e.dc_open().filter(|_| self.dc_part[i]) else {
                    continue;
                };
                let [a, b] = [a, b].map(|n| n.map(|k| self.layout.unknown(i, k)));
                for (row, col, g) in [(a, a, c), (a, b, -c), (b, b, c), (b, a, -c)] {
                    let (Some(row), Some(col)) = (row, col) else {
                        continue;
                    };
                    joined[row] = true;
                    let own = (!replaced[row]).then_some(row);
                    let rows = own
                        .into_iter()
                        .chain(sets_of[row].iter().map(|&k| sums[k].row));
                    added.extend(rows.map(|r| (r, col, rate * g)));
                }
            }
            // The equation of a node that only capacitors reach is v = 0.
            (matrix.entries).retain(|&(row, ..)| touched[row] || !joined[row]);
            matrix.entries.extend(added);
        }
        let add = |m: &mut dyn Stamp| {
            for &(row, col, value) in &matrix.entries {
                m.add(row, col, value);
            }
        };
        let solver = self.dc_solver(&matrix, size, ac);
        let lu = solver.factor_unique(add, &mut None).ok()?;
        stats.factorizations += 1;
        let root = |(k, (_, side)): (usize, &(usize, DcSide))| {
            (shares[k] * side.power_w).sqrt() / (volt(x, side.a) - volt(x, side.b))
        };
        let roots: Vec<f64> = loads.iter().enumerate().map(root).collect();
        let mut margins = vec![vec![0.0; loads.len()]; loads.len()];
        let mut factor = Vec::new();
        for (k, (_, side)) in loads.iter().enumerate() {
            let mut unit = vec![0.0; size];
            for (node, current) in [(side.a, 1.0), (side.b, -1.0)] {
                if let Some(u) = node {
                    unit[u] = current;
                }
            }
            let into = |nodes: &[usize]| nodes.iter().map(|&u| unit[u]).sum::<f64>();
            let mut rows: Vec<(usize, f64)> =
                sums.iter().map(|s| (s.row, into(&s.nodes))).collect();
            for island in &islands {
                // The equation of its charge: no conductance carries a current
                // out of it, only the capacitors as they charge.
                let current = into(&island.nodes);
                if current != 0.0 && rate == 0.0 {
                    return None;
                }
                rows.push((
                    island.row,
                    if current == 0.0 { 0.0 } else { current / rate },
                ));
            }
            rows.into_iter().for_each(|(row, value)| unit[row] = value);
            let mut y = vec![0.0; size];
            lu.solve(&unit, &mut y);
            stats.solves += 1;
            for (j, (_, other)) in loads.iter().enumerate() {
                let v = volt(&y, other.a) - volt(&y, other.b);
                margins[j][k] = f64::from(u8::from(j == k)) - roots[j] * v * roots[k];
            }
            if lasting && !next_row(&mut factor, &margins) {
                return None;
            }
        }
        Some(margins)
    }

    /// The dc sides that draw power in the dc solution.
    fn dc_drawing(&mut self) -> Vec<(usize, DcSide)> {
        let mut sides = self.dc_sides();
        sides.retain(|(i, side)| {
            side.power_w > 0.0
                && self.elements[*i]
                    .dc_share()
                    .is_some_and(|share| *share > 0.0)
        });
        sides
    }

    /// W298 and W299 for a start from the dc solution `x`, whose states the
    /// elements have and keep.
    pub(super) fn dc_start_warnings(&mut self, x: &[f64], ac: &Phasors, stats: &mut RunStats) {
        let dependent = self.dc_beside_dependent_source();
        let name = |sim: &Simulator, i: usize| {
            let name = sim.elements[i].name();
            name.trim_end_matches(".dc").to_string()
        };
        if self.dc_above_range(x, &self.dc_limits(None)).is_some() {
            let states: Vec<DcState> = self.elements.iter().map(|e| e.dc_state()).collect();
            let unloaded = self.dc_unloaded(0.0, ac, stats);
            self.set_dc_shares(1.0, 1.0);
            self.set_dc_states(&states);
            // The voltage that a dependent source gives without a power can be
            // that of a current through leakage alone.
            let unloaded = unloaded.filter(|_| !dependent);
            let limits = self.dc_limits(unloaded);
            if let Some((i, v, limit)) = self.dc_above_range(x, &limits) {
                stats.warnings.push(Diagnostic::warning(
                    "W298",
                    "simulation.initialization",
                    format!(
                        "\"{}\" starts at a dc voltage of {v:e} V, {:.3} times the {limit:e} V \
                         that it is rated for or that the voltage sources give it: the dc side \
                         has no load for the power fed into it",
                        name(self, i),
                        v / limit
                    ),
                    "Lower the power that the converters and the current sources feed in, add a \
                     load, or let a source take the power back (no diode in its way). Where that is the \
                     voltage you mean, write it as dc_voltage_kv.",
                ));
            }
        }
        if dependent {
            return;
        }
        let run_s = self.steps as f64 * self.h;
        // Every column: the least of the diagonal is named below.
        let margins = self.dc_margins(x, 1.0 / run_s, false, ac, stats);
        let mut factor = Vec::new();
        if (margins.as_ref()).is_some_and(|m| m.iter().all(|_| next_row(&mut factor, m))) {
            return;
        }
        let margin = |k: usize| margins.as_ref().map_or(0.0, |m| m[k][k]);
        let loads = self.dc_drawing();
        let weakest = (0..loads.len()).min_by(|&a, &b| margin(a).total_cmp(&margin(b)));
        let Some((i, side)) = weakest.map(|k| loads[k]) else {
            return;
        };
        let (mut short, mut long) = (self.h, run_s);
        for _ in 0..TIME_CONSTANT_HALVINGS {
            let middle = (short * long).sqrt();
            if self.dc_lasts(x, 1.0 / middle, ac, stats) {
                short = middle;
            } else {
                long = middle;
            }
        }
        // No time from a step on was long enough.
        let time = if short == self.h {
            "less than a time step".to_string()
        } else {
            format!("about {long:.2e} s")
        };
        stats.warnings.push(Diagnostic::warning(
            "W299",
            "simulation.initialization",
            format!(
                "while the converters draw constant powers, the dc voltages of the start do not \
                 last: a disturbance grows by a factor of e in {time}, and the run \
                 is {run_s:.2e} s long (\"{}\", with the least margin, starts at {:e} V)",
                name(self, i),
                volt(x, side.a) - volt(x, side.b)
            ),
            "Where a control holds the dc voltage through the power of a converter, the start \
             can last all the same: the run shows it. Otherwise lower the powers of the \
             converters, or the resistances between them and the sources.",
        ));
    }

    /// W228 for a start `x` that `dc_search` found.
    pub(super) fn dc_search_warning(&self, x: &[f64]) -> Option<Diagnostic> {
        let of = |(i, side): &(usize, DcSide)| {
            let v = volt(x, side.a) - volt(x, side.b);
            (*i, v, v / side.rated_v)
        };
        let far = |r: f64| r.ln().abs();
        let sides = self.dc_sides();
        let (i, v, ratio) = (sides.iter().map(of)).max_by(|a, b| far(a.2).total_cmp(&far(b.2)))?;
        Some(Diagnostic::warning(
            "W228",
            "simulation.initialization",
            format!(
                "the dc solution from the rated dc voltages did not settle, and a second search, \
                 which raises the powers of the converters from 0, found the start: \"{}\", the \
                 farthest from its rated dc voltage, starts at {v:e} V, {ratio:.3} times it",
                self.elements[i].name().trim_end_matches(".dc")
            ),
            "Without the inductances of the dc side, these voltages last while the converters draw \
             constant powers. With them they can oscillate and leave the start, which is not \
             looked at here: for one converter of power P at the voltage V with the capacitor C, \
             behind a resistance R and an inductance L, where R/L < P/(C V^2). The circuit can \
             also have other steady states. So look in the run whether the dc voltages stay, and \
             whether they are the ones you mean. Powers near the most that the sources can give \
             are the usual reason for this warning.",
        ))
    }
}
