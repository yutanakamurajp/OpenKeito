//! The errors that stop a run, and their diagnostics.

use openkeito_model::Diagnostic;

#[derive(Debug)]
pub enum SimError {
    /// The circuit equations have no unique solution.
    Singular {
        time_s: f64,
        unknown: String,
        /// The dependent sources of the part of the circuit whose equations
        /// are singular.
        dependent_sources: Vec<String>,
    },
    /// The phasor equations (steady state) have no unique solution.
    PhasorSingular { frequency_hz: f64, unknown: String },
    /// The equations can be solved, but their solution is not unique to
    /// working precision: rounding errors alone fix `unknown` (E208).
    NotUnique {
        equations: Equations,
        unknown: String,
        /// The componentwise condition of the matrix (NaN where it is not a
        /// number); above 1 / (8 eps) the solution is not unique.
        condition: f64,
        /// The components that wrote the entries of the equations of
        /// `unknown` that cancel (`cancelled`), or else every entry of
        /// them.
        components: Vec<String>,
        cancelled: bool,
    },
    /// The dc solution of the steady state (format 0.16 on) failed: its
    /// equations are singular (`unknown`), or the operating points of
    /// `components` did not settle.
    DcOperatingPoint {
        unknown: Option<String>,
        components: Vec<String>,
        detail: String,
    },
    /// The currents of some elements did not agree with the phasor solution
    /// of the steady state after the allowed number of solutions.
    PhasorOperatingPoint {
        components: Vec<String>,
        iterations: u64,
    },
    /// No slip of an induction machine balances its electrical torque at
    /// the voltage of the steady state with its load torque (E331).
    NoSlip {
        component: String,
        voltage_pu: f64,
        /// The least and the largest electrical torque of the stable part
        /// of its torque-slip curve at that voltage.
        least_torque_pu: f64,
        largest_torque_pu: f64,
        /// The load torque at synchronous speed.
        load_torque_pu: f64,
    },
    /// A solution contains NaN or infinity.
    NonFinite { time_s: f64, unknown: String },
    /// No combination of diode states held at the end of a step.
    SwitchingNotSettled {
        time_s: f64,
        components: Vec<String>,
        resolves: u64,
    },
    /// An element cannot be solved with the stage coefficients of the run.
    IllConditioned { component: String, detail: String },
    /// The operating points of some elements did not agree with the solution
    /// of a stage after the allowed number of solutions.
    OperatingPointNotConverged {
        time_s: f64,
        /// The elements that still moved their operating point.
        components: Vec<String>,
        iterations: u64,
    },
    /// The outputs of the control blocks of a loop still changed after the
    /// allowed number of passes at a grid point.
    ControlLoopNotConverged {
        time_s: f64,
        /// The blocks of the loop.
        blocks: Vec<String>,
        iterations: u64,
    },
    /// A control signal is NaN or infinite.
    SignalNotFinite {
        time_s: f64,
        signal: String,
        /// Type of the block that gives the signal.
        block_type: &'static str,
    },
    /// A user-supplied controller failed or produced an invalid value.
    Controller { time_s: f64, message: String },
    /// The DLL of a dll block returned an error.
    Dll {
        time_s: f64,
        block: String,
        function: &'static str,
        message: String,
    },
    /// The voltage at t = 0+ is an impulse whose rounding reaches the steps:
    /// the initial states contradict each other.
    StartImpulse {
        unknown: String,
        voltage_v: f64,
        /// The largest voltage of a step from the same states.
        step_voltage_v: f64,
    },
    /// The same, where the rounding of the first step reaches the next
    /// (trapezoidal rule).
    StartRounding {
        unknown: String,
        voltage_v: f64,
        /// The unknown that the rounding moves most.
        moved: String,
        moved_v: f64,
        /// The largest voltage of its set in the first step without the impulse.
        step_voltage_v: f64,
    },
    /// The output sink failed.
    Output(std::io::Error),
}

/// The equations whose solution E208 is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Equations {
    /// Those of the run at a time.
    Run { time_s: f64 },
    /// The dc solution of the steady state.
    Dc,
    /// The phasor solution of the steady state at a frequency.
    Phasor { frequency_hz: f64 },
}

/// Up to eight names in quotes, and how many more there are.
fn quoted(names: &[String]) -> String {
    let mut list: Vec<String> = names.iter().take(8).map(|n| format!("\"{n}\"")).collect();
    if names.len() > 8 {
        list.push(format!("{} more", names.len() - 8));
    }
    list.join(", ")
}

