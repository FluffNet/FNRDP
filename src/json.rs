//! Bounded JSON parsing through system json-c; Rust owns the resulting values.
use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ops::Index;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}
pub use Json as J;

#[repr(C)]
struct Iter {
    opaque: *const c_void,
}
#[link(name = "json-c")]
unsafe extern "C" {
    fn json_tokener_new_ex(depth: c_int) -> *mut c_void;
    fn json_tokener_free(tok: *mut c_void);
    fn json_tokener_set_flags(tok: *mut c_void, flags: c_int);
    fn json_tokener_parse_ex(tok: *mut c_void, value: *const c_char, length: c_int) -> *mut c_void;
    fn json_tokener_get_error(tok: *mut c_void) -> c_int;
    fn json_tokener_get_parse_end(tok: *mut c_void) -> usize;
    fn json_object_put(obj: *mut c_void) -> c_int;
    fn json_object_get_type(obj: *const c_void) -> c_int;
    fn json_object_get_boolean(obj: *const c_void) -> c_int;
    fn json_object_get_double(obj: *const c_void) -> f64;
    fn json_object_get_string(obj: *mut c_void) -> *const c_char;
    fn json_object_get_string_len(obj: *const c_void) -> c_int;
    fn json_object_array_length(obj: *const c_void) -> usize;
    fn json_object_array_get_idx(obj: *const c_void, index: usize) -> *mut c_void;
    fn json_object_iter_begin(obj: *mut c_void) -> Iter;
    fn json_object_iter_end(obj: *const c_void) -> Iter;
    fn json_object_iter_equal(a: *const Iter, b: *const Iter) -> c_int;
    fn json_object_iter_next(iter: *mut Iter);
    fn json_object_iter_peek_name(iter: *const Iter) -> *const c_char;
    fn json_object_iter_peek_value(iter: *const Iter) -> *mut c_void;
}

struct Document(*mut c_void);
impl Drop for Document {
    fn drop(&mut self) {
        unsafe {
            json_object_put(self.0);
        }
    }
}
struct Tokener(*mut c_void);
impl Drop for Tokener {
    fn drop(&mut self) {
        unsafe {
            json_tokener_free(self.0);
        }
    }
}

