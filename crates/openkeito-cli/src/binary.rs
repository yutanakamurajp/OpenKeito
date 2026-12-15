//! The binary result file (OKBIN, version 1): `result.okbin` of `run` and
//! `scan.okbin` of `scan` (docs/model.md, "Binary result files").
//!
//! A fixed prefix of 24 bytes, a JSON header that describes the columns, zero
//! bytes up to a multiple of 8, and then the rows: every row is
//! `[axis, column 0, ..., column C-1]` as little-endian IEEE 754 binary64.
//! The number of rows is not stored: it is what the length of the file says,
//! so that the file can be written in one pass (no seek back) and what a
//! failed or killed run leaves is still a file that can be read.

use serde_json::{json, Value};

use crate::output::FORMAT_VERSION;
pub use crate::output::RESULT_BINARY;

/// The first 8 bytes of the file. `\r\n\x1a` makes a transfer that changes
/// line ends (or stops at the end-of-file character) show.
pub const MAGIC: [u8; 8] = *b"OKBIN\r\n\x1a";
/// Version of the layout of the prefix and of the rows.
pub const BINARY_VERSION: u16 = 1;
/// Bytes before the JSON header.
pub const PREFIX_LEN: usize = 24;
/// Largest header that a reader accepts.
pub const MAX_HEADER_LEN: usize = 16 * 1024 * 1024;

/// How the rows of a run or a scan are written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ResultFormat {
    /// `result.csv` / `scan.csv`: text.
    #[default]
    Csv,
    /// `result.okbin` / `scan.okbin`: 8 bytes per value.
    Binary,
}

impl ResultFormat {
    /// `"csv"` or `"binary"`: the value of `--result-format` and of
    /// `result.result_format` in summary.json.
    pub fn as_str(self) -> &'static str {
        match self {
            ResultFormat::Csv => "csv",
            ResultFormat::Binary => "binary",
        }
    }

    /// The file of the rows of a run (`scan`: false) or of a scan.
    pub fn file_name(self, scan: bool) -> &'static str {
        match (self, scan) {
            (ResultFormat::Csv, false) => "result.csv",
            (ResultFormat::Csv, true) => "scan.csv",
            (ResultFormat::Binary, false) => "result.okbin",
            (ResultFormat::Binary, true) => "scan.okbin",
        }
    }
}

impl std::str::FromStr for ResultFormat {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        match text {
            "csv" => Ok(ResultFormat::Csv),
            "binary" => Ok(ResultFormat::Binary),
            other => Err(format!("\"{other}\" is not \"csv\" or \"binary\"")),
        }
    }
}

