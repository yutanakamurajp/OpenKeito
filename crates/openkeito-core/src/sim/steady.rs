//! The steady state a run starts from, and the comparison of the run with
//! it.
//!
//! The steady state is the phasor solution at the frequency of the sine
//! sources plus, from format 0.16 on, the dc solution of the dc part
//! (`model::dc_part`): the sources with a constant value at t = 0 and the
//! dc sides of the converters, which draw the power their sources deliver
//! in the phasor solution. On a linear network the sum is exact; the
//! elements whose operating point follows from the solution (segments of a
//! characteristic, diodes, the constant power of a converter) are iterated
//! in the dc solution (`sim/dc.rs`).

use std::collections::HashMap;

use crate::clock::Stopwatch;

use openkeito_model::Diagnostic;

use super::dc::{DcSet, LEAST_BESIDE_CAPACITORS};
use super::{PhasorValue, Probe, RunStats, SimError, Simulator, SteadyStateReport};
use crate::linalg::{Complex64, Solver, Stamp};
use crate::netlist::Term;

/// Records which rows and columns a stamp touches, and passes it on.
struct TrackStamp<'a> {
    inner: Option<&'a mut dyn Stamp<f64>>,
    touched: &'a mut [bool],
}

impl Stamp<f64> for TrackStamp<'_> {
    fn add(&mut self, row: usize, col: usize, value: f64) {
        self.touched[row] = true;
        self.touched[col] = true;
        if let Some(inner) = self.inner.as_mut() {
            inner.add(row, col, value);
        }
    }
}

/// A relative departure from the steady state above this means the time
/// step is too large for the frequency (or the steady state is wrong).
const DEVIATION_WARNING: f64 = 1e-3;

/// Largest number of phasor solutions for the elements whose current is no
/// linear function of their voltages. The error shrinks by a factor below 1
/// per solution, which tends to 1 at the largest power the network can
/// bring to a load; 500 solutions cost less than some hundred time steps.
const MAX_PHASOR_SOLUTIONS: u64 = 500;

/// Steady state of the run and the comparison with it.
pub(super) struct Steady {
    omega: f64,
    /// Phasor of every unknown.
    x: Vec<Complex64>,
    /// The dc solution of every unknown (format 0.16 on), when the model
    /// has a dc part.
    dc: Option<Vec<f64>>,
    /// The node voltages of the dc part, compared with their dc values:
    /// every connected set for itself, as the voltage of a circuit says
    /// nothing about another one.
    dc_sets: Vec<DcVoltages>,
    /// Phasor of every output column; `None` for signals.
    probes: Vec<Option<Complex64>>,
    /// Output columns that are currents the phasor solution determines.
    current_columns: Vec<usize>,
    /// The node voltages the phasor solution determines: those of the nodes
    /// that an included element holds. A node only excluded components (or
    /// the dc side of a converter) are at is left at 0 by the phasor solution
    /// and starts from its own initial value, so it is not compared.
    voltage_unknowns: Vec<usize>,
    voltage_amplitude: f64,
    current_amplitude: f64,
    /// False from the first switching action on: the circuit has left the
    /// steady state.
    pub active: bool,
    /// The time at which a source leaves the steady state without an action
    /// (`Element::steady_until`).
    until: f64,
    checked_until: f64,
    max_dv: f64,
    max_di: f64,
    /// The phasor solutions the steady state took.
    solutions: u64,
}

/// The node voltages of a connected set of the dc part.
struct DcVoltages {
    unknowns: Vec<usize>,
    /// What their departure is relative to: the largest dc value or amplitude
    /// of the sine among them (at least `DcSet::least_amplitude`, and
    /// `LEAST_BESIDE_CAPACITORS` of what capacitors join to them).
    amplitude: f64,
    max_dv: f64,
}

impl Steady {
    /// Compares the solution at time t with the steady state.
    pub(super) fn check(&mut self, t: f64, x: &[f64], row: &[f64]) {
        if !self.active || t > self.until {
            return;
        }
        let (c, s) = ((self.omega * t).cos(), (self.omega * t).sin());
        let at = |p: Complex64| std::f64::consts::SQRT_2 * (p.re * c - p.im * s);
        for &i in &self.voltage_unknowns {
            self.max_dv = self.max_dv.max((x[i] - at(self.x[i])).abs());
        }
        if let Some(dc) = &self.dc {
            for set in &mut self.dc_sets {
                for &i in &set.unknowns {
                    set.max_dv = set.max_dv.max((x[i] - at(self.x[i]) - dc[i]).abs());
                }
            }
        }
        for &k in &self.current_columns {
            if let Some(p) = self.probes[k] {
                self.max_di = self.max_di.max((row[k] - at(p)).abs());
            }
        }
        self.checked_until = t;
    }
}

