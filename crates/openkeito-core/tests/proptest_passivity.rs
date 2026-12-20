//! Property-based tests for passivity, energy non-increase, and numerical
//! stability of source-free linear passive circuits.
//!
//! For any source-free linear passive circuit with positive `R, L, C`, positive
//! definite coupled RL matrices, and positive definite linear transformer
//! leakage, the state-space matrix in energy coordinates `u = L^(1/2) i`,
//! `w = C^(1/2) v` satisfies `A + A^T <= 0`. Because both `2s-dirk` (L-stable)
//! and `trapezoidal` (A-stable) satisfy `|R(z)| <= 1` on the closed left
//! half-plane, von Neumann's inequality guarantees that the stored energy
//! `E(t_n)` is non-increasing at every step for any time step `h > 0`.

mod common;

use std::f64::consts::PI;

use common::proptest_support::{
    arb_method, assert_all_finite, log_uniform, proptest_config, run_valid_model, DEFAULT_CASES,
};
use openkeito_model::{
    Capacitor, Component, ComponentInitialization, CoupledRl, Impedance, Inductor, Initialization,
    LinearSolver, Method, Model, Output, Resistor, ShortCircuit, Simulation, Switch, Switching,
    Transformer, FORMAT, GROUND, VERSION,
};
use proptest::prelude::*;

fn node_name(idx: usize) -> String {
    if idx == 0 {
        GROUND.to_string()
    } else {
        format!("n{idx}")
    }
}

fn distinct_pair(total_nodes: usize) -> impl Strategy<Value = (usize, usize)> {
    (0..total_nodes, 1..total_nodes).prop_map(move |(a, offset)| (a, (a + offset) % total_nodes))
}

#[derive(Debug, Clone)]
enum PassiveBranch {
    Resistor { a: usize, b: usize, r: f64 },
    Inductor { a: usize, b: usize, l: f64, i0: f64 },
    Capacitor { a: usize, b: usize, c: f64, v0: f64 },
}

fn arb_rlc_branch(
    endpoints: BoxedStrategy<(usize, usize)>,
    allow_resistor: bool,
) -> BoxedStrategy<PassiveBranch> {
    let inductor = (endpoints.clone(), log_uniform(1e-5, 1.0), -50.0f64..=50.0)
        .prop_map(|((a, b), l, i0)| PassiveBranch::Inductor { a, b, l, i0 });
    let capacitor = (endpoints.clone(), log_uniform(1e-8, 1e-2), -50.0f64..=50.0)
        .prop_map(|((a, b), c, v0)| PassiveBranch::Capacitor { a, b, c, v0 });
    if allow_resistor {
        let resistor = (endpoints, log_uniform(1e-2, 1e4))
            .prop_map(|((a, b), r)| PassiveBranch::Resistor { a, b, r });
        prop_oneof![resistor, inductor, capacitor].boxed()
    } else {
        prop_oneof![inductor, capacitor].boxed()
    }
}

#[derive(Debug, Clone)]
struct PassiveRlcCase {
    n_nodes: usize,
    branches: Vec<PassiveBranch>,
    dt: f64,
    method: Method,
}

fn arb_passive_rlc_case(
    min_nodes: usize,
    max_nodes: usize,
    max_extra: usize,
    allow_resistor: bool,
) -> BoxedStrategy<PassiveRlcCase> {
    (min_nodes..=max_nodes)
        .prop_flat_map(move |n_nodes| {
            let total_nodes = n_nodes + 1;
            // Spanning tree rooted at gnd (0): node k connects to some p in 0..k.
            let tree: Vec<BoxedStrategy<PassiveBranch>> = (1..=n_nodes)
                .map(|k| {
                    let endpoints = (0..k).prop_map(move |p| (k, p)).boxed();
                    arb_rlc_branch(endpoints, allow_resistor)
                })
                .collect();
            let extras = prop::collection::vec(
                arb_rlc_branch(distinct_pair(total_nodes).boxed(), allow_resistor),
                1..=max_extra,
            );
            (
                Just(n_nodes),
                tree,
                extras,
                log_uniform(1e-6, 1e-3),
                arb_method(),
            )
        })
        .prop_map(|(n_nodes, mut branches, extras, dt, method)| {
            branches.extend(extras);
            PassiveRlcCase {
                n_nodes,
                branches,
                dt,
                method,
            }
        })
        .boxed()
}

