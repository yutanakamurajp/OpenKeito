//! Per-step latency and real-time throughput benchmark runner.
//!
//! Measures either uninstrumented throughput (`--mode throughput`, using the
//! zero-cost `NoObserver` path) or per-step / per-chunk wall-clock latency
//! distributions (`--mode latency`, using `Simulator::run_with_step_observer`
//! with a pre-allocated buffer so zero heap allocations occur in the observer).
//!
//! Output modes:
//! - `--output-mode none`: discards emitted rows without touching the disk.
//! - `--output-mode binary`: writes `result.okbin` using `openkeito-cli`'s
//!   production OKBIN v1 writer (`ResultWriter`).
//! - `--output-mode csv`: writes `result.csv` using `openkeito-cli`'s
//!   production CSV writer (`ResultWriter`).

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use openkeito_cli::{load_file, ResultFormat, ResultWriter};
use openkeito_core::clock::Stopwatch;
use openkeito_core::{available_threads, RunStats, Simulator, StepTimingRecord};
use openkeito_model::{Diagnostic, ValidatedModel};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BenchMode {
    Throughput,
    Latency,
}

impl BenchMode {
    fn as_str(self) -> &'static str {
        match self {
            BenchMode::Throughput => "throughput",
            BenchMode::Latency => "latency",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputMode {
    None,
    Binary,
    Csv,
}

impl OutputMode {
    fn as_str(self) -> &'static str {
        match self {
            OutputMode::None => "none",
            OutputMode::Binary => "binary",
            OutputMode::Csv => "csv",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ThreadsArg {
    Exact(usize),
    Auto,
}

impl ThreadsArg {
    fn as_str(&self) -> String {
        match self {
            ThreadsArg::Exact(n) => n.to_string(),
            ThreadsArg::Auto => "auto".to_string(),
        }
    }
}

struct Args {
    model: PathBuf,
    threads: Option<ThreadsArg>,
    max_chunk: Option<u64>,
    mode: BenchMode,
    output_mode: OutputMode,
    out: Option<PathBuf>,
    force: bool,
    output_interval_steps: Option<u64>,
    warmup_steps: Option<u64>,
    json_compact: bool,
    validate_only: bool,
}

fn usage() -> &'static str {
    "Usage: realtime_bench --model <path> [options]\n\
     \n\
     Options:\n\
       --model <path>                 Model JSON file (required)\n\
       --threads <N|auto>             Fixed thread count N (use_threads) or \"auto\"\n\
       --max-chunk <N>                Cap windowed chunk length (1 disables chunking)\n\
       --mode <throughput|latency>    Benchmark mode (default: latency)\n\
       --output-mode <none|binary|csv> Result writer mode (default: none)\n\
       --out <dir>                    Output directory (required for binary/csv)\n\
       --force                        Overwrite existing result files in --out\n\
       --output-interval-steps <K>    Override simulation.output_interval_steps (>= 1)\n\
       --warmup-steps <W>             Warm-up steps excluded from steady stats\n\
                                      (default: min(1000, steps / 20))\n\
       --validate-only                Validate the model and print JSON without running\n\
       --json                         Print compact JSON to stdout\n\
       -h, --help                     Print this help message"
}

fn parse_args() -> Result<Option<Args>, String> {
    let mut it = std::env::args().skip(1);
    let mut model: Option<PathBuf> = None;
    let mut threads: Option<ThreadsArg> = None;
    let mut max_chunk: Option<u64> = None;
    let mut mode = BenchMode::Latency;
    let mut output_mode = OutputMode::None;
    let mut out: Option<PathBuf> = None;
    let mut force = false;
    let mut output_interval_steps: Option<u64> = None;
    let mut warmup_steps: Option<u64> = None;
    let mut json_compact = false;
    let mut validate_only = false;

    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{}", usage());
                return Ok(None);
            }
            "--model" => {
                let v = it.next().ok_or("--model requires a path")?;
                model = Some(PathBuf::from(v));
            }
            "--threads" => {
                let v = it.next().ok_or("--threads requires <N|auto>")?;
                if v == "auto" {
                    threads = Some(ThreadsArg::Auto);
                } else {
                    let n: usize = v
                        .parse()
                        .map_err(|_| format!("invalid --threads value: {v}"))?;
                    if n == 0 {
                        return Err("--threads must be >= 1 or \"auto\"".to_string());
                    }
                    threads = Some(ThreadsArg::Exact(n));
                }
            }
            "--max-chunk" => {
                let v = it.next().ok_or("--max-chunk requires a positive integer")?;
                let n: u64 = v
                    .parse()
                    .map_err(|_| format!("invalid --max-chunk value: {v}"))?;
                if n == 0 {
                    return Err("--max-chunk must be >= 1".to_string());
                }
                max_chunk = Some(n);
            }
            "--mode" => {
                let v = it.next().ok_or("--mode requires throughput or latency")?;
                mode = match v.as_str() {
                    "throughput" => BenchMode::Throughput,
                    "latency" => BenchMode::Latency,
                    _ => return Err(format!("invalid --mode value: {v}")),
                };
            }
            "--output-mode" => {
                let v = it
                    .next()
                    .ok_or("--output-mode requires none, binary, or csv")?;
                output_mode = match v.as_str() {
                    "none" => OutputMode::None,
                    "binary" => OutputMode::Binary,
                    "csv" => OutputMode::Csv,
                    _ => return Err(format!("invalid --output-mode value: {v}")),
                };
            }
            "--out" => {
                let v = it.next().ok_or("--out requires a directory path")?;
                out = Some(PathBuf::from(v));
            }
            "--force" => {
                force = true;
            }
            "--output-interval-steps" => {
                let v = it
                    .next()
                    .ok_or("--output-interval-steps requires a positive integer")?;
                let k: u64 = v
                    .parse()
                    .map_err(|_| format!("invalid --output-interval-steps value: {v}"))?;
                if k == 0 {
                    return Err("--output-interval-steps must be >= 1".to_string());
                }
                output_interval_steps = Some(k);
            }
            "--warmup-steps" => {
                let v = it
                    .next()
                    .ok_or("--warmup-steps requires a non-negative integer")?;
                let w: u64 = v
                    .parse()
                    .map_err(|_| format!("invalid --warmup-steps value: {v}"))?;
                warmup_steps = Some(w);
            }
            "--validate-only" => {
                validate_only = true;
            }
            "--json" => {
                json_compact = true;
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
    }

    let model = model.ok_or_else(|| "missing required argument --model <path>".to_string())?;
    if !validate_only && output_mode != OutputMode::None && out.is_none() {
        return Err("--out <dir> is required when --output-mode is binary or csv".to_string());
    }
    Ok(Some(Args {
        model,
        threads,
        max_chunk,
        mode,
        output_mode,
        out,
        force,
        output_interval_steps,
        warmup_steps,
        json_compact,
        validate_only,
    }))
}

fn calibrate_timer_ns() -> u64 {
    const SAMPLES: usize = 1001;
    let mut deltas = [0u64; SAMPLES];
    for slot in &mut deltas {
        let a = Instant::now();
        std::hint::black_box(&a);
        let b = Instant::now();
        *slot = u64::try_from(b.duration_since(a).as_nanos()).unwrap_or(u64::MAX);
    }
    deltas.sort_unstable();
    deltas[SAMPLES / 2]
}

fn percentile_f64(sorted: &[f64], p: f64) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    let idx = ((p * (n - 1) as f64).ceil() as usize).min(n - 1);
    sorted[idx]
}

fn percentile_u64(sorted: &[u64], p: f64) -> u64 {
    let n = sorted.len();
    if n == 0 {
        return 0;
    }
    let idx = ((p * (n - 1) as f64).ceil() as usize).min(n - 1);
    sorted[idx]
}

fn summarize_series(values: &mut [f64], max_step: u64) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    values.sort_by(f64::total_cmp);
    let n = values.len();
    let sum: f64 = values.iter().sum();
    let mean = sum / n as f64;
    json!({
        "count": n,
        "min": values[0],
        "mean": mean,
        "median": percentile_f64(values, 0.50),
        "p95": percentile_f64(values, 0.95),
        "p99": percentile_f64(values, 0.99),
        "p99_9": percentile_f64(values, 0.999),
        "p99_99": percentile_f64(values, 0.9999),
        "max": values[n - 1],
        "max_step": max_step,
    })
}

