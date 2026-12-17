//! Type checking (after name resolution).
//!
//! The stage carries a small, partial type model: enough to decide the rules it holds and
//! no more. An expression it cannot type is `Unknown`, and an `Unknown` never raises an
//! error, so a valid program is never rejected before the stage is complete.
//!
//! First rule (2.1): a block-like expression used as a statement, whose value is not
//! `void`, and which is not the last expression of its block, must end with `;`.
//!
//! Rule 5.4: a struct literal of an in-file struct names every field or ends with `..base`.
//!
//! Rule 5.1: an `if` without `else` has type `void`, so a then-branch that produces a
//! value needs an `else`.
//!
//! Rule 5.8: a `match` arm after a catch-all `_` without a guard is unreachable.
//!
//! Rule 5.3: a tuple index is within the tuple's arity.
//!
//! Rule 5.2: floats have no `%` operator.
//!
//! Rule 5.6: a `str` is not iterated directly.
//!
//! Rule 7.5: a `?` in a `main` that returns `void` has no `Checked` to carry the error.
//!
//! Rule 7.4: the `Checked` result of a function is used, not discarded by a bare call.
//!
//! Rule 5.3: a path through a type is written with `::`, not `.`.
//!
//! Rule 5.10: `?` is valid only in a function that returns an `Option` or a `Checked`.
//!
//! Rule 5.8 (exhaustiveness): a `match` on an in-file enum covers every variant or has a
//! catch-all; a `match` on an integer type needs a catch-all, since no values, ranges or
//! guards cover a whole integer type.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::diag::Diagnostic;

/// Type-checks a file, returning the errors found.
pub fn check_types(file: &File) -> Vec<Diagnostic> {
    // The fields each struct of the file declares, in order, for the struct-literal rule.
    let mut structs: HashMap<String, Vec<String>> = HashMap::new();
    // The functions of the file whose result is a `Checked`, for the must-use rule.
    let mut checked_fns: HashSet<String> = HashSet::new();
    // The names of the types declared in the file, for the path-through-type rule.
    let mut types: HashSet<String> = HashSet::new();
    // Each enum's variants (in order) and whether it is `@open`, for exhaustiveness.
    let mut enums: HashMap<String, (Vec<String>, bool)> = HashMap::new();
    for item in &file.items {
        match &item.kind {
            ItemKind::Struct(s) => {
                structs.insert(
                    s.name.name.clone(),
                    s.fields.iter().map(|f| f.name.name.clone()).collect(),
                );
                types.insert(s.name.name.clone());
            }
            ItemKind::Enum(e) => {
                types.insert(e.name.name.clone());
                let open = item.attrs.iter().any(|a| a.name == "open");
                let variants = e.variants.iter().map(|v| v.name.name.clone()).collect();
                enums.insert(e.name.name.clone(), (variants, open));
            }
            ItemKind::Trait(t) => {
                types.insert(t.name.name.clone());
            }
            ItemKind::TypeAlias(a) => {
                types.insert(a.name.name.clone());
            }
            ItemKind::Fn(f) if returns_checked(f) => {
                checked_fns.insert(f.name.name.clone());
            }
            _ => {}
        }
    }
    let mut c = Checker {
        diags: Vec::new(),
        structs,
        checked_fns,
        types,
        enums,
        env: Vec::new(),
    };
    for item in &file.items {
        if let ItemKind::Fn(f) = &item.kind
            && let Some(body) = &f.body
        {
            // Parameters are in scope with their declared types, for later rules.
            let mut params = HashMap::new();
            for p in &f.params {
                if let Param::Typed { pat, ty } = p
                    && let PatKind::Name { name, .. } = &pat.kind
                {
                    params.insert(name.name.clone(), c.ty_from_annotation(ty));
                }
            }
            c.env.push(params);
            c.block(body);
            c.env.pop();
            // `?` is valid only where its function returns an `Option` or a `Checked`.
            if !returns_checked(f) && !returns_option(f) {
                let mut tries = Vec::new();
                find_try(body, &mut tries);
                // A `?` in a `main` that returns `void` has its own wording (7.5).
                let (msg, help): (&str, &str) = if f.name.name == "main" && f.ret.is_none() {
                    (
                        "`?` in a `main` that returns `void`",
                        "`fn main() -> Checked<void, AnyError> { ... Ok(void) }`",
                    )
                } else {
                    (
                        "`?` needs a function that returns an `Option` or a `Checked`",
                        "use `match` or `if let`, or `.expect(\"...\")`",
                    )
                };
                for span in tries {
                    c.diags.push(Diagnostic::error(span, msg).with_help(help));
                }
            }
        }
    }
    c.diags
}

