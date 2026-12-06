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
//! in the dc solution.

use crate::clock::Stopwatch;

use openkeito_model::Diagnostic;

use super::{
    PhasorValue, Probe, RunStats, SimError, Simulator, SteadyStateReport,
    MAX_OPERATING_POINT_ITERATIONS,
};
use crate::element::{OperatingPoint, Tolerance};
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

/// The sum of the diagonal entries of every row that a stamp adds.
struct Diagonal(Vec<f64>);

impl Stamp<f64> for Diagonal {
    fn add(&mut self, row: usize, col: usize, value: f64) {
        if row == col {
            self.0[row] += value;
        }
    }
}

/// A relative departure from the steady state above this means the time
/// step is too large for the frequency (or the steady state is wrong).
const DEVIATION_WARNING: f64 = 1e-3;

/// Steady state of the run and the comparison with it.
pub(super) struct Steady {
    omega: f64,
    /// Phasor of every unknown.
    x: Vec<Complex64>,
    /// The dc solution of every unknown (format 0.16 on), when the model
    /// has a dc part.
    dc: Option<Vec<f64>>,
    /// The node voltages of the dc part: compared with their dc values.
    dc_voltage_unknowns: Vec<usize>,
    dc_voltage_amplitude: f64,
    max_ddc: f64,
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
    checked_until: f64,
    max_dv: f64,
    max_di: f64,
}