fn summarize_window(records: &[StepTimingRecord], min_step: u64, h: f64) -> Value {
    let slice: Vec<&StepTimingRecord> = records.iter().filter(|r| r.step >= min_step).collect();
    if slice.is_empty() {
        return Value::Null;
    }
    let total_steps: u64 = slice.iter().map(|r| r.count).sum();
    let cap = usize::try_from(total_steps).unwrap_or(0);
    let mut compute_vals = Vec::with_capacity(cap);
    let mut total_vals = Vec::with_capacity(cap);
    let mut max_compute = -1.0_f64;
    let mut max_compute_step = 0u64;
    let mut max_total = -1.0_f64;
    let mut max_total_step = 0u64;

    let mut chunk_total_ns = Vec::new();
    let mut chunk_compute_max_ns = 0u64;
    let mut chunk_max_ns = 0u64;
    let mut chunk_max_step = 0u64;
    let mut chunk_max_len = 0u64;
    let mut chunk_max_ratio_to_lh = 0.0_f64;
    let mut chunk_compute_max_ratio_to_lh = 0.0_f64;
    let mut max_chunk_len = 1u64;

    let h_ns = h * 1e9;
    for rec in &slice {
        max_chunk_len = max_chunk_len.max(rec.count);
        let c_per = rec.compute_ns as f64 / rec.count as f64;
        let t_per = rec.total_ns as f64 / rec.count as f64;
        if c_per > max_compute {
            max_compute = c_per;
            max_compute_step = rec.step;
        }
        if t_per > max_total {
            max_total = t_per;
            max_total_step = rec.step;
        }
        for _ in 0..rec.count {
            compute_vals.push(c_per);
            total_vals.push(t_per);
        }
        if rec.count >= 2 {
            chunk_total_ns.push(rec.total_ns);
            if rec.compute_ns > chunk_compute_max_ns {
                chunk_compute_max_ns = rec.compute_ns;
            }
            if rec.total_ns >= chunk_max_ns {
                chunk_max_ns = rec.total_ns;
                chunk_max_step = rec.step;
                chunk_max_len = rec.count;
            }
            let lh_ns = rec.count as f64 * h_ns;
            if lh_ns > 0.0 {
                chunk_max_ratio_to_lh = chunk_max_ratio_to_lh.max(rec.total_ns as f64 / lh_ns);
                chunk_compute_max_ratio_to_lh =
                    chunk_compute_max_ratio_to_lh.max(rec.compute_ns as f64 / lh_ns);
            }
        }
    }

    let chunk_count = chunk_total_ns.len();
    let (chunk_median_ns, chunk_p99_9_ns) = if chunk_total_ns.is_empty() {
        (Value::Null, Value::Null)
    } else {
        chunk_total_ns.sort_unstable();
        (
            json!(percentile_u64(&chunk_total_ns, 0.50)),
            json!(percentile_u64(&chunk_total_ns, 0.999)),
        )
    };

    json!({
        "steps": total_steps,
        "records": slice.len(),
        "amortized": max_chunk_len > 1,
        "compute_ns": summarize_series(&mut compute_vals, max_compute_step),
        "total_ns": summarize_series(&mut total_vals, max_total_step),
        "chunks": chunk_count,
        "chunk_max_ns": if chunk_count > 0 { json!(chunk_max_ns) } else { Value::Null },
        "chunk_compute_max_ns": if chunk_count > 0 { json!(chunk_compute_max_ns) } else { Value::Null },
        "chunk_max_step": if chunk_count > 0 { json!(chunk_max_step) } else { Value::Null },
        "chunk_max_len": if chunk_count > 0 { json!(chunk_max_len) } else { Value::Null },
        "chunk_max_ratio_to_lh": if chunk_count > 0 { json!(chunk_max_ratio_to_lh) } else { Value::Null },
        "chunk_compute_max_ratio_to_lh": if chunk_count > 0 { json!(chunk_compute_max_ratio_to_lh) } else { Value::Null },
        "chunk_median_ns": chunk_median_ns,
        "chunk_p99_9_ns": chunk_p99_9_ns,
    })
}

