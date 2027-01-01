//! Property-based tests for representation and solver invariance:
//!
//! 1. Bijective renaming of non-`gnd` nodes and components produces bit-identical
//!    results across `none` / `steady_state` and `2s-dirk` / `trapezoidal`.
//! 2. Permuting `components` and reversing terminal polarity `[a, b] -> [b, a]`
//!    on circuits with parallel R/L/C branches preserves voltages and (sign-adjusted)
//!    branch currents.
//! 3. `dense` and `sparse` linear solvers agree on random RLC ladders spanning
//!    both sides of `AUTO_SPARSE_UNKNOWNS`.
//! 4. Divided three-phase Bergeron-line circuits (`partitioning = "every_line"`)
//!    produce bit-identical outputs across thread counts and part-solving orders.

mod common;

use std::collections::HashMap;

use common::metamorphic::fingerprint;
use common::proptest_support::{
    arb_method, assert_all_finite, assert_runs_close, log_uniform, max_capacitance,
    max_voltage_scale, proptest_config, run_valid_model, run_valid_model_with, t0_current_floor,
    DEFAULT_CASES,
};
use openkeito_model::{
    BergeronLine, BusRef, Capacitor, Component, ComponentInitialization, CurrentSource, Impedance,
    Inductor, Initialization, LineParameters, LinearSolver, Method, Model, Output, Partitioning,
    Resistor, Simulation, Switch, Switching, ThreePhaseSource, Transformer, VoltageSource,
    Waveform, AUTO_SPARSE_UNKNOWNS, FORMAT, GROUND, VERSION,
};
use proptest::prelude::*;

// ---------------------------------------------------------------------------
// 1. Node and component renaming (bit-identical)

#[derive(Debug, Clone)]
struct RenameCase {
    r1: f64,
    r2: f64,
    r3: f64,
    l1: f64,
    c1: f64,
    v_amp: f64,
    v_phase_deg: f64,
    j_amp: f64,
    j_phase_deg: f64,
    f_hz: f64,
    v0_kv: f64,
    v1_kv: f64,
    s_mva: f64,
    z_pct: f64,
    r_frac: f64,
    i0: f64,
    v0: f64,
    dt: f64,
    method: Method,
    steady_state: bool,
    node_perm: Vec<usize>,
    comp_perm: Vec<usize>,
}

const RENAME_NODE_POOL: &[&str] = &["z_alpha", "a_beta", "m_gamma", "b_delta"];
const RENAME_COMP_POOL: &[&str] = &[
    "z_src", "a_r1", "y_r2", "b_l1", "x_c1", "c_tx", "w_r3", "d_cur",
];

fn arb_rename_case() -> BoxedStrategy<RenameCase> {
    (
        (
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
            log_uniform(1e-4, 0.5),
            log_uniform(1e-7, 1e-3),
        ),
        (
            -200.0f64..=200.0,
            -180.0f64..=180.0,
            -20.0f64..=20.0,
            -180.0f64..=180.0,
            prop_oneof![Just(50.0), Just(60.0)],
        ),
        (
            log_uniform(1.0, 110.0),
            log_uniform(1.0, 110.0),
            log_uniform(1.0, 50.0),
            2.0f64..=12.0,
            0.05f64..=0.3,
        ),
        (
            -10.0f64..=10.0,
            -50.0f64..=50.0,
            log_uniform(1e-5, 5e-4),
            arb_method(),
            any::<bool>(),
            Just((0..RENAME_NODE_POOL.len()).collect::<Vec<_>>()).prop_shuffle(),
            Just((0..RENAME_COMP_POOL.len()).collect::<Vec<_>>()).prop_shuffle(),
        ),
    )
        .prop_map(
            |(
                (r1, r2, r3, l1, c1),
                (v_amp, v_phase_deg, j_amp, j_phase_deg, f_hz),
                (v0_kv, v1_kv, s_mva, z_pct, r_frac),
                (i0, v0, dt, method, steady_state, node_perm, comp_perm),
            )| RenameCase {
                r1,
                r2,
                r3,
                l1,
                c1,
                v_amp,
                v_phase_deg,
                j_amp,
                j_phase_deg,
                f_hz,
                v0_kv,
                v1_kv,
                s_mva,
                z_pct,
                r_frac,
                i0,
                v0,
                dt,
                method,
                steady_state,
                node_perm,
                comp_perm,
            },
        )
        .boxed()
}

