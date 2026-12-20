//! Property-based tests for linearity (homogeneity and superposition) of
//! linear circuits with independent sources, dependent sources (`vcvs`),
//! transformers, and optional steady-state initialization.

mod common;

use common::proptest_support::{
    arb_method, assert_all_finite, column_kind, kind_peak, log_uniform, max_capacitance,
    max_voltage_scale, proptest_config, run_valid_model, step_rel_tol, t0_current_floor,
    DEFAULT_CASES,
};
use common::{run_sim, Run};
use openkeito_core::Simulator;
use openkeito_model::{
    Capacitor, Component, ComponentInitialization, CurrentSource, Inductor, Initialization,
    LinearSolver, Method, Model, Output, Resistor, Simulation, Switching, Transformer, Vcvs,
    VoltageSource, Waveform, FORMAT, GROUND, VERSION,
};
use proptest::prelude::*;

/// Runs a valid linear model with `with_start_trial(false)` so that the
/// trapezoidal rule's data-dependent start-trial branch (which switches step 1
/// to backward-Euler half-steps based on the waveform shape) cannot pick
/// different step-1 integrators across the three superposition runs.
fn run_linear_fixed_schedule(model: &Model) -> Run {
    let sim = Simulator::from_model(model)
        .unwrap_or_else(|diags| panic!("structurally valid model failed to build: {diags:#?}"))
        .with_start_trial(false);
    run_sim(sim, model.simulation.time_step_s)
}

#[derive(Debug, Clone)]
struct HomogeneityCase {
    r1: f64,
    r2: f64,
    r3: f64,
    r4: f64,
    r5: f64,
    l1: f64,
    c1: f64,
    c2: f64,
    v_amp: f64,
    v_phase_deg: f64,
    v_offset: f64,
    f_hz: f64,
    j_amp: f64,
    j_phase_deg: f64,
    i0: f64,
    v0: f64,
    v0_c2: f64,
    vcvs_gain: Option<f64>,
    scale_k: f64,
    dt: f64,
    method: Method,
    steady_state: bool,
}

fn arb_homogeneity_case() -> BoxedStrategy<HomogeneityCase> {
    let scale_k = (
        prop_oneof![Just(-1.0_f64), Just(1.0_f64)],
        log_uniform(1e-2, 1e3),
    )
        .prop_map(|(s, m)| s * m);

    (
        (
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
            log_uniform(1e-4, 0.5),
            log_uniform(1e-7, 1e-3),
            log_uniform(1e-7, 1e-3),
        ),
        (
            -200.0f64..=200.0,
            -180.0f64..=180.0,
            -50.0f64..=50.0,
            prop_oneof![Just(50.0), Just(60.0), 40.0f64..=200.0],
            -20.0f64..=20.0,
            -180.0f64..=180.0,
        ),
        (
            -10.0f64..=10.0,
            -100.0f64..=100.0,
            -100.0f64..=100.0,
            prop::option::of(-5.0f64..=5.0),
            scale_k,
            log_uniform(1e-5, 5e-4),
            arb_method(),
            any::<bool>(),
        ),
    )
        .prop_map(
            |(
                (r1, r2, r3, r4, r5, l1, c1, c2),
                (v_amp, v_phase_deg, v_offset, f_hz, j_amp, j_phase_deg),
                (i0, v0, v0_c2, vcvs_gain, scale_k, dt, method, steady_state),
            )| HomogeneityCase {
                r1,
                r2,
                r3,
                r4,
                r5,
                l1,
                c1,
                c2,
                v_amp,
                v_phase_deg,
                v_offset,
                f_hz,
                j_amp,
                j_phase_deg,
                i0,
                v0,
                v0_c2,
                vcvs_gain,
                scale_k,
                dt,
                method,
                steady_state,
            },
        )
        .boxed()
}

