//! Lenient extraction from D-Bus variants. BlueZ wraps some values in an extra
//! variant layer (e.g. the `v` in `ManufacturerData: a{qv}`), so every helper
//! unwraps nested variants first.

use zbus::Variant as Value;

fn unwrap<'a, 'b>(mut v: &'b Value<'a>) -> &'b Value<'a> {
    while let Value::Variant(inner) = v {
        v = inner;
    }
    v
}

pub fn as_str<'b>(v: &'b Value<'_>) -> Option<&'b str> {
    match unwrap(v) {
        Value::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

pub fn as_path(v: &Value<'_>) -> Option<String> {
    match unwrap(v) {
        Value::ObjectPath(p) => Some(p.as_str().to_string()),
        _ => None,
    }
}

pub fn as_bool(v: &Value<'_>) -> Option<bool> {
    match unwrap(v) {
        Value::Bool(b) => Some(*b),
        _ => None,
    }
}

pub fn as_i16(v: &Value<'_>) -> Option<i16> {
    match unwrap(v) {
        Value::I16(n) => Some(*n),
        _ => None,
    }
}

pub fn as_strings(v: &Value<'_>) -> Vec<String> {
    match unwrap(v) {
        Value::Array(a) => a
            .inner()
            .iter()
            .filter_map(as_str)
            .map(str::to_owned)
            .collect(),
        _ => vec![],
    }
}

pub fn as_bytes(v: &Value<'_>) -> Option<Vec<u8>> {
    match unwrap(v) {
        Value::Array(a) => a
            .inner()
            .iter()
            .map(|b| match unwrap(b) {
                Value::U8(x) => Some(*x),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

/// `a{qv}` with byte-array values, as in `ManufacturerData`.
pub fn as_u16_bytes_map(v: &Value<'_>) -> Vec<(u16, Vec<u8>)> {
    match unwrap(v) {
        Value::Dict(d) => d
            .iter()
            .filter_map(|(k, v)| match unwrap(k) {
                Value::U16(id) => Some((*id, as_bytes(v)?)),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}
