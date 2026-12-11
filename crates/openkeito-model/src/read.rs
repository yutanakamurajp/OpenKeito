//! Multi-error JSON loading for models: scans the raw JSON for positions and
//! duplicate keys, parses into `serde_json::Value`, then deserializes each
//! section and item separately so every E001 error in the document is returned
//! together with both its line/column and its JSON path.

use std::collections::{HashMap, HashSet};

use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::components::Component;
use crate::controls::Control;
use crate::diagnostic::{self, closest, unknown_name, Diagnostic, DocumentKind};
use crate::model::{
    version_at_least, FrequencyScan, Initialization, LinearSolver, Method, Model, Output,
    Partitioning, Simulation, Switching, Threads, INTERPOLATED_BY_DEFAULT,
    THRESHOLD_FROM_OPERATING_POINT,
};

#[derive(Debug, Clone, Copy)]
struct Loc {
    key: Option<(usize, usize)>,
    start: (usize, usize),
    end: (usize, usize),
}

#[derive(Debug, Clone)]
struct DuplicateKey {
    json_path: String,
    key: String,
    line: usize,
    column: usize,
}

/// The deepest nesting that the scanner follows with recursion. `read_model`
/// scans only what `serde_json` has read (128 levels at most); this bound
/// keeps the stack finite for any other text.
const MAX_SCAN_DEPTH: usize = 256;

/// The most duplicate keys reported for one document: each report holds the
/// whole path of its key.
const MAX_DUPLICATES: usize = 100;

/// The positions are filed under a hash of the JSON path, not under the path
/// itself: a long key above many values would otherwise be copied once for
/// each of them (hundreds of megabytes for a document of 64 KiB).
const PATH_SEED: u64 = 0xcbf2_9ce4_8422_2325;