/// Checks stored-energy non-increase invariants against `e_spec` (specified
/// initial energy before `t = 0+`) and the series `energies` (`E(t_0)..E(t_N)`).
///
/// Including `e_spec` in `e_scale` avoids false positives under `2s-dirk` when
/// an inconsistent initial condition (for example, a non-zero initial current
/// in an inductor tied to an open-circuited node) collapses `E(t_0)` to near
/// zero while leaving a rounding residual on step `0 -> 1` because `2s-dirk`
/// does not commit `t = 0+`.
fn assert_energy_non_increasing(
    label: &str,
    e_spec: f64,
    energies: &[f64],
    kappa: f64,
    method: Method,
) {
    assert!(!energies.is_empty(), "{label}: empty energy series");
    let e0 = energies[0];
    let e_scale = e_spec.max(e0).max(1e-18);
    let tau_step = (1e-9_f64).max(100.0 * kappa.max(1.0) * f64::EPSILON) * e_scale;

    assert!(
        e0 <= e_spec + tau_step,
        "{label} ({method:?}): E(t0)={e0:e} > E_spec={e_spec:e} + tau_step={tau_step:e} (kappa={kappa:e})"
    );

    for (n, w) in energies.windows(2).enumerate() {
        let delta = w[1] - w[0];
        assert!(
            delta <= tau_step,
            "{label} ({method:?}): energy increased at step {n}->{}: E[{}]={:e}, E[{}]={:e}, \
             delta={delta:e} > tau_step={tau_step:e} (E_spec={e_spec:e}, kappa={kappa:e})",
            n + 1,
            n,
            w[0],
            n + 1,
            w[1],
        );
    }

    let n_steps = energies.len() - 1;
    let e_end = *energies.last().unwrap();
    let total_budget = (n_steps as f64) * tau_step;
    assert!(
        e_end <= e0 + total_budget,
        "{label} ({method:?}): E(t_N)={e_end:e} > E(t0)={e0:e} + N*tau_step={total_budget:e} \
         (E_spec={e_spec:e}, kappa={kappa:e})"
    );
}