/// A type, as far as this stage infers it.
#[derive(Clone, PartialEq, Eq)]
enum Ty {
    /// An integer, carrying the written width name (`i32`, `usize`, ...).
    Int(&'static str),
    Float,
    Bool,
    Char,
    Str,
    Void,
    Tuple(Vec<Ty>),
    /// A value of an enum declared in the file, by the enum's name.
    Enum(String),
    /// Not inferred: carries no claim, so no rule fires on it.
    Unknown,
}

impl Ty {
    /// The scalar name the reference writes for this type, when it has a definite one.
    fn name(&self) -> Option<&'static str> {
        Some(match self {
            Ty::Int(n) => n,
            Ty::Float => "f64",
            Ty::Bool => "bool",
            Ty::Char => "char",
            Ty::Str => "str",
            Ty::Void => "void",
            Ty::Tuple(_) | Ty::Enum(_) | Ty::Unknown => return None,
        })
    }

    /// The type written out, when every part has a definite name (`(i32, i32)`).
    fn written(&self) -> Option<String> {
        match self {
            Ty::Tuple(elems) => {
                let parts: Option<Vec<&str>> = elems.iter().map(|e| e.name()).collect();
                Some(format!("({})", parts?.join(", ")))
            }
            other => other.name().map(|n| n.to_string()),
        }
    }
}

struct Checker {
    diags: Vec<Diagnostic>,
    structs: HashMap<String, Vec<String>>,
    /// Functions of the file whose result is a `Checked` (7.4).
    checked_fns: HashSet<String>,
    /// Names of the types declared in the file (5.3).
    types: HashSet<String>,
    /// Each enum's variants and whether it is `@open` (5.8).
    enums: HashMap<String, (Vec<String>, bool)>,
    /// Variable types in scope, innermost last, for the rules that need them.
    env: Vec<HashMap<String, Ty>>,
}

impl Checker {
    /// Walks a block, checking each statement and recursing into nested blocks.
    fn block(&mut self, block: &Block) {
        let n = block.stmts.len();
        self.env.push(HashMap::new());
        for (i, stmt) in block.stmts.iter().enumerate() {
            match &stmt.kind {
                StmtKind::Expr { expr, semi } => {
                    // The statement is the block's last expression when it is the final
                    // statement, has no `;`, and no tail follows it.
                    let is_last_expr = i + 1 == n && !semi && block.tail.is_none();
                    if !semi && !is_last_expr && expr.kind.is_block_like() {
                        self.block_value_as_statement(expr);
                    }
                    // A bare call-statement whose result is a `Checked` discards it (7.4).
                    if *semi {
                        self.unused_checked(expr);
                    }
                    self.walk(expr);
                }
                StmtKind::Let { pat, init, .. } => {
                    if let Some(init) = init {
                        self.walk(init);
                        // Bind a simple name to the initialiser's type, for later rules.
                        if let PatKind::Name { name, .. } = &pat.kind {
                            let t = self.ty(init);
                            self.bind(name.name.clone(), t);
                        }
                    }
                }
                StmtKind::Const(c) => self.walk(&c.value),
            }
        }
        if let Some(tail) = &block.tail {
            self.walk(tail);
        }
        self.env.pop();
    }

    /// Reports a block-like expression, used as a non-final statement, that has a value (2.1).
    fn block_value_as_statement(&mut self, expr: &Expr) {
        let Some(name) = self.ty(expr).name() else {
            return;
        };
        if name == "void" {
            return;
        }
        let kw = block_like_keyword(&expr.kind);
        self.diags.push(
            Diagnostic::error(
                expr.span,
                format!(
                    "this `{kw}` has type `{name}` and is not the last expression of its block"
                ),
            )
            .with_help("end it with `;`"),
        );
    }

    /// A struct literal of an in-file struct names every field or ends with `..base` (5.4).
    fn struct_literal_complete(
        &mut self,
        path: &Path,
        fields: &[FieldInit],
        has_base: bool,
        span: crate::diag::Span,
    ) {
        if has_base {
            return;
        }
        let [seg] = path.segments.as_slice() else {
            return;
        };
        let Some(decl) = self.structs.get(&seg.name.name) else {
            return; // Not a struct declared in this file.
        };
        let given: std::collections::HashSet<&str> =
            fields.iter().map(|f| f.name.name.as_str()).collect();
        let Some(missing) = decl.iter().find(|f| !given.contains(f.as_str())) else {
            return;
        };
        let name = &seg.name.name;
        let first = &decl[0];
        self.diags.push(
            Diagnostic::error(
                span,
                format!("a struct literal names every field or ends with `..base`; `{missing}` is missing"),
            )
            .with_help(format!(
                "`{name} {{ {first} = ... }}`, or `{name} {{ {first} = ..., ..other }}`"
            )),
        );
    }

