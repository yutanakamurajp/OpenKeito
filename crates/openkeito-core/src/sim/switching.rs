//! The states of diodes, thyristors and controlled switches: thresholds, the solution
//! that settles the diode states after a switching action, and their events.

use super::parts::peak_magnitudes;
use super::report::push_event;
use super::{DampWatch, Lu, RunStats, SimError, Simulator, Work};
use crate::element::{SignalResponse, Stage, SwitchAction, Tolerance};

/// The thresholds of the diode states from the largest voltage `v` and
/// current `i` of the solution, the `peaks` of the run so far and the
/// condition estimate of the factors (`Simulator::tolerance`).
///
/// The condition estimate enters only the rounding part of the voltage
/// thresholds. An ill-conditioned matrix here comes from a part whose common
/// potential is held only weakly (stray capacitances, ADR 0011 and 0012):
/// its rounding lies in that potential, not in the currents through the
/// diodes, so the current threshold stays 1e-6 of the largest current
/// (ADR 0013).
pub(super) fn tolerance_of(v: f64, i: f64, peaks: (f64, f64), condition: f64) -> Tolerance {
    let rounding = 1e-14 * condition;
    Tolerance {
        voltage: (1e-6 * v.max(peaks.0)).max(1e-12),
        current: (1e-6 * i.max(peaks.1)).max(1e-12),
        rounding: if rounding > 1e-6 { rounding } else { 0.0 },
    }
}

impl Simulator {
    /// The current of the two-state element `e` in the solution `x`.
    #[inline]
    fn conduction_current(&self, e: usize, x: &[f64]) -> f64 {
        self.layout
            .with(e, x, |x| self.elements[e].conduction_current(x))
    }

    /// Largest node voltage and largest current (sources, switches, diodes)
    /// of the solution `x`.
    pub(super) fn magnitudes(&self, x: &[f64]) -> (f64, f64) {
        if self.layout.is_whole() {
            peak_magnitudes(
                &self.voltage_unknowns,
                &self.current_unknowns,
                &self.two_state,
                x,
                |i| self.elements[i].conduction_current(x),
            )
        } else {
            peak_magnitudes(
                &self.voltage_unknowns,
                &self.current_unknowns,
                &self.two_state,
                x,
                |i| self.conduction_current(i, x),
            )
        }
    }

    /// Thresholds below which a diode voltage or current counts as zero:
    /// 1e-6 of the largest voltage and current seen in the run so far, and
    /// for the voltage more when the matrix is badly conditioned (1e-14
    /// times the condition estimate, about the size of the rounding errors);
    /// the current threshold does not grow with it (ADR 0013). Peaks rather than
    /// the present values, because at a commutation every current of the
    /// circuit can be near zero at once. At the slopes of a switching circuit
    /// the thresholds move a decision by far less than a time step. A part of
    /// the circuit held only by blocking resistances, such as the DC side of
    /// a bridge with every diode off, has a potential the equations fix only
    /// weakly; the condition estimate covers it in the voltage threshold,
    /// where it scales the potentials of the terminals of each element
    /// (`Tolerance::voltage_between`), not the largest voltage.
    pub(super) fn tolerance(&self, x: &[f64], lu: &Lu) -> Tolerance {
        let (v, i) = self.magnitudes(x);
        tolerance_of(v, i, self.peaks, lu.condition_estimate())
    }

    /// The error for diode states that do not settle; names the diodes that
    /// changed during the step or contradict the last solution.
    pub(super) fn not_settled(
        &self,
        t0: f64,
        changed: &[bool],
        bad: &[usize],
        resolves: u64,
    ) -> SimError {
        let components = (0..changed.len())
            .filter(|k| changed[*k] || bad.contains(k))
            .map(|k| self.elements[self.diodes[k]].name().to_string())
            .collect();
        SimError::SwitchingNotSettled {
            time_s: t0,
            components,
            resolves,
        }
    }

    /// The states of the diodes: 0 when blocking, otherwise the direction
    /// in which they conduct (`Element::direction`).
    pub(super) fn diode_states(&self) -> Vec<i8> {
        let mut states = Vec::new();
        self.diode_states_into(&mut states);
        states
    }