/// The hash (FNV-1a) of a path that continues the one of `hash` with `text`.
fn path_hash(hash: u64, text: &str) -> u64 {
    text.bytes().fold(hash, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

struct Scan {
    locs: HashMap<u64, Loc>,
    duplicates: Vec<DuplicateKey>,
}

impl Scan {
    fn loc(&self, path: &str) -> Option<&Loc> {
        self.locs.get(&path_hash(PATH_SEED, path))
    }
}

struct Scanner<'a> {
    src: &'a str,
    bytes: &'a [u8],
    idx: usize,
    line: usize,
    col: usize,
    /// The JSON path of the value being scanned.
    path: String,
    locs: HashMap<u64, Loc>,
    duplicates: Vec<DuplicateKey>,
}

impl<'a> Scanner<'a> {
    fn new(src: &'a str) -> Self {
        Scanner {
            src,
            bytes: src.as_bytes(),
            idx: 0,
            line: 1,
            col: 1,
            path: String::new(),
            locs: HashMap::new(),
            duplicates: Vec::new(),
        }
    }

    #[inline]
    fn pos(&self) -> (usize, usize) {
        (self.line, self.col)
    }

    #[inline]
    fn bump(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.idx)?;
        self.idx += 1;
        if b == b'\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(b)
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.idx) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.bump();
            } else {
                break;
            }
        }
    }

    fn read_string(&mut self) -> Option<String> {
        let start = self.idx;
        if self.bump()? != b'"' {
            return None;
        }
        while let Some(b) = self.bump() {
            if b == b'\\' {
                self.bump();
            } else if b == b'"' {
                return serde_json::from_str::<String>(&self.src[start..self.idx]).ok();
            }
        }
        None
    }

    /// Skips an object or array without recursion, to the position after its
    /// closing bracket (or the end of the text); returns the position of that
    /// bracket.
    fn skip_nested(&mut self) -> (usize, usize) {
        let mut open = 0usize;
        loop {
            let at = self.pos();
            match self.bytes.get(self.idx) {
                None => return at,
                Some(b'"') => {
                    let _ = self.read_string();
                }
                Some(&b) => {
                    self.bump();
                    if matches!(b, b'{' | b'[') {
                        open += 1;
                    } else if matches!(b, b'}' | b']') {
                        open = open.saturating_sub(1);
                        if open == 0 {
                            return at;
                        }
                    }
                }
            }
        }
    }

    /// Scans the members of the object whose '{' was just read; `hash` is
    /// that of its path and `depth` that of its members.
    fn scan_members(&mut self, hash: u64, depth: usize) {
        let mut seen: HashSet<String> = HashSet::new();
        loop {
            self.skip_ws();
            let kp = self.pos();
            let Some(k) = self.read_string() else {
                break;
            };
            let parent = self.path.len();
            if parent > 0 {
                self.path.push('.');
            }
            self.path.push_str(&k);
            let child = path_hash(hash, &self.path[parent..]);
            if !seen.insert(k.clone()) && self.duplicates.len() < MAX_DUPLICATES {
                self.duplicates.push(DuplicateKey {
                    json_path: self.path.clone(),
                    key: k,
                    line: kp.0,
                    column: kp.1,
                });
            }
            self.skip_ws();
            if self.bytes.get(self.idx) == Some(&b':') {
                self.bump();
            }
            self.scan_value(child, depth, Some(kp));
            self.path.truncate(parent);
            self.skip_ws();
            if self.bytes.get(self.idx) == Some(&b',') {
                self.bump();
            } else {
                break;
            }
        }
    }

    /// Scans the items of the array whose '[' was just read, like
    /// `scan_members`.
    fn scan_items(&mut self, hash: u64, depth: usize) {
        for i in 0usize.. {
            let parent = self.path.len();
            self.path.push_str(&format!("[{i}]"));
            let child = path_hash(hash, &self.path[parent..]);
            self.scan_value(child, depth, None);
            self.path.truncate(parent);
            self.skip_ws();
            if self.bytes.get(self.idx) == Some(&b',') {
                self.bump();
            } else {
                break;
            }
        }
    }

    fn scan_value(&mut self, hash: u64, depth: usize, key_pos: Option<(usize, usize)>) {
        self.skip_ws();
        let start = self.pos();
        let end = match self.bytes.get(self.idx).copied() {
            Some(b'{' | b'[') if depth >= MAX_SCAN_DEPTH => self.skip_nested(),
            Some(open @ (b'{' | b'[')) => {
                let close = if open == b'{' { b'}' } else { b']' };
                self.bump();
                self.skip_ws();
                if self.bytes.get(self.idx) != Some(&close) {
                    if open == b'{' {
                        self.scan_members(hash, depth + 1);
                    } else {
                        self.scan_items(hash, depth + 1);
                    }
                }
                self.skip_ws();
                let end = self.pos();
                if self.bytes.get(self.idx) == Some(&close) {
                    self.bump();
                }
                end
            }
            Some(b'"') => {
                let _ = self.read_string();
                self.pos()
            }
            _ => {
                while let Some(&b) = self.bytes.get(self.idx) {
                    if matches!(b, b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
                        break;
                    }
                    self.bump();
                }
                self.pos()
            }
        };
        self.locs.insert(
            hash,
            Loc {
                key: key_pos,
                start,
                end,
            },
        );
    }
}

fn scan_json(text: &str) -> Scan {
    let mut s = Scanner::new(text);
    s.scan_value(PATH_SEED, 0, None);
    Scan {
        locs: s.locs,
        duplicates: s.duplicates,
    }
}

fn key_pos(scan: &Scan, path: &str) -> (usize, usize) {
    scan.loc(path)
        .and_then(|l| l.key.or(Some(l.start)))
        .unwrap_or((1, 1))
}

fn start_pos(scan: &Scan, path: &str) -> (usize, usize) {
    scan.loc(path).map_or((1, 1), |l| l.start)
}

fn end_pos(scan: &Scan, path: &str) -> (usize, usize) {
    scan.loc(path).map_or((1, 1), |l| l.end)
}

