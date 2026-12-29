//! Turns public Rust items into the types and functions Blood will see.

use super::krate::{hidden, is_pub, unraw, Krate, Target, World};
use super::{Api, Field, Func, Param, Skip, Ty, Variant};
use quote::ToTokens;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use syn::{
    Attribute, FnArg, GenericArgument, GenericParam, Generics, ImplItem, Item, Pat, PathArguments,
    ReturnType, Signature, Type, TypeParamBound, WherePredicate,
};

type Res<T> = Result<T, String>;
type Bounds = HashMap<String, Vec<TypeParamBound>>;

const MARKERS: &[&str] = &[
    "Send", "Sync", "Sized", "Unpin", "Clone", "Copy", "Debug", "Eq", "PartialEq", "Ord",
    "PartialOrd", "Hash", "Default", "UnwindSafe", "RefUnwindSafe", "FusedIterator",
];

const KEYWORDS: &[&str] = &[
    "if", "else", "match", "loop", "while", "for", "in", "continue", "return", "break", "try",
    "catch", "defer", "errdefer", "provide", "let", "const", "requires", "ensures", "needs",
    "fails", "where", "from", "is", "assert", "fail", "quote", "region", "recur", "fn", "pub",
    "priv", "struct", "enum", "trait", "impl", "type", "service", "layer", "bundle", "linear",
    "extern", "shareable", "test", "move", "mut", "view", "true", "false", "self", "namespace",
    "and", "or", "not", "as", "fork", "use", "with", "do", "union", "default", "this",
];

/// A public item: at the root of the scanned crate, in one of its modules, or in a crate that it
/// re-exports with `pub use name;`.
struct Export {
    /// Dotted path that identifies it, such as `regex.bytes.Regex`.
    key: String,
    /// The modules it is in (`regex.bytes`), or "".
    ns: String,
    name: String,
    /// How the bridge names it: `glue::regex::bytes::Regex`.
    glue: String,
    krate: Rc<Krate>,
    item: Item,
    /// The module that defines it, which tells apart two types of the same name.
    home: Vec<String>,
    /// Type parameters filled in by `pub type Name = Generic<A, B>`, and where that was written.
    args: Vec<Type>,
    args_cx: Option<Rc<Cx>>,
}

/// Where a type was written, which decides what its names mean.
#[derive(Clone)]
struct Cx {
    krate: Rc<Krate>,
    module: Vec<String>,
    /// Type parameters with a known type, and the context that type was written in.
    subst: HashMap<String, (Type, Rc<Cx>)>,
    bounds: Bounds,
    /// The key of the exported type `Self` stands for.
    owner: String,
}

struct Scan<'w> {
    world: &'w World,
    root: Rc<Krate>,
    /// Generic types met with concrete arguments, to be exported in the next pass.
    wanted: RefCell<Vec<Export>>,
    exports: Vec<Export>,
    types: RefCell<Vec<Ty>>,
    named: RefCell<HashMap<String, u32>>,
    funcs: Vec<Func>,
    skipped: Vec<Skip>,
}

struct Ret {
    ty: u32,
    wrap: String,
    fails: String,
    err: u32,
    is_async: bool,
}

pub fn scan(metadata: &str) -> Res<Api> {
    let world = World::new(metadata)?;
    let root = world.root()?;
    let mut s = Scan::new(&world, root.clone());
    s.collect();
    let left = std::mem::take(&mut s.skipped);
    // A pass may meet `DateTime<Utc>`; the next one then has it as a type of its own.
    for pass in 0..4 {
        s.run();
        let wanted = s.wanted.take();
        if wanted.is_empty() || pass == 3 {
            break;
        }
        let mut next = Scan::new(&world, root.clone());
        next.exports = std::mem::take(&mut s.exports);
        next.exports.extend(wanted);
        s = next;
    }
    s.skipped.extend(left);
    Ok(s.finish())
}