impl Steady {
    /// Compares the solution at time t with the steady state.
    pub(super) fn check(&mut self, t: f64, x: &[f64], row: &[f64]) {
        if !self.active {
            return;
        }
        let (c, s) = ((self.omega * t).cos(), (self.omega * t).sin());
        let at = |p: Complex64| std::f64::consts::SQRT_2 * (p.re * c - p.im * s);
        for &i in &self.voltage_unknowns {
            self.max_dv = self.max_dv.max((x[i] - at(self.x[i])).abs());
        }
        if let Some(dc) = &self.dc {
            for &i in &self.dc_voltage_unknowns {
                self.max_ddc = self.max_ddc.max((x[i] - at(self.x[i]) - dc[i]).abs());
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
        let lu = solver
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
        stats.max_condition_estimate = stats.max_condition_estimate.max(lu.condition_estimate());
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
        let mut x = vec![Complex64::ZERO; n];
        lu.solve(&b, &mut x);
        if let Some(k) = x.iter().position(|v| !v.is_finite()) {
            return Err(singular(k));
        }
        let excluded = excluded.clone();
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
        let (dc, dc_touched) = if self.dc_part.iter().any(|&d| d) {
            let (dc, dc_touched) = self.dc_solution(&x, stats)?;
            (Some(dc), dc_touched)
        } else {
            (None, vec![false; n])
        };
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
        let dc_voltage_unknowns: Vec<usize> = self
            .voltage_unknowns
            .iter()
            .copied()
            .filter(|&i| dc_touched[i])
            .collect();
        let dc_voltage_amplitude = dc.as_ref().map_or(0.0, |dc| {
            dc_voltage_unknowns
                .iter()
                .fold(0.0_f64, |a, &i| a.max(dc[i].abs()))
        });
        let largest = |v: &mut dyn Iterator<Item = Complex64>| {
            std::f64::consts::SQRT_2 * v.fold(0.0_f64, |a, p| a.max(p.norm()))
        };
        let voltage_amplitude = largest(&mut held_voltages.iter().map(|&i| x[i]));
        let current_amplitude = largest(&mut current_columns.iter().filter_map(|&k| probes[k]));
        stats.factorizations += 1;
        stats.solves += 1;
        stats.timing.factorize_s += started.elapsed_s();
        Ok(Steady {
            omega,
            x,
            dc,
            dc_voltage_unknowns,
            dc_voltage_amplitude,
            max_ddc: 0.0,
            probes,
            current_columns,
            voltage_unknowns: held_voltages,
            voltage_amplitude,
            current_amplitude,
            active: true,
            checked_until: 0.0,
            max_dv: 0.0,
            max_di: 0.0,
        })
    }

    /// The dc solution of the dc part, from the phasor solution `x_ac` (the
    /// power the converters deliver): every element of the dc part adds it
    /// to its state at t = 0. Returns the solution and the unknowns that the
    /// dc part holds.
    fn dc_solution(
        &mut self,
        x_ac: &[Complex64],
        stats: &mut RunStats,
    ) -> Result<(Vec<f64>, Vec<bool>), SimError> {
        let n = self.labels.len();
        let dc_part = self.dc_part.clone();
        for i in 0..self.elements.len() {
            if dc_part[i] {
                let e = &mut self.elements[i];
                self.layout.with(i, x_ac, |x| e.take_dc_power(x));
            }
        }
        let elements = &self.elements;
        let layout = &self.layout;
        // The diagonal that the elements but the short circuits give every
        // unknown: the scale of the conductance of a short circuit.
        let mut diagonal = Diagonal(vec![0.0; n]);
        layout.assemble_indexed(elements, &mut diagonal, |idx, e, m| {
            if dc_part[idx] {
                e.stamp_dc(m);
            }
        });
        let diagonal: Vec<f64> = diagonal.0.iter().map(|d| d.abs()).collect();
        for i in 0..self.elements.len() {
            if dc_part[i] {
                let e = &mut self.elements[i];
                self.layout.with(i, &diagonal, |d| e.prepare_dc(d));
            }
        }
        let elements = &self.elements;
        let mut touched = vec![false; n];
        let is_sparse = self.linear_solver.is_sparse(n);
        let solver = {
            let mut track = TrackStamp {
                inner: None,
                touched: &mut touched,
            };
            layout.assemble_indexed(elements, &mut track, |idx, e, m| {
                if dc_part[idx] {
                    e.stamp_dc(m);
                }
            });
            let touched = &touched;
            Solver::new(is_sparse, n, |s| {
                layout.assemble_indexed(elements, s, |idx, e, m| {
                    if dc_part[idx] {
                        e.stamp_dc(m);
                    }
                });
                for (u, &seen) in touched.iter().enumerate() {
                    if !seen {
                        s.add(u, u, 1.0);
                    }
                }
            })
        };
        let mut is_voltage = vec![false; n];
        for &i in &self.voltage_unknowns {
            is_voltage[i] = true;
        }
        let mut x = vec![0.0; n];
        let mut moved: Vec<usize> = Vec::new();
        for _ in 0..MAX_OPERATING_POINT_ITERATIONS {
            let elements = &self.elements;
            let lu = solver
                .factor(|m| {
                    layout.assemble_indexed(elements, m, |idx, e, m| {
                        if dc_part[idx] {
                            e.stamp_dc(m);
                        }
                    });
                    for (u, &seen) in touched.iter().enumerate() {
                        if !seen {
                            m.add(u, u, 1.0);
                        }
                    }
                })
                .map_err(|k| SimError::DcOperatingPoint {
                    unknown: Some(self.labels[k].clone()),
                    components: Vec::new(),
                    detail: format!(
                        "its equations are singular: {} cannot be determined",
                        self.labels[k]
                    ),
                })?;
            stats.factorizations += 1;
            let mut b = vec![0.0; n];
            for part in &layout.parts {
                let b = &mut b[part.unknowns.clone()];
                for idx in part.elements.clone() {
                    if dc_part[idx] {
                        elements[idx].rhs_dc(b);
                    }
                }
            }
            // A node that only capacitors reach has no dc voltage; a direct
            // current into it has no steady state.
            if let Some(k) = (0..n).find(|&k| !touched[k] && b[k] != 0.0) {
                return Err(SimError::DcOperatingPoint {
                    unknown: Some(self.labels[k].clone()),
                    components: Vec::new(),
                    detail: format!(
                        "a direct current flows into {}, which only capacitors reach",
                        self.labels[k]
                    ),
                });
            }
            lu.solve(&b, &mut x);
            stats.solves += 1;
            if let Some(k) = x.iter().position(|v| !v.is_finite()) {
                return Err(SimError::DcOperatingPoint {
                    unknown: Some(self.labels[k].clone()),
                    components: Vec::new(),
                    detail: format!("{} is not a finite number", self.labels[k]),
                });
            }
            let largest = |voltage: bool| {
                x.iter()
                    .enumerate()
                    .filter(|&(i, _)| is_voltage[i] == voltage)
                    .fold(0.0_f64, |a, (_, v)| a.max(v.abs()))
            };
            let tol = Tolerance {
                voltage: 1e-9 * largest(true).max(1e-6),
                current: 1e-9 * largest(false).max(1e-9),
            };
            moved.clear();
            for i in 0..self.elements.len() {
                if dc_part[i] {
                    let e = &mut self.elements[i];
                    let op = self.layout.with(i, &x, |x| e.update_dc(x, &tol));
                    if op != OperatingPoint::Consistent {
                        moved.push(i);
                    }
                }
            }
            if moved.is_empty() {
                for i in 0..self.elements.len() {
                    if dc_part[i] {
                        let e = &mut self.elements[i];
                        self.layout.with(i, &x, |x| e.init_from_dc(x));
                        if let Some(w) = self.layout.with(i, &x, |x| e.dc_warning(x)) {
                            stats.warnings.push(w);
                        }
                    }
                }
                return Ok((x, touched));
            }
        }
        let names: Vec<String> = moved
            .iter()
            .map(|&i| self.elements[i].name().to_string())
            .collect();
        Err(SimError::DcOperatingPoint {
            unknown: None,
            detail: format!(
                "the operating points of {} did not settle after {} solutions",
                names.join(", "),
                MAX_OPERATING_POINT_ITERATIONS
            ),
            components: names,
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
        let has_dc = steady.dc.is_some() && !steady.dc_voltage_unknowns.is_empty();
        SteadyStateReport {
            frequency_hz,
            max_dc_voltage_deviation_v: has_dc.then_some(steady.max_ddc),
            relative_dc_voltage_deviation: has_dc
                .then(|| relative(steady.max_ddc, steady.dc_voltage_amplitude)),
            checked_until_s: steady.checked_until,
            max_voltage_deviation_v: steady.max_dv,
            relative_voltage_deviation: relative(steady.max_dv, steady.voltage_amplitude),
            max_current_deviation_a: has_currents.then_some(steady.max_di),
            relative_current_deviation: has_currents
                .then(|| relative(steady.max_di, steady.current_amplitude)),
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
        if worst > DEVIATION_WARNING {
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
