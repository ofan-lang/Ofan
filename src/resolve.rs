//! Name resolution (Parts 2.2 to 3.7 of the reference).
//!
//! Rule 2.7: a `let` is visible only after its line. A name that a scope binds with
//! `let`, used before that `let`, is "not declared before this statement". Names that no
//! scope binds are left alone: items, imports, the prelude and the built-in names are
//! resolved in later increments, so an unknown name is not an error yet.
//!
//! Rules 3.4 and 3.7: a declaration binds a name only once in one namespace. A field
//! declared twice in a struct or variant, or a method defined twice on one type across
//! its inherent `impl` blocks, is a duplicate.
//!
//! Rules 3.3 and 3.6: a generic parameter of a type alias or a free function is used. A
//! region, type or const parameter the signature never mentions is reported. A parameter
//! counts as used when it appears in a parameter type, the return type, a bound, a
//! requirement, a default, a reference's region or an array length.
//!
//! Rule 3.4: an exported (`pub`) struct or enum states whether it is copied; one that
//! leaves its movability inferred is reported.
//!
//! Rule 3.3 (well-formedness): an alias cannot name a projection of its own parameter
//! (`alias Item<I> = I::Item`), and two aliases cannot name each other.
//!
//! Rule 2.6: a top-level `main` takes no parameters and returns `void` or
//! `Checked<void, E>`.
//!
//! Rule 3.4 (self-containment): a struct cannot hold itself inline; the self must sit
//! behind an indirection such as `Box`, a reference or a raw pointer.
//!
//! Rule 3.9: a derive names its target type with the type's own parameters, not concrete
//! arguments (`derive Equal on Pair<T>;`, not `Pair<i32>`).
//!
//! Rule 2.4: a `pub` alias cannot reach a less-visible type through its chain, which it
//! would leak to other packages.
//!
//! Rule 2.3 (local vs module): a local may not take the name a scope uses as the start of
//! a path (`json::parse`), because that name is a module or dependency.
//!
//! Rule 5.5: a local may not take the name of an enclosing loop label.
//!
//! Rule 3.5: `as` does not convert into an enum; a cast whose target names a declared enum
//! is an error.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::diag::Diagnostic;

/// Resolves the names of a file, returning the errors found.
pub fn resolve(file: &File) -> Vec<Diagnostic> {
    let mut r = Resolver {
        scopes: Vec::new(),
        diags: Vec::new(),
        items: HashSet::new(),
        module_heads: HashSet::new(),
        enums: HashSet::new(),
        labels: Vec::new(),
    };
    r.declarations(file);
    for item in &file.items {
        r.item(item);
    }
    r.diags
}

/// A binding in scope, with what it allows (3.1).
#[derive(Clone)]
struct Local {
    mutable: bool,
    /// The `let` gave it a value, so it is already initialised.
    had_init: bool,
    /// How many times it has been assigned since it was declared.
    assigned: u32,
    /// Whether assignment mutability is checked here. A parameter or a pattern binding may
    /// name a mutable place behind a reference, which needs types, so it is left unchecked.
    checked: bool,
}

impl Local {
    /// A binding that already holds a value: a parameter or a pattern match.
    fn bound(mutable: bool) -> Local {
        Local {
            mutable,
            had_init: true,
            assigned: 0,
            checked: false,
        }
    }
}

/// One lexical scope.
struct Scope {
    /// Names visible so far, in source order, each with its binding.
    names: HashMap<String, Local>,
    /// Every name this scope binds, whether or not it is declared yet. A use of one of
    /// these before it is declared is a use before its line (2.7).
    lets: HashSet<String>,
}

impl Scope {
    /// A scope pre-populated with already-bound names (parameters or pattern bindings).
    fn with(bound: Vec<(String, bool)>) -> Scope {
        Scope {
            names: bound
                .into_iter()
                .map(|(n, m)| (n, Local::bound(m)))
                .collect(),
            lets: HashSet::new(),
        }
    }
}

struct Resolver {
    scopes: Vec<Scope>,
    diags: Vec<Diagnostic>,
    /// Names declared as items in the file: a path head equal to one of these is an in-file
    /// type, not a module, so a local cannot collide with it (2.3).
    items: HashSet<String>,
    /// In the current function body, the names used as the head of a `::` path that are not
    /// in-file items, so each is a module or dependency (2.3).
    module_heads: HashSet<String>,
    /// The enums declared in the file: a cast into one of these is an error (3.5).
    enums: HashSet<String>,
    /// The loop labels in scope: a local may not take an enclosing label's name (5.5).
    labels: Vec<String>,
}

impl Resolver {
    /// Checks the names a declaration binds: no field or method is declared twice (3.4, 3.7).
    fn declarations(&mut self, file: &File) {
        for item in &file.items {
            if let Some(name) = item_name(item) {
                self.items.insert(name.to_string());
            }
            if let ItemKind::Enum(e) = &item.kind {
                self.enums.insert(e.name.name.clone());
            }
        }
        self.aliases(file);
        self.visibility_leaks(file);
        // The generic parameters each struct or enum of the file declares, for derives.
        let mut type_params: HashMap<String, Vec<String>> = HashMap::new();
        for item in &file.items {
            let (name, generics) = match &item.kind {
                ItemKind::Struct(s) => (&s.name.name, &s.generics),
                ItemKind::Enum(e) => (&e.name.name, &e.generics),
                _ => continue,
            };
            let params = declared_params(generics)
                .into_iter()
                .map(|(n, _)| n)
                .collect();
            type_params.insert(name.clone(), params);
        }
        // Methods of a type, gathered across its inherent `impl` blocks.
        let mut methods: HashMap<String, HashSet<String>> = HashMap::new();
        for item in &file.items {
            match &item.kind {
                ItemKind::Struct(s) => {
                    self.fields(&s.name.name, &s.fields);
                    self.exported_movability(item.vis, s.movability, "struct", &s.name);
                    self.self_containment(s);
                }
                ItemKind::Enum(e) => {
                    for v in &e.variants {
                        if let VariantData::Struct(fields) = &v.data {
                            self.fields(&v.name.name, fields);
                        }
                    }
                    self.exported_movability(item.vis, e.movability, "enum", &e.name);
                }
                ItemKind::Impl(i) if i.trait_.is_none() => {
                    let Some(ty) = type_name(&i.ty) else { continue };
                    let seen = methods.entry(ty.clone()).or_default();
                    for m in &i.items {
                        if let ItemKind::Fn(f) = &m.kind
                            && !seen.insert(f.name.name.clone())
                        {
                            self.diags.push(Diagnostic::error(
                                f.name.span,
                                format!("duplicate method `{}` on `{ty}`", f.name.name),
                            ));
                        }
                    }
                }
                ItemKind::Fn(f) => {
                    self.fn_generics(f);
                    self.main_signature(f);
                }
                ItemKind::TypeAlias(a) => self.alias_generics(a),
                ItemKind::Derive(d) => self.derive_params(d, &type_params),
                _ => {}
            }
        }
    }