    /// A `match` on an in-file, non-`@open` enum covers every variant, or has a catch-all (5.8).
    fn match_exhaustive(&mut self, scrutinee: &Expr, arms: &[Arm]) {
        // An integer match can never be exhaustive by value; it needs a catch-all (5.8).
        if let Ty::Int(width) = self.ty(scrutinee) {
            self.int_match_exhaustive(scrutinee, arms, width);
            return;
        }
        let Ty::Enum(name) = self.ty(scrutinee) else {
            return;
        };
        let Some((variants, open)) = self.enums.get(&name) else {
            return;
        };
        if *open {
            return; // An `@open` enum always needs a catch-all; not handled here.
        }
        let mut covered: HashSet<String> = HashSet::new();
        for arm in arms {
            if arm.guard.is_some() {
                continue; // A guarded arm may not match, so it covers nothing for sure.
            }
            // An irrefutable arm covers everything; otherwise collect its variant heads.
            if !collect_covered_variants(&arm.pat, &mut covered) {
                return;
            }
        }
        let Some(missing) = variants.iter().find(|v| !covered.contains(v.as_str())) else {
            return;
        };
        self.diags.push(
            Diagnostic::error(
                scrutinee.span,
                format!("this `match` does not cover `{name}::{missing}`"),
            )
            .with_help(format!(
                "add an arm `{name}::{missing} => ...`, or `_ => ...`"
            )),
        );
    }

    /// An integer `match` needs a catch-all: no set of values, ranges or guards covers a
    /// whole integer type (5.8).
    fn int_match_exhaustive(&mut self, scrutinee: &Expr, arms: &[Arm], width: &str) {
        for arm in arms {
            // An unguarded irrefutable arm (`_` or a bare binding) is the catch-all.
            if arm.guard.is_none() && matches!(arm.pat.kind, PatKind::Wild | PatKind::Name { .. }) {
                return;
            }
        }
        // With no catch-all, the match is only provably non-exhaustive in two cases.
        let all_guarded = !arms.is_empty() && arms.iter().all(|a| a.guard.is_some());
        let msg = if all_guarded {
            // A guard may fail, so a match made only of guarded arms covers nothing for sure.
            format!("this `match` does not cover every `{width}`: a guard covers nothing")
        } else if width == "usize" || width == "isize" {
            // `usize`/`isize` are unbounded, so no set of values or ranges covers them.
            format!("this `match` does not cover every `{width}`; ranges never cover `{width}`")
        } else {
            // A bounded integer may be fully covered by ranges; proving that needs more.
            return;
        };
        self.diags
            .push(Diagnostic::error(scrutinee.span, msg).with_help("add an arm `_ => ...`"));
    }

    /// A `.` whose receiver is a bare type name is a path through a type, written `::` (5.3).
    fn path_through_type(&mut self, recv: &Expr) {
        let ExprKind::Path(p) = &recv.kind else {
            return;
        };
        let [seg] = p.segments.as_slice() else {
            return;
        };
        let name = &seg.name.name;
        // A local of the same name is a value, not the type.
        let is_local = self.env.iter().any(|s| s.contains_key(name));
        if !is_local && self.types.contains(name) {
            self.diags.push(
                Diagnostic::error(
                    recv.span,
                    format!("`{name}` is a type, and a path through a type is written with `::`"),
                )
                .with_help(format!("`{name}::`")),
            );
        }
    }

    /// A bare call to an in-file function that returns `Checked` discards its result (7.4).
    fn unused_checked(&mut self, expr: &Expr) {
        let ExprKind::Call(callee, _) = &expr.kind else {
            return;
        };
        let ExprKind::Path(p) = &callee.kind else {
            return;
        };
        let [seg] = p.segments.as_slice() else {
            return;
        };
        let name = &seg.name.name;
        if self.checked_fns.contains(name) {
            self.diags.push(
                Diagnostic::error(
                    expr.span,
                    format!("the `Checked` result of `{name}` is not used"),
                )
                .with_help(format!(
                    "propagate it with `?`, or discard it on purpose with `let _ = {name}(...);`"
                )),
            );
        }
    }