fn build_rename_model(
    case: &RenameCase,
    node_map: &HashMap<&str, String>,
    comp_map: &HashMap<&str, String>,
    steps: usize,
) -> Model {
    let n = |orig: &str| -> String {
        if orig == GROUND {
            GROUND.to_string()
        } else {
            node_map
                .get(orig)
                .cloned()
                .unwrap_or_else(|| orig.to_string())
        }
    };
    let c = |orig: &str| -> String {
        comp_map
            .get(orig)
            .cloned()
            .unwrap_or_else(|| orig.to_string())
    };

    let init = if case.steady_state {
        Initialization::SteadyState
    } else {
        Initialization::None
    };
    let (i0, v0) = if case.steady_state {
        (0.0, 0.0)
    } else {
        (case.i0, case.v0)
    };
    let j_wave = if case.steady_state {
        Waveform::Sine {
            amplitude: case.j_amp,
            frequency_hz: case.f_hz,
            phase_deg: case.j_phase_deg,
            offset: 0.0,
        }
    } else {
        Waveform::Dc { value: case.j_amp }
    };

    Model {
        format: FORMAT.to_string(),
        version: VERSION.to_string(),
        name: "rename_invariance".to_string(),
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
        components: vec![
            Component::VoltageSource(VoltageSource {
                name: c("V1"),
                nodes: [n("n1"), GROUND.to_string()],
                waveform: Waveform::Sine {
                    amplitude: case.v_amp,
                    frequency_hz: case.f_hz,
                    phase_deg: case.v_phase_deg,
                    offset: 0.0,
                },
                initialization: ComponentInitialization::Include,
            }),
            Component::Resistor(Resistor {
                name: c("R1"),
                nodes: [n("n1"), n("n2")],
                resistance_ohm: case.r1,
                initialization: ComponentInitialization::Include,
            }),
            Component::Resistor(Resistor {
                name: c("R2"),
                nodes: [n("n2"), GROUND.to_string()],
                resistance_ohm: case.r2,
                initialization: ComponentInitialization::Include,
            }),
            Component::Inductor(Inductor {
                name: c("L1"),
                nodes: [n("n2"), n("n3")],
                inductance_h: case.l1,
                initial_current_a: i0,
                artificial_line: false,
                initialization: ComponentInitialization::Include,
            }),
            Component::Capacitor(Capacitor {
                name: c("C1"),
                nodes: [n("n3"), GROUND.to_string()],
                capacitance_f: case.c1,
                initial_voltage_v: v0,
                initialization: ComponentInitialization::Include,
            }),
            Component::Transformer(Transformer {
                name: c("T1"),
                windings: vec![[n("n3"), GROUND.to_string()], [n("n4"), GROUND.to_string()]],
                rated_voltage_kv: vec![case.v0_kv, case.v1_kv],
                rated_power_mva: case.s_mva,
                rated_frequency_hz: case.f_hz,
                impedance_percent: Some(case.z_pct),
                resistance_percent: Some(case.z_pct * case.r_frac),
                short_circuit: Vec::new(),
                no_load_current_percent: 0.0,
                no_load_loss_kw: 0.0,
                magnetizing_leakage: None,
                saturation: None,
                tap_changes: Vec::new(),
                initialization: ComponentInitialization::Include,
            }),
            Component::Resistor(Resistor {
                name: c("R3"),
                nodes: [n("n4"), GROUND.to_string()],
                resistance_ohm: case.r3,
                initialization: ComponentInitialization::Include,
            }),
            Component::CurrentSource(CurrentSource {
                name: c("J1"),
                nodes: [GROUND.to_string(), n("n4")],
                waveform: j_wave,
                initialization: ComponentInitialization::Include,
            }),
        ],
        controls: Vec::new(),
        outputs: Some(vec![
            Output::NodeVoltage { node: n("n1") },
            Output::NodeVoltage { node: n("n2") },
            Output::NodeVoltage { node: n("n3") },
            Output::NodeVoltage { node: n("n4") },
            Output::BranchCurrent { component: c("V1") },
            Output::BranchCurrent { component: c("R1") },
            Output::BranchCurrent { component: c("L1") },
            Output::BranchCurrent { component: c("C1") },
            Output::BranchCurrent { component: c("T1") },
            Output::BranchCurrent { component: c("R3") },
        ]),
        frequency_scan: None,
    }
}