    /// A derive names its target type with the type's own parameters, not concrete ones (3.9).
    fn derive_params(&mut self, d: &DeriveDecl, type_params: &HashMap<String, Vec<String>>) {
        let TypeKind::Path(p) = &d.ty.kind else {
            return;
        };
        let [seg] = p.segments.as_slice() else { return };
        let Some(params) = type_params.get(&seg.name.name) else {
            return; // Not a type declared in this file.
        };
        if params.is_empty() {
            return; // A non-generic type takes no arguments.
        }
        // The arguments written on the derive target, as bare names.
        let args: Vec<Option<&str>> = seg
            .args
            .as_deref()
            .unwrap_or(&[])
            .iter()
            .map(|a| match a {
                GenericArg::Type(t) => match &t.kind {
                    TypeKind::Path(p) => match p.segments.as_slice() {
                        [s] if s.args.is_none() => Some(s.name.name.as_str()),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            })
            .collect();
        let names_own_params = args.len() == params.len()
            && args.iter().zip(params).all(|(a, p)| *a == Some(p.as_str()));
        if !names_own_params {
            let traits = d
                .traits
                .iter()
                .map(path_string)
                .collect::<Vec<_>>()
                .join(", ");
            let params = params.join(", ");
            self.diags.push(
                Diagnostic::error(d.ty.span, "a derive names the type with its own parameters")
                    .with_help(format!("`derive {traits} on {}<{params}>;`", seg.name.name)),
            );
        }
    }

    /// Well-formedness of type aliases (3.3): an alias cannot name a projection of its own
    /// parameter, and two aliases cannot name each other.
    fn aliases(&mut self, file: &File) {
        // Every alias and the bare name its type refers to, if any.
        let mut names_to: HashMap<String, String> = HashMap::new();
        let mut order: Vec<String> = Vec::new();
        for item in &file.items {
            if let ItemKind::TypeAlias(a) = &item.kind {
                order.push(a.name.name.clone());
                // Projection of a parameter: `alias Item<I> = I::Item`.
                if let TypeKind::Path(p) = &a.ty.kind
                    && p.segments.len() >= 2
                    && a.generics
                        .iter()
                        .any(|g| is_param(g, &p.segments[0].name.name))
                {
                    self.diags.push(
                        Diagnostic::error(
                            a.ty.span,
                            "an alias cannot name an associated type of its parameter",
                        )
                        .with_help("write the projection `I::Item` where it is used"),
                    );
                }
                if let TypeKind::Path(p) = &a.ty.kind
                    && let [seg] = p.segments.as_slice()
                    && seg.args.is_none()
                {
                    names_to.insert(a.name.name.clone(), seg.name.name.clone());
                }
            }
        }
        // Two aliases that name each other, reported once in definition order.
        let mut reported: HashSet<String> = HashSet::new();
        for a in &order {
            let Some(b) = names_to.get(a) else { continue };
            if names_to.get(b).map(|back| back == a) == Some(true)
                && a != b
                && !reported.contains(a)
            {
                reported.insert(a.clone());
                reported.insert(b.clone());
                if let Some(item) = alias_item(file, a) {
                    self.diags.push(Diagnostic::error(
                        item.span,
                        format!("aliases `{a}` and `{b}` name each other"),
                    ));
                }
            }
        }
    }

    /// A struct cannot hold itself inline, without indirection (3.4).
    fn self_containment(&mut self, s: &StructDecl) {
        let name = &s.name.name;
        if s.fields.iter().any(|f| contains_self(&f.ty, name)) {
            self.diags.push(
                Diagnostic::error(
                    s.name.span,
                    format!("struct `{name}` contains itself without indirection"),
                )
                .with_help(format!("`Box<{name}>`")),
            );
        }
    }

    /// A `pub` alias cannot reach a less-visible type, which it would leak (2.4).
    fn visibility_leaks(&mut self, file: &File) {
        enum Kind<'a> {
            Alias(&'a Type),
            TypeDecl(Movability),
        }
        struct Info<'a> {
            vis: Visibility,
            kind: Kind<'a>,
        }
        let mut info: HashMap<&str, Info> = HashMap::new();
        for item in &file.items {
            let (name, kind) = match &item.kind {
                ItemKind::TypeAlias(a) => (&a.name.name, Kind::Alias(&a.ty)),
                ItemKind::Struct(s) => (&s.name.name, Kind::TypeDecl(s.movability)),
                ItemKind::Enum(e) => (&e.name.name, Kind::TypeDecl(e.movability)),
                _ => continue,
            };
            info.insert(
                name,
                Info {
                    vis: item.vis,
                    kind,
                },
            );
        }

        for item in &file.items {
            let ItemKind::TypeAlias(a) = &item.kind else {
                continue;
            };
            if item.vis != Visibility::Pub {
                continue;
            }
            // Follow the alias to the type it names, through any aliases on the way.
            let mut chain: Vec<&str> = Vec::new();
            let mut seen: HashSet<&str> = HashSet::new();
            let mut cur: &Type = &a.ty;
            while let Some(name) = type_head(cur) {
                if !seen.insert(name) {
                    break; // A cycle, already reported by `aliases`.
                }
                match info.get(name) {
                    Some(Info {
                        kind: Kind::Alias(rhs),
                        ..
                    }) => {
                        chain.push(name);
                        cur = rhs;
                    }
                    Some(Info {
                        vis,
                        kind: Kind::TypeDecl(mv),
                    }) => {
                        if *vis != Visibility::Pub {
                            let through = if chain.is_empty() {
                                String::new()
                            } else {
                                let names = chain
                                    .iter()
                                    .map(|s| format!("`{s}`"))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                format!(" (through {names})")
                            };
                            let kw = match mv {
                                Movability::Copy => "copy",
                                _ => "move",
                            };
                            self.diags.push(
                                Diagnostic::error(
                                    a.name.span,
                                    format!(
                                        "`{}` is pub, but `{name}`{through} is visible only in this package",
                                        a.name.name
                                    ),
                                )
                                .with_help(format!("mark `{name}` pub: `pub {kw} struct {name}` (or `copy`)")),
                            );
                        }
                        break;
                    }
                    None => break, // A built-in or a type from another file.
                }
            }
        }
    }

    /// An exported struct or enum states whether it is copied (3.4).
    fn exported_movability(&mut self, vis: Visibility, m: Movability, kw: &str, name: &Ident) {
        if vis == Visibility::Pub && m == Movability::Inferred {
            self.diags.push(
                Diagnostic::error(name.span, "an exported type states whether it is copied")
                    .with_help(format!(
                        "`pub copy {kw} {0}` or `pub move {kw} {0}`",
                        name.name
                    )),
            );
        }
    }

    /// A top-level `main` takes no parameters and returns `void` or `Checked<void, E>` (2.6).
    fn main_signature(&mut self, f: &FnDecl) {
        if f.name.name != "main" {
            return;
        }
        if let Some(p) = f.params.first() {
            let span = match p {
                Param::Receiver(_, span) => *span,
                Param::Typed { pat, .. } => pat.span,
            };
            self.diags.push(
                Diagnostic::error(span, "`main` takes no parameters")
                    .with_help("read the arguments with `std::env::args`"),
            );
        }
        if let Some(ret) = &f.ret
            && !is_void(ret)
            && !is_checked_void(ret)
        {
            self.diags.push(Diagnostic::error(
                ret.span,
                "`main` returns `void` or `Checked<void, E>`",
            ));
        }
    }

    /// Every generic parameter of a free function is used in its signature (3.6).
    fn fn_generics(&mut self, f: &FnDecl) {
        let mut used = HashSet::new();
        for p in &f.params {
            if let Param::Typed { ty, .. } = p {
                collect_type_names(ty, &mut used);
            }
        }
        if let Some(ret) = &f.ret {
            collect_type_names(ret, &mut used);
        }
        collect_generic_names(&f.generics, &mut used);
        for (name, span) in declared_params(&f.generics) {
            if !used.contains(&name) {
                self.diags.push(
                    Diagnostic::error(
                        span,
                        format!("the parameter `{name}` of `{}` is never used", f.name.name),
                    )
                    .with_help("use `T` in the signature, or remove it from the list"),
                );
            }
        }
    }

    /// Every generic parameter of a type alias is used in its type (3.3).
    fn alias_generics(&mut self, a: &TypeAlias) {
        let mut used = HashSet::new();
        collect_type_names(&a.ty, &mut used);
        collect_generic_names(&a.generics, &mut used);
        for (name, span) in declared_params(&a.generics) {
            if !used.contains(&name) {
                self.diags.push(Diagnostic::error(
                    span,
                    format!("the parameter `{name}` of the alias is not used in its type"),
                ));
            }
        }
    }

    /// Reports a field whose name repeats within one struct or variant (3.4).
    fn fields(&mut self, container: &str, fields: &[Field]) {
        let mut seen = HashSet::new();
        for f in fields {
            if !seen.insert(f.name.name.clone()) {
                self.diags.push(Diagnostic::error(
                    f.name.span,
                    format!("duplicate field `{}` in `{container}`", f.name.name),
                ));
            }
        }
    }

    fn item(&mut self, item: &Item) {
        if let ItemKind::Fn(f) = &item.kind
            && let Some(body) = &f.body
        {
            let mut params = Vec::new();
            for p in &f.params {
                if let Param::Typed { pat, .. } = p {
                    collect_pat_bindings(pat, &mut params);
                }
            }
            // The module names this body uses as path heads, for the local-collision rule.
            let mut heads = HashSet::new();
            collect_block_heads(body, &mut heads);
            heads.retain(|h| !self.items.contains(h));
            self.module_heads = heads;
            self.block_with(body, params);
            self.module_heads.clear();
        }
    }

    /// Resolves a block in a fresh scope, with `extra` bindings already declared (parameters,
    /// or the bindings of an `if let`, `match` arm, `for` or closure).
    fn block_with(&mut self, block: &Block, extra: Vec<(String, bool)>) {
        let mut lets = HashSet::new();
        for stmt in &block.stmts {
            match &stmt.kind {
                StmtKind::Let { pat, .. } => {
                    let mut names = Vec::new();
                    collect_pat_names(pat, &mut names);
                    lets.extend(names);
                }
                StmtKind::Const(c) => {
                    if let Some(name) = &c.name {
                        lets.insert(name.name.clone());
                    }
                }
                StmtKind::Expr { .. } => {}
            }
        }
        let mut scope = Scope::with(extra);
        scope.lets = lets;
        self.scopes.push(scope);

        for stmt in &block.stmts {
            match &stmt.kind {
                StmtKind::Let { pat, ty, init } => {
                    if let Some(ty) = ty {
                        self.ty(ty);
                    }
                    if let Some(init) = init {
                        self.expr(init);
                    }
                    let mut bindings = Vec::new();
                    collect_pat_bindings(pat, &mut bindings);
                    for (name, mutable) in bindings {
                        self.shadow_check(&name, pat.span, init.as_ref());
                        if self.labels.contains(&name) {
                            self.diags.push(
                                Diagnostic::error(
                                    pat.span,
                                    format!("`{name}` is the name of the enclosing label"),
                                )
                                .with_help("choose another name for the variable"),
                            );
                        }
                        if self.module_heads.contains(&name) {
                            self.diags.push(
                                Diagnostic::error(
                                    pat.span,
                                    format!(
                                        "the local `{name}` has the name of the module `{name}`, which its scope uses as the start of a path"
                                    ),
                                )
                                .with_help(format!("rename the local, so `{name}::` stays the module")),
                            );
                        }
                        self.bind(name, mutable, init.is_some());
                    }
                }
                StmtKind::Const(c) => {
                    self.expr(&c.value);
                    if let Some(name) = &c.name {
                        self.bind(name.name.clone(), false, true);
                    }
                }
                StmtKind::Expr { expr, .. } => self.expr(expr),
            }
        }
        if let Some(tail) = &block.tail {
            self.expr(tail);
        }

        self.scopes.pop();
    }

    fn block(&mut self, block: &Block) {
        self.block_with(block, Vec::new());
    }

    /// Adds a binding to the innermost scope.
    fn bind(&mut self, name: String, mutable: bool, had_init: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.names.insert(
                name,
                Local {
                    mutable,
                    had_init,
                    assigned: 0,
                    checked: true,
                },
            );
        }
    }