fn build_homogeneity_model(case: &HomogeneityCase, k: f64, steps: usize) -> Model {
    let init = if case.steady_state {
        Initialization::SteadyState
    } else {
        Initialization::None
    };

    // For steady_state, both sources share frequency `f_hz` (and zero initial state
    // overrides); for `none`, `J1` is DC and initial states `(i0, v0)` are active.
    let v_wave = Waveform::Sine {
        amplitude: k * case.v_amp,
        frequency_hz: case.f_hz,
        phase_deg: case.v_phase_deg,
        offset: if case.steady_state {
            0.0
        } else {
            k * case.v_offset
        },
    };
    let j_wave = if case.steady_state {
        Waveform::Sine {
            amplitude: k * case.j_amp,
            frequency_hz: case.f_hz,
            phase_deg: case.j_phase_deg,
            offset: 0.0,
        }
    } else {
        Waveform::Dc {
            value: k * case.j_amp,
        }
    };

    let (i0, v0, v0_c2) = if case.steady_state {
        (0.0, 0.0, 0.0)
    } else {
        (k * case.i0, k * case.v0, k * case.v0_c2)
    };

    let mut components = vec![
        Component::VoltageSource(VoltageSource {
            name: "V1".to_string(),
            nodes: ["n1".to_string(), GROUND.to_string()],
            waveform: v_wave,
            initialization: ComponentInitialization::Include,
        }),
        Component::Resistor(Resistor {
            name: "R1".to_string(),
            nodes: ["n1".to_string(), "n2".to_string()],
            resistance_ohm: case.r1,
            initialization: ComponentInitialization::Include,
        }),
        Component::Resistor(Resistor {
            name: "R2".to_string(),
            nodes: ["n2".to_string(), GROUND.to_string()],
            resistance_ohm: case.r2,
            initialization: ComponentInitialization::Include,
        }),
        Component::Inductor(Inductor {
            name: "L1".to_string(),
            nodes: ["n2".to_string(), "n3".to_string()],
            inductance_h: case.l1,
            initial_current_a: i0,
            artificial_line: false,
            initialization: ComponentInitialization::Include,
        }),
        Component::Capacitor(Capacitor {
            name: "C1".to_string(),
            nodes: ["n3".to_string(), GROUND.to_string()],
            capacitance_f: case.c1,
            initial_voltage_v: v0,
            initialization: ComponentInitialization::Include,
        }),
        Component::Resistor(Resistor {
            name: "R3".to_string(),
            nodes: ["n3".to_string(), GROUND.to_string()],
            resistance_ohm: case.r3,
            initialization: ComponentInitialization::Include,
        }),
        Component::CurrentSource(CurrentSource {
            name: "J1".to_string(),
            nodes: [GROUND.to_string(), "n3".to_string()],
            waveform: j_wave,
            initialization: ComponentInitialization::Include,
        }),
    ];

    let mut outputs = vec![
        Output::NodeVoltage {
            node: "n1".to_string(),
        },
        Output::NodeVoltage {
            node: "n2".to_string(),
        },
        Output::NodeVoltage {
            node: "n3".to_string(),
        },
        Output::BranchCurrent {
            component: "V1".to_string(),
        },
        Output::BranchCurrent {
            component: "L1".to_string(),
        },
        Output::BranchCurrent {
            component: "C1".to_string(),
        },
    ];

    if let Some(gain) = case.vcvs_gain {
        components.push(Component::Vcvs(Vcvs {
            name: "E1".to_string(),
            control: ["n2".to_string(), GROUND.to_string()],
            output: ["n4".to_string(), GROUND.to_string()],
            gain_v_per_v: gain,
            initialization: ComponentInitialization::Include,
        }));
        components.push(Component::Resistor(Resistor {
            name: "R4".to_string(),
            nodes: ["n4".to_string(), "n5".to_string()],
            resistance_ohm: case.r4,
            initialization: ComponentInitialization::Include,
        }));
        components.push(Component::Resistor(Resistor {
            name: "R5".to_string(),
            nodes: ["n5".to_string(), GROUND.to_string()],
            resistance_ohm: case.r5,
            initialization: ComponentInitialization::Include,
        }));
        components.push(Component::Capacitor(Capacitor {
            name: "C2".to_string(),
            nodes: ["n5".to_string(), GROUND.to_string()],
            capacitance_f: case.c2,
            initial_voltage_v: v0_c2,
            initialization: ComponentInitialization::Include,
        }));
        outputs.push(Output::NodeVoltage {
            node: "n4".to_string(),
        });
        outputs.push(Output::NodeVoltage {
            node: "n5".to_string(),
        });
        outputs.push(Output::BranchCurrent {
            component: "E1".to_string(),
        });
        outputs.push(Output::BranchCurrent {
            component: "C2".to_string(),
        });
    }

    Model {
        format: FORMAT.to_string(),
        version: VERSION.to_string(),
        name: "homogeneity".to_string(),
        description: String::new(),
        simulation: Simulation {
            time_step_s: case.dt,
            end_time_s: case.dt * steps as f64,
            method: case.method,
            output_interval_steps: None,
            initialization: init,
            linear_solver: LinearSolver::Auto,
            switching: Some(Switching::Interpolated),
            partitioning: None,
            threads: None,
        },
        components,
        controls: Vec::new(),
        outputs: Some(outputs),
        frequency_scan: None,
    }
}