fn push_said(
    errors: &mut Vec<Diagnostic>,
    said: &str,
    line: usize,
    column: usize,
    json_path: Option<String>,
) {
    errors.push(diagnostic::from_said(
        "",
        said,
        line,
        column,
        json_path,
        DocumentKind::Model,
    ));
}

/// The path of the field that the unknown field `name` of the object at
/// `parent` was most likely meant to be (the one its hint names:
/// `components[4]` + `resistnce_ohm` → `components[4].resistance_ohm`). A
/// missing field at that path is the same mistake, already reported with the
/// unknown one, and is not reported again.
fn meant_path(parent: &str, name: &str, expected: &[&str]) -> Option<String> {
    let field = closest(name, expected)?;
    Some(if parent.is_empty() {
        field.to_string()
    } else {
        format!("{parent}.{field}")
    })
}

fn unknown_field_said(name: &str, expected: &[&str]) -> String {
    if expected.is_empty() {
        format!("unknown field `{name}`, there are no fields")
    } else {
        let list: Vec<String> = expected.iter().map(|f| format!("`{f}`")).collect();
        format!(
            "unknown field `{name}`, expected one of {}",
            list.join(", ")
        )
    }
}

fn check_field<T: DeserializeOwned>(
    val: &Value,
    path: &str,
    scan: &Scan,
    errors: &mut Vec<Diagnostic>,
) -> Option<T> {
    match serde_json::from_value::<T>(val.clone()) {
        Ok(v) => Some(v),
        Err(e) => {
            let full = e.to_string();
            let said = full
                .rfind(" at line ")
                .map_or(full.as_str(), |k| &full[..k]);
            let (line, col) = start_pos(scan, path);
            push_said(errors, said, line, col, Some(path.to_string()));
            None
        }
    }
}

const MODEL_FIELDS: &[&str] = &[
    "format",
    "version",
    "name",
    "description",
    "simulation",
    "components",
    "controls",
    "outputs",
    "frequency_scan",
];

const SIMULATION_FIELDS: &[&str] = &[
    "time_step_s",
    "end_time_s",
    "method",
    "output_interval_steps",
    "initialization",
    "linear_solver",
    "switching",
    "partitioning",
    "threads",
];

fn read_simulation(val: &Value, scan: &Scan, errors: &mut Vec<Diagnostic>) -> Option<Simulation> {
    if let Ok(sim) = serde_json::from_value::<Simulation>(val.clone()) {
        return Some(sim);
    }
    let Some(map) = val.as_object() else {
        let (line, col) = start_pos(scan, "simulation");
        let err = serde_json::from_value::<Simulation>(val.clone()).unwrap_err();
        let full = err.to_string();
        let said = full
            .rfind(" at line ")
            .map_or(full.as_str(), |k| &full[..k]);
        push_said(errors, said, line, col, Some("simulation".to_string()));
        return None;
    };
    let mut meant = Vec::new();
    for key in map.keys() {
        if !SIMULATION_FIELDS.contains(&key.as_str()) {
            meant.extend(meant_path("simulation", key, SIMULATION_FIELDS));
            let jp = format!("simulation.{key}");
            let (line, col) = key_pos(scan, &jp);
            push_said(
                errors,
                &unknown_field_said(key, SIMULATION_FIELDS),
                line,
                col,
                Some(jp),
            );
        }
    }
    for req in ["time_step_s", "end_time_s"] {
        if !map.contains_key(req) && !meant.contains(&format!("simulation.{req}")) {
            let (line, col) = end_pos(scan, "simulation");
            push_said(
                errors,
                &format!("missing field `{req}`"),
                line,
                col,
                Some(format!("simulation.{req}")),
            );
        }
    }
    if let Some(v) = map.get("time_step_s") {
        check_field::<f64>(v, "simulation.time_step_s", scan, errors);
    }
    if let Some(v) = map.get("end_time_s") {
        check_field::<f64>(v, "simulation.end_time_s", scan, errors);
    }
    if let Some(v) = map.get("method") {
        check_field::<Method>(v, "simulation.method", scan, errors);
    }
    if let Some(v) = map.get("output_interval_steps") {
        check_field::<Option<u64>>(v, "simulation.output_interval_steps", scan, errors);
    }
    if let Some(v) = map.get("initialization") {
        check_field::<Initialization>(v, "simulation.initialization", scan, errors);
    }
    if let Some(v) = map.get("linear_solver") {
        check_field::<LinearSolver>(v, "simulation.linear_solver", scan, errors);
    }
    if let Some(v) = map.get("switching") {
        check_field::<Option<Switching>>(v, "simulation.switching", scan, errors);
    }
    if let Some(v) = map.get("partitioning") {
        check_field::<Option<Partitioning>>(v, "simulation.partitioning", scan, errors);
    }
    if let Some(v) = map.get("threads") {
        check_field::<Option<Threads>>(v, "simulation.threads", scan, errors);
    }
    None
}

