//! Random values for Blood, over the `rand` crate. Yours to edit.
use ::rand::{random, random_range, seq::SliceRandom};

/// From `low` up to and including `high`.
pub fn range(low: i64, high: i64) -> Result<i64, String> {
    if low > high { return Err(format!("{low} is more than {high}")) }
    Ok(random_range(low..=high))
}
/// From 0 up to, but not including, 1.
pub fn float() -> f64 { random() }
/// True with probability `p`, which is held between 0 and 1.
pub fn chance(p: f64) -> bool { random::<f64>() < p }
pub fn bytes(count: usize) -> Vec<u8> { (0..count).map(|_| random()).collect() }
/// The numbers 0 to `count - 1`, in random order: use them to shuffle a list.
pub fn order(count: usize) -> Vec<usize> {
    let mut v: Vec<usize> = (0..count).collect();
    v.shuffle(&mut ::rand::rng());
    v
}