#[derive(Debug, Clone)]
enum V1Spec {
    Sine {
        amplitude: f64,
        frequency_hz: f64,
        phase_deg: f64,
    },
    Step {
        step_frac: f64,
        after: f64,
    },
}

#[derive(Debug, Clone)]
struct SuperpositionCase {
    r1: f64,
    r2: f64,
    r3: f64,
    r4: f64,
    l1: f64,
    l2: f64,
    c1: f64,
    c2: f64,
    v0_kv: f64,
    v1_kv: f64,
    s_mva: f64,
    tx_f_hz: f64,
    z_pct: f64,
    r_frac: f64,
    v1_spec: V1Spec,
    ramp_peak: f64,
    ramp_front_steps: f64,
    ramp_half_mult: Option<f64>,
    ramp_start_steps: f64,
    coeff_a: f64,
    coeff_b: f64,
    dt: f64,
    method: Method,
}

fn arb_superposition_case() -> BoxedStrategy<SuperpositionCase> {
    let v1_spec = prop_oneof![
        (
            -200.0f64..=200.0,
            prop_oneof![Just(50.0), Just(60.0), 25.0f64..=200.0],
            -180.0f64..=180.0,
        )
            .prop_map(|(amplitude, frequency_hz, phase_deg)| V1Spec::Sine {
                amplitude,
                frequency_hz,
                phase_deg,
            }),
        (3.0f64..=25.0, -200.0f64..=200.0)
            .prop_map(|(step_frac, after)| V1Spec::Step { step_frac, after }),
    ];

    (
        (
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
            log_uniform(1e-4, 0.5),
            log_uniform(1e-4, 0.5),
            log_uniform(1e-7, 1e-3),
            log_uniform(1e-7, 1e-3),
        ),
        (
            log_uniform(0.4, 230.0),
            log_uniform(0.4, 230.0),
            log_uniform(0.1, 100.0),
            prop_oneof![Just(50.0), Just(60.0)],
            1.0f64..=15.0,
            0.0f64..=0.3,
        ),
        (
            v1_spec,
            -50.0f64..=50.0,
            2.0f64..=15.0,
            prop::option::of(log_uniform(1.2, 10.0)),
            0.0f64..=10.0,
            -50.0f64..=50.0,
            -50.0f64..=50.0,
            log_uniform(1e-5, 5e-4),
            arb_method(),
        ),
    )
        .prop_map(
            |(
                (r1, r2, r3, r4, l1, l2, c1, c2),
                (v0_kv, v1_kv, s_mva, tx_f_hz, z_pct, r_frac),
                (
                    v1_spec,
                    ramp_peak,
                    ramp_front_steps,
                    ramp_half_mult,
                    ramp_start_steps,
                    coeff_a,
                    coeff_b,
                    dt,
                    method,
                ),
            )| SuperpositionCase {
                r1,
                r2,
                r3,
                r4,
                l1,
                l2,
                c1,
                c2,
                v0_kv,
                v1_kv,
                s_mva,
                tx_f_hz,
                z_pct,
                r_frac,
                v1_spec,
                ramp_peak,
                ramp_front_steps,
                ramp_half_mult,
                ramp_start_steps,
                coeff_a,
                coeff_b,
                dt,
                method,
            },
        )
        .boxed()
}