    /// A `let` that shadows a same-scope binding whose value ignores it is an error (3.1).
    fn shadow_check(&mut self, name: &str, span: crate::diag::Span, init: Option<&Expr>) {
        let shadows = self
            .scopes
            .last()
            .is_some_and(|s| s.names.contains_key(name));
        if shadows && !init.is_some_and(|e| expr_uses_name(e, name)) {
            self.diags.push(
                Diagnostic::error(
                    span,
                    format!("`{name}` hides another `{name}`, and the new value does not use it"),
                )
                .with_help(format!("choose another name for the second `{name}`")),
            );
        }
    }

    /// Runs `f` with `label`, if any, added as an enclosing loop label (5.5).
    fn with_label(&mut self, label: &Option<Ident>, f: impl FnOnce(&mut Self)) {
        let pushed = label.is_some();
        if let Some(l) = label {
            self.labels.push(l.name.clone());
        }
        f(self);
        if pushed {
            self.labels.pop();
        }
    }

    /// Checks a single bare name used as a value.
    fn use_name(&mut self, ident: &Ident) {
        let name = &ident.name;
        if self.scopes.iter().any(|s| s.names.contains_key(name)) {
            return;
        }
        // Not declared yet. If a scope binds it later, it is used before its line (2.7).
        if self.scopes.iter().any(|s| s.lets.contains(name)) {
            self.diags.push(
                Diagnostic::error(
                    ident.span,
                    format!("`{name}` is not declared before this statement"),
                )
                .with_help("a `let` is visible only after its line"),
            );
        }
        // Otherwise it may be an item, an import or a prelude name: resolved later.
    }