/// The hint of E200: the typical causes, and the gains of the dependent
/// sources when the part of the circuit has some.
fn singular_hint(dependent_sources: &[String]) -> String {
    let mut hint = String::from(
        "Typical causes: a node that is fed only by current sources or is left hanging by an open switch \
         (add a resistor to gnd); a loop made only of voltage sources and closed switches \
         (add a series resistor); a very small resistance, such as 1e-9 ohm, between nodes that \
         little else holds (make that one larger, or leave it out and join its nodes).",
    );
    if !dependent_sources.is_empty() {
        let mut names: Vec<String> = dependent_sources
            .iter()
            .take(8)
            .map(|n| format!("\"{n}\""))
            .collect();
        if dependent_sources.len() > 8 {
            names.push(format!("{} more", dependent_sources.len() - 8));
        }
        hint.push_str(&format!(
            " The dependent sources {} can be the cause: a loop through them whose gain is 1 \
             (or close to 1) leaves a voltage or a current undetermined. Change a gain, or put a \
             resistor into the loop.",
            names.join(", ")
        ));
    }
    hint
}

impl SimError {
    /// True when a matrix was refused: the same circuit can have one that is not
    /// for the stage coefficient of a longer part of a step.
    pub(super) fn is_refusal(&self) -> bool {
        matches!(
            self,
            SimError::Singular { .. }
                | SimError::NotUnique { .. }
                | SimError::IllConditioned { .. }
        )
    }

    /// True for an error of a trial solution that says nothing about the step in
    /// whose place it was tried: its matrix was refused, or its operating points
    /// did not settle.
    pub(super) fn of_trial(&self) -> bool {
        self.is_refusal() || matches!(self, SimError::OperatingPointNotConverged { .. })
    }

