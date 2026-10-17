//! Generates code tables from `spec/ptp.yaml` and `spec/gatt.yaml`.
//!
//! The spec files use one flow mapping per line (`- { code: 0x1001, name: X, source: y }`),
//! so a line parser is enough and keeps the build free of a YAML dependency.

use std::{env, fmt::Write as _, fs, path::PathBuf};

type Entry = Vec<(String, String)>;

fn main() {
    let spec = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../spec");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    fs::write(
        out.join("codes.rs"),
        ptp_tables(&parse(&spec.join("ptp.yaml"))),
    )
    .unwrap();
    fs::write(
        out.join("gatt.rs"),
        gatt_tables(&parse(&spec.join("gatt.yaml"))),
    )
    .unwrap();
}

fn parse(path: &PathBuf) -> Vec<(String, Vec<Entry>)> {
    println!("cargo:rerun-if-changed={}", path.display());
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let mut sections: Vec<(String, Vec<Entry>)> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') && trimmed.ends_with(':') {
            sections.push((trimmed.trim_end_matches(':').to_string(), Vec::new()));
            continue;
        }
        let Some(body) = trimmed
            .strip_prefix("- {")
            .and_then(|s| s.strip_suffix('}'))
        else {
            panic!("unrecognised spec line in {}: {line}", path.display());
        };
        // Split on commas outside quotes.
        let (mut fields, mut cur, mut quoted) = (Vec::new(), String::new(), false);
        for c in body.chars() {
            match c {
                '"' => quoted = !quoted,
                ',' if !quoted => fields.push(std::mem::take(&mut cur)),
                _ => cur.push(c),
            }
        }
        fields.push(cur);
        let entry = fields
            .iter()
            .filter_map(|f| f.split_once(':'))
            .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
            .collect();
        sections
            .last_mut()
            .expect("entry before section")
            .1
            .push(entry);
    }
    sections
}

fn get<'a>(e: &'a Entry, key: &str) -> &'a str {
    e.iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .unwrap_or_else(|| panic!("missing {key}: {e:?}"))
}

fn hex(s: &str) -> u128 {
    u128::from_str_radix(s.trim_start_matches("0x"), 16).unwrap_or_else(|_| panic!("bad hex {s}"))
}

fn ptp_tables(sections: &[(String, Vec<Entry>)]) -> String {
    let mut out = String::new();
    for (module, entries) in sections {
        let items: Vec<(String, String)> = entries
            .iter()
            .map(|e| {
                (
                    format!("0x{:04X}", hex(get(e, "code"))),
                    get(e, "name").to_string(),
                )
            })
            .collect();
        write_module(&mut out, module, "u16", &items);
    }
    out
}

fn gatt_tables(sections: &[(String, Vec<Entry>)]) -> String {
    let mut out = String::new();
    for (module, entries) in sections {
        let (ty, items): (&str, Vec<(String, String)>) = if module == "att_errors" {
            (
                "u8",
                entries
                    .iter()
                    .map(|e| {
                        (
                            format!("0x{:02X}", hex(get(e, "code"))),
                            get(e, "name").into(),
                        )
                    })
                    .collect(),
            )
        } else if module == "company_ids" {
            (
                "u16",
                entries
                    .iter()
                    .map(|e| {
                        (
                            format!("0x{:04X}", hex(get(e, "id"))),
                            get(e, "name").into(),
                        )
                    })
                    .collect(),
            )
        } else {
            let items = entries
                .iter()
                .map(|e| {
                    let raw = get(e, "uuid");
                    let value = if raw.starts_with("0x") {
                        // 16-bit SIG number on the Bluetooth base UUID.
                        (hex(raw) << 96) | 0x0000_0000_0000_1000_8000_0080_5F9B_34FB
                    } else {
                        assert_eq!(raw.len(), 36, "UUID {raw} must be 36 characters");
                        hex(&raw.replace('-', ""))
                    };
                    (format!("0x{value:032X}"), get(e, "name").to_string())
                })
                .collect();
            ("u128", items)
        };
        write_module(&mut out, module, ty, &items);
    }
    out
}

fn write_module(out: &mut String, module: &str, ty: &str, items: &[(String, String)]) {
    writeln!(out, "pub mod {module} {{").unwrap();
    for (value, name) in items {
        writeln!(out, "    pub const {}: {ty} = {value};", to_const(name)).unwrap();
    }
    writeln!(out, "    /// Name from the spec file, if listed.").unwrap();
    writeln!(
        out,
        "    pub fn name(value: {ty}) -> Option<&'static str> {{"
    )
    .unwrap();
    writeln!(out, "        match value {{").unwrap();
    for (value, name) in items {
        writeln!(out, "            {value} => Some(\"{name}\"),").unwrap();
    }
    writeln!(out, "            _ => None,\n        }}\n    }}\n}}").unwrap();
}

fn to_const(name: &str) -> String {
    let mut s = String::new();
    let chars: Vec<char> = name.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
        let prev_lower = i > 0 && (chars[i - 1].is_lowercase() || chars[i - 1].is_ascii_digit());
        if i > 0 && c.is_uppercase() && (prev_lower || next_lower && chars[i - 1].is_uppercase()) {
            s.push('_');
        }
        s.push(c.to_ascii_uppercase());
    }
    s
}