    /// `diode_states` into a vector that is kept.
    pub(super) fn diode_states_into(&self, states: &mut Vec<i8>) {
        states.clear();
        states.extend(self.diodes.iter().map(|&i| {
            let e = &self.elements[i];
            if e.conducting().unwrap_or(false) {
                e.direction()
            } else {
                0
            }
        }));
    }

    /// Makes every diode state hold just after the grid point `t` at which
    /// a switch changed. The circuit is solved with `probe`, one
    /// backward-Euler step of length 1/alpha that is not kept (states stay as
    /// they are). Backward Euler damps fast modes without changing their
    /// sign, so a current that an opening switch forces into blocking
    /// resistances shows up as the voltage it drives. Contradicted diodes are
    /// changed until none is left: all at once, and after a combination of
    /// states comes back, one at a time (the contradicted diode with the
    /// least index). Leaves in `lu` the factors of the last solution (matrix
    /// with `probe.alpha`; only the parts in which a diode changed are
    /// factorized again); the solution is left in `w.x`.
    pub(super) fn settle(
        &mut self,
        lu: &mut Lu,
        probe: &Stage,
        t: f64,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<(), SimError> {
        let start = self.diode_states();
        let limit = 20 + 2 * self.diodes.len() as u64;
        let mut visited = vec![start.clone()];
        let mut changed = vec![false; self.diodes.len()];
        let mut single = false;
        let mut resolves = 0;
        let t_probe = t + 1.0 / probe.alpha;
        loop {
            self.refresh(lu, probe.alpha, t, stats)?;
            self.solve(lu, probe, t_probe, w, stats)?;
            resolves += 1;
            let tol = self.tolerance(&w.x, lu);
            let bad: Vec<usize> = (0..self.diodes.len())
                .filter(|&k| self.inconsistent(self.diodes[k], &w.x, &tol))
                .collect();
            if bad.is_empty() {
                stats.resolves += resolves;
                stats.max_resolves_per_step = stats.max_resolves_per_step.max(resolves);
                return Ok(());
            }
            if resolves >= limit {
                return Err(self.not_settled(t, &changed, &bad, resolves));
            }
            let flips: Vec<usize> = if single { vec![bad[0]] } else { bad.clone() };
            for &k in &flips {
                self.elements[self.diodes[k]].flip();
                self.touch(self.diodes[k]);
            }
            let mut state = self.diode_states();
            if visited.contains(&state) {
                if single {
                    return Err(self.not_settled(t, &changed, &bad, resolves));
                }
                // The states cycle. From now on change only the first
                // contradicted diode (least-index rule).
                for &k in &flips[1..] {
                    self.elements[self.diodes[k]].flip();
                    self.touch(self.diodes[k]);
                }
                single = true;
                stats.cycle_fallbacks += 1;
                state = self.diode_states();
                if visited.contains(&state) {
                    return Err(self.not_settled(t, &changed, &bad, resolves));
                }
            }
            for (k, (now, before)) in state.iter().zip(&start).enumerate() {
                changed[k] |= now != before;
            }
            changed[bad[0]] = true;
            visited.push(state);
        }
    }

    /// Currents of the diodes just before the present instant
    /// (`Element::last_current`). They do not come from `Work::x`, which
    /// within a step can hold a discarded part or the trial solution of
    /// `settle`.
    pub(super) fn diode_currents(&self) -> Vec<f64> {
        let mut currents = Vec::new();
        self.diode_currents_into(&mut currents);
        currents
    }

    /// `diode_currents` into a vector that is kept.
    pub(super) fn diode_currents_into(&self, currents: &mut Vec<f64>) {
        currents.clear();
        let last = |&i: &usize| self.elements[i].last_current();
        currents.extend(self.diodes.iter().map(last));
    }

    /// Records the diodes whose state differs from `start` as switching
    /// events at time `t`; `current` holds their currents before the change.
    /// A change of direction (a gap that cleared and sparked over the other
    /// way) is an open and a close. An element that `damps_after_closing`
    /// and closed starts the damping of `damping`, from its sparkover
    /// voltage.
    pub(super) fn diode_events(
        &mut self,
        t: f64,
        start: &[i8],
        current: &[f64],
        stats: &mut RunStats,
    ) {
        let end = self.diode_states();
        for (k, (&now, &before)) in end.iter().zip(start).enumerate() {
            if now == before {
                continue;
            }
            let e = &self.elements[self.diodes[k]];
            if before != 0 {
                push_event(stats, t, e.name(), SwitchAction::Open(current[k]));
            }
            if now != 0 {
                push_event(stats, t, e.name(), SwitchAction::Close);
                if e.damps_after_closing() {
                    // The fall is followed from the sparkover voltage: the
                    // settled solution is a trial solution at the end of a
                    // step, whose voltage depends on the method.
                    self.damp_until = self.damp_until.max(t + self.h);
                    let i = self.diodes[k];
                    let v = e.sparkover_voltage();
                    // The solution at t = 0+ is taken over the whole
                    // circuit also when the parts take their own steps.
                    if let Some(p) = self.layout.part_of(i) {
                        self.damp_part(p, t + self.h);
                    }
                    self.damp_watch.retain(|w| w.element != i);
                    self.damp_watch.push(DampWatch {
                        element: i,
                        last: v,
                        extensions: 0,
                    });
                }
            }
        }
    }

    /// Hands the control signals to the elements that read them, at the
    /// grid point `t`. Returns whether an element switched (recorded as an
    /// event), whether a value that an element holds over the step changed,
    /// and whether such a value changed a stamp (`SignalResponse::Restamped`;
    /// then the value is also counted as changed).
    pub(super) fn read_signals(&mut self, t: f64, stats: &mut RunStats) -> (bool, bool, bool) {
        let (mut switched, mut value_changed, mut restamped) = (false, false, false);
        for k in 0..self.signal_readers.len() {
            let i = self.signal_readers[k];
            let e = &mut self.elements[i];
            match e.read_signals(&self.controls.values) {
                SignalResponse::Unchanged => {}
                SignalResponse::ValueChanged => value_changed = true,
                SignalResponse::Restamped => {
                    value_changed = true;
                    restamped = true;
                    self.touch(i);
                }
                // The diode states are settled: see `SignalResponse::Fired`.
                SignalResponse::Fired => {
                    switched = true;
                    self.acted_in(i);
                }
                SignalResponse::Switched(action) => {
                    switched = true;
                    let name = e.name().to_string();
                    push_event(stats, t, &name, action);
                    self.touch(i);
                }
            }
        }
        (switched, value_changed, restamped)
    }
}

#[cfg(test)]
mod tests {
    use super::tolerance_of;

    #[test]
    fn a_well_conditioned_matrix_keeps_the_thresholds_of_the_run() {
        // At a condition estimate up to 1e8 the thresholds are 1e-6 of the
        // peaks, as before #309, and there is no rounding part.
        for condition in [1.0, 4.0e5, 1e8] {
            let t = tolerance_of(80.0, 3.0, (100.0, 2.0), condition);
            assert_eq!(t.voltage, 1e-6 * 100.0);
            assert_eq!(t.current, 1e-6 * 3.0);
            assert_eq!(t.rounding, 0.0);
        }
        // Above it, the thresholds keep 1e-6 of the peaks; the rounding part
        // goes to the potentials of each element (ADR 0011). The current
        // threshold does not grow with the condition estimate (#313, ADR
        // 0013).
        let t = tolerance_of(80.0, 3.0, (100.0, 2.0), 1e11);
        assert_eq!(t.voltage, 1e-6 * 100.0);
        assert_eq!(t.current, 1e-6 * 3.0);
        assert_eq!(t.rounding, 1e-3);
        // A circuit at rest has no peaks yet.
        let t = tolerance_of(0.0, 0.0, (0.0, 0.0), 1.0);
        assert_eq!((t.voltage, t.current), (1e-12, 1e-12));
    }
}