fn find_key_path(val: &Value, prefix: &str, target: &str) -> Option<String> {
    match val {
        Value::Object(map) => {
            if map.contains_key(target) {
                return Some(format!("{prefix}.{target}"));
            }
            for (k, v) in map {
                let child = format!("{prefix}.{k}");
                if let Some(found) = find_key_path(v, &child, target) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                let child = format!("{prefix}[{i}]");
                if let Some(found) = find_key_path(v, &child, target) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_variant_path(val: &Value, prefix: &str, target: &str) -> Option<String> {
    match val {
        Value::Object(map) => {
            if map.get("type").and_then(Value::as_str) == Some(target) {
                return Some(format!("{prefix}.type"));
            }
            for (k, v) in map {
                if k == "type" {
                    continue;
                }
                let child = format!("{prefix}.{k}");
                if let Some(found) = find_variant_path(v, &child, target) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                let child = format!("{prefix}[{i}]");
                if let Some(found) = find_variant_path(v, &child, target) {
                    return Some(found);
                }
            }
            None
        }
        Value::String(s) if s == target => Some(prefix.to_string()),
        _ => None,
    }
}

/// The object at the JSON path `path` inside `val`, whose own path is `prefix`.
fn object_at<'a>(
    val: &'a Value,
    prefix: &str,
    path: &str,
) -> Option<&'a serde_json::Map<String, Value>> {
    let mut rest = path.strip_prefix(prefix)?;
    let mut current = val;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('[') {
            let end = r.find(']')?;
            current = current.as_array()?.get(r[..end].parse::<usize>().ok()?)?;
            rest = &r[end + 1..];
        } else {
            let r = rest.strip_prefix('.')?;
            let end = r.find(['.', '[']).unwrap_or(r.len());
            current = current.as_object()?.get(&r[..end])?;
            rest = &r[end..];
        }
    }
    current.as_object()
}

/// Whether the missing field `name` is one that an unknown field was meant
/// to be (`meant`), in an object that indeed lacks it.
fn meant_missing(val: &Value, prefix: &str, name: &str, meant: &[String]) -> bool {
    meant.iter().any(|m| {
        m.strip_suffix(name)
            .and_then(|p| p.strip_suffix('.'))
            .and_then(|parent| object_at(val, prefix, parent))
            .is_some_and(|object| !object.contains_key(name))
    })
}

fn find_missing_obj(val: &Value, prefix: &str, missing: &str) -> Option<String> {
    let Value::Object(map) = val else {
        return None;
    };
    for (k, v) in map {
        let child = format!("{prefix}.{k}");
        if let Some(found) = find_missing_obj(v, &child, missing) {
            return Some(found);
        }
    }
    if !map.contains_key(missing) {
        return Some(prefix.to_string());
    }
    None
}

fn find_value_mismatch(val: &Value, prefix: &str, said: &str) -> Option<String> {
    if let Some(rest) = said.strip_prefix("invalid type: ") {
        let (got, expected) = rest.split_once(", expected ")?;
        if let Some(quoted) = got.strip_prefix("string ") {
            if let Ok(target) = serde_json::from_str::<String>(quoted) {
                return find_matching_leaf(val, prefix, &|v| v.as_str() == Some(&target));
            }
        }
        if got == "boolean true" || got == "boolean false" {
            let b = got == "boolean true";
            return find_matching_leaf(val, prefix, &|v| v.as_bool() == Some(b));
        }
        if expected == "a sequence" {
            return find_matching_leaf(val, prefix, &|v| !v.is_array() && !v.is_object());
        }
    }
    if let Some(rest) = said.strip_prefix("invalid length ") {
        let len_str = rest.split(',').next()?.trim();
        if let Ok(len) = len_str.parse::<usize>() {
            return find_matching_leaf(val, prefix, &|v| {
                v.as_array().is_some_and(|a| a.len() == len)
            });
        }
    }
    if said.contains("a bus name string or an array of three node names") {
        return find_matching_leaf(val, prefix, &|v| {
            !v.is_string()
                && !v
                    .as_array()
                    .is_some_and(|a| a.len() == 3 && a.iter().all(Value::is_string))
                && (v.is_array() || v.is_number() || v.is_boolean() || v.is_null())
        });
    }
    if said.contains("a number or the name of a control signal") {
        return find_matching_leaf(val, prefix, &|v| v.is_boolean() || v.is_null());
    }
    if said.starts_with("invalid value: integer ") || said.starts_with("invalid type: integer ") {
        if let Some(num_str) = said
            .split("integer `")
            .nth(1)
            .and_then(|r| r.split('`').next())
        {
            if let Ok(n) = num_str.parse::<i64>() {
                return find_matching_leaf(val, prefix, &|v| v.as_i64() == Some(n));
            }
        }
    }
    None
}

fn find_matching_leaf(val: &Value, prefix: &str, pred: &dyn Fn(&Value) -> bool) -> Option<String> {
    if pred(val) {
        return Some(prefix.to_string());
    }
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let child = format!("{prefix}.{k}");
                if let Some(found) = find_matching_leaf(v, &child, pred) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for (i, v) in arr.iter().enumerate() {
                let child = format!("{prefix}[{i}]");
                if let Some(found) = find_matching_leaf(v, &child, pred) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn remove_key_recursive(val: &mut Value, target: &str) -> bool {
    match val {
        Value::Object(map) => {
            if map.remove(target).is_some() {
                return true;
            }
            for v in map.values_mut() {
                if remove_key_recursive(v, target) {
                    return true;
                }
            }
            false
        }
        Value::Array(arr) => {
            for v in arr.iter_mut() {
                if remove_key_recursive(v, target) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

/// Records the error `said` of the item at `base_path`. `meant`: the fields
/// that its unknown fields were most likely meant to be (`meant_path`); one of
/// them missing is not recorded again.
fn record_value_error(
    val: &Value,
    base_path: &str,
    said: &str,
    scan: &Scan,
    errors: &mut Vec<Diagnostic>,
    meant: &mut Vec<String>,
) {
    if let Some((name, expected)) = unknown_name(said, "unknown field") {
        let jp = find_key_path(val, base_path, name).unwrap_or_else(|| base_path.to_string());
        if let Some(parent) = jp.strip_suffix(name).and_then(|p| p.strip_suffix('.')) {
            meant.extend(meant_path(parent, name, &expected));
        }
        let (line, col) = key_pos(scan, &jp);
        push_said(errors, said, line, col, Some(jp));
    } else if let Some((name, _)) = unknown_name(said, "unknown variant") {
        let jp = find_variant_path(val, base_path, name).unwrap_or_else(|| base_path.to_string());
        let (line, col) = start_pos(scan, &jp);
        push_said(errors, said, line, col, Some(jp));
    } else if let Some(name) = said
        .strip_prefix("missing field `")
        .and_then(|r| r.strip_suffix('`'))
    {
        // The parser does not say which object lacks the field: a source
        // without `nodes` holds a waveform without them too. A misspelling
        // of the field decides it.
        if meant_missing(val, base_path, name, meant) {
            return;
        }
        let obj_path =
            find_missing_obj(val, base_path, name).unwrap_or_else(|| base_path.to_string());
        let jp = format!("{obj_path}.{name}");
        let (line, col) = end_pos(scan, &obj_path);
        push_said(errors, said, line, col, Some(jp));
    } else if let Some(jp) = find_value_mismatch(val, base_path, said) {
        let (line, col) = start_pos(scan, &jp);
        push_said(errors, said, line, col, Some(jp));
    } else {
        let (line, col) = start_pos(scan, base_path);
        push_said(errors, said, line, col, Some(base_path.to_string()));
    }
}

fn check_item<T: DeserializeOwned>(
    val: &Value,
    base_path: &str,
    scan: &Scan,
    errors: &mut Vec<Diagnostic>,
) -> Option<T> {
    let mut current = val.clone();
    let mut meant = Vec::new();
    for _ in 0..16 {
        match serde_json::from_value::<T>(current.clone()) {
            Ok(v) => return Some(v),
            Err(e) => {
                let full = e.to_string();
                let said = full
                    .rfind(" at line ")
                    .map_or(full.as_str(), |k| &full[..k]);
                record_value_error(&current, base_path, said, scan, errors, &mut meant);
                if let Some((unknown, _)) = unknown_name(said, "unknown field") {
                    if remove_key_recursive(&mut current, unknown) {
                        continue;
                    }
                }
                return None;
            }
        }
    }
    None
}

/// Parses a model JSON string, collecting all E001 errors across the document.
pub(crate) fn read_model(text: &str) -> Result<Model, Vec<Diagnostic>> {
    let text = crate::strip_bom(text);
    let root: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            return Err(vec![diagnostic::from_parse_error(
                text,
                &e,
                DocumentKind::Model,
            )])
        }
    };
    let scan = scan_json(text);
    let mut errors = Vec::new();
    for dup in &scan.duplicates {
        let said = format!("duplicate field `{}`", dup.key);
        push_said(
            &mut errors,
            &said,
            dup.line,
            dup.column,
            Some(dup.json_path.clone()),
        );
    }
    let Some(map) = root.as_object() else {
        // serde also reads a struct from an array of its fields in order, so
        // an array may read as a model; it is not one all the same.
        let full = serde_json::from_value::<Model>(root).map_or_else(
            |e| e.to_string(),
            |_| "invalid type: sequence, expected struct Model".to_string(),
        );
        let said = full
            .rfind(" at line ")
            .map_or(full.as_str(), |k| &full[..k]);
        push_said(&mut errors, said, 1, 1, None);
        return Err(errors);
    };

    let mut meant = Vec::new();
    for key in map.keys() {
        if !MODEL_FIELDS.contains(&key.as_str()) {
            meant.extend(meant_path("", key, MODEL_FIELDS));
            let (line, col) = key_pos(&scan, key);
            push_said(
                &mut errors,
                &unknown_field_said(key, MODEL_FIELDS),
                line,
                col,
                Some(key.clone()),
            );
        }
    }
    for req in ["format", "version", "simulation", "components"] {
        if !map.contains_key(req) && !meant.iter().any(|m| m == req) {
            let (line, col) = end_pos(&scan, "");
            push_said(
                &mut errors,
                &format!("missing field `{req}`"),
                line,
                col,
                Some(req.to_string()),
            );
        }
    }

    let format = map
        .get("format")
        .and_then(|v| check_field::<String>(v, "format", &scan, &mut errors));
    let version = map
        .get("version")
        .and_then(|v| check_field::<String>(v, "version", &scan, &mut errors));
    let name = match map.get("name") {
        Some(v) => check_field::<String>(v, "name", &scan, &mut errors),
        None => Some(String::new()),
    };
    let description = match map.get("description") {
        Some(v) => check_field::<String>(v, "description", &scan, &mut errors),
        None => Some(String::new()),
    };
    let simulation = map
        .get("simulation")
        .and_then(|v| read_simulation(v, &scan, &mut errors));

    let components = match map.get("components") {
        Some(Value::Array(arr)) => {
            let mut list = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                if let Some(c) =
                    check_item::<Component>(item, &format!("components[{i}]"), &scan, &mut errors)
                {
                    list.push(c);
                }
            }
            Some(list)
        }
        Some(other) => {
            check_field::<Vec<Component>>(other, "components", &scan, &mut errors);
            None
        }
        None => None,
    };

    let controls = match map.get("controls") {
        Some(Value::Array(arr)) => {
            let mut list = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                if let Some(c) =
                    check_item::<Control>(item, &format!("controls[{i}]"), &scan, &mut errors)
                {
                    list.push(c);
                }
            }
            Some(list)
        }
        Some(other) => {
            check_field::<Vec<Control>>(other, "controls", &scan, &mut errors);
            None
        }
        None => Some(Vec::new()),
    };

    let outputs = match map.get("outputs") {
        Some(Value::Null) | None => Some(None),
        Some(Value::Array(arr)) => {
            let mut list = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                if let Some(o) =
                    check_item::<Output>(item, &format!("outputs[{i}]"), &scan, &mut errors)
                {
                    list.push(o);
                }
            }
            Some(Some(list))
        }
        Some(other) => {
            check_field::<Vec<Output>>(other, "outputs", &scan, &mut errors);
            None
        }
    };

    let frequency_scan = match map.get("frequency_scan") {
        Some(Value::Null) | None => Some(None),
        Some(v) => check_item::<FrequencyScan>(v, "frequency_scan", &scan, &mut errors).map(Some),
    };

    if !errors.is_empty() {
        return Err(errors);
    }

    let version = version.expect("checked");
    let mut simulation = simulation.expect("checked");
    if simulation.switching.is_none() && version_at_least(&version, INTERPOLATED_BY_DEFAULT) {
        simulation.switching = Some(Switching::Interpolated);
    }
    let mut components = components.expect("checked");
    if !version_at_least(&version, THRESHOLD_FROM_OPERATING_POINT) {
        // Before 0.18 an omitted threshold of the virtual impedance is 1;
        // from 0.18 on it is left out and follows the operating point.
        for c in &mut components {
            if let Component::GridFormingConverter(g) = c {
                g.current_limit_method.fill_threshold();
            }
        }
    }
    Ok(Model {
        format: format.expect("checked"),
        version,
        name: name.expect("checked"),
        description: description.expect("checked"),
        simulation,
        components,
        controls: controls.expect("checked"),
        outputs: outputs.expect("checked"),
        frequency_scan: frequency_scan.expect("checked"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scanner_ends_without_a_stack_overflow_on_any_nesting() {
        for open in ["[", "{\"a\":"] {
            // On a small stack, so that recursion without a bound would fail.
            let text = open.repeat(1_000_000);
            let scan = std::thread::Builder::new()
                .stack_size(1024 * 1024)
                .spawn(move || scan_json(&text))
                .unwrap()
                .join()
                .unwrap();
            assert_eq!(scan.locs.len(), MAX_SCAN_DEPTH + 1);
        }
        // What follows a value that was skipped is still scanned.
        let deep = format!("{}\"]\"{}", "[".repeat(300), "]".repeat(300));
        let scan = scan_json(&format!("{{\"a\": {deep}, \"b\": 1, \"b\": 2}}"));
        assert_eq!(scan.duplicates.len(), 1);
        assert_eq!(scan.duplicates[0].json_path, "b");
        assert_eq!(start_pos(&scan, "a"), (1, 7));
        assert_eq!(end_pos(&scan, "a"), (1, 7 + deep.len() - 1));
    }

    #[test]
    fn a_position_is_found_by_the_path_it_was_filed_under() {
        let scan = scan_json("{\"a\": {\"b\": [1, {\"c\": 2}]}}");
        assert_eq!(start_pos(&scan, "a.b[1].c"), (1, 23));
        assert_eq!(key_pos(&scan, "a.b"), (1, 8));
        assert_eq!(start_pos(&scan, "a.x"), (1, 1));
    }
}