impl Simulator {
    /// Solves the phasor equations at `frequency_hz` (none without sine
    /// sources) and the dc part, sets every state to its value at t = 0 and
    /// returns the steady state to compare with.
    pub(super) fn steady_state(
        &mut self,
        frequency: Option<f64>,
        stats: &mut RunStats,
    ) -> Result<Steady, SimError> {
        let started = Stopwatch::start();
        let frequency_hz = frequency.unwrap_or(0.0);
        let omega = 2.0 * std::f64::consts::PI * frequency_hz;
        let n = self.labels.len();
        let singular = |k: usize| SimError::PhasorSingular {
            frequency_hz,
            unknown: self.labels[k].clone(),
        };
        // The steady state joins the parts through the lines: one matrix
        // for the whole circuit. Without a sine source (a dc part only), the
        // phasor solution is zero.
        let no_phasor = vec![true; self.elements.len()];
        let elements = &self.elements;
        let excluded = if frequency.is_some() {
            &self.steady_state_excluded
        } else {
            &no_phasor
        };
        let layout = &self.layout;
        if let Some(k) = elements
            .iter()
            .enumerate()
            .filter(|(i, _)| !excluded[*i])
            .find_map(|(i, e)| e.phasor_singular(omega).map(|k| layout.unknown(i, k)))
        {
            return Err(singular(k));
        }
        let mut touched = vec![false; n];
        let is_sparse = self.linear_solver.is_sparse(n);
        let solver = if is_sparse {
            Solver::new(true, n, |s| {
                let mut track = TrackStamp {
                    inner: Some(s),
                    touched: &mut touched,
                };
                layout.assemble_indexed(elements, &mut track, |idx, e, m| {
                    if !excluded[idx] {
                        e.structure(m);
                    }
                });
                for (u, &seen) in touched.iter().enumerate() {
                    if !seen {
                        s.add(u, u, 1.0);
                    }
                }
            })
        } else {
            let mut track = TrackStamp {
                inner: None,
                touched: &mut touched,
            };
            layout.assemble_indexed(elements, &mut track, |idx, e, m| {
                if !excluded[idx] {
                    e.structure(m);
                }
            });
            Solver::new(false, n, |_| {})
        };
        // Solved once, or with elements whose current is no linear function
        // of their voltages (a load of constant power) until they agree with
        // the solution.
        let excluded = excluded.clone();
        let iterated: Vec<usize> = (0..elements.len())
            .filter(|&i| !excluded[i] && elements[i].has_phasor_operating_point())
            .collect();
        let mut x = vec![Complex64::ZERO; n];
        let mut lu = None;
        let mut solutions = 0;
        loop {
            let elements = &self.elements;
            let factors = match lu.take() {
                Some(factors) => factors,
                None => {
                    let factors = solver
                        .factor(|m| {
                            layout.assemble_indexed(elements, m, |idx, e, m| {
                                if !excluded[idx] {
                                    e.stamp_phasor(omega, m);
                                }
                            });
                            for (u, &seen) in touched.iter().enumerate() {
                                if !seen {
                                    m.add(u, u, Complex64::new(1.0, 0.0));
                                }
                            }
                        })
                        .map_err(singular)?;
                    stats.max_condition_estimate = stats
                        .max_condition_estimate
                        .max(factors.condition_estimate());
                    stats.factorizations += 1;
                    factors
                }
            };
            let mut b = vec![Complex64::ZERO; n];
            for part in &layout.parts {
                let b = &mut b[part.unknowns.clone()];
                for idx in part.elements.clone() {
                    if !excluded[idx] {
                        elements[idx].rhs_phasor(omega, b);
                    }
                }
            }
            for link in &layout.links {
                if !excluded[link.element] {
                    let mut at_ports = vec![Complex64::ZERO; link.ports.len()];
                    elements[link.element].rhs_phasor(omega, &mut at_ports);
                    for (v, &unknown) in at_ports.iter().zip(&link.ports) {
                        b[unknown] += *v;
                    }
                }
            }
            factors.solve(&b, &mut x);
            stats.solves += 1;
            solutions += 1;
            if let Some(k) = x.iter().position(|v| !v.is_finite()) {
                return Err(singular(k));
            }
            let mut moved = Vec::new();
            let mut matrix_changed = false;
            for &i in &iterated {
                let e = &mut self.elements[i];
                match layout.with(i, &x, |x| e.update_phasor(omega, x)) {
                    crate::element::OperatingPoint::Consistent => {}
                    crate::element::OperatingPoint::RhsChanged => moved.push(i),
                    crate::element::OperatingPoint::MatrixChanged => {
                        matrix_changed = true;
                        moved.push(i);
                    }
                }
            }
            if moved.is_empty() {
                break;
            }
            if solutions >= MAX_PHASOR_SOLUTIONS {
                let names = moved.iter().map(|&i| self.elements[i].name().to_string());
                return Err(SimError::PhasorOperatingPoint {
                    components: names.collect(),
                    iterations: solutions,
                });
            }
            if !matrix_changed {
                lu = Some(factors);
            }
        }
        if let Some(failure) = iterated
            .iter()
            .find_map(|&i| self.elements[i].phasor_failure())
        {
            return Err(failure);
        }
        for i in 0..self.elements.len() {
            if !excluded[i] {
                let e = &mut self.elements[i];
                self.layout.with(i, &x, |x| e.init_from_phasor(omega, x));
            }
        }
        stats.warnings.extend(
            self.elements
                .iter()
                .enumerate()
                .filter(|(i, _)| !excluded[*i])
                .filter_map(|(_, e)| e.steady_state_warning()),
        );
        let (dc, dc_touched, dc_sets) = if self.dc_part.iter().any(|&d| d) {
            let dc = self.dc_solution(&x, stats)?;
            (Some(dc.x), dc.touched, dc.sets)
        } else {
            (None, vec![false; n], Vec::new())
        };
        // The components of zero state were part of the steady state of the
        // rest; their own states start from 0.
        for (e, _) in (self.elements.iter_mut().zip(&self.zero_state)).filter(|(_, &z)| z) {
            e.zero_state();
        }
        let excluded = &excluded;
        let probe_phasor = |p: &Probe| match p {
            Probe::Terms(terms) => Some(terms.iter().fold(Complex64::ZERO, |acc, term| {
                acc + match *term {
                    Term::Unknown(i, c) => c * x[i],
                    Term::Current(e, k, c) => {
                        if excluded[e] {
                            Complex64::ZERO
                        } else {
                            c * self
                                .layout
                                .with(e, &x, |x| self.elements[e].current_phasor(k, omega, x))
                        }
                    }
                }
            })),
            Probe::Signal(_) => None,
        };
        let probes: Vec<Option<Complex64>> = self.probes.iter().map(probe_phasor).collect();
        // A quantity of an excluded element or of a node that no included
        // element holds is not determined by the phasor solution. The
        // currents of the dc part are compared through its node voltages.
        let dc_part = &self.dc_part;
        let determined = |p: &Probe| match p {
            Probe::Terms(terms) => terms.iter().all(|term| match *term {
                Term::Unknown(i, _) => touched[i] && !dc_touched[i],
                Term::Current(e, _, _) => !excluded[e] && !dc_part[e],
            }),
            Probe::Signal(_) => false,
        };
        let current_columns: Vec<usize> = (0..self.columns.len())
            .filter(|&k| self.columns[k].kind == "branch_current" && determined(&self.probes[k]))
            .collect();
        let held_voltages: Vec<usize> = self
            .voltage_unknowns
            .iter()
            .copied()
            .filter(|&i| touched[i] && !dc_touched[i])
            .collect();
        let largest = |v: &mut dyn Iterator<Item = Complex64>| {
            std::f64::consts::SQRT_2 * v.fold(0.0_f64, |a, p| a.max(p.norm()))
        };
        // The voltage of every set, and the largest one and the largest least
        // amplitude of those that capacitors join.
        let voltage = |set: &DcSet| {
            let dc = dc.as_deref().unwrap_or_default();
            let values = (set.unknowns.iter()).fold(0.0_f64, |a, &i| a.max(dc[i].abs()));
            values.max(largest(&mut set.unknowns.iter().map(|&i| x[i])))
        };
        let mut groups: HashMap<usize, (f64, f64)> = HashMap::new();
        for set in &dc_sets {
            let (v, least) = groups.entry(set.group).or_default();
            *v = v.max(voltage(set));
            *least = least.max(set.least_amplitude);
        }
        let dc_sets = dc_sets
            .into_iter()
            .map(|set| {
                let (own, (joined, least)) = (voltage(&set), groups[&set.group]);
                let own = if own > set.least_amplitude {
                    own
                } else {
                    least
                };
                DcVoltages {
                    amplitude: own.max(LEAST_BESIDE_CAPACITORS * joined),
                    unknowns: set.unknowns,
                    max_dv: 0.0,
                }
            })
            .collect();
        let voltage_amplitude = largest(&mut held_voltages.iter().map(|&i| x[i]));
        let current_amplitude = largest(&mut current_columns.iter().filter_map(|&k| probes[k]));
        stats.timing.factorize_s += started.elapsed_s();
        Ok(Steady {
            omega,
            x,
            dc,
            dc_sets,
            probes,
            current_columns,
            voltage_unknowns: held_voltages,
            voltage_amplitude,
            current_amplitude,
            active: true,
            until: self
                .elements
                .iter()
                .map(|e| e.steady_until())
                .fold(f64::INFINITY, f64::min)
                * (1.0 + 1e-12),
            checked_until: 0.0,
            max_dv: 0.0,
            max_di: 0.0,
            solutions,
        })
    }