    fn expr(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Path(p) => {
                if let Some(ident) = single_segment(p) {
                    self.use_name(ident);
                }
            }
            ExprKind::Lit(_) | ExprKind::SelfValue => {}
            ExprKind::Format(parts) => {
                for part in parts {
                    if let FmtPart::Hole { expr, .. } = part {
                        self.expr(expr);
                    }
                }
            }
            ExprKind::Cast(e, ty) => {
                self.expr(e);
                if let Some(head) = type_head(ty)
                    && self.enums.contains(head)
                {
                    self.diags.push(
                        Diagnostic::error(
                            ty.span,
                            "an integer never converts to an enum with `as`, because most integers name no variant",
                        )
                        .with_help(format!(
                            "`derive TryFrom on {head};` and `{head}::try_from(x)`"
                        )),
                    );
                }
            }
            ExprKind::Paren(e)
            | ExprKind::Unary(_, e)
            | ExprKind::Field(e, _)
            | ExprKind::TupleField(e, _, _)
            | ExprKind::Try(e) => self.expr(e),
            ExprKind::Tuple(es) | ExprKind::Array(es) => {
                for e in es {
                    self.expr(e);
                }
            }
            ExprKind::ArrayRepeat { len, value } => {
                self.expr(len);
                self.expr(value);
            }
            ExprKind::Struct { fields, base, .. } => {
                for f in fields {
                    match &f.value {
                        Some(v) => self.expr(v),
                        None => self.use_name(&f.name),
                    }
                }
                if let Some(base) = base {
                    self.expr(base);
                }
            }
            ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => {
                self.expr(a);
                self.expr(b);
            }
            ExprKind::Assign(op, lhs, rhs) => self.assign(op.is_some(), lhs, rhs),
            ExprKind::Range { lo, hi, .. } => {
                if let Some(lo) = lo {
                    self.expr(lo);
                }
                if let Some(hi) = hi {
                    self.expr(hi);
                }
            }
            ExprKind::Call(callee, args) => {
                self.expr(callee);
                for a in args {
                    self.expr(a);
                }
            }
            ExprKind::MethodCall { receiver, args, .. } => {
                self.expr(receiver);
                for a in args {
                    self.expr(a);
                }
            }
            ExprKind::Block(b) | ExprKind::Unsafe(b) => self.block(b),
            ExprKind::If { cond, then, else_ } => {
                let bound = self.cond(cond);
                let snap = self.capture();
                self.block_with(then, bound);
                let after_then = self.capture();
                self.restore(&snap);
                if let Some(e) = else_ {
                    self.expr(e);
                }
                let after_else = self.capture();
                self.merge_branches(&snap, &[after_then, after_else]);
            }
            ExprKind::Match(scrutinee, arms) => {
                self.expr(scrutinee);
                let snap = self.capture();
                let mut afters = Vec::new();
                for arm in arms {
                    self.restore(&snap);
                    let mut bound = Vec::new();
                    collect_pat_bindings(&arm.pat, &mut bound);
                    self.scopes.push(Scope::with(bound));
                    if let Some(guard) = &arm.guard {
                        self.expr(guard);
                    }
                    self.expr(&arm.body);
                    self.scopes.pop();
                    afters.push(self.capture());
                }
                self.merge_branches(&snap, &afters);
            }
            ExprKind::Loop(label, b) => {
                self.with_label(label, |r| r.block(b));
            }
            ExprKind::While(label, cond, b) => {
                let bound = self.cond(cond);
                self.with_label(label, |r| r.block_with(b, bound));
            }
            ExprKind::For {
                label,
                pat,
                iter,
                body,
            } => {
                self.expr(iter);
                let mut bound = Vec::new();
                collect_pat_bindings(pat, &mut bound);
                self.with_label(label, |r| r.block_with(body, bound));
            }
            ExprKind::Closure { params, body, .. } => {
                let mut bound = Vec::new();
                for p in params {
                    collect_pat_bindings(&p.pat, &mut bound);
                }
                self.scopes.push(Scope::with(bound));
                self.expr(body);
                self.scopes.pop();
            }
            ExprKind::Return(e) => {
                if let Some(e) = e {
                    self.expr(e);
                }
            }
            ExprKind::Break(_) | ExprKind::Continue(_) => {}
        }
    }

    /// Resolves a condition and returns the bindings it introduces (`if let` / `while let`).
    fn cond(&mut self, cond: &Cond) -> Vec<(String, bool)> {
        match cond {
            Cond::Expr(e) => {
                self.expr(e);
                Vec::new()
            }
            Cond::Let(pat, e) => {
                self.expr(e);
                let mut bound = Vec::new();
                collect_pat_bindings(pat, &mut bound);
                bound
            }
        }
    }

    /// Checks an assignment `lhs = rhs` or `lhs op= rhs` against mutability (3.1).
    fn assign(&mut self, compound: bool, lhs: &Expr, rhs: &Expr) {
        self.expr(rhs);
        let Some(target) = assign_target(lhs) else {
            self.expr(lhs);
            return;
        };
        let Some(b) = self.binding_mut(&target.name) else {
            // Not a known local: a static or an item, resolved in a later increment.
            self.use_name(target);
            return;
        };
        if b.mutable || !b.checked {
            b.assigned += 1;
            return;
        }
        // A binding without a value accepts one assignment, its initialisation; a compound
        // assignment is always a mutation and never that first value.
        let allowed = if b.had_init || compound { 0 } else { 1 };
        if b.assigned < allowed {
            b.assigned += 1;
            return;
        }
        let had_init = b.had_init;
        b.assigned += 1;
        let name = &target.name;
        if had_init || compound {
            self.diags.push(Diagnostic::error(
                target.span,
                format!("`{name}` is not mutable, so it cannot be assigned"),
            ));
        } else {
            self.diags.push(
                Diagnostic::error(
                    target.span,
                    format!("`{name}` is assigned twice, but it is not mutable"),
                )
                .with_help(format!("`let mut {name};`")),
            );
        }
    }

    /// The binding of a name in the innermost scope that has it.
    fn binding_mut(&mut self, name: &str) -> Option<&mut Local> {
        self.scopes
            .iter_mut()
            .rev()
            .find_map(|s| s.names.get_mut(name))
    }

    /// Captures how many times each in-scope binding has been assigned, so the branches of
    /// an `if` or `match` can be measured from the same start and merged.
    fn capture(&self) -> Vec<HashMap<String, u32>> {
        self.scopes
            .iter()
            .map(|s| {
                s.names
                    .iter()
                    .map(|(k, v)| (k.clone(), v.assigned))
                    .collect()
            })
            .collect()
    }

    fn restore(&mut self, snap: &[HashMap<String, u32>]) {
        for (scope, counts) in self.scopes.iter_mut().zip(snap) {
            for (name, n) in counts {
                if let Some(b) = scope.names.get_mut(name) {
                    b.assigned = *n;
                }
            }
        }
    }

    /// After the branches, a binding counts as assigned as many times as the branch that
    /// assigned it most, because only one branch runs.
    fn merge_branches(
        &mut self,
        snap: &[HashMap<String, u32>],
        branches: &[Vec<HashMap<String, u32>>],
    ) {
        for (i, scope) in self.scopes.iter_mut().enumerate() {
            for (name, b) in scope.names.iter_mut() {
                let mut max = snap
                    .get(i)
                    .and_then(|m| m.get(name))
                    .copied()
                    .unwrap_or(b.assigned);
                for branch in branches {
                    if let Some(n) = branch.get(i).and_then(|m| m.get(name)) {
                        max = max.max(*n);
                    }
                }
                b.assigned = max;
            }
        }
    }

    /// A type may hold a const expression (`[T; N]`); resolve the names in it.
    fn ty(&mut self, ty: &Type) {
        match &ty.kind {
            TypeKind::Array { len, elem } => {
                self.expr(len);
                self.ty(elem);
            }
            TypeKind::Ref { ty, .. } | TypeKind::RawPtr { ty, .. } | TypeKind::Slice(ty) => {
                self.ty(ty)
            }
            TypeKind::Tuple(ts) => {
                for t in ts {
                    self.ty(t);
                }
            }
            TypeKind::Fn { params, ret } => {
                for t in params {
                    self.ty(t);
                }
                if let Some(ret) = ret {
                    self.ty(ret);
                }
            }
            _ => {}
        }
    }
}

/// Whether a generics entry declares a parameter of the given name.
fn is_param(entry: &GenericEntry, name: &str) -> bool {
    match entry {
        GenericEntry::Param { name: n, .. } => n.name == name,
        GenericEntry::Group { names, .. } => names.iter().any(|n| n.name == name),
        GenericEntry::Requirement { .. } => false,
    }
}

/// The item of the alias with the given name, for its span.
fn alias_item<'a>(file: &'a File, name: &str) -> Option<&'a Item> {
    file.items
        .iter()
        .find(|i| matches!(&i.kind, ItemKind::TypeAlias(a) if a.name.name == name))
}

/// The names a generics list declares, each with the span to blame if it is unused.
fn declared_params(entries: &[GenericEntry]) -> Vec<(String, crate::diag::Span)> {
    let mut out = Vec::new();
    for e in entries {
        match e {
            GenericEntry::Param { name, .. } => out.push((name.name.clone(), name.span)),
            GenericEntry::Group { names, .. } => {
                for n in names {
                    out.push((n.name.clone(), n.span));
                }
            }
            GenericEntry::Requirement { .. } => {}
        }
    }
    out
}

/// Collects every type name a generics list mentions in its bounds, defaults and
/// requirements, so a parameter used only to bound another counts as used.
fn collect_generic_names(entries: &[GenericEntry], out: &mut HashSet<String>) {
    for e in entries {
        match e {
            GenericEntry::Param {
                bounds, default, ..
            } => {
                for b in bounds {
                    collect_bound_names(b, out);
                }
                if let Some(ty) = default {
                    collect_type_names(ty, out);
                }
            }
            GenericEntry::Group { bounds, .. } => {
                for b in bounds {
                    collect_bound_names(b, out);
                }
            }
            GenericEntry::Requirement { ty, bounds } => {
                collect_type_names(ty, out);
                for b in bounds {
                    collect_bound_names(b, out);
                }
            }
        }
    }
}