    /// Recurses into the blocks nested inside an expression, so the rule reaches them too.
    fn walk(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Block(b) | ExprKind::Unsafe(b) | ExprKind::Loop(_, b) => self.block(b),
            ExprKind::If { cond, then, else_ } => {
                self.walk_cond(cond);
                if else_.is_none()
                    && let Some(tail) = &then.tail
                    && let Some(name) = self.ty(tail).name()
                    && name != "void"
                {
                    self.diags.push(
                        Diagnostic::error(
                            tail.span,
                            format!(
                                "this branch has type `{name}`, and an `if` without `else` has type `void`"
                            ),
                        )
                        .with_help("add an `else` branch"),
                    );
                }
                self.block(then);
                if let Some(e) = else_ {
                    self.walk(e);
                }
            }
            ExprKind::While(_, cond, b) => {
                self.walk_cond(cond);
                self.block(b);
            }
            ExprKind::For { iter, body, .. } => {
                self.walk(iter);
                // A `str` is not iterated directly; it needs `.chars()` or `.bytes()` (5.6).
                if self.ty(iter) == Ty::Str {
                    self.diags.push(
                        Diagnostic::error(iter.span, "a `str` is not iterated directly").with_help(
                            "`s.chars()` iterates characters, `s.bytes()` iterates bytes",
                        ),
                    );
                }
                self.block(body);
            }
            ExprKind::Match(scrutinee, arms) => {
                self.walk(scrutinee);
                // An arm after a catch-all `_` without a guard can never run (5.8).
                let mut seen_catch_all = false;
                for arm in arms {
                    if seen_catch_all {
                        self.diags.push(Diagnostic::error(
                            arm.pat.span,
                            "this arm is unreachable: the arm `_` before it matches every value",
                        ));
                        break;
                    }
                    if matches!(arm.pat.kind, PatKind::Wild) && arm.guard.is_none() {
                        seen_catch_all = true;
                    }
                }
                self.match_exhaustive(scrutinee, arms);
                for arm in arms {
                    if let Some(g) = &arm.guard {
                        self.walk(g);
                    }
                    self.walk(&arm.body);
                }
            }
            ExprKind::Closure { body, .. } => self.walk(body),
            ExprKind::TupleField(e, index, span) => {
                self.walk(e);
                self.tuple_index(e, *index, *span);
            }
            ExprKind::Field(e, _) => {
                self.path_through_type(e);
                self.walk(e);
            }
            ExprKind::Paren(e)
            | ExprKind::Unary(_, e)
            | ExprKind::Cast(e, _)
            | ExprKind::Try(e)
            | ExprKind::Return(Some(e)) => self.walk(e),
            ExprKind::Binary(op, a, b) => {
                self.walk(a);
                self.walk(b);
                // `%` on two floats: floats have no remainder operator (5.2).
                if *op == BinOp::Rem && self.ty(a) == Ty::Float && self.ty(b) == Ty::Float {
                    self.diags.push(
                        Diagnostic::error(expr.span, "floats have no `%` operator").with_help(
                            "a float has `.fmod(y)` for the remainder with the sign of the dividend",
                        ),
                    );
                }
            }
            ExprKind::Assign(_, a, b) | ExprKind::Index(a, b) => {
                self.walk(a);
                self.walk(b);
            }
            ExprKind::Call(callee, args) => {
                self.walk(callee);
                args.iter().for_each(|a| self.walk(a));
            }
            ExprKind::MethodCall { receiver, args, .. } => {
                self.path_through_type(receiver);
                self.walk(receiver);
                args.iter().for_each(|a| self.walk(a));
            }
            ExprKind::Tuple(es) | ExprKind::Array(es) => es.iter().for_each(|e| self.walk(e)),
            ExprKind::ArrayRepeat { len, value } => {
                self.walk(len);
                self.walk(value);
            }
            ExprKind::Struct { path, fields, base } => {
                self.struct_literal_complete(path, fields, base.is_some(), expr.span);
                for f in fields {
                    if let Some(v) = &f.value {
                        self.walk(v);
                    }
                }
                if let Some(base) = base {
                    self.walk(base);
                }
            }
            ExprKind::Range { lo, hi, .. } => {
                if let Some(lo) = lo {
                    self.walk(lo);
                }
                if let Some(hi) = hi {
                    self.walk(hi);
                }
            }
            ExprKind::Lit(_)
            | ExprKind::Format(_)
            | ExprKind::Path(_)
            | ExprKind::SelfValue
            | ExprKind::Return(None)
            | ExprKind::Break(_)
            | ExprKind::Continue(_) => {}
        }
    }

    fn walk_cond(&mut self, cond: &Cond) {
        match cond {
            Cond::Expr(e) | Cond::Let(_, e) => self.walk(e),
        }
    }

    /// Binds a variable's type in the innermost scope.
    fn bind(&mut self, name: String, t: Ty) {
        if let Some(scope) = self.env.last_mut() {
            scope.insert(name, t);
        }
    }

    /// The type of a variable in scope, searching innermost first.
    fn lookup(&self, name: &str) -> Ty {
        self.env
            .iter()
            .rev()
            .find_map(|s| s.get(name).cloned())
            .unwrap_or(Ty::Unknown)
    }

    /// The value type of an expression, as far as this stage infers it.
    fn ty(&self, expr: &Expr) -> Ty {
        match &expr.kind {
            ExprKind::Lit(l) => match l {
                Lit::Int { .. } => Ty::Int("i32"),
                Lit::Float { .. } => Ty::Float,
                Lit::Bool(_) => Ty::Bool,
                Lit::Char(_) => Ty::Char,
                Lit::Str(_) => Ty::Str,
                Lit::Void => Ty::Void,
            },
            ExprKind::Paren(e) => self.ty(e),
            // Negation keeps a numeric operand's type, so `-7.5` is a float.
            ExprKind::Unary(UnOp::Neg | UnOp::WrapNeg | UnOp::SatNeg, e) => match self.ty(e) {
                t @ (Ty::Int(_) | Ty::Float) => t,
                _ => Ty::Unknown,
            },
            ExprKind::Tuple(es) => Ty::Tuple(es.iter().map(|e| self.ty(e)).collect()),
            ExprKind::Path(p) => match p.segments.as_slice() {
                [seg] if seg.args.is_none() => self.lookup(&seg.name.name),
                _ => Ty::Unknown,
            },
            ExprKind::Block(b) | ExprKind::Unsafe(b) => self.block_value(b),
            ExprKind::If { then, else_, .. } => {
                // An `if` has a value only with an `else`; both arms must agree.
                let Some(else_) = else_ else { return Ty::Void };
                let t = self.block_value(then);
                let e = self.ty(else_);
                if t == e { t } else { Ty::Unknown }
            }
            _ => Ty::Unknown,
        }
    }

    /// The type a declared annotation names, as far as this stage models it.
    fn ty_from_annotation(&self, ty: &Type) -> Ty {
        let TypeKind::Path(p) = &ty.kind else {
            return Ty::Unknown;
        };
        let Some(seg) = p.segments.last() else {
            return Ty::Unknown;
        };
        match seg.name.name.as_str() {
            "i8" => Ty::Int("i8"),
            "i16" => Ty::Int("i16"),
            "i32" => Ty::Int("i32"),
            "i64" => Ty::Int("i64"),
            "u8" => Ty::Int("u8"),
            "u16" => Ty::Int("u16"),
            "u32" => Ty::Int("u32"),
            "u64" => Ty::Int("u64"),
            "usize" => Ty::Int("usize"),
            "isize" => Ty::Int("isize"),
            "f32" | "f64" => Ty::Float,
            "bool" => Ty::Bool,
            "char" => Ty::Char,
            "str" => Ty::Str,
            name if self.enums.contains_key(name) => Ty::Enum(name.to_string()),
            _ => Ty::Unknown,
        }
    }

    /// The value of a block: its tail expression, or `void` when it ends in a statement.
    fn block_value(&self, block: &Block) -> Ty {
        match &block.tail {
            Some(tail) => self.ty(tail),
            None => Ty::Void,
        }
    }

    /// An index into a tuple is within its arity (5.3).
    fn tuple_index(&mut self, recv: &Expr, index: u32, span: crate::diag::Span) {
        let Ty::Tuple(elems) = self.ty(recv) else {
            return;
        };
        if (index as usize) < elems.len() {
            return;
        }
        let Ty::Tuple(ref t) = self.ty(recv) else {
            return;
        };
        let Some(written) = Ty::Tuple(t.clone()).written() else {
            return; // Some element has no definite name; leave it to full inference.
        };
        self.diags.push(Diagnostic::error(
            span,
            format!(
                "`{written}` has {} elements, and index {index} is out of range",
                elems.len()
            ),
        ));
    }
}