    /// The report of the steady state: phasors and the departure from them.
    pub(super) fn steady_report(&self, steady: &Steady, frequency_hz: f64) -> SteadyStateReport {
        let mut phasors: Vec<PhasorValue> = self
            .named_nodes
            .iter()
            .map(|(n, i)| PhasorValue {
                name: format!("V({n})"),
                unit: "V",
                value: steady.x[*i],
            })
            .collect();
        for (c, p) in self.columns.iter().zip(&steady.probes) {
            if let Some(p) = p {
                if !phasors.iter().any(|q| q.name == c.name) {
                    phasors.push(PhasorValue {
                        name: c.name.clone(),
                        unit: c.unit,
                        value: *p,
                    });
                }
            }
        }
        let relative = |d: f64, amplitude: f64| if amplitude > 0.0 { d / amplitude } else { 0.0 };
        let has_currents = !steady.current_columns.is_empty();
        let dc = |of: &dyn Fn(&DcVoltages) -> f64| {
            let largest = steady.dc_sets.iter().map(of).fold(0.0, f64::max);
            (!steady.dc_sets.is_empty()).then_some(largest)
        };
        SteadyStateReport {
            frequency_hz,
            max_dc_voltage_deviation_v: dc(&|set| set.max_dv),
            relative_dc_voltage_deviation: dc(&|set| relative(set.max_dv, set.amplitude)),
            checked_until_s: steady.checked_until,
            max_voltage_deviation_v: steady.max_dv,
            relative_voltage_deviation: relative(steady.max_dv, steady.voltage_amplitude),
            max_current_deviation_a: has_currents.then_some(steady.max_di),
            relative_current_deviation: has_currents
                .then(|| relative(steady.max_di, steady.current_amplitude)),
            zero_state_components: self.zero_state_components.clone(),
            operating_point_machines: self.operating_point_machines.clone(),
            operating_point_current_difference_pu: (self.elements.iter())
                .filter_map(|e| e.operating_point_departure())
                .reduce(f64::max),
            phasor_solutions: (self.elements.iter())
                .any(|e| e.iterates_slip())
                .then_some(steady.solutions),
            phasors,
        }
    }

