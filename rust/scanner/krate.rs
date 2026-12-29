//! Loads crates from `cargo metadata` and follows paths and re-exports through their source.

use super::cfg;
use serde_json::Value;
use std::{cell::RefCell, collections::HashMap, fs, path::{Path, PathBuf}, rc::Rc};
use syn::{ext::IdentExt, Item, UseTree, Visibility};

pub struct Module {
    pub path: Vec<String>,
    pub items: Vec<Item>,
}

pub struct Krate {
    pub id: String,
    pub name: String,
    pub modules: Vec<Module>,
    /// Extern name to package id.
    deps: HashMap<String, String>,
}

pub struct World {
    meta: Value,
    loaded: RefCell<HashMap<String, Option<Rc<Krate>>>>,
    pub root: String,
}

/// What a path leads to.
#[derive(Clone)]
pub enum Target {
    /// The crate, the item and the module that defines it.
    Item(Rc<Krate>, Item, Vec<String>),
    Mod(Rc<Krate>, Vec<String>),
}

pub fn unraw(i: &syn::Ident) -> String {
    i.unraw().to_string()
}

fn parse(metadata: &str) -> Result<Value, String> {
    serde_json::from_str(metadata).map_err(|e| format!("cannot read cargo metadata: {e}"))
}

pub fn dep_name(metadata: &str, package: &str) -> Option<String> {
    let w = World::new(metadata).ok()?;
    let node = w.node(&w.root)?;
    node["deps"].as_array()?.iter().find_map(|d| {
        let name = d["name"].as_str()?;
        let p = w.package(d["pkg"].as_str()?)?;
        (p["name"] == package || name == package).then(|| name.to_string())
    })
}

impl World {
    pub fn new(metadata: &str) -> Result<World, String> {
        let meta = parse(metadata)?;
        let root = match meta["resolve"]["root"].as_str() {
            Some(r) => r.to_string(),
            None => return Err("cargo metadata has no root package".into()),
        };
        Ok(World { meta, loaded: RefCell::default(), root })
    }

    fn package(&self, id: &str) -> Option<&Value> {
        self.meta["packages"].as_array()?.iter().find(|p| p["id"] == id)
    }

    fn node(&self, id: &str) -> Option<&Value> {
        self.meta["resolve"]["nodes"].as_array()?.iter().find(|n| n["id"] == id)
    }

    pub fn root(&self) -> Result<Rc<Krate>, String> {
        let id = self.root.clone();
        let src = self.lib_path(&id).ok_or("rust/Cargo.toml has no [lib]")?;
        // Report a syntax error in the user's own file, not a silent empty crate.
        let text = fs::read_to_string(&src).map_err(|e| format!("{}: {e}", src.display()))?;
        syn::parse_file(&text).map_err(|e| {
            let at = e.span().start();
            format!("{}:{}:{}: {e}", src.display(), at.line, at.column + 1)
        })?;
        self.load(&id).ok_or_else(|| format!("cannot read {}", src.display()))
    }

    fn lib_path(&self, id: &str) -> Option<PathBuf> {
        self.package(id)?["targets"].as_array()?.iter().find_map(|t| {
            let kinds = t["kind"].as_array()?;
            let lib = kinds.iter().any(|k| {
                matches!(k.as_str(), Some("lib" | "rlib" | "dylib" | "cdylib" | "staticlib"))
            });
            if lib { t["src_path"].as_str().map(PathBuf::from) } else { None }
        })
    }

    pub fn load(&self, id: &str) -> Option<Rc<Krate>> {
        if let Some(k) = self.loaded.borrow().get(id) {
            return k.clone();
        }
        let k = self.load_new(id).map(Rc::new);
        self.loaded.borrow_mut().insert(id.to_string(), k.clone());
        k
    }

    fn load_new(&self, id: &str) -> Option<Krate> {
        let node = self.node(id)?;
        let features: Vec<String> = node["features"]
            .as_array()?
            .iter()
            .filter_map(|f| f.as_str().map(String::from))
            .collect();
        let deps = node["deps"]
            .as_array()?
            .iter()
            .filter_map(|d| Some((d["name"].as_str()?.to_string(), d["pkg"].as_str()?.to_string())))
            .collect();
        let src = self.lib_path(id)?;
        let mut modules = Vec::new();
        let file = syn::parse_file(&fs::read_to_string(&src).ok()?).ok()?;
        let dir = src.parent()?.to_path_buf();
        load_module(file.items, vec![], &dir, &dir, &features, &mut modules);
        let name = self.package(id)?["name"].as_str()?.replace('-', "_");
        Some(Krate { id: id.to_string(), name, modules, deps })
    }

