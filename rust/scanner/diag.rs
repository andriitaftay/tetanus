//! Reads what cargo and rustc print.

use super::Failure;
use serde_json::Value;

fn compiler_messages(text: &str) -> impl Iterator<Item = Value> + '_ {
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["reason"] == "compiler-message")
        .map(|mut v| v["message"].take())
}

pub fn failures(messages: &str, source: &str) -> Vec<Failure> {
    // The region that each line of the bridge belongs to.
    let mut region = String::new();
    let regions: Vec<String> = source
        .lines()
        .map(|l| {
            if let Some(name) = l.strip_prefix("//@ ") {
                region = name.trim().to_string();
            }
            region.clone()
        })
        .collect();
    let mut out = Vec::new();
    for m in compiler_messages(messages) {
        if m["level"] != "error" {
            continue;
        }
        let empty = Vec::new();
        let spans = m["spans"].as_array().unwrap_or(&empty);
        let Some(span) = spans.iter().find(|s| s["is_primary"] == true).or(spans.first()) else {
            continue;
        };
        let file = span["file_name"].as_str().unwrap_or("").replace('\\', "/");
        let line = span["line_start"].as_u64().unwrap_or(0) as u32;
        let in_bridge = file.ends_with("bridge/src/lib.rs");
        let region = match in_bridge {
            true => regions.get((line as usize).saturating_sub(1)).cloned().unwrap_or_default(),
            false => String::new(),
        };
        out.push(Failure {
            region,
            message: match in_bridge {
                true => m["message"].as_str().unwrap_or("").to_string(),
                false => m["rendered"].as_str().unwrap_or("").to_string(),
            },
            file,
            line,
        });
    }
    out
}

pub fn native_libs(messages: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in compiler_messages(messages) {
        let text = m["message"].as_str().unwrap_or("");
        let Some(list) = text.strip_prefix("native-static-libs:") else { continue };
        let mut words = list.split_whitespace();
        while let Some(w) = words.next() {
            let flag = match w {
                "-framework" => format!("-framework {}", words.next().unwrap_or("")),
                w => w.to_string(),
            };
            if !out.contains(&flag) {
                out.push(flag);
            }
        }
    }
    out
}
