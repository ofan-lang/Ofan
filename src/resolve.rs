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

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::diag::Diagnostic;

/// Resolves the names of a file, returning the errors found.
pub fn resolve(file: &File) -> Vec<Diagnostic> {
    let mut r = Resolver {
        scopes: Vec::new(),
        diags: Vec::new(),
    };
    r.declarations(file);
    for item in &file.items {
        r.item(item);
    }
    r.diags
}

/// One lexical scope.
struct Scope {
    /// Names visible so far, in source order.
    declared: HashSet<String>,
    /// Every name this scope binds, whether or not it is declared yet. A use of one of
    /// these before it is declared is a use before its line (2.7).
    lets: HashSet<String>,
}

struct Resolver {
    scopes: Vec<Scope>,
    diags: Vec<Diagnostic>,
}

impl Resolver {
    /// Checks the names a declaration binds: no field or method is declared twice (3.4, 3.7).
    fn declarations(&mut self, file: &File) {
        self.aliases(file);
        // Methods of a type, gathered across its inherent `impl` blocks.
        let mut methods: HashMap<String, HashSet<String>> = HashMap::new();
        for item in &file.items {
            match &item.kind {
                ItemKind::Struct(s) => {
                    self.fields(&s.name.name, &s.fields);
                    self.exported_movability(item.vis, s.movability, "struct", &s.name);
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
                ItemKind::Fn(f) => self.fn_generics(f),
                ItemKind::TypeAlias(a) => self.alias_generics(a),
                _ => {}
            }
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
                    collect_pat_names(pat, &mut params);
                }
            }
            self.block_with(body, &params);
        }
    }

    /// Resolves a block in a fresh scope, with `extra` names already declared (parameters,
    /// or the bindings of an `if let`, `match` arm, `for` or closure).
    fn block_with(&mut self, block: &Block, extra: &[String]) {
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
        self.scopes.push(Scope {
            declared: extra.iter().cloned().collect(),
            lets,
        });

        for stmt in &block.stmts {
            match &stmt.kind {
                StmtKind::Let { pat, ty, init } => {
                    if let Some(ty) = ty {
                        self.ty(ty);
                    }
                    if let Some(init) = init {
                        self.expr(init);
                    }
                    let mut names = Vec::new();
                    collect_pat_names(pat, &mut names);
                    self.declare(names);
                }
                StmtKind::Const(c) => {
                    self.expr(&c.value);
                    if let Some(name) = &c.name {
                        self.declare(vec![name.name.clone()]);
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
        self.block_with(block, &[]);
    }

    fn declare(&mut self, names: Vec<String>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.declared.extend(names);
        }
    }

    /// Checks a single bare name used as a value.
    fn use_name(&mut self, ident: &Ident) {
        let name = &ident.name;
        if self.scopes.iter().any(|s| s.declared.contains(name)) {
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
            ExprKind::Paren(e)
            | ExprKind::Unary(_, e)
            | ExprKind::Cast(e, _)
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
            ExprKind::Binary(_, a, b) | ExprKind::Assign(_, a, b) | ExprKind::Index(a, b) => {
                self.expr(a);
                self.expr(b);
            }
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
                self.block_with(then, &bound);
                if let Some(e) = else_ {
                    self.expr(e);
                }
            }
            ExprKind::Match(scrutinee, arms) => {
                self.expr(scrutinee);
                for arm in arms {
                    let mut bound = Vec::new();
                    collect_pat_names(&arm.pat, &mut bound);
                    self.scopes.push(Scope {
                        declared: bound.into_iter().collect(),
                        lets: HashSet::new(),
                    });
                    if let Some(guard) = &arm.guard {
                        self.expr(guard);
                    }
                    self.expr(&arm.body);
                    self.scopes.pop();
                }
            }
            ExprKind::Loop(_, b) => self.block(b),
            ExprKind::While(_, cond, b) => {
                let bound = self.cond(cond);
                self.block_with(b, &bound);
            }
            ExprKind::For {
                pat, iter, body, ..
            } => {
                self.expr(iter);
                let mut bound = Vec::new();
                collect_pat_names(pat, &mut bound);
                self.block_with(body, &bound);
            }
            ExprKind::Closure { params, body, .. } => {
                let mut bound = Vec::new();
                for p in params {
                    collect_pat_names(&p.pat, &mut bound);
                }
                self.scopes.push(Scope {
                    declared: bound.into_iter().collect(),
                    lets: HashSet::new(),
                });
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

    /// Resolves a condition and returns the names it binds (`if let` / `while let`).
    fn cond(&mut self, cond: &Cond) -> Vec<String> {
        match cond {
            Cond::Expr(e) => {
                self.expr(e);
                Vec::new()
            }
            Cond::Let(pat, e) => {
                self.expr(e);
                let mut bound = Vec::new();
                collect_pat_names(pat, &mut bound);
                bound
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
}
