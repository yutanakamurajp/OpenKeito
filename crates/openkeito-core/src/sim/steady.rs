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
use super::{Equations, PhasorValue, Probe, RunStats, SimError, Simulator, SteadyStateReport};
use crate::element::{Drive, Node};
use crate::linalg::{refine_phasor, Complex64, FactorError, Solver, Stamp};
use crate::netlist::Term;
use crate::sparse::Triplets;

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

/// A row of t = 0 whose voltages depart from the steady state by more than
/// this, relative to their amplitudes, is that of currents of inductances that
/// miss each other by the rounding of the phasors (#515): the run starts again
/// with refined phasors (`Simulator::departs`). A hundredth of what W220
/// reports, and a hundred times the largest departure of the example and
/// benchmark models.
const DEPARTED_AT_START: f64 = 1e-5;

/// A connected set of the dc part whose own voltage is above this fraction
/// of the largest one of the sets that capacitors join to it (and above the
/// rounding, `dc::ROUNDING`) has a voltage of its own: its departure is
/// relative to that voltage, not to the least amplitude of a set that
/// inductors hold at 0 V (`dc::LEAST_AMPLITUDE`, which can be far above it
/// where no small resistance carries the current of the inductors).
const OWN_VOLTAGE: f64 = 1e-3;

/// The departure of a connected set that a dependent source drives is
/// relative to at least this fraction of its gain times the scale of what it
/// reads (`Simulator::raise_driven`). A source that reads 0 V or 0 A dc
/// drives its output from the rounding of the read side, which was up to
/// 5e-10 of that scale in the circuits of #147: 1e-5 leaves a factor 20 to the
/// warning, and stays below the output of a source that reads 1e-5 of it.
const LEAST_DRIVEN: f64 = 1e-5;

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
    /// of the sine among them (in a set without a voltage of its own
    /// (`OWN_VOLTAGE`), the largest `DcSet::least_amplitude` of the sets that
    /// capacitors join to it), at least `LEAST_BESIDE_CAPACITORS` of what
    /// capacitors join to them and `LEAST_DRIVEN` of the scale of what a
    /// dependent source drives there.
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

    /// The largest departure of a voltage so far, relative to its amplitude.
    fn voltage_departure(&self) -> f64 {
        let relative = |d: f64, amplitude: f64| if amplitude > 0.0 { d / amplitude } else { 0.0 };
        (self.dc_sets.iter().map(|s| relative(s.max_dv, s.amplitude)))
            .fold(relative(self.max_dv, self.voltage_amplitude), f64::max)
    }
}

impl Simulator {
    /// After the row of t = 0: whether the rounding of the phasors moved it off
    /// the steady state `s`, so that the run starts again with refined ones.
    /// Not where a component leaves the steady state on purpose, not a second
    /// time, and not where an external controller would be called again.
    pub(super) fn departs(&self, s: &Steady) -> bool {
        let refined = self.refined || self.refused_before.is_some();
        let on_purpose =
            !self.zero_state_components.is_empty() || !self.operating_point_machines.is_empty();
        self.init_frequency.is_some()
            && !(refined || on_purpose || self.controller_called)
            && s.voltage_departure() > DEPARTED_AT_START
    }