impl Json {
    pub fn parse(input: &[u8]) -> Result<Self, String> {
        if input.len() > 8 * 1024 * 1024 {
            return Err("Invalid JSON size or encoding.".into());
        }
        Self::parse_file_metadata(input)
    }
    /// File lists grow with the selection; only the json-c ABI bounds their size.
    pub fn parse_file_metadata(input: &[u8]) -> Result<Self, String> {
        if input.len() >= c_int::MAX as usize || input.contains(&0) {
            return Err("Invalid JSON size or encoding.".into());
        }
        let tok = Tokener(unsafe { json_tokener_new_ex(32) });
        if tok.0.is_null() {
            return Err("Could not allocate the JSON parser.".into());
        }
        unsafe {
            json_tokener_set_flags(tok.0, 0x01 | 0x10);
        }
        // A final whitespace byte terminates standalone numeric values too.
        let mut bytes = input.to_vec();
        bytes.push(b' ');
        let obj = Document(unsafe {
            json_tokener_parse_ex(tok.0, bytes.as_ptr().cast(), bytes.len() as c_int)
        });
        let end = unsafe { json_tokener_get_parse_end(tok.0) };
        if unsafe { json_tokener_get_error(tok.0) } != 0
            || end > bytes.len()
            || bytes[end..].iter().any(|b| !b.is_ascii_whitespace())
        {
            return Err("Invalid JSON document.".into());
        }
        unsafe { Self::copy(obj.0, 0) }
    }
    unsafe fn copy(obj: *mut c_void, depth: usize) -> Result<Self, String> {
        if obj.is_null() {
            return Ok(Self::Null);
        }
        if depth > 32 {
            return Err("JSON nesting is too deep.".into());
        }
        Ok(match unsafe { json_object_get_type(obj) } {
            0 => Self::Null,
            1 => Self::Bool(unsafe { json_object_get_boolean(obj) } != 0),
            2 | 3 => {
                let number = unsafe { json_object_get_double(obj) };
                if !number.is_finite() {
                    return Err("Invalid JSON number.".into());
                }
                Self::Number(number)
            }
            4 => {
                let mut values = BTreeMap::new();
                let mut iter = unsafe { json_object_iter_begin(obj) };
                let end = unsafe { json_object_iter_end(obj) };
                while unsafe { json_object_iter_equal(&iter, &end) } == 0 {
                    let key = unsafe { CStr::from_ptr(json_object_iter_peek_name(&iter)) }
                        .to_str()
                        .map_err(|_| "Invalid UTF-8 JSON key.")?
                        .to_owned();
                    values.insert(key, unsafe {
                        Self::copy(json_object_iter_peek_value(&iter), depth + 1)
                    }?);
                    unsafe {
                        json_object_iter_next(&mut iter);
                    }
                }
                Self::Object(values)
            }
            5 => {
                let len = unsafe { json_object_array_length(obj) };
                if len > 100_000 {
                    return Err("JSON array is too large.".into());
                }
                Self::Array(
                    (0..len)
                        .map(|i| unsafe {
                            Self::copy(json_object_array_get_idx(obj, i), depth + 1)
                        })
                        .collect::<Result<_, _>>()?,
                )
            }
            6 => {
                let len = unsafe { json_object_get_string_len(obj) };
                let ptr = unsafe { json_object_get_string(obj) };
                if len < 0 || ptr.is_null() {
                    return Err("Invalid JSON string.".into());
                }
                let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len as usize) };
                Self::String(
                    std::str::from_utf8(bytes)
                        .map_err(|_| "Invalid UTF-8 JSON string.")?
                        .to_owned(),
                )
            }
            _ => return Err("Unsupported JSON value.".into()),
        })
    }
    pub fn obj<const N: usize>(values: [(&str, Json); N]) -> Self {
        Self::Object(values.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }
    pub fn str(&self) -> &str {
        if let Self::String(s) = self { s } else { "" }
    }
    pub fn text(&self) -> String {
        match self {
            Self::String(s) => s.clone(),
            Self::Number(n) => n.to_string(),
            Self::Bool(b) => b.to_string(),
            _ => String::new(),
        }
    }
    pub fn num(&self) -> f64 {
        match self {
            Self::Number(n) => *n,
            Self::String(s) => s.parse().unwrap_or(0.0),
            _ => 0.0,
        }
    }
    pub fn int(&self) -> i64 {
        self.num() as i64
    }
    pub fn bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::String(s) => s == "true" || s == "1",
            Self::Number(n) => *n != 0.0,
            _ => false,
        }
    }
    pub fn arr(&self) -> &[Json] {
        if let Self::Array(a) = self { a } else { &[] }
    }
    pub fn map(&self) -> BTreeMap<String, Json> {
        if let Self::Object(m) = self {
            m.clone()
        } else {
            BTreeMap::new()
        }
    }
    pub fn has(&self, key: &str) -> bool {
        matches!(self,Self::Object(m) if m.contains_key(key))
    }
    pub fn encode(&self) -> String {
        match self {
            Self::Null => "null".into(),
            Self::Bool(b) => b.to_string(),
            Self::Number(n) => {
                if n.is_finite() {
                    n.to_string()
                } else {
                    "null".into()
                }
            }
            Self::String(s) => quote(s),
            Self::Array(a) => format!(
                "[{}]",
                a.iter().map(Self::encode).collect::<Vec<_>>().join(",")
            ),
            Self::Object(o) => format!(
                "{{{}}}",
                o.iter()
                    .map(|(k, v)| format!("{}:{}", quote(k), v.encode()))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        }
    }
}
impl Index<&str> for Json {
    type Output = Json;
    fn index(&self, key: &str) -> &Json {
        static NULL: Json = Json::Null;
        if let Self::Object(m) = self {
            m.get(key).unwrap_or(&NULL)
        } else {
            &NULL
        }
    }
}
impl From<&str> for Json {
    fn from(s: &str) -> Self {
        Self::String(s.into())
    }
}
impl From<String> for Json {
    fn from(s: String) -> Self {
        Self::String(s)
    }
}
impl From<bool> for Json {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}
impl From<f64> for Json {
    fn from(n: f64) -> Self {
        Self::Number(n)
    }
}
impl From<i32> for Json {
    fn from(n: i32) -> Self {
        Self::Number(n as f64)
    }
}
impl From<i64> for Json {
    fn from(n: i64) -> Self {
        Self::Number(n as f64)
    }
}
impl From<usize> for Json {
    fn from(n: usize) -> Self {
        Self::Number(n as f64)
    }
}
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_metadata_does_not_inherit_settings_document_size_cap() {
        let mut document = vec![b' '; 8 * 1024 * 1024];
        document.extend_from_slice(b"[]");
        assert!(J::parse(&document).is_err());
        assert_eq!(J::parse_file_metadata(&document).unwrap(), J::Array(vec![]));
        assert!(J::parse_file_metadata(b"[] garbage").is_err());
    }
    #[test]
    fn system_parser_and_canonical_format() {
        let input = b"{\"z\":null,\"x\":[true,3.5],\"a\":\"a\\u0000\\n\\ud83d\\udc31\"}";
        let j = J::parse(input).unwrap();
        assert_eq!(J::parse(j.encode().as_bytes()).unwrap(), j);
        assert!(j.encode().starts_with("{\"a\":"));
        for bad in [
            b"{} garbage".as_slice(),
            b"{bad}",
            b"NaN",
            b"{\"x\":\"\xff\"}",
            b"{}\0",
        ] {
            assert!(J::parse(bad).is_err());
        }
    }
}
