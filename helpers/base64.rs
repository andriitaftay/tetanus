//! Base64 for Blood, over the `base64` crate. Yours to edit.
use ::base64::{engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}, DecodeError, Engine};

pub fn encode(data: &[u8]) -> String { STANDARD.encode(data) }
pub fn decode(text: &str) -> Result<Vec<u8>, DecodeError> { STANDARD.decode(text) }
/// The alphabet that is safe in URLs, without padding.
pub fn encode_url(data: &[u8]) -> String { URL_SAFE_NO_PAD.encode(data) }
pub fn decode_url(text: &str) -> Result<Vec<u8>, DecodeError> { URL_SAFE_NO_PAD.decode(text) }
