//! The declarations of a program, with full types.
//!
//! [`crate::types`] keeps the partial model of the ownership stages. This table is the one
//! that bodies are typed against (see [`crate::infer`]) and that a program runs from: every
//! type in it is exact, and a declaration that uses a part of the language that is not
//! supported yet says so instead of guessing.
//!
//! The library is read from `prelude.ofan` and `library.ofan`, and its declarations are
//! looked up like the ones of the program. Nothing here knows a library function by name.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::LazyLock;

use crate::ast::*;
use crate::diag::{Diagnostic, Span};
use crate::sources::{param_names, region_names, region_params};
use crate::types::SelfMode;

pub type AdtId = usize;
pub type FnId = usize;
pub type TraitId = usize;
pub type ImplId = usize;
pub type ConstId = usize;

/// Why a declaration or a body has no typed form.
#[derive(Debug, Clone, PartialEq)]
pub enum Stop {
    /// The program is wrong.
    Error(Diagnostic),
    /// The program uses something that is not implemented yet.
    Unsupported(Span, String),
}

pub type Res<T> = Result<T, Stop>;

pub fn unsupported<T>(span: Span, what: impl Into<String>) -> Res<T> {
    Err(Stop::Unsupported(span, what.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntTy {
    I8,
    I16,
    I32,
    I64,
    Isize,
    U8,
    U16,
    U32,
    U64,
    Usize,
}

pub const INTS: [IntTy; 10] = [
    IntTy::I8,
    IntTy::I16,
    IntTy::I32,
    IntTy::I64,
    IntTy::Isize,
    IntTy::U8,
    IntTy::U16,
    IntTy::U32,
    IntTy::U64,
    IntTy::Usize,
];

impl IntTy {
    pub fn name(self) -> &'static str {
        match self {
            IntTy::I8 => "i8",
            IntTy::I16 => "i16",
            IntTy::I32 => "i32",
            IntTy::I64 => "i64",
            IntTy::Isize => "isize",
            IntTy::U8 => "u8",
            IntTy::U16 => "u16",
            IntTy::U32 => "u32",
            IntTy::U64 => "u64",
            IntTy::Usize => "usize",
        }
    }

    pub fn from_name(name: &str) -> Option<IntTy> {
        INTS.into_iter().find(|i| i.name() == name)
    }

    pub fn signed(self) -> bool {
        self.name().starts_with('i')
    }

    /// `isize` and `usize` have 64 bits: programs run on a 64-bit target.
    pub fn bits(self) -> u32 {
        match self {
            IntTy::I8 | IntTy::U8 => 8,
            IntTy::I16 | IntTy::U16 => 16,
            IntTy::I32 | IntTy::U32 => 32,
            _ => 64,
        }
    }

    pub fn min(self) -> i128 {
        if self.signed() {
            -(1 << (self.bits() - 1))
        } else {
            0
        }
    }

    pub fn max(self) -> i128 {
        let bits = self.bits() - u32::from(self.signed());
        (1 << bits) - 1
    }

    pub fn holds(self, n: i128) -> bool {
        (self.min()..=self.max()).contains(&n)
    }

    /// Keeps the low bits of a value (4.3).
    pub fn wrap(self, n: i128) -> i128 {
        let low = n & ((1 << self.bits()) - 1);
        if low > self.max() {
            low - (1 << self.bits())
        } else {
            low
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ty {
    /// An inference variable of the body being typed.
    Var(u32),
    /// `_` in a written type.
    Infer,
    Int(IntTy),
    F32,
    F64,
    Bool,
    Char,
    Void,
    Never,
    Str,
    /// The value of a format literal.
    Format,
    Ref(bool, Rc<Ty>),
    Tuple(Rc<[Ty]>),
    /// An array, by its element and its length: a `Len` or a parameter.
    Array(Rc<Ty>, Rc<Ty>),
    Len(u64),
    Slice(Rc<Ty>),
    Adt(AdtId, Rc<[Ty]>),
    /// A type or length parameter, by its place in the generics of its item.
    Param(u32, Rc<str>),
    /// An associated type whose subject is not known yet, or is a parameter.
    Proj(Rc<Ty>, Rc<str>),
    /// A function pointer type `fn(A, B) -> R`: its parameters and its result.
    Fn(Rc<[Ty]>, Rc<Ty>),
}

impl Ty {
    pub fn reference(mutable: bool, to: Ty) -> Ty {
        Ty::Ref(mutable, Rc::new(to))
    }

    pub fn tuple(ts: Vec<Ty>) -> Ty {
        Ty::Tuple(ts.into())
    }

    /// Rebuilds the type with every part passed through `f`, from the inside out.
    pub fn map(&self, f: &mut impl FnMut(Ty) -> Ty) -> Ty {
        let t = match self {
            Ty::Ref(m, t) => Ty::Ref(*m, Rc::new(t.map(f))),
            Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(|t| t.map(f)).collect()),
            Ty::Array(t, n) => Ty::Array(Rc::new(t.map(f)), Rc::new(n.map(f))),
            Ty::Slice(t) => Ty::Slice(Rc::new(t.map(f))),
            Ty::Adt(id, ts) => Ty::Adt(*id, ts.iter().map(|t| t.map(f)).collect()),
            Ty::Proj(t, n) => Ty::Proj(Rc::new(t.map(f)), n.clone()),
            Ty::Fn(ps, r) => Ty::Fn(ps.iter().map(|t| t.map(f)).collect(), Rc::new(r.map(f))),
            t => t.clone(),
        };
        f(t)
    }

    pub fn any(&self, f: &mut impl FnMut(&Ty) -> bool) -> bool {
        f(self)
            || match self {
                Ty::Ref(_, t) | Ty::Slice(t) | Ty::Proj(t, _) => t.any(f),
                Ty::Tuple(ts) | Ty::Adt(_, ts) => ts.iter().any(|t| t.any(f)),
                Ty::Array(t, n) => t.any(f) || n.any(f),
                Ty::Fn(ps, r) => ps.iter().any(|t| t.any(f)) || r.any(f),
                _ => false,
            }
    }

    /// Puts arguments in the place of parameters.
    pub fn subst(&self, args: &[Ty]) -> Ty {
        if args.is_empty() {
            return self.clone();
        }
        self.map(&mut |t| match &t {
            Ty::Param(i, _) => args.get(*i as usize).cloned().unwrap_or(t),
            _ => t,
        })
    }

    pub fn is_generic(&self) -> bool {
        self.any(&mut |t| matches!(t, Ty::Param(..) | Ty::Proj(..)))
    }

    /// The type behind every reference.
    pub fn peeled(&self) -> &Ty {
        let mut t = self;
        while let Ty::Ref(_, to) = t {
            t = to;
        }
        t
    }
}

#[derive(Debug, Clone)]
pub struct Variant {
    pub name: String,
    pub fields: Vec<(String, Ty)>,
    pub form: Form,
    pub discriminant: i128,
}

/// How a variant or a struct is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Unit,
    Tuple,
    Named,
}

#[derive(Debug)]
pub struct Adt {
    pub name: String,
    pub params: Vec<String>,
    /// A struct has one variant, with its own name.
    pub variants: Vec<Variant>,
    pub is_enum: bool,
    pub movability: Movability,
    pub drop: Option<FnId>,
    pub derives: HashSet<String>,
    /// The integer type of the discriminants (3.4).
    pub tag: String,
    /// The variant marked `@default`.
    pub default: Option<usize>,
    pub library: bool,
    /// Set when a field has a type that is not supported yet.
    pub unsupported: Option<Stop>,
}

/// A requirement `ty needs Trait<args> with ...`.
#[derive(Debug, Clone)]
pub struct Need {
    pub ty: Ty,
    pub trait_: TraitId,
    /// The arguments of the trait, without `Self`.
    pub args: Vec<Ty>,
    pub assoc: Vec<(Rc<str>, Ty)>,
}

impl Need {
    pub fn subst(&self, args: &[Ty]) -> Need {
        Need {
            ty: self.ty.subst(args),
            trait_: self.trait_,
            args: self.args.iter().map(|t| t.subst(args)).collect(),
            assoc: self
                .assoc
                .iter()
                .map(|(n, t)| (n.clone(), t.subst(args)))
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Sig {
    pub receiver: Option<SelfMode>,
    pub params: Vec<Ty>,
    pub ret: Ty,
    pub needs: Vec<Need>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    None,
    Impl(ImplId),
    Trait(TraitId),
}

#[derive(Debug)]
pub struct Function {
    /// The name as a message writes it: `push`, `Vec::push`.
    pub name: String,
    pub owner: Owner,
    /// The parameters of the impl or trait first, then its own.
    pub generics: Vec<Rc<str>>,
    /// How many of `generics` belong to the impl or trait.
    pub outer: usize,
    pub self_ty: Option<Ty>,
    pub sig: Res<Sig>,
    pub decl: Rc<FnDecl>,
    pub library: bool,
    /// `@track_caller`, which every function of the library behaves as (7.6).
    pub track_caller: bool,
}

impl Function {
    /// Whether the body is supplied by the machine: in the library, `{ todo() }`.
    pub fn is_native(&self) -> bool {
        let Some(body) = &self.decl.body else {
            return false;
        };
        self.library
            && body.stmts.is_empty()
            && matches!(&body.tail, Some(e) if matches!(&e.kind,
                ExprKind::Call(f, args) if args.is_empty() && matches!(&f.kind,
                    ExprKind::Path(p) if p.segments[0].name.name == "todo")))
    }
}

#[derive(Debug)]
pub struct Trait {
    pub name: String,
    /// `Self` first, then the parameters of the trait.
    pub generics: Vec<Rc<str>>,
    pub defaults: Vec<Option<Ty>>,
    pub supers: Vec<Need>,
    pub assoc: Vec<Rc<str>>,
    pub fns: HashMap<String, FnId>,
    pub library: bool,
}

#[derive(Debug)]
pub struct Impl {
    pub generics: Vec<Rc<str>>,
    pub needs: Vec<Need>,
    /// The trait and its arguments, without `Self`.
    pub trait_: Option<(TraitId, Vec<Ty>)>,
    pub ty: Ty,
    pub assoc: Vec<(Rc<str>, Ty)>,
    pub fns: HashMap<String, FnId>,
}

#[derive(Debug)]
pub struct Const {
    pub name: String,
    pub ty: Res<Option<Ty>>,
    pub value: Rc<Expr>,
    pub library: bool,
}

#[derive(Debug, Clone)]
pub enum Name {
    Adt(AdtId),
    Fn(FnId),
    Trait(TraitId),
    Const(ConstId),
    Alias(Rc<TypeAlias>),
    /// A name of the program that is not supported yet, with what it is.
    Other(Span, &'static str),
}

/// The names a written type may use.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    pub generics: Vec<Rc<str>>,
    pub regions: HashSet<String>,
    pub self_ty: Option<Ty>,
}

#[derive(Clone, Default)]
struct Names {
    all: HashMap<String, Name>,
    /// Bare variants; `None` when a name is not unique (2.3).
    variants: HashMap<String, Option<(AdtId, usize)>>,
    roles: HashMap<String, Vec<bool>>,
}

pub struct Program {
    pub adts: Vec<Adt>,
    pub fns: Vec<Function>,
    pub traits: Vec<Trait>,
    pub impls: Vec<Impl>,
    pub consts: Vec<Const>,
    /// What a name means in the program.
    names: Names,
    /// What it means inside the library, which the names of the program do not change.
    own: Names,
    /// Whether a function of the library is being typed.
    inside: Cell<bool>,
    library: bool,
    solving: RefCell<Vec<(Ty, TraitId)>>,
}

/// How a type implements a trait.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// By an impl, with the arguments of its generics.
    Impl(ImplId, Vec<Ty>),
    /// By the compiler: a derive, or the parts of the type.
    Builtin,
    /// By a bound of the item around it.
    Bound(Vec<Ty>),
}

/// The library, written in the language itself.
static LIBRARY: LazyLock<File> = LazyLock::new(library);

fn library() -> File {
    let int = include_str!("integer.ofan");
    let float = include_str!("float.ofan");
    let mut sources = vec![
        include_str!("prelude.ofan").to_string(),
        include_str!("library.ofan").to_string(),
    ];
    // The methods of the number types are written once.
    sources.extend(INTS.map(|i| int.replace("Integer", i.name())));
    let signed = include_str!("signed.ofan");
    let with_sign = INTS.into_iter().filter(|i| i.signed());
    sources.extend(with_sign.map(|i| signed.replace("Integer", i.name())));
    sources.push(conversions());
    sources.extend(["f32", "f64"].map(|f| float.replace("Number", f)));
    let mut all = File { items: Vec::new() };
    for s in &sources {
        all.items
            .extend(crate::parse(s).expect("the library parses").file.items);
    }
    all
}

/// The conversions between number types (4.3): `From` where nothing is lost on any target,
/// and `TryFrom` between every pair of integer types.
fn conversions() -> String {
    let mut out = String::new();
    let mut from = |a: &str, b: &str| {
        out.push_str(&format!(
            "impl From<{a}> on {b} {{ fn from(value: {a}) -> {b} {{ value as {b} }} }}\n"
        ));
    };
    for a in INTS {
        // What the type surely holds, and the most it can need.
        let sure = |i: IntTy| {
            if i.name().ends_with("size") {
                16
            } else {
                i.bits()
            }
        };
        for b in INTS {
            let room = sure(b) - u32::from(b.signed());
            let needed = a.bits() - u32::from(a.signed());
            if a != b && needed <= room && (b.signed() || !a.signed()) {
                from(a.name(), b.name());
            }
        }
        if a.bits() <= 16 {
            from(a.name(), "f32");
        }
        if a.bits() <= 32 {
            from(a.name(), "f64");
        }
    }
    from("f32", "f64");
    from("u8", "char");
    from("char", "u32");
    for a in INTS {
        for b in INTS.into_iter().filter(|b| *b != a) {
            let (a, b) = (a.name(), b.name());
            out.push_str(&format!(
                "impl TryFrom<{a}> on {b} with Error = OutOfRange \
                 {{ fn try_from(value: {a}) -> Checked<{b}, OutOfRange> {{ todo() }} }}\n"
            ));
        }
    }
    out
}

/// The items of a file. An item of a library module has its module before its name.
fn flat<'a>(items: &'a [Item], prefix: &str, out: &mut Vec<(String, &'a Item)>, library: bool) {
    for item in items {
        match &item.kind {
            ItemKind::Mod(m) if library => {
                flat(
                    &m.items,
                    &format!("{prefix}{}::", m.name.name),
                    out,
                    library,
                );
            }
            _ => out.push((prefix.to_string(), item)),
        }
    }
}

impl Program {
    pub fn collect(file: &File) -> Program {
        let mut p = Program {
            adts: Vec::new(),
            fns: Vec::new(),
            traits: Vec::new(),
            impls: Vec::new(),
            consts: Vec::new(),
            names: Names::default(),
            own: Names::default(),
            inside: Cell::new(false),
            library: true,
            solving: RefCell::default(),
        };
        p.add(&LIBRARY);
        p.library = false;
        p.own = p.names.clone();
        p.add(file);
        p
    }

    /// What names mean in the body that is being typed.
    fn table(&self) -> &Names {
        if self.inside.get() {
            &self.own
        } else {
            &self.names
        }
    }

    /// Types something of the library, or of the program.
    pub fn within<T>(&self, library: bool, f: impl FnOnce() -> T) -> T {
        let before = self.inside.replace(library);
        let out = f();
        self.inside.set(before);
        out
    }

    fn add(&mut self, file: &File) {
        self.names.roles.extend(region_params(file));
        if !self.library {
            self.hide(file);
        }
        // The names come first, so that a declaration may use a later one.
        let mut adts = Vec::new();
        let mut traits = Vec::new();
        let mut items = Vec::new();
        flat(&file.items, "", &mut items, self.library);
        for (prefix, item) in &items {
            let (name, what) = match &item.kind {
                ItemKind::Struct(s) => {
                    let id = self.shell(&s.name.name, &s.generics, s.movability, false);
                    adts.push((id, item));
                    (&s.name.name, Name::Adt(id))
                }
                ItemKind::Enum(e) => {
                    let id = self.shell(&e.name.name, &e.generics, e.movability, true);
                    adts.push((id, item));
                    for (i, v) in e.variants.iter().enumerate() {
                        self.names
                            .variants
                            .entry(v.name.name.clone())
                            .and_modify(|x| *x = None)
                            .or_insert(Some((id, i)));
                    }
                    (&e.name.name, Name::Adt(id))
                }
                ItemKind::Trait(t) => {
                    let mut generics: Vec<Rc<str>> = vec!["Self".into()];
                    generics.extend(param_names(&t.generics).iter().map(|n| n.as_str().into()));
                    self.traits.push(Trait {
                        name: t.name.name.clone(),
                        generics,
                        defaults: Vec::new(),
                        supers: Vec::new(),
                        assoc: t
                            .assoc
                            .iter()
                            .map(|a| a.name.name.as_str().into())
                            .collect(),
                        fns: HashMap::new(),
                        library: self.library,
                    });
                    traits.push((self.traits.len() - 1, t));
                    (&t.name.name, Name::Trait(self.traits.len() - 1))
                }
                ItemKind::TypeAlias(a) => (&a.name.name, Name::Alias(Rc::new(a.clone()))),
                ItemKind::BoundAlias(a) => {
                    (&a.name.name, Name::Other(a.name.span, "a bound alias"))
                }
                ItemKind::Static(s) => (&s.name.name, Name::Other(s.name.span, "a `static`")),
                ItemKind::Mod(m) => (&m.name.name, Name::Other(m.name.span, "an inline module")),
                _ => continue,
            };
            self.names.all.insert(format!("{prefix}{name}"), what);
        }
        for (id, t) in traits {
            self.trait_(id, t);
        }
        for (id, item) in adts {
            self.adt(id, item);
        }
        for (prefix, item) in &items {
            match &item.kind {
                ItemKind::Fn(f) => {
                    let id = self.function(f, item, Owner::None, &Scope::default(), Vec::new());
                    self.names
                        .all
                        .insert(format!("{prefix}{}", f.name.name), Name::Fn(id));
                }
                ItemKind::Const(c) => {
                    let ty = c.ty.as_ref().map(|t| self.ty(t, &Scope::default()));
                    self.consts.push(Const {
                        name: c.name.as_ref().map_or("_", |n| &n.name).to_string(),
                        ty: ty.transpose(),
                        value: Rc::new(c.value.clone()),
                        library: self.library,
                    });
                    if let Some(n) = &c.name {
                        let id = self.consts.len() - 1;
                        self.names.all.insert(n.name.clone(), Name::Const(id));
                    }
                }
                ItemKind::Impl(i) => self.impl_(i),
                ItemKind::Derive(d) => self.derive(d),
                _ => {}
            }
        }
    }

    /// A declaration or an import of the file hides a name of the prelude (2.3).
    fn hide(&mut self, file: &File) {
        // Each name with the path it comes from, for an import.
        let mut names: Vec<(&Ident, Option<Vec<&str>>)> = Vec::new();
        for item in &file.items {
            match &item.kind {
                ItemKind::Struct(s) => names.push((&s.name, None)),
                ItemKind::Enum(e) => {
                    names.push((&e.name, None));
                    names.extend(e.variants.iter().map(|v| (&v.name, None)));
                }
                ItemKind::Trait(t) => names.push((&t.name, None)),
                ItemKind::TypeAlias(a) => names.push((&a.name, None)),
                ItemKind::Fn(f) => names.push((&f.name, None)),
                ItemKind::Use(u) => match &u.tree {
                    UseTree::Single { path, rename } => {
                        let last = &path.segments[path.segments.len() - 1].name;
                        names.push((rename.as_ref().unwrap_or(last), Some(words(path))));
                    }
                    UseTree::Group { prefix, entries } => {
                        for (name, rename) in entries {
                            let mut path = words(prefix);
                            path.push(&name.name);
                            names.push((rename.as_ref().unwrap_or(name), Some(path)));
                        }
                    }
                },
                _ => {}
            }
        }
        for (name, from) in names {
            let std = from.as_ref().is_some_and(|p| is_layer(p[0]));
            if let Some(path) = from.as_ref().filter(|_| std) {
                let last = path[path.len() - 1];
                let found = self.table().all.get(&path[1..].join("::"));
                if let Some(found) = found.or(self.table().all.get(last)).cloned() {
                    self.names.all.insert(name.name.clone(), found);
                    continue;
                }
            }
            self.names.all.remove(&name.name);
            self.names.variants.remove(&name.name);
            if from.is_some() {
                let what = if std {
                    "a part of the library that does not exist yet"
                } else {
                    "an import from another file"
                };
                self.names
                    .all
                    .insert(name.name.clone(), Name::Other(name.span, what));
            }
        }
    }

    fn shell(&mut self, name: &str, g: &[GenericEntry], m: Movability, is_enum: bool) -> AdtId {
        let roles = self.names.roles.get(name).cloned().unwrap_or_default();
        let params = param_names(g).into_iter().enumerate();
        self.adts.push(Adt {
            name: name.to_string(),
            params: params
                .filter(|(i, _)| roles.get(*i) != Some(&true))
                .map(|(_, n)| n)
                .collect(),
            variants: Vec::new(),
            is_enum,
            movability: m,
            drop: None,
            derives: HashSet::new(),
            tag: "i32".to_string(),
            default: None,
            library: self.library,
            unsupported: None,
        });
        self.adts.len() - 1
    }

    fn adt(&mut self, id: AdtId, item: &Item) {
        let sc = Scope {
            generics: self.adts[id]
                .params
                .iter()
                .map(|n| n.as_str().into())
                .collect(),
            ..Scope::default()
        };
        match self.adt_variants(item, &sc) {
            Ok(v) => self.adts[id].variants = v,
            Err(e) => self.adts[id].unsupported = Some(e),
        }
        for a in item.attrs.iter().filter(|a| a.name == "layout") {
            for arg in a.args.iter().flatten() {
                if let AttrArg::Named(n, t) = arg
                    && let ("tag", AttrArg::Path(t)) = (n.name.as_str(), &**t)
                {
                    self.adts[id].tag = key(t);
                }
            }
        }
        if let ItemKind::Enum(e) = &item.kind {
            self.adts[id].default = e
                .variants
                .iter()
                .position(|v| v.attrs.iter().any(|a| a.name == "default"));
        }
    }

    fn adt_variants(&self, item: &Item, sc: &Scope) -> Res<Vec<Variant>> {
        let named = |fs: &[Field]| -> Res<Vec<(String, Ty)>> {
            fs.iter()
                .map(|f| Ok((f.name.name.clone(), self.ty(&f.ty, sc)?)))
                .collect()
        };
        match &item.kind {
            ItemKind::Struct(s) => Ok(vec![Variant {
                name: s.name.name.clone(),
                fields: named(&s.fields)?,
                form: Form::Named,
                discriminant: 0,
            }]),
            ItemKind::Enum(e) => {
                let mut next = 0;
                let mut out = Vec::new();
                for v in &e.variants {
                    let (fields, form) = match &v.data {
                        VariantData::Unit => (Vec::new(), Form::Unit),
                        VariantData::Discriminant(e) => {
                            let Some(n) = const_int(e) else {
                                return unsupported(e.span, "a computed discriminant");
                            };
                            next = n;
                            (Vec::new(), Form::Unit)
                        }
                        VariantData::Struct(fs) => (named(fs)?, Form::Named),
                        VariantData::Tuple(ts) => {
                            let ts = ts.iter().enumerate();
                            let fs: Res<Vec<_>> = ts
                                .map(|(i, t)| Ok((i.to_string(), self.ty(t, sc)?)))
                                .collect();
                            (fs?, Form::Tuple)
                        }
                    };
                    out.push(Variant {
                        name: v.name.name.clone(),
                        fields,
                        form,
                        discriminant: next,
                    });
                    next += 1;
                }
                Ok(out)
            }
            _ => Ok(Vec::new()),
        }
    }

    fn trait_(&mut self, id: TraitId, t: &TraitDecl) {
        let generics = self.traits[id].generics.clone();
        let me = Ty::Param(0, "Self".into());
        let sc = Scope {
            generics: generics.clone(),
            self_ty: Some(me.clone()),
            ..Scope::default()
        };
        let mut defaults = vec![None];
        for g in &t.generics {
            match g {
                GenericEntry::Param { default, .. } => {
                    defaults.push(default.as_ref().and_then(|d| self.ty(d, &sc).ok()));
                }
                GenericEntry::Group { names, .. } => {
                    defaults.extend(names.iter().map(|_| None));
                }
                GenericEntry::Requirement { .. } => {}
            }
        }
        self.traits[id].defaults = defaults;
        self.traits[id].supers = self.bounds(&me, &t.supertraits, &sc).unwrap_or_default();
        for item in &t.items {
            if let ItemKind::Fn(f) = &item.kind {
                let own = Need {
                    ty: me.clone(),
                    trait_: id,
                    args: (1..generics.len())
                        .map(|i| Ty::Param(i as u32, generics[i].clone()))
                        .collect(),
                    assoc: Vec::new(),
                };
                let f_id = self.function(f, item, Owner::Trait(id), &sc, vec![own]);
                self.traits[id].fns.insert(f.name.name.clone(), f_id);
            }
        }
    }

    fn function(
        &mut self,
        f: &FnDecl,
        item: &Item,
        owner: Owner,
        outer: &Scope,
        outer_needs: Vec<Need>,
    ) -> FnId {
        let mut sc = outer.clone();
        for t in f.params.iter().filter_map(|p| match p {
            Param::Typed { ty, .. } => Some(ty),
            Param::Receiver(..) => None,
        }) {
            region_names(t, &self.names.roles, &mut sc.regions);
        }
        if let Some(t) = &f.ret {
            region_names(t, &self.names.roles, &mut sc.regions);
        }
        for n in param_names(&f.generics) {
            // A parameter of the impl in this list only states a need (3.6).
            if !sc.regions.contains(&n) && !outer.generics.iter().any(|g| **g == *n) {
                sc.generics.push(n.as_str().into());
            }
        }
        let prefix = match owner {
            Owner::None => String::new(),
            Owner::Impl(_) => match outer.self_ty.as_ref().map(|t| self.head(t)) {
                Some(h) => format!("{h}::"),
                None => String::new(),
            },
            Owner::Trait(t) => format!("{}::", self.traits[t].name),
        };
        let sig = self.sig(f, item, owner, &sc, outer_needs);
        self.fns.push(Function {
            name: format!("{prefix}{}", f.name.name),
            owner,
            outer: outer.generics.len(),
            generics: sc.generics.clone(),
            self_ty: sc.self_ty.clone(),
            sig,
            decl: Rc::new(f.clone()),
            library: self.library,
            track_caller: self.library || item.attrs.iter().any(|a| a.name == "track_caller"),
        });
        self.fns.len() - 1
    }

    fn sig(
        &self,
        f: &FnDecl,
        item: &Item,
        owner: Owner,
        sc: &Scope,
        mut needs: Vec<Need>,
    ) -> Res<Sig> {
        if f.unsafe_ || f.extern_abi.is_some() {
            return unsupported(f.name.span, "`unsafe` and `extern` functions");
        }
        needs.extend(self.generic_needs(&f.generics, sc)?);
        let mut receiver = None;
        let mut params = Vec::new();
        for p in &f.params {
            match p {
                Param::Receiver(r, _) => {
                    // A trait, an impl of one and an exported method state the receiver.
                    let fixed = self.library
                        || item.vis == Visibility::Pub
                        || match owner {
                            Owner::Impl(i) => self.impls[i].trait_.is_some(),
                            _ => true,
                        };
                    receiver = Some(match r {
                        Receiver::Move => SelfMode::Take,
                        Receiver::Mut => SelfMode::Write,
                        Receiver::Inferred if fixed => SelfMode::Read,
                        Receiver::Inferred => SelfMode::Inferred,
                    });
                }
                Param::Typed { ty, .. } => params.push(self.ty(ty, sc)?),
            }
        }
        let ret = f.ret.as_ref().map_or(Ok(Ty::Void), |t| self.ty(t, sc))?;
        Ok(Sig {
            receiver,
            params,
            ret,
            needs,
        })
    }

    fn impl_(&mut self, i: &ImplDecl) {
        let mut sc = Scope::default();
        region_names(&i.ty, &self.names.roles, &mut sc.regions);
        for (_, t) in &i.assoc {
            region_names(t, &self.names.roles, &mut sc.regions);
        }
        for n in param_names(&i.generics) {
            if !sc.regions.contains(&n) {
                sc.generics.push(n.as_str().into());
            }
        }
        // An impl whose header is not supported adds nothing. A call that needs it finds
        // no method, and says so.
        let Ok((ty, trait_, needs, assoc)) = self.header(i, &mut sc) else {
            debug_assert!(!self.library, "the library writes a header it cannot use");
            return;
        };
        let id = self.impls.len();
        self.impls.push(Impl {
            generics: sc.generics.clone(),
            needs: needs.clone(),
            trait_: trait_.clone(),
            ty: ty.clone(),
            assoc,
            fns: HashMap::new(),
        });
        for item in &i.items {
            if let ItemKind::Fn(f) = &item.kind {
                let f_id = self.function(f, item, Owner::Impl(id), &sc, needs.clone());
                self.impls[id].fns.insert(f.name.name.clone(), f_id);
                if let Some((t, _)) = &trait_
                    && self.traits[*t].name == "Drop"
                    && let Ty::Adt(a, _) = &ty
                {
                    self.adts[*a].drop = Some(f_id);
                }
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn header(
        &self,
        i: &ImplDecl,
        sc: &mut Scope,
    ) -> Res<(
        Ty,
        Option<(TraitId, Vec<Ty>)>,
        Vec<Need>,
        Vec<(Rc<str>, Ty)>,
    )> {
        let ty = self.ty(&i.ty, sc)?;
        sc.self_ty = Some(ty.clone());
        let trait_ = match &i.trait_ {
            None => None,
            Some(p) => Some(self.trait_ref(p, &ty, sc)?),
        };
        let needs = self.generic_needs(&i.generics, sc)?;
        let assoc: Res<Vec<_>> = i
            .assoc
            .iter()
            .map(|(n, t)| Ok((n.name.as_str().into(), self.ty(t, sc)?)))
            .collect();
        Ok((ty, trait_, needs, assoc?))
    }

    fn derive(&mut self, d: &DeriveDecl) {
        if let TypeKind::Path(p) = &d.ty.kind
            && let Some(Name::Adt(id)) = self.table().all.get(&p.segments[0].name.name)
        {
            let names = d.traits.iter().filter_map(|t| t.segments.last());
            let id = *id;
            self.adts[id]
                .derives
                .extend(names.map(|s| s.name.name.clone()));
            if !self.library && self.adts[id].is_enum && self.adts[id].derives.contains("TryFrom") {
                self.derive_try_from(id);
            }
        }
    }

    /// Writes the impl of `derive TryFrom` (3.9) in the language, as the library would.
    fn derive_try_from(&mut self, id: AdtId) {
        let (e, tag) = (&self.adts[id], &self.adts[id].tag);
        let arm = |v: &Variant| format!("{} => Ok({}::{}),", v.discriminant, e.name, v.name);
        let arms: String = e.variants.iter().map(arm).collect();
        let source = format!(
            "impl TryFrom<{tag}> on {0} with Error = NoVariant<{tag}> {{
                fn try_from(value: {tag}) -> Checked<{0}, NoVariant<{tag}>> {{
                    match value {{ {arms} _ => Err(NoVariant {{ value }}) }}
                }}
            }}",
            e.name
        );
        let parsed = crate::parse(&source).expect("the impl parses");
        self.library = true;
        for item in &parsed.file.items {
            if let ItemKind::Impl(i) = &item.kind {
                self.impl_(i);
            }
        }
        self.library = false;
    }

    // ---- types ----

    fn generic_needs(&self, generics: &[GenericEntry], sc: &Scope) -> Res<Vec<Need>> {
        let mut out = Vec::new();
        let param = |n: &Ident| -> Ty {
            let i = sc.generics.iter().rposition(|g| **g == *n.name);
            i.map_or(Ty::Infer, |i| Ty::Param(i as u32, sc.generics[i].clone()))
        };
        for g in generics {
            match g {
                GenericEntry::Param { name, bounds, .. } => {
                    out.extend(self.bounds(&param(name), bounds, sc)?);
                }
                GenericEntry::Group { names, bounds } => {
                    for n in names {
                        out.extend(self.bounds(&param(n), bounds, sc)?);
                    }
                }
                GenericEntry::Requirement { ty, bounds } => {
                    out.extend(self.bounds(&self.ty(ty, sc)?, bounds, sc)?);
                }
            }
        }
        Ok(out)
    }

    fn bounds(&self, ty: &Ty, bounds: &[Bound], sc: &Scope) -> Res<Vec<Need>> {
        let mut out = Vec::new();
        for b in bounds {
            let (mut needs, bindings) = match b {
                Bound::Trait { path, bindings } => {
                    let (trait_, args) = self.trait_ref(path, ty, sc)?;
                    let need = Need {
                        ty: ty.clone(),
                        trait_,
                        args,
                        assoc: Vec::new(),
                    };
                    (vec![need], bindings)
                }
                Bound::Group { bounds, bindings } => (self.bounds(ty, bounds, sc)?, bindings),
            };
            for b in bindings {
                match b {
                    Binding::Eq(n, t) => {
                        let t = self.ty(t, sc)?;
                        for need in &mut needs {
                            need.assoc.push((n.name.as_str().into(), t.clone()));
                        }
                    }
                    Binding::Needs(n, bs) => {
                        let of = Ty::Proj(Rc::new(ty.clone()), n.name.as_str().into());
                        out.extend(self.bounds(&of, bs, sc)?);
                    }
                }
            }
            out.extend(needs);
        }
        Ok(out)
    }

    /// The trait a path names, with its arguments. A default argument may be `Self`.
    fn trait_ref(&self, p: &Path, me: &Ty, sc: &Scope) -> Res<(TraitId, Vec<Ty>)> {
        let last = &p.segments[p.segments.len() - 1];
        let id = match self.table().all.get(&key(p)) {
            Some(Name::Trait(id)) => *id,
            Some(Name::Other(_, what)) => return unsupported(p.span, *what),
            _ => return unsupported(p.span, format!("the trait `{}`", last.name.name)),
        };
        let mut args = Vec::new();
        for a in last.args.iter().flatten() {
            match a {
                GenericArg::Type(t) => args.push(self.ty(t, sc)?),
                _ => return unsupported(p.span, "this argument of a trait"),
            }
        }
        let t = &self.traits[id];
        for i in args.len() + 1..t.generics.len() {
            match t.defaults.get(i).cloned().flatten() {
                Some(d) => args.push(d.subst(std::slice::from_ref(me))),
                None => return unsupported(p.span, format!("`{}` without its arguments", t.name)),
            }
        }
        Ok((id, args))
    }

    /// The type that a written type stands for.
    pub fn ty(&self, ty: &Type, sc: &Scope) -> Res<Ty> {
        Ok(match &ty.kind {
            TypeKind::Void => Ty::Void,
            TypeKind::Infer => Ty::Infer,
            TypeKind::Ref { mutable, ty, .. } => Ty::reference(*mutable, self.ty(ty, sc)?),
            TypeKind::Slice(t) => Ty::Slice(Rc::new(self.ty(t, sc)?)),
            TypeKind::Array { len, elem } => {
                Ty::Array(Rc::new(self.ty(elem, sc)?), Rc::new(self.len(len, sc)?))
            }
            TypeKind::Tuple(ts) => {
                Ty::Tuple(ts.iter().map(|t| self.ty(t, sc)).collect::<Res<_>>()?)
            }
            TypeKind::Path(p) => self.path_ty(p, sc)?,
            TypeKind::Fn { params, ret } => {
                let params: Rc<[Ty]> = params.iter().map(|t| self.ty(t, sc)).collect::<Res<_>>()?;
                let ret = match ret {
                    Some(r) => self.ty(r, sc)?,
                    None => Ty::Void,
                };
                Ty::Fn(params, Rc::new(ret))
            }
            TypeKind::RawPtr { .. } => return unsupported(ty.span, "raw pointers"),
            TypeKind::Dyn { .. } => return unsupported(ty.span, "`dyn` types"),
            TypeKind::Opaque(_) => return unsupported(ty.span, "a result written with `needs`"),
        })
    }

    /// The length of an array: a literal, a `const` or a parameter.
    pub fn len(&self, e: &Expr, sc: &Scope) -> Res<Ty> {
        if let ExprKind::Path(p) = &e.kind
            && let [seg] = p.segments.as_slice()
        {
            let name = &seg.name.name;
            if let Some(i) = sc.generics.iter().rposition(|g| **g == **name) {
                return Ok(Ty::Param(i as u32, sc.generics[i].clone()));
            }
            if let Some(Name::Const(c)) = self.table().all.get(name) {
                return self.len(&self.consts[*c].value, &Scope::default());
            }
        }
        match const_int(e) {
            Some(n) if n >= 0 => Ok(Ty::Len(n as u64)),
            _ => unsupported(e.span, "this array length"),
        }
    }

    fn path_ty(&self, p: &Path, sc: &Scope) -> Res<Ty> {
        let first = &p.segments[0];
        let name = first.name.name.as_str();
        if p.segments.len() > 1 {
            if is_layer(name) {
                return self.named(&key(p), &p.segments[p.segments.len() - 1], p.span, sc);
            }
            // `X::Item` with `X` a parameter or `Self`.
            let mut t = match sc.generics.iter().rposition(|g| **g == *name) {
                Some(i) => Ty::Param(i as u32, sc.generics[i].clone()),
                None if name == "Self" => sc.self_ty.clone().unwrap_or(Ty::Infer),
                None => return unsupported(p.span, "a type in a module"),
            };
            for s in &p.segments[1..] {
                t = Ty::Proj(Rc::new(t), s.name.name.as_str().into());
            }
            return Ok(self.normal(&t, &[]));
        }
        if let Some(i) = sc.generics.iter().rposition(|g| **g == *name) {
            return Ok(Ty::Param(i as u32, sc.generics[i].clone()));
        }
        if name == "Self"
            && let Some(t) = &sc.self_ty
        {
            return Ok(t.clone());
        }
        self.named(name, first, p.span, sc)
    }

    fn named(&self, name: &str, seg: &PathSegment, span: Span, sc: &Scope) -> Res<Ty> {
        if let Some(i) = IntTy::from_name(name) {
            return Ok(Ty::Int(i));
        }
        match name {
            "f32" => return Ok(Ty::F32),
            "f64" => return Ok(Ty::F64),
            "bool" => return Ok(Ty::Bool),
            "char" => return Ok(Ty::Char),
            "void" => return Ok(Ty::Void),
            "never" => return Ok(Ty::Never),
            "str" => return Ok(Ty::Str),
            "Format" => return Ok(Ty::Format),
            _ => {}
        }
        let mut args = Vec::new();
        let roles = self.names.roles.get(name);
        for (i, a) in seg.args.iter().flatten().enumerate() {
            let region = roles.and_then(|r| r.get(i)) == Some(&true);
            match a {
                _ if region => {}
                GenericArg::Type(t) if !self.is_region(t, sc) => args.push(self.ty(t, sc)?),
                GenericArg::Type(_) | GenericArg::Rest(_) => {}
                GenericArg::Const(e) => args.push(self.len(e, sc)?),
            }
        }
        match self.table().all.get(name) {
            Some(Name::Adt(id)) => {
                let adt = &self.adts[*id];
                if let Some(Stop::Unsupported(span, what)) = &adt.unsupported {
                    return unsupported(*span, what.clone());
                }
                if args.is_empty() {
                    args.resize(adt.params.len(), Ty::Infer);
                }
                if args.len() != adt.params.len() {
                    let params = adt.params.join(", ");
                    let msg = format!("`{name}` takes its arguments `<{params}>`");
                    return Err(Stop::Error(Diagnostic::error(span, msg)));
                }
                Ok(Ty::Adt(*id, args.into()))
            }
            Some(Name::Alias(a)) => {
                let inner = Scope {
                    generics: param_names(&a.generics)
                        .iter()
                        .map(|n| n.as_str().into())
                        .collect(),
                    ..Scope::default()
                };
                Ok(self.ty(&a.ty, &inner)?.subst(&args))
            }
            Some(Name::Other(_, what)) => unsupported(span, *what),
            Some(_) => {
                let msg = format!("`{name}` is not a type");
                Err(Stop::Error(Diagnostic::error(span, msg)))
            }
            None if is_prelude(name) => unsupported(
                span,
                format!("`{name}`, which the library does not have yet"),
            ),
            // Name resolution reports a name that nothing declares.
            None => unsupported(span, format!("the name `{name}`")),
        }
    }

    fn is_region(&self, t: &Type, sc: &Scope) -> bool {
        matches!(&t.kind, TypeKind::Path(p) if p.segments.len() == 1
            && (sc.regions.contains(&p.segments[0].name.name) || p.segments[0].name.name == "static"))
    }

    /// The name of the outer shape of a type.
    pub fn head(&self, t: &Ty) -> String {
        match t {
            Ty::Adt(id, _) => self.adts[*id].name.clone(),
            Ty::Slice(_) => "[T]".to_string(),
            t => self.show(t),
        }
    }

    /// A type as a message writes it.
    pub fn show(&self, t: &Ty) -> String {
        let list = |ts: &[Ty]| -> String {
            ts.iter()
                .map(|t| self.show(t))
                .collect::<Vec<_>>()
                .join(", ")
        };
        match t {
            Ty::Var(_) | Ty::Infer => "_".to_string(),
            Ty::Int(i) => i.name().to_string(),
            Ty::F32 => "f32".to_string(),
            Ty::F64 => "f64".to_string(),
            Ty::Bool => "bool".to_string(),
            Ty::Char => "char".to_string(),
            Ty::Void => "void".to_string(),
            Ty::Never => "never".to_string(),
            Ty::Str => "str".to_string(),
            Ty::Format => "Format<_>".to_string(),
            Ty::Ref(m, t) => format!("&{}{}", if *m { "mut " } else { "" }, self.show(t)),
            Ty::Tuple(ts) => format!("({})", list(ts)),
            Ty::Array(t, n) => format!("[{} of {}]", self.show(n), self.show(t)),
            Ty::Len(n) => n.to_string(),
            Ty::Slice(t) => format!("[{}]", self.show(t)),
            Ty::Adt(id, ts) if ts.is_empty() => self.adts[*id].name.clone(),
            Ty::Adt(id, ts) => format!("{}<{}>", self.adts[*id].name, list(ts)),
            Ty::Param(_, n) => n.to_string(),
            Ty::Proj(t, n) => format!("{}::{n}", self.show(t)),
            Ty::Fn(ps, r) => {
                let ret = if **r == Ty::Void {
                    String::new()
                } else {
                    format!(" -> {}", self.show(r))
                };
                format!("fn({}){ret}", list(ps))
            }
        }
    }

    // ---- names ----

    pub fn name(&self, name: &str) -> Option<&Name> {
        self.table().all.get(name)
    }

    /// The type of a library declaration that the language itself refers to.
    pub fn lang(&self, name: &str) -> AdtId {
        self.adts
            .iter()
            .position(|a| a.library && a.name == name)
            .expect("the library declares it")
    }

    pub fn lang_trait(&self, name: &str) -> TraitId {
        self.traits
            .iter()
            .position(|t| t.library && t.name == name)
            .expect("the library declares it")
    }

    pub fn bare_variant(&self, name: &str) -> Option<(AdtId, usize)> {
        if self.table().all.contains_key(name) {
            return None;
        }
        self.table().variants.get(name).copied().flatten()
    }

    // ---- traits ----

    /// Whether a type is Copy (6.1). A parameter is Copy only when a bound says so.
    pub fn is_copy(&self, t: &Ty, env: &[Need]) -> bool {
        match t {
            Ty::Int(_) | Ty::F32 | Ty::F64 | Ty::Bool | Ty::Char | Ty::Void | Ty::Never => true,
            // A function pointer and a function item are Copy (4.12, 6.1).
            Ty::Fn(..) => true,
            Ty::Ref(m, _) => !m,
            Ty::Tuple(ts) => ts.iter().all(|t| self.is_copy(t, env)),
            Ty::Array(t, _) => self.is_copy(t, env),
            Ty::Adt(id, args) => {
                let adt = &self.adts[*id];
                match adt.movability {
                    _ if adt.drop.is_some() => false,
                    Movability::Move => false,
                    Movability::Copy => args.iter().all(|t| self.is_copy(t, env)),
                    Movability::Inferred => {
                        let copy = self.lang_trait("Copy");
                        let key = (t.clone(), copy);
                        if self.solving.borrow().contains(&key) {
                            return true;
                        }
                        self.solving.borrow_mut().push(key);
                        let all = adt
                            .variants
                            .iter()
                            .flat_map(|v| &v.fields)
                            .all(|(_, f)| self.is_copy(&f.subst(args), env));
                        self.solving.borrow_mut().pop();
                        all
                    }
                }
            }
            Ty::Param(..) | Ty::Proj(..) => self.bound(t, self.lang_trait("Copy"), env).is_some(),
            _ => false,
        }
    }

    /// The bound of `env` that gives `trait_` to a parameter, supertraits included.
    pub fn bound(&self, t: &Ty, trait_: TraitId, env: &[Need]) -> Option<Need> {
        let mut open: Vec<Need> = env.iter().filter(|n| n.ty == *t).cloned().collect();
        let mut seen = 0;
        while seen < open.len() {
            let need = open[seen].clone();
            if need.trait_ == trait_ {
                return Some(need);
            }
            seen += 1;
            if seen < 100 {
                let mut args = vec![t.clone()];
                args.extend(need.args.iter().cloned());
                let supers = &self.traits[need.trait_].supers;
                open.extend(supers.iter().map(|s| {
                    let mut s = s.subst(&args);
                    s.assoc.extend(need.assoc.iter().cloned());
                    s
                }));
            }
        }
        None
    }

    /// How a type implements a trait, or `None`. `args` are the arguments of the trait, as
    /// far as they are known.
    pub fn implements(&self, t: &Ty, tr: TraitId, args: &[Ty], env: &[Need]) -> Option<Found> {
        // A bound may also be on a type made from a parameter: `&C needs Iterable`.
        if let Some(need) = self.bound(t, tr, env) {
            return Some(Found::Bound(need.args));
        }
        for (id, i) in self.impls.iter().enumerate() {
            let Some((it, iargs)) = &i.trait_ else {
                continue;
            };
            if *it != tr {
                continue;
            }
            let mut binds = vec![None; i.generics.len()];
            if !self.matches(&i.ty, t, &mut binds)
                || !iargs
                    .iter()
                    .zip(args)
                    .all(|(a, b)| self.matches(a, b, &mut binds))
            {
                continue;
            }
            self.fill_from_fn_needs(&i.needs, &mut binds);
            let binds: Vec<Ty> = binds.into_iter().map(|b| b.unwrap_or(Ty::Infer)).collect();
            if self.holds(&i.needs, &binds, env) {
                return Some(Found::Impl(id, binds));
            }
        }
        self.builtin(t, tr, args, env).then_some(Found::Builtin)
    }

    /// Whether the needs of an item hold for its arguments.
    fn holds(&self, needs: &[Need], args: &[Ty], env: &[Need]) -> bool {
        needs.iter().all(|n| {
            let ty = self.normal(&n.ty.subst(args), env);
            if ty == Ty::Infer {
                return true;
            }
            let key = (ty.clone(), n.trait_);
            // A recursive type has a trait when its other parts do.
            if self.solving.borrow().contains(&key) {
                return true;
            }
            self.solving.borrow_mut().push(key);
            let nargs: Vec<Ty> = n
                .args
                .iter()
                .map(|a| self.normal(&a.subst(args), env))
                .collect();
            let found = self.implements(&ty, n.trait_, &nargs, env).is_some();
            self.solving.borrow_mut().pop();
            found
        })
    }

    /// Matches the type of an impl header against a type, binding the impl's parameters.
    pub fn matches(&self, pattern: &Ty, t: &Ty, binds: &mut [Option<Ty>]) -> bool {
        match (pattern, t) {
            (Ty::Param(i, _), _) => {
                let i = *i as usize;
                match binds.get(i) {
                    Some(Some(old)) => *old == *t || old.any(&mut open) || t.any(&mut open),
                    Some(None) => {
                        binds[i] = Some(t.clone());
                        true
                    }
                    None => false,
                }
            }
            (_, Ty::Var(_) | Ty::Infer) => true,
            (Ty::Ref(m, a), Ty::Ref(n, b)) => m == n && self.matches(a, b, binds),
            (Ty::Slice(a), Ty::Slice(b)) => self.matches(a, b, binds),
            (Ty::Array(a, m), Ty::Array(b, n)) => {
                self.matches(a, b, binds) && self.matches(m, n, binds)
            }
            (Ty::Tuple(a), Ty::Tuple(b)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b.iter())
                        .all(|(a, b)| self.matches(a, b, binds))
            }
            (Ty::Adt(i, a), Ty::Adt(j, b)) => {
                i == j
                    && a.iter()
                        .zip(b.iter())
                        .all(|(a, b)| self.matches(a, b, binds))
            }
            (Ty::Fn(a, ar), Ty::Fn(b, br)) => {
                a.len() == b.len()
                    && a.iter()
                        .zip(b.iter())
                        .all(|(a, b)| self.matches(a, b, binds))
                    && self.matches(ar, br, binds)
            }
            (a, b) => a == b,
        }
    }

    /// A parameter that appears only in the signature of an `Fn`, `FnMut` or `FnOnce`
    /// requirement is fixed by the subject whose type the match already found.
    fn fill_from_fn_needs(&self, needs: &[Need], binds: &mut [Option<Ty>]) {
        for n in needs {
            if matches!(
                self.traits[n.trait_].name.as_str(),
                "Fn" | "FnMut" | "FnOnce"
            ) && let Ty::Param(fi, _) = &n.ty
                && let Some(Some(subject)) = binds.get(*fi as usize).cloned()
                && let Some(want) = n.args.first()
            {
                self.fill(want, subject.peeled(), binds);
            }
        }
    }

    /// Fills still-unknown binds from a type the match already fixed, lining up the parts it
    /// can and ignoring the rest. It never fails: it only adds bindings.
    fn fill(&self, pattern: &Ty, concrete: &Ty, binds: &mut [Option<Ty>]) {
        match (pattern, concrete) {
            (Ty::Param(i, _), c) => {
                if let Some(slot @ None) = binds.get_mut(*i as usize) {
                    *slot = Some(c.clone());
                }
            }
            (Ty::Ref(_, a), Ty::Ref(_, b)) | (Ty::Slice(a), Ty::Slice(b)) => self.fill(a, b, binds),
            (Ty::Array(a, m), Ty::Array(b, n)) => {
                self.fill(a, b, binds);
                self.fill(m, n, binds);
            }
            (Ty::Tuple(a), Ty::Tuple(b)) | (Ty::Adt(_, a), Ty::Adt(_, b)) if a.len() == b.len() => {
                for (a, b) in a.iter().zip(b.iter()) {
                    self.fill(a, b, binds);
                }
            }
            (Ty::Fn(pa, pr), Ty::Fn(ca, cr)) if pa.len() == ca.len() => {
                for (a, b) in pa.iter().zip(ca.iter()) {
                    self.fill(a, b, binds);
                }
                self.fill(pr, cr, binds);
            }
            _ => {}
        }
    }

    /// The impls that the compiler writes: a derive, and the types made of parts.
    fn builtin(&self, t: &Ty, tr: TraitId, args: &[Ty], env: &[Need]) -> bool {
        let t_ = &self.traits[tr];
        if !t_.library {
            return false;
        }
        // A function pointer satisfies `Fn`, `FnMut` and `FnOnce` for its own signature. So
        // does `&F` for `Fn`, `&mut F` for `FnMut`, and `Box<F>` with the kind of `F` (4.10).
        if matches!(t_.name.as_str(), "Fn" | "FnMut" | "FnOnce") {
            let name = t_.name.as_str();
            if let Ty::Ref(mutable, inner) = t {
                // `&F` is a closure exactly when `F` is `Fn`, and then it is all three
                // traits. `&mut F` is one exactly when `F` is `FnMut`, and then it is
                // `FnMut` and `FnOnce` but never `Fn` (4.10).
                let (needed, allowed) = if *mutable {
                    ("FnMut", name != "Fn")
                } else {
                    ("Fn", true)
                };
                let needed = self.lang_trait(needed);
                return allowed && self.implements(inner, needed, args, env).is_some();
            }
            if let Ty::Adt(id, bargs) = t
                && self.adts[*id].name == "Box"
                && let [inner] = &bargs[..]
            {
                return self.implements(inner, tr, args, env).is_some();
            }
            return matches!(t, Ty::Fn(..))
                && args
                    .first()
                    .is_none_or(|s| s == t || s.any(&mut open) || t.any(&mut open));
        }
        // Mixed operands of a comparison go through impls of the library.
        if let Some(rhs) = args.first()
            && rhs != t
            && !rhs.any(&mut open)
        {
            return false;
        }
        let all = |ts: &[Ty]| {
            ts.iter()
                .all(|t| self.implements(t, tr, &[], env).is_some())
        };
        let name = t_.name.as_str();
        match name {
            "Copy" => return self.is_copy(t, env),
            "Sized" => return !matches!(t, Ty::Str | Ty::Slice(_)),
            "Clone" if !matches!(t, Ty::Adt(..)) && self.is_copy(t, env) => return true,
            _ => {}
        }
        let int = matches!(t, Ty::Int(_) | Ty::Bool | Ty::Char | Ty::Void);
        let float = matches!(t, Ty::F32 | Ty::F64);
        match name {
            "Display" => match t {
                Ty::Void | Ty::Never => false,
                Ty::Str | Ty::Format => true,
                Ty::Ref(_, to) => self.implements(to, tr, &[], env).is_some(),
                _ => int || float,
            },
            "Debug" | "Equal" | "Compare" | "Ord" | "Hash" | "Clone" | "Default" => match t {
                Ty::Never => true,
                Ty::F32 | Ty::F64 => !matches!(name, "Ord" | "Hash"),
                Ty::Str => !matches!(name, "Clone" | "Default"),
                Ty::Ref(_, to) if name != "Clone" && name != "Default" => {
                    self.implements(to, tr, &[], env).is_some()
                }
                Ty::Tuple(ts) => all(ts),
                Ty::Array(t, _) => all(std::slice::from_ref(t)),
                Ty::Slice(t) => {
                    !matches!(name, "Clone" | "Default") && all(std::slice::from_ref(t))
                }
                Ty::Adt(id, args) => {
                    let adt = &self.adts[*id];
                    adt.derives.contains(name) && all(args)
                        || name == "Clone" && self.is_copy(t, env)
                }
                _ => int,
            },
            _ => false,
        }
    }

    /// Replaces the associated types whose subject is known.
    pub fn normal(&self, t: &Ty, env: &[Need]) -> Ty {
        if !t.any(&mut |t| matches!(t, Ty::Proj(..))) {
            return t.clone();
        }
        t.map(&mut |t| match &t {
            Ty::Proj(of, name) => self.assoc(of, name, env).unwrap_or(t),
            _ => t,
        })
    }

    fn assoc(&self, of: &Ty, name: &str, env: &[Need]) -> Option<Ty> {
        match of {
            Ty::Var(_) | Ty::Infer => None,
            _ if env.iter().any(|n| n.ty == *of) => env
                .iter()
                .filter(|n| n.ty == *of)
                .flat_map(|n| &n.assoc)
                .find(|(n, _)| **n == *name)
                .map(|(_, t)| t.clone()),
            _ => self.impls.iter().find_map(|i| {
                let (_, t) = i.assoc.iter().find(|(n, _)| **n == *name)?;
                let mut binds = vec![None; i.generics.len()];
                if !self.matches(&i.ty, of, &mut binds) {
                    return None;
                }
                self.fill_from_fn_needs(&i.needs, &mut binds);
                let binds: Vec<Ty> = binds.into_iter().map(|b| b.unwrap_or(Ty::Infer)).collect();
                self.holds(&i.needs, &binds, env)
                    .then(|| self.normal(&t.subst(&binds), env))
            }),
        }
    }
}

fn open(t: &Ty) -> bool {
    matches!(t, Ty::Var(_) | Ty::Infer)
}

fn words(p: &Path) -> Vec<&str> {
    p.segments.iter().map(|s| s.name.name.as_str()).collect()
}

/// The name of an item of the library inside its layer: `fmt::Formatter`.
fn key(p: &Path) -> String {
    let names = words(p);
    names[usize::from(is_layer(names[0]))..].join("::")
}

/// The first segment of a path to the library.
pub fn is_layer(name: &str) -> bool {
    matches!(name, "std" | "core" | "alloc")
}

/// Names of the prelude (2.3) that the library may not declare yet.
pub fn is_prelude(name: &str) -> bool {
    matches!(
        name,
        "Ordering"
            | "ToString"
            | "Fn"
            | "FnMut"
            | "FnOnce"
            | "Send"
            | "Share"
            | "TryFrom"
            | "CastFrom"
            | "Parse"
            | "Iterator"
            | "Iterable"
            | "Extend"
            | "PhantomData"
    )
}

/// The value of an integer literal, with its sign.
pub fn const_int(e: &Expr) -> Option<i128> {
    match &e.kind {
        ExprKind::Lit(Lit::Int { value, .. }) => i128::try_from((*value)?).ok(),
        ExprKind::Unary(UnOp::Neg, e) => Some(-const_int(e)?),
        ExprKind::Paren(e) => const_int(e),
        _ => None,
    }
}