    /// Solves the phasor equations at `frequency_hz` (none without sine
    /// sources) and the dc part, sets every state to its value at t = 0 and
    /// returns the steady state to compare with. In a second start
    /// (`refined`, `refused_before`) the phasors are refined to their rounding
    /// (`linalg::refine_phasor`): the currents of the inductances around a
    /// small resistance otherwise miss each other by the rounding of its
    /// current, G u V, and t = 0+ makes L di / eps of that.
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
                    let mut doubt = None;
                    let factors = solver
                        .factor_unique(
                            |m| {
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
                            },
                            &mut doubt,
                        )
                        .map_err(|e| match e {
                            FactorError::Singular(k) => singular(k),
                            FactorError::NotUnique(e) => {
                                let element = std::cell::Cell::new(0);
                                let mut writers =
                                    crate::unique::Writers::new(&e.positions, &element);
                                layout.assemble_indexed(elements, &mut writers, |idx, el, m| {
                                    if !excluded[idx] {
                                        element.set(idx);
                                        el.stamp_phasor(omega, m);
                                    }
                                });
                                SimError::NotUnique {
                                    equations: Equations::Phasor { frequency_hz },
                                    unknown: self.labels[e.unknown].clone(),
                                    condition: e.condition,
                                    components: writers
                                        .elements()
                                        .into_iter()
                                        .map(|k| elements[k].name().to_string())
                                        .collect(),
                                    cancelled: e.cancelled,
                                }
                            }
                        })?;
                    stats.max_condition_estimate = stats
                        .max_condition_estimate
                        .max(factors.condition_estimate());
                    stats.factorizations += 1;
                    // W224, in the wording of E208.
                    if let Some(found) = doubt {
                        stats.warnings.push(crate::unique::inconclusive_warning(
                            &format!("the steady-state (phasor) solution at {frequency_hz} Hz"),
                            "simulation.initialization",
                            &self.labels[found.unknown],
                            &found,
                        ));
                    }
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
            if self.refined || self.refused_before.is_some() {
                let mut m = Triplets {
                    entries: Vec::new(),
                };
                layout.assemble_indexed(elements, &mut m, |idx, e, m| {
                    if !excluded[idx] {
                        e.stamp_phasor(omega, m);
                    }
                });
                let untouched = (touched.iter().enumerate()).filter(|(_, &seen)| !seen);
                (m.entries).extend(untouched.map(|(u, _)| (u, u, Complex64::new(1.0, 0.0))));
                refine_phasor(&factors, &m.entries, &b, &mut x);
            }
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
                    crate::element::OperatingPoint::RhsChanged
                    | crate::element::OperatingPoint::Doubtful => moved.push(i),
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
            // The dc solution is added to the phasor solution. Without one the
            // states still hold the initial values of the model (#512).
            if frequency.is_none() {
                for (e, _) in (self.elements.iter_mut().zip(&self.dc_part)).filter(|e| *e.1) {
                    e.zero_state();
                }
            }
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
        let mut groups: HashMap<usize, (f64, f64, f64)> = HashMap::new();
        for set in &dc_sets {
            let (v, least, current) = groups.entry(set.group).or_default();
            *v = v.max(voltage(set));
            *least = least.max(set.least_amplitude);
            *current = current.max(set.current);
        }
        let mut amplitudes: Vec<f64> = (dc_sets.iter())
            .map(|set| {
                let (own, (joined, least, _)) = (voltage(set), groups[&set.group]);
                // The least amplitude is for a set without a voltage of its
                // own.
                let own_voltage = own > OWN_VOLTAGE * joined && own > set.rounding;
                let own = if own > set.least_amplitude || own_voltage {
                    own
                } else {
                    least
                };
                own.max(LEAST_BESIDE_CAPACITORS * joined)
            })
            .collect();
        self.raise_driven(&dc_sets, &groups, &mut amplitudes);
        let dc_sets = (dc_sets.into_iter().zip(amplitudes))
            .map(|(set, amplitude)| DcVoltages {
                amplitude,
                unknowns: set.unknowns,
                max_dv: 0.0,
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

    /// Raises the amplitude of the sets that a dependent source drives to
    /// `LEAST_DRIVEN` of the scale of the rounding of what it reads, times its
    /// gain. The scale of a voltage it reads is the largest voltage of the
    /// sets that capacitors join to the read nodes, that of a current the
    /// largest inductor current of the sets that capacitors join to the sense
    /// port; an output current gives a voltage across the largest conductance
    /// of a node of the set. A set that a source drives carries the scale on
    /// to a source that reads it (chains of dependent sources). What the
    /// source does give from what it reads is the voltage of the output set
    /// itself, which the amplitude has already.
    fn raise_driven(
        &self,
        sets: &[DcSet],
        groups: &HashMap<usize, (f64, f64, f64)>,
        amplitudes: &mut [f64],
    ) {
        let set_of: HashMap<usize, usize> = (sets.iter().enumerate())
            .flat_map(|(k, set)| set.unknowns.iter().map(move |&u| (u, k)))
            .collect();
        let drives: Vec<(usize, Drive)> = (self.elements.iter().enumerate())
            .filter(|(idx, _)| self.dc_part[*idx])
            .filter_map(|(idx, e)| e.drive().map(|d| (idx, d)))
            .collect();
        let sets_of = |idx: usize, (a, b): (Node, Node)| {
            [a, b]
                .into_iter()
                .flatten()
                .filter_map(|k| set_of.get(&self.layout.unknown(idx, k)).copied())
                .collect::<Vec<usize>>()
        };
        // The conductance at each node of a set of the dc part, with its set.
        let conductance_of: HashMap<usize, (usize, f64)> = (sets.iter().enumerate())
            .flat_map(|(k, set)| {
                (set.unknowns.iter().zip(&set.conductances)).map(move |(&u, &g)| (u, (k, g)))
            })
            .collect();
        // The sets of the nodes of a sense port that lie in the dc part, with the
        // conductance at each: the current that the rounding of the voltages
        // drives through the port is at most that times their size, and the
        // current of the port equals the sum over either side, so the smaller
        // of the two is the bound.
        let sense_conductances = |idx: usize, (a, b): (Node, Node)| {
            [a, b]
                .into_iter()
                .flatten()
                .filter_map(|k| conductance_of.get(&self.layout.unknown(idx, k)).copied())
                .collect::<Vec<(usize, f64)>>()
        };
        // The scale that a source gives to the sets it drives.
        let mut driven = vec![0.0_f64; sets.len()];
        // A chain of n sources needs n passes.
        for _ in 0..drives.len() {
            let mut raised = false;
            for &(idx, d) in &drives {
                let read = if d.reads_current {
                    // The inductor currents of the sets that capacitors join,
                    // and the current that the scale a source gives to the
                    // set of the port drives through the conductances at it
                    // (the smaller of the two nodes of the port).
                    let ports = sense_conductances(idx, d.read);
                    let g = ports.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
                    (ports.into_iter())
                        .map(|(k, _)| groups[&sets[k].group].2.max(driven[k] * g))
                        .fold(0.0_f64, f64::max)
                } else {
                    (sets_of(idx, d.read).into_iter())
                        .map(|k| groups[&sets[k].group].0.max(driven[k]))
                        .fold(0.0_f64, f64::max)
                };
                for k in sets_of(idx, d.output) {
                    let scale = d.gain.abs() * read;
                    let scale = match (d.drives_current, sets[k].conductance > 0.0) {
                        (false, _) => scale,
                        (true, true) => scale / sets[k].conductance,
                        (true, false) => 0.0,
                    };
                    if scale > driven[k] {
                        driven[k] = scale;
                        raised = true;
                    }
                }
            }
            if !raised {
                break;
            }
        }
        for (amplitude, scale) in amplitudes.iter_mut().zip(driven) {
            *amplitude = amplitude.max(LEAST_DRIVEN * scale);
        }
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
