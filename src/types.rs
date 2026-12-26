//! The types and signatures that the ownership stages work with (Parts 4 and 6).
//!
//! The model is partial on purpose. A type it cannot express is `Unknown`, and nothing is
//! ever reported about an `Unknown`, so a valid program is not rejected because the model
//! is incomplete.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::LazyLock;

use crate::ast::*;
use crate::sources::{param_names, region_params, written};

/// The library signatures, written in the language itself.
static PRELUDE: LazyLock<File> = LazyLock::new(|| {
    crate::parse(include_str!("prelude.ofan"))
        .expect("the prelude parses")
        .file
});

/// The rest of the library. Only its trait method signatures are read here, so a call
/// through a library trait (`Clone::clone`) is checked like any other.
static LIBRARY: LazyLock<File> = LazyLock::new(|| {
    crate::parse(include_str!("library.ofan"))
        .expect("the library parses")
        .file
});

/// The region of a reference, or a region argument of a type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Region {
    /// Not looked at yet: a body is typed first without its regions.
    Erased,
    Static,
    /// The region of a `dyn` that is written without one: the position decides it (6.7).
    Default,
    /// A region of a signature: declared, `self`, or one the rules of 6.4 introduce.
    Named(String),
    /// A region that the closest function type around it quantifies, by position.
    Bound(usize),
    /// A region that the borrow stage solves for.
    Var(usize),
}

/// The name of a function used as a value, and its signature as the program writes it, for
/// the message when a function does not meet a requirement. Two of these always compare
/// equal, so they do not change type equality.
#[derive(Debug, Clone, Default)]
pub struct Written {
    pub name: Option<String>,
    pub text: Option<String>,
}

impl PartialEq for Written {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    /// Not modelled. Carries no claim.
    Unknown,
    /// An inference variable of the body being lowered.
    Var(usize),
    Never,
    /// A number, `bool`, `char`, `void` or a raw pointer: Copy, and it holds no borrow.
    Scalar,
    Str,
    /// A function pointer type: Copy. Its parameters, result and the regions its own
    /// signature quantifies (an untagged `&` in it stands for every region).
    Fn {
        params: Vec<Ty>,
        ret: Box<Ty>,
        /// How it was written, for the error when it does not meet a requirement.
        info: Written,
    },
    Ref {
        region: Region,
        mutable: bool,
        to: Box<Ty>,
    },
    Tuple(Vec<Ty>),
    Array(Box<Ty>),
    Slice(Box<Ty>),
    Adt {
        name: String,
        regions: Vec<Region>,
        args: Vec<Ty>,
    },
    /// A `dyn` type. Its region says how long what is behind it may be used.
    Dyn(Region),
    /// A closure, by the types of what it captures.
    Closure(Vec<Ty>),
    Param {
        name: String,
        /// Whether a bound makes it Copy, when that is known.
        copy: Option<bool>,
    },
}

impl Ty {
    pub fn reference(region: Region, mutable: bool, to: Ty) -> Ty {
        Ty::Ref {
            region,
            mutable,
            to: Box::new(to),
        }
    }

    /// Rebuilds the type with every part passed through `f`, from the inside out.
    pub fn map(&self, f: &mut impl FnMut(Ty) -> Ty) -> Ty {
        let t = match self {
            Ty::Ref {
                region,
                mutable,
                to,
            } => Ty::reference(region.clone(), *mutable, to.map(f)),
            Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(|t| t.map(f)).collect()),
            Ty::Closure(ts) => Ty::Closure(ts.iter().map(|t| t.map(f)).collect()),
            Ty::Array(t) => Ty::Array(Box::new(t.map(f))),
            Ty::Slice(t) => Ty::Slice(Box::new(t.map(f))),
            Ty::Fn { params, ret, info } => Ty::Fn {
                params: params.iter().map(|t| t.map(f)).collect(),
                ret: Box::new(ret.map(f)),
                info: info.clone(),
            },
            Ty::Adt {
                name,
                regions,
                args,
            } => Ty::Adt {
                name: name.clone(),
                regions: regions.clone(),
                args: args.iter().map(|t| t.map(f)).collect(),
            },
            other => other.clone(),
        };
        f(t)
    }

    /// Replaces every region.
    pub fn map_regions(&self, f: &mut impl FnMut(&Region) -> Region) -> Ty {
        self.map_every_region(&mut |r| match r {
            Region::Bound(_) => r.clone(),
            _ => f(r),
        })
    }

    fn map_every_region(&self, f: &mut impl FnMut(&Region) -> Region) -> Ty {
        self.map(&mut |t| match t {
            Ty::Ref {
                region,
                mutable,
                to,
            } => Ty::Ref {
                region: f(&region),
                mutable,
                to,
            },
            Ty::Adt {
                name,
                regions,
                args,
            } => Ty::Adt {
                name,
                regions: regions.iter().map(&mut *f).collect(),
                args,
            },
            Ty::Dyn(r) => Ty::Dyn(f(&r)),
            other => other,
        })
    }

    /// Replaces the regions that this function type quantifies. A function type inside it
    /// quantifies its own.
    pub fn open(&self, f: &mut impl FnMut(usize) -> Region) -> Ty {
        let mut on = |r: &Region| match r {
            Region::Bound(i) => f(*i),
            r => r.clone(),
        };
        self.open_with(&mut on)
    }

    pub fn visit_regions(&self, f: &mut impl FnMut(&Region)) {
        self.open_with(&mut |r| {
            f(r);
            r.clone()
        });
    }

    fn open_with(&self, f: &mut impl FnMut(&Region) -> Region) -> Ty {
        match self {
            Ty::Ref {
                region,
                mutable,
                to,
            } => Ty::reference(f(region), *mutable, to.open_with(f)),
            Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(|t| t.open_with(f)).collect()),
            Ty::Closure(ts) => Ty::Closure(ts.iter().map(|t| t.open_with(f)).collect()),
            Ty::Array(t) => Ty::Array(Box::new(t.open_with(f))),
            Ty::Slice(t) => Ty::Slice(Box::new(t.open_with(f))),
            Ty::Adt {
                name,
                regions,
                args,
            } => Ty::Adt {
                name: name.clone(),
                regions: regions.iter().map(&mut *f).collect(),
                args: args.iter().map(|t| t.open_with(f)).collect(),
            },
            Ty::Dyn(r) => Ty::Dyn(f(r)),
            other => other.clone(),
        }
    }

    /// The type without its regions, for a place whose regions are inferred.
    pub fn erased(&self) -> Ty {
        self.map_regions(&mut |_| Region::Erased)
    }

    /// Gives each `dyn` without a region the one of the reference it stands behind, or
    /// `static` (6.7).
    fn with_dyn_regions(&self, behind: &Region) -> Ty {
        match self {
            Ty::Dyn(Region::Default) => Ty::Dyn(behind.clone()),
            Ty::Ref {
                region,
                mutable,
                to,
            } => {
                let inner = match **to {
                    Ty::Dyn(_) => region,
                    _ => &Region::Static,
                };
                Ty::reference(region.clone(), *mutable, to.with_dyn_regions(inner))
            }
            Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(|t| t.with_dyn_regions(behind)).collect()),
            Ty::Array(t) => Ty::Array(Box::new(t.with_dyn_regions(behind))),
            Ty::Slice(t) => Ty::Slice(Box::new(t.with_dyn_regions(behind))),
            Ty::Adt {
                name,
                regions,
                args,
            } => Ty::Adt {
                name: name.clone(),
                regions: regions.clone(),
                args: args.iter().map(|t| t.with_dyn_regions(behind)).collect(),
            },
            other => other.clone(),
        }
    }

    /// Puts arguments in the place of type and region parameters.
    pub fn subst(&self, types: &HashMap<String, Ty>, regions: &HashMap<String, Region>) -> Ty {
        let with_regions = if regions.is_empty() {
            self.clone()
        } else {
            self.map_regions(&mut |r| match r {
                Region::Named(n) => regions.get(n).unwrap_or(r).clone(),
                _ => r.clone(),
            })
        };
        with_regions.map(&mut |t| match &t {
            Ty::Param { name, .. } => types.get(name).cloned().unwrap_or(t),
            _ => t,
        })
    }

    /// The type as a message writes it, when every part has a name.
    pub fn written(&self) -> Option<String> {
        Some(match self {
            Ty::Str => "str".to_string(),
            Ty::Param { name, .. } => name.clone(),
            Ty::Ref { mutable, to, .. } => {
                format!("&{}{}", if *mutable { "mut " } else { "" }, to.written()?)
            }
            Ty::Adt { name, args, .. } if args.is_empty() => name.clone(),
            Ty::Adt { name, args, .. } => {
                let args: Option<Vec<String>> = args.iter().map(Ty::written).collect();
                format!("{name}<{}>", args?.join(", "))
            }
            _ => return None,
        })
    }
}