/// Collects every name a type mentions, including the arguments of its paths.
fn collect_type_names(ty: &Type, out: &mut HashSet<String>) {
    match &ty.kind {
        TypeKind::Path(p) => {
            for seg in &p.segments {
                out.insert(seg.name.name.clone());
                if let Some(args) = &seg.args {
                    for a in args {
                        match a {
                            GenericArg::Type(t) => collect_type_names(t, out),
                            GenericArg::Const(e) => collect_expr_names(e, out),
                            GenericArg::Rest(_) => {}
                        }
                    }
                }
            }
        }
        TypeKind::Ref { region, ty, .. } => {
            if let Some(r) = region {
                out.insert(r.name.clone());
            }
            collect_type_names(ty, out);
        }
        TypeKind::RawPtr { ty, .. } | TypeKind::Slice(ty) => collect_type_names(ty, out),
        TypeKind::Array { len, elem } => {
            collect_expr_names(len, out);
            collect_type_names(elem, out);
        }
        TypeKind::Dyn { region, bounds } => {
            if let Some(r) = region {
                out.insert(r.name.clone());
            }
            for b in bounds {
                collect_bound_names(b, out);
            }
        }
        TypeKind::Tuple(ts) => {
            for t in ts {
                collect_type_names(t, out);
            }
        }
        TypeKind::Fn { params, ret } => {
            for t in params {
                collect_type_names(t, out);
            }
            if let Some(ret) = ret {
                collect_type_names(ret, out);
            }
        }
        TypeKind::Opaque(bounds) => {
            for b in bounds {
                collect_bound_names(b, out);
            }
        }
        TypeKind::Void | TypeKind::Infer => {}
    }
}

/// Collects the names a (const) expression mentions, enough for an array length or a
/// const generic argument.
fn collect_expr_names(expr: &Expr, out: &mut HashSet<String>) {
    match &expr.kind {
        ExprKind::Path(p) => {
            for seg in &p.segments {
                out.insert(seg.name.name.clone());
            }
        }
        ExprKind::Paren(e) | ExprKind::Unary(_, e) | ExprKind::Cast(e, _) => {
            collect_expr_names(e, out)
        }
        ExprKind::Binary(_, a, b) | ExprKind::Index(a, b) => {
            collect_expr_names(a, out);
            collect_expr_names(b, out);
        }
        ExprKind::Call(callee, args) => {
            collect_expr_names(callee, out);
            for a in args {
                collect_expr_names(a, out);
            }
        }
        ExprKind::Tuple(es) | ExprKind::Array(es) => {
            for e in es {
                collect_expr_names(e, out);
            }
        }
        _ => {}
    }
}

/// Collects every type name a bound mentions, through its path and its bindings.
fn collect_bound_names(bound: &Bound, out: &mut HashSet<String>) {
    match bound {
        Bound::Trait { path, bindings } => {
            for seg in &path.segments {
                out.insert(seg.name.name.clone());
                if let Some(args) = &seg.args {
                    for a in args {
                        if let GenericArg::Type(t) = a {
                            collect_type_names(t, out);
                        }
                    }
                }
            }
            for b in bindings {
                match b {
                    Binding::Eq(_, ty) => collect_type_names(ty, out),
                    Binding::Needs(_, bounds) => {
                        for bb in bounds {
                            collect_bound_names(bb, out);
                        }
                    }
                }
            }
        }
        Bound::Group { bounds, bindings } => {
            for b in bounds {
                collect_bound_names(b, out);
            }
            for b in bindings {
                match b {
                    Binding::Eq(_, ty) => collect_type_names(ty, out),
                    Binding::Needs(_, bounds) => {
                        for bb in bounds {
                            collect_bound_names(bb, out);
                        }
                    }
                }
            }
        }
    }
}

/// The written name of the type an `impl` is for, used to group its methods. A path type
/// gives its segments (`geo::Point`); other type forms have no inherent methods here.
fn type_name(ty: &Type) -> Option<String> {
    match &ty.kind {
        TypeKind::Path(p) => Some(
            p.segments
                .iter()
                .map(|s| s.name.name.as_str())
                .collect::<Vec<_>>()
                .join("::"),
        ),
        _ => None,
    }
}

/// Whether a type reaches the struct `name` inline, without crossing an indirection. The
/// search propagates through a direct path, a tuple, an array and `Option<...>`; a `Box`,
/// a reference, a raw pointer or any other container is indirection and stops it.
fn contains_self(ty: &Type, name: &str) -> bool {
    match &ty.kind {
        TypeKind::Path(p) => match p.segments.as_slice() {
            [seg] if seg.name.name == name && seg.args.is_none() => true,
            [seg] if seg.name.name == "Option" => seg.args.as_ref().is_some_and(|args| {
                args.iter().any(|a| match a {
                    GenericArg::Type(t) => contains_self(t, name),
                    _ => false,
                })
            }),
            _ => false,
        },
        TypeKind::Tuple(ts) => ts.iter().any(|t| contains_self(t, name)),
        TypeKind::Array { elem, .. } => contains_self(elem, name),
        _ => false,
    }
}

/// The declared name of an item, when it has one.
fn item_name(item: &Item) -> Option<&str> {
    Some(match &item.kind {
        ItemKind::Fn(f) => &f.name.name,
        ItemKind::Struct(s) => &s.name.name,
        ItemKind::Enum(e) => &e.name.name,
        ItemKind::Trait(t) => &t.name.name,
        ItemKind::TypeAlias(a) => &a.name.name,
        ItemKind::BoundAlias(a) => &a.name.name,
        ItemKind::Static(s) => &s.name.name,
        ItemKind::Mod(m) => &m.name.name,
        ItemKind::Const(c) => return c.name.as_ref().map(|n| n.name.as_str()),
        _ => return None,
    })
}

/// Collects the head of every `::` path (two or more segments) a block uses, so a local
/// that takes a module's name can be told from one that does not (2.3).
fn collect_block_heads(block: &Block, out: &mut HashSet<String>) {
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Let { ty, init, .. } => {
                if let Some(ty) = ty {
                    collect_type_heads(ty, out);
                }
                if let Some(init) = init {
                    collect_expr_heads(init, out);
                }
            }
            StmtKind::Const(c) => collect_expr_heads(&c.value, out),
            StmtKind::Expr { expr, .. } => collect_expr_heads(expr, out),
        }
    }
    if let Some(tail) = &block.tail {
        collect_expr_heads(tail, out);
    }
}

fn collect_type_heads(ty: &Type, out: &mut HashSet<String>) {
    match &ty.kind {
        TypeKind::Path(p) => {
            if p.segments.len() >= 2 {
                out.insert(p.segments[0].name.name.clone());
            }
            for seg in &p.segments {
                if let Some(args) = &seg.args {
                    for a in args {
                        if let GenericArg::Type(t) = a {
                            collect_type_heads(t, out);
                        }
                    }
                }
            }
        }
        TypeKind::Ref { ty, .. } | TypeKind::RawPtr { ty, .. } | TypeKind::Slice(ty) => {
            collect_type_heads(ty, out)
        }
        TypeKind::Array { elem, .. } => collect_type_heads(elem, out),
        TypeKind::Tuple(ts) => ts.iter().for_each(|t| collect_type_heads(t, out)),
        TypeKind::Fn { params, ret } => {
            params.iter().for_each(|t| collect_type_heads(t, out));
            if let Some(ret) = ret {
                collect_type_heads(ret, out);
            }
        }
        _ => {}
    }
}