/// Collects the span of every `?` in a block that belongs to this function: it does not
/// enter a closure, whose `?` propagates to the closure's own result.
fn find_try(block: &Block, out: &mut Vec<crate::diag::Span>) {
    for stmt in &block.stmts {
        match &stmt.kind {
            StmtKind::Let { init, .. } => {
                if let Some(e) = init {
                    find_try_expr(e, out);
                }
            }
            StmtKind::Const(c) => find_try_expr(&c.value, out),
            StmtKind::Expr { expr, .. } => find_try_expr(expr, out),
        }
    }
    if let Some(tail) = &block.tail {
        find_try_expr(tail, out);
    }
}

fn find_try_expr(expr: &Expr, out: &mut Vec<crate::diag::Span>) {
    match &expr.kind {
        ExprKind::Try(e) => {
            out.push(expr.span);
            find_try_expr(e, out);
        }
        // A closure's `?` belongs to the closure, not the enclosing function.
        ExprKind::Closure { .. } => {}
        ExprKind::Paren(e)
        | ExprKind::Unary(_, e)
        | ExprKind::Cast(e, _)
        | ExprKind::Field(e, _)
        | ExprKind::TupleField(e, _, _)
        | ExprKind::Return(Some(e)) => find_try_expr(e, out),
        ExprKind::Binary(_, a, b) | ExprKind::Assign(_, a, b) | ExprKind::Index(a, b) => {
            find_try_expr(a, out);
            find_try_expr(b, out);
        }
        ExprKind::Call(callee, args) => {
            find_try_expr(callee, out);
            args.iter().for_each(|a| find_try_expr(a, out));
        }
        ExprKind::MethodCall { receiver, args, .. } => {
            find_try_expr(receiver, out);
            args.iter().for_each(|a| find_try_expr(a, out));
        }
        ExprKind::Tuple(es) | ExprKind::Array(es) => es.iter().for_each(|e| find_try_expr(e, out)),
        ExprKind::ArrayRepeat { len, value } => {
            find_try_expr(len, out);
            find_try_expr(value, out);
        }
        ExprKind::Struct { fields, base, .. } => {
            for f in fields {
                if let Some(v) = &f.value {
                    find_try_expr(v, out);
                }
            }
            if let Some(base) = base {
                find_try_expr(base, out);
            }
        }
        ExprKind::Range { lo, hi, .. } => {
            if let Some(lo) = lo {
                find_try_expr(lo, out);
            }
            if let Some(hi) = hi {
                find_try_expr(hi, out);
            }
        }
        ExprKind::Block(b) | ExprKind::Unsafe(b) | ExprKind::Loop(_, b) => find_try(b, out),
        ExprKind::If { cond, then, else_ } => {
            find_try_cond(cond, out);
            find_try(then, out);
            if let Some(e) = else_ {
                find_try_expr(e, out);
            }
        }
        ExprKind::While(_, cond, b) => {
            find_try_cond(cond, out);
            find_try(b, out);
        }
        ExprKind::For { iter, body, .. } => {
            find_try_expr(iter, out);
            find_try(body, out);
        }
        ExprKind::Match(scrutinee, arms) => {
            find_try_expr(scrutinee, out);
            for arm in arms {
                if let Some(g) = &arm.guard {
                    find_try_expr(g, out);
                }
                find_try_expr(&arm.body, out);
            }
        }
        ExprKind::Lit(_)
        | ExprKind::Format(_)
        | ExprKind::Path(_)
        | ExprKind::SelfValue
        | ExprKind::Return(None)
        | ExprKind::Break(_)
        | ExprKind::Continue(_) => {}
    }
}