fn build_superposition_model(
    case: &SuperpositionCase,
    scale_v1: f64,
    scale_j1: f64,
    steps: usize,
) -> Model {
    // Keep the Step element present with before = after = 0.0 when scale_v1 == 0
    // so that trapezoidal half-step handling at `time_s` matches across all runs.
    let v1_wave = match case.v1_spec {
        V1Spec::Sine {
            amplitude,
            frequency_hz,
            phase_deg,
        } => Waveform::Sine {
            amplitude: scale_v1 * amplitude,
            frequency_hz,
            phase_deg,
            offset: 0.0,
        },
        V1Spec::Step { step_frac, after } => Waveform::Step {
            time_s: case.dt * step_frac,
            before: 0.0,
            after: scale_v1 * after,
        },
    };

    let front_time_s = case.dt * case.ramp_front_steps;
    let j1_wave = Waveform::Ramp {
        peak: scale_j1 * case.ramp_peak,
        front_time_s,
        half_value_time_s: case.ramp_half_mult.map(|m| front_time_s * m),
        start_time_s: case.dt * case.ramp_start_steps,
    };

    let r_pct = case.z_pct * case.r_frac;

    Model {
        format: FORMAT.to_string(),
        version: VERSION.to_string(),
        name: "superposition".to_string(),
        description: String::new(),
        simulation: Simulation {
            time_step_s: case.dt,
            end_time_s: case.dt * steps as f64,
            method: case.method,
            output_interval_steps: None,
            initialization: Initialization::None,
            linear_solver: LinearSolver::Auto,
            switching: Some(Switching::Interpolated),
            partitioning: None,
            threads: None,
        },
        components: vec![
            Component::VoltageSource(VoltageSource {
                name: "V1".to_string(),
                nodes: ["n1".to_string(), GROUND.to_string()],
                waveform: v1_wave,
                initialization: ComponentInitialization::Include,
            }),
            Component::Resistor(Resistor {
                name: "R1".to_string(),
                nodes: ["n1".to_string(), "n2".to_string()],
                resistance_ohm: case.r1,
                initialization: ComponentInitialization::Include,
            }),
            Component::Inductor(Inductor {
                name: "L1".to_string(),
                nodes: ["n2".to_string(), "n3".to_string()],
                inductance_h: case.l1,
                initial_current_a: 0.0,
                artificial_line: false,
                initialization: ComponentInitialization::Include,
            }),
            Component::Capacitor(Capacitor {
                name: "C1".to_string(),
                nodes: ["n3".to_string(), GROUND.to_string()],
                capacitance_f: case.c1,
                initial_voltage_v: 0.0,
                initialization: ComponentInitialization::Include,
            }),
            Component::Resistor(Resistor {
                name: "R2".to_string(),
                nodes: ["n3".to_string(), GROUND.to_string()],
                resistance_ohm: case.r2,
                initialization: ComponentInitialization::Include,
            }),
            Component::Transformer(Transformer {
                name: "T1".to_string(),
                windings: vec![
                    ["n3".to_string(), GROUND.to_string()],
                    ["n4".to_string(), GROUND.to_string()],
                ],
                rated_voltage_kv: vec![case.v0_kv, case.v1_kv],
                rated_power_mva: case.s_mva,
                rated_frequency_hz: case.tx_f_hz,
                impedance_percent: Some(case.z_pct),
                resistance_percent: Some(r_pct),
                short_circuit: Vec::new(),
                no_load_current_percent: 0.0,
                no_load_loss_kw: 0.0,
                magnetizing_leakage: None,
                saturation: None,
                tap_changes: Vec::new(),
                initialization: ComponentInitialization::Include,
            }),
            Component::Resistor(Resistor {
                name: "R3".to_string(),
                nodes: ["n4".to_string(), GROUND.to_string()],
                resistance_ohm: case.r3,
                initialization: ComponentInitialization::Include,
            }),
            Component::Capacitor(Capacitor {
                name: "C2".to_string(),
                nodes: ["n4".to_string(), GROUND.to_string()],
                capacitance_f: case.c2,
                initial_voltage_v: 0.0,
                initialization: ComponentInitialization::Include,
            }),
            Component::Inductor(Inductor {
                name: "L2".to_string(),
                nodes: ["n4".to_string(), "n5".to_string()],
                inductance_h: case.l2,
                initial_current_a: 0.0,
                artificial_line: false,
                initialization: ComponentInitialization::Include,
            }),
            Component::Resistor(Resistor {
                name: "R4".to_string(),
                nodes: ["n5".to_string(), GROUND.to_string()],
                resistance_ohm: case.r4,
                initialization: ComponentInitialization::Include,
            }),
            Component::CurrentSource(CurrentSource {
                name: "J1".to_string(),
                nodes: [GROUND.to_string(), "n5".to_string()],
                waveform: j1_wave,
                initialization: ComponentInitialization::Include,
            }),
        ],
        controls: Vec::new(),
        outputs: Some(vec![
            Output::NodeVoltage {
                node: "n1".to_string(),
            },
            Output::NodeVoltage {
                node: "n2".to_string(),
            },
            Output::NodeVoltage {
                node: "n3".to_string(),
            },
            Output::NodeVoltage {
                node: "n4".to_string(),
            },
            Output::NodeVoltage {
                node: "n5".to_string(),
            },
            Output::BranchCurrent {
                component: "V1".to_string(),
            },
            Output::BranchCurrent {
                component: "L1".to_string(),
            },
            Output::BranchCurrent {
                component: "C1".to_string(),
            },
            Output::BranchCurrent {
                component: "T1".to_string(),
            },
            Output::BranchCurrent {
                component: "C2".to_string(),
            },
            Output::BranchCurrent {
                component: "L2".to_string(),
            },
        ]),
        frequency_scan: None,
    }
}