// ---------------------------------------------------------------------------
// 2. Permuting components, parallel R/L/C branches, and terminal polarity

#[derive(Debug, Clone)]
struct PermutePolarityCase {
    ra1: f64,
    ra2: f64,
    la1: f64,
    la2: f64,
    i0_a1: f64,
    i0_a2: f64,
    ca1: f64,
    ca2: f64,
    v0_a1: f64,
    v0_a2: f64,
    rg1: f64,
    rg2: f64,
    v_amp: f64,
    v_phase_deg: f64,
    f_hz: f64,
    j_dc: f64,
    dt: f64,
    method: Method,
    comp_perm: Vec<usize>,
    flips: [bool; 8],
}

fn arb_permute_polarity_case() -> BoxedStrategy<PermutePolarityCase> {
    (
        (
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
            log_uniform(1e-4, 0.5),
            log_uniform(1e-4, 0.5),
            -10.0f64..=10.0,
            -10.0f64..=10.0,
        ),
        (
            log_uniform(1e-7, 1e-3),
            log_uniform(1e-7, 1e-3),
            -50.0f64..=50.0,
            -50.0f64..=50.0,
            log_uniform(1.0, 1e3),
            log_uniform(1.0, 1e3),
        ),
        (
            -200.0f64..=200.0,
            -180.0f64..=180.0,
            prop_oneof![Just(50.0), Just(60.0)],
            -20.0f64..=20.0,
            log_uniform(1e-5, 5e-4),
            arb_method(),
        ),
        (
            Just((0..10usize).collect::<Vec<_>>()).prop_shuffle(),
            any::<[bool; 8]>(),
        ),
    )
        .prop_map(
            |(
                (ra1, ra2, la1, la2, i0_a1, i0_a2),
                (ca1, ca2, v0_a1, v0_a2, rg1, rg2),
                (v_amp, v_phase_deg, f_hz, j_dc, dt, method),
                (comp_perm, flips),
            )| PermutePolarityCase {
                ra1,
                ra2,
                la1,
                la2,
                i0_a1,
                i0_a2,
                ca1,
                ca2,
                v0_a1,
                v0_a2,
                rg1,
                rg2,
                v_amp,
                v_phase_deg,
                f_hz,
                j_dc,
                dt,
                method,
                comp_perm,
                flips,
            },
        )
        .boxed()
}

