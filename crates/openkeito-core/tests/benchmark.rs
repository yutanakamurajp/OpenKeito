//! Run times of three-phase reference systems (not run in CI):
//!
//! cargo test --release -p openkeito-core --test benchmark -- --ignored --nocapture --test-threads=1
//!
//! A ring of N buses at 66 kV joined by 10 km pi lines, a grounded star load
//! of 10 MW + 3 Mvar on every bus, and on every tenth bus an 11 kV source
//! behind a 100 MVA YNd11 transformer. A three-phase fault on bus N/2 starts
//! at 0.1 s and is cleared at 0.2 s (current zeros). The run starts from the
//! steady state. Results go to docs/performance.md.

use std::time::Instant;

use openkeito_core::{RunStats, Simulator};
use serde_json::{json, Value};

const F: f64 = 50.0;

/// The ring system of `n` buses as a model.
pub fn ring(n: usize, h: f64, end: f64, solver: &str) -> Value {
    let w = 2.0 * std::f64::consts::PI * F;
    let mut c = Vec::new();
    for k in 0..n {
        let next = (k + 1) % n;
        c.push(json!({"type": "pi_line", "name": format!("L{k}"), "buses": [format!("b{k}"), format!("b{next}")],
            "length_km": 10.0,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3, "c1_f_per_km": 12.7e-9,
                       "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}));
        // 10 MW + 3 Mvar at 66 kV: Z = V^2 (P + jQ) / (P^2 + Q^2).
        let (p, q, v) = (10e6, 3e6, 66e3);
        let s2 = p * p + q * q;
        let (r, x) = (v * v * p / s2, v * v * q / s2);
        c.push(json!({"type": "coupled_rl", "name": format!("LD{k}"), "buses": [format!("b{k}"), "gnd"],
            "impedance": {"type": "sequence", "r1_ohm": r, "l1_h": x / w, "r0_ohm": r, "l0_h": x / w}}));
        if k % 10 == 0 {
            c.push(json!({"type": "three_phase_source", "name": format!("G{k}"), "bus": format!("g{k}"),
                "line_voltage_rms_v": 11e3, "frequency_hz": F,
                "impedance": {"type": "sequence", "r1_ohm": 0.01, "l1_h": 0.1 / w, "r0_ohm": 0.01, "l0_h": 0.1 / w}}));
            c.push(json!({"type": "three_phase_transformer", "name": format!("T{k}"), "buses": [format!("b{k}"), format!("g{k}")],
                "vector_group": "YNd11", "rated_voltage_kv": [66.0, 11.0], "rated_power_mva": 100.0, "rated_frequency_hz": F,
                "impedance_percent": 12.0, "resistance_percent": 0.3, "no_load_current_percent": 0.2, "no_load_loss_kw": 50.0}));
        }
    }
    let faulted = n / 2;
    c.push(json!({"type": "fault", "name": "F1", "bus": format!("b{faulted}"), "phases": ["a", "b", "c"], "ground": true,
        "start_time_s": 0.1, "clear_time_s": 0.2}));
    json!({
        "format": "openkeito-model",
        "version": "0.3",
        "name": format!("ring of {n} buses"),
        "simulation": {"time_step_s": h, "end_time_s": end, "initialization": "steady_state",
                       "linear_solver": solver, "output_interval_steps": 10},
        "components": c,
        "outputs": [{"type": "bus_voltage", "bus": format!("b{faulted}")},
                    {"type": "branch_current", "component": "F1"}],
    })
}

struct Measured {
    stats: RunStats,
    wall_s: f64,
    rows: Vec<Vec<f64>>,
}

fn measure(model: &Value) -> Measured {
    let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
    let started = Instant::now();
    let sim = Simulator::from_model(&loaded.model).expect("builds");
    let mut rows = Vec::new();
    let stats = sim
        .run(|_, row| {
            rows.push(row.to_vec());
            Ok(())
        })
        .expect("runs");
    Measured {
        stats,
        wall_s: started.elapsed().as_secs_f64(),
        rows,
    }
}

fn print_row(n: usize, h: f64, end: f64, m: &Measured) {
    let s = &m.stats;
    let t = &s.timing;
    let per_step = m.wall_s / s.steps as f64;
    let scale = 1.0 / end;
    let init = s.initialization.as_ref().unwrap();
    println!(
        "| {n} | {} | {} | {:.0} | {:.2} | {:.3} s{} | {:.2} | {} / {:.4} s | {} / {:.3} s | {:.1e} | {:.1e} |",
        s.unknowns,
        s.linear_solver,
        h * 1e6,
        end,
        m.wall_s * scale,
        if end < 1.0 { " (extrapolated)" } else { "" },
        per_step * 1e6,
        s.factorizations,
        t.factorize_s,
        s.solves,
        t.solve_s,
        init.relative_voltage_deviation,
        s.max_condition_estimate,
    );
}

#[test]
#[ignore = "takes minutes; run by hand with --release"]
fn ring_systems() {
    println!(
        "| Buses | Unknowns | Solver | Step (us) | Simulated (s) | Wall clock for 1 s | Per step (us) | \
         Factorizations / time | Solutions / time | Departure from steady state | Condition estimate |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|");
    for h in [10e-6, 50e-6] {
        for n in [10, 30, 100, 300, 1000] {
            for solver in ["dense", "sparse"] {
                // Dense runs grow as unknowns^2 per step; run them shorter
                // and scale to 1 s.
                let end = match (solver, n) {
                    ("dense", 1000) => continue,
                    ("dense", 300) => 0.02,
                    ("dense", 100) => 0.2,
                    _ => 1.0,
                };
                let m = measure(&ring(n, h, end, solver));
                print_row(n, h, end, &m);
                assert!(!m.rows.is_empty());
            }
        }
    }
}

#[test]
#[ignore = "run by hand with --release"]
fn dense_and_sparse_per_step_by_size() {
    // Where "auto" should switch: time per step of small rings.
    println!("| Buses | Unknowns | Dense per step (us) | Sparse per step (us) |");
    println!("|---|---|---|---|");
    for n in [2, 3, 4, 5, 6, 8, 10, 15, 20] {
        let mut per_step = Vec::new();
        let mut unknowns = 0;
        for solver in ["dense", "sparse"] {
            // Best of 3 to reduce noise.
            let best = (0..3)
                .map(|_| {
                    let m = measure(&ring(n, 10e-6, 0.2, solver));
                    unknowns = m.stats.unknowns;
                    m.wall_s / m.stats.steps as f64
                })
                .fold(f64::INFINITY, f64::min);
            per_step.push(best);
        }
        println!(
            "| {n} | {unknowns} | {:.2} | {:.2} |",
            per_step[0] * 1e6,
            per_step[1] * 1e6
        );
    }
}

#[test]
#[ignore = "run by hand with --release"]
fn dense_and_sparse_per_step_for_the_examples() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    println!("| Example | Unknowns | Dense per step (us) | Sparse per step (us) |");
    println!("|---|---|---|---|");
    for name in [
        "rlc",
        "rl_breaker",
        "buck",
        "rectifier",
        "three_phase_fault",
    ] {
        let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
        let mut m: Value = serde_json::from_str(&text).unwrap();
        m["version"] = "0.3".into();
        let mut per_step = Vec::new();
        let mut unknowns = 0;
        for solver in ["dense", "sparse"] {
            m["simulation"]["linear_solver"] = solver.into();
            let loaded = openkeito_model::load_str(&m.to_string()).unwrap();
            let best = (0..5)
                .map(|_| {
                    let sim = Simulator::from_model(&loaded.model).unwrap();
                    let stats = sim.run(|_, _| Ok(())).unwrap();
                    unknowns = stats.unknowns;
                    (stats.timing.total_s - stats.timing.output_s) / stats.steps as f64
                })
                .fold(f64::INFINITY, f64::min);
            per_step.push(best);
        }
        println!(
            "| {name} | {unknowns} | {:.3} | {:.3} |",
            per_step[0] * 1e6,
            per_step[1] * 1e6
        );
    }
}

#[test]
#[ignore = "run by hand with --release"]
fn dense_and_sparse_per_step_of_a_chain() {
    // An ideal source and k coupled RL sections with a load: 6 + 3 k unknowns.
    println!("| Sections | Unknowns | Dense per step (us) | Sparse per step (us) |");
    println!("|---|---|---|---|");
    for k in 1..=8 {
        let mut c = vec![
            json!({"type": "three_phase_source", "name": "G", "bus": "n0",
            "line_voltage_rms_v": 66e3, "frequency_hz": F}),
        ];
        for s in 0..k {
            c.push(json!({"type": "coupled_rl", "name": format!("Z{s}"), "buses": [format!("n{s}"), format!("n{}", s + 1)],
                "impedance": {"type": "sequence", "r1_ohm": 1.0, "l1_h": 0.01, "r0_ohm": 3.0, "l0_h": 0.03}}));
        }
        c.push(json!({"type": "coupled_rl", "name": "LD", "buses": [format!("n{k}"), "gnd"],
            "impedance": {"type": "sequence", "r1_ohm": 400.0, "l1_h": 0.4, "r0_ohm": 400.0, "l0_h": 0.4}}));
        let mut per_step = Vec::new();
        let mut unknowns = 0;
        for solver in ["dense", "sparse"] {
            let m = json!({"format": "openkeito-model", "version": "0.3",
                "simulation": {"time_step_s": 1e-5, "end_time_s": 0.2, "linear_solver": solver},
                "components": c, "outputs": [{"type": "bus_voltage", "bus": format!("n{k}")}]});
            let loaded = openkeito_model::load_str(&m.to_string()).unwrap();
            let best = (0..5)
                .map(|_| {
                    let stats = Simulator::from_model(&loaded.model)
                        .unwrap()
                        .run(|_, _| Ok(()))
                        .unwrap();
                    unknowns = stats.unknowns;
                    (stats.timing.total_s - stats.timing.output_s) / stats.steps as f64
                })
                .fold(f64::INFINITY, f64::min);
            per_step.push(best);
        }
        println!(
            "| {k} | {unknowns} | {:.3} | {:.3} |",
            per_step[0] * 1e6,
            per_step[1] * 1e6
        );
    }
}

/// The ring with every line of type `line_type`.
fn ring_of(n: usize, h: f64, end: f64, line_type: &str) -> Value {
    let mut m = ring(n, h, end, "auto");
    for c in m["components"].as_array_mut().unwrap() {
        if c["type"] == "pi_line" {
            c["type"] = line_type.into();
        }
    }
    if line_type != "pi_line" {
        m["version"] = "0.5".into();
    }
    m
}

/// Best time per step of 5 runs of 0.2 s at h = 10 us, without the time of
/// the output, and the statistics of the last run.
fn best_per_step(model: &Value) -> (f64, RunStats) {
    let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
    let mut best = f64::INFINITY;
    let mut last = None;
    for _ in 0..5 {
        let stats = Simulator::from_model(&loaded.model)
            .expect("builds")
            .run(|_, _| Ok(()))
            .expect("runs");
        best = best.min((stats.timing.total_s - stats.timing.output_s) / stats.steps as f64);
        last = Some(stats);
    }
    (best, last.unwrap())
}

#[test]
#[ignore = "run by hand with --release"]
fn pi_ring_per_step() {
    // The reference for changes that must not slow down models without the
    // new components: compare before and after a change.
    // Pin the test to one core for that (see `bergeron_ring_per_step`).
    println!("| Buses | Unknowns | Per step (us) |");
    println!("|---|---|---|");
    for n in [10, 100] {
        let (per_step, stats) = best_per_step(&ring_of(n, 10e-6, 0.2, "pi_line"));
        println!("| {n} | {} | {:.3} |", stats.unknowns, per_step * 1e6);
    }
}

/// Time of a fixed piece of arithmetic on the core this thread runs on now:
/// tells the kinds of cores of a processor apart.
fn reference_s() -> f64 {
    (0..3)
        .map(|_| {
            let started = Instant::now();
            let mut s = 0.0_f64;
            for i in 1..400_000_u32 {
                s += (std::hint::black_box(i) as f64).sqrt() / (1.0 + s);
            }
            std::hint::black_box(s);
            started.elapsed().as_secs_f64()
        })
        .fold(f64::INFINITY, f64::min)
}

#[test]
#[ignore = "run by hand with --release"]
fn bergeron_ring_per_step() {
    // The 10 km lines of the ring have travel times of 33.8 us (line modes)
    // and 45.8 us (zero sequence): above the step of 10 us, so the same ring
    // runs with either line model. The Bergeron ring has the same unknowns
    // (one pi section has no inner nodes), but no entries between the buses
    // of a line: the base for solving the buses in parallel.
    //
    // On a processor with two kinds of cores the system moves a thread that
    // runs for long to the slower kind: runs made one after the other are
    // then not comparable (the first version of this test took the pi line
    // on a fast core and the Bergeron line on a slow one, 30 % apart). So
    // the two lines are run in turn, a reference loop before and after each
    // run tells the core it ran on (not what happened in between), and only
    // runs on one kind of core are compared:
    // the fastest, or a slower one when a line never ran on the fastest. For
    // clean numbers pin the test to one core all the same:
    //
    // cmd /c start /b /wait /affinity 1 <test executable> --ignored --nocapture bergeron_ring_per_step
    const LINES: [&str; 2] = ["pi_line", "bergeron_line"];
    const ROUNDS: usize = 6;
    struct Timed {
        per_step: f64,
        reference: f64,
    }
    let sizes = [10, 30, 100, 300];
    let mut runs: Vec<[Vec<Timed>; 2]> = Vec::new();
    let mut last: Vec<[Option<RunStats>; 2]> = Vec::new();
    for n in sizes {
        let models = LINES.map(|line| {
            openkeito_model::load_str(&ring_of(n, 10e-6, 0.2, line).to_string())
                .expect("valid model")
        });
        let mut timed = [Vec::new(), Vec::new()];
        let mut stats = [None, None];
        for _ in 0..ROUNDS {
            for (k, loaded) in models.iter().enumerate() {
                let before = reference_s();
                let s = Simulator::from_model(&loaded.model)
                    .expect("builds")
                    .run(|_, _| Ok(()))
                    .expect("runs");
                timed[k].push(Timed {
                    per_step: (s.timing.total_s - s.timing.output_s) / s.steps as f64,
                    // The slower of the cores before and after the run.
                    reference: before.max(reference_s()),
                });
                stats[k] = Some(s);
            }
        }
        runs.push(timed);
        last.push(stats);
    }
    let fastest = runs
        .iter()
        .flatten()
        .flatten()
        .map(|t| t.reference)
        .fold(f64::INFINITY, f64::min);
    println!(
        "| Buses | Line | Unknowns | Per step (us) | Against pi_line | Runs compared | Cores | \
         Departure from steady state |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for ((n, timed), stats) in sizes.iter().zip(&runs).zip(&last) {
        // The kind of core to compare on: the fastest of the test, or, when
        // one of the lines never ran there, the fastest that both ran on.
        let slowest_best = timed
            .iter()
            .map(|runs| {
                runs.iter()
                    .map(|t| t.reference)
                    .fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max);
        let (kind, limit) = if slowest_best <= 1.1 * fastest {
            ("fastest", 1.1 * fastest)
        } else {
            ("slower", 1.1 * slowest_best)
        };
        // The best run among those on that kind of core.
        let best = |k: usize| {
            let compared: Vec<f64> = timed[k]
                .iter()
                .filter(|t| {
                    t.reference <= limit && (kind == "fastest" || t.reference > 1.1 * fastest)
                })
                .map(|t| t.per_step)
                .collect();
            (
                compared.iter().copied().fold(f64::INFINITY, f64::min),
                compared.len(),
            )
        };
        let pi = best(0).0;
        for (k, line) in LINES.iter().enumerate() {
            let (per_step, count) = best(k);
            let s = stats[k].as_ref().unwrap();
            println!(
                "| {n} | {line} | {} | {:.3} | {:.3} | {count} of {ROUNDS} | {kind} | {:.1e} |",
                s.unknowns,
                per_step * 1e6,
                per_step / pi,
                s.initialization
                    .as_ref()
                    .unwrap()
                    .relative_voltage_deviation,
            );
        }
    }
}

/// A run of `model` not divided ("off"), or divided at its lines ("auto",
/// "every_line") and solved by `threads` threads: the time per step without the output,
/// the statistics and the rows.
fn timed(model: &Value, partitioning: &str, threads: usize) -> (f64, RunStats, Vec<Vec<f64>>) {
    timed_switching(model, partitioning, threads, false)
}

/// `timed`, with the steps with switching actions solved over the whole
/// circuit when `whole` (`Simulator::with_whole_switching`).
fn timed_switching(
    model: &Value,
    partitioning: &str,
    threads: usize,
    whole: bool,
) -> (f64, RunStats, Vec<Vec<f64>>) {
    let mut model = model.clone();
    model["simulation"]["partitioning"] = partitioning.into();
    model["version"] = "0.5".into();
    let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
    let mut sim = Simulator::from_model(&loaded.model)
        .expect("builds")
        .with_whole_switching(whole);
    sim.use_threads(threads);
    let mut rows = Vec::new();
    let stats = sim
        .run(|_, row| {
            rows.push(row.to_vec());
            Ok(())
        })
        .expect("runs");
    let per_step = (stats.timing.total_s - stats.timing.output_s) / stats.steps as f64;
    (per_step, stats, rows)
}

/// Largest difference between two runs, relative to the largest value.
fn relative_difference(a: &[Vec<f64>], b: &[Vec<f64>]) -> f64 {
    let mut largest = 0.0_f64;
    let mut difference = 0.0_f64;
    for (ra, rb) in a.iter().zip(b) {
        for (va, vb) in ra.iter().zip(rb) {
            largest = largest.max(va.abs());
            difference = difference.max((va - vb).abs());
        }
    }
    difference / largest
}

/// Blocks of `block` buses joined by pi lines (10 km) into a chain, with a
/// load on every bus and a source behind a transformer on the first bus of
/// every block; the blocks are joined into a ring by 50 km lines of type
/// `long_line`. With Bergeron lines the circuit divides into the blocks.
pub fn blocks(count: usize, block: usize, long_line: &str, end: f64) -> Value {
    let w = 2.0 * std::f64::consts::PI * F;
    let per_km = json!({"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3, "c1_f_per_km": 12.7e-9,
                        "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9});
    let mut c = Vec::new();
    for g in 0..count {
        for k in 0..block {
            let bus = format!("b{g}_{k}");
            if k + 1 < block {
                c.push(json!({"type": "pi_line", "name": format!("L{g}_{k}"), "buses": [bus, format!("b{g}_{}", k + 1)],
                    "length_km": 10.0, "per_km": per_km}));
            }
            let (p, q, v) = (10e6, 3e6, 66e3);
            let s2 = p * p + q * q;
            let (r, x) = (v * v * p / s2, v * v * q / s2);
            c.push(json!({"type": "coupled_rl", "name": format!("LD{g}_{k}"), "buses": [bus, "gnd"],
                "impedance": {"type": "sequence", "r1_ohm": r, "l1_h": x / w, "r0_ohm": r, "l0_h": x / w}}));
        }
        c.push(json!({"type": "three_phase_source", "name": format!("G{g}"), "bus": format!("g{g}"),
            "line_voltage_rms_v": 11e3, "frequency_hz": F,
            "impedance": {"type": "sequence", "r1_ohm": 0.01, "l1_h": 0.1 / w, "r0_ohm": 0.01, "l0_h": 0.1 / w}}));
        c.push(json!({"type": "three_phase_transformer", "name": format!("T{g}"), "buses": [format!("b{g}_0"), format!("g{g}")],
            "vector_group": "YNd11", "rated_voltage_kv": [66.0, 11.0], "rated_power_mva": 100.0, "rated_frequency_hz": F,
            "impedance_percent": 12.0, "resistance_percent": 0.3, "no_load_current_percent": 0.2, "no_load_loss_kw": 50.0}));
        let next = (g + 1) % count;
        c.push(json!({"type": long_line, "name": format!("X{g}"),
            "buses": [format!("b{g}_{}", block - 1), format!("b{next}_0")], "length_km": 50.0, "per_km": per_km}));
    }
    let faulted = format!("b{}_{}", count / 2, block / 2);
    c.push(json!({"type": "fault", "name": "F1", "bus": faulted, "phases": ["a", "b", "c"], "ground": true,
        "start_time_s": 0.1, "clear_time_s": 0.2}));
    json!({
        "format": "openkeito-model",
        "version": "0.5",
        "name": format!("{count} blocks of {block} buses"),
        "simulation": {"time_step_s": 10e-6, "end_time_s": end, "initialization": "steady_state",
                       "output_interval_steps": 10},
        "components": c,
        "outputs": [{"type": "bus_voltage", "bus": faulted}, {"type": "branch_current", "component": "F1"}],
    })
}

/// The numbers of an environment variable, or of `default`.
fn numbers(variable: &str, default: &str) -> Vec<usize> {
    std::env::var(variable)
        .unwrap_or_else(|_| default.into())
        .split(',')
        .map(|t| t.trim().parse().expect("a whole number"))
        .collect()
}

/// One table of `partition_per_step`. Every system is given with Bergeron
/// lines and with pi lines in their place, and is run: with pi lines; with
/// Bergeron lines not divided; divided at every line on one thread; divided
/// as "auto" does with the numbers of threads of OPENKEITO_BENCH_THREADS
/// (default "1"); and divided at every line with the largest of them. The
/// configurations are run in turn, `ROUNDS` times, and the best time of each
/// is taken.
fn partition_table(models: &[(String, Value, Value)]) {
    const ROUNDS: usize = 5;
    let threads = numbers("OPENKEITO_BENCH_THREADS", "1");
    let most = threads.iter().copied().max().unwrap_or(1);
    println!(
        "| System | Unknowns | Lines | Partitioning | Parts (largest) | Threads | Per step (us) | \
         Against undivided | Departure from steady state | Difference from undivided |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for (name, bergeron, pi) in models {
        let mut configurations = vec![(pi, "off", 1), (bergeron, "off", 1)];
        configurations.push((bergeron, "every_line", 1));
        configurations.extend(threads.iter().map(|&t| (bergeron, "auto", t)));
        if most > 1 {
            configurations.push((bergeron, "every_line", most));
        }
        let mut best = vec![f64::INFINITY; configurations.len()];
        let mut last = Vec::new();
        for _ in 0..ROUNDS {
            last.clear();
            for (k, (model, partitioning, threads)) in configurations.iter().enumerate() {
                let (per_step, stats, rows) = timed(model, partitioning, *threads);
                best[k] = best[k].min(per_step);
                last.push((stats, rows));
            }
        }
        for (k, (_, partitioning, _)) in configurations.iter().enumerate() {
            let (stats, rows) = &last[k];
            let (lines, against, difference) = if k == 0 {
                ("pi_line", "-".to_string(), "-".to_string())
            } else {
                (
                    "bergeron_line",
                    format!("{:.2}", best[k] / best[1]),
                    format!("{:.1e}", relative_difference(rows, &last[1].1)),
                )
            };
            println!(
                "| {name} | {} | {lines} | {partitioning} | {} ({}) | {} | {:.2} | {against} | {:.1e} | {difference} |",
                stats.unknowns,
                stats.parts,
                stats.largest_part_unknowns,
                stats.threads,
                best[k] * 1e6,
                stats
                    .initialization
                    .as_ref()
                    .unwrap()
                    .relative_voltage_deviation,
            );
        }
    }
}

/// Time per step of circuits divided at their Bergeron lines, against the
/// same circuits solved with one matrix (docs/performance.md). Pin the test
/// to the cores to measure on, as many as the largest number of threads:
///
/// set OPENKEITO_BENCH_THREADS=1,2,4,8
/// cmd /c start /b /wait /affinity <mask> <test executable> --ignored --nocapture partition_per_step
///
/// OPENKEITO_BENCH_BUSES chooses the rings (default "10,30,100,300,1000";
/// "0" for none), OPENKEITO_BENCH_BLOCKS=0 leaves the blocks out.
#[test]
#[ignore = "run by hand with --release"]
fn partition_per_step() {
    let rings: Vec<(String, Value, Value)> = numbers("OPENKEITO_BENCH_BUSES", "10,30,100,300,1000")
        .into_iter()
        .filter(|&n| n > 0)
        .map(|n| {
            (
                format!("ring of {n} buses"),
                ring_of(n, 10e-6, 0.2, "bergeron_line"),
                ring_of(n, 10e-6, 0.2, "pi_line"),
            )
        })
        .collect();
    partition_table(&rings);
    if numbers("OPENKEITO_BENCH_BLOCKS", "1") != [0] {
        let blocks: Vec<(String, Value, Value)> = [(8, 30), (16, 30), (8, 100)]
            .into_iter()
            .map(|(count, block)| {
                (
                    format!("{count} blocks of {block} buses"),
                    blocks(count, block, "bergeron_line", 0.2),
                    blocks(count, block, "pi_line", 0.2),
                )
            })
            .collect();
        partition_table(&blocks);
    }
}

/// Time per step of the examples, which show what the components of M4
/// cost: best of `ROUNDS` runs, without the time of the output. Pin the test
/// to one core.
#[test]
#[ignore = "run by hand with --release"]
fn examples_per_step() {
    const ROUNDS: usize = 9;
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter_map(|n| n.strip_suffix(".json").map(str::to_string))
        .collect();
    names.sort();
    println!(
        "| Example | Unknowns | Control blocks | Steps | Per step (us) | Solutions per step | \
         Stage iterations per step | Factorizations | Split steps |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    for name in names {
        let text = std::fs::read_to_string(dir.join(format!("{name}.json"))).unwrap();
        let loaded = openkeito_model::load_str(&text).unwrap();
        let blocks = openkeito_model::expanded(&loaded.model).controls.len();
        let mut best = f64::INFINITY;
        let mut last = None;
        for _ in 0..ROUNDS {
            let stats = Simulator::from_model(&loaded.model)
                .expect("builds")
                .run(|_, _| Ok(()))
                .expect("runs");
            best = best.min((stats.timing.total_s - stats.timing.output_s) / stats.steps as f64);
            last = Some(stats);
        }
        let s = last.unwrap();
        println!(
            "| {name} | {} | {blocks} | {} | {:.3} | {:.2} | {:.2} | {} | {} |",
            s.unknowns,
            s.steps,
            best * 1e6,
            s.solves as f64 / s.steps as f64,
            s.operating_point_iterations as f64 / s.steps as f64,
            s.factorizations,
            s.split_steps,
        );
    }
}

/// The time of a fixed piece of arithmetic on the cores this process may
/// use, to tell fast cores from slow ones: run it with one core per mask.
#[test]
#[ignore = "run by hand with --release"]
fn reference_speed() {
    println!("reference {:.1} us", reference_s() * 1e6);
}

/// Clean-room 5-part 40-bus system based on `blocks(5, 8, "bergeron_line", end)`:
/// block 0 keeps a three-phase source as the 50 Hz reference; blocks 1..5 have
/// synchronous machines with AVR and governor control blocks; every block has
/// a grid-following converter with plant-level voltage/frequency control blocks
/// on bus `b{g}_4`. Fault F1 on `b2_4` from 0.1 s to 0.2 s excites rotor
/// swings, operating-point iterations, and control-loop iterations.
fn blocks_with_controls(h: f64, end: f64) -> Value {
    let mut m = blocks(5, 8, "bergeron_line", end);
    m["name"] = "5 blocks of 8 buses with machines and IBR controls".into();
    m["simulation"]["time_step_s"] = h.into();

    let components = m["components"].as_array_mut().unwrap();
    for c in components.iter_mut() {
        for g in 1..5 {
            if c["name"] == format!("G{g}") {
                *c = json!({
                    "type": "synchronous_machine",
                    "name": format!("SM{g}"),
                    "bus": format!("g{g}"),
                    "rated_power_mva": 100.0,
                    "rated_voltage_kv": 11.0,
                    "frequency_hz": F,
                    "xd_pu": 1.81,
                    "xq_pu": 1.76,
                    "xd_transient_pu": 0.30,
                    "xq_transient_pu": 0.65,
                    "xd_subtransient_pu": 0.23,
                    "xq_subtransient_pu": 0.25,
                    "xl_pu": 0.15,
                    "ra_pu": 0.003,
                    "td0_transient_s": 8.0,
                    "td0_subtransient_s": 0.03,
                    "tq0_transient_s": 1.0,
                    "tq0_subtransient_s": 0.07,
                    "inertia_h_s": 3.5,
                    "damping_pu": 0.0,
                    "field_voltage_signal": format!("efd_{g}"),
                    "mechanical_torque_signal": format!("tm_{g}"),
                    "operating_point": {
                        "active_power_mw": 70.0,
                        "reactive_power_mvar": 15.0,
                        "voltage_pu": 1.0,
                        "angle_deg": 0.0
                    }
                });
            }
        }
    }

    let mut controls = vec![
        json!({"type": "constant", "name": "one", "value": 1.0}),
        json!({"type": "constant", "name": "f_nom", "value": F}),
    ];
    for g in 1..5 {
        let sm = format!("SM{g}");
        controls.extend([
            json!({"type": "measurement", "name": format!("vt_{g}"), "quantity": {"type": "component_signal", "component": sm, "signal": "terminal_voltage_pu"}}),
            json!({"type": "measurement", "name": format!("speed_{g}"), "quantity": {"type": "component_signal", "component": sm, "signal": "speed_pu"}}),
            json!({"type": "measurement", "name": format!("efd0_{g}"), "quantity": {"type": "component_signal", "component": sm, "signal": "initial_field_voltage_pu"}}),
            json!({"type": "measurement", "name": format!("tm0_{g}"), "quantity": {"type": "component_signal", "component": sm, "signal": "initial_mechanical_torque_pu"}}),
            json!({"type": "gain", "name": format!("efd0_over_ka_{g}"), "input": format!("efd0_{g}"), "gain": 0.005}),
            json!({"type": "sum", "name": format!("vref_now_{g}"), "inputs": [format!("vt_{g}"), format!("efd0_over_ka_{g}")], "signs": [1.0, 1.0]}),
            json!({"type": "initial_value", "name": format!("vref_{g}"), "input": format!("vref_now_{g}")}),
            json!({"type": "sum", "name": format!("v_error_{g}"), "inputs": [format!("vref_{g}"), format!("vt_{g}")], "signs": [1.0, -1.0]}),
            json!({"type": "lag", "name": format!("efd_{g}"), "input": format!("v_error_{g}"), "gain": 200.0, "time_constant_s": 0.02, "minimum": -6.4, "maximum": 7.0}),
            json!({"type": "initial_value", "name": format!("pref_{g}"), "input": format!("tm0_{g}")}),
            json!({"type": "sum", "name": format!("speed_error_{g}"), "inputs": ["one", format!("speed_{g}")], "signs": [1.0, -1.0]}),
            json!({"type": "gain", "name": format!("droop_{g}"), "input": format!("speed_error_{g}"), "gain": 20.0}),
            json!({"type": "sum", "name": format!("p_command_{g}"), "inputs": [format!("pref_{g}"), format!("droop_{g}")], "signs": [1.0, 1.0]}),
            json!({"type": "lag", "name": format!("pm_{g}"), "input": format!("p_command_{g}"), "gain": 1.0, "time_constant_s": 0.5, "minimum": 0.0, "maximum": 1.1}),
            json!({"type": "quotient", "name": format!("tm_{g}"), "inputs": [format!("pm_{g}"), format!("speed_{g}")], "minimum_denominator": 0.1}),
        ]);
    }

    for g in 0..5 {
        let ibr = format!("IBR{g}");
        components.push(json!({
            "type": "grid_following_converter",
            "name": ibr,
            "bus": format!("b{g}_4"),
            "rated_power_mva": 20.0,
            "rated_voltage_kv": 66.0,
            "rated_frequency_hz": F,
            "reference": {
                "type": "power",
                "active_power_mw": format!("ibr_p_cmd_{g}"),
                "reactive_power_mvar": format!("ibr_q_cmd_{g}")
            },
            "operating_point": {
                "active_power_mw": 10.0,
                "reactive_power_mvar": 2.0,
                "voltage_kv": 66.0,
                "angle_deg": -30.0
            }
        }));
        controls.extend([
            json!({"type": "constant", "name": format!("ibr_q0_{g}"), "value": 2.0}),
            json!({"type": "initial_value", "name": format!("ibr_vref_base_{g}"), "input": format!("{ibr}.v_d")}),
            json!({"type": "gain", "name": format!("ibr_q_droop0_{g}"), "input": format!("ibr_q0_{g}"), "gain": 0.01}),
            json!({"type": "sum", "name": format!("ibr_vref_{g}"), "inputs": [format!("ibr_vref_base_{g}"), format!("ibr_q_droop0_{g}")], "signs": [1.0, 1.0]}),
            json!({"type": "gain", "name": format!("ibr_q_droop_{g}"), "input": format!("ibr_q_cmd_{g}"), "gain": 0.01}),
            json!({"type": "sum", "name": format!("ibr_verr_{g}"), "inputs": [format!("ibr_vref_{g}"), format!("{ibr}.v_d"), format!("ibr_q_droop_{g}")], "signs": [1.0, -1.0, -1.0]}),
            json!({"type": "dead_band", "name": format!("ibr_vdb_{g}"), "input": format!("ibr_verr_{g}"), "lower": -0.005, "upper": 0.005}),
            json!({"type": "gain", "name": format!("ibr_vq_{g}"), "input": format!("ibr_vdb_{g}"), "gain": 40.0}),
            json!({"type": "sum", "name": format!("ibr_q_sum_{g}"), "inputs": [format!("ibr_q0_{g}"), format!("ibr_vq_{g}")], "signs": [1.0, 1.0]}),
            json!({"type": "lag", "name": format!("ibr_q_cmd_{g}"), "input": format!("ibr_q_sum_{g}"), "time_constant_s": 0.02, "minimum": -8.0, "maximum": 8.0}),
            json!({"type": "sum", "name": format!("ibr_ferr_{g}"), "inputs": ["f_nom", format!("{ibr}.pll.frequency_hz")], "signs": [1.0, -1.0]}),
            json!({"type": "dead_band", "name": format!("ibr_fdb_{g}"), "input": format!("ibr_ferr_{g}"), "lower": -0.015, "upper": 0.015}),
            json!({"type": "gain", "name": format!("ibr_fp_{g}"), "input": format!("ibr_fdb_{g}"), "gain": 8.0}),
            json!({"type": "constant", "name": format!("ibr_p0_{g}"), "value": 10.0}),
            json!({"type": "sum", "name": format!("ibr_p_sum_{g}"), "inputs": [format!("ibr_p0_{g}"), format!("ibr_fp_{g}")], "signs": [1.0, 1.0]}),
            json!({"type": "lag", "name": format!("ibr_p_cmd_{g}"), "input": format!("ibr_p_sum_{g}"), "time_constant_s": 0.02, "minimum": 0.0, "maximum": 20.0}),
        ]);
    }
    m["controls"] = Value::Array(controls);
    m
}

fn run_control_bench(
    model: &Value,
    partitioning: &str,
    threads: usize,
    exact_threads: bool,
    detail_timing: bool,
) -> (f64, RunStats) {
    let mut model = model.clone();
    model["simulation"]["partitioning"] = partitioning.into();
    let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
    let mut sim = Simulator::from_model(&loaded.model)
        .expect("builds")
        .with_detail_timing(detail_timing);
    if exact_threads {
        sim.use_threads(threads);
    } else {
        sim.set_threads(threads);
    }
    let stats = sim.run(|_, _| Ok(())).expect("runs");
    let per_step = (stats.timing.total_s - stats.timing.output_s) / stats.steps as f64;
    (per_step, stats)
}

/// Control-load breakdown, partitioning (`auto`, `every_line`, `off`), thread
/// scaling (`1..=5`, both `set_threads` auto-cap and `use_threads`), and
/// time-step sweep (`10, 20, 50 us`) on a clean-room 5-part system with
/// synchronous machines (AVR/GOV) and grid-following converters (IBR controls).
#[test]
#[ignore = "run by hand with --release"]
fn control_breakdown_and_threads() {
    const ROUNDS: usize = 3;
    const END: f64 = 0.3;
    let base_10 = blocks_with_controls(10e-6, END);
    let expanded_blocks = openkeito_model::expanded(
        &openkeito_model::load_str(&base_10.to_string())
            .expect("valid")
            .model,
    )
    .controls
    .len();

    let mut configs: Vec<(f64, &str, usize, bool)> = vec![(10e-6, "off", 1, false)];
    for part in ["auto", "every_line"] {
        for exact in [false, true] {
            for threads in 1..=5 {
                configs.push((10e-6, part, threads, exact));
            }
        }
    }
    for h in [20e-6, 50e-6] {
        configs.push((h, "off", 1, false));
        configs.push((h, "auto", 1, false));
        configs.push((h, "auto", 5, false));
        configs.push((h, "auto", 5, true));
    }
    if std::env::var_os("OPENKEITO_BENCH_SINGLE").is_some() {
        configs.retain(|&(_, _, threads, exact)| threads == 1 && !exact);
    }

    let mut best_plain = vec![f64::INFINITY; configs.len()];
    let mut best_detail: Vec<Option<RunStats>> = vec![None; configs.len()];

    for _ in 0..ROUNDS {
        for (idx, &(h, part, threads, exact)) in configs.iter().enumerate() {
            let model = blocks_with_controls(h, END);
            let (per_step, _) = run_control_bench(&model, part, threads, exact, false);
            best_plain[idx] = best_plain[idx].min(per_step);

            let (_, detail) = run_control_bench(&model, part, threads, exact, true);
            let replace = match &best_detail[idx] {
                None => true,
                Some(prev) => detail.timing.solve_s < prev.timing.solve_s,
            };
            if replace {
                best_detail[idx] = Some(detail);
            }
        }
    }

    let s0 = best_detail[0].as_ref().unwrap();
    let s_div = best_detail.get(1).and_then(|s| s.as_ref()).unwrap_or(s0);
    println!(
        "expanded_control_blocks={expanded_blocks} unknowns={} divided_parts={} divided_links={}",
        s0.unknowns, s_div.parts, s_div.links
    );
    println!(
        "| Step (us) | Partitioning | Mode | Asked threads | Actual threads | Parts (largest) | \
         Per step (us) | solve_s | control_s | control_preview_s | control / solve (%) | \
         control_loop_iterations | operating_point_iterations | Departure from steady state |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|");
    for (idx, &(h, part, threads, exact)) in configs.iter().enumerate() {
        let s = best_detail[idx].as_ref().unwrap();
        let mode = if exact { "use_threads" } else { "set_threads" };
        let pct = if s.timing.solve_s > 0.0 {
            100.0 * s.timing.control_s / s.timing.solve_s
        } else {
            0.0
        };
        let dev = s
            .initialization
            .as_ref()
            .map_or(0.0, |init| init.relative_voltage_deviation);
        println!(
            "| {:.0} | {part} | {mode} | {threads} | {} | {} ({}) | {:.2} | {:.4} | {:.4} | {:.4} | {:.1} | {} | {} | {:.2e} |",
            h * 1e6,
            s.threads,
            s.parts,
            s.largest_part_unknowns,
            best_plain[idx] * 1e6,
            s.timing.solve_s,
            s.timing.control_s,
            s.timing.control_preview_s,
            pct,
            s.control_loop_iterations,
            s.operating_point_iterations,
            dev,
        );
    }

    // Eight PWM inverters with `switching: interpolated`: the previews of the
    // gate signals within the steps (not in `control_s`), by one thread and
    // by four.
    println!();
    println!(
        "| PWM, interpolated: step (us) | Threads | Per step (us) | solve_s | control_s | \
         control_preview_s | Previews | control_preview_s / solve_s (%) |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for h in [10e-6, 20e-6] {
        let model = pwm_inverters_on_lines(h, 0.02, "interpolated");
        for threads in [1, 4] {
            let mut best: Option<(f64, RunStats)> = None;
            for _ in 0..ROUNDS {
                let (per_step, stats) = run_control_bench(&model, "auto", threads, false, true);
                if best
                    .as_ref()
                    .is_none_or(|b| stats.timing.solve_s < b.1.timing.solve_s)
                {
                    best = Some((per_step, stats));
                }
            }
            let (per_step, s) = best.unwrap();
            println!(
                "| {:.0} | {threads} | {:.2} | {:.4} | {:.4} | {:.4} | {} | {:.1} |",
                h * 1e6,
                per_step * 1e6,
                s.timing.solve_s,
                s.timing.control_s,
                s.timing.control_preview_s,
                s.timing.control_preview_calls,
                100.0 * s.timing.control_preview_s / s.timing.solve_s,
            );
        }
    }
}

/// Eight three-phase two-level PWM inverters (the bridge of
/// `tests/pwm_inverter.rs`: switches with antiparallel diodes between
/// +-375 V, an L filter of 0.2 ohm and 2 mH, modulation 0.89 fixed, carrier
/// 2450 Hz shifted by 45 deg from one inverter to the next), each with a
/// load of 3.2 ohm and 1 mH per phase on its bus, the buses joined into a
/// ring by 50 km travelling-wave lines (169 us), and a 400 V source behind
/// 0.02 ohm and 0.2 mH on the first bus.
fn pwm_inverters_on_lines(h: f64, end: f64, switching: &str) -> Value {
    let n = 8;
    let seq = |r: f64, l: f64| json!({"type": "sequence", "r1_ohm": r, "l1_h": l, "r0_ohm": r, "l0_h": l});
    let mut c = vec![
        json!({"type": "three_phase_source", "name": "G0", "bus": "g", "line_voltage_rms_v": 400.0, "frequency_hz": F}),
        json!({"type": "coupled_rl", "name": "ZG", "buses": ["g", "b0"], "impedance": seq(0.02, 0.2e-3)}),
    ];
    let mut controls = Vec::new();
    for (ph, angle) in [("a", 0.0), ("b", -120.0), ("c", 120.0)] {
        controls.push(json!({"type": "sine_wave", "name": format!("m_{ph}"), "amplitude": 0.89, "frequency_hz": F,
            "phase_deg": 90.0 + 11.9 + angle}));
    }
    for k in 0..n {
        let (dcp, dcn, sw, b) = (
            format!("dcp{k}"),
            format!("dcn{k}"),
            format!("sw{k}"),
            format!("b{k}"),
        );
        c.push(json!({"type": "voltage_source", "name": format!("EP{k}"), "nodes": [dcp, "gnd"], "waveform": {"type": "dc", "value": 375.0}}));
        c.push(json!({"type": "voltage_source", "name": format!("EN{k}"), "nodes": [dcn, "gnd"], "waveform": {"type": "dc", "value": -375.0}}));
        c.push(json!({"type": "coupled_rl", "name": format!("LF{k}"), "buses": [sw, b], "impedance": seq(0.2, 2e-3)}));
        c.push(json!({"type": "coupled_rl", "name": format!("LD{k}"), "buses": [b, "gnd"], "impedance": seq(3.2, 1e-3)}));
        c.push(json!({"type": "bergeron_line", "name": format!("L{k}"), "buses": [b, format!("b{}", (k + 1) % n)], "length_km": 50.0,
            "per_km": {"type": "sequence", "r1_ohm_per_km": 0.03, "l1_h_per_km": 0.9e-3, "c1_f_per_km": 12.7e-9,
                       "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 7e-9}}));
        let carrier = format!("carrier{k}");
        controls.push(json!({"type": "triangle_wave", "name": carrier, "frequency_hz": 2450.0, "minimum": -1.0, "maximum": 1.0,
            "phase_deg": 45.0 * k as f64}));
        for ph in ["a", "b", "c"] {
            let node = format!("{sw}.{ph}");
            let (gp, gn) = (format!("gp{k}{ph}"), format!("gn{k}{ph}"));
            c.push(json!({"type": "controlled_switch", "name": format!("SP{k}{ph}"), "nodes": [dcp, node], "gate": gp}));
            c.push(json!({"type": "controlled_switch", "name": format!("SN{k}{ph}"), "nodes": [node, dcn], "gate": gn}));
            c.push(json!({"type": "diode", "name": format!("DP{k}{ph}"), "nodes": [node, dcp]}));
            c.push(json!({"type": "diode", "name": format!("DN{k}{ph}"), "nodes": [dcn, node]}));
            controls.push(
                json!({"type": "comparator", "name": gp, "inputs": [format!("m_{ph}"), carrier]}),
            );
            controls.push(
                json!({"type": "comparator", "name": gn, "inputs": [carrier, format!("m_{ph}")]}),
            );
        }
    }
    json!({"format": "openkeito-model", "version": "0.5",
        "simulation": {"time_step_s": h, "end_time_s": end, "switching": switching, "output_interval_steps": 10},
        "components": c, "controls": controls,
        "outputs": [{"type": "branch_current", "component": "LF0"}, {"type": "branch_current", "component": "LF7"},
                    {"type": "bus_voltage", "bus": "b4"}]})
}

/// Issue #51, before it is begun: the time per step of eight PWM inverters
/// joined by lines, divided at the lines and solved by 1, 2, 4 and 8
/// threads, and the share of the steps that are solved stage by stage over
/// the whole circuit (a switching action at the start of the step, a split
/// step, or with "interpolated" every step: the zero crossings of the
/// diodes are looked for in each). Pin the process to the P cores:
/// `cmd /c start /b /wait /affinity C03C03 <test executable> --ignored --nocapture pwm_inverters_per_step`.
#[test]
#[ignore = "run by hand with --release"]
fn pwm_inverters_per_step() {
    const ROUNDS: usize = 3;
    let end = 0.06;
    println!("| switching | h (us) | partitioning | parts (largest) | threads | per step (us) | steps by parts | split steps | events |");
    println!("|---|---|---|---|---|---|---|---|---|");
    for (switching, h) in [
        ("interpolated", 10e-6),
        ("interpolated", 20e-6),
        ("grid", 10e-6),
        ("grid", 20e-6),
    ] {
        let model = pwm_inverters_on_lines(h, end, switching);
        let mut first: Option<Vec<Vec<f64>>> = None;
        for (partitioning, threads) in [
            ("off", 1),
            ("auto", 1),
            ("auto", 2),
            ("auto", 4),
            ("auto", 8),
            ("every_line", 1),
            ("every_line", 2),
            ("every_line", 4),
            ("every_line", 8),
        ] {
            let mut best = f64::INFINITY;
            let mut last = None;
            for _ in 0..ROUNDS {
                let (per_step, stats, rows) = timed(&model, partitioning, threads);
                best = best.min(per_step);
                last = Some((stats, rows));
            }
            let (stats, rows) = last.unwrap();
            // The rows do not depend on the threads.
            if threads == 1 {
                first = Some(rows);
            } else {
                assert!(first.as_ref() == Some(&rows), "{partitioning} {threads}");
            }
            println!(
                "| {switching} | {:.0} | {partitioning} | {} ({}) | {} | {:.2} | {:.1} % | {:.1} % | {} |",
                h * 1e6,
                stats.parts,
                stats.largest_part_unknowns,
                stats.threads,
                best * 1e6,
                100.0 * stats.steps_solved_by_parts as f64 / stats.steps as f64,
                100.0 * stats.split_steps as f64 / stats.steps as f64,
                stats.events.len()
            );
        }
    }
}

/// Issue #51, stage 1 (M13 stage 2): the time per step on one thread with
/// the steps with switching actions solved over the whole circuit, as
/// before, and with every part taking its own switching actions and
/// instants, and the ratio of the two. The rows of both are compared with
/// the undivided run ("off"). The rounds take the two in turn, and the best
/// of each is kept. Pin the process to one P core:
/// `cmd /c start /b /wait /affinity 400 <test executable> --ignored --nocapture switching_by_parts_per_step`.
/// `OPENKEITO_BENCH_ROUNDS` sets the rounds (3).
#[test]
#[ignore = "run by hand with --release"]
fn switching_by_parts_per_step() {
    let rounds = numbers("OPENKEITO_BENCH_ROUNDS", "3")[0].max(1);
    println!(
        "| Case | Switching | h (us) | Partitioning | Parts (largest) | Over the whole (us) | By parts (us) | Ratio | Steps with actions (share of the time by parts) | Split steps (whole / by parts) | Events | Apart from off: whole / by parts |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|---|---|");
    let mut cases: Vec<(String, Value, &str, f64)> = Vec::new();
    for (switching, h) in [
        ("interpolated", 10e-6),
        ("interpolated", 20e-6),
        ("grid", 10e-6),
        ("grid", 20e-6),
    ] {
        cases.push((
            "8 PWM inverters".into(),
            pwm_inverters_on_lines(h, 0.06, switching),
            switching,
            h,
        ));
    }
    for n in numbers("OPENKEITO_BENCH_BUSES", "1000") {
        if n > 0 {
            let mut m = ring_of(n, 10e-6, 0.2, "bergeron_line");
            m["simulation"]["switching"] = "interpolated".into();
            cases.push((format!("ring of {n} buses"), m, "interpolated", 10e-6));
        }
    }
    for (name, model, switching, h) in &cases {
        let (_, _, off) = timed(model, "off", 1);
        for partitioning in ["auto", "every_line"] {
            let (mut whole, mut own) = (f64::INFINITY, f64::INFINITY);
            let mut last = None;
            for _ in 0..rounds {
                let (w, ws, wr) = timed_switching(model, partitioning, 1, true);
                let (p, ps, pr) = timed_switching(model, partitioning, 1, false);
                whole = whole.min(w);
                own = own.min(p);
                last = Some((ws, wr, ps, pr));
            }
            let (ws, wr, ps, pr) = last.unwrap();
            if ps.parts == 1 {
                continue;
            }
            println!(
                "| {name} | {switching} | {:.0} | {partitioning} | {} ({}) | {:.2} | {:.2} | {:.2} | {:.1} % ({:.0} %) | {:.1} / {:.1} % | {} / {} | {:.1e} / {:.1e} |",
                h * 1e6,
                ps.parts,
                ps.largest_part_unknowns,
                whole * 1e6,
                own * 1e6,
                whole / own,
                100.0 * ps.steps_with_actions as f64 / ps.steps as f64,
                100.0 * ps.timing.action_steps_s / (ps.timing.total_s - ps.timing.output_s),
                100.0 * ws.split_steps as f64 / ws.steps as f64,
                100.0 * ps.split_steps as f64 / ps.steps as f64,
                ws.events.len(),
                ps.events.len(),
                relative_difference(&off, &wr),
                relative_difference(&off, &pr),
            );
        }
    }
}

/// Writes the models of `switching_by_parts_per_step` (with "every_line") to
/// the folder `OPENKEITO_BENCH_OUT`, for `scripts/switching_by_parts.py`,
/// which runs them with `openkeito run` and can compare with an older
/// version of the program.
#[test]
#[ignore = "run by hand"]
fn write_switching_models() {
    let dir = std::path::PathBuf::from(std::env::var("OPENKEITO_BENCH_OUT").expect("a folder"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut models = Vec::new();
    for (switching, h) in [
        ("interpolated", 10e-6),
        ("interpolated", 20e-6),
        ("grid", 10e-6),
        ("grid", 20e-6),
    ] {
        let name = format!("pwm_inverters_{switching}_{:.0}us", h * 1e6);
        models.push((name, pwm_inverters_on_lines(h, 0.06, switching)));
    }
    let mut ring = ring_of(1000, 10e-6, 0.2, "bergeron_line");
    ring["simulation"]["switching"] = "interpolated".into();
    models.push(("ring_1000_interpolated".into(), ring));
    for (name, mut model) in models {
        model["simulation"]["partitioning"] = "every_line".into();
        model["version"] = "0.5".into();
        std::fs::write(dir.join(format!("{name}.json")), model.to_string()).unwrap();
    }
}

/// The steps with switching actions solved part by part on threads (issue
/// #51): every model of OPENKEITO_BENCH_MODELS ("path|partitioning;...",
/// partitioning "as-is" to keep the model's) run on the numbers of threads
/// of OPENKEITO_BENCH_THREADS (default "1,2,4,8"), exactly as many
/// (`use_threads`), OPENKEITO_BENCH_ROUNDS times in turn (default 5). Prints
/// the median time per step without the output, and checks that the rows,
/// the events and the counts are those of one thread to the last bit. Pin
/// the process to the cores to use (`start /affinity`).
#[test]
#[ignore = "run by hand"]
fn parallel_switching_per_step() {
    let threads = numbers("OPENKEITO_BENCH_THREADS", "1,2,4,8");
    let rounds = numbers("OPENKEITO_BENCH_ROUNDS", "5")[0].max(1);
    let models = std::env::var("OPENKEITO_BENCH_MODELS").expect("models");
    println!(
        "| Model | Partitioning | Parts | {} |",
        threads
            .iter()
            .map(|t| format!("{t} threads (us)"))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    println!("|---|---|---|{}", "---|".repeat(threads.len()));
    for entry in models.split(';').filter(|e| !e.is_empty()) {
        let (path, partitioning) = entry.split_once('|').unwrap_or((entry, "as-is"));
        let text = std::fs::read_to_string(path).expect("a model");
        let mut model: Value = serde_json::from_str(&text).expect("JSON");
        if partitioning != "as-is" {
            model["simulation"]["partitioning"] = partitioning.into();
        }
        let loaded = openkeito_model::load_str(&model.to_string()).expect("valid model");
        let mut times = vec![Vec::new(); threads.len()];
        let mut reference: Option<(Vec<u64>, String)> = None;
        let mut parts = 0;
        for _ in 0..rounds {
            for (i, &n) in threads.iter().enumerate() {
                let mut sim = Simulator::from_model(&loaded.model).expect("builds");
                sim.use_threads(n);
                let mut bits = Vec::new();
                let stats = sim
                    .run(|t, row| {
                        bits.push(t.to_bits());
                        bits.extend(row.iter().map(|v| v.to_bits()));
                        Ok(())
                    })
                    .expect("runs");
                parts = stats.parts;
                times[i].push((stats.timing.total_s - stats.timing.output_s) / stats.steps as f64);
                let counts = format!(
                    "{:?} {} {} {} {} {} {}",
                    stats
                        .events
                        .iter()
                        .map(|e| (e.time_s.to_bits(), e.component.clone(), e.action))
                        .collect::<Vec<_>>(),
                    stats.factorizations,
                    stats.solves,
                    stats.resolves,
                    stats.instants_within_steps,
                    stats.split_steps,
                    stats.cycle_fallbacks,
                );
                match &reference {
                    None => reference = Some((bits, counts)),
                    Some((b, c)) => {
                        assert!(*b == bits, "{path}: rows differ on {n} threads");
                        assert!(
                            *c == counts,
                            "{path}: events or counts differ on {n} threads"
                        );
                    }
                }
            }
        }
        let median = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let cells: Vec<String> = times
            .iter_mut()
            .map(|v| format!("{:.3}", 1e6 * median(v)))
            .collect();
        println!(
            "| {path} | {partitioning} | {parts} | {} |",
            cells.join(" | ")
        );
    }
}

/// The models of `benchmarks/models/`, from the generators above: a ring of
/// 100 buses with pi lines (the sparse LU), the same ring with travelling-wave
/// lines divided at every line (the parts and their threads), and the eight
/// PWM inverters on lines (switching within steps, solved by parts). They are
/// short (6000 and 2000 steps) so that `tests/work_counts.rs` of
/// `openkeito-cli` counts their work in every `cargo test`; the fault of the
/// rings is moved to 0.02-0.04 s for that. The files, not this function, are
/// the reference: running it again (`OPENKEITO_BENCH_OUT=benchmarks/models`)
/// changes the counts and the times only if a generator changed, and then
/// `benchmarks/work_counts.json` is updated with them
/// (docs/benchmarks.md).
#[test]
#[ignore = "run by hand"]
fn write_benchmark_models() {
    let dir = std::path::PathBuf::from(std::env::var("OPENKEITO_BENCH_OUT").expect("a folder"));
    std::fs::create_dir_all(&dir).unwrap();
    let early_fault = |mut m: Value| {
        for c in m["components"].as_array_mut().unwrap() {
            if c["type"] == "fault" {
                c["start_time_s"] = 0.02.into();
                c["clear_time_s"] = 0.04.into();
            }
        }
        m
    };
    let mut divided = early_fault(ring_of(100, 10e-6, 0.06, "bergeron_line"));
    divided["simulation"]["partitioning"] = "every_line".into();
    let mut inverters = pwm_inverters_on_lines(10e-6, 0.02, "interpolated");
    inverters["simulation"]["partitioning"] = "every_line".into();
    let models = [
        (
            "ring_100_pi",
            early_fault(ring_of(100, 10e-6, 0.06, "pi_line")),
        ),
        ("ring_100_bergeron_divided", divided),
        ("pwm_inverters_8_divided", inverters),
    ];
    for (name, model) in models {
        // One component or control block per line: small diffs, short files.
        let mut text = String::from("{\n");
        let keys = [
            "format",
            "version",
            "name",
            "simulation",
            "components",
            "controls",
            "outputs",
        ];
        let object = model.as_object().unwrap();
        assert!(object.keys().all(|k| keys.contains(&k.as_str())));
        let present: Vec<&str> = keys
            .into_iter()
            .filter(|k| object.contains_key(*k))
            .collect();
        for (i, key) in present.iter().enumerate() {
            let value = &object[*key];
            let comma = if i + 1 < present.len() { "," } else { "" };
            match value.as_array() {
                Some(items) => {
                    text.push_str(&format!("  {key:?}: [\n"));
                    for (j, item) in items.iter().enumerate() {
                        let comma = if j + 1 < items.len() { "," } else { "" };
                        text.push_str(&format!("    {item}{comma}\n"));
                    }
                    text.push_str(&format!("  ]{comma}\n"));
                }
                None => text.push_str(&format!("  {key:?}: {value}{comma}\n")),
            }
        }
        text.push_str("}\n");
        std::fs::write(dir.join(format!("{name}.json")), text).unwrap();
    }
}