/// The bytes of a file before its first row: the prefix, the JSON header
/// and the padding. `scan` selects the axis; `columns` are the columns after
/// the axis, as summary.json lists them (`name`, `kind`, `unit`, `target`).
pub fn header_bytes(scan: bool, columns: &Value) -> Vec<u8> {
    let (axis, unit, kind) = if scan {
        ("frequency_hz", "Hz", "scan")
    } else {
        ("time_s", "s", "run")
    };
    let header = json!({
        "format": RESULT_BINARY,
        "format_version": FORMAT_VERSION,
        "tool": "openkeito",
        "version": env!("CARGO_PKG_VERSION"),
        "kind": kind,
        "dtype": "f64",
        "endianness": "little",
        "layout": "row_major",
        "axis": {"name": axis, "unit": unit},
        "columns": columns,
    });
    let json = serde_json::to_vec(&header).expect("a header serializes");
    let column_count = 1 + columns.as_array().map_or(0, Vec::len);
    let data_offset = (PREFIX_LEN + json.len()).next_multiple_of(8);
    let mut bytes = Vec::with_capacity(data_offset);
    bytes.extend_from_slice(&MAGIC);
    bytes.extend_from_slice(&BINARY_VERSION.to_le_bytes());
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes.extend_from_slice(
        &u32::try_from(json.len())
            .expect("header size")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(
        &u32::try_from(column_count)
            .expect("column count")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(
        &u32::try_from(data_offset)
            .expect("data offset")
            .to_le_bytes(),
    );
    bytes.extend_from_slice(&json);
    bytes.resize(data_offset, 0);
    bytes
}

/// A binary result file taken apart.
#[derive(Debug, Clone)]
pub struct Parsed {
    pub header: Value,
    /// Values per row: the axis and the columns.
    pub column_count: usize,
    pub data_offset: usize,
    /// Rows that are whole.
    pub complete_rows: usize,
    /// Bytes after the last whole row (0 in a file that was written to its end).
    pub trailing_bytes: usize,
}

impl Parsed {
    /// The value in `column` (0 is the axis) of `row`.
    pub fn value(&self, bytes: &[u8], row: usize, column: usize) -> f64 {
        let at = self.data_offset + (row * self.column_count + column) * 8;
        f64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
    }
}

/// Reads the prefix and the header of `bytes` and says how many rows the
/// rest holds. An error names what is wrong with the file.
pub fn parse(bytes: &[u8]) -> Result<Parsed, String> {
    if bytes.len() < PREFIX_LEN {
        return Err(format!(
            "{} bytes are less than the prefix of {PREFIX_LEN}",
            bytes.len()
        ));
    }
    if bytes[..8] != MAGIC {
        return Err("this is not a binary result file (wrong magic)".to_string());
    }
    let u16_at = |at: usize| u16::from_le_bytes(bytes[at..at + 2].try_into().expect("2 bytes"));
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
    if u16_at(8) != BINARY_VERSION {
        return Err(format!("binary version {} is not supported", u16_at(8)));
    }
    if u16_at(10) != 0 {
        return Err(format!("unknown flags {:#x}", u16_at(10)));
    }
    let header_len = u32_at(12) as usize;
    let column_count = u32_at(16) as usize;
    let data_offset = u32_at(20) as usize;
    if header_len > MAX_HEADER_LEN {
        return Err(format!("the header of {header_len} bytes is too large"));
    }
    if column_count == 0 {
        return Err("the file has no axis column".to_string());
    }
    if data_offset != (PREFIX_LEN + header_len).next_multiple_of(8) {
        return Err(format!("the data offset {data_offset} is not valid"));
    }
    if bytes.len() < data_offset {
        return Err("the file ends inside the header".to_string());
    }
    if bytes[PREFIX_LEN + header_len..data_offset]
        .iter()
        .any(|&b| b != 0)
    {
        return Err("the padding after the header is not zero bytes".to_string());
    }
    let header: Value = serde_json::from_slice(&bytes[PREFIX_LEN..PREFIX_LEN + header_len])
        .map_err(|e| format!("the header is not JSON: {e}"))?;
    if header["format"] != RESULT_BINARY {
        return Err(format!("the header is of the format {}", header["format"]));
    }
    if header["format_version"] != FORMAT_VERSION {
        return Err(format!(
            "the header has the format_version {}",
            header["format_version"]
        ));
    }
    for (key, expected) in [
        ("dtype", "f64"),
        ("endianness", "little"),
        ("layout", "row_major"),
    ] {
        if header[key] != expected {
            return Err(format!("{key} is {}, not \"{expected}\"", header[key]));
        }
    }
    if !matches!(header["kind"].as_str(), Some("run" | "scan")) {
        return Err("the header does not name its kind".to_string());
    }
    if !header["axis"]["name"].is_string() {
        return Err("the header does not name its axis".to_string());
    }
    let columns = header["columns"].as_array().map_or(usize::MAX, Vec::len);
    if columns.checked_add(1) != Some(column_count) {
        return Err("the columns of the header do not match the column count".to_string());
    }
    let payload = bytes.len() - data_offset;
    let row_bytes = column_count * 8;
    Ok(Parsed {
        header,
        column_count,
        data_offset,
        complete_rows: payload / row_bytes,
        trailing_bytes: payload % row_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns() -> Value {
        json!([
            {"name": "V(a)", "kind": "node_voltage", "unit": "V", "target": "a"},
            {"name": "I(r)", "kind": "branch_current", "unit": "A", "target": "r"},
        ])
    }

    #[test]
    fn the_header_is_aligned_and_reads_back() {
        for scan in [false, true] {
            let mut bytes = header_bytes(scan, &columns());
            assert_eq!(bytes.len() % 8, 0);
            for row in 0..3u32 {
                for v in [f64::from(row), 1.5, f64::NAN] {
                    bytes.extend_from_slice(&v.to_le_bytes());
                }
            }
            let parsed = parse(&bytes).unwrap();
            assert_eq!(parsed.column_count, 3);
            assert_eq!((parsed.complete_rows, parsed.trailing_bytes), (3, 0));
            assert_eq!(parsed.header["kind"], if scan { "scan" } else { "run" });
            assert_eq!(parsed.header["columns"], columns());
            assert_eq!(parsed.value(&bytes, 2, 0), 2.0);
            assert_eq!(parsed.value(&bytes, 1, 2).to_bits(), 0x7ff8_0000_0000_0000);
            // Cut inside the fourth value.
            bytes.truncate(bytes.len() - 5);
            let cut = parse(&bytes).unwrap();
            assert_eq!((cut.complete_rows, cut.trailing_bytes), (2, 19));
        }
    }

    #[test]
    fn a_file_that_is_not_one_is_refused() {
        let good = header_bytes(false, &columns());
        assert!(parse(&good[..10]).is_err());
        let mut bad = good.clone();
        bad[0] = b'X';
        assert!(parse(&bad).unwrap_err().contains("magic"));
        let mut bad = good.clone();
        bad[8] = 2;
        assert!(parse(&bad).unwrap_err().contains("version"));
        let mut bad = good.clone();
        bad[10] = 1;
        assert!(parse(&bad).unwrap_err().contains("flags"));
        let mut bad = good.clone();
        bad[16] = 9;
        assert!(parse(&bad).unwrap_err().contains("column"));
        assert!(parse(&good[..good.len() - 1])
            .unwrap_err()
            .contains("header"));
        // A padding that is not zero bytes (the header is 8-aligned by 0 to 7 of them).
        let mut padded = good.clone();
        let json_end = PREFIX_LEN + u32::from_le_bytes(good[12..16].try_into().unwrap()) as usize;
        assert!(json_end < good.len(), "this header has padding to test");
        padded[json_end] = 1;
        assert!(parse(&padded).unwrap_err().contains("padding"));
    }

    #[test]
    fn a_header_of_another_layout_is_refused() {
        let good = header_bytes(false, &columns());
        let len = u32::from_le_bytes(good[12..16].try_into().unwrap()) as usize;
        let header: Value = serde_json::from_slice(&good[PREFIX_LEN..PREFIX_LEN + len]).unwrap();
        for (key, value) in [
            ("format_version", json!("2")),
            ("dtype", json!("f32")),
            ("endianness", json!("big")),
            ("layout", json!("column_major")),
            ("kind", json!("table")),
            ("axis", json!({"unit": "s"})),
        ] {
            let mut changed = header.clone();
            changed[key] = value;
            let text = serde_json::to_vec(&changed).unwrap();
            let offset = (PREFIX_LEN + text.len()).next_multiple_of(8);
            let mut bytes = good[..12].to_vec();
            bytes.extend_from_slice(&(text.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&good[16..20]);
            bytes.extend_from_slice(&(offset as u32).to_le_bytes());
            bytes.extend_from_slice(&text);
            bytes.resize(offset, 0);
            assert!(parse(&bytes).is_err(), "{key}");
        }
    }

    #[test]
    fn the_format_is_read_from_text() {
        assert_eq!("csv".parse(), Ok(ResultFormat::Csv));
        assert_eq!("binary".parse(), Ok(ResultFormat::Binary));
        assert!("okbin".parse::<ResultFormat>().is_err());
        assert_eq!(ResultFormat::Binary.file_name(true), "scan.okbin");
    }
}