/// How a method takes its receiver (6.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelfMode {
    Read,
    Write,
    Take,
    /// A written `self` that the compiler may turn into `mut self`.
    Inferred,
}

/// A signature with its regions named as 6.4 says.
#[derive(Debug, Clone)]
pub struct Sig {
    pub name: String,
    /// The key of the type a method belongs to.
    pub owner: Option<String>,
    pub type_params: Vec<String>,
    /// The receiver and the type of `self`, for a method.
    pub receiver: Option<(SelfMode, Ty)>,
    pub params: Vec<Ty>,
    pub ret: Ty,
    /// The signature that each parameter with an `Fn` requirement must meet.
    pub fn_reqs: HashMap<String, Ty>,
    /// This function's own signature as the program writes it, for the value form.
    pub value_text: Option<String>,
}

impl Sig {
    /// The type of the function used as a value: it quantifies every region of its own.
    pub fn as_value(&self) -> Option<Ty> {
        // `type_params` holds the region parameters too, and those are quantified.
        let mut regions = HashSet::new();
        for t in self.params.iter().chain([&self.ret]) {
            t.map_regions(&mut |r| {
                if let Region::Named(n) = r {
                    regions.insert(n.clone());
                }
                r.clone()
            });
        }
        if self.receiver.is_some() || !self.type_params.iter().all(|p| regions.contains(p)) {
            return None;
        }
        let mut names: Vec<String> = Vec::new();
        let mut bind = |t: &Ty| {
            t.open_with(&mut |r| match r {
                Region::Named(n) => {
                    let i = names.iter().position(|m| m == n).unwrap_or_else(|| {
                        names.push(n.clone());
                        names.len() - 1
                    });
                    Region::Bound(i)
                }
                r => r.clone(),
            })
        };
        Some(Ty::Fn {
            params: self.params.iter().map(&mut bind).collect(),
            ret: Box::new(bind(&self.ret)),
            info: Written {
                name: Some(self.name.clone()),
                text: self.value_text.clone(),
            },
        })
    }
}

#[derive(Debug, Clone)]
pub struct Adt {
    /// Each parameter and whether it is a region.
    pub params: Vec<(String, bool)>,
    pub movability: Movability,
    pub has_drop: bool,
    /// The fields of a struct by name. The payloads of an enum are `Variant.0` and
    /// `Variant.name`.
    pub fields: Vec<(String, Ty)>,
}

impl Adt {
    pub fn type_args(&self, args: &[Ty]) -> HashMap<String, Ty> {
        let names = self.params.iter().filter(|(_, region)| !region);
        names
            .map(|(n, _)| n.clone())
            .zip(args.iter().cloned())
            .collect()
    }

    pub fn region_args(&self, regions: &[Region]) -> HashMap<String, Region> {
        let names = self.params.iter().filter(|(_, region)| *region);
        names
            .map(|(n, _)| n.clone())
            .zip(regions.iter().cloned())
            .collect()
    }
}

/// The names that a written type may use.
#[derive(Clone, Default)]
pub struct Scope {
    /// Type parameters, and whether their bounds make them Copy.
    pub params: HashMap<String, Option<bool>>,
    /// The trait requirements of each type parameter, by trait name, from `<...>` or the
    /// impl header. Used to resolve a method called on a parameter receiver.
    pub reqs: HashMap<String, Vec<String>>,
    /// The signature `S` of a parameter that needs `Fn<S>`, `FnMut<S>` or `FnOnce<S>`.
    pub fns: HashMap<String, Ty>,
    pub self_ty: Option<Ty>,
}