    pub fn dep(&self, k: &Krate, name: &str) -> Option<Rc<Krate>> {
        self.load(k.deps.get(name)?)
    }

    /// Follows `segs` as written inside module `from` of `k`.
    pub fn path(&self, k: &Rc<Krate>, from: &[String], segs: &[String], depth: u32) -> Option<Target> {
        if depth > 24 || segs.is_empty() {
            return None;
        }
        let first = segs[0].as_str();
        let mut at = match first {
            "crate" => Target::Mod(k.clone(), vec![]),
            "self" => Target::Mod(k.clone(), from.to_vec()),
            "super" => Target::Mod(k.clone(), from[..from.len().checked_sub(1)?].to_vec()),
            _ => match self.find(k, from, first, depth + 1) {
                Some(t) => t,
                None => Target::Mod(self.dep(k, first)?, vec![]),
            },
        };
        for s in &segs[1..] {
            at = match at {
                Target::Mod(k, m) if s == "super" => Target::Mod(k, m[..m.len().checked_sub(1)?].to_vec()),
                Target::Mod(k, m) => self.find(&k, &m, s, depth + 1)?,
                Target::Item(..) => return None,
            };
        }
        Some(at)
    }

    /// Finds `name` in a module: defined there, or brought in by a `use`.
    pub fn find(&self, k: &Rc<Krate>, module: &[String], name: &str, depth: u32) -> Option<Target> {
        if depth > 24 {
            return None;
        }
        let m = k.modules.iter().find(|m| m.path == module)?;
        for item in &m.items {
            let hit = match item {
                Item::Fn(f) => unraw(&f.sig.ident) == name,
                Item::Struct(s) => unraw(&s.ident) == name,
                Item::Enum(e) => unraw(&e.ident) == name,
                Item::Const(c) => unraw(&c.ident) == name,
                Item::Type(t) => unraw(&t.ident) == name,
                Item::Trait(t) => unraw(&t.ident) == name,
                Item::Union(t) => unraw(&t.ident) == name,
                Item::Static(t) => unraw(&t.ident) == name,
                Item::Mod(x) => {
                    if unraw(&x.ident) == name {
                        let mut p = module.to_vec();
                        p.push(name.to_string());
                        return Some(Target::Mod(k.clone(), p));
                    }
                    false
                }
                _ => false,
            };
            if hit {
                return Some(Target::Item(k.clone(), item.clone(), module.to_vec()));
            }
        }
        let mut globs = Vec::new();
        for item in &m.items {
            let Item::Use(u) = item else { continue };
            for (leaf, path) in leaves(&u.tree) {
                match leaf {
                    Some(l) if l == name => {
                        // `use name;` or `use name::{self}` would look itself up again.
                        if path.len() == 1 && path[0] == name {
                            return self.dep(k, name).map(|d| Target::Mod(d, vec![]));
                        }
                        if let Some(t) = self.path(k, module, &path, depth + 1) {
                            return Some(t);
                        }
                    }
                    None => globs.push(path),
                    _ => {}
                }
            }
        }
        globs.iter().find_map(|g| match self.path(k, module, g, depth + 6)? {
            Target::Mod(k2, m2) if k2.id != k.id || m2 != module => self.find(&k2, &m2, name, depth + 6),
            _ => None,
        })
    }