fn docs(attrs: &[Attribute]) -> String {
    let lines: Vec<String> = attrs
        .iter()
        .filter_map(|a| match &a.meta {
            syn::Meta::NameValue(nv) if nv.path.is_ident("doc") => match &nv.value {
                syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => {
                    let v = s.value();
                    Some(v.strip_prefix(' ').unwrap_or(&v).to_string())
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    // The first paragraph is what a signature listing needs.
    lines.join("\n").trim().split("\n\n").next().unwrap_or("").to_string()
}

fn blood_name(n: &str) -> String {
    match KEYWORDS.contains(&n) {
        true => format!("r#{n}"),
        false => n.to_string(),
    }
}

fn join(ns: &[String], name: &str) -> String {
    ns.iter().map(String::as_str).chain([name]).collect::<Vec<_>>().join(".")
}

fn same(a: &[Type], b: &[Type]) -> bool {
    a.iter().map(show).eq(b.iter().map(show))
}

fn raw(s: &str) -> String {
    match syn::parse_str::<syn::Ident>(s) {
        Ok(_) => s.to_string(),
        Err(_) => format!("r#{s}"),
    }
}

fn ident(i: &Item) -> String {
    match i {
        Item::Fn(x) => unraw(&x.sig.ident),
        Item::Struct(x) => unraw(&x.ident),
        Item::Enum(x) => unraw(&x.ident),
        Item::Const(x) => unraw(&x.ident),
        Item::Type(x) => unraw(&x.ident),
        Item::Trait(x) => unraw(&x.ident),
        _ => String::new(),
    }
}

impl Export {
    fn is(&self, k: &Krate, home: &[String], item: &Item) -> bool {
        self.krate.id == k.id && self.home == home && ident(&self.item) == ident(item)
    }
}

fn camel(s: &str) -> String {
    s.split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect()
}

fn show(t: &impl ToTokens) -> String {
    let mut s = t.to_token_stream().to_string();
    for (a, b) in [(" :: ", "::"), (" <", "<"), ("< ", "<"), (" >", ">"), ("& ", "&"), (" ,", ","), ("' ", "'")] {
        s = s.replace(a, b);
    }
    s
}

fn derives(attrs: &[Attribute], name: &str) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("derive")
            && matches!(&a.meta, syn::Meta::List(l)
                if l.tokens.to_string().split(|c: char| !c.is_alphanumeric()).any(|w| w == name))
    })
}

fn last(p: &syn::Path) -> (String, Vec<Type>) {
    let Some(seg) = p.segments.last() else { return (String::new(), vec![]) };
    (unraw(&seg.ident), generic_args(&seg.arguments))
}

fn generic_args(a: &PathArguments) -> Vec<Type> {
    match a {
        PathArguments::AngleBracketed(a) => a
            .args
            .iter()
            .filter_map(|a| match a {
                GenericArgument::Type(t) => Some(t.clone()),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

/// `Item = T` (or `Output = T`) in a trait bound.
fn assoc(p: &syn::Path, key: &str) -> Option<Type> {
    match &p.segments.last()?.arguments {
        PathArguments::AngleBracketed(a) => a.args.iter().find_map(|a| match a {
            GenericArgument::AssocType(t) if t.ident == key => Some(t.ty.clone()),
            _ => None,
        }),
        _ => None,
    }
}

fn traits<'a>(b: impl IntoIterator<Item = &'a TypeParamBound>) -> Vec<&'a syn::Path> {
    b.into_iter()
        .filter_map(|b| match b {
            TypeParamBound::Trait(t) => Some(&t.path),
            _ => None,
        })
        .collect()
}

fn add_bounds(out: &mut Bounds, g: &Generics) {
    for p in &g.params {
        if let GenericParam::Type(t) = p {
            out.entry(unraw(&t.ident)).or_default().extend(t.bounds.iter().cloned());
        }
    }
    for w in g.where_clause.iter().flat_map(|w| &w.predicates) {
        if let WherePredicate::Type(t) = w {
            if let Type::Path(p) = &t.bounded_ty {
                if let Some(b) = p.path.get_ident().and_then(|i| out.get_mut(&unraw(i))) {
                    b.extend(t.bounds.iter().cloned());
                }
            }
        }
    }
}

fn is_unit(t: &Type) -> bool {
    matches!(t, Type::Tuple(t) if t.elems.is_empty())
}

fn takes_ref(sig: &Signature) -> bool {
    sig.inputs.iter().any(|a| match a {
        FnArg::Receiver(r) => r.reference.is_some(),
        FnArg::Typed(t) => {
            let s = show(&t.ty);
            s.contains('&') || s.contains('\'')
        }
    })
}

impl<'w> Scan<'w> {
    fn new(world: &'w World, root: Rc<Krate>) -> Self {
        let unit = Ty {
            kind: "unit".into(),
            blood: "()".into(),
            rust: "()".into(),
            args: vec![],
            fields: vec![],
            variants: vec![],
            docs: String::new(),
            ns: String::new(),
            name: String::new(),
        };
        Scan {
            world,
            root,
            wanted: RefCell::default(),
            exports: vec![],
            types: RefCell::new(vec![unit]),
            named: RefCell::default(),
            funcs: vec![],
            skipped: vec![],
        }
    }

    fn skip(&mut self, item: &str, reason: impl Into<String>) {
        self.skipped.push(Skip { item: item.into(), reason: reason.into() });
    }

    fn cx(&self, krate: &Rc<Krate>, module: &[String]) -> Cx {
        Cx {
            krate: krate.clone(),
            module: module.to_vec(),
            subst: HashMap::new(),
            bounds: HashMap::new(),
            owner: String::new(),
        }
    }

    /// Walks the public modules, nearest first, so an item keeps its shortest path. The root itself
    /// is generated, and holds only crates and the user's own files.
    fn collect(&mut self) {
        let mut queue = std::collections::VecDeque::from([(self.root.clone(), Vec::<String>::new(), Vec::<String>::new())]);
        let mut seen = vec![(self.root.id.clone(), Vec::<String>::new())];
        let crates: Vec<String> = self
            .world
            .public_names(&self.root, &[], 0)
            .iter()
            .filter_map(|n| match self.world.find(&self.root, &[], n, 0) {
                Some(Target::Mod(k, m)) if m.is_empty() => Some(k.id.clone()),
                _ => None,
            })
            .collect();
        while let Some((k, module, ns)) = queue.pop_front() {
            for name in self.world.public_names(&k, &module, 0) {
                match self.world.find(&k, &module, &name, 0) {
                    Some(Target::Mod(k2, m2)) => {
                        // Crates are followed only when the user's own code re-exports them.
                        let foreign = k2.id != k.id && k.id != self.root.id;
                        let at = (k2.id.clone(), m2.clone());
                        if foreign || ns.len() >= 6 || name == "prelude" || seen.contains(&at) {
                            continue;
                        }
                        seen.push(at);
                        let mut ns = ns.clone();
                        ns.push(name);
                        queue.push_back((k2, m2, ns));
                    }
                    // `ammonia::Url` is `url.Url` for a program that also uses the `url` crate.
                    Some(Target::Item(k2, ..)) if k2.id != k.id && crates.contains(&k2.id) => {}
                    Some(Target::Item(k2, item, home)) if !ns.is_empty() => self.export(&ns, &name, k2, item, home),
                    Some(Target::Item(..)) => {}
                    None => {
                        let key = join(&ns, &name);
                        self.skip(&key, "its definition was not found in the source (it may come from a macro or the standard library)");
                    }
                }
            }
        }
    }

    fn export(&mut self, ns: &[String], name: &str, krate: Rc<Krate>, item: Item, home: Vec<String>) {
        let mut args = vec![];
        let mut args_cx = None;
        let (krate, item, home) = match &item {
            Item::Type(t) => match &*t.ty {
                Type::Path(p) => {
                    args = last(&p.path).1;
                    let segs: Vec<String> = p.path.segments.iter().map(|s| unraw(&s.ident)).collect();
                    let module = home.clone();
                    if !args.is_empty() {
                        args_cx = Some(Rc::new(self.cx(&krate, &module)));
                    }
                    match self.world.path(&krate, &module, &segs, 0) {
                        Some(Target::Item(k, i @ (Item::Struct(_) | Item::Enum(_)), h)) if t.generics.params.is_empty() => (k, i, h),
                        // An alias of a built-in type: uses of it are expanded where they appear.
                        _ => return,
                    }
                }
                _ => return,
            },
            _ => (krate, item, home),
        };
        // The same item under a second path would be a second, incompatible Blood type.
        if self.exports.iter().any(|e| e.is(&krate, &home, &item) && same(&e.args, &args)) {
            return;
        }
        let glue = ns.iter().map(|s| raw(s)).chain([raw(name)]).collect::<Vec<_>>().join("::");
        self.exports.push(Export {
            key: join(ns, name),
            ns: ns.iter().map(|s| blood_name(s)).collect::<Vec<_>>().join("."),
            name: name.to_string(),
            glue: format!("glue::{glue}"),
            krate,
            item,
            home,
            args,
            args_cx,
        });
    }

    // ---- types ----

    fn add(&self, kind: &str, blood: &str, rust: &str, args: Vec<u32>) -> u32 {
        let mut types = self.types.borrow_mut();
        if let Some(i) = types.iter().position(|t| t.kind == kind && t.rust == rust && t.blood == blood) {
            return i as u32;
        }
        types.push(Ty {
            kind: kind.into(),
            blood: blood.into(),
            rust: rust.into(),
            args,
            fields: vec![],
            variants: vec![],
            docs: String::new(),
            ns: String::new(),
            name: String::new(),
        });
        types.len() as u32 - 1
    }

    fn get(&self, i: u32) -> Ty {
        self.types.borrow()[i as usize].clone()
    }

    fn str(&self, rust: &str) -> u32 {
        self.add("str", "str", rust, vec![])
    }

    fn list(&self, el: u32, rust: String) -> u32 {
        let t = self.get(el);
        match t.kind == "int" && t.rust == "u8" {
            true => self.add("bytes", "std.Vec<u8>", &rust, vec![]),
            false => self.add("list", &format!("std.Vec<{}>", t.blood), &rust, vec![el]),
        }
    }

    fn option(&self, el: u32) -> u32 {
        let t = self.get(el);
        self.add("option", &format!("std.Option<{}>", t.blood), &format!("Option<{}>", t.rust), vec![el])
    }

    /// An owned value. `ret` also allows handles, and looks through references, which are copied.
    fn conv(&self, cx: &Cx, t: &Type, ret: bool) -> Res<u32> {
        match t {
            Type::Paren(p) => self.conv(cx, &p.elem, ret),
            Type::Group(p) => self.conv(cx, &p.elem, ret),
            Type::Tuple(t) if t.elems.is_empty() => Ok(0),
            Type::Tuple(t) if t.elems.len() == 1 || t.elems.len() > 8 => {
                Err("tuples need 2 to 8 elements".into())
            }
            Type::Tuple(t) => {
                let args = t.elems.iter().map(|e| self.conv(cx, e, false)).collect::<Res<Vec<_>>>()?;
                let tys: Vec<Ty> = args.iter().map(|a| self.get(*a)).collect();
                let join = |f: fn(&Ty) -> &str| tys.iter().map(f).collect::<Vec<_>>().join(", ");
                Ok(self.add("tuple", &format!("({})", join(|t| &t.blood)), &format!("({})", join(|t| &t.rust)), args))
            }
            Type::Array(a) => {
                let el = self.conv(cx, &a.elem, false)?;
                if !matches!(&a.len, syn::Expr::Lit(_)) {
                    return Err("the array length must be a number".into());
                }
                Ok(self.list(el, format!("[{}; {}]", self.get(el).rust, show(&a.len))))
            }
            Type::Reference(r) if ret && r.mutability.is_none() => {
                let i = self.conv(cx, &r.elem, true)?;
                match self.get(i).kind.as_str() {
                    "handle" | "iter" => Err(format!("it returns a borrowed `{}`", show(&r.elem))),
                    _ => Ok(i),
                }
            }
            Type::Slice(s) if ret => {
                let el = self.conv(cx, &s.elem, false).or_else(|_| self.conv(cx, &s.elem, true))?;
                Ok(self.list(el, format!("Vec<{}>", self.get(el).rust)))
            }
            Type::Path(p) if p.qself.is_none() => self.conv_path(cx, &p.path, ret),
            Type::ImplTrait(i) => {
                let (ty, mode, pass) = self.by_bounds(cx, &i.bounds.iter().cloned().collect::<Vec<_>>(), show(t))?;
                match mode == "read" && pass == "{}" {
                    true => Ok(ty),
                    false => Err(format!("`{}` cannot be nested", show(t))),
                }
            }
            Type::Reference(_) => Err(format!("a borrowed `{}` cannot be stored here", show(t))),
            Type::Never(_) => Err("it never returns".into()),
            Type::Ptr(_) => Err("raw pointers are not exposed".into()),
            Type::BareFn(_) => Err("it takes a function pointer".into()),
            Type::TraitObject(_) => Err(format!("`{}` is a trait object", show(t))),
            _ => Err(format!("`{}` has no Blood equivalent", show(t))),
        }
    }

    fn conv_path(&self, cx: &Cx, p: &syn::Path, ret: bool) -> Res<u32> {
        let (name, args) = last(p);
        if name == "Self" {
            return match cx.owner.is_empty() {
                true => Err("`Self` is unknown here".into()),
                false => self.exported(&cx.owner, ret),
            };
        }
        if p.segments.len() == 1 {
            if let Some((t, at)) = cx.subst.get(&name) {
                return self.conv(at, t, ret);
            }
            if let Some(b) = cx.bounds.get(&name) {
                let (ty, mode, pass) = self.by_bounds(cx, b, name.clone())?;
                return match mode == "read" && pass == "{}" {
                    true => Ok(ty),
                    false => Err(format!("generic `{name}` cannot be nested")),
                };
            }
        }
        let segs: Vec<String> = p.segments.iter().map(|s| unraw(&s.ident)).collect();
        match self.world.path(&cx.krate, &cx.module, &segs, 0) {
            Some(Target::Item(k, item, home)) => match &item {
                Item::Type(t) => {
                    let (ty, cx) = self.expand(cx, &k, &home, t, &args);
                    return self.conv(&cx, &ty, ret);
                }
                Item::Struct(_) | Item::Enum(_) => {
                    let id = match &item {
                        Item::Struct(s) => unraw(&s.ident),
                        Item::Enum(s) => unraw(&s.ident),
                        _ => String::new(),
                    };
                    // `Cache<K, V>` inside its own methods means the concrete arguments.
                    let real: Vec<Type> = args.iter().map(|a| match a {
                        Type::Path(q) => match q.path.get_ident().and_then(|i| cx.subst.get(&unraw(i))) {
                            Some((t, _)) => t.clone(),
                            None => a.clone(),
                        },
                        a => a.clone(),
                    }).collect();
                    let hit = self.exports.iter().find(|e| {
                        e.is(&k, &home, &item) && (same(&e.args, &real) || same(&e.args, &args))
                    });
                    return match hit {
                        Some(e) => self.exported(&e.key.clone(), ret),
                        None if k.id == self.root.id => Err(format!("type `{id}` is not `pub`")),
                        None if args.is_empty() => Err(format!("type `{id}` is not public in a crate you use; `{}` may export it", k.name)),
                        None => self.want(cx, &k, &home, &item, &args),
                    };
                }
                _ => return Err(format!("`{}` is not a type Blood can hold", show(p))),
            },
            _ => {}
        }
        let one = |i: usize| -> Res<u32> {
            self.conv(cx, args.get(i).ok_or(format!("`{name}` is missing a type"))?, false)
        };
        let int = |b: &str| Ok(self.add("int", b, &name, vec![]));
        match name.as_str() {
            "bool" => Ok(self.add("bool", "bool", "bool", vec![])),
            "u8" | "u16" | "u32" | "u64" | "i8" | "i16" | "i32" | "i64" => int(&name),
            "usize" => int("u64"),
            "isize" => int("i64"),
            "f32" | "f64" => Ok(self.add(&name, &name, &name, vec![])),
            "char" => Ok(self.add("char", "u32", "char", vec![])),
            "u128" | "i128" => Ok(self.str(&name)),
            "String" => Ok(self.str("String")),
            "str" if ret => Ok(self.str("String")),
            "PathBuf" => Ok(self.str("std::path::PathBuf")),
            "Path" if ret => Ok(self.str("std::path::PathBuf")),
            "OsString" => Ok(self.str("std::ffi::OsString")),
            "OsStr" if ret => Ok(self.str("std::ffi::OsString")),
            "Duration" => Ok(self.add("duration", "std.time.Duration", "std::time::Duration", vec![])),
            "IpAddr" | "Ipv4Addr" | "Ipv6Addr" | "SocketAddr" => Ok(self.str(&format!("std::net::{name}"))),
            "Range" => {
                let i = one(0)?;
                let t = self.get(i);
                Ok(self.add("tuple", &format!("({}, {})", t.blood, t.blood), &format!("std::ops::Range<{}>", t.rust), vec![i, i]))
            }
            "Vec" | "VecDeque" | "HashSet" | "BTreeSet" | "BinaryHeap" => {
                let el = match self.conv(cx, args.first().ok_or("missing element type")?, false) {
                    Ok(i) => i,
                    // A returned `Vec` may hold handles or borrowed text; both are copied out.
                    Err(e) if ret => self.conv(cx, &args[0], true).map_err(|_| e)?,
                    Err(e) => return Err(e),
                };
                let path = if name == "Vec" { String::new() } else { "std::collections::".into() };
                Ok(self.list(el, format!("{path}{name}<{}>", self.get(el).rust)))
            }
            "HashMap" | "BTreeMap" => {
                let k = one(0)?;
                let v = one(1)?;
                let (kt, vt) = (self.get(k), self.get(v));
                if !matches!(kt.kind.as_str(), "str" | "int" | "bool" | "char") {
                    return Err("map keys must be text, integers or bool".into());
                }
                Ok(self.add(
                    "map",
                    &format!("std.Map<{}, {}>", kt.blood, vt.blood),
                    &format!("std::collections::{name}<{}, {}>", kt.rust, vt.rust),
                    vec![k, v],
                ))
            }
            "Option" => {
                let inner = args.first().ok_or("missing type")?;
                let el = self.conv(cx, inner, ret)?;
                Ok(self.option(el))
            }
            "Box" => {
                let inner = args.first().ok_or("missing type")?;
                if matches!(inner, Type::TraitObject(_)) {
                    return Err(format!("`{}` is a trait object", show(p)));
                }
                let i = match inner {
                    Type::Slice(s) => {
                        let el = self.conv(cx, &s.elem, false)?;
                        return Ok(self.list(el, format!("Box<[{}]>", self.get(el).rust)));
                    }
                    Type::Path(q) if q.path.is_ident("str") => return Ok(self.str("Box<str>")),
                    _ => self.conv(cx, inner, false)?,
                };
                let t = self.get(i);
                Ok(self.add("box", &format!("std.Box<{}>", t.blood), &format!("Box<{}>", t.rust), vec![i]))
            }
            "Arc" | "Rc" => match args.first() {
                Some(Type::Path(q)) if q.path.is_ident("str") => {
                    let m = if name == "Arc" { "sync" } else { "rc" };
                    Ok(self.str(&format!("std::{m}::{name}<str>")))
                }
                _ => Err(format!("`{}` is shared ownership; return the value or a struct that holds it", show(p))),
            },
            "Cow" => match args.first() {
                Some(Type::Path(q)) if q.path.is_ident("str") => Ok(self.str("std::borrow::Cow<'static, str>")),
                Some(Type::Slice(s)) if ret => {
                    let el = self.conv(cx, &s.elem, false)?;
                    Ok(self.list(el, format!("Vec<{}>", self.get(el).rust)))
                }
                _ => Err(format!("`{}` has no Blood equivalent", show(p))),
            },
            "Result" => Err("a `Result` can only be the whole return value".into()),
            _ => Err(format!("`{}` has no Blood equivalent", show(p))),
        }
    }

    /// Asks for `DateTime<Utc>` to become the Blood type `DateTimeUtc`.
    fn want(&self, cx: &Cx, k: &Rc<Krate>, home: &[String], item: &Item, args: &[Type]) -> Res<u32> {
        let base = self
            .exports
            .iter()
            .find(|e| e.is(k, home, item) && e.args.is_empty())
            .ok_or("it uses a generic type that is not public")?;
        let mut names = Vec::new();
        let mut rust = Vec::new();
        for a in args {
            let t = self.get(self.conv(cx, a, true)?);
            if matches!(t.kind.as_str(), "snapshot" | "iter") {
                return Err(format!("`{}` borrows", show(a)));
            }
            names.push(match t.name.is_empty() {
                true => camel(&t.blood.replace("std.", "").replace(|c: char| !c.is_alphanumeric(), "_")),
                false => t.name.clone(),
            });
            rust.push(t.rust);
        }
        let name = format!("{}{}", base.name, names.concat());
        let glue = format!("{}<{}>", base.glue, rust.join(", "));
        if let Some(e) = self.exports.iter().find(|e| e.glue == glue) {
            return self.exported(&e.key.clone(), true);
        }
        let mut wanted = self.wanted.borrow_mut();
        if !wanted.iter().any(|e| e.glue == glue) {
            wanted.push(Export {
                key: format!("{}.{name}", base.ns),
                ns: base.ns.clone(),
                name: name.clone(),
                glue,
                krate: k.clone(),
                item: item.clone(),
                home: home.to_vec(),
                args: args.to_vec(),
                args_cx: Some(Rc::new(cx.clone())),
            });
        }
        Err(format!("`{name}` could not be set up"))
    }

    /// Replaces a type alias by what it stands for.
    fn expand(&self, cx: &Cx, k: &Rc<Krate>, home: &[String], t: &syn::ItemType, args: &[Type]) -> (Type, Cx) {
        let mut out = self.cx(k, home);
        out.owner = cx.owner.clone();
        let here = Rc::new(cx.clone());
        let mut i = 0;
        for p in &t.generics.params {
            if let GenericParam::Type(p) = p {
                let name = unraw(&p.ident);
                if let Some(a) = args.get(i) {
                    out.subst.insert(name, (a.clone(), here.clone()));
                } else if let Some(d) = &p.default {
                    out.subst.insert(name, (d.clone(), Rc::new(self.cx(k, &out.module))));
                }
                i += 1;
            }
        }
        ((*t.ty).clone(), out)
    }

    /// The type for an exported struct or enum: a plain value if all of it can cross, or a handle.
    fn exported(&self, name: &str, ret: bool) -> Res<u32> {
        let known = self.named.borrow().get(name).copied();
        let i = match known {
            Some(i) => i,
            None => self.classify(name)?,
        };
        match self.get(i).kind.as_str() {
            "snapshot" if !ret => Err(format!("`{}` is a copy of a borrowed value, which cannot go back to Rust", self.get(i).name)),
            "handle" if !ret => Err(format!("`{}` is a handle, and can only be passed or returned by itself", self.get(i).name)),
            _ => Ok(i),
        }
    }

    fn classify(&self, key: &str) -> Res<u32> {
        let e = self.exports.iter().find(|e| e.key == key).ok_or(format!("`{key}` is not exposed"))?;
        let name = &e.name;
        let (generics, attrs) = match &e.item {
            Item::Struct(s) => (&s.generics, &s.attrs),
            Item::Enum(s) => (&s.generics, &s.attrs),
            _ => return Err(format!("`{name}` is not a type")),
        };
        let mut open = 0;
        let mut borrows = false;
        for p in &generics.params {
            match p {
                GenericParam::Lifetime(_) => borrows = true,
                GenericParam::Const(_) => return Err(format!("`{name}` has a const parameter")),
                GenericParam::Type(t) if t.default.is_none() => open += 1,
                _ => {}
            }
        }
        if e.args.len() < open {
            return Err(format!("`{name}` is generic; name a concrete one with `pub type My{name} = {name}<..>;`"));
        }
        if borrows {
            return self.snapshot(e);
        }
        let short = name.clone();
        let blood = format!("{}.{short}", e.ns);
        let rust = e.glue.clone();
        let i = {
            let mut types = self.types.borrow_mut();
            types.push(Ty {
                kind: if matches!(e.item, Item::Enum(_)) { "enum" } else { "record" }.into(),
                blood,
                rust,
                args: vec![],
                fields: vec![],
                variants: vec![],
                docs: docs(attrs),
                ns: e.ns.clone(),
                name: short,
            });
            types.len() - 1
        };
        self.named.borrow_mut().insert(key.to_string(), i as u32);
        let module = e.home.clone();
        let cx = Cx { owner: key.to_string(), ..self.cx(&e.krate, &module) };
        let sealed = attrs.iter().any(|a| a.path().is_ident("non_exhaustive")) && e.krate.id != self.root.id;
        let plain = !sealed && generics.params.is_empty() && !self.implements(&e.krate, &e.home, &e.item, "Drop");
        let shape = match (&e.item, plain) {
            (Item::Struct(s), true) => self.fields(&cx, &s.fields, true).map(|f| (f, vec![])),
            (Item::Enum(s), true) => s
                .variants
                .iter()
                .map(|v| {
                    // A hidden case may appear at run time, but nobody is meant to name it.
                    if hidden(&v.attrs) || v.ident.to_string().starts_with('_') {
                        return Err("hidden variant".to_string());
                    }
                    Ok(Variant {
                        name: unraw(&v.ident),
                        fields: self.fields(&cx, &v.fields, false)?,
                        tuple: matches!(v.fields, syn::Fields::Unnamed(_)),
                    })
                })
                .collect::<Res<Vec<_>>>()
                .map(|v| (vec![], v)),
            _ => Err("not plain".into()),
        };
        let t = &mut self.types.borrow_mut()[i];
        match shape {
            Ok((f, v)) if matches!(e.item, Item::Struct(_)) || !v.is_empty() => {
                t.fields = f;
                t.variants = v;
            }
            _ => t.kind = "handle".into(),
        }
        Ok(i as u32)
    }

    /// A struct that borrows from Rust cannot leave it, so Blood gets a copy of what its simple
    /// getters return: `regex::Match` becomes `{ start, end, as_str, .. }`.
    fn snapshot(&self, e: &Export) -> Res<u32> {
        let fail = || Err(format!("`{}` borrows from a Rust value and has nothing simple to copy", e.name));
        let Item::Struct(s) = &e.item else { return fail() };
        if s.generics.type_params().next().is_some() || s.generics.const_params().next().is_some() {
            return Err(format!("`{}` is generic and borrows", e.name));
        }
        let copy = derives(&s.attrs, "Copy");
        let n = s.generics.lifetimes().count();
        let i = {
            let mut types = self.types.borrow_mut();
            types.push(Ty {
                kind: "snapshot".into(),
                blood: format!("{}.{}", e.ns, e.name),
                rust: format!("{}<{}>", e.glue, vec!["'_"; n].join(", ")),
                args: vec![],
                fields: vec![],
                variants: vec![],
                docs: docs(&s.attrs),
                ns: e.ns.clone(),
                name: e.name.clone(),
            });
            types.len() - 1
        };
        self.named.borrow_mut().insert(e.key.clone(), i as u32);
        let mut fields: Vec<Field> = Vec::new();
        for (module, im) in self.impls(&e.krate, &e.home, &e.item) {
            if im.trait_.is_some() {
                continue;
            }
            let cx = Cx { owner: e.key.clone(), ..self.cx(&e.krate, module) };
            for f in &im.items {
                let ImplItem::Fn(f) = f else { continue };
                let sig = &f.sig;
                let by_ref = matches!(sig.inputs.first(), Some(FnArg::Receiver(r))
                    if r.colon_token.is_none() && r.mutability.is_none() && (r.reference.is_some() || copy));
                if !is_pub(&f.vis) || hidden(&f.attrs) || !by_ref || sig.inputs.len() != 1
                    || sig.unsafety.is_some() || sig.asyncness.is_some() || sig.generics.type_params().next().is_some()
                {
                    continue;
                }
                let ReturnType::Type(_, t) = &sig.output else { continue };
                // `Captures::iter` and the like become a list.
                let (ty, call) = match self.iterates(&cx, t, "Iterator") {
                    Some((item, c, true)) => match self.conv(&c, &item, true) {
                        Ok(el) => (self.list(el, format!("Vec<{}>", self.get(el).rust)), "().collect::<Vec<_>>()"),
                        Err(_) => continue,
                    },
                    Some(_) => continue,
                    None => match self.conv(&cx, t, true) {
                        Ok(ty) => (ty, "()"),
                        Err(_) => continue,
                    },
                };
                if ty == 0 || self.within(ty, &["handle", "iter"]) || self.unfinished(ty) {
                    continue;
                }
                let name = blood_name(&unraw(&sig.ident));
                if !fields.iter().any(|f| f.name == name) {
                    fields.push(Field { name, rust: format!("{}{call}", sig.ident), ty });
                }
            }
        }
        if fields.is_empty() {
            self.named.borrow_mut().remove(&e.key);
            self.types.borrow_mut()[i].kind = "unused".into();
            return fail();
        }
        self.types.borrow_mut()[i].fields = fields;
        Ok(i as u32)
    }

    /// Whether a type holds a snapshot that is still being worked out, and so may hold itself.
    fn unfinished(&self, i: u32) -> bool {
        let t = self.get(i);
        (t.kind == "snapshot" && t.fields.is_empty()) || t.args.iter().any(|a| self.unfinished(*a))
    }

    /// Whether a type is, or holds in its arguments, one of these kinds.
    fn within(&self, i: u32, kinds: &[&str]) -> bool {
        let t = self.get(i);
        kinds.contains(&t.kind.as_str()) || t.args.iter().any(|a| self.within(*a, kinds))
    }

    /// If a struct is an iterator: its item type, and where that is written.
    fn iterates(&self, cx: &Cx, t: &Type, tr: &str) -> Option<(Type, Cx, bool)> {
        let Type::Path(p) = t else { return None };
        let segs: Vec<String> = p.path.segments.iter().map(|s| unraw(&s.ident)).collect();
        let Some(Target::Item(k, item @ Item::Struct(_), home)) = self.world.path(&cx.krate, &cx.module, &segs, 0) else { return None };
        let Item::Struct(s) = &item else { return None };
        let args = last(&p.path).1;
        for (module, i) in self.impls(&k, &home, &item) {
            if !i.trait_.as_ref().is_some_and(|(_, p, _)| last(p).0 == tr) {
                continue;
            }
            let item = i.items.iter().find_map(|x| match x {
                ImplItem::Type(t) if t.ident == "Item" => Some(t.ty.clone()),
                _ => None,
            })?;
            let mut c = self.cx(&k, module);
            if let Type::Path(q) = &*i.self_ty {
                for (a, real) in last(&q.path).1.iter().zip(&args) {
                    if let Type::Path(a) = a {
                        if let Some(id) = a.path.get_ident() {
                            c.subst.insert(unraw(id), (real.clone(), Rc::new(cx.clone())));
                        }
                    }
                }
            }
            return Some((item, c, s.generics.lifetimes().next().is_some()));
        }
        None
    }

    fn fields(&self, cx: &Cx, f: &syn::Fields, need_pub: bool) -> Res<Vec<Field>> {
        f.iter()
            .enumerate()
            .map(|(i, f)| {
                if need_pub && !is_pub(&f.vis) {
                    return Err("private field".into());
                }
                let (name, rust) = match &f.ident {
                    Some(id) => (blood_name(&unraw(id)), id.to_string()),
                    None => (format!("_{i}"), i.to_string()),
                };
                Ok(Field { name, rust, ty: self.conv(cx, &f.ty, false)? })
            })
            .collect()
    }

    fn impls<'k>(&self, k: &'k Rc<Krate>, home: &[String], item: &Item) -> Vec<(&'k Vec<String>, &'k syn::ItemImpl)> {
        let mut out = vec![];
        let name = ident(item);
        for m in &k.modules {
            for i in &m.items {
                let Item::Impl(i) = i else { continue };
                let Type::Path(p) = &*i.self_ty else { continue };
                if last(&p.path).0 != name {
                    continue;
                }
                let segs: Vec<String> = p.path.segments.iter().map(|s| unraw(&s.ident)).collect();
                if matches!(self.world.path(k, &m.path, &segs, 0), Some(Target::Item(k2, _, h)) if k2.id == k.id && h == home) {
                    out.push((&m.path, i));
                }
            }
        }
        out
    }

    fn implements(&self, k: &Rc<Krate>, home: &[String], item: &Item, tr: &str) -> bool {
        self.impls(k, home, item).iter().any(|(_, i)| {
            i.trait_.as_ref().is_some_and(|(not, p, _)| not.is_none() && last(p).0 == tr)
        })
    }

    // ---- parameters ----

    /// Chooses a concrete type for a generic parameter from its bounds.
    fn by_bounds(&self, cx: &Cx, bounds: &[TypeParamBound], name: String) -> Res<(u32, &'static str, String)> {
        let plain = |t| Ok((t, "read", "{}".to_string()));
        let text = || plain(self.str("String"));
        for p in traits(bounds) {
            let (tr, args) = last(p);
            let arg = args.first();
            let a = arg.map(show).unwrap_or_default();
            match tr.as_str() {
                "Display" | "ToString" | "IntoUrl" => return text(),
                "AsRef" | "Into" | "Borrow" | "TryInto" => {
                    let base = a.rsplit("::").next().unwrap_or("");
                    if matches!(base, "str" | "String" | "Path" | "PathBuf" | "OsStr" | "OsString")
                        || (a.contains("Cow<") && a.contains("str"))
                    {
                        return text();
                    }
                    if a.ends_with("Bytes") {
                        let u8 = self.add("int", "u8", "u8", vec![]);
                        return plain(self.list(u8, "Vec<u8>".into()));
                    }
                    match arg {
                        Some(Type::Slice(s)) => {
                            let el = self.conv(cx, &s.elem, false)?;
                            return plain(self.list(el, format!("Vec<{}>", self.get(el).rust)));
                        }
                        Some(t) if tr == "Into" => return plain(self.conv(cx, t, false)?),
                        _ => {}
                    }
                }
                "Iterator" | "IntoIterator" | "ExactSizeIterator" | "DoubleEndedIterator" => {
                    let item = assoc(p, "Item").ok_or(format!("`{name}` does not name its item type"))?;
                    let tail = if tr == "IntoIterator" { "" } else { ".into_iter()" };
                    let (ty, pass) = match &item {
                        Type::Reference(r) if r.mutability.is_none() => {
                            let el = self.conv(cx, &r.elem, true)?;
                            let map = match self.get(el).rust.as_str() {
                                "String" => ".iter().map(|x| x.as_str())",
                                "std::path::PathBuf" => ".iter().map(|x| x.as_path())",
                                r if r.starts_with("Vec<") => ".iter().map(|x| x.as_slice())",
                                _ => ".iter()",
                            };
                            (el, format!("{{}}{map}"))
                        }
                        t => (self.conv(cx, t, false)?, format!("{{}}{tail}")),
                    };
                    let list = self.list(ty, format!("Vec<{}>", self.get(ty).rust));
                    return Ok((list, "read", pass));
                }
                "Read" | "BufRead" | "Seek" => {
                    let u8 = self.add("int", "u8", "u8", vec![]);
                    return Ok((self.list(u8, "Vec<u8>".into()), "read", "std::io::Cursor::new({})".into()));
                }
                "Write" => {
                    let u8 = self.add("int", "u8", "u8", vec![]);
                    return Ok((self.list(u8, "Vec<u8>".into()), "inout", "&mut {}".into()));
                }
                "Fn" | "FnMut" | "FnOnce" => {
                    return Err("it takes a callback, which Blood closures cannot be; return the values (or an iterator) instead".into());
                }
                t if MARKERS.contains(&t) => {}
                _ => {}
            }
        }
        Err(format!("`{name}` is generic; write a function that picks a concrete type"))
    }

    fn param(&self, cx: &Cx, t: &Type) -> Res<(u32, &'static str, String)> {
        match t {
            Type::Paren(p) => self.param(cx, &p.elem),
            Type::Group(p) => self.param(cx, &p.elem),
            Type::ImplTrait(i) => self.by_bounds(cx, &i.bounds.iter().cloned().collect::<Vec<_>>(), show(t)),
            Type::Reference(r) => self.ref_param(cx, r),
            Type::Path(p) => {
                let (name, args) = last(&p.path);
                if p.path.segments.len() == 1 && !cx.subst.contains_key(&name) {
                    if let Some(b) = cx.bounds.get(&name) {
                        return self.by_bounds(cx, b, name);
                    }
                }
                if let (Some(Type::Reference(r)), None) = (args.first(), args.get(1)) {
                    if r.mutability.is_none() && matches!(name.as_str(), "Option" | "Vec") {
                        let el = match &*r.elem {
                            Type::Slice(s) => {
                                let e = self.conv(cx, &s.elem, false)?;
                                self.list(e, format!("Vec<{}>", self.get(e).rust))
                            }
                            t => {
                                let i = self.conv(cx, t, true)?;
                                if self.get(i).kind == "handle" {
                                    return Err(format!("`{}` holds a handle", show(&p.path)));
                                }
                                i
                            }
                        };
                        let rust = self.get(el).rust;
                        let deref = matches!(rust.as_str(), "String" | "std::path::PathBuf" | "std::ffi::OsString")
                            || rust.starts_with("Vec<");
                        return Ok(match (name.as_str(), deref) {
                            ("Option", true) => (self.option(el), "read", "{}.as_deref()".into()),
                            ("Option", false) => (self.option(el), "read", "{}.as_ref()".into()),
                            (_, true) => (self.list(el, format!("Vec<{rust}>")), "read", "{}.iter().map(|x| &**x).collect::<Vec<_>>()".into()),
                            (_, false) => (self.list(el, format!("Vec<{rust}>")), "read", "{}.iter().collect::<Vec<_>>()".into()),
                        });
                    }
                }
                let i = self.conv(cx, t, true)?;
                let ty = self.get(i);
                match ty.kind.as_str() {
                    "handle" => Ok((i, "move", "{}".into())),
                    _ => Ok((self.conv(cx, t, false)?, "read", "{}".into())),
                }
            }
            _ => Ok((self.conv(cx, t, false)?, "read", "{}".into())),
        }
    }

    fn ref_param(&self, cx: &Cx, r: &syn::TypeReference) -> Res<(u32, &'static str, String)> {
        let m = r.mutability.is_some();
        let amp = if m { "&mut {}" } else { "&{}" };
        let mode = if m { "inout" } else { "read" };
        match &*r.elem {
            Type::Slice(s) => {
                // `&[&str]` and `&[&T]`: rebuild a slice of borrows.
                if let (Type::Reference(inner), false) = (&*s.elem, m) {
                    let el = match &*inner.elem {
                        Type::Slice(s) => {
                            let e = self.conv(cx, &s.elem, false)?;
                            self.list(e, format!("Vec<{}>", self.get(e).rust))
                        }
                        t => self.conv(cx, t, true)?,
                    };
                    if self.get(el).kind == "handle" {
                        return Err("a slice of handles cannot cross".into());
                    }
                    let rust = self.get(el).rust;
                    let deref = matches!(rust.as_str(), "String" | "std::path::PathBuf") || rust.starts_with("Vec<");
                    let f = if deref { ".iter().map(|x| &**x)" } else { ".iter()" };
                    return Ok((self.list(el, format!("Vec<{rust}>")), "read", format!("&{{}}{f}.collect::<Vec<_>>()")));
                }
                let el = self.conv(cx, &s.elem, false)?;
                Ok((self.list(el, format!("Vec<{}>", self.get(el).rust)), mode, amp.into()))
            }
            Type::Path(p) if matches!(last(&p.path).0.as_str(), "str" | "Path" | "OsStr") && !m => {
                let i = self.conv(cx, &r.elem, true)?;
                match self.get(i).kind == "str" {
                    true => Ok((i, "read", "&{}".into())),
                    false => Err(format!("`{}` has no Blood equivalent", show(&r.elem))),
                }
            }
            Type::TraitObject(o) => {
                let (ty, mode, pass) = self.by_bounds(cx, &o.bounds.iter().cloned().collect::<Vec<_>>(), show(&r.elem))?;
                Ok((ty, mode, if mode == "inout" { pass } else { amp.replace("{}", &pass) }))
            }
            t => {
                let generic = match t {
                    Type::ImplTrait(_) => true,
                    Type::Path(p) => p.path.get_ident().is_some_and(|i| {
                        cx.bounds.contains_key(&unraw(i)) && !cx.subst.contains_key(&unraw(i))
                    }),
                    _ => false,
                };
                if generic {
                    let (ty, mode, pass) = self.param(cx, t)?;
                    return Ok((ty, mode, if mode == "inout" { pass } else { amp.replace("{}", &pass) }));
                }
                let i = self.conv(cx, t, true)?;
                if self.get(i).kind == "handle" {
                    return Ok((i, if m { "mut" } else { "read" }, "{}".into()));
                }
                Ok((self.conv(cx, t, false)?, mode, amp.into()))
            }
        }
    }

    // ---- results ----

    /// Splits a `Result`, following aliases such as `io::Result` and a crate's own `Result<T>`.
    fn split(&self, cx: &Cx, t: &Type, depth: u32) -> Option<(Type, Option<Type>, Cx)> {
        let Type::Path(p) = t else { return None };
        let segs: Vec<String> = p.path.segments.iter().map(|s| unraw(&s.ident)).collect();
        let (name, args) = last(&p.path);
        match self.world.path(&cx.krate, &cx.module, &segs, 0) {
            Some(Target::Item(k, Item::Type(a), home)) if depth < 8 => {
                let (inner, mut c) = self.expand(cx, &k, &home, &a, &args);
                c.bounds = cx.bounds.clone();
                return self.split(&c, &inner, depth + 1);
            }
            Some(Target::Item(..)) => return None,
            _ => {}
        }
        (name.ends_with("Result") && !args.is_empty())
            .then(|| (args[0].clone(), args.get(1).cloned(), cx.clone()))
    }

    fn ret(&mut self, cx: &Cx, sig: &Signature, ns: &str, label: &str) -> Res<Ret> {
        let mut out = Ret { ty: 0, wrap: "{}".into(), fails: String::new(), err: 0, is_async: sig.asyncness.is_some() };
        let ReturnType::Type(_, t) = &sig.output else { return Ok(out) };
        let mut t: Type = (**t).clone();
        let mut cx = cx.clone();
        if let Type::ImplTrait(i) = &t {
            if let Some(o) = traits(&i.bounds).iter().find_map(|p| {
                (last(p).0 == "Future").then(|| assoc(p, "Output")).flatten()
            }) {
                out.is_async = true;
                t = o;
            }
        }
        if let Some((ok, err, c)) = self.split(&cx, &t, 0) {
            out.fails = "text".into();
            if let Some(i) = err.and_then(|e| self.conv(&c, &e, false).ok()) {
                if matches!(self.get(i).kind.as_str(), "record" | "enum") {
                    out.fails = "typed".into();
                    out.err = i;
                }
            }
            t = ok;
            cx = c;
        }
        let map = |out: &Ret, f: &str| match out.fails.is_empty() {
            true => f.to_string(),
            false => format!("{{}}.map(|x| {})", f.replace("{}", "x")),
        };
        // `&mut self -> &mut Self`: Blood already holds the value.
        if let Type::Reference(r) = &t {
            let me = matches!(&*r.elem, Type::Path(p) if {
                let n = last(&p.path).0;
                !cx.owner.is_empty() && (n == "Self" || Some(n.as_str()) == cx.owner.rsplit('.').next())
            });
            if me && matches!(sig.inputs.first(), Some(FnArg::Receiver(r)) if r.reference.is_some()) {
                out.wrap = map(&out, "{ let _ = {}; }");
                return Ok(out);
            }
        }
        let bounds: Option<Vec<TypeParamBound>> = match &t {
            Type::ImplTrait(i) => Some(i.bounds.iter().cloned().collect()),
            Type::Path(p) if last(&p.path).0 == "Box" => match last(&p.path).1.first() {
                Some(Type::TraitObject(o)) => Some(o.bounds.iter().cloned().collect()),
                _ => None,
            },
            _ => None,
        };
        if let Some(b) = bounds {
            for p in traits(&b) {
                let (tr, _) = last(p);
                if matches!(tr.as_str(), "Display" | "ToString") {
                    out.ty = self.str("String");
                    out.wrap = map(&out, "{}.to_string()");
                    return Ok(out);
                }
                let item = match tr.as_str() {
                    "Iterator" | "DoubleEndedIterator" | "ExactSizeIterator" | "IntoIterator" => {
                        assoc(p, "Item").ok_or("its iterator does not name an item type")?
                    }
                    _ => continue,
                };
                return self.iter_ret(&cx, sig, ns, label, &item, out);
            }
            return Err(format!("it returns `{}`", show(&t)));
        }
        if let Some((item, c, true)) = self.iterates(&cx, &t, "Iterator") {
            return self.iter_ret(&c, sig, ns, label, &item, out);
        }
        out.ty = match is_unit(&t) {
            true => 0,
            false => self.conv(&cx, &t, true)?,
        };
        Ok(out)
    }

    fn iter_ret(&mut self, cx: &Cx, sig: &Signature, ns: &str, label: &str, item: &Type, mut out: Ret) -> Res<Ret> {
        let (item, failing) = match self.split(cx, item, 0) {
            Some((ok, _, _)) => (ok, true),
            None => (item.clone(), false),
        };
        let el = self.conv(cx, &item, true)?;
        let ty = self.get(el);
        let outer = |f: &str| match out.fails.is_empty() {
            true => f.to_string(),
            false => format!("{{}}.map(|x| {})", f.replace("{}", "x")),
        };
        if takes_ref(sig) {
            // It may borrow an argument that ends with the call, so take everything now.
            if failing {
                if !out.fails.is_empty() {
                    return Err("it returns a `Result` of an iterator of `Result`s".into());
                }
                out.wrap = "{}.into_iter().collect::<Result<Vec<_>, _>>()".into();
                out.fails = "text".into();
            } else {
                out.wrap = outer("{}.into_iter().collect::<Vec<_>>()");
            }
            out.ty = self.list(el, format!("Vec<{}>", ty.rust));
            return Ok(out);
        }
        let name = format!("{}Iter", camel(label));
        let rust = match failing {
            true => format!("Box<dyn Iterator<Item = Result<{}, String>>>", ty.rust),
            false => format!("Box<dyn Iterator<Item = {}>>", ty.rust),
        };
        let conv = match failing {
            true => format!("x.map(<{}>::from).map_err(|e| tt_text!(e))", ty.rust),
            false => format!("<{}>::from(x)", ty.rust),
        };
        out.wrap = outer(&format!("Box::new({{}}.into_iter().map(|x| {conv})) as {rust}"));
        {
            let mut types = self.types.borrow_mut();
            types.push(Ty {
                kind: "iter".into(),
                blood: format!("{ns}.{name}"),
                rust,
                args: vec![el],
                fields: vec![],
                variants: vec![],
                docs: format!("The values of `{label}`, one `next()` at a time."),
                ns: ns.to_string(),
                name: name.clone(),
            });
            out.ty = types.len() as u32 - 1;
        }
        let next = self.option(el);
        self.funcs.push(Func {
            ns: ns.to_string(),
            owner: name,
            name: "next".into(),
            docs: "The next value, or `.None` at the end.".into(),
            params: vec![Param { name: "this".into(), ty: out.ty, mode: "mut".into(), pass: "{}".into() }],
            ret: next,
            wrap: if failing { "{}.transpose()".into() } else { "{}".into() },
            call: "Iterator::next".into(),
            fails: if failing { "text".into() } else { String::new() },
            err: 0,
            is_async: false,
            is_const: false,
        });
        Ok(out)
    }

    // ---- functions ----

    fn func(&mut self, cx: &Cx, sig: &Signature, attrs: &[Attribute], ns: &str, owner: &str, call: String) -> Res<Func> {
        if sig.unsafety.is_some() {
            return Err("it is `unsafe`; wrap it in a safe function".into());
        }
        if sig.abi.is_some() && sig.variadic.is_some() {
            return Err("it is variadic".into());
        }
        if sig.generics.const_params().next().is_some() {
            return Err("it has a const parameter".into());
        }
        let mut cx = cx.clone();
        add_bounds(&mut cx.bounds, &sig.generics);
        let mut params = Vec::new();
        for (i, a) in sig.inputs.iter().enumerate() {
            let (name, (ty, mode, pass)) = match a {
                FnArg::Receiver(r) => {
                    if r.colon_token.is_some() {
                        return Err(format!("its receiver is `{}`", show(&r.ty)));
                    }
                    ("this".to_string(), self.param(&cx, &r.ty)?)
                }
                FnArg::Typed(t) => {
                    let name = match &*t.pat {
                        Pat::Ident(p) => blood_name(unraw(&p.ident).trim_start_matches('_')),
                        _ => String::new(),
                    };
                    let name = if name.is_empty() { format!("arg{i}") } else { name };
                    (name, self.param(&cx, &t.ty)?)
                }
            };
            params.push(Param { name, ty, mode: mode.into(), pass });
        }
        let name = unraw(&sig.ident);
        let label = match owner.is_empty() {
            true => name.clone(),
            false => format!("{owner}_{name}"),
        };
        let r = self.ret(&cx, sig, ns, &label)?;
        Ok(Func {
            ns: ns.to_string(),
            owner: owner.to_string(),
            name: method_name(owner, &name),
            docs: docs(attrs),
            params,
            ret: r.ty,
            wrap: r.wrap,
            call,
            fails: r.fails,
            err: r.err,
            is_async: r.is_async,
            is_const: false,
        })
    }

    fn run(&mut self) {
        for i in 0..self.exports.len() {
            let e = &self.exports[i];
            let (key, ns, name, glue) = (e.key.clone(), e.ns.clone(), e.name.clone(), e.glue.clone());
            let (krate, item) = (e.krate.clone(), e.item.clone());
            let module = e.home.clone();
            let cx = self.cx(&krate, &module);
            match &item {
                Item::Fn(f) => {
                    let mut sig = f.sig.clone();
                    if name != unraw(&sig.ident) {
                        sig.ident = syn::parse_str(&raw(&name)).unwrap_or(sig.ident);
                    }
                    match self.func(&cx, &sig, &f.attrs, &ns, "", glue) {
                        Ok(f) => self.funcs.push(f),
                        Err(e) => self.skip(&key, e),
                    }
                }
                Item::Const(c) => match self.conv(&cx, &c.ty, true) {
                    Ok(ty) if !matches!(self.get(ty).kind.as_str(), "handle") => self.funcs.push(Func {
                        ns,
                        owner: String::new(),
                        name: blood_name(&name),
                        docs: docs(&c.attrs),
                        params: vec![],
                        ret: ty,
                        wrap: "{}".into(),
                        call: glue,
                        fails: String::new(),
                        err: 0,
                        is_async: false,
                        is_const: true,
                    }),
                    Ok(_) => self.skip(&key, "the constant is a handle"),
                    Err(e) => self.skip(&key, e),
                },
                Item::Struct(_) | Item::Enum(_) => match self.exported(&key, true) {
                    Ok(_) => self.methods(i, &cx),
                    Err(e) => self.skip(&key, e),
                },
                // Its methods show up on the types that implement it.
                Item::Trait(_) => {}
                _ => self.skip(&key, "only functions, constants, structs and enums can be used"),
            }
        }
    }

    fn methods(&mut self, export: usize, cx: &Cx) {
        let e = &self.exports[export];
        let (key, name, ns, glue) = (e.key.clone(), e.name.clone(), e.ns.clone(), e.glue.clone());
        let (args, args_cx, krate) = (e.args.clone(), e.args_cx.clone(), e.krate.clone());
        let (home_mod, item) = (e.home.clone(), e.item.clone());
        let (generics, attrs) = match &e.item {
            Item::Struct(s) => (s.generics.clone(), s.attrs.clone()),
            Item::Enum(s) => (s.generics.clone(), s.attrs.clone()),
            _ => return,
        };
        let owner = name.clone();
        let ty = self.named.borrow()[&key];
        let home = Rc::new(cx.clone());
        let handle = self.get(ty).kind == "handle";
        // The concrete type of every parameter: from the alias, or its default.
        let actual: Vec<(Type, Rc<Cx>)> = generics
            .params
            .iter()
            .filter_map(|p| match p {
                GenericParam::Type(t) => Some(t.clone()),
                _ => None,
            })
            .enumerate()
            .filter_map(|(i, p)| match args.get(i) {
                Some(a) => Some((a.clone(), args_cx.clone().unwrap_or(home.clone()))),
                None => p.default.map(|d| (d, home.clone())),
            })
            .collect();
        let mut done: Vec<String> = Vec::new();
        for (module, i) in self.impls(&krate.clone(), &home_mod, &item) {
            let Type::Path(p) = &*i.self_ty else { continue };
            let mut c = Cx { module: module.clone(), owner: key.clone(), ..cx.clone() };
            let params: Vec<String> = i.generics.type_params().map(|p| unraw(&p.ident)).collect();
            let mut fits = true;
            for (j, a) in last(&p.path).1.iter().enumerate() {
                let Some(real) = actual.get(j) else {
                    fits = false;
                    continue;
                };
                match a {
                    Type::Path(q) if q.path.get_ident().is_some_and(|x| params.contains(&unraw(x))) => {
                        c.subst.insert(unraw(q.path.get_ident().unwrap()), real.clone());
                    }
                    a => fits &= show(a) == show(&real.0),
                }
            }
            if !fits {
                continue;
            }
            let mut found: Vec<(Signature, Vec<Attribute>, String)> = Vec::new();
            match &i.trait_ {
                None => {
                    for f in &i.items {
                        let ImplItem::Fn(f) = f else { continue };
                        if is_pub(&f.vis) && !hidden(&f.attrs) {
                            found.push((f.sig.clone(), f.attrs.clone(), format!("<{glue}>::{}", f.sig.ident)));
                        }
                    }
                }
                // A trait of a crate in use: its methods, default ones included.
                Some((None, path, _)) => {
                    let segs: Vec<String> = path.segments.iter().map(|s| unraw(&s.ident)).collect();
                    let Some(Target::Item(k, item @ Item::Trait(_), at)) = self.world.path(&krate, module, &segs, 0) else { continue };
                    let Some(e) = self.exports.iter().find(|e| e.is(&k, &at, &item)) else { continue };
                    let Item::Trait(t) = &item else { continue };
                    if !t.generics.params.is_empty() {
                        continue;
                    }
                    c.module = at;
                    c.krate = k.clone();
                    for f in &t.items {
                        let syn::TraitItem::Fn(f) = f else { continue };
                        if !hidden(&f.attrs) {
                            found.push((f.sig.clone(), f.attrs.clone(), format!("<{glue} as {}>::{}", e.glue, f.sig.ident)));
                        }
                    }
                }
                _ => continue,
            }
            for (sig, attrs, call) in found {
                let n = unraw(&sig.ident);
                if done.contains(&n) {
                    continue;
                }
                match self.func(&c, &sig, &attrs, &ns, &owner, call) {
                    Ok(f) => {
                        done.push(n);
                        self.funcs.push(f);
                    }
                    Err(e) => self.skip(&format!("{key}.{n}"), e),
                }
            }
        }
        if !handle {
            return;
        }
        let has = |s: &Self, t: &str| derives(&attrs, t) || s.implements(&krate, &home_mod, &item, t);
        let me = |mode: &str, n: &str| Param { name: n.into(), ty, mode: mode.into(), pass: "{}".into() };
        let text = self.str("String");
        let truth = self.add("bool", "bool", "bool", vec![]);
        let mut std = vec![];
        if has(self, "Display") {
            std.push(("to_str", vec![me("read", "this")], text, "", "ToString::to_string", "Its text."));
        }
        if has(self, "Clone") {
            std.push(("duplicate", vec![me("read", "this")], ty, "", "Clone::clone", "A second, separate value."));
        }
        if has(self, "PartialEq") {
            std.push(("eq", vec![me("read", "this"), me("read", "other")], truth, "", "PartialEq::eq", "Whether both are equal."));
        }
        if has(self, "Default") {
            std.push(("default", vec![], ty, "", "Default::default", "The default value."));
        }
        if has(self, "FromStr") {
            let s = Param { name: "text".into(), ty: text, mode: "read".into(), pass: "&{}".into() };
            std.push(("from_str", vec![s], ty, "text", "std::str::FromStr::from_str", "Parses text."));
        }
        self.iterate_handle(&key, &ns, &owner, &glue, ty, &cx, &done);
        for (n, params, ret, fails, call, docs) in std {
            if done.iter().any(|d| d == n) {
                continue;
            }
            let (tr, f) = call.rsplit_once("::").unwrap();
            self.funcs.push(Func {
                ns: ns.clone(),
                owner: owner.clone(),
                name: method_name(&owner, n),
                docs: docs.into(),
                params,
                ret,
                wrap: "{}".into(),
                call: format!("<{glue} as {tr}>::{f}"),
                fails: fails.into(),
                err: 0,
                is_async: false,
                is_const: false,
            });
        }
    }

    /// `next` for a handle that is an iterator, `items` for one that turns into an iterator.
    fn iterate_handle(&mut self, key: &str, ns: &str, owner: &str, glue: &str, ty: u32, cx: &Cx, done: &[String]) {
        let Some(e) = self.exports.iter().find(|e| e.key == key) else { return };
        let ident = match &e.item {
            Item::Struct(s) => s.ident.clone(),
            _ => return,
        };
        if !e.args.is_empty() {
            return;
        }
        let me: Type = syn::parse_quote!(#ident);
        for (tr, name, mode) in [("Iterator", "next", "mut"), ("IntoIterator", "items", "move")] {
            let Some((item, c, _)) = self.iterates(cx, &me, tr) else { continue };
            if done.iter().any(|d| d == name) {
                continue;
            }
            let (item, c, failing) = match self.split(&c, &item, 0) {
                Some((ok, _, c)) => (ok, c, true),
                None => (item, c, false),
            };
            let el = match self.conv(&c, &item, true) {
                Ok(el) => el,
                Err(e) => {
                    self.skip(&format!("{key}.{name}"), e);
                    continue;
                }
            };
            let (ret, wrap) = match (name, failing) {
                ("next", true) => (self.option(el), "{}.transpose()".to_string()),
                ("next", false) => (self.option(el), "{}".to_string()),
                (_, true) => (self.list(el, format!("Vec<{}>", self.get(el).rust)), "{}.collect::<Result<Vec<_>, _>>()".into()),
                (_, false) => (self.list(el, format!("Vec<{}>", self.get(el).rust)), "{}.collect::<Vec<_>>()".into()),
            };
            self.funcs.push(Func {
                ns: ns.into(),
                owner: owner.into(),
                name: name.into(),
                docs: match name {
                    "next" => "The next value, or `.None` at the end.".into(),
                    _ => "Everything it yields, in order.".into(),
                },
                params: vec![Param { name: "this".into(), ty, mode: mode.into(), pass: "{}".into() }],
                ret,
                wrap,
                call: match name {
                    "next" => format!("<{glue} as Iterator>::next"),
                    _ => format!("<{glue} as IntoIterator>::into_iter"),
                },
                fails: if failing { "text".into() } else { String::new() },
                err: 0,
                is_async: false,
                is_const: false,
            });
        }
    }

    fn finish(self) -> Api {
        let mut types = self.types.into_inner();
        let mut skipped = self.skipped;
        // Whole crates are scanned, so most of their types are never reached from a function.
        let mut used = vec![false; types.len()];
        let mut todo: Vec<u32> = vec![0];
        for f in &self.funcs {
            todo.extend(f.params.iter().map(|p| p.ty).chain([f.ret, f.err]));
        }
        while let Some(i) = todo.pop() {
            if !std::mem::replace(&mut used[i as usize], true) {
                let t = &types[i as usize];
                todo.extend(&t.args);
                todo.extend(t.fields.iter().chain(t.variants.iter().flat_map(|v| &v.fields)).map(|f| f.ty));
            }
        }
        for (i, t) in types.iter_mut().enumerate() {
            if !used[i] {
                if t.kind == "handle" {
                    let item = t.blood.clone();
                    skipped.push(Skip { item, reason: "nothing usable makes or takes one; write a small function around it in rust/".into() });
                }
                t.kind = "unused".into();
            }
        }
        Api { types, funcs: self.funcs, skipped }
    }
}

/// `free` is what Blood calls to release a handle.
fn method_name(owner: &str, n: &str) -> String {
    match (owner.is_empty(), n) {
        (false, "free") => "free_".into(),
        _ => blood_name(n),
    }
}