fn check_passive_rlc_case(case: &PassiveRlcCase, steps: usize, label: &str) {
    let mut components = Vec::with_capacity(case.branches.len());
    let mut outputs = Vec::new();
    let mut inductors: Vec<(String, f64, f64)> = Vec::new();
    let mut capacitors: Vec<(String, f64, f64)> = Vec::new();

    for k in 1..=case.n_nodes {
        outputs.push(Output::NodeVoltage { node: node_name(k) });
    }

    for (i, branch) in case.branches.iter().enumerate() {
        match *branch {
            PassiveBranch::Resistor { a, b, r } => {
                components.push(Component::Resistor(Resistor {
                    name: format!("R{i}"),
                    nodes: [node_name(a), node_name(b)],
                    resistance_ohm: r,
                    initialization: ComponentInitialization::Include,
                }));
            }
            PassiveBranch::Inductor { a, b, l, i0 } => {
                let name = format!("L{i}");
                components.push(Component::Inductor(Inductor {
                    name: name.clone(),
                    nodes: [node_name(a), node_name(b)],
                    inductance_h: l,
                    initial_current_a: i0,
                    artificial_line: false,
                    initialization: ComponentInitialization::Include,
                }));
                outputs.push(Output::BranchCurrent {
                    component: name.clone(),
                });
                inductors.push((name, l, i0));
            }
            PassiveBranch::Capacitor { a, b, c, v0 } => {
                let name = format!("C{i}");
                components.push(Component::Capacitor(Capacitor {
                    name: name.clone(),
                    nodes: [node_name(a), node_name(b)],
                    capacitance_f: c,
                    initial_voltage_v: v0,
                    initialization: ComponentInitialization::Include,
                }));
                outputs.push(Output::BranchVoltage {
                    component: name.clone(),
                });
                capacitors.push((name, c, v0));
            }
        }
    }

    let model = Model {
        format: FORMAT.to_string(),
        version: VERSION.to_string(),
        name: label.to_string(),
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
        outputs: Some(outputs),
        frequency_scan: None,
    };

    let run = run_valid_model(&model);
    assert_all_finite(&run, label);

    let e_spec: f64 = inductors
        .iter()
        .map(|&(_, l, i0)| 0.5 * l * i0 * i0)
        .sum::<f64>()
        + capacitors
            .iter()
            .map(|&(_, c, v0)| 0.5 * c * v0 * v0)
            .sum::<f64>();

    let l_cols: Vec<(usize, f64)> = inductors
        .iter()
        .map(|(name, l, _)| (run.col(&format!("I({name})")), *l))
        .collect();
    let c_cols: Vec<(usize, f64)> = capacitors
        .iter()
        .map(|(name, c, _)| (run.col(&format!("U({name})")), *c))
        .collect();

    let energies: Vec<f64> = run
        .rows
        .iter()
        .map(|row| {
            let e_l: f64 = l_cols
                .iter()
                .map(|&(col, l)| 0.5 * l * row[col] * row[col])
                .sum();
            let e_c: f64 = c_cols
                .iter()
                .map(|&(col, c)| 0.5 * c * row[col] * row[col])
                .sum();
            e_l + e_c
        })
        .collect();

    assert_energy_non_increasing(
        label,
        e_spec,
        &energies,
        run.stats.max_condition_estimate,
        case.method,
    );
}

#[derive(Debug, Clone)]
struct CoupledTxCase {
    c1: f64,
    v1: f64,
    c2: f64,
    v2: f64,
    r11: f64,
    r22: f64,
    r_k: f64,
    l11: f64,
    l22: f64,
    l_k: f64,
    v0_kv: f64,
    v1_kv: f64,
    s_mva: f64,
    f_hz: f64,
    z_pct: f64,
    r_frac: f64,
    r_load4: f64,
    r_load5: f64,
    dt: f64,
    method: Method,
}

fn arb_coupled_tx_case() -> BoxedStrategy<CoupledTxCase> {
    (
        (
            log_uniform(1e-6, 1e-2),
            -200.0f64..=200.0,
            log_uniform(1e-6, 1e-2),
            -200.0f64..=200.0,
        ),
        (
            log_uniform(0.1, 100.0),
            log_uniform(0.1, 100.0),
            -0.5f64..=0.5,
            log_uniform(1e-4, 0.5),
            log_uniform(1e-4, 0.5),
            -0.9f64..=0.9,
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
            log_uniform(1.0, 1e4),
            log_uniform(1.0, 1e4),
            log_uniform(1e-5, 1e-3),
            arb_method(),
        ),
    )
        .prop_map(
            |(
                (c1, v1, c2, v2),
                (r11, r22, r_k, l11, l22, l_k),
                (v0_kv, v1_kv, s_mva, f_hz, z_pct, r_frac),
                (r_load4, r_load5, dt, method),
            )| CoupledTxCase {
                c1,
                v1,
                c2,
                v2,
                r11,
                r22,
                r_k,
                l11,
                l22,
                l_k,
                v0_kv,
                v1_kv,
                s_mva,
                f_hz,
                z_pct,
                r_frac,
                r_load4,
                r_load5,
                dt,
                method,
            },
        )
        .boxed()
}

#[derive(Debug, Clone)]
struct PassiveSwitchCase {
    c1: f64,
    v0: f64,
    r1: f64,
    r2: f64,
    l1: f64,
    i0: f64,
    dt: f64,
    close_step_frac: f64,
    on_res: Option<f64>,
    switching: Switching,
    method: Method,
}