fn collect_expr_heads(expr: &Expr, out: &mut HashSet<String>) {
    let each =
        |es: &[Expr], out: &mut HashSet<String>| es.iter().for_each(|e| collect_expr_heads(e, out));
    match &expr.kind {
        ExprKind::Path(p) => {
            if p.segments.len() >= 2 {
                out.insert(p.segments[0].name.name.clone());
            }
        }
        ExprKind::Lit(_) | ExprKind::SelfValue | ExprKind::Break(_) | ExprKind::Continue(_) => {}
        ExprKind::Format(parts) => {
            for part in parts {
                if let FmtPart::Hole { expr, .. } = part {
                    collect_expr_heads(expr, out);
                }
            }
        }
        ExprKind::Paren(e)
        | ExprKind::Unary(_, e)
        | ExprKind::Field(e, _)
        | ExprKind::TupleField(e, _, _)
        | ExprKind::Try(e)
        | ExprKind::Return(Some(e)) => collect_expr_heads(e, out),
        ExprKind::Cast(e, ty) => {
            collect_expr_heads(e, out);
            collect_type_heads(ty, out);
        }
        ExprKind::Return(None) => {}
        ExprKind::Tuple(es) | ExprKind::Array(es) => each(es, out),
        ExprKind::ArrayRepeat { len, value } => {
            collect_expr_heads(len, out);
            collect_expr_heads(value, out);
        }
        ExprKind::Struct { path, fields, base } => {
            if path.segments.len() >= 2 {
                out.insert(path.segments[0].name.name.clone());
            }
            for f in fields {
                if let Some(v) = &f.value {
                    collect_expr_heads(v, out);
                }
            }
            if let Some(base) = base {
                collect_expr_heads(base, out);
            }
        }
        ExprKind::Binary(_, a, b) | ExprKind::Assign(_, a, b) | ExprKind::Index(a, b) => {
            collect_expr_heads(a, out);
            collect_expr_heads(b, out);
        }
        ExprKind::Range { lo, hi, .. } => {
            if let Some(lo) = lo {
                collect_expr_heads(lo, out);
            }
            if let Some(hi) = hi {
                collect_expr_heads(hi, out);
            }
        }
        ExprKind::Call(callee, args) => {
            collect_expr_heads(callee, out);
            each(args, out);
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            collect_expr_heads(receiver, out);
            each(args, out);
        }
        ExprKind::Block(b) | ExprKind::Unsafe(b) => collect_block_heads(b, out),
        ExprKind::If { cond, then, else_ } => {
            collect_cond_heads(cond, out);
            collect_block_heads(then, out);
            if let Some(e) = else_ {
                collect_expr_heads(e, out);
            }
        }
        ExprKind::Match(scrutinee, arms) => {
            collect_expr_heads(scrutinee, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    collect_expr_heads(g, out);
                }
                collect_expr_heads(&arm.body, out);
            }
        }
        ExprKind::Loop(_, b) => collect_block_heads(b, out),
        ExprKind::While(_, cond, b) => {
            collect_cond_heads(cond, out);
            collect_block_heads(b, out);
        }
        ExprKind::For { iter, body, .. } => {
            collect_expr_heads(iter, out);
            collect_block_heads(body, out);
        }
        ExprKind::Closure { body, .. } => collect_expr_heads(body, out),
    }
}

fn collect_cond_heads(cond: &Cond, out: &mut HashSet<String>) {
    match cond {
        Cond::Expr(e) | Cond::Let(_, e) => collect_expr_heads(e, out),
    }
}

/// The name of a single-segment path type, used to follow an alias to the type it names.
fn type_head(ty: &Type) -> Option<&str> {
    match &ty.kind {
        TypeKind::Path(p) => match p.segments.as_slice() {
            [seg] => Some(&seg.name.name),
            _ => None,
        },
        _ => None,
    }
}

/// A path written as its segment names joined by `::`.
fn path_string(p: &Path) -> String {
    p.segments
        .iter()
        .map(|s| s.name.name.as_str())
        .collect::<Vec<_>>()
        .join("::")
}

/// Whether a type is `void`.
fn is_void(ty: &Type) -> bool {
    matches!(ty.kind, TypeKind::Void)
}

/// Whether a type is `Checked<void, E>`: a path `Checked` whose first argument is `void`.
fn is_checked_void(ty: &Type) -> bool {
    if let TypeKind::Path(p) = &ty.kind
        && let [seg] = p.segments.as_slice()
        && seg.name.name == "Checked"
        && let Some(args) = &seg.args
        && let Some(GenericArg::Type(first)) = args.first()
    {
        return is_void(first);
    }
    false
}

/// The target of an assignment, when it is one plain name.
fn assign_target(expr: &Expr) -> Option<&Ident> {
    match &expr.kind {
        ExprKind::Path(p) => single_segment(p),
        ExprKind::Paren(e) => assign_target(e),
        _ => None,
    }
}

/// Whether an expression uses a given bare name, so a shadowing `let` that transforms the
/// old value (`let i = i + 1`, `let s = s.trim()`) is told apart from one that ignores it.
fn expr_uses_name(expr: &Expr, name: &str) -> bool {
    let any = |es: &[Expr]| es.iter().any(|e| expr_uses_name(e, name));
    match &expr.kind {
        ExprKind::Path(p) => single_segment(p).is_some_and(|i| i.name == name),
        ExprKind::Lit(_) | ExprKind::SelfValue | ExprKind::Break(_) | ExprKind::Continue(_) => {
            false
        }
        ExprKind::Format(parts) => parts.iter().any(|part| match part {
            FmtPart::Hole { expr, .. } => expr_uses_name(expr, name),
            FmtPart::Text(_) => false,
        }),
        ExprKind::Paren(e)
        | ExprKind::Unary(_, e)
        | ExprKind::Cast(e, _)
        | ExprKind::Field(e, _)
        | ExprKind::TupleField(e, _, _)
        | ExprKind::Try(e)
        | ExprKind::Return(Some(e)) => expr_uses_name(e, name),
        ExprKind::Return(None) => false,
        ExprKind::Tuple(es) | ExprKind::Array(es) => any(es),
        ExprKind::ArrayRepeat { len, value } => {
            expr_uses_name(len, name) || expr_uses_name(value, name)
        }
        ExprKind::Struct { fields, base, .. } => {
            fields.iter().any(|f| match &f.value {
                Some(v) => expr_uses_name(v, name),
                None => f.name.name == name,
            }) || base.as_ref().is_some_and(|b| expr_uses_name(b, name))
        }
        ExprKind::Binary(_, a, b) | ExprKind::Assign(_, a, b) | ExprKind::Index(a, b) => {
            expr_uses_name(a, name) || expr_uses_name(b, name)
        }
        ExprKind::Range { lo, hi, .. } => {
            lo.as_ref().is_some_and(|e| expr_uses_name(e, name))
                || hi.as_ref().is_some_and(|e| expr_uses_name(e, name))
        }
        ExprKind::Call(callee, args) => expr_uses_name(callee, name) || any(args),
        ExprKind::MethodCall { receiver, args, .. } => expr_uses_name(receiver, name) || any(args),
        ExprKind::Block(b) | ExprKind::Unsafe(b) => block_uses_name(b, name),
        ExprKind::If { cond, then, else_ } => {
            cond_uses_name(cond, name)
                || block_uses_name(then, name)
                || else_.as_ref().is_some_and(|e| expr_uses_name(e, name))
        }
        ExprKind::Match(scrutinee, arms) => {
            expr_uses_name(scrutinee, name)
                || arms.iter().any(|a| {
                    a.guard.as_ref().is_some_and(|g| expr_uses_name(g, name))
                        || expr_uses_name(&a.body, name)
                })
        }
        ExprKind::Loop(_, b) => block_uses_name(b, name),
        ExprKind::While(_, cond, b) => cond_uses_name(cond, name) || block_uses_name(b, name),
        ExprKind::For { iter, body, .. } => {
            expr_uses_name(iter, name) || block_uses_name(body, name)
        }
        ExprKind::Closure { body, .. } => expr_uses_name(body, name),
    }
}

