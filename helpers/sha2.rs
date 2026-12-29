//! SHA-2 for Blood, over the `sha2` crate. Yours to edit.
use ::sha2::Digest;

pub fn sha256(data: &[u8]) -> Vec<u8> { ::sha2::Sha256::digest(data).to_vec() }
pub fn sha512(data: &[u8]) -> Vec<u8> { ::sha2::Sha512::digest(data).to_vec() }
/// As lowercase hexadecimal text.
pub fn sha256_hex(data: &[u8]) -> String { hex(&sha256(data)) }
pub fn sha512_hex(data: &[u8]) -> String { hex(&sha512(data)) }

fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }

/// Hashes data that arrives in pieces.
pub struct Sha256(::sha2::Sha256);
impl Sha256 {
    pub fn new() -> Self { Sha256(::sha2::Sha256::new()) }
    pub fn update(&mut self, data: &[u8]) { self.0.update(data) }
    pub fn finish(self) -> Vec<u8> { self.0.finalize().to_vec() }
}