/// The items that the bodies of a file refer to.
pub struct Items {
    pub adts: HashMap<String, Adt>,
    pub fns: HashMap<String, Rc<Sig>>,
    /// Methods and associated functions by type key and name. `None` when two impls give
    /// the same name.
    methods: HashMap<(String, String), Option<Rc<Sig>>>,
    /// Methods of impls whose type has no key (`impl<T> Show on T`): a call that could
    /// reach one is not resolved.
    loose_methods: HashSet<String>,
    /// Bare variant names and the enum that declares each.
    pub variants: HashMap<String, String>,
    /// Constants and statics, which a bare name in a pattern may refer to.
    pub consts: HashSet<String>,
    aliases: HashMap<String, Type>,
    roles: HashMap<String, Vec<bool>>,
    /// Traits of the file. A bound on one may imply Copy through a supertrait.
    copy_traits: HashMap<String, bool>,
    /// The signature of each trait method, by (trait name, method name), with `Self` as the
    /// subject. A call through a trait uses this, never the impl's own signature.
    pub trait_methods: HashMap<(String, String), Rc<Sig>>,
    /// The direct supertraits of each trait, by name.
    pub supertraits: HashMap<String, Vec<String>>,
    /// The traits each type key implements, for a method inherited as a trait default.
    pub impls_trait: HashMap<String, Vec<String>>,
    /// The `From` impls of each target type, so `T::from(x)` chooses the one whose argument
    /// type fits the type of `x`.
    from_impls: HashMap<String, Vec<Rc<Sig>>>,
}

impl Items {
    pub fn collect(file: &File) -> Items {
        let mut items = Items {
            adts: HashMap::new(),
            fns: HashMap::new(),
            methods: HashMap::new(),
            loose_methods: HashSet::new(),
            variants: HashMap::new(),
            consts: HashSet::new(),
            aliases: HashMap::new(),
            roles: region_params(&PRELUDE),
            copy_traits: HashMap::new(),
            trait_methods: HashMap::new(),
            supertraits: HashMap::new(),
            impls_trait: HashMap::new(),
            from_impls: HashMap::new(),
        };
        items.add(&PRELUDE, true);
        for item in &LIBRARY.items {
            if let ItemKind::Trait(t) = &item.kind {
                items.add_trait(t);
            }
        }
        items.hide(file);
        items.roles.extend(region_params(file));
        items.add(file, false);
        // The `From` impls, from the library and the user's file, chosen by the argument.
        items.index_from(&LIBRARY);
        items.index_from(file);
        items
    }

    /// Indexes the `From` impls of a file by target type and argument kind, so a call to
    /// `T::from(x)` can pick the one that fits `x` (6.4). Nothing else reads these impls.
    fn index_from(&mut self, file: &File) {
        for item in &file.items {
            let ItemKind::Impl(i) = &item.kind else {
                continue;
            };
            let Some(t) = &i.trait_ else { continue };
            let Some(last) = t.segments.last() else {
                continue;
            };
            if last.name.name != "From" {
                continue;
            }
            let scope = self.impl_scope(i);
            let target = scope.self_ty.clone().unwrap_or(Ty::Unknown);
            let Some(target_key) = type_key(&target) else {
                continue;
            };
            for sub in &i.items {
                let ItemKind::Fn(f) = &sub.kind else { continue };
                if f.name.name != "from" {
                    continue;
                }
                let mut inner = self.scope(&[&i.generics, &f.generics], scope.self_ty.clone());
                inner.self_ty = scope.self_ty.clone();
                let sig = Rc::new(self.sig(f, &inner, Some(&target_key), true));
                if sig.params.len() == 1 {
                    self.from_impls
                        .entry(target_key.clone())
                        .or_default()
                        .push(sig);
                }
            }
        }
    }

    /// The `From` impls of a target type whose argument type fits the type of a value. Their
    /// own type and region parameters match anything (6.4).
    pub fn from_fits(&self, target: &str, arg: &Ty) -> Vec<Rc<Sig>> {
        let Some(impls) = self.from_impls.get(target) else {
            return Vec::new();
        };
        impls
            .iter()
            .filter(|s| fits(&s.params[0], arg, &s.type_params))
            .cloned()
            .collect()
    }

    /// Whether a target type has any `From` impl indexed.
    pub fn has_from(&self, target: &str) -> bool {
        self.from_impls.contains_key(target)
    }

    /// The result type of a `From` on this target (the target itself), with its type
    /// parameters, to decide later whether it may hold a reference. Any impl serves.
    pub fn from_result(&self, target: &str) -> Option<(Vec<String>, Ty)> {
        let sig = self.from_impls.get(target)?.first()?;
        Some((sig.type_params.clone(), sig.ret.clone()))
    }

    /// The type key a `From` call names: an alias resolves to the head of the type it names,
    /// following a chain of aliases (an alias cycle, an error of 3.3, still ends the loop).
    pub fn from_target(&self, name: &str) -> String {
        let mut seen = HashSet::new();
        let mut name = name.to_string();
        while seen.insert(name.clone()) {
            let Some(ty) = self.aliases.get(&name) else {
                break;
            };
            let TypeKind::Path(p) = &ty.kind else { break };
            match p.segments.last() {
                Some(last) => name = last.name.name.clone(),
                None => break,
            }
        }
        name
    }

