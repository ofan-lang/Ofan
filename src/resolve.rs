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
        // Methods of a type, gathered across its inherent `impl` blocks.
        let mut methods: HashMap<String, HashSet<String>> = HashMap::new();
        for item in &file.items {
            match &item.kind {
                ItemKind::Struct(s) => self.fields(&s.name.name, &s.fields),
                ItemKind::Enum(e) => {
                    for v in &e.variants {
                        if let VariantData::Struct(fields) = &v.data {
                            self.fields(&v.name.name, fields);
                        }
                    }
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
                _ => {}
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
}