fn arb_passive_switch_case() -> BoxedStrategy<PassiveSwitchCase> {
    (
        log_uniform(1e-7, 1e-2),
        -200.0f64..=200.0,
        log_uniform(0.5, 1e3),
        log_uniform(0.5, 1e3),
        log_uniform(1e-4, 0.5),
        -20.0f64..=20.0,
        log_uniform(1e-6, 2e-4),
        2.5f64..=30.5,
        prop_oneof![Just(None), log_uniform(1e-3, 10.0).prop_map(Some)],
        prop_oneof![Just(Switching::Grid), Just(Switching::Interpolated)],
        arb_method(),
    )
        .prop_map(
            |(c1, v0, r1, r2, l1, i0, dt, close_step_frac, on_res, switching, method)| {
                PassiveSwitchCase {
                    c1,
                    v0,
                    r1,
                    r2,
                    l1,
                    i0,
                    dt,
                    close_step_frac,
                    on_res,
                    switching,
                    method,
                }
            },
        )
        .boxed()
}

#[derive(Debug, Clone)]
struct ThreeWindingCase {
    c0: f64,
    v0: f64,
    v_kv: [f64; 3],
    s_mva: f64,
    f_hz: f64,
    x_star: [f64; 3],
    r_frac: f64,
    r1: f64,
    r2: f64,
    dt: f64,
    method: Method,
}

fn arb_three_winding_case() -> BoxedStrategy<ThreeWindingCase> {
    (
        log_uniform(1e-6, 1e-2),
        -200.0f64..=200.0,
        [
            log_uniform(1.0, 230.0),
            log_uniform(1.0, 230.0),
            log_uniform(1.0, 230.0),
        ],
        log_uniform(1.0, 100.0),
        prop_oneof![Just(50.0), Just(60.0)],
        [1.0f64..=6.0, 1.0f64..=6.0, 1.0f64..=6.0],
        prop_oneof![Just(0.0), 0.01f64..=0.25],
        log_uniform(10.0, 1e4),
        log_uniform(10.0, 1e4),
        log_uniform(1e-5, 1e-3),
        arb_method(),
    )
        .prop_map(
            |(c0, v0, v_kv, s_mva, f_hz, x_star, r_frac, r1, r2, dt, method)| ThreeWindingCase {
                c0,
                v0,
                v_kv,
                s_mva,
                f_hz,
                x_star,
                r_frac,
                r1,
                r2,
                dt,
                method,
            },
        )
        .boxed()
}