    pub fn to_diagnostic(&self) -> Diagnostic {
        match self {
            SimError::Singular {
                time_s,
                unknown,
                dependent_sources,
            } => Diagnostic::error(
                "E200",
                unknown.clone(),
                format!("the circuit equations are singular at t = {time_s:e} s: {unknown} cannot be determined"),
                singular_hint(dependent_sources),
            ),
            SimError::PhasorSingular {
                frequency_hz,
                unknown,
            } => Diagnostic::error(
                "E203",
                unknown.clone(),
                format!(
                    "the steady-state (phasor) equations at {frequency_hz} Hz are singular: {unknown} \
                     cannot be determined"
                ),
                "Typical causes: a lossless series or parallel resonance at exactly this frequency \
                 (add a small resistance), or a part of the circuit connected only through \
                 capacitors. Set \"initialization\": \"none\" to start from rest instead.",
            ),
            SimError::NotUnique {
                equations,
                unknown,
                condition,
                components,
                cancelled,
            } => {
                let solution = match equations {
                    Equations::Run { time_s } => format!("the solution at t = {time_s:e} s"),
                    Equations::Dc => "the dc solution of the steady state".to_string(),
                    Equations::Phasor { frequency_hz } => {
                        format!("the steady-state (phasor) solution at {frequency_hz} Hz")
                    }
                };
                let around = if components.is_empty() {
                    String::new()
                } else if *cancelled {
                    format!(
                        "Contributions to the equations of {unknown} cancel: {}. ",
                        quoted(components)
                    )
                } else {
                    format!(
                        "The components that write into the equations of {unknown}: {}. ",
                        quoted(components)
                    )
                };
                // Below the limit of a unique solution only a part that sums
                // of node equations carried past a refusal is refused.
                if *condition <= crate::unique::LIMIT {
                    return Diagnostic::error(
                        "E208",
                        unknown.clone(),
                        format!(
                            "{solution} is not resolved: rounding errors reach {unknown} \
                             (componentwise condition {condition:.1e}, limit {:.1e} once a \
                             part of the circuit needed sums of node equations)",
                            crate::unique::SUMMED_LIMIT
                        ),
                        format!(
                            "{around}A small resistance joins nodes that little else holds, for \
                             example inductances alone after a switch has opened. Leave the small \
                             resistance out, make it larger, or add a resistance to gnd."
                        ),
                    )
                    .about_components(components.clone());
                }
                Diagnostic::error(
                    "E208",
                    unknown.clone(),
                    format!(
                        "{solution} is not unique to working precision: {unknown} is fixed only \
                         by rounding errors (componentwise condition {condition:.1e}, limit {:.1e})",
                        crate::unique::LIMIT
                    ),
                    format!(
                        "{around}Typical causes: a dependent source whose gain cancels the \
                         resistances it feeds back to (a loop gain of exactly 1, a negative \
                         conductance equal to the positive ones), or a lossless L-C resonance at \
                         exactly the frequency solved. Change the gain or the value, or add a \
                         small resistance (to gnd or in the loop). If the cause is instead a very \
                         small resistance that the circuit already has, such as 1e-9 ohm between \
                         nodes that little else holds, make that one larger, or leave it out and \
                         join its nodes. The result would depend on the order of the components."
                    ),
                )
                .about_components(components.clone())
            }
            SimError::StartImpulse {
                unknown,
                voltage_v,
                step_voltage_v,
            } => Diagnostic::error(
                "E208",
                unknown.clone(),
                format!(
                    "the solution at t = 0 s is not resolved: {unknown} reaches {voltage_v:.1e} V \
                     there, more than {:.0e} times the largest voltage of the first step \
                     ({step_voltage_v:.1e} V), and the rounding of it stays in the results",
                    super::IMPULSE
                ),
                "An initial current or an initial voltage contradicts the circuit: the current of \
                 an inductor has no way on at t = 0 (an open switch, another inductor with \
                 another current), a current source that is not 0 at t = 0 feeds an inductor \
                 with another current, or the voltage of a capacitor is not that of what it is \
                 connected to. Make initial_current_a and initial_voltage_v agree with the \
                 circuit and with the states of the switches at t = 0, give the current a way \
                 (a resistor), or use method \"2s-dirk\", which leaves the impulse behind \
                 after t = 0.",
            ),
            SimError::StartRounding {
                unknown,
                voltage_v,
                moved,
                moved_v,
                step_voltage_v,
            } => Diagnostic::error(
                "E208",
                unknown.clone(),
                format!(
                    "the solution at t = 0 s is not resolved: {unknown} reaches {voltage_v:.1e} V \
                     there, and the rounding of the first step after it moves {moved} by up to \
                     {moved_v:.1e} V, more than {:.0e} of the largest voltage once the impulse \
                     is over ({step_voltage_v:.1e} V), and stays in the results",
                    0.5 * f64::EPSILON * super::IMPULSE
                ),
                "An initial current or an initial voltage contradicts the circuit, and a \
                 controlled source or another inductor makes a larger voltage of the impulse: the \
                 current of an inductor has no way on at t = 0 (an open switch, another inductor \
                 with another current), a current source that is not 0 at t = 0 feeds an inductor \
                 with another current, or the voltage of a capacitor is not that of what it is \
                 connected to. Make initial_current_a and initial_voltage_v agree with the \
                 circuit and with the states of the switches at t = 0, give the current a way \
                 (a resistor), or use a longer time_step_s, which makes the impulse smaller.",
            ),
            SimError::DcOperatingPoint {
                unknown,
                components,
                detail,
            } => {
                let path = unknown
                    .clone()
                    .or_else(|| components.first().cloned())
                    .unwrap_or_else(|| "simulation.initialization".to_string());
                Diagnostic::error(
                    "E206",
                    path,
                    format!("the dc solution of the steady state failed: {detail}"),
                    "A part of the dc part that only capacitors reach starts without their \
                     charge, but a direct current into it has no steady state: add a resistance \
                     across it, or exclude the components there. A nonlinear resistor whose \
                     characteristic ends in a segment of constant current carries no more than \
                     that at any voltage: give the last segment of its table a slope, or put a \
                     resistor in parallel with it. The current of an inductor across a dc \
                     voltage source, or between two sources of different voltages, grows \
                     without end: add the resistance of its winding in series. A converter cannot draw its power from a dc \
                     side that cannot give it (P above E^2/(4R) from a source E behind R): lower \
                     the power of its operating point or check the dc side. The dc voltage of a \
                     converter is solved by Newton's method from its rated dc voltage \
                     (dc_voltage_kv): far below the operating point, the iteration may not \
                     reach it, so give dc_voltage_kv near it. A diode that a sine reaches through a \
                     dependent source must block through the whole period: one that conducts \
                     cannot start from the steady state, even if it would conduct through the \
                     whole period. The output of a vcvs or ccvs in a loop of inductors must be \
                     at 0 V dc: give the inductors their winding resistances. Set \
                     \"initialization\": \"none\" to start from the initial values instead.",
                )
                .about_components(components.clone())
            }
            SimError::PhasorOperatingPoint {
                components,
                iterations,
            } => Diagnostic::error(
                "E207",
                components.join(", "),
                format!(
                    "the iteration for the operating point of the steady state did not settle: \
                     the currents of {} still changed after {iterations} phasor solutions",
                    components.join(", ")
                ),
                "Either there is no such operating point, or the iteration did not reach it: it \
                 is close to the largest power that the network can bring to the load, or below \
                 its minimum_voltage_pu. Lower its powers, raise the voltages of the sources, \
                 lower the impedance between them and the load or support its voltage (a \
                 capacitive three_phase_load). Set \"initialization\": \"none\" to start from \
                 rest and see where the voltage settles.",
            )
            .about_components(components.clone()),
            SimError::NoSlip {
                component,
                voltage_pu,
                least_torque_pu,
                largest_torque_pu,
                load_torque_pu,
            } => Diagnostic::error(
                "E331",
                component.clone(),
                format!(
                    "the induction machine \"{component}\" has no steady state: at the terminal \
                     voltage {voltage_pu:.4} pu its electrical torque on the stable part of the \
                     torque-slip curve lies between {least_torque_pu:.4} and \
                     {largest_torque_pu:.4} pu, and no slip there meets its load torque \
                     ({load_torque_pu:.4} pu at synchronous speed)"
                ),
                "The load torque exceeds the largest torque of the machine at that voltage (its \
                 breakdown torque, which falls with the square of the voltage), or a negative \
                 load torque drives it beyond the largest torque as a generator. Lower the load \
                 torque, raise the voltage of the sources or lower the impedance between them \
                 and the machine, check the per-unit values of the equivalent circuit, or set \
                 \"initialization\": \"none\" with initial_slip to see where the machine settles.",
            )
            .about_components([component.clone()]),
            SimError::NonFinite { time_s, unknown } => Diagnostic::error(
                "E201",
                unknown.clone(),
                format!("{unknown} is not a finite number at t = {time_s:e} s"),
                "Check parameter magnitudes and the time step. Rows written before this time are kept.",
            ),
            SimError::SwitchingNotSettled {
                time_s,
                components,
                resolves,
            } => Diagnostic::error(
                "E202",
                components.join(", "),
                format!(
                    "the diode states did not settle at t = {time_s:e} s after {resolves} re-solutions of the step; \
                     changing: {}",
                    components.join(", ")
                ),
                "Look for diodes or switches connected in series or in parallel with nothing between them, \
                 and for loops made only of voltage sources and diodes. Raise on_resistance_ohm, lower \
                 off_resistance_ohm, put an RC snubber (resistor and capacitor in series) across the element, \
                 or reduce time_step_s.",
            ),
            SimError::IllConditioned { component, detail } => {
                let hint = if detail.contains("travel time") {
                    "Reduce time_step_s to at most the shortest travel time, or model the line as a pi_line."
                } else {
                    "Keep the zero-sequence resistance and inductance within about 1e9 times the \
                     positive-sequence values, and the entries of a matrix within that range of each \
                     other. For a branch without a zero-sequence path, a ratio of 1e6 is ample."
                };
                Diagnostic::error(
                    "E204",
                    component.clone(),
                    format!("\"{component}\" cannot be solved: {detail}"),
                    hint,
                )
            }
            SimError::OperatingPointNotConverged {
                time_s,
                components,
                iterations,
            } => Diagnostic::error(
                "E205",
                components.join(", "),
                format!(
                    "the operating points did not converge at t = {time_s:e} s after {iterations} \
                     solutions of the stage; still changing: {}",
                    components.join(", ")
                ),
                "The solution keeps moving between the segments of a piecewise-linear \
                 characteristic (or between the operating points of a machine). Give the \
                 characteristic points with strictly increasing values and no jump between \
                 neighbouring segments, reduce time_step_s, or put a small resistance in series \
                 with the element (or a small capacitance across it) so that its voltage cannot \
                 jump within a step.",
            ),
            SimError::ControlLoopNotConverged {
                time_s,
                blocks,
                iterations,
            } => Diagnostic::error(
                "E250",
                blocks.join(", "),
                format!(
                    "the loop of control blocks {} did not settle at t = {time_s:e} s after \
                     {iterations} passes",
                    blocks.join(" -> ")
                ),
                "The blocks of a loop are evaluated in turn until their outputs agree, which \
                 converges while the gain around the loop within one step, about \
                 time_step_s / 2 times the gain of the loop in 1/s, is below 1: reduce \
                 time_step_s or the gains. At t = 0, a block that starts in the steady state of \
                 its input needs a loop gain below 1 at s = 0: give its initial_input instead. \
                 A delay block of at least one time step in the loop removes the iteration.",
            ),
            SimError::SignalNotFinite {
                time_s,
                signal,
                block_type,
            } => Diagnostic::error(
                "E251",
                signal.clone(),
                format!(
                    "the control signal \"{signal}\" ({block_type}) is not a finite number at \
                     t = {time_s:e} s"
                ),
                "A quotient divided by 0 (give it minimum_denominator), a function left its \
                 domain (sqrt of a negative number, ln of 0: limit its input with a limiter; acos \
                 or asin of a value beyond +/-1: limit it with min(max(x, -1), 1); both sides of \
                 && and || are evaluated, so guard the value itself, as in sqrt(max(x, 0))), a \
                 pll could not be solved (time_step_s / 2 times its proportional_gain must be far \
                 below 1), or a signal grew without bound (check the signs of the feedback and \
                 the gains). Rows written before this time are kept.",
            ),
            SimError::Controller { time_s, message } => Diagnostic::error(
                "E252",
                "controller",
                format!("the controller failed at t = {time_s:e} s: {message}"),
                "Check that the controller callback returns finite numbers for existing control \
                 signals and does not raise an exception. Rows written before this time are kept.",
            ),
            SimError::Dll {
                time_s,
                block,
                function,
                message,
            } => Diagnostic::error(
                "E328",
                block.clone(),
                format!(
                    "the DLL of \"{block}\" returned an error from {function} at t = {time_s:e} \
                     s: {message}"
                ),
                "The message comes from the DLL: check the values of its parameters (parameters \
                 of the block, and the defaults of the DLL), its inputs, and what its \
                 documentation asks of the simulation (sample time, initial values). Rows written \
                 before this time are kept.",
            ),
            SimError::Output(e) => Diagnostic::error(
                "E210",
                "output",
                format!("writing the result failed: {e}"),
                "Check that the output directory is writable and has free space.",
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_have_no_doubled_spaces() {
        let variants = [
            SimError::Singular {
                time_s: 0.0,
                unknown: "V(n1)".to_string(),
                dependent_sources: Vec::new(),
            },
            SimError::Singular {
                time_s: 0.0,
                unknown: "I(E1)".to_string(),
                dependent_sources: vec!["E1".to_string()],
            },
            SimError::PhasorSingular {
                frequency_hz: 50.0,
                unknown: "V(n1)".to_string(),
            },
            SimError::NotUnique {
                equations: Equations::Run { time_s: 1e-4 },
                unknown: "V(n1)".to_string(),
                condition: 1.1e16,
                components: vec!["R1".to_string(), "G1".to_string()],
                cancelled: true,
            },
            SimError::NotUnique {
                equations: Equations::Dc,
                unknown: "V(n1)".to_string(),
                condition: f64::NAN,
                components: vec!["E1".to_string()],
                cancelled: false,
            },
            SimError::NotUnique {
                equations: Equations::Phasor { frequency_hz: 50.0 },
                unknown: "V(n1)".to_string(),
                condition: 2.0e15,
                components: Vec::new(),
                cancelled: true,
            },
            SimError::NonFinite {
                time_s: 1e-4,
                unknown: "V(n1)".to_string(),
            },
            SimError::NoSlip {
                component: "M1".to_string(),
                voltage_pu: 0.5,
                least_torque_pu: -1.0,
                largest_torque_pu: 1.0,
                load_torque_pu: 1.5,
            },
            SimError::DcOperatingPoint {
                unknown: None,
                components: vec!["PV1.dc".to_string()],
                detail: "the operating points did not settle".to_string(),
            },
            SimError::SwitchingNotSettled {
                time_s: 1e-4,
                components: vec!["D1".to_string()],
                resolves: 10,
            },
            SimError::IllConditioned {
                component: "Z1".to_string(),
                detail: "too large ratio".to_string(),
            },
            SimError::IllConditioned {
                component: "L1".to_string(),
                detail: "the travel time of mode 1 is 1e-6 s, shorter than the time step 1e-5 s"
                    .to_string(),
            },
            SimError::OperatingPointNotConverged {
                time_s: 1e-4,
                components: vec!["NL1".to_string()],
                iterations: 50,
            },
            SimError::ControlLoopNotConverged {
                time_s: 1e-4,
                blocks: vec!["a".to_string(), "b".to_string()],
                iterations: 100,
            },
            SimError::SignalNotFinite {
                time_s: 1e-4,
                signal: "s".to_string(),
                block_type: "quotient",
            },
            SimError::Controller {
                time_s: 1e-4,
                message: "callback raised an error".to_string(),
            },
            SimError::Dll {
                time_s: 0.0,
                block: "ctl".to_string(),
                function: "Model_Initialize",
                message: "bad parameter".to_string(),
            },
            SimError::Output(std::io::Error::other("disk full")),
        ];
        for err in variants {
            let d = err.to_diagnostic();
            assert!(!d.message.contains("  "), "{}: {}", d.code, d.message);
            assert!(!d.hint.contains("  "), "{}: {}", d.code, d.hint);
        }
    }
}