fn build_parallel_model(
    case: &PermutePolarityCase,
    perm: Option<&[usize]>,
    flips: [bool; 8],
    steps: usize,
) -> Model {
    let orient = |a: &str, b: &str, flip: bool| -> [String; 2] {
        if flip {
            [b.to_string(), a.to_string()]
        } else {
            [a.to_string(), b.to_string()]
        }
    };
    let sign = |flip: bool| if flip { -1.0 } else { 1.0 };

    let mut components = vec![
        Component::VoltageSource(VoltageSource {
            name: "V1".to_string(),
            nodes: ["n1".to_string(), GROUND.to_string()],
            waveform: Waveform::Sine {
                amplitude: case.v_amp,
                frequency_hz: case.f_hz,
                phase_deg: case.v_phase_deg,
                offset: 0.0,
            },
            initialization: ComponentInitialization::Include,
        }),
        Component::CurrentSource(CurrentSource {
            name: "J1".to_string(),
            nodes: [GROUND.to_string(), "n3".to_string()],
            waveform: Waveform::Dc { value: case.j_dc },
            initialization: ComponentInitialization::Include,
        }),
        // Parallel resistors between n1 and n2
        Component::Resistor(Resistor {
            name: "Ra1".to_string(),
            nodes: orient("n1", "n2", flips[0]),
            resistance_ohm: case.ra1,
            initialization: ComponentInitialization::Include,
        }),
        Component::Resistor(Resistor {
            name: "Ra2".to_string(),
            nodes: orient("n1", "n2", flips[1]),
            resistance_ohm: case.ra2,
            initialization: ComponentInitialization::Include,
        }),
        // Parallel inductors between n2 and n3
        Component::Inductor(Inductor {
            name: "La1".to_string(),
            nodes: orient("n2", "n3", flips[2]),
            inductance_h: case.la1,
            initial_current_a: sign(flips[2]) * case.i0_a1,
            artificial_line: false,
            initialization: ComponentInitialization::Include,
        }),
        Component::Inductor(Inductor {
            name: "La2".to_string(),
            nodes: orient("n2", "n3", flips[3]),
            inductance_h: case.la2,
            initial_current_a: sign(flips[3]) * case.i0_a2,
            artificial_line: false,
            initialization: ComponentInitialization::Include,
        }),
        // Parallel capacitors between n3 and gnd
        Component::Capacitor(Capacitor {
            name: "Ca1".to_string(),
            nodes: orient("n3", GROUND, flips[4]),
            capacitance_f: case.ca1,
            initial_voltage_v: sign(flips[4]) * case.v0_a1,
            initialization: ComponentInitialization::Include,
        }),
        Component::Capacitor(Capacitor {
            name: "Ca2".to_string(),
            nodes: orient("n3", GROUND, flips[5]),
            capacitance_f: case.ca2,
            initial_voltage_v: sign(flips[5]) * case.v0_a2,
            initialization: ComponentInitialization::Include,
        }),
        // Shunt resistors to gnd
        Component::Resistor(Resistor {
            name: "Rg1".to_string(),
            nodes: orient("n2", GROUND, flips[6]),
            resistance_ohm: case.rg1,
            initialization: ComponentInitialization::Include,
        }),
        Component::Resistor(Resistor {
            name: "Rg2".to_string(),
            nodes: orient("n3", GROUND, flips[7]),
            resistance_ohm: case.rg2,
            initialization: ComponentInitialization::Include,
        }),
    ];

    if let Some(order) = perm {
        components = order.iter().map(|&i| components[i].clone()).collect();
    }

    Model {
        format: FORMAT.to_string(),
        version: VERSION.to_string(),
        name: "permute_polarity".to_string(),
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
        components,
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
            Output::BranchCurrent {
                component: "V1".to_string(),
            },
            Output::BranchCurrent {
                component: "Ra1".to_string(),
            },
            Output::BranchCurrent {
                component: "Ra2".to_string(),
            },
            Output::BranchCurrent {
                component: "La1".to_string(),
            },
            Output::BranchCurrent {
                component: "La2".to_string(),
            },
            Output::BranchCurrent {
                component: "Ca1".to_string(),
            },
            Output::BranchCurrent {
                component: "Ca2".to_string(),
            },
            Output::BranchCurrent {
                component: "Rg1".to_string(),
            },
            Output::BranchCurrent {
                component: "Rg2".to_string(),
            },
        ]),
        frequency_scan: None,
    }
}

// ---------------------------------------------------------------------------
// 3. Dense vs sparse linear solver on random RLC ladders

#[derive(Debug, Clone)]
struct LadderStage {
    r_series: f64,
    l_series: f64,
    c_shunt: f64,
    r_shunt: f64,
}

#[derive(Debug, Clone)]
struct LadderCase {
    stages: Vec<LadderStage>,
    v_amp: f64,
    v_phase_deg: f64,
    f_hz: f64,
    dt: f64,
    method: Method,
}

fn arb_ladder_stage() -> impl Strategy<Value = LadderStage> {
    (
        log_uniform(0.5, 500.0),
        log_uniform(1e-4, 0.2),
        log_uniform(1e-7, 5e-4),
        log_uniform(10.0, 1e4),
    )
        .prop_map(|(r_series, l_series, c_shunt, r_shunt)| LadderStage {
            r_series,
            l_series,
            c_shunt,
            r_shunt,
        })
}

fn arb_ladder_case() -> BoxedStrategy<LadderCase> {
    (
        prop::collection::vec(arb_ladder_stage(), 4..=20),
        -200.0f64..=200.0,
        -180.0f64..=180.0,
        prop_oneof![Just(50.0), Just(60.0)],
        log_uniform(1e-5, 2e-4),
        arb_method(),
    )
        .prop_map(
            |(stages, v_amp, v_phase_deg, f_hz, dt, method)| LadderCase {
                stages,
                v_amp,
                v_phase_deg,
                f_hz,
                dt,
                method,
            },
        )
        .boxed()
}