fn cond_uses_name(cond: &Cond, name: &str) -> bool {
    match cond {
        Cond::Expr(e) => expr_uses_name(e, name),
        Cond::Let(_, e) => expr_uses_name(e, name),
    }
}

fn block_uses_name(block: &Block, name: &str) -> bool {
    block.stmts.iter().any(|s| match &s.kind {
        StmtKind::Let { init, .. } => init.as_ref().is_some_and(|e| expr_uses_name(e, name)),
        StmtKind::Const(c) => expr_uses_name(&c.value, name),
        StmtKind::Expr { expr, .. } => expr_uses_name(expr, name),
    }) || block.tail.as_ref().is_some_and(|e| expr_uses_name(e, name))
}

/// The name a single-segment path refers to, if the path is one plain name.
fn single_segment(p: &Path) -> Option<&Ident> {
    match p.segments.as_slice() {
        [seg] if seg.args.is_none() => Some(&seg.name),
        _ => None,
    }
}

/// Collects the names a pattern binds.
fn collect_pat_names(pat: &Pat, out: &mut Vec<String>) {
    match &pat.kind {
        PatKind::Name { name, .. } => out.push(name.name.clone()),
        PatKind::TupleStruct(_, pats) | PatKind::Tuple(pats) | PatKind::Or(pats) => {
            for p in pats {
                collect_pat_names(p, out);
            }
        }
        PatKind::Struct { fields, .. } => {
            for f in fields {
                match &f.pat {
                    Some(p) => collect_pat_names(p, out),
                    None => out.push(f.name.name.clone()),
                }
            }
        }
        PatKind::Paren(p) => collect_pat_names(p, out),
        PatKind::Wild | PatKind::Lit(_) | PatKind::Range { .. } | PatKind::Path(_) => {}
    }
}