fn find_try_cond(cond: &Cond, out: &mut Vec<crate::diag::Span>) {
    match cond {
        Cond::Expr(e) | Cond::Let(_, e) => find_try_expr(e, out),
    }
}

/// Collects the enum-variant heads a pattern matches, into `out`. Returns `false` when the
/// pattern is irrefutable (a wildcard or a bare binding), which covers every variant.
fn collect_covered_variants(pat: &Pat, out: &mut HashSet<String>) -> bool {
    match &pat.kind {
        PatKind::Wild | PatKind::Name { .. } => false,
        PatKind::Path(p) | PatKind::TupleStruct(p, _) | PatKind::Struct { path: p, .. } => {
            if let Some(seg) = p.segments.last() {
                out.insert(seg.name.name.clone());
            }
            true
        }
        PatKind::Or(pats) => {
            // Refutable only if every alternative is refutable.
            let mut refutable = true;
            for p in pats {
                if !collect_covered_variants(p, out) {
                    refutable = false;
                }
            }
            refutable
        }
        PatKind::Paren(p) => collect_covered_variants(p, out),
        _ => true,
    }
}

/// Whether a function's return type names `{name}` as its last path segment.
fn return_head_is(f: &FnDecl, name: &str) -> bool {
    let Some(ret) = &f.ret else { return false };
    if let TypeKind::Path(p) = &ret.kind
        && let Some(seg) = p.segments.last()
    {
        return seg.name.name == name;
    }
    false
}

/// Whether a function's return type is a `Checked<...>`.
fn returns_checked(f: &FnDecl) -> bool {
    return_head_is(f, "Checked")
}

/// Whether a function's return type is an `Option<...>`.
fn returns_option(f: &FnDecl) -> bool {
    return_head_is(f, "Option")
}

/// The keyword that introduces a block-like expression.
fn block_like_keyword(kind: &ExprKind) -> &'static str {
    match kind {
        ExprKind::If { .. } => "if",
        ExprKind::Match(..) => "match",
        ExprKind::Loop(..) => "loop",
        ExprKind::While(..) => "while",
        ExprKind::For { .. } => "for",
        ExprKind::Unsafe(_) => "unsafe",
        _ => "block",
    }
}

#[cfg(test)]
mod tests {
    use super::check_types;
    use crate::parse;

    fn errors(src: &str) -> Vec<String> {
        let parsed = parse(src).expect("parses");
        check_types(&parsed.file)
            .into_iter()
            .map(|d| d.message)
            .collect()
    }

    #[test]
    fn a_valued_if_as_a_non_final_statement_is_an_error() {
        let e =
            errors("fn run(flag: bool) {\n    if flag { 1 } else { 2 }\n    print(\"done\");\n}\n");
        assert_eq!(
            e,
            ["this `if` has type `i32` and is not the last expression of its block"]
        );
    }

    #[test]
    fn a_void_if_as_a_statement_is_fine() {
        assert!(
            errors("fn run(flag: bool) {\n    if flag { work(); }\n    done();\n}\n").is_empty()
        );
    }