proptest! {
    #![proptest_config(proptest_config(DEFAULT_CASES))]

    #[test]
    fn passive_rlc_energy_is_non_increasing_and_finite(
        case in arb_passive_rlc_case(2, 5, 6, true)
    ) {
        check_passive_rlc_case(&case, 60, "passive_rlc");
    }

    #[test]
    fn passive_coupled_rl_and_transformer_decay_without_divergence(
        case in arb_coupled_tx_case()
    ) {
        let steps = 50usize;
        let r12 = case.r_k * (case.r11 * case.r22).sqrt();
        let l12 = case.l_k * (case.l11 * case.l22).sqrt();
        let r_pct = case.z_pct * case.r_frac;

        let tx = Transformer {
            name: "T1".to_string(),
            windings: vec![
                ["n3".to_string(), GROUND.to_string()],
                ["n5".to_string(), GROUND.to_string()],
            ],
            rated_voltage_kv: vec![case.v0_kv, case.v1_kv],
            rated_power_mva: case.s_mva,
            rated_frequency_hz: case.f_hz,
            impedance_percent: Some(case.z_pct),
            resistance_percent: Some(r_pct),
            short_circuit: Vec::new(),
            no_load_current_percent: 0.0,
            no_load_loss_kw: 0.0,
            magnetizing_leakage: None,
            saturation: None,
            tap_changes: Vec::new(),
            initialization: ComponentInitialization::Include,
        };

        let model = Model {
            format: FORMAT.to_string(),
            version: VERSION.to_string(),
            name: "passive_coupled_tx".to_string(),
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
                Component::Capacitor(Capacitor {
                    name: "C1".to_string(),
                    nodes: ["n1".to_string(), GROUND.to_string()],
                    capacitance_f: case.c1,
                    initial_voltage_v: case.v1,
                    initialization: ComponentInitialization::Include,
                }),
                Component::Capacitor(Capacitor {
                    name: "C2".to_string(),
                    nodes: ["n2".to_string(), GROUND.to_string()],
                    capacitance_f: case.c2,
                    initial_voltage_v: case.v2,
                    initialization: ComponentInitialization::Include,
                }),
                Component::CoupledRl(CoupledRl {
                    name: "M1".to_string(),
                    buses: None,
                    nodes: Some([
                        vec!["n1".to_string(), "n2".to_string()],
                        vec!["n3".to_string(), "n4".to_string()],
                    ]),
                    impedance: Impedance::Matrix {
                        resistance_ohm: vec![vec![case.r11, r12], vec![r12, case.r22]],
                        inductance_h: vec![vec![case.l11, l12], vec![l12, case.l22]],
                    },
                    impedance_changes: Vec::new(),
                    artificial_line: false,
                    initialization: ComponentInitialization::Include,
                }),
                Component::Transformer(tx),
                Component::Resistor(Resistor {
                    name: "R4".to_string(),
                    nodes: ["n4".to_string(), GROUND.to_string()],
                    resistance_ohm: case.r_load4,
                    initialization: ComponentInitialization::Include,
                }),
                Component::Resistor(Resistor {
                    name: "R5".to_string(),
                    nodes: ["n5".to_string(), GROUND.to_string()],
                    resistance_ohm: case.r_load5,
                    initialization: ComponentInitialization::Include,
                }),
            ],
            controls: Vec::new(),
            outputs: Some(vec![
                Output::NodeVoltage { node: "n1".to_string() },
                Output::NodeVoltage { node: "n2".to_string() },
                Output::NodeVoltage { node: "n3".to_string() },
                Output::NodeVoltage { node: "n4".to_string() },
                Output::NodeVoltage { node: "n5".to_string() },
                Output::BranchCurrent { component: "M1".to_string() },
                Output::BranchCurrent { component: "T1".to_string() },
            ]),
            frequency_scan: None,
        };

        let run = run_valid_model(&model);
        assert_all_finite(&run, "passive_coupled_tx");

        // Exact leakage inductance of the 2-winding transformer referred to winding 0
        // (no_load_current_percent = 0 => I(T1.1) = -(V0/V1) I(T1.0), total stored
        // magnetic energy across both halves is 0.5 * L_sc0 * I(T1.0)^2).
        let z_pu = case.z_pct / 100.0;
        let r_pu = r_pct / 100.0;
        let x_pu = (z_pu * z_pu - r_pu * r_pu).max(0.0).sqrt();
        let z_base0 = (case.v0_kv * case.v0_kv) / case.s_mva;
        let l_sc0 = x_pu * z_base0 / (2.0 * PI * case.f_hz);

        let vn1 = run.col("V(n1)");
        let vn2 = run.col("V(n2)");
        let im0 = run.col("I(M1.1)");
        let im1 = run.col("I(M1.2)");
        let it0 = run.col("I(T1.0)");

        let e_spec = 0.5 * case.c1 * case.v1 * case.v1 + 0.5 * case.c2 * case.v2 * case.v2;
        let energies: Vec<f64> = run
            .rows
            .iter()
            .map(|row| {
                let e_c = 0.5 * case.c1 * row[vn1].powi(2) + 0.5 * case.c2 * row[vn2].powi(2);
                let i0 = row[im0];
                let i1 = row[im1];
                let e_m = 0.5 * (case.l11 * i0 * i0 + 2.0 * l12 * i0 * i1 + case.l22 * i1 * i1);
                let e_tx = 0.5 * l_sc0 * row[it0].powi(2);
                e_c + e_m + e_tx
            })
            .collect();

        assert_energy_non_increasing(
            "passive_coupled_tx",
            e_spec,
            &energies,
            run.stats.max_condition_estimate,
            case.method,
        );
    }

    #[test]
    fn passive_lossless_lc_energy_is_non_increasing(
        case in arb_passive_rlc_case(2, 4, 3, false)
    ) {
        check_passive_rlc_case(&case, 60, "passive_lossless_lc");
    }

    #[test]
    fn passive_switch_closing_energy_is_non_increasing(
        case in arb_passive_switch_case()
    ) {
        let steps = 60usize;
        let close_time_s = case.dt * case.close_step_frac;

        let model = Model {
            format: FORMAT.to_string(),
            version: VERSION.to_string(),
            name: "passive_switch".to_string(),
            description: String::new(),
            simulation: Simulation {
                time_step_s: case.dt,
                end_time_s: case.dt * steps as f64,
                method: case.method,
                output_interval_steps: None,
                initialization: Initialization::None,
                linear_solver: LinearSolver::Auto,
                switching: Some(case.switching),
                partitioning: None,
                threads: None,
            },
            components: vec![
                Component::Capacitor(Capacitor {
                    name: "C1".to_string(),
                    nodes: ["n1".to_string(), GROUND.to_string()],
                    capacitance_f: case.c1,
                    initial_voltage_v: case.v0,
                    initialization: ComponentInitialization::Include,
                }),
                Component::Resistor(Resistor {
                    name: "R1".to_string(),
                    nodes: ["n1".to_string(), GROUND.to_string()],
                    resistance_ohm: case.r1,
                    initialization: ComponentInitialization::Include,
                }),
                Component::Switch(Switch {
                    name: "SW1".to_string(),
                    nodes: ["n1".to_string(), "n2".to_string()],
                    initially_closed: false,
                    close_time_s: Some(close_time_s),
                    open_time_s: None,
                    open_at_current_zero: true,
                    command: None,
                    close_at_voltage_zero: false,
                    on_resistance_ohm: case.on_res,
                    off_resistance_ohm: None,
                    initialization: ComponentInitialization::Include,
                }),
                Component::Inductor(Inductor {
                    name: "L1".to_string(),
                    nodes: ["n2".to_string(), "n3".to_string()],
                    inductance_h: case.l1,
                    initial_current_a: case.i0,
                    artificial_line: false,
                    initialization: ComponentInitialization::Include,
                }),
                Component::Resistor(Resistor {
                    name: "R2".to_string(),
                    nodes: ["n2".to_string(), GROUND.to_string()],
                    resistance_ohm: case.r2,
                    initialization: ComponentInitialization::Include,
                }),
                Component::Resistor(Resistor {
                    name: "R3".to_string(),
                    nodes: ["n3".to_string(), GROUND.to_string()],
                    resistance_ohm: case.r2,
                    initialization: ComponentInitialization::Include,
                }),
            ],
            controls: Vec::new(),
            outputs: Some(vec![
                Output::NodeVoltage { node: "n1".to_string() },
                Output::NodeVoltage { node: "n2".to_string() },
                Output::NodeVoltage { node: "n3".to_string() },
                Output::BranchCurrent { component: "L1".to_string() },
            ]),
            frequency_scan: None,
        };

        let run = run_valid_model(&model);
        assert_all_finite(&run, "passive_switch");

        let vn1 = run.col("V(n1)");
        let il1 = run.col("I(L1)");
        let e_spec = 0.5 * case.c1 * case.v0 * case.v0 + 0.5 * case.l1 * case.i0 * case.i0;
        let energies: Vec<f64> = run
            .rows
            .iter()
            .map(|row| 0.5 * case.c1 * row[vn1].powi(2) + 0.5 * case.l1 * row[il1].powi(2))
            .collect();

        assert_energy_non_increasing(
            "passive_switch",
            e_spec,
            &energies,
            run.stats.max_condition_estimate,
            case.method,
        );
    }

    #[test]
    fn passive_three_winding_transformer_energy_is_non_increasing(
        case in arb_three_winding_case()
    ) {
        let steps = 50usize;
        let pair = |p: usize, q: usize| {
            let x_pq = case.x_star[p] + case.x_star[q];
            let r_pq = x_pq * case.r_frac;
            ShortCircuit {
                windings: [p, q],
                impedance_percent: r_pq.hypot(x_pq),
                resistance_percent: r_pq,
                base_power_mva: None,
            }
        };

        let tx = Transformer {
            name: "T3".to_string(),
            windings: vec![
                ["n1".to_string(), GROUND.to_string()],
                ["n2".to_string(), GROUND.to_string()],
                ["n3".to_string(), GROUND.to_string()],
            ],
            rated_voltage_kv: case.v_kv.to_vec(),
            rated_power_mva: case.s_mva,
            rated_frequency_hz: case.f_hz,
            impedance_percent: None,
            resistance_percent: None,
            short_circuit: vec![pair(0, 1), pair(0, 2), pair(1, 2)],
            no_load_current_percent: 0.0,
            no_load_loss_kw: 0.0,
            magnetizing_leakage: None,
            saturation: None,
            tap_changes: Vec::new(),
            initialization: ComponentInitialization::Include,
        };
        let leakage = tx.leakage_matrices().expect("valid 3-winding transformer");
        let s_va = case.s_mva * 1e6;
        let omega = 2.0 * PI * case.f_hz;
        let v_w = [case.v_kv[1] * 1e3, case.v_kv[2] * 1e3];
        let mut l_mat = [[0.0; 2]; 2];
        for j in 0..2 {
            for k in 0..2 {
                l_mat[j][k] = leakage.reactance[j][k] * (v_w[j] * v_w[k] / s_va) / omega;
            }
        }

        let model = Model {
            format: FORMAT.to_string(),
            version: VERSION.to_string(),
            name: "passive_tx3".to_string(),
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
                Component::Capacitor(Capacitor {
                    name: "C0".to_string(),
                    nodes: ["n1".to_string(), GROUND.to_string()],
                    capacitance_f: case.c0,
                    initial_voltage_v: case.v0,
                    initialization: ComponentInitialization::Include,
                }),
                Component::Transformer(tx),
                Component::Resistor(Resistor {
                    name: "R1".to_string(),
                    nodes: ["n2".to_string(), GROUND.to_string()],
                    resistance_ohm: case.r1,
                    initialization: ComponentInitialization::Include,
                }),
                Component::Resistor(Resistor {
                    name: "R2".to_string(),
                    nodes: ["n3".to_string(), GROUND.to_string()],
                    resistance_ohm: case.r2,
                    initialization: ComponentInitialization::Include,
                }),
            ],
            controls: Vec::new(),
            outputs: Some(vec![
                Output::NodeVoltage { node: "n1".to_string() },
                Output::NodeVoltage { node: "n2".to_string() },
                Output::NodeVoltage { node: "n3".to_string() },
                Output::BranchCurrent { component: "T3".to_string() },
            ]),
            frequency_scan: None,
        };

        let run = run_valid_model(&model);
        assert_all_finite(&run, "passive_tx3");

        let vn1 = run.col("V(n1)");
        let it1 = run.col("I(T3.1)");
        let it2 = run.col("I(T3.2)");
        let e_spec = 0.5 * case.c0 * case.v0 * case.v0;
        let energies: Vec<f64> = run
            .rows
            .iter()
            .map(|row| {
                let e_c = 0.5 * case.c0 * row[vn1].powi(2);
                let i = [row[it1], row[it2]];
                let e_l = 0.5
                    * (l_mat[0][0] * i[0] * i[0]
                        + 2.0 * l_mat[0][1] * i[0] * i[1]
                        + l_mat[1][1] * i[1] * i[1]);
                e_c + e_l
            })
            .collect();

        assert_energy_non_increasing(
            "passive_tx3",
            e_spec,
            &energies,
            run.stats.max_condition_estimate,
            case.method,
        );
    }
}
