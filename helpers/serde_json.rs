//! JSON for Blood, over the `serde_json` crate. Yours to edit.
//!
//! To go straight to types of your own, derive `serde::Deserialize` on a struct in a `rust/*.rs`
//! file and return it from a function there.
use ::serde_json::{Error, Value};

/// A JSON value. Paths look like `/users/0/name`; an empty path is the whole value.
#[derive(Clone, PartialEq)]
pub struct Json(Value);

impl Json {
    pub fn parse(text: &str) -> Result<Json, Error> { ::serde_json::from_str(text).map(Json) }
    pub fn object() -> Json { Json(Value::Object(Default::default())) }
    pub fn at(&self, path: &str) -> Option<Json> { self.0.pointer(path).cloned().map(Json) }
    pub fn str_at(&self, path: &str) -> Option<String> { self.0.pointer(path)?.as_str().map(Into::into) }
    pub fn int_at(&self, path: &str) -> Option<i64> { self.0.pointer(path)?.as_i64() }
    pub fn float_at(&self, path: &str) -> Option<f64> { self.0.pointer(path)?.as_f64() }
    pub fn bool_at(&self, path: &str) -> Option<bool> { self.0.pointer(path)?.as_bool() }
    /// Items in the list, or members of the object, at a path.
    pub fn len_at(&self, path: &str) -> Option<usize> {
        match self.0.pointer(path)? { Value::Array(a) => Some(a.len()), Value::Object(o) => Some(o.len()), _ => None }
    }
    pub fn keys_at(&self, path: &str) -> Option<Vec<String>> { Some(self.0.pointer(path)?.as_object()?.keys().cloned().collect()) }
    /// Sets a member of this object to a value written as JSON, such as `"\"text\""` or `"[1, 2]"`.
    pub fn set(&mut self, key: &str, json: &str) -> Result<(), String> {
        let v: Value = ::serde_json::from_str(json).map_err(|e| e.to_string())?;
        self.0.as_object_mut().ok_or("not an object")?.insert(key.into(), v);
        Ok(())
    }
    pub fn set_str(&mut self, key: &str, text: &str) -> Result<(), String> {
        self.0.as_object_mut().ok_or("not an object")?.insert(key.into(), text.into());
        Ok(())
    }
    pub fn text(&self) -> String { self.0.to_string() }
    pub fn pretty(&self) -> String { format!("{:#}", self.0) }
}
