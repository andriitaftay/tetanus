---
name: tetanus
description: Use Rust crates from Blood code. Read this when a Blood project needs a library Blood does not have, mentions `tetanus.`, or has a rust/ folder with a Cargo.toml.
---

Check `blood guide packages` first: Blood's own packages (`regex`, `csv` and many more) need no Rust.

Otherwise name the crate in `provide`, then ask what it offers before writing calls:

1. `tetanus doctor --json` — are the tools there?
2. `tetanus add CRATE`, then `tetanus list CRATE --json` — exact Blood signatures, and what is missing and why.
3. Write the Blood code: `provide { tetanus.CRATE } { CRATE.function(..) }`. Functions that call it add
   `needs { tetanus.CRATE }`. Linear structs need `defer x.free()`.
4. `blood check`, `blood test`. If the `blood` wrapper is off, run `tetanus build` first.
5. Something missing? Write a small safe `pub fn` in `rust/NAME.rs` and call it as `NAME.function(..)` with
   `tetanus.NAME`. Nothing has to be registered.

`tetanus guide` prints the whole manual: the type table, limits, and what each error means.
