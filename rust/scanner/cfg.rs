//! Decides whether an item survives its `#[cfg(..)]` attributes.

use syn::{punctuated::Punctuated, Attribute, Expr, Lit, Meta, Token};

pub fn enabled(attrs: &[Attribute], features: &[String]) -> bool {
    attrs.iter().filter(|a| a.path().is_ident("cfg")).all(|a| {
        a.parse_args::<Meta>().map(|m| eval(&m, features)).unwrap_or(true)
    })
}

fn eval(m: &Meta, features: &[String]) -> bool {
    match m {
        Meta::Path(p) => {
            (p.is_ident("unix") && cfg!(unix))
                || (p.is_ident("windows") && cfg!(windows))
                || p.is_ident("panic")
        }
        Meta::List(l) => {
            let Ok(inner) = l.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated) else {
                return true;
            };
            if l.path.is_ident("not") {
                !inner.iter().any(|m| eval(m, features))
            } else if l.path.is_ident("any") {
                inner.iter().any(|m| eval(m, features))
            } else {
                inner.iter().all(|m| eval(m, features))
            }
        }
        Meta::NameValue(nv) => {
            let Expr::Lit(l) = &nv.value else { return false };
            let Lit::Str(s) = &l.lit else { return false };
            let v = s.value();
            let key = nv.path.get_ident().map(|i| i.to_string()).unwrap_or_default();
            match key.as_str() {
                "feature" => features.contains(&v),
                "target_os" => v == std::env::consts::OS,
                "target_arch" => v == std::env::consts::ARCH,
                "target_family" => v == std::env::consts::FAMILY,
                "target_pointer_width" => v == (usize::BITS).to_string(),
                "target_endian" => (v == "little") == cfg!(target_endian = "little"),
                "target_has_atomic" => true,
                "panic" => v == "unwind",
                _ => false,
            }
        }
    }
}