proptest! {
    #![proptest_config(proptest_config(DEFAULT_CASES))]

    #[test]
    fn linear_circuit_homogeneity_scales_response(case in arb_homogeneity_case()) {
        let steps = 40usize;
        let base_model = build_homogeneity_model(&case, 1.0, steps);
        let scaled_model = build_homogeneity_model(&case, case.scale_k, steps);

        let base = run_valid_model(&base_model);
        let scaled = run_valid_model(&scaled_model);
        assert_all_finite(&base, "homogeneity_base");
        assert_all_finite(&scaled, "homogeneity_scaled");

        assert_eq!(base.columns, scaled.columns);
        assert_eq!(base.rows.len(), scaled.rows.len());

        let kappa = base
            .stats
            .max_condition_estimate
            .max(scaled.stats.max_condition_estimate)
            .max(1.0);
        let rel_tol = step_rel_tol(base.stats.steps, kappa);

        let c_max = max_capacitance(&scaled_model);
        let v_max = max_voltage_scale(&scaled_model, &scaled)
            .max(case.scale_k.abs() * max_voltage_scale(&base_model, &base));
        let tau_t0 = t0_current_floor(c_max, v_max, case.dt);

        for (col_idx, col_name) in base.columns.iter().enumerate() {
            let kind = column_kind(col_name);
            let peak = kind_peak(&[(&scaled, 1.0)], kind)
                .max(kind_peak(&[(&base, case.scale_k)], kind));
            let is_current = kind == "I";

            for (row_idx, (r_base, r_scaled)) in base.rows.iter().zip(&scaled.rows).enumerate() {
                let expected = case.scale_k * r_base[col_idx];
                let actual = r_scaled[col_idx];
                let floor = if is_current && (case.method == Method::Trapezoidal || row_idx == 0) {
                    tau_t0
                } else {
                    0.0
                };
                let bound = (rel_tol * peak).max(floor);
                let diff = (expected - actual).abs();
                assert!(
                    diff <= bound,
                    "homogeneity mismatch col `{col_name}` row {row_idx} (t={:e}, method={:?}, \
                     steady_state={}, k={:e}): k*base={expected:e}, scaled={actual:e}, \
                     diff={diff:e} > bound={bound:e} (rel_tol={rel_tol:e}, peak={peak:e}, \
                     floor={floor:e}, kappa={kappa:e})",
                    base.t[row_idx],
                    case.method,
                    case.steady_state,
                    case.scale_k,
                );
            }
        }
    }

    #[test]
    fn linear_circuit_superposition_two_sources(case in arb_superposition_case()) {
        let steps = 40usize;
        let model1 = build_superposition_model(&case, 1.0, 0.0, steps);
        let model2 = build_superposition_model(&case, 0.0, 1.0, steps);
        let model_comb = build_superposition_model(&case, case.coeff_a, case.coeff_b, steps);

        let run1 = run_linear_fixed_schedule(&model1);
        let run2 = run_linear_fixed_schedule(&model2);
        let comb = run_linear_fixed_schedule(&model_comb);

        assert_all_finite(&run1, "superposition_u1");
        assert_all_finite(&run2, "superposition_u2");
        assert_all_finite(&comb, "superposition_comb");

        assert_eq!(run1.columns, comb.columns);
        assert_eq!(run2.columns, comb.columns);
        assert_eq!(run1.rows.len(), comb.rows.len());
        assert_eq!(run2.rows.len(), comb.rows.len());

        let kappa = run1
            .stats
            .max_condition_estimate
            .max(run2.stats.max_condition_estimate)
            .max(comb.stats.max_condition_estimate)
            .max(1.0);
        let rel_tol = step_rel_tol(comb.stats.steps, kappa);

        let c_max = max_capacitance(&model_comb);
        let v_max = max_voltage_scale(&model_comb, &comb).max(
            case.coeff_a.abs() * max_voltage_scale(&model1, &run1)
                + case.coeff_b.abs() * max_voltage_scale(&model2, &run2),
        );
        let tau_t0 = t0_current_floor(c_max, v_max, case.dt);

        for (col_idx, col_name) in comb.columns.iter().enumerate() {
            let kind = column_kind(col_name);
            let peak = kind_peak(&[(&comb, 1.0)], kind)
                .max(kind_peak(&[(&run1, case.coeff_a), (&run2, case.coeff_b)], kind));
            let is_current = kind == "I";

            for row_idx in 0..comb.rows.len() {
                let expected =
                    case.coeff_a * run1.rows[row_idx][col_idx] + case.coeff_b * run2.rows[row_idx][col_idx];
                let actual = comb.rows[row_idx][col_idx];
                let floor = if is_current && (case.method == Method::Trapezoidal || row_idx == 0) {
                    tau_t0
                } else {
                    0.0
                };
                let bound = (rel_tol * peak).max(floor);
                let diff = (expected - actual).abs();
                assert!(
                    diff <= bound,
                    "superposition mismatch col `{col_name}` row {row_idx} (t={:e}, method={:?}, \
                     a={:e}, b={:e}): a*y1+b*y2={expected:e}, comb={actual:e}, diff={diff:e} > \
                     bound={bound:e} (rel_tol={rel_tol:e}, peak={peak:e}, floor={floor:e}, \
                     kappa={kappa:e})",
                    comb.t[row_idx],
                    case.method,
                    case.coeff_a,
                    case.coeff_b,
                );
            }
        }
    }
}