    /// Adds the report of the steady state to the statistics, with a warning
    /// when the waveforms departed from it.
    pub(super) fn report_steady(&self, steady: &Steady, frequency_hz: f64, stats: &mut RunStats) {
        let (s, f) = (steady, frequency_hz);
        let report = self.steady_report(s, f);
        let worst = report
            .relative_voltage_deviation
            .max(report.relative_current_deviation.unwrap_or(0.0))
            .max(report.relative_dc_voltage_deviation.unwrap_or(0.0));
        // A start from zero state or from the operating point asks for the
        // departure.
        let asked =
            !self.zero_state_components.is_empty() || !self.operating_point_machines.is_empty();
        if worst > DEVIATION_WARNING && !asked {
            stats.warnings.push(Diagnostic::warning(
                "W220",
                "simulation.initialization",
                format!(
                    "the waveforms departed from the steady state by {worst:.2e} of their \
                     amplitude before t = {:e} s",
                    report.checked_until_s
                ),
                "Reduce time_step_s (the departure of a second-order method grows with \
                 (2 pi f time_step_s)^2), and check that the sources and initial switch states \
                 are the intended ones. With 2S-DIRK, the current of a capacitor connected \
                 directly across a voltage source (or the voltage of an inductor in series with \
                 a current source) is of first order, about 0.35 (2 pi f time_step_s): add a \
                 source impedance or use the trapezoidal rule.",
            ));
        }
        stats.initialization = Some(report);
    }
}