    /// Public names a module offers, re-exports included.
    pub fn public_names(&self, k: &Rc<Krate>, module: &[String], depth: u32) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let Some(m) = k.modules.iter().find(|m| m.path == module) else { return out };
        for item in &m.items {
            let (vis, attrs, ident) = match item {
                Item::Fn(f) => (&f.vis, &f.attrs, &f.sig.ident),
                Item::Struct(s) => (&s.vis, &s.attrs, &s.ident),
                Item::Enum(s) => (&s.vis, &s.attrs, &s.ident),
                Item::Const(s) => (&s.vis, &s.attrs, &s.ident),
                Item::Type(s) => (&s.vis, &s.attrs, &s.ident),
                Item::Trait(s) => (&s.vis, &s.attrs, &s.ident),
                Item::Mod(s) => (&s.vis, &s.attrs, &s.ident),
                Item::Use(u) if is_pub(&u.vis) && !hidden(&u.attrs) => {
                    for (leaf, path) in leaves(&u.tree) {
                        match leaf {
                            Some(l) => out.push(l),
                            None if depth < 5 => {
                                if let Some(Target::Mod(k2, m2)) = self.path(k, module, &path, 0) {
                                    out.extend(self.public_names(&k2, &m2, depth + 1));
                                }
                            }
                            None => {}
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            if is_pub(vis) && !hidden(attrs) {
                out.push(unraw(ident));
            }
        }
        let mut seen = std::collections::HashSet::new();
        out.retain(|n| n != "_" && seen.insert(n.clone()));
        out
    }
}

pub fn is_pub(v: &Visibility) -> bool {
    matches!(v, Visibility::Public(_))
}

pub fn hidden(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("doc")
            && matches!(&a.meta, syn::Meta::List(l) if l.tokens.to_string().contains("hidden"))
    })
}

/// The leaves of a `use`: the name it brings in (`None` for `*`) and the full path.
pub fn leaves(t: &UseTree) -> Vec<(Option<String>, Vec<String>)> {
    fn go(t: &UseTree, at: &mut Vec<String>, out: &mut Vec<(Option<String>, Vec<String>)>) {
        match t {
            UseTree::Path(p) => {
                at.push(unraw(&p.ident));
                go(&p.tree, at, out);
                at.pop();
            }
            UseTree::Name(n) if n.ident == "self" => out.push((at.last().cloned(), at.clone())),
            UseTree::Name(n) => {
                let mut p = at.clone();
                p.push(unraw(&n.ident));
                out.push((p.last().cloned(), p));
            }
            UseTree::Rename(r) => {
                let mut p = at.clone();
                if r.ident != "self" {
                    p.push(unraw(&r.ident));
                }
                out.push((Some(unraw(&r.rename)), p));
            }
            UseTree::Glob(_) => out.push((None, at.clone())),
            UseTree::Group(g) => g.items.iter().for_each(|t| go(t, at, out)),
        }
    }
    let mut out = Vec::new();
    go(t, &mut Vec::new(), &mut out);
    out
}

/// `dir` is where child module files live; `file_dir` is the folder of the current file.
fn load_module(
    items: Vec<Item>,
    path: Vec<String>,
    dir: &Path,
    file_dir: &Path,
    features: &[String],
    out: &mut Vec<Module>,
) {
    let mut kept = Vec::new();
    for mut item in items {
        let attrs = match &item {
            Item::Fn(x) => &x.attrs,
            Item::Struct(x) => &x.attrs,
            Item::Enum(x) => &x.attrs,
            Item::Const(x) => &x.attrs,
            Item::Impl(x) => &x.attrs,
            Item::Mod(x) => &x.attrs,
            Item::Use(x) => &x.attrs,
            Item::Type(x) => &x.attrs,
            Item::Trait(x) => &x.attrs,
            _ => continue,
        };
        if !cfg::enabled(attrs, features) {
            continue;
        }
        match &mut item {
            Item::Impl(i) => i.items.retain(|x| match x {
                syn::ImplItem::Fn(f) => cfg::enabled(&f.attrs, features),
                _ => true,
            }),
            Item::Enum(e) => {
                e.variants = std::mem::take(&mut e.variants)
                    .into_iter()
                    .filter(|v| cfg::enabled(&v.attrs, features))
                    .collect();
            }
            Item::Mod(m) => {
                let name = unraw(&m.ident);
                let mut p = path.clone();
                p.push(name.clone());
                if let Some((_, inner)) = m.content.take() {
                    load_module(inner, p, &dir.join(&name), file_dir, features, out);
                } else {
                    let custom = m.attrs.iter().find_map(|a| match &a.meta {
                        syn::Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
                            syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value()),
                            _ => None,
                        },
                        _ => None,
                    });
                    let flat = dir.join(format!("{name}.rs"));
                    let nested = dir.join(&name).join("mod.rs");
                    let (file, child) = match custom {
                        Some(c) => {
                            let f = file_dir.join(c);
                            let d = f.parent().unwrap_or(file_dir).to_path_buf();
                            (f, d)
                        }
                        None if flat.exists() => (flat, dir.join(&name)),
                        None => (nested, dir.join(&name)),
                    };
                    let parsed = fs::read_to_string(&file).ok().and_then(|t| syn::parse_file(&t).ok());
                    if let Some(f) = parsed {
                        let here = file.parent().unwrap_or(dir).to_path_buf();
                        load_module(f.items, p, &child, &here, features, out);
                    }
                }
            }
            _ => {}
        }
        kept.push(item);
    }
    out.push(Module { path, items: kept });
}
