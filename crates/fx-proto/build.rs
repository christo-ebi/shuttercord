//! Generates PTP code tables from `spec/ptp.yaml`.
//!
//! The spec file uses one flow mapping per line (`- { code: 0x1001, name: X, source: y }`),
//! so a line parser is enough and keeps the build free of a YAML dependency.

use std::{env, fmt::Write as _, fs, path::PathBuf};

fn main() {
    let spec = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../spec/ptp.yaml");
    println!("cargo:rerun-if-changed={}", spec.display());
    let text = fs::read_to_string(&spec).expect("read spec/ptp.yaml");

    let mut sections: Vec<(String, Vec<(u16, String)>)> = Vec::new();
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
            panic!("unrecognised spec line: {line}");
        };
        let field = |key: &str| {
            body.split(',')
                .map(str::trim)
                .find_map(|kv| kv.strip_prefix(key).and_then(|v| v.strip_prefix(':')))
                .map(|v| v.trim().to_string())
        };
        let code = field("code").expect("code");
        let code = u16::from_str_radix(code.trim_start_matches("0x"), 16).expect("hex code");
        let name = field("name").expect("name");
        sections
            .last_mut()
            .expect("entry before section")
            .1
            .push((code, name));
    }

    let mut out = String::new();
    for (section, entries) in &sections {
        let module = section.as_str();
        writeln!(out, "pub mod {module} {{").unwrap();
        for (code, name) in entries {
            writeln!(out, "    pub const {}: u16 = 0x{code:04X};", to_const(name)).unwrap();
        }
        writeln!(
            out,
            "    /// Name of a code from `spec/ptp.yaml`, if listed."
        )
        .unwrap();
        writeln!(out, "    pub fn name(code: u16) -> Option<&'static str> {{").unwrap();
        writeln!(out, "        match code {{").unwrap();
        for (code, name) in entries {
            writeln!(out, "            0x{code:04X} => Some(\"{name}\"),").unwrap();
        }
        writeln!(out, "            _ => None,\n        }}\n    }}\n}}").unwrap();
    }
    let dest = PathBuf::from(env::var("OUT_DIR").unwrap()).join("codes.rs");
    fs::write(dest, out).unwrap();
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