fn build_ladder_model(case: &LadderCase, solver: LinearSolver, steps: usize) -> Model {
    let mut components = Vec::with_capacity(1 + 4 * case.stages.len());
    let mut outputs = Vec::new();

    components.push(Component::VoltageSource(VoltageSource {
        name: "V0".to_string(),
        nodes: ["n0".to_string(), GROUND.to_string()],
        waveform: Waveform::Sine {
            amplitude: case.v_amp,
            frequency_hz: case.f_hz,
            phase_deg: case.v_phase_deg,
            offset: 0.0,
        },
        initialization: ComponentInitialization::Include,
    }));
    outputs.push(Output::NodeVoltage {
        node: "n0".to_string(),
    });
    outputs.push(Output::BranchCurrent {
        component: "V0".to_string(),
    });

    for (k, st) in case.stages.iter().enumerate() {
        let left = format!("n{k}");
        let mid = format!("m{k}");
        let right = format!("n{}", k + 1);
        let l_name = format!("L{k}");
        let c_name = format!("C{k}");
        components.push(Component::Resistor(Resistor {
            name: format!("Rs{k}"),
            nodes: [left, mid.clone()],
            resistance_ohm: st.r_series,
            initialization: ComponentInitialization::Include,
        }));
        components.push(Component::Inductor(Inductor {
            name: l_name.clone(),
            nodes: [mid, right.clone()],
            inductance_h: st.l_series,
            initial_current_a: 0.0,
            artificial_line: false,
            initialization: ComponentInitialization::Include,
        }));
        components.push(Component::Capacitor(Capacitor {
            name: c_name.clone(),
            nodes: [right.clone(), GROUND.to_string()],
            capacitance_f: st.c_shunt,
            initial_voltage_v: 0.0,
            initialization: ComponentInitialization::Include,
        }));
        components.push(Component::Resistor(Resistor {
            name: format!("Rp{k}"),
            nodes: [right.clone(), GROUND.to_string()],
            resistance_ohm: st.r_shunt,
            initialization: ComponentInitialization::Include,
        }));
        outputs.push(Output::NodeVoltage { node: right });
        if k == 0 || k + 1 == case.stages.len() {
            outputs.push(Output::BranchCurrent { component: l_name });
            outputs.push(Output::BranchCurrent { component: c_name });
        }
    }

    Model {
        format: FORMAT.to_string(),
        version: VERSION.to_string(),
        name: "dense_vs_sparse_ladder".to_string(),
        description: String::new(),
        simulation: Simulation {
            time_step_s: case.dt,
            end_time_s: case.dt * steps as f64,
            method: case.method,
            output_interval_steps: None,
            initialization: Initialization::None,
            linear_solver: solver,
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

// ---------------------------------------------------------------------------
// 4. Divided Bergeron-line circuit: threads & part order (bit-identical)

#[derive(Debug, Clone)]
struct DividedBergeronCase {
    v_ll_rms: f64,
    f_hz: f64,
    angle_deg: f64,
    src_r1: f64,
    src_l1: f64,
    length_km: f64,
    r1_per_km: f64,
    l1_per_km: f64,
    c1_per_km: f64,
    r0_per_km: f64,
    l0_per_km: f64,
    c0_per_km: f64,
    r_load: f64,
    l_load: f64,
    c_load: f64,
    switch_step: Option<f64>,
    dt: f64,
    method: Method,
    switching: Switching,
}

fn arb_divided_bergeron_case() -> BoxedStrategy<DividedBergeronCase> {
    (
        (
            log_uniform(1e3, 230e3),
            prop_oneof![Just(50.0), Just(60.0)],
            -180.0f64..=180.0,
            log_uniform(0.1, 20.0),
            log_uniform(1e-3, 0.05),
        ),
        (
            20.0f64..=150.0,
            log_uniform(0.01, 0.2),
            log_uniform(0.8e-3, 1.8e-3),
            log_uniform(8e-9, 15e-9),
            log_uniform(0.05, 0.5),
            log_uniform(1.8e-3, 4.0e-3),
            log_uniform(5e-9, 12e-9),
        ),
        (
            log_uniform(20.0, 2e3),
            log_uniform(1e-3, 0.1),
            log_uniform(1e-7, 1e-4),
            prop::option::of(5.5f64..=25.5),
            log_uniform(5e-6, 20e-6),
            arb_method(),
            prop_oneof![Just(Switching::Grid), Just(Switching::Interpolated)],
        ),
    )
        .prop_map(
            |(
                (v_ll_rms, f_hz, angle_deg, src_r1, src_l1),
                (length_km, r1_per_km, l1_per_km, c1_per_km, r0_per_km, l0_per_km, c0_per_km),
                (r_load, l_load, c_load, switch_step, dt, method, switching),
            )| DividedBergeronCase {
                v_ll_rms,
                f_hz,
                angle_deg,
                src_r1,
                src_l1,
                length_km,
                r1_per_km,
                l1_per_km,
                c1_per_km,
                r0_per_km,
                l0_per_km,
                c0_per_km,
                r_load,
                l_load,
                c_load,
                switch_step,
                dt,
                method,
                switching,
            },
        )
        .boxed()
}

fn build_divided_bergeron_model(case: &DividedBergeronCase, steps: usize) -> Model {
    let mut components = vec![
        Component::ThreePhaseSource(ThreePhaseSource {
            name: "S1".to_string(),
            bus: BusRef::Bus("s".to_string()),
            neutral: GROUND.to_string(),
            line_voltage_rms_v: case.v_ll_rms,
            frequency_hz: case.f_hz,
            angle_deg: case.angle_deg,
            impedance: Some(Impedance::Sequence {
                r1_ohm: case.src_r1,
                l1_h: case.src_l1,
                r0_ohm: case.src_r1 * 2.0,
                l0_h: case.src_l1 * 2.0,
            }),
            initialization: ComponentInitialization::Include,
        }),
        Component::BergeronLine(BergeronLine {
            name: "LINE1".to_string(),
            buses: Some([BusRef::Bus("s".to_string()), BusRef::Bus("r".to_string())]),
            nodes: None,
            length_km: case.length_km,
            per_km: LineParameters::Sequence {
                r1_ohm_per_km: case.r1_per_km,
                l1_h_per_km: case.l1_per_km,
                c1_f_per_km: case.c1_per_km,
                r0_ohm_per_km: case.r0_per_km,
                l0_h_per_km: case.l0_per_km,
                c0_f_per_km: case.c0_per_km,
            },
            initialization: ComponentInitialization::Include,
        }),
    ];

    for phase in ["a", "b", "c"] {
        let r_node = format!("r.{phase}");
        let l_mid = format!("rl_{phase}");
        components.push(Component::Resistor(Resistor {
            name: format!("R_{phase}"),
            nodes: [r_node.clone(), l_mid.clone()],
            resistance_ohm: case.r_load,
            initialization: ComponentInitialization::Include,
        }));
        components.push(Component::Inductor(Inductor {
            name: format!("L_{phase}"),
            nodes: [l_mid, GROUND.to_string()],
            inductance_h: case.l_load,
            initial_current_a: 0.0,
            artificial_line: false,
            initialization: ComponentInitialization::Include,
        }));
        components.push(Component::Capacitor(Capacitor {
            name: format!("C_{phase}"),
            nodes: [r_node, GROUND.to_string()],
            capacitance_f: case.c_load,
            initial_voltage_v: 0.0,
            initialization: ComponentInitialization::Include,
        }));
    }

    if let Some(sw_step) = case.switch_step {
        components.push(Component::Switch(Switch {
            name: "SW_A".to_string(),
            nodes: ["r.a".to_string(), "sw_load".to_string()],
            initially_closed: false,
            close_time_s: Some(case.dt * sw_step),
            open_time_s: None,
            open_at_current_zero: true,
            command: None,
            close_at_voltage_zero: false,
            on_resistance_ohm: Some(0.1),
            off_resistance_ohm: None,
            initialization: ComponentInitialization::Include,
        }));
        components.push(Component::Resistor(Resistor {
            name: "R_SW".to_string(),
            nodes: ["sw_load".to_string(), GROUND.to_string()],
            resistance_ohm: case.r_load,
            initialization: ComponentInitialization::Include,
        }));
    }

    Model {
        format: FORMAT.to_string(),
        version: VERSION.to_string(),
        name: "divided_bergeron".to_string(),
        description: String::new(),
        simulation: Simulation {
            time_step_s: case.dt,
            end_time_s: case.dt * steps as f64,
            method: case.method,
            output_interval_steps: None,
            initialization: Initialization::None,
            linear_solver: LinearSolver::Auto,
            switching: Some(case.switching),
            partitioning: Some(Partitioning::EveryLine),
            threads: None,
        },
        components,
        controls: Vec::new(),
        outputs: Some(vec![
            Output::NodeVoltage {
                node: "s.a".to_string(),
            },
            Output::NodeVoltage {
                node: "s.b".to_string(),
            },
            Output::NodeVoltage {
                node: "s.c".to_string(),
            },
            Output::NodeVoltage {
                node: "r.a".to_string(),
            },
            Output::NodeVoltage {
                node: "r.b".to_string(),
            },
            Output::NodeVoltage {
                node: "r.c".to_string(),
            },
            Output::BranchCurrent {
                component: "LINE1".to_string(),
            },
        ]),
        frequency_scan: None,
    }
}

proptest! {
    #![proptest_config(proptest_config(DEFAULT_CASES))]

    #[test]
    fn renaming_nodes_and_components_is_bit_identical(case in arb_rename_case()) {
        let steps = 30usize;
        let empty = HashMap::new();
        let orig_model = build_rename_model(&case, &empty, &empty, steps);

        let orig_nodes = ["n1", "n2", "n3", "n4"];
        let orig_comps = ["V1", "R1", "R2", "L1", "C1", "T1", "R3", "J1"];

        let node_map: HashMap<&str, String> = orig_nodes
            .iter()
            .zip(&case.node_perm)
            .map(|(&old, &idx)| (old, RENAME_NODE_POOL[idx].to_string()))
            .collect();
        let comp_map: HashMap<&str, String> = orig_comps
            .iter()
            .zip(&case.comp_perm)
            .map(|(&old, &idx)| (old, RENAME_COMP_POOL[idx].to_string()))
            .collect();

        let renamed_model = build_rename_model(&case, &node_map, &comp_map, steps);

        let orig = run_valid_model(&orig_model);
        let renamed = run_valid_model(&renamed_model);
        assert_all_finite(&orig, "rename_orig");
        assert_all_finite(&renamed, "rename_renamed");

        assert_eq!(orig.rows.len(), renamed.rows.len());
        assert_eq!(orig.columns.len(), renamed.columns.len());

        for (row_idx, (&t_a, &t_b)) in orig.t.iter().zip(&renamed.t).enumerate() {
            assert_eq!(
                t_a.to_bits(),
                t_b.to_bits(),
                "timestamp bit mismatch at row {row_idx}: {t_a:e} vs {t_b:e}"
            );
            for (col_idx, (&va, &vb)) in orig.rows[row_idx]
                .iter()
                .zip(&renamed.rows[row_idx])
                .enumerate()
            {
                assert_eq!(
                    va.to_bits(),
                    vb.to_bits(),
                    "bit mismatch at row {row_idx} col `{}` (`{}`): {va:e} vs {vb:e}",
                    orig.columns[col_idx],
                    renamed.columns[col_idx],
                );
            }
        }

        assert_eq!(orig.stats.steps, renamed.stats.steps);
        assert_eq!(orig.stats.rows, renamed.stats.rows);
        assert_eq!(orig.stats.factorizations, renamed.stats.factorizations);
        assert_eq!(orig.stats.solves, renamed.stats.solves);
        assert_eq!(
            orig.stats.max_condition_estimate.to_bits(),
            renamed.stats.max_condition_estimate.to_bits()
        );
    }

    #[test]
    fn permuting_components_parallel_branches_and_terminal_polarity_preserves_solution(
        case in arb_permute_polarity_case()
    ) {
        let steps = 40usize;
        let base_model = build_parallel_model(&case, None, [false; 8], steps);
        let transformed_model =
            build_parallel_model(&case, Some(&case.comp_perm), case.flips, steps);

        let base = run_valid_model(&base_model);
        let transformed = run_valid_model(&transformed_model);
        assert_all_finite(&base, "permute_base");
        assert_all_finite(&transformed, "permute_transformed");

        let passive_names = ["Ra1", "Ra2", "La1", "La2", "Ca1", "Ca2", "Rg1", "Rg2"];
        let flip_by_col: HashMap<String, f64> = passive_names
            .iter()
            .zip(case.flips)
            .map(|(name, flipped)| (format!("I({name})"), if flipped { -1.0 } else { 1.0 }))
            .collect();

        let col_map: Vec<(usize, f64)> = base
            .columns
            .iter()
            .map(|name| {
                let idx = transformed.col(name);
                let sign = *flip_by_col.get(name).unwrap_or(&1.0);
                (idx, sign)
            })
            .collect();

        let c_max = max_capacitance(&base_model);
        let v_max = max_voltage_scale(&base_model, &base)
            .max(max_voltage_scale(&transformed_model, &transformed));
        let tau_t0 = t0_current_floor(c_max, v_max, case.dt);

        assert_runs_close(
            "permute_polarity",
            &base,
            &transformed,
            case.method,
            tau_t0,
            &col_map,
        );
    }

    #[test]
    fn dense_and_sparse_solvers_agree_on_random_ladders(case in arb_ladder_case()) {
        let steps = 30usize;
        let dense_model = build_ladder_model(&case, LinearSolver::Dense, steps);
        let sparse_model = build_ladder_model(&case, LinearSolver::Sparse, steps);

        let dense = run_valid_model(&dense_model);
        let sparse = run_valid_model(&sparse_model);
        assert_all_finite(&dense, "ladder_dense");
        assert_all_finite(&sparse, "ladder_sparse");

        assert_eq!(dense.stats.linear_solver, "dense");
        assert_eq!(sparse.stats.linear_solver, "sparse");
        assert_eq!(dense.stats.unknowns, sparse.stats.unknowns);
        // Sanity check that the stage range 4..=20 genuinely spans AUTO_SPARSE_UNKNOWNS (16).
        let expected_unknowns = 2 * case.stages.len() + 2;
        assert_eq!(dense.stats.unknowns, expected_unknowns);
        if case.stages.len() >= 8 {
            assert!(dense.stats.unknowns >= AUTO_SPARSE_UNKNOWNS);
        }

        let col_map: Vec<(usize, f64)> = (0..dense.columns.len()).map(|i| (i, 1.0)).collect();
        let c_max = max_capacitance(&dense_model);
        let v_max = max_voltage_scale(&dense_model, &dense)
            .max(max_voltage_scale(&sparse_model, &sparse));
        let tau_t0 = t0_current_floor(c_max, v_max, case.dt);

        assert_runs_close(
            "dense_vs_sparse",
            &dense,
            &sparse,
            case.method,
            tau_t0,
            &col_map,
        );
    }

    #[test]
    fn divided_bergeron_circuit_threads_and_part_order_bit_identical(
        case in arb_divided_bergeron_case()
    ) {
        let steps = 40usize;
        let model = build_divided_bergeron_model(&case, steps);

        let single = run_valid_model_with(&model, 1, 0);
        let parallel = run_valid_model_with(&model, 2, 1);
        assert_all_finite(&single, "bergeron_1t");
        assert_all_finite(&parallel, "bergeron_2t");

        assert!(
            single.stats.parts >= 2,
            "expected Bergeron line to divide circuit into >= 2 parts, got {}",
            single.stats.parts
        );
        assert_eq!(single.stats.parts, parallel.stats.parts);

        let fp_single = fingerprint(&single);
        let fp_parallel = fingerprint(&parallel);
        assert_eq!(
            fp_single.0, fp_parallel.0,
            "divided Bergeron rows differ between (threads=1, order=0) and (threads=2, order=1)"
        );
        assert_eq!(
            fp_single.1, fp_parallel.1,
            // spaced on purpose: the two counts are in a column.
            "divided Bergeron events/counts differ:\n  single:   {}\n  parallel: {}",
            fp_single.1, fp_parallel.1
        );
    }
}