    /// A declaration or an import of the file hides the prelude name (2.3).
    fn hide(&mut self, file: &File) {
        let mut hidden = Vec::new();
        for item in &file.items {
            match &item.kind {
                ItemKind::Struct(s) => hidden.push(&s.name.name),
                ItemKind::Enum(e) => hidden.push(&e.name.name),
                ItemKind::Trait(t) => hidden.push(&t.name.name),
                ItemKind::TypeAlias(a) => hidden.push(&a.name.name),
                ItemKind::Fn(f) => hidden.push(&f.name.name),
                ItemKind::Use(u) => {
                    let from_std = |p: &Path| p.segments[0].name.name == "std";
                    match &u.tree {
                        UseTree::Single { path, rename } if !from_std(path) => {
                            let last = &path.segments[path.segments.len() - 1].name;
                            hidden.push(&rename.as_ref().unwrap_or(last).name);
                        }
                        UseTree::Group { prefix, entries } if !from_std(prefix) => {
                            for (name, rename) in entries {
                                hidden.push(&rename.as_ref().unwrap_or(name).name);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        for name in hidden {
            self.adts.remove(name);
            self.fns.remove(name);
            self.roles.remove(name);
            self.variants.retain(|v, e| v != name && e != name);
            self.methods.retain(|(owner, _), _| owner != name);
        }
    }

    /// In the prelude every written receiver is a contract, as in an exported method.
    fn add(&mut self, file: &File, exported: bool) {
        for item in &file.items {
            match &item.kind {
                ItemKind::TypeAlias(a) if a.generics.is_empty() => {
                    self.aliases.insert(a.name.name.clone(), a.ty.clone());
                }
                ItemKind::Trait(t) => {
                    let copy = t.supertraits.iter().any(|b| mentions(b, "Copy"));
                    self.copy_traits.insert(t.name.name.clone(), copy);
                    self.add_trait(t);
                }
                ItemKind::Const(c) => {
                    self.consts.extend(c.name.iter().map(|n| n.name.clone()));
                }
                ItemKind::Static(s) => {
                    self.consts.insert(s.name.name.clone());
                }
                // The shell of each type comes first, so that fields may name any type.
                ItemKind::Struct(s) => self.shell(&s.name.name, &s.generics, s.movability),
                ItemKind::Enum(e) => self.shell(&e.name.name, &e.generics, e.movability),
                _ => {}
            }
        }
        for item in &file.items {
            match &item.kind {
                ItemKind::Struct(s) => {
                    let scope = self.scope(&[&s.generics], None);
                    let fields = s
                        .fields
                        .iter()
                        .map(|f| (f.name.name.clone(), self.field_ty(&f.ty, &scope)))
                        .collect();
                    self.set_fields(&s.name.name, fields);
                }
                ItemKind::Enum(e) => {
                    let scope = self.scope(&[&e.generics], None);
                    let mut fields = Vec::new();
                    for v in &e.variants {
                        let variant = &v.name.name;
                        self.variants.insert(variant.clone(), e.name.name.clone());
                        match &v.data {
                            VariantData::Tuple(ts) => {
                                for (i, t) in ts.iter().enumerate() {
                                    fields
                                        .push((format!("{variant}.{i}"), self.field_ty(t, &scope)));
                                }
                            }
                            VariantData::Struct(fs) => {
                                for f in fs {
                                    let name = format!("{variant}.{}", f.name.name);
                                    fields.push((name, self.field_ty(&f.ty, &scope)));
                                }
                            }
                            VariantData::Unit | VariantData::Discriminant(_) => {}
                        }
                    }
                    self.set_fields(&e.name.name, fields);
                }
                ItemKind::Fn(f) => {
                    let scope = self.scope(&[&f.generics], None);
                    let sig = self.sig(f, &scope, None, false);
                    self.fns.insert(f.name.name.clone(), Rc::new(sig));
                }
                ItemKind::Impl(i) => self.add_impl(i, exported),
                _ => {}
            }
        }
    }

    fn shell(&mut self, name: &str, generics: &[GenericEntry], movability: Movability) {
        let roles = self.roles.get(name).cloned().unwrap_or_default();
        let names = param_names(generics).into_iter();
        let adt = Adt {
            params: names
                .enumerate()
                .map(|(i, n)| (n, roles.get(i) == Some(&true)))
                .collect(),
            movability,
            has_drop: false,
            fields: Vec::new(),
        };
        self.adts.insert(name.to_string(), adt);
    }

    fn set_fields(&mut self, name: &str, fields: Vec<(String, Ty)>) {
        if let Some(adt) = self.adts.get_mut(name) {
            adt.fields = fields;
        }
    }

    fn add_impl(&mut self, i: &ImplDecl, exported: bool) {
        let scope = self.impl_scope(i);
        let self_ty = scope.self_ty.clone().unwrap_or(Ty::Unknown);
        let key = type_key(&self_ty);
        if let Some(t) = &i.trait_
            && t.segments.last().is_some_and(|s| s.name.name == "Drop")
            && let Ty::Adt { name, .. } = &self_ty
            && let Some(adt) = self.adts.get_mut(name)
        {
            adt.has_drop = true;
        }
        // Which trait each type implements, so a method inherited as a trait default
        // resolves on the concrete type.
        if let Some(t) = &i.trait_
            && let Some(last) = t.segments.last()
            && let Some(key) = &key
        {
            self.impls_trait
                .entry(key.clone())
                .or_default()
                .push(last.name.name.clone());
        }
        for item in &i.items {
            let ItemKind::Fn(f) = &item.kind else {
                continue;
            };
            let name = f.name.name.clone();
            let Some(key) = &key else {
                self.loose_methods.insert(name);
                continue;
            };
            let mut inner = self.scope(&[&i.generics, &f.generics], scope.self_ty.clone());
            inner.self_ty = scope.self_ty.clone();
            // A trait or an exported method states its receiver; the rest infer it (6.3).
            let fixed = exported || i.trait_.is_some() || item.vis == Visibility::Pub;
            let sig = Rc::new(self.sig(f, &inner, Some(key), fixed));
            self.methods
                .entry((key.clone(), name))
                .and_modify(|m| *m = None)
                .or_insert(Some(sig));
        }
    }

    /// The scope of an `impl` header, with the type of `self`.
    pub fn impl_scope(&self, i: &ImplDecl) -> Scope {
        let mut scope = self.scope(&[&i.generics], None);
        scope.self_ty = Some(self.ty(&i.ty, &scope));
        scope
    }

    pub fn scope(&self, generics: &[&[GenericEntry]], self_ty: Option<Ty>) -> Scope {
        let mut params: HashMap<String, Option<bool>> = HashMap::new();
        let mut reqs: HashMap<String, Vec<String>> = HashMap::new();
        let mut written: Vec<(String, &Type)> = Vec::new();
        for g in generics.iter().flat_map(|g| g.iter()) {
            let (names, bounds): (Vec<&Ident>, _) = match g {
                GenericEntry::Param { name, bounds, .. } => (vec![name], bounds),
                GenericEntry::Group { names, bounds } => (names.iter().collect(), bounds),
                GenericEntry::Requirement { ty, bounds } => match &ty.kind {
                    TypeKind::Path(p) if p.segments.len() == 1 => {
                        (vec![&p.segments[0].name], bounds)
                    }
                    _ => continue,
                },
            };
            let copy = self.bounds_imply_copy(bounds);
            let traits = trait_names(bounds);
            let signature = fn_signature(bounds);
            for n in names {
                written.extend(signature.map(|t| (n.name.clone(), t)));
                let old = params.get(&n.name).copied().unwrap_or(Some(false));
                let both = match (old, copy) {
                    (Some(true), _) | (_, Some(true)) => Some(true),
                    (Some(false), Some(false)) => Some(false),
                    _ => None,
                };
                params.insert(n.name.clone(), both);
                reqs.entry(n.name.clone())
                    .or_default()
                    .extend(traits.iter().cloned());
            }
        }
        let mut scope = Scope {
            params,
            reqs,
            fns: HashMap::new(),
            self_ty,
        };
        for (n, t) in written {
            let ty = self.ty(t, &scope);
            scope.fns.insert(n, ty);
        }
        scope
    }

    /// The scope of a default method's body in a trait: `Self` is a parameter whose
    /// requirement is the trait itself, so a call on `self` resolves through it.
    pub fn trait_scope(&self, t: &TraitDecl, method: &[GenericEntry]) -> Scope {
        let copy = self.bounds_imply_copy(&t.supertraits);
        let self_ty = Ty::Param {
            name: "Self".to_string(),
            copy,
        };
        let mut scope = self.scope(&[&t.generics, method], Some(self_ty));
        scope.params.insert("Self".to_string(), copy);
        scope
            .reqs
            .insert("Self".to_string(), vec![t.name.name.clone()]);
        scope
    }

    /// Records the signatures of a trait's methods, with `Self` as the subject, and its
    /// direct supertraits.
    fn add_trait(&mut self, t: &TraitDecl) {
        let name = t.name.name.clone();
        self.supertraits
            .insert(name.clone(), trait_names(&t.supertraits));
        let copy = self.bounds_imply_copy(&t.supertraits);
        let self_ty = Ty::Param {
            name: "Self".to_string(),
            copy,
        };
        for item in &t.items {
            let ItemKind::Fn(f) = &item.kind else {
                continue;
            };
            let mut inner = self.scope(&[&t.generics, &f.generics], Some(self_ty.clone()));
            inner.params.insert("Self".to_string(), copy);
            let sig = Rc::new(self.sig(f, &inner, Some(&name), true));
            self.trait_methods
                .insert((name.clone(), f.name.name.clone()), sig);
        }
    }

    fn bounds_imply_copy(&self, bounds: &[Bound]) -> Option<bool> {
        let mut known = Some(false);
        for b in bounds {
            if mentions(b, "Copy") {
                return Some(true);
            }
            let name = match b {
                Bound::Trait { path, .. } if path.segments.len() == 1 => {
                    path.segments[0].name.name.as_str()
                }
                _ => "",
            };
            match self.copy_traits.get(name) {
                Some(true) => return Some(true),
                Some(false) => {}
                // The traits of the prelude that this stage knows not to imply Copy.
                None if is_plain_trait(name) => {}
                None => known = None,
            }
        }
        known
    }

    /// Builds the signature of a function, naming its regions as 6.4 says.
    pub fn sig(&self, f: &FnDecl, scope: &Scope, owner: Option<&str>, fixed: bool) -> Sig {
        let mut receiver = None;
        let mut params = Vec::new();
        let mut inputs = Vec::new();
        for p in &f.params {
            match p {
                Param::Receiver(r, _) => {
                    let mode = match r {
                        Receiver::Move => SelfMode::Take,
                        Receiver::Mut => SelfMode::Write,
                        Receiver::Inferred if fixed => SelfMode::Read,
                        Receiver::Inferred => SelfMode::Inferred,
                    };
                    receiver = Some((mode, scope.self_ty.clone().unwrap_or(Ty::Unknown)));
                }
                Param::Typed { ty, .. } => {
                    let mut own = Vec::new();
                    let t = self.ty(ty, scope).map_regions(&mut |r| {
                        let r = match r {
                            Region::Erased => {
                                Region::Named(format!("'{}", inputs.len() + own.len()))
                            }
                            // The default region of a `dyn` is no candidate (6.7).
                            Region::Default => return Region::Default,
                            r => r.clone(),
                        };
                        own.push(r.clone());
                        r
                    });
                    if !ruled_out(&t, f.ret.as_ref().map(|r| self.ty(r, scope))) {
                        inputs.extend(own);
                    } else {
                        // Keeps the numbering of the regions apart.
                        inputs.extend(own.iter().map(|_| Region::Erased));
                    }
                    params.push(t.with_dyn_regions(&Region::Static));
                }
            }
        }
        inputs.retain(|r| *r != Region::Erased);
        let source = match &receiver {
            Some((SelfMode::Take, _)) => Region::Erased,
            Some(_) => Region::Named("self".to_string()),
            None => match inputs.as_slice() {
                [one] => one.clone(),
                _ => Region::Erased,
            },
        };
        let ret = match &f.ret {
            None => Ty::Scalar,
            Some(t) => self.ty(t, scope).map_regions(&mut |r| match r {
                Region::Erased => source.clone(),
                r => r.clone(),
            }),
        };
        let ret = ret.with_dyn_regions(&Region::Static);
        // The function's own signature as written, for the value form (no receiver).
        let value_text = receiver.is_none().then(|| written_sig(f)).flatten();
        Sig {
            name: f.name.name.clone(),
            owner: owner.map(str::to_string),
            type_params: scope.params.keys().cloned().collect(),
            receiver,
            params,
            ret,
            fn_reqs: scope.fns.clone(),
            value_text,
        }
    }

    fn field_ty(&self, ty: &Type, scope: &Scope) -> Ty {
        self.ty(ty, scope).with_dyn_regions(&Region::Static)
    }

    /// A function pointer type `fn(A) -> R`. Like `Items::sig`, only the regions of the
    /// parameters are quantified; an untagged `&` in the result takes the single candidate
    /// among the inputs (6.4, 6.7). A region inside a nested function type is no candidate,
    /// because that type is lowered first and names its own regions.
    fn fn_type(&self, params: &[Type], ret: Option<&Type>, scope: &Scope) -> Ty {
        let raw_ret = ret.map(|r| self.ty(r, scope));
        // The written text, from the AST, before the regions are named.
        let text = {
            let ps: Option<Vec<String>> = params.iter().map(written).collect();
            ps.and_then(|ps| {
                let r = match ret {
                    Some(r) => format!(" -> {}", written(r)?),
                    None => String::new(),
                };
                Some(format!("fn({}){r}", ps.join(", ")))
            })
        };
        let mut inputs: Vec<Region> = Vec::new();
        let mut lowered = Vec::new();
        for p in params {
            let mut own = Vec::new();
            let t = self.ty(p, scope).map_regions(&mut |r| match r {
                Region::Erased => {
                    let r = Region::Bound(inputs.len() + own.len());
                    own.push(r.clone());
                    r
                }
                // A `dyn` without a tag is no candidate (6.7).
                Region::Default => Region::Default,
                r => r.clone(),
            });
            if ruled_out(&t, raw_ret.clone()) {
                inputs.extend(own.iter().map(|_| Region::Erased));
            } else {
                inputs.extend(own);
            }
            lowered.push(t.with_dyn_regions(&Region::Static));
        }
        inputs.retain(|r| *r != Region::Erased);
        let source = match inputs.as_slice() {
            [one] => one.clone(),
            _ => Region::Erased,
        };
        let ret = match ret {
            None => Ty::Scalar,
            Some(r) => self.ty(r, scope).map_regions(&mut |r| match r {
                Region::Erased => source.clone(),
                r => r.clone(),
            }),
        };
        Ty::Fn {
            params: lowered,
            ret: Box::new(ret.with_dyn_regions(&Region::Static)),
            info: Written { name: None, text },
        }
    }

    /// The model of a written type. Regions that are not written are `Erased`.
    pub fn ty(&self, ty: &Type, scope: &Scope) -> Ty {
        match &ty.kind {
            TypeKind::Void | TypeKind::RawPtr { .. } => Ty::Scalar,
            TypeKind::Infer | TypeKind::Opaque(_) => Ty::Unknown,
            TypeKind::Dyn { region, .. } => Ty::Dyn(match region {
                None => Region::Default,
                Some(r) => named_region(&r.name),
            }),
            TypeKind::Fn { params, ret } => self.fn_type(params, ret.as_deref(), scope),
            TypeKind::Ref {
                region,
                mutable,
                ty,
            } => {
                let region = match region {
                    None => Region::Erased,
                    Some(r) => named_region(&r.name),
                };
                Ty::reference(region, *mutable, self.ty(ty, scope))
            }
            TypeKind::Array { elem, .. } => Ty::Array(Box::new(self.ty(elem, scope))),
            TypeKind::Slice(t) => Ty::Slice(Box::new(self.ty(t, scope))),
            TypeKind::Tuple(ts) => Ty::Tuple(ts.iter().map(|t| self.ty(t, scope)).collect()),
            TypeKind::Path(p) => {
                let [seg] = p.segments.as_slice() else {
                    return Ty::Unknown;
                };
                let name = seg.name.name.as_str();
                if let Some(copy) = scope.params.get(name) {
                    return Ty::Param {
                        name: name.to_string(),
                        copy: *copy,
                    };
                }
                match name {
                    "Self" => return scope.self_ty.clone().unwrap_or(Ty::Unknown),
                    "str" => return Ty::Str,
                    "never" => return Ty::Never,
                    "bool" | "char" | "void" | "i8" | "i16" | "i32" | "i64" | "isize" | "u8"
                    | "u16" | "u32" | "u64" | "usize" | "f32" | "f64" => return Ty::Scalar,
                    _ => {}
                }
                if let Some(target) = self.aliases.get(name) {
                    return self.ty(target, scope);
                }
                self.adt_ty(name, seg.args.as_deref().unwrap_or(&[]), scope)
            }
        }
    }

    fn adt_ty(&self, name: &str, written: &[GenericArg], scope: &Scope) -> Ty {
        let Some(adt) = self.adts.get(name) else {
            return Ty::Unknown;
        };
        let count = adt.params.iter().filter(|(_, region)| *region).count();
        let mut regions = Vec::new();
        let mut args = Vec::new();
        for (i, arg) in written.iter().enumerate() {
            match arg {
                GenericArg::Rest(_) => regions = vec![Region::Erased; count],
                GenericArg::Type(t) => match &t.kind {
                    TypeKind::Infer => regions.push(Region::Erased),
                    TypeKind::Path(p)
                        if regions.len() < count && adt.params.get(i).is_some_and(|p| p.1) =>
                    {
                        regions.push(named_region(&p.segments[0].name.name));
                    }
                    _ => args.push(self.ty(t, scope)),
                },
                GenericArg::Const(_) => args.push(Ty::Scalar),
            }
        }
        regions.resize(count, Region::Erased);
        args.resize(adt.params.len() - count, Ty::Unknown);
        Ty::Adt {
            name: name.to_string(),
            regions,
            args,
        }
    }

    /// The type of a field, with the arguments of the type put in.
    pub fn field(&self, ty: &Ty, field: &str) -> Option<Ty> {
        match ty {
            Ty::Tuple(ts) | Ty::Closure(ts) => ts.get(field.parse::<usize>().ok()?).cloned(),
            Ty::Adt {
                name,
                regions,
                args,
            } => {
                let adt = self.adts.get(name)?;
                let (_, t) = adt.fields.iter().find(|(n, _)| n == field)?;
                Some(t.subst(&adt.type_args(args), &adt.region_args(regions)))
            }
            _ => None,
        }
    }

    /// The method or associated function `name` of a type, by its key.
    pub fn method(&self, key: &str, name: &str) -> Lookup {
        if self.loose_methods.contains(name) {
            return Lookup::Unclear;
        }
        match self.methods.get(&(key.to_string(), name.to_string())) {
            Some(Some(sig)) => Lookup::Found(sig.clone()),
            Some(None) => Lookup::Unclear,
            None => Lookup::Missing,
        }
    }

    /// A method a concrete type inherits as a trait default, when its impl does not write
    /// it. `None` when none, or more than one trait, provides it; an own method wins before
    /// this is ever asked.
    pub fn inherited_method(&self, key: &str, name: &str) -> Option<Rc<Sig>> {
        let mut traits: Vec<String> = Vec::new();
        let mut queue: Vec<String> = self.impls_trait.get(key).cloned().unwrap_or_default();
        while let Some(t) = queue.pop() {
            if traits.contains(&t) {
                continue;
            }
            if let Some(sup) = self.supertraits.get(&t) {
                queue.extend(sup.iter().cloned());
            }
            traits.push(t);
        }
        let mut found: Option<Rc<Sig>> = None;
        for t in &traits {
            if let Some(sig) = self.trait_methods.get(&(t.clone(), name.to_string())) {
                if found.is_some() {
                    return None;
                }
                found = Some(sig.clone());
            }
        }
        found
    }

    /// Whether a type is Copy (6.1), or `None` when the model cannot tell.
    pub fn is_copy(&self, ty: &Ty) -> Option<bool> {
        self.copy(ty, &mut Vec::new())
    }

    fn copy(&self, ty: &Ty, open: &mut Vec<String>) -> Option<bool> {
        match ty {
            Ty::Unknown | Ty::Var(_) | Ty::Str | Ty::Slice(_) | Ty::Dyn(_) => None,
            Ty::Never | Ty::Scalar | Ty::Fn { .. } => Some(true),
            Ty::Ref { mutable, .. } => Some(!mutable),
            Ty::Tuple(ts) | Ty::Closure(ts) => self.all_copy(ts.iter(), open),
            Ty::Array(t) => self.copy(t, open),
            Ty::Param { copy, .. } => *copy,
            Ty::Adt { name, args, .. } => {
                let adt = self.adts.get(name)?;
                match adt.movability {
                    _ if adt.has_drop => Some(false),
                    Movability::Move => Some(false),
                    Movability::Copy => self.all_copy(args.iter(), open),
                    // A type inside itself does not change the answer of the others.
                    Movability::Inferred if open.contains(name) => Some(true),
                    Movability::Inferred => {
                        open.push(name.clone());
                        let map = adt.type_args(args);
                        let fields: Vec<Ty> = adt
                            .fields
                            .iter()
                            .map(|(_, t)| t.subst(&map, &HashMap::new()))
                            .collect();
                        let all = self.all_copy(fields.iter(), open);
                        open.pop();
                        all
                    }
                }
            }
        }
    }

    fn all_copy<'a>(
        &self,
        parts: impl Iterator<Item = &'a Ty>,
        open: &mut Vec<String>,
    ) -> Option<bool> {
        let mut all = Some(true);
        for p in parts {
            match self.copy(p, open) {
                Some(false) => return Some(false),
                None => all = None,
                Some(true) => {}
            }
        }
        all
    }
}

pub enum Lookup {
    Found(Rc<Sig>),
    /// More than one candidate, or one the model cannot rule out.
    Unclear,
    Missing,
}

/// The name under which the methods of a type are kept.
pub fn type_key(ty: &Ty) -> Option<String> {
    match ty {
        Ty::Adt { name, .. } => Some(name.clone()),
        Ty::Str => Some("str".to_string()),
        Ty::Slice(_) => Some("[]".to_string()),
        _ => None,
    }
}

/// Whether a value of type `arg` fits a `From` impl's argument type `param`, where the
/// impl's own type and region parameters match anything (6.4). The full type is compared, so
/// `&str` and `&mut str` are told apart. Two scalars are not (the model has one `Scalar`),
/// so `P<_, i32>` and `P<_, bool>` both fit a scalar argument.
fn fits(param: &Ty, arg: &Ty, wildcards: &[String]) -> bool {
    match (param, arg) {
        // A parameter of the impl stands for any type.
        (Ty::Param { name, .. }, _) if wildcards.contains(name) => true,
        // An argument not known yet may become anything.
        (_, Ty::Unknown | Ty::Var(_)) => true,
        (
            Ty::Ref {
                mutable: m1, to: a, ..
            },
            Ty::Ref {
                mutable: m2, to: b, ..
            },
        ) => m1 == m2 && fits(a, b, wildcards),
        (
            Ty::Adt {
                name: n1, args: a, ..
            },
            Ty::Adt {
                name: n2, args: b, ..
            },
        ) => n1 == n2 && a.len() == b.len() && a.iter().zip(b).all(|(a, b)| fits(a, b, wildcards)),
        (Ty::Tuple(a), Ty::Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| fits(a, b, wildcards))
        }
        (Ty::Array(a), Ty::Array(b)) | (Ty::Slice(a), Ty::Slice(b)) => fits(a, b, wildcards),
        (Ty::Scalar, Ty::Scalar) | (Ty::Str, Ty::Str) => true,
        _ => param == arg,
    }
}

fn named_region(name: &str) -> Region {
    match name {
        "static" => Region::Static,
        n => Region::Named(n.to_string()),
    }
}

/// The closed table of 6.4, for a signature that `sources` has accepted.
fn ruled_out(input: &Ty, ret: Option<Ty>) -> bool {
    match (input, ret) {
        (Ty::Ref { to: a, .. }, Some(Ty::Ref { to: b, .. })) => {
            **a == Ty::Scalar && *b != Ty::Scalar
        }
        _ => false,
    }
}

fn mentions(bound: &Bound, name: &str) -> bool {
    match bound {
        Bound::Trait { path, .. } => path.segments.last().is_some_and(|s| s.name.name == name),
        Bound::Group { bounds, .. } => bounds.iter().any(|b| mentions(b, name)),
    }
}

/// A function's signature as the program writes it, as a function pointer type.
fn written_sig(f: &FnDecl) -> Option<String> {
    let mut ps = Vec::new();
    for p in &f.params {
        match p {
            Param::Typed { ty, .. } => ps.push(written(ty)?),
            Param::Receiver(..) => return None,
        }
    }
    let ret = match &f.ret {
        Some(t) => format!(" -> {}", written(t)?),
        None => String::new(),
    };
    Some(format!("fn({}){ret}", ps.join(", ")))
}

/// The single-segment trait names a list of bounds names.
fn trait_names(bounds: &[Bound]) -> Vec<String> {
    let mut out = Vec::new();
    for b in bounds {
        match b {
            Bound::Trait { path, .. } if path.segments.len() == 1 => {
                out.push(path.segments[0].name.name.clone());
            }
            Bound::Group { bounds, .. } => out.extend(trait_names(bounds)),
            _ => {}
        }
    }
    out
}

/// The function type that a requirement on `Fn`, `FnMut` or `FnOnce` names.
fn fn_signature(bounds: &[Bound]) -> Option<&Type> {
    bounds.iter().find_map(|b| match b {
        Bound::Group { bounds, .. } => fn_signature(bounds),
        Bound::Trait { path, .. } => match path.segments.as_slice() {
            [s] if matches!(s.name.name.as_str(), "Fn" | "FnMut" | "FnOnce") => {
                match s.args.as_deref() {
                    Some([GenericArg::Type(t)]) => Some(t),
                    _ => None,
                }
            }
            _ => None,
        },
    })
}

fn is_plain_trait(name: &str) -> bool {
    matches!(
        name,
        "Clone"
            | "Display"
            | "Debug"
            | "Equal"
            | "Order"
            | "Hash"
            | "Default"
            | "Iterator"
            | "Iterable"
            | "Fn"
            | "FnMut"
            | "FnOnce"
            | "Send"
            | "Share"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy_of(src: &str, name: &str) -> Option<bool> {
        let parsed = crate::parse(src).expect("the test source parses");
        let items = Items::collect(&parsed.file);
        items.is_copy(&items.adt_ty(name, &[], &Scope::default()))
    }

    /// Writes a type with its regions, for the function-pointer tests.
    fn show(t: &Ty) -> String {
        let reg = |r: &Region| match r {
            Region::Named(n) => n.clone(),
            Region::Bound(i) => format!("'f{i}"),
            Region::Static => "static".to_string(),
            Region::Erased => "_".to_string(),
            _ => "?".to_string(),
        };
        match t {
            Ty::Str => "str".to_string(),
            Ty::Scalar => "i32".to_string(),
            Ty::Ref {
                region,
                mutable,
                to,
            } => format!(
                "&{}{}{}",
                reg(region),
                if *mutable { " mut " } else { " " },
                show(to)
            ),
            Ty::Fn { params, ret, .. } => {
                let ps: Vec<String> = params.iter().map(show).collect();
                let r = if **ret == Ty::Scalar {
                    " -> i32".to_string()
                } else {
                    format!(" -> {}", show(ret))
                };
                format!("fn({}){r}", ps.join(", "))
            }
            other => format!("{other:?}"),
        }
    }

    /// The stored type of the single parameter of `fn f(g: <type>) {}`.
    fn fn_param(ty: &str) -> Ty {
        let src = format!("fn f<r1>(g: {ty}) {{}}\n");
        let parsed = crate::parse(&src).expect("parses");
        let items = Items::collect(&parsed.file);
        items.fns["f"].params[0].clone()
    }

    #[test]
    fn a_function_type_keeps_its_signature() {
        assert_eq!(
            show(&fn_param("fn(&str) -> &str")),
            "fn(&'f0 str) -> &'f0 str"
        );
        assert_eq!(
            show(&fn_param("fn(&str, i32) -> &str")),
            "fn(&'f0 str, i32) -> &'f0 str"
        );
        assert_eq!(
            show(&fn_param("fn(&str) -> &static str")),
            "fn(&'f0 str) -> &static str"
        );
        assert_eq!(
            show(&fn_param("fn(&r1 str) -> &r1 str")),
            "fn(&r1 str) -> &r1 str"
        );
        assert_eq!(
            show(&fn_param("fn(fn(&str) -> &str) -> i32")),
            "fn(fn(&'f0 str) -> &'f0 str) -> i32"
        );
    }

    #[test]
    fn a_struct_of_copy_parts_is_copy() {
        assert_eq!(copy_of("struct P { x: i32, y: f64 }\n", "P"), Some(true));
        assert_eq!(copy_of("struct P { x: String }\n", "P"), Some(false));
        assert_eq!(copy_of("move struct P { x: i32 }\n", "P"), Some(false));
        assert_eq!(copy_of("struct P<r1> { x: &r1 str }\n", "P"), Some(true));
        assert_eq!(
            copy_of("struct P<r1> { x: &r1 mut i32 }\n", "P"),
            Some(false)
        );
    }

    #[test]
    fn an_enum_follows_its_payloads() {
        assert_eq!(copy_of("enum E { A(i32), B }\n", "E"), Some(true));
        assert_eq!(
            copy_of("enum E { A(i32), B { s: String } }\n", "E"),
            Some(false)
        );
        assert_eq!(copy_of("enum T { Leaf, Node(Box<T>) }\n", "T"), Some(false));
    }

    #[test]
    fn a_type_with_drop_is_never_copy() {
        let src = "struct G { n: i32 }\nimpl Drop on G { fn drop(mut self) {} }\n";
        assert_eq!(copy_of(src, "G"), Some(false));
    }

    #[test]
    fn a_part_that_is_not_known_leaves_the_answer_open() {
        assert_eq!(copy_of("struct P { x: Mystery }\n", "P"), None);
        assert_eq!(
            copy_of("struct P { x: Mystery, y: String }\n", "P"),
            Some(false)
        );
    }

    #[test]
    fn a_declaration_of_the_file_hides_the_prelude() {
        assert_eq!(copy_of("struct Vec { n: i32 }\n", "Vec"), Some(true));
    }
}