    #[test]
    fn a_valued_if_ended_with_a_semicolon_is_fine() {
        assert!(
            errors("fn run(flag: bool) {\n    if flag { 1 } else { 2 };\n    done();\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_valued_if_as_the_last_expression_is_fine() {
        assert!(
            errors("fn run(flag: bool) -> i32 {\n    if flag { 1 } else { 2 }\n}\n").is_empty()
        );
    }

    #[test]
    fn a_struct_literal_missing_a_field_is_an_error() {
        let e = errors(
            "struct Point { x: i32, y: i32 }\nfn main() {\n    let p = Point { x = 1 };\n}\n",
        );
        assert_eq!(
            e,
            ["a struct literal names every field or ends with `..base`; `y` is missing"]
        );
    }

    #[test]
    fn a_complete_struct_literal_is_fine() {
        assert!(
            errors("struct Point { x: i32, y: i32 }\nfn main() {\n    let p = Point { x = 1, y = 0 };\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_struct_literal_with_a_base_is_fine() {
        assert!(
            errors("struct Point { x: i32, y: i32 }\nfn main() {\n    let p = Point { x = 1, ..other };\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_literal_of_an_unknown_struct_is_left_alone() {
        assert!(errors("fn main() {\n    let p = Outside { x = 1 };\n}\n").is_empty());
    }

    #[test]
    fn an_if_without_else_whose_branch_has_a_value_is_an_error() {
        let e = errors("fn main() {\n    if true { 5 }\n    done();\n}\n");
        assert_eq!(
            e,
            ["this branch has type `i32`, and an `if` without `else` has type `void`"]
        );
    }

    #[test]
    fn an_if_without_else_whose_branch_is_void_is_fine() {
        assert!(errors("fn main() {\n    if true { work(); }\n    done();\n}\n").is_empty());
    }

    #[test]
    fn an_if_with_else_is_fine() {
        assert!(errors("fn main() -> i32 {\n    if true { 5 } else { 6 }\n}\n").is_empty());
    }

    #[test]
    fn an_arm_after_a_catch_all_is_unreachable() {
        let e = errors(
            "fn f(n: i32) -> i32 {\n    match n {\n        _ => 1,\n        5 => 2,\n    }\n}\n",
        );
        assert_eq!(
            e,
            ["this arm is unreachable: the arm `_` before it matches every value"]
        );
    }

    #[test]
    fn a_catch_all_as_the_last_arm_is_fine() {
        assert!(
            errors(
                "fn f(n: i32) -> i32 {\n    match n {\n        5 => 2,\n        _ => 1,\n    }\n}\n"
            )
            .is_empty()
        );
    }

    #[test]
    fn a_guarded_catch_all_does_not_block_later_arms() {
        assert!(
            errors("fn f(n: i32) -> i32 {\n    match n {\n        _ if n > 0 => 1,\n        _ => 2,\n    }\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_tuple_index_out_of_range_is_an_error() {
        let e = errors("fn main() {\n    let pair = (1, 2);\n    let z = pair.2;\n}\n");
        assert_eq!(
            e,
            ["`(i32, i32)` has 2 elements, and index 2 is out of range"]
        );
    }

    #[test]
    fn a_tuple_index_in_range_is_fine() {
        assert!(errors("fn main() {\n    let pair = (1, 2);\n    let z = pair.1;\n}\n").is_empty());
    }

    #[test]
    fn a_tuple_index_on_an_unknown_value_is_left_alone() {
        assert!(errors("fn f(p: Thing) {\n    let z = p.9;\n}\n").is_empty());
    }

    #[test]
    fn a_remainder_of_two_floats_is_an_error() {
        let e = errors("fn main() {\n    let r = -7.5 % 2.0;\n}\n");
        assert_eq!(e, ["floats have no `%` operator"]);
    }

    #[test]
    fn a_remainder_of_two_integers_is_fine() {
        assert!(errors("fn main() {\n    let r = 7 % 2;\n}\n").is_empty());
    }

    #[test]
    fn a_remainder_with_an_unknown_operand_is_left_alone() {
        assert!(errors("fn f(x: Thing) {\n    let r = x % 2.0;\n}\n").is_empty());
    }

    #[test]
    fn iterating_a_str_directly_is_an_error() {
        let e = errors("fn main() {\n    let s = \"ano\";\n    for ch in s { print(ch); }\n}\n");
        assert_eq!(e, ["a `str` is not iterated directly"]);
    }

    #[test]
    fn iterating_a_non_str_is_left_alone() {
        assert!(errors("fn f(xs: Vec<i32>) {\n    for x in xs { print(x); }\n}\n").is_empty());
    }

    #[test]
    fn a_try_in_a_void_main_is_an_error() {
        let e = errors("fn main() {\n    let n = \"7\".parse::<i32>()?;\n}\n");
        assert_eq!(e, ["`?` in a `main` that returns `void`"]);
    }

    #[test]
    fn a_try_in_a_function_that_returns_checked_is_left_alone() {
        assert!(
            errors("fn load() -> Checked<i32, String> {\n    let n = read()?;\n    Ok(n)\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_try_in_a_function_that_returns_option_is_left_alone() {
        assert!(
            errors("fn load() -> Option<i32> {\n    let n = read()?;\n    Some(n)\n}\n").is_empty()
        );
    }

    #[test]
    fn a_try_in_a_function_that_returns_neither_is_an_error() {
        let e = errors("fn first() -> i32 {\n    let n = read()?;\n    n\n}\n");
        assert_eq!(
            e,
            ["`?` needs a function that returns an `Option` or a `Checked`"]
        );
    }

    #[test]
    fn a_try_in_a_closure_inside_void_main_is_left_alone() {
        assert!(errors("fn main() {\n    let f = fn() read()?;\n}\n").is_empty());
    }

    #[test]
    fn a_discarded_checked_result_is_an_error() {
        let e = errors(
            "fn save(n: i32) -> Checked<void, String> { Ok(void) }\nfn main() {\n    save(3);\n}\n",
        );
        assert_eq!(e, ["the `Checked` result of `save` is not used"]);
    }

    #[test]
    fn a_bound_or_propagated_checked_result_is_fine() {
        assert!(
            errors("fn save(n: i32) -> Checked<void, String> { Ok(void) }\nfn main() {\n    let _ = save(3);\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_call_to_a_non_checked_function_is_fine() {
        assert!(errors("fn log(n: i32) {}\nfn main() {\n    log(3);\n}\n").is_empty());
    }

    #[test]
    fn a_dot_path_through_a_type_is_an_error() {
        let e = errors(
            "struct Point { x: f64, y: f64 }\nfn main() {\n    let p = Point.new(1.0, 2.0);\n}\n",
        );
        assert_eq!(
            e,
            ["`Point` is a type, and a path through a type is written with `::`"]
        );
    }

    #[test]
    fn a_dot_on_a_value_is_fine() {
        assert!(
            errors("struct Point { x: f64, y: f64 }\nfn f(p: Point) -> f64 {\n    p.x\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_dot_on_a_local_that_shadows_a_type_name_is_fine() {
        assert!(
            errors("struct Point {}\nfn main() {\n    let point = make();\n    point.len();\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_match_missing_an_enum_variant_is_an_error() {
        let e = errors(
            "enum Direction { North, South, East, West }\nfn turn(d: Direction) -> i32 {\n    match d {\n        Direction::North => 0,\n        Direction::South => 1,\n        Direction::East => 2,\n    }\n}\n",
        );
        assert_eq!(e, ["this `match` does not cover `Direction::West`"]);
    }

    #[test]
    fn a_match_covering_every_variant_is_fine() {
        assert!(
            errors("enum Dir { N, S }\nfn f(d: Dir) -> i32 {\n    match d {\n        Dir::N => 0,\n        Dir::S => 1,\n    }\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_match_with_an_or_pattern_covers_both_variants() {
        assert!(
            errors("enum Dir { N, S, E }\nfn f(d: Dir) -> i32 {\n    match d {\n        Dir::N | Dir::S => 0,\n        Dir::E => 1,\n    }\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_match_with_a_catch_all_is_fine() {
        assert!(
            errors("enum Dir { N, S, E }\nfn f(d: Dir) -> i32 {\n    match d {\n        Dir::N => 0,\n        _ => 1,\n    }\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn a_usize_match_of_ranges_without_catch_all_is_an_error() {
        let e = errors("fn f(n: usize) -> i32 {\n    match n { 0..=9 => 1, 10.. => 2 }\n}\n");
        assert_eq!(
            e,
            ["this `match` does not cover every `usize`; ranges never cover `usize`"]
        );
    }

    #[test]
    fn an_all_guarded_int_match_is_an_error() {
        let e = errors(
            "fn f(n: i32) -> i32 {\n    match n {\n        x if x > 0 => 1,\n        x if x <= 0 => 2,\n    }\n}\n",
        );
        assert_eq!(
            e,
            ["this `match` does not cover every `i32`: a guard covers nothing"]
        );
    }

    #[test]
    fn a_bounded_int_match_of_ranges_is_left_alone() {
        // `u8` ranges may cover the whole type; proving it needs more than this stage.
        assert!(
            errors("fn f(b: u8) -> i32 {\n    match b { 0..=127 => 0, 128..=255 => 1 }\n}\n")
                .is_empty()
        );
    }

    #[test]
    fn an_int_match_with_a_catch_all_is_fine() {
        assert!(errors("fn f(n: i32) -> i32 {\n    match n { 0 => 0, _ => 1 }\n}\n").is_empty());
    }
}