/// Collects the names a pattern binds, each with whether it is `mut`.
fn collect_pat_bindings(pat: &Pat, out: &mut Vec<(String, bool)>) {
    match &pat.kind {
        PatKind::Name { mutable, name } => out.push((name.name.clone(), *mutable)),
        PatKind::TupleStruct(_, pats) | PatKind::Tuple(pats) | PatKind::Or(pats) => {
            for p in pats {
                collect_pat_bindings(p, out);
            }
        }
        PatKind::Struct { fields, .. } => {
            for f in fields {
                match &f.pat {
                    Some(p) => collect_pat_bindings(p, out),
                    None => out.push((f.name.name.clone(), false)),
                }
            }
        }
        PatKind::Paren(p) => collect_pat_bindings(p, out),
        PatKind::Wild | PatKind::Lit(_) | PatKind::Range { .. } | PatKind::Path(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::resolve;
    use crate::parse;

    fn errors(src: &str) -> Vec<String> {
        let parsed = parse(src).expect("parses");
        resolve(&parsed.file)
            .into_iter()
            .map(|d| d.message)
            .collect()
    }

    #[test]
    fn use_before_let_is_an_error() {
        let e = errors("fn main() {\n    print(f\"{later}\");\n    let later = 1;\n}\n");
        assert_eq!(e, ["`later` is not declared before this statement"]);
    }

    #[test]
    fn use_after_let_is_fine() {
        assert!(
            errors("fn main() {\n    let later = 1;\n    print(f\"{later}\");\n}\n").is_empty()
        );
    }

    #[test]
    fn a_later_binding_in_an_inner_scope_does_not_leak() {
        // The outer use resolves to nothing bound here, so it is left for a later stage.
        assert!(errors("fn main() {\n    f(x);\n    { let x = 1; g(x); }\n}\n").is_empty());
    }

    #[test]
    fn an_unknown_name_is_not_an_error_yet() {
        // `print` is a prelude name, resolved in a later increment, not an error now.
        assert!(errors("fn main() {\n    print(1);\n}\n").is_empty());
    }

    #[test]
    fn a_repeated_field_is_a_duplicate() {
        let e = errors("struct Point { x: f32, x: f32 }\n");
        assert_eq!(e, ["duplicate field `x` in `Point`"]);
    }

    #[test]
    fn distinct_fields_are_fine() {
        assert!(errors("struct Point { x: f32, y: f32 }\n").is_empty());
    }

    #[test]
    fn a_method_defined_twice_across_impls_is_a_duplicate() {
        let e = errors(
            "struct E { x: i32 }\nimpl E { fn draw(self) {} }\nimpl E { fn draw(self) {} }\n",
        );
        assert_eq!(e, ["duplicate method `draw` on `E`"]);
    }

    #[test]
    fn the_same_method_name_on_different_types_is_fine() {
        assert!(
            errors(
                "struct A {}\nstruct B {}\nimpl A { fn f(self) {} }\nimpl B { fn f(self) {} }\n"
            )
            .is_empty()
        );
    }

    #[test]
    fn an_unused_fn_parameter_is_reported() {
        let e = errors("fn unused<T>() {}\n");
        assert_eq!(e, ["the parameter `T` of `unused` is never used"]);
    }

    #[test]
    fn a_fn_parameter_used_in_the_signature_is_fine() {
        assert!(errors("fn id<T>(x: T) -> T { x }\n").is_empty());
    }

    #[test]
    fn a_region_parameter_used_on_a_reference_is_fine() {
        assert!(errors("fn longer<r1>(a: &r1 str, b: &r1 str) -> &r1 str { a }\n").is_empty());
    }

    #[test]
    fn a_const_parameter_used_in_an_array_length_is_fine() {
        assert!(errors("fn sum<N>(a: [N of i32]) -> i32 { 0 }\n").is_empty());
    }

    #[test]
    fn a_parameter_that_only_bounds_another_is_fine() {
        assert!(errors("fn f<T, U needs From<T>>(u: U) -> U { u }\n").is_empty());
    }

    #[test]
    fn an_unused_alias_parameter_is_reported() {
        let e = errors("alias Wrap<T> = i32;\n");
        assert_eq!(
            e,
            ["the parameter `T` of the alias is not used in its type"]
        );
    }

    #[test]
    fn an_alias_parameter_used_in_its_type_is_fine() {
        assert!(errors("alias Pair<T> = (T, T);\n").is_empty());
    }

    #[test]
    fn an_exported_type_without_copy_or_move_is_reported() {
        let e = errors("pub struct Span { a: u32, b: u32 }\n");
        assert_eq!(e, ["an exported type states whether it is copied"]);
    }

    #[test]
    fn an_exported_type_that_states_copy_is_fine() {
        assert!(errors("pub copy struct Span { a: u32, b: u32 }\n").is_empty());
        assert!(errors("pub move enum E { A, B }\n").is_empty());
    }

    #[test]
    fn a_package_type_may_leave_movability_inferred() {
        assert!(errors("struct Span { a: u32, b: u32 }\n").is_empty());
    }

    #[test]
    fn an_alias_of_its_own_parameter_projection_is_reported() {
        let e = errors("alias Item<I> = I::Item;\n");
        assert_eq!(
            e,
            ["an alias cannot name an associated type of its parameter"]
        );
    }

    #[test]
    fn an_alias_through_a_module_path_is_fine() {
        // The head is not a parameter, so this is an ordinary path, not a projection.
        assert!(errors("alias Bytes = std::Vec;\n").is_empty());
    }

    #[test]
    fn two_aliases_that_name_each_other_are_reported() {
        let e = errors("alias A = B;\nalias B = A;\n");
        assert_eq!(e, ["aliases `A` and `B` name each other"]);
    }

    #[test]
    fn an_alias_of_a_real_type_is_fine() {
        assert!(errors("struct T {}\nalias A = T;\n").is_empty());
    }

    #[test]
    fn assigning_a_non_mut_binding_is_an_error() {
        let e = errors("fn main() {\n    let n = 1;\n    n = 2;\n}\n");
        assert_eq!(e, ["`n` is not mutable, so it cannot be assigned"]);
    }

    #[test]
    fn assigning_a_mut_binding_is_fine() {
        assert!(errors("fn main() {\n    let mut n = 1;\n    n = 2;\n    n = 3;\n}\n").is_empty());
    }

    #[test]
    fn a_second_assignment_to_a_deferred_binding_is_an_error() {
        let e = errors("fn main() {\n    let x;\n    x = 1;\n    x = 2;\n}\n");
        assert_eq!(e, ["`x` is assigned twice, but it is not mutable"]);
    }

    #[test]
    fn a_deferred_binding_assigned_once_per_branch_is_fine() {
        assert!(
            errors(
                "fn f(n: i32) {\n    let label;\n    if n > 0 { label = 1; } else { label = 2; }\n    print(label);\n}\n"
            )
            .is_empty()
        );
    }

    #[test]
    fn a_shadowing_let_that_ignores_the_old_binding_is_an_error() {
        let e = errors("fn main() {\n    let i = 1;\n    let i = 0;\n    print(i);\n}\n");
        assert_eq!(
            e,
            ["`i` hides another `i`, and the new value does not use it"]
        );
    }

    #[test]
    fn a_shadowing_let_that_uses_the_old_binding_is_fine() {
        assert!(
            errors("fn main() {\n    let i = 1;\n    let i = i + 1;\n    print(i);\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn shadowing_in_a_nested_scope_is_fine() {
        assert!(
            errors("fn main() {\n    let i = 1;\n    { let i = 0; print(i); }\n    print(i);\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn main_with_a_parameter_is_an_error() {
        let e = errors("fn main(args: Vec<String>) { print(\"hi\"); }\n");
        assert_eq!(e, ["`main` takes no parameters"]);
    }

    #[test]
    fn main_with_a_non_void_return_is_an_error() {
        let e = errors("fn main() -> i32 { 0 }\n");
        assert_eq!(e, ["`main` returns `void` or `Checked<void, E>`"]);
    }

    #[test]
    fn main_returning_void_or_checked_void_is_fine() {
        // `-> void` is itself a parse error, so the allowed forms are an absent return
        // type and `Checked<void, E>`.
        assert!(errors("fn main() {}\n").is_empty());
        assert!(errors("fn main() -> Checked<void, AnyError> {}\n").is_empty());
    }

    #[test]
    fn a_non_main_function_may_take_parameters_and_return() {
        assert!(errors("fn f(x: i32) -> i32 { x }\n").is_empty());
    }

    #[test]
    fn a_struct_that_holds_itself_inline_is_an_error() {
        let e = errors("struct List { value: i32, next: Option<List> }\n");
        assert_eq!(e, ["struct `List` contains itself without indirection"]);
    }

    #[test]
    fn a_struct_that_holds_itself_directly_is_an_error() {
        let e = errors("struct S { me: S }\n");
        assert_eq!(e, ["struct `S` contains itself without indirection"]);
    }

    #[test]
    fn a_struct_behind_indirection_is_fine() {
        assert!(errors("struct List { next: Box<List> }\n").is_empty());
        assert!(errors("struct Tree { children: Vec<Tree> }\n").is_empty());
        assert!(errors("struct Node { next: Option<Box<Node>> }\n").is_empty());
    }

    #[test]
    fn a_struct_that_does_not_hold_itself_is_fine() {
        assert!(errors("struct Point { x: f32, y: f32 }\n").is_empty());
    }

    #[test]
    fn a_derive_with_concrete_arguments_is_an_error() {
        let e = errors("struct Pair<T> { a: T, b: T }\nderive Equal on Pair<i32>;\n");
        assert_eq!(e, ["a derive names the type with its own parameters"]);
    }

    #[test]
    fn a_derive_with_the_types_own_parameters_is_fine() {
        assert!(
            errors("struct Pair<T> { a: T, b: T }\nderive Equal, Debug on Pair<T>;\n").is_empty()
        );
    }

    #[test]
    fn a_derive_on_a_non_generic_type_is_fine() {
        assert!(errors("struct Point { x: i32, y: i32 }\nderive Equal on Point;\n").is_empty());
    }

    #[test]
    fn a_pub_alias_that_leaks_a_less_visible_type_is_an_error() {
        let e = errors(
            "move struct Secret { v: u32 }\nalias Hidden = Secret;\npub alias Leak = Hidden;\n",
        );
        assert_eq!(
            e,
            ["`Leak` is pub, but `Secret` (through `Hidden`) is visible only in this package"]
        );
    }

    #[test]
    fn a_pub_alias_of_a_pub_type_is_fine() {
        assert!(errors("pub move struct Ok { v: u32 }\npub alias A = Ok;\n").is_empty());
    }

    #[test]
    fn a_package_alias_of_a_package_type_is_fine() {
        assert!(errors("move struct Secret { v: u32 }\nalias Hidden = Secret;\n").is_empty());
    }

    #[test]
    fn a_local_named_like_a_module_path_head_is_an_error() {
        let e = errors(
            "fn f(s: &str) -> i32 {\n    let json = json::parse(s);\n    json::write(&json)\n}\n",
        );
        assert_eq!(
            e,
            [
                "the local `json` has the name of the module `json`, which its scope uses as the start of a path"
            ]
        );
    }

    #[test]
    fn a_local_not_used_as_a_path_head_is_fine() {
        assert!(errors("fn f() {\n    let json = 1;\n    print(json);\n}\n").is_empty());
    }

    #[test]
    fn a_path_head_that_is_an_in_file_type_does_not_flag_a_local() {
        // `Color::Red` has head `Color`, a declared enum; the local `color` does not collide.
        assert!(
            errors("enum Color { Red, Blue }\nfn f() {\n    let color = Color::Red;\n    use_it(color);\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_local_named_like_an_enclosing_label_is_an_error() {
        let e = errors("fn main() {\n    rows: for r in grid { let rows = 2; }\n}\n");
        assert_eq!(e, ["`rows` is the name of the enclosing label"]);
    }

    #[test]
    fn a_local_outside_a_label_is_fine() {
        assert!(
            errors("fn main() {\n    let rows = 2;\n    for r in grid { done(); }\n}\n").is_empty()
        );
    }

    #[test]
    fn a_cast_into_an_enum_is_an_error() {
        let e = errors("enum Op { Load, Store }\nfn f(x: i32) -> Op { x as Op }\n");
        assert_eq!(
            e,
            [
                "an integer never converts to an enum with `as`, because most integers name no variant"
            ]
        );
    }

    #[test]
    fn a_cast_from_an_enum_to_an_integer_is_fine() {
        assert!(errors("enum Op { Load, Store }\nfn f(o: Op) -> i32 { o as i32 }\n").is_empty());
    }

    #[test]
    fn assigning_a_pattern_binding_is_left_to_a_later_stage() {
        // `count` may name a mutable place behind `&mut`, which needs types.
        assert!(
            errors(
                "fn bump(s: &mut State) {\n    match s {\n        State::Running(count) => count += 1,\n        _ => {},\n    }\n}\n"
            )
            .is_empty()
        );
    }
}
