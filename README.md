<p align="center"><a href="art/tetanus.mp4"><img src="art/tetanus.png" alt="A smiling drop of blood with rust spots and a rusty nail in its head. Rust in blood = tetanus. Use Rust crates from Blood." width="860"></a></p>

**tetanus** lets [Blood](https://blood-lang.org) programs use Rust crates. Name a crate, run your program.

```blood
namespace shop

pub fn main() needs { std.sys.Stdio } fails { std.sys.IoError, tetanus.Error } {
    provide { tetanus.ammonia, tetanus.regex } {        // the crates you want
        let safe = ammonia.clean("Hi <b>Sam</b> <script>steal()</script>")

        let digits = regex.Regex.new("^[0-9]+$$")?
        defer digits.free()

        std.sys.Stdio.write_out("$safe ${digits.is_match("12345")}\n")?
    }
}
```

```console
$ blood run
tetanus: installing the Rust crate `ammonia`
tetanus: installing the Rust crate `regex`
tetanus: building Rust (the first time takes a while)
tetanus: ready: ammonia, regex (199 functions)
Hi <b>Sam</b>  true
```

The next `blood run` goes straight to your program. There are no bindings to write, and Rust's `regex::Regex::new` is
`regex.Regex.new` in Blood.

## Install

You need [Blood](https://blood-lang.org) 0.0.25, [Rust](https://rustup.rs) and Clang 16 or newer.

```sh
git clone https://github.com/cB-Sigma/tetanus && cd tetanus && ./install.sh
```

It installs to `~/.tetanus/bin` and prints a line for your shell's startup file. That folder holds `tetanus` and a small
`blood` wrapper, which prepares Rust crates and then runs the real `blood`. Your Blood install is not changed. Prefer no
wrapper? `tetanus off`, and run `tetanus build` yourself when you use a new crate.

People who run your finished program need none of this: the Rust code is inside it.

## Your own Rust

Put a file next to `rust/Cargo.toml`. It is there on the next run, with nothing to register.

```rust
// rust/billing.rs
pub struct Line { pub name: String, pub cents: u64 }

pub fn total(lines: &[Line]) -> u64 { lines.iter().map(|l| l.cents).sum() }
```

```blood
provide { tetanus.billing } {
    let cents = billing.total([billing.Line { name: "tea", cents: 350 }])
}
```

This is also the way to use anything tetanus cannot offer directly, such as macros or generic functions.

## What works

| Rust | In Blood |
|---|---|
| numbers, text, bytes, lists, maps, `Option`, tuples | the same things |
| plain structs and enums | structs and enums |
| any other type (`Regex`, a database) | a value with methods; `defer x.free()` |
| `Result` | `fails`, with the error's message, or your own error enum |
| `async fn` | a normal call that waits |
| iterators | a list, or `.next()` |
| borrowed results (`regex::Match`) | a copy: `m.as_str`, `m.start` |

`tetanus list regex` prints everything a crate offers in exact Blood syntax, and what it leaves out and why.

**Crates tried so far** (Linux x86-64): ammonia, base64, blake3, calamine, chrono, csv, flate2, glob, heck, hex, image,
indexmap, jiff, lru, md5, minijinja, pulldown-cmark, qrcode, rand, regex, reqwest, roxmltree, rusqlite, rust-stemmers,
semver, serde_json, sha2, similar, strsim, textwrap, time, unicode-segmentation, url, uuid, walkdir, whatlang, zxcvbn.
All of them build and link; those in [`tests/`](tests) and reqwest have also been run and checked. Few offer *all* of
their functions.

**What does not work:** callbacks into Blood, `dyn Trait` values, WebAssembly, and two packages in one program that each
bring their own tetanus. Linux is tested on x86-64 and ARM. macOS and Windows should
work but have not been checked yet. Blood is pre-alpha and so is this.

## Good to know

- **Only names inside `provide { }` and `needs { }` are installed**, from crates.io. A name one letter off a well-known
  crate is not installed; you are told what it was probably meant to be. As with `cargo add`, building a crate runs its build script, so name crates you
  trust.
- Versions are ordinary Cargo: edit `rust/Cargo.toml`, or `tetanus add regex@1.11 -F unicode`. Commit `rust/`; the
  generated parts are ignored for you.
- Blood has a `regex` package too. To use both: `tetanus add regex --rename rust_regex`.
- Values are copied between the two languages. Calls with only numbers skip that.
- A panic in Rust ends the program with its message.

## For coding agents

`tetanus guide` is the whole manual on one page, `tetanus list CRATE --json` gives exact signatures, and
[`skills/tetanus`](skills/tetanus/SKILL.md) is a ready-made skill. To work on tetanus itself, read [AGENTS.md](AGENTS.md).

## How it works

tetanus reads the crate's source, works out which functions make sense in Blood, and writes both sides of the bridge.
rustc checks every call: what it refuses is left out and listed. The tool is written in Blood and reads Rust with the
`syn` crate, which it calls through tetanus.

MIT licensed. Not affiliated with the Blood or Rust projects. Please keep your actual tetanus shots up to date.