fn diagnostics_json(diags: &[Diagnostic]) -> Value {
    Value::Array(
        diags
            .iter()
            .map(|d| {
                json!({
                    "code": d.code,
                    "path": d.path,
                    "message": d.message,
                })
            })
            .collect(),
    )
}

fn print_json(value: &Value, compact: bool) {
    if compact {
        println!("{}", serde_json::to_string(value).expect("serializes JSON"));
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(value).expect("serializes JSON")
        );
    }
}

fn run_with_sink<F>(
    simulator: Simulator,
    mode: BenchMode,
    expected_steps: usize,
    sink: F,
) -> (
    RunStats,
    Result<(), openkeito_core::SimError>,
    Vec<StepTimingRecord>,
)
where
    F: FnMut(f64, &[f64]) -> std::io::Result<()>,
{
    match mode {
        BenchMode::Throughput => {
            let (stats, res) = simulator.run_with_stats(sink);
            (stats, res, Vec::new())
        }
        BenchMode::Latency => {
            let mut records = Vec::with_capacity(expected_steps);
            let (stats, res) = simulator.run_with_step_observer(sink, |rec| records.push(rec));
            (stats, res, records)
        }
    }
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(Some(a)) => a,
        Ok(None) => return ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("error: {msg}\n\n{}", usage());
            return ExitCode::from(2);
        }
    };

    let model_dir = args
        .model
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new(""));

    let (loaded, _sha256) = match load_file(&args.model) {
        Ok(loaded) => loaded,
        Err(errors) => {
            let doc = json!({
                "valid": false,
                "status": "invalid",
                "model": args.model.display().to_string(),
                "errors": diagnostics_json(&errors),
                "warnings": [],
            });
            print_json(&doc, args.json_compact);
            return ExitCode::from(2);
        }
    };

    let dll_errors = openkeito_core::dll::check(&loaded.model, model_dir);
    if !dll_errors.is_empty() {
        let doc = json!({
            "valid": false,
            "status": "invalid",
            "model": args.model.display().to_string(),
            "errors": diagnostics_json(&dll_errors),
            "warnings": diagnostics_json(&loaded.warnings),
        });
        print_json(&doc, args.json_compact);
        return ExitCode::from(2);
    }

    let (validated, load_warnings): (ValidatedModel, Vec<Diagnostic>) =
        if let Some(interval) = args.output_interval_steps {
            let mut raw = loaded.model.into_model();
            raw.simulation.output_interval_steps = Some(interval);
            match ValidatedModel::new(raw) {
                Ok(v) => {
                    let warnings = v.warnings().to_vec();
                    (v, warnings)
                }
                Err(errors) => {
                    let doc = json!({
                        "valid": false,
                        "status": "invalid",
                        "model": args.model.display().to_string(),
                        "errors": diagnostics_json(&errors),
                        "warnings": [],
                    });
                    print_json(&doc, args.json_compact);
                    return ExitCode::from(2);
                }
            }
        } else {
            (loaded.model, loaded.warnings)
        };

    if args.validate_only {
        let doc = json!({
            "valid": true,
            "status": "valid",
            "model": args.model.display().to_string(),
            "model_name": validated.name,
            "warnings": diagnostics_json(&load_warnings),
        });
        print_json(&doc, args.json_compact);
        return ExitCode::SUCCESS;
    }

    let h = validated.simulation.time_step_s;
    let end_time_s = validated.simulation.end_time_s;
    let output_interval_steps = validated.simulation.output_interval();
    let expected_steps_u64 = openkeito_model::step_count(&validated.simulation);
    let expected_steps = usize::try_from(expected_steps_u64).unwrap_or(0);
    let warmup_steps = args
        .warmup_steps
        .unwrap_or_else(|| 1000u64.min(expected_steps_u64 / 20));
    let model_name = validated.name.clone();

    let timer_calibration_ns = calibrate_timer_ns();

    let build_started = Stopwatch::start();
    let mut simulator = match Simulator::new_in(&validated, model_dir) {
        Ok(sim) => sim,
        Err(errors) => {
            let doc = json!({
                "valid": false,
                "status": "invalid",
                "model": args.model.display().to_string(),
                "errors": diagnostics_json(&errors),
                "warnings": diagnostics_json(&load_warnings),
            });
            print_json(&doc, args.json_compact);
            return ExitCode::from(2);
        }
    };
    if let Some(threads) = &args.threads {
        match *threads {
            ThreadsArg::Exact(n) => simulator.use_threads(n),
            ThreadsArg::Auto => simulator.set_threads(available_threads()),
        }
    }
    if let Some(max_chunk) = args.max_chunk {
        simulator = simulator.with_max_chunk(Some(max_chunk));
    }
    let build_s = build_started.elapsed_s();

    let columns = simulator.columns().to_vec();
    let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
    let columns_json = json!(columns);

    let mut writer = match args.output_mode {
        OutputMode::None => None,
        OutputMode::Binary | OutputMode::Csv => {
            let fmt = match args.output_mode {
                OutputMode::Binary => ResultFormat::Binary,
                OutputMode::Csv => ResultFormat::Csv,
                OutputMode::None => unreachable!(),
            };
            let out_dir = args.out.as_deref().expect("--out checked in parse_args");
            match ResultWriter::create(out_dir, args.force, fmt, &columns_json, &names) {
                Ok(w) => Some(w),
                Err(errors) => {
                    let doc = json!({
                        "valid": false,
                        "status": "invalid",
                        "model": args.model.display().to_string(),
                        "errors": diagnostics_json(&errors),
                        "warnings": diagnostics_json(&load_warnings),
                    });
                    print_json(&doc, args.json_compact);
                    return ExitCode::from(2);
                }
            }
        }
    };

    let run_started = Stopwatch::start();
    let (stats, sim_result, records) = match writer.as_mut() {
        Some(w) => run_with_sink(simulator, args.mode, expected_steps, |t, values| {
            w.row(t, values)
        }),
        None => run_with_sink(simulator, args.mode, expected_steps, |_, _| Ok(())),
    };
    let finish_result = match writer.as_mut() {
        Some(w) => w.finish(),
        None => Ok(()),
    };
    let run_result =
        sim_result.and_then(|()| finish_result.map_err(openkeito_core::SimError::Output));
    let wall_run_s = run_started.elapsed_s();

    let mut warnings = load_warnings;
    warnings.extend(stats.warnings.iter().cloned());

    let sim_time_s = stats.steps as f64 * h;
    let compute_s = (stats.timing.total_s - stats.timing.output_s).max(0.0);
    let rtf = if sim_time_s > 0.0 {
        Some(wall_run_s / sim_time_s)
    } else {
        None
    };
    let compute_rtf = if sim_time_s > 0.0 {
        Some(compute_s / sim_time_s)
    } else {
        None
    };
    let mean_step_ns = if stats.steps > 0 {
        Some(wall_run_s * 1e9 / stats.steps as f64)
    } else {
        None
    };
    let compute_mean_step_ns = if stats.steps > 0 {
        Some(compute_s * 1e9 / stats.steps as f64)
    } else {
        None
    };

    let (chunks, chunked_steps, max_chunk_observed, steady, all_steps) = match args.mode {
        BenchMode::Throughput => (0usize, 0u64, Value::Null, Value::Null, Value::Null),
        BenchMode::Latency => {
            let chunks = records.iter().filter(|r| r.count >= 2).count();
            let chunked_steps: u64 = records
                .iter()
                .filter(|r| r.count >= 2)
                .map(|r| r.count)
                .sum();
            let max_obs = records.iter().map(|r| r.count).max().unwrap_or(0);
            let steady = summarize_window(&records, warmup_steps, h);
            let all_steps = summarize_window(&records, 0, h);
            (chunks, chunked_steps, json!(max_obs), steady, all_steps)
        }
    };

    let top_chunk_source = if steady.is_object() {
        &steady
    } else {
        &all_steps
    };
    let chunk_max_ns = top_chunk_source
        .get("chunk_max_ns")
        .cloned()
        .unwrap_or(Value::Null);
    let chunk_max_ratio_to_lh = top_chunk_source
        .get("chunk_max_ratio_to_lh")
        .cloned()
        .unwrap_or(Value::Null);

    let (status, error_json, exit_code) = match &run_result {
        Ok(()) => ("completed", Value::Null, ExitCode::SUCCESS),
        Err(e) => {
            let d = e.to_diagnostic();
            (
                "failed",
                json!(format!("{}: {}", d.code, d.message)),
                ExitCode::from(1),
            )
        }
    };

    let timing_json = json!({
        "build_s": build_s,
        "factorize_s": stats.timing.factorize_s,
        "solve_s": stats.timing.solve_s,
        "output_s": stats.timing.output_s,
        "run_s": stats.timing.total_s,
        "wall_run_s": wall_run_s,
        "action_steps_s": stats.timing.action_steps_s,
        "thread_choice": stats.thread_choice,
        "part_balance": stats.part_balance,
    });

    let solver_json = json!({
        "linear_solver": stats.linear_solver,
        "factorizations": stats.factorizations,
        "solves": stats.solves,
        "resolves": stats.resolves,
        "operating_point_iterations": stats.operating_point_iterations,
        "control_loop_iterations": stats.control_loop_iterations,
        "split_steps": stats.split_steps,
        "steps_solved_by_parts": stats.steps_solved_by_parts,
        "steps_with_actions": stats.steps_with_actions,
        "event_count": stats.events.len(),
        "switching_by_parts": stats.switching_by_parts,
        "artificial_lines": stats.artificial_lines,
    });

    let mut map = serde_json::Map::new();
    map.insert("openkeito_version".into(), json!(env!("CARGO_PKG_VERSION")));
    map.insert("valid".into(), json!(true));
    map.insert("status".into(), json!(status));
    map.insert("error".into(), error_json);
    map.insert("model".into(), json!(args.model.display().to_string()));
    map.insert("model_name".into(), json!(model_name));
    map.insert("mode".into(), json!(args.mode.as_str()));
    map.insert("output_mode".into(), json!(args.output_mode.as_str()));
    map.insert("output_interval_steps".into(), json!(output_interval_steps));
    map.insert("time_step_s".into(), json!(h));
    map.insert("end_time_s".into(), json!(end_time_s));
    map.insert("sim_time_s".into(), json!(sim_time_s));
    map.insert("unknowns".into(), json!(stats.unknowns));
    map.insert("parts".into(), json!(stats.parts));
    map.insert(
        "largest_part_unknowns".into(),
        json!(stats.largest_part_unknowns),
    );
    map.insert("links".into(), json!(stats.links));
    map.insert("columns".into(), json!(names.len()));
    map.insert(
        "threads_requested".into(),
        json!(args.threads.as_ref().map(ThreadsArg::as_str)),
    );
    map.insert("threads_used".into(), json!(stats.threads));
    map.insert("max_chunk_requested".into(), json!(args.max_chunk));
    map.insert("timer_calibration_ns".into(), json!(timer_calibration_ns));
    map.insert("steps".into(), json!(stats.steps));
    map.insert("records".into(), json!(records.len()));
    map.insert("chunks".into(), json!(chunks));
    map.insert("chunked_steps".into(), json!(chunked_steps));
    map.insert("max_chunk_observed".into(), max_chunk_observed);
    map.insert("warmup_steps".into(), json!(warmup_steps));
    map.insert("rtf".into(), json!(rtf));
    map.insert("compute_rtf".into(), json!(compute_rtf));
    map.insert("mean_step_ns".into(), json!(mean_step_ns));
    map.insert("compute_mean_step_ns".into(), json!(compute_mean_step_ns));
    map.insert("chunk_max_ns".into(), chunk_max_ns);
    map.insert("chunk_max_ratio_to_lh".into(), chunk_max_ratio_to_lh);
    map.insert("steady".into(), steady);
    map.insert("all_steps".into(), all_steps);
    map.insert("timing".into(), timing_json);
    map.insert("solver".into(), solver_json);
    map.insert("warnings".into(), diagnostics_json(&warnings));
    let doc = Value::Object(map);

    print_json(&doc, args.json_compact);
    exit_code
}
