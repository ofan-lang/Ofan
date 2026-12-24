//! Types a function body and builds its tree (Parts 4 and 5).
//!
//! Inference is local to one body and goes in both directions: an expression whose type is
//! open gets a variable, and a later use may fix it. What an operation needs to know at its
//! point (the receiver of a method, the operands of an operator) must be known there (4.1).
//!
//! A body has three possible results. It is typed, it is wrong, or it uses something that
//! this stage does not support yet. The last one is never reported as an error.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::{self, BinOp, Expr as Ast, ExprKind, FmtPart, Ident, Lit, PatKind, UnOp};
use crate::diag::{Diagnostic, Span};
use crate::program::*;
use crate::tree::*;
use crate::types::SelfMode;

/// Types the body of a function.
pub fn type_fn(p: &Program, text: &str, id: FnId) -> Res<Body> {
    p.within(p.fns[id].library, || type_body(p, text, id))
}

fn type_body(p: &Program, text: &str, id: FnId) -> Res<Body> {
    let f = &p.fns[id];
    let sig = f.sig.clone()?;
    let Some(block) = &f.decl.body else {
        return unsupported(f.decl.name.span, "a function without a body");
    };
    let scope = Scope {
        generics: f.generics.clone(),
        self_ty: f.self_ty.clone(),
        ..Scope::default()
    };
    let mut c = Infer::new(p, text, scope, sig.needs.clone(), sig.ret.clone());
    let mut params = Vec::new();
    let mut tys = sig.params.iter();
    for param in &f.decl.params {
        match param {
            ast::Param::Receiver(..) => {
                let me = f.self_ty.clone().unwrap_or(Ty::Infer);
                let ty = match sig.receiver {
                    Some(SelfMode::Take) | None => me,
                    Some(SelfMode::Read) => Ty::reference(false, me),
                    Some(_) => Ty::reference(true, me),
                };
                let l = c.declare("self", ty);
                params.push((Pat::Bind(l), c.locals[l].ty));
            }
            ast::Param::Typed { pat, .. } => {
                let ty = tys.next().cloned().unwrap_or(Ty::Infer);
                let pat = c.pattern(pat, &ty, Site::Own, false)?;
                params.push((pat, c.ty(ty)));
            }
        }
    }
    let value = c.check_block(block, &sig.ret)?;
    c.finish(params, value)
}

/// Types every body of the program, and gives the first problem of each one.
pub fn check_bodies(p: &Program, text: &str) -> Vec<Stop> {
    let mut out: Vec<Stop> = p
        .adts
        .iter()
        .filter_map(|a| a.unsupported.clone())
        .collect();
    let bodies = p.fns.iter().enumerate();
    let bodies = bodies.filter(|(_, f)| !f.library && f.decl.body.is_some());
    out.extend(bodies.filter_map(|(id, _)| type_fn(p, text, id).err()));
    let consts = p.consts.iter().enumerate().filter(|(_, c)| !c.library);
    out.extend(consts.filter_map(|(id, _)| type_const(p, text, id).err()));
    out
}

/// Types the value of a constant.
pub fn type_const(p: &Program, text: &str, id: ConstId) -> Res<Body> {
    let k = &p.consts[id];
    p.within(k.library, || type_value(p, text, k))
}

fn type_value(p: &Program, text: &str, k: &Const) -> Res<Body> {
    let mut c = Infer::new(p, text, Scope::default(), Vec::new(), Ty::Void);
    let value = match k.ty.clone()? {
        Some(t) => c.check(&k.value, &t)?,
        None => c.infer(&k.value, None)?,
    };
    c.finish(Vec::new(), value)
}

#[derive(Debug, Clone)]
enum Var {
    Open,
    /// The type of an integer literal that no use has fixed yet.
    Int,
    Float,
    Is(Ty),
}

/// Where a pattern stands (5.8).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Site {
    /// `let`, `for` and parameters: the bindings own their parts.
    Own,
    /// `match`, `if let` and `while let`: a binding takes its part only when the arm uses
    /// it by value.
    Match,
}

struct Binding {
    local: LocalId,
    span: Span,
    /// Behind a reference: always a name for a part of the referent.
    through: bool,
    owned: bool,
}

struct Loop {
    label: Option<String>,
    left: bool,
}

struct Literal {
    value: i128,
    span: Span,
    ty: Ty,
}

struct Infer<'a> {
    p: &'a Program,
    text: &'a str,
    scope: Scope,
    env: Vec<Need>,
    ret: Ty,
    vars: Vec<Var>,
    types: Vec<Ty>,
    locals: Vec<Local>,
    names: Vec<HashMap<String, LocalId>>,
    /// Every loop of the body, and the ones that are open.
    loops: Vec<Loop>,
    open: Vec<LoopId>,
    calls: Vec<Callee>,
    needs: Vec<(Need, Span)>,
    /// Options of holes, with the type of the value.
    options: Vec<(Options, TyId, Span)>,
    literals: Vec<Literal>,
    /// Locals used by value, with the type of the part that is used.
    uses: Vec<(LocalId, TyId)>,
    bindings: Vec<Binding>,
    /// Literals that took their default type as the receiver of a method.
    defaulted: Vec<Span>,
    /// The entries that `map[key]` reads.
    entries: Vec<Span>,
    /// The first write to one of them.
    written: Option<Stop>,
    /// Open types that the argument of a call fixed, with the name of its function.
    fixed: HashMap<u32, String>,
    /// Type arguments that must be known at the end, with what has them.
    args: Vec<(TyId, Span, String)>,
}

fn error<T>(span: Span, message: impl Into<String>, help: impl Into<String>) -> Res<T> {
    let d = Diagnostic::error(span, message);
    let help = help.into();
    Err(Stop::Error(if help.is_empty() {
        d
    } else {
        d.with_help(help)
    }))
}

/// A function that a name or a method reaches, before its arguments are looked at.
struct Target {
    f: FnId,
    trait_: Option<TraitId>,
    args: Vec<Ty>,
}

impl<'a> Infer<'a> {
    fn new(p: &'a Program, text: &'a str, scope: Scope, env: Vec<Need>, ret: Ty) -> Infer<'a> {
        Infer {
            p,
            text,
            scope,
            env,
            ret,
            vars: Vec::new(),
            types: Vec::new(),
            locals: Vec::new(),
            names: vec![HashMap::new()],
            loops: Vec::new(),
            open: Vec::new(),
            calls: Vec::new(),
            needs: Vec::new(),
            options: Vec::new(),
            literals: Vec::new(),
            uses: Vec::new(),
            bindings: Vec::new(),
            defaulted: Vec::new(),
            entries: Vec::new(),
            written: None,
            fixed: HashMap::new(),
            args: Vec::new(),
        }
    }

    // ---- types ----

    fn var(&mut self, v: Var) -> Ty {
        self.vars.push(v);
        Ty::Var(self.vars.len() as u32 - 1)
    }

    fn fresh(&mut self) -> Ty {
        self.var(Var::Open)
    }

    /// Gives every `_` of a type a variable of its own.
    fn opened(&mut self, t: Ty) -> Ty {
        t.map(&mut |t| if t == Ty::Infer { self.fresh() } else { t })
    }

    fn written(&mut self, t: &ast::Type) -> Res<Ty> {
        let t = self.p.ty(t, &self.scope)?;
        Ok(self.opened(t))
    }

    /// The outer shape of a type, with its variables followed.
    fn shallow(&self, t: &Ty) -> Ty {
        let mut t = t.clone();
        loop {
            match &t {
                Ty::Var(v) => match &self.vars[*v as usize] {
                    Var::Is(to) => t = to.clone(),
                    _ => return t,
                },
                Ty::Proj(of, name) => {
                    let of = self.deep(of);
                    let was = Ty::Proj(Rc::new(of), name.clone());
                    let now = self.p.normal(&was, &self.env);
                    if now == was {
                        return now;
                    }
                    t = now;
                }
                _ => return t,
            }
        }
    }

    fn deep(&self, t: &Ty) -> Ty {
        t.map(&mut |t| match &t {
            Ty::Var(_) | Ty::Proj(..) => {
                let s = self.shallow(&t);
                if s == t { t } else { self.deep(&s) }
            }
            _ => t,
        })
    }

    /// The type of a call. An associated type of a literal type needs the type, so the
    /// literal takes its default type (4.1).
    fn settled(&mut self, t: Ty) -> Ty {
        let mut open = Vec::new();
        self.deep(&t).any(&mut |t| {
            if let Ty::Proj(of, _) = t
                && let Ty::Var(v) = **of
            {
                open.push(v as usize);
            }
            false
        });
        for v in open {
            self.vars[v] = match self.vars[v] {
                Var::Int => Var::Is(Ty::Int(IntTy::I32)),
                Var::Float => Var::Is(Ty::F64),
                _ => continue,
            };
        }
        t
    }

    /// The type as a message writes it. An open literal shows its default type.
    fn show(&self, t: &Ty) -> String {
        self.p.show(&self.closed(t))
    }

    /// The type with the defaults of 4.1 put in.
    fn closed(&self, t: &Ty) -> Ty {
        self.deep(t).map(&mut |t| match &t {
            Ty::Var(v) => match self.vars[*v as usize] {
                Var::Int => Ty::Int(IntTy::I32),
                Var::Float => Ty::F64,
                _ => t,
            },
            _ => t,
        })
    }

    fn unify(&mut self, a: &Ty, b: &Ty) -> bool {
        // An open type points at the variable of the other side, not at its value, so that
        // `blame` can find what fixed it.
        let (one, two) = (self.end(a), self.end(b));
        let (a, b) = (self.shallow(a), self.shallow(b));
        match (&a, &b) {
            _ if a == b => true,
            (Ty::Var(v), Ty::Var(w)) => {
                let (v, w) = (*v as usize, *w as usize);
                match (self.vars[v].clone(), self.vars[w].clone()) {
                    (Var::Open, _) => self.vars[v] = Var::Is(b),
                    (_, Var::Open) => self.vars[w] = Var::Is(a),
                    (Var::Int, Var::Int) | (Var::Float, Var::Float) => self.vars[v] = Var::Is(b),
                    _ => return false,
                }
                true
            }
            (Ty::Var(v), t) | (t, Ty::Var(v)) => {
                let other = if one == Ty::Var(*v) { two } else { one };
                let fits = match self.vars[*v as usize] {
                    Var::Int => matches!(t, Ty::Int(_)),
                    Var::Float => matches!(t, Ty::F32 | Ty::F64),
                    _ => !self.deep(t).any(&mut |p| *p == Ty::Var(*v)),
                };
                if fits {
                    self.vars[*v as usize] = Var::Is(other);
                }
                fits
            }
            (Ty::Ref(m, a), Ty::Ref(n, b)) => m == n && self.unify(a, b),
            (Ty::Slice(a), Ty::Slice(b)) => self.unify(a, b),
            (Ty::Array(a, m), Ty::Array(b, n)) => self.unify(a, b) && self.unify(m, n),
            (Ty::Tuple(x), Ty::Tuple(y)) if x.len() == y.len() => {
                x.iter().zip(y.iter()).all(|(a, b)| self.unify(a, b))
            }
            (Ty::Adt(i, x), Ty::Adt(j, y)) if i == j => {
                x.iter().zip(y.iter()).all(|(a, b)| self.unify(a, b))
            }
            (Ty::Fn(x, r), Ty::Fn(y, s)) if x.len() == y.len() => {
                x.iter().zip(y.iter()).all(|(a, b)| self.unify(a, b)) && self.unify(r, s)
            }
            _ => false,
        }
    }

    fn ty(&mut self, t: Ty) -> TyId {
        self.types.push(t);
        self.types.len() - 1
    }

    fn expr(&mut self, kind: Kind, ty: Ty, span: Span) -> Expr {
        let ty = self.ty(ty);
        Expr { kind, ty, span }
    }

    fn of(&self, e: &Expr) -> Ty {
        self.shallow(&self.types[e.ty])
    }

    fn src(&self, span: Span) -> &'a str {
        self.text.get(span.lo..span.hi).unwrap_or("this")
    }

    fn is_lang(&self, t: &Ty, name: &str) -> bool {
        matches!(t, Ty::Adt(id, _) if self.p.adts[*id].library && self.p.adts[*id].name == name)
    }

    fn reach(&mut self, callee: Callee) -> CallId {
        self.calls.push(callee);
        self.calls.len() - 1
    }

    fn need(&mut self, ty: &Ty, trait_: &str, span: Span) {
        let need = Need {
            ty: ty.clone(),
            trait_: self.p.lang_trait(trait_),
            args: Vec::new(),
            assoc: Vec::new(),
        };
        self.needs.push((need, span));
    }

    // ---- names ----

    /// Name resolution reports a name that nothing declares, so here it is only unknown.
    fn undeclared<T>(&self, name: &str, span: Span) -> Res<T> {
        unsupported(span, format!("the name `{name}`"))
    }

    fn declare(&mut self, name: &str, ty: Ty) -> LocalId {
        let ty = self.ty(ty);
        self.locals.push(Local {
            name: name.to_string(),
            ty,
            alias: false,
        });
        let id = self.locals.len() - 1;
        let scope = self.names.last_mut().expect("a scope is open");
        scope.insert(name.to_string(), id);
        id
    }

    fn lookup(&self, name: &str) -> Option<LocalId> {
        self.names.iter().rev().find_map(|s| s.get(name).copied())
    }

    // ---- known-type sites ----

    /// Types an expression at a place whose type is known, and converts it (4.5).
    fn check(&mut self, e: &Ast, want: &Ty) -> Res<Expr> {
        let x = self.infer(e, Some(want))?;
        self.coerce(x, want)
    }

    fn check_block(&mut self, b: &ast::Block, want: &Ty) -> Res<Expr> {
        let x = self.block(b, Some(want))?;
        self.coerce(x, want)
    }

    fn coerce(&mut self, mut e: Expr, want: &Ty) -> Res<Expr> {
        let (found, want) = (self.of(&e), self.shallow(want));
        if found == Ty::Never {
            return Ok(e);
        }
        if let (Ty::Ref(from, x), Ty::Ref(to, y)) = (&found, &want)
            && !matches!(self.shallow(y), Ty::Var(_))
            && (*from || !to)
        {
            let y = self.shallow(y);
            let mut steps = Vec::new();
            let mut at = self.shallow(x);
            while !self.same_head(&at, &y) {
                let (step, next) = match &at {
                    Ty::Ref(m, t) if *m || !to => (Convert::Inner, (**t).clone()),
                    t if self.is_lang(t, "String") && y == Ty::Str => (Convert::Text, Ty::Str),
                    Ty::Adt(_, ts) if self.is_lang(&at, "Vec") && matches!(y, Ty::Slice(_)) => {
                        (Convert::Elements, Ty::Slice(Rc::new(ts[0].clone())))
                    }
                    Ty::Array(t, _) if matches!(y, Ty::Slice(_)) => {
                        (Convert::Elements, Ty::Slice(t.clone()))
                    }
                    Ty::Adt(_, ts) if self.is_lang(&at, "Box") => (Convert::Boxed, ts[0].clone()),
                    _ => return self.mismatch(&e, &want),
                };
                at = self.shallow(&next);
                steps.push((step, at.clone()));
            }
            if !self.unify(&at, &y) {
                return self.mismatch(&e, &want);
            }
            // A place that holds a `&mut` lends what it points to and keeps it.
            if *from && let Kind::Read(place) = e.kind {
                let behind = self.shallow(x);
                let place = self.expr(Kind::Deref(place), behind.clone(), e.span);
                e = self.expr(
                    Kind::Borrow(Box::new(place)),
                    Ty::reference(*to, behind),
                    e.span,
                );
            }
            for (step, t) in steps {
                let span = e.span;
                e = self.expr(
                    Kind::Convert(step, Box::new(e)),
                    Ty::reference(*to, t),
                    span,
                );
            }
            return Ok(e);
        }
        if self.unify(&found, &want) {
            return Ok(e);
        }
        self.mismatch(&e, &want)
    }

    fn mismatch<T>(&self, e: &Expr, want: &Ty) -> Res<T> {
        let found = self.of(e);
        let (w, f) = (self.show(want), self.show(&found));
        if let Ty::Var(v) = &found
            && matches!(self.vars[*v as usize], Var::Int)
            && matches!(want, Ty::F32 | Ty::F64)
        {
            let help = format!("`{}.0`", self.src(e.span));
            return error(
                e.span,
                format!("expected `{w}`, found an integer literal"),
                help,
            );
        }
        let mut msg = format!("expected `{w}`, found `{f}`");
        // The literal that made the whole expression take its default type.
        let cause = self.defaulted.iter().find(|s| s.lo == e.span.lo);
        if let Some(lit) = cause.filter(|_| matches!((&found, want), (Ty::Int(_), Ty::Int(_)))) {
            let (l, whole) = (self.src(*lit), self.src(e.span));
            msg.push_str(&format!(
                ": `{l}` is `{f}` because a method is called on it"
            ));
            return error(e.span, msg, format!("`({l} as {w}){}`", &whole[l.len()..]));
        }
        if let (Ty::Tuple(a), Ty::Tuple(b)) = (&found, want)
            && a.len() == b.len()
            && a.iter()
                .chain(b.iter())
                .any(|t| matches!(self.shallow(t), Ty::Ref(..)))
        {
            msg.push_str("; a reference converts only as a whole value");
        }
        let help = match (&found, want) {
            (Ty::Int(a), Ty::Int(b)) if a.bits() < b.bits() => {
                format!("`{} as {}`", self.src(e.span), b.name())
            }
            (Ty::Ref(_, t), w) if self.shallow(t) == *w && self.p.is_copy(w, &self.env) => {
                format!("`*{}`", self.src(e.span))
            }
            (Ty::Ref(_, t), w) if self.shallow(t) == Ty::Str && self.is_lang(w, "String") => {
                format!("`{}.to_string()`", self.src(e.span))
            }
            (f, Ty::Ref(false, t)) if self.shallow(t) == *f => {
                format!("`&{}`", self.src(e.span))
            }
            (f, Ty::Ref(true, t)) if self.shallow(t) == *f => {
                format!("`&mut {}`", self.src(e.span))
            }
            _ => String::new(),
        };
        error(e.span, msg, help)
    }

    fn same_head(&self, a: &Ty, b: &Ty) -> bool {
        match (a, b) {
            (Ty::Var(_), _) | (_, Ty::Var(_)) => true,
            (Ty::Adt(i, _), Ty::Adt(j, _)) => i == j,
            (Ty::Int(i), Ty::Int(j)) => i == j,
            _ => std::mem::discriminant(a) == std::mem::discriminant(b),
        }
    }

    /// The type of an operand that an operation has to know at this point (4.1).
    fn known(&self, e: &Expr) -> Res<Ty> {
        match self.of(e) {
            Ty::Var(v) if matches!(self.vars[v as usize], Var::Open) => error(
                e.span,
                format!(
                    "the type of `{}` is not known at this point",
                    self.src(e.span)
                ),
                "write the type where the variable is declared",
            ),
            t => Ok(t),
        }
    }

    // ---- places ----

    /// Reads a place: a move, unless its type is Copy.
    fn read(&mut self, place: Expr) -> Expr {
        if !is_place(&place) {
            return place;
        }
        if let Some(root) = self.root(&place) {
            self.uses.push((root, place.ty));
        }
        Expr {
            ty: place.ty,
            span: place.span,
            kind: Kind::Read(Box::new(place)),
        }
    }

    /// The local that owns a place, when no reference is on the way.
    fn root(&self, place: &Expr) -> Option<LocalId> {
        match &place.kind {
            Kind::Local(l) => Some(*l),
            Kind::Field(b, _) => self.root(b),
            Kind::Deref(b) if !matches!(self.of(b), Ty::Ref(..)) => self.root(b),
            _ => None,
        }
    }

    /// Lowers an expression as a place, or as a value when it names none.
    fn place(&mut self, e: &Ast) -> Res<Expr> {
        match &e.kind {
            ExprKind::Paren(e) => self.place(e),
            ExprKind::SelfValue => {
                let Some(l) = self.lookup("self") else {
                    return error(e.span, "`self` is not declared", "");
                };
                let ty = self.types[self.locals[l].ty].clone();
                let local = self.expr(Kind::Local(l), ty.clone(), e.span);
                Ok(match (&ty, &self.scope.self_ty) {
                    // `self` and `mut self` name the receiver, not a reference to it.
                    (Ty::Ref(_, to), Some(me)) if **to == *me => {
                        self.expr(Kind::Deref(Box::new(local)), (**to).clone(), e.span)
                    }
                    _ => local,
                })
            }
            ExprKind::Path(p) => {
                if let [seg] = p.segments.as_slice()
                    && let Some(l) = self.lookup(&seg.name.name)
                {
                    let ty = self.types[self.locals[l].ty].clone();
                    return Ok(self.expr(Kind::Local(l), ty, e.span));
                }
                self.path(p, e.span)
            }
            ExprKind::Field(base, name) => {
                let base = self.place(base)?;
                self.field(base, name, e.span)
            }
            ExprKind::TupleField(base, i, _) => {
                let mut base = self.place(base)?;
                loop {
                    match self.known(&base)? {
                        Ty::Tuple(ts) => {
                            let Some(t) = ts.get(*i as usize) else {
                                let msg = format!(
                                    "`{}` has {} elements, and index {i} is out of range",
                                    self.show(&Ty::Tuple(ts.clone())),
                                    ts.len()
                                );
                                return error(e.span, msg, "");
                            };
                            let kind = Kind::Field(Box::new(base), *i);
                            return Ok(self.expr(kind, t.clone(), e.span));
                        }
                        t => match self.behind(base, &t) {
                            Ok(b) => base = b,
                            Err(_) => {
                                let msg = format!("`{}` is not a tuple", self.show(&t));
                                return error(e.span, msg, "");
                            }
                        },
                    }
                }
            }
            ExprKind::Index(base, index) => {
                let on = self.place(base)?;
                let t = self.known(&on)?;
                if !self.is_lang(t.peeled(), "HashMap") {
                    return self.index(on, index, e.span);
                }
                // A map reads through its trait `Index`.
                let name = Ident {
                    name: "at".to_string(),
                    span: e.span,
                };
                let found =
                    self.method_on(on, base, &name, None, std::slice::from_ref(index), e.span)?;
                let t = self.known(&found)?;
                self.entries.push(e.span);
                Ok(self.behind(found, &t).expect("`at` gives a reference"))
            }
            ExprKind::Unary(UnOp::Deref, inner) => {
                let inner = self.place(inner)?;
                let t = self.known(&inner)?;
                match self.behind(inner, &t) {
                    Ok(e2) => Ok(Expr { span: e.span, ..e2 }),
                    Err(_) => error(
                        e.span,
                        format!("`*` needs a reference, and this is `{}`", self.show(&t)),
                        "",
                    ),
                }
            }
            _ => self.infer(e, None),
        }
    }

    /// The place behind a reference or a `Box`.
    fn behind(&mut self, e: Expr, t: &Ty) -> Result<Expr, Box<Expr>> {
        let to = match t {
            Ty::Ref(_, to) => (**to).clone(),
            Ty::Adt(_, ts) if self.is_lang(t, "Box") => ts[0].clone(),
            _ => return Err(Box::new(e)),
        };
        let span = e.span;
        Ok(self.expr(Kind::Deref(Box::new(e)), to, span))
    }

    fn field(&mut self, mut base: Expr, name: &Ident, span: Span) -> Res<Expr> {
        let first = self.known(&base)?;
        loop {
            let t = self.known(&base)?;
            if let Ty::Adt(id, args) = &t {
                let adt = &self.p.adts[*id];
                if !adt.is_enum
                    && (!adt.library || self.text.is_empty())
                    && let Some(v) = adt.variants.first()
                    && let Some(i) = v.fields.iter().position(|(n, _)| *n == name.name)
                {
                    let ty = v.fields[i].1.subst(args);
                    return Ok(self.expr(Kind::Field(Box::new(base), i as u32), ty, span));
                }
            }
            match self.behind(base, &t) {
                Ok(b) => base = b,
                Err(_) => {
                    let msg = format!(
                        "`{}` has no field `{}`",
                        self.show(first.peeled()),
                        name.name
                    );
                    return error(name.span, msg, "");
                }
            }
        }
    }

    fn index(&mut self, mut base: Expr, index: &Ast, span: Span) -> Res<Expr> {
        loop {
            let t = self.known(&base)?;
            let elem = match &t {
                Ty::Array(t, _) | Ty::Slice(t) => (**t).clone(),
                Ty::Adt(_, ts) if self.is_lang(&t, "Vec") => ts[0].clone(),
                Ty::Str => Ty::Str,
                _ if self.is_lang(&t, "String") => Ty::Str,
                _ => match self.behind(base, &t) {
                    Ok(b) => {
                        base = b;
                        continue;
                    }
                    Err(_) => {
                        return unsupported(span, format!("an index on `{}`", self.show(&t)));
                    }
                },
            };
            if let ExprKind::Range { lo, hi, inclusive } = &index.kind {
                let bound = self.var(Var::Int);
                let mut end = |b: &Option<Box<Ast>>| -> Res<Option<Box<Expr>>> {
                    match b {
                        None => Ok(None),
                        Some(b) => Ok(Some(Box::new(self.check(b, &bound)?))),
                    }
                };
                let kind = Kind::Slice {
                    lo: end(lo)?,
                    hi: end(hi)?,
                    base: Box::new(base),
                    inclusive: *inclusive,
                };
                let part = if elem == Ty::Str {
                    Ty::Str
                } else {
                    Ty::Slice(Rc::new(elem))
                };
                let view = self.expr(kind, Ty::reference(true, part.clone()), span);
                return Ok(self.expr(Kind::Deref(Box::new(view)), part, span));
            }
            if elem == Ty::Str {
                let s = self.src(base.span);
                let i = self.src(index.span);
                return error(
                    span,
                    "a `str` is not indexed by position",
                    format!(
                        "`{s}.as_bytes()[{i}]` for a byte, or `{s}.chars().nth({i})` for a character"
                    ),
                );
            }
            let i = self.infer(index, None)?;
            match self.known(&i)? {
                Ty::Int(_) => {}
                Ty::Var(v) if matches!(self.vars[v as usize], Var::Int) => {
                    if let (Kind::Int(n), Ty::Array(_, len)) = (&i.kind, &t)
                        && let Ty::Len(len) = self.shallow(len)
                        && *n >= i128::from(len)
                    {
                        let msg =
                            format!("index {n} is out of range for an array of {len} elements");
                        return error(span, msg, "");
                    }
                    // A literal index takes its default type (4.7).
                    let d = Ty::Int(IntTy::I32);
                    self.vars[v as usize] = Var::Is(d);
                }
                t => {
                    let msg = format!("an index is an integer, and this is `{}`", self.show(&t));
                    return error(index.span, msg, "");
                }
            }
            return Ok(self.expr(Kind::Index(Box::new(base), Box::new(i)), elem, span));
        }
    }

    // ---- paths ----

    /// A path that is not a local: a constant, a variant or a length parameter.
    fn path(&mut self, p: &ast::Path, span: Span) -> Res<Expr> {
        if let Some((id, v, args)) = self.variant(p)? {
            let form = self.p.adts[id].variants[v].form;
            if form != Form::Unit {
                if form == Form::Tuple {
                    return unsupported(span, "a variant used as a function value");
                }
                let msg = format!("`{}` needs its fields", self.src(span));
                return error(span, msg, "");
            }
            let kind = Kind::Make {
                adt: id,
                variant: v as u32,
                fields: Vec::new(),
                base: None,
            };
            return Ok(self.expr(kind, Ty::Adt(id, args.into()), span));
        }
        if let [seg] = p.segments.as_slice() {
            let name = seg.name.name.as_str();
            if let Some(i) = self.scope.generics.iter().rposition(|g| **g == *name) {
                return Ok(self.expr(Kind::Length(i as u32), Ty::Int(IntTy::Usize), span));
            }
            return match self.p.name(name) {
                Some(Name::Const(c)) => {
                    let ty = match self.p.consts[*c].ty.clone()? {
                        Some(t) => t,
                        None => return unsupported(span, "a `const` without a type"),
                    };
                    Ok(self.expr(Kind::Const(*c), ty, span))
                }
                Some(Name::Fn(id)) => self.fn_value(*id, span),
                Some(Name::Other(_, what)) => unsupported(span, *what),
                Some(_) => error(span, format!("`{name}` is a type, not a value"), ""),
                None if is_prelude(name) => unsupported(
                    span,
                    format!("`{name}`, which the library does not have yet"),
                ),
                None => self.undeclared(name, span),
            };
        }
        // `i32::MAX` and the like.
        if let [t, c] = p.segments.as_slice()
            && let Some(i) = IntTy::from_name(&t.name.name)
        {
            let n = match c.name.name.as_str() {
                "MAX" => Some(i.max()),
                "MIN" => Some(i.min()),
                _ => None,
            };
            if let Some(n) = n {
                return Ok(self.expr(Kind::Int(n), Ty::Int(i), span));
            }
        }
        unsupported(span, format!("the path `{}`", self.src(span)))
    }

    /// The variant a path names, with the arguments of its enum.
    fn variant(&mut self, p: &ast::Path) -> Res<Option<(AdtId, usize, Vec<Ty>)>> {
        let last = &p.segments[p.segments.len() - 1];
        let (id, v, seg) = match p.segments.as_slice() {
            [one] => match self.p.bare_variant(&one.name.name) {
                Some((id, v)) => (id, v, one),
                None => return Ok(None),
            },
            [.., owner, last] => {
                let id = match self.p.name(&owner.name.name) {
                    Some(Name::Adt(id)) => *id,
                    _ if owner.name.name == "Self" => match &self.scope.self_ty {
                        Some(Ty::Adt(id, _)) => *id,
                        _ => return Ok(None),
                    },
                    _ => return Ok(None),
                };
                let adt = &self.p.adts[id];
                if !adt.is_enum {
                    return Ok(None);
                }
                match adt.variants.iter().position(|v| v.name == last.name.name) {
                    Some(v) => (id, v, owner),
                    None => return Ok(None),
                }
            }
            [] => return Ok(None),
        };
        if let Some(Stop::Unsupported(..)) = &self.p.adts[id].unsupported {
            return unsupported(last.name.span, "a field type of this enum");
        }
        let args = self.segment_args(seg, self.p.adts[id].params.len())?;
        Ok(Some((id, v, args)))
    }

    /// The arguments written after `::` in a segment, or fresh ones.
    fn segment_args(&mut self, seg: &ast::PathSegment, count: usize) -> Res<Vec<Ty>> {
        self.generic_args(seg.args.as_deref(), count, seg.name.span)
    }

    fn generic_args(
        &mut self,
        written: Option<&[ast::GenericArg]>,
        count: usize,
        span: Span,
    ) -> Res<Vec<Ty>> {
        let Some(written) = written else {
            return Ok((0..count).map(|_| self.fresh()).collect());
        };
        for a in written {
            if let ast::GenericArg::Type(t) = a
                && let ast::TypeKind::Path(p) = &t.kind
                && let [seg] = p.segments.as_slice()
                && let name = seg.name.name.as_str()
                && self.p.ty(t, &self.scope).is_err()
                && self.p.name(name).is_none()
                && name.starts_with(|c: char| c.is_ascii_lowercase())
            {
                let msg = "`::<...>` takes type parameters only; regions are always inferred";
                return error(t.span, msg, "");
            }
        }
        if written.len() != count {
            let msg = format!(
                "{count} generic arguments are needed, and {} are given",
                written.len()
            );
            return error(span, msg, "");
        }
        written
            .iter()
            .map(|a| match a {
                ast::GenericArg::Type(t) => self.written(t),
                ast::GenericArg::Const(e) => self.p.len(e, &self.scope),
                ast::GenericArg::Rest(s) => unsupported(*s, "`..` as an argument"),
            })
            .collect()
    }

    // ---- blocks and statements ----

    fn block(&mut self, b: &ast::Block, want: Option<&Ty>) -> Res<Expr> {
        self.names.push(HashMap::new());
        let mut stmts = Vec::new();
        let mut never = false;
        for s in &b.stmts {
            let s = self.stmt(s)?;
            let e = match &s {
                Stmt::Let { init, .. } => init.as_ref(),
                Stmt::Expr(e) => Some(e),
            };
            never |= e.is_some_and(|e| self.of(e) == Ty::Never);
            stmts.push(s);
        }
        let tail = match (&b.tail, want) {
            (None, _) => None,
            (Some(t), Some(want)) => Some(Box::new(self.check(t, want)?)),
            (Some(t), None) => Some(Box::new(self.infer(t, None)?)),
        };
        self.names.pop();
        let ty = match &tail {
            Some(t) => self.of(t),
            None if never => Ty::Never,
            None => Ty::Void,
        };
        Ok(self.expr(Kind::Block(stmts, tail), ty, b.span))
    }

    fn stmt(&mut self, s: &ast::Stmt) -> Res<Stmt> {
        match &s.kind {
            ast::StmtKind::Let { pat, ty, init } => {
                let want = ty.as_ref().map(|t| self.written(t)).transpose()?;
                let bare = matches!(pat.kind, PatKind::Name { .. });
                let init = match (init, &want) {
                    (None, _) => None,
                    (Some(e), Some(t)) => Some(self.check(e, t)?),
                    (Some(e), None) if bare => Some(self.infer(e, None)?),
                    // A pattern takes only the parts that it binds.
                    (Some(e), None) => Some(self.place(e)?),
                };
                let ty = match (&init, want) {
                    (_, Some(t)) => t,
                    (Some(e), None) => self.of(e),
                    (None, None) => self.fresh(),
                };
                let root = init
                    .as_ref()
                    .filter(|e| is_place(e))
                    .and_then(|e| self.root(e));
                let pat = self.pattern(pat, &ty, Site::Own, false)?;
                if let Some(root) = root {
                    let mut bound = Vec::new();
                    pat.bindings(&mut bound);
                    self.uses
                        .extend(bound.iter().map(|l| (root, self.locals[*l].ty)));
                }
                Ok(Stmt::Let { pat, init })
            }
            ast::StmtKind::Const(c) => {
                let want = c.ty.as_ref().map(|t| self.written(t)).transpose()?;
                let init = match &want {
                    Some(t) => self.check(&c.value, t)?,
                    None => self.infer(&c.value, None)?,
                };
                let ty = self.of(&init);
                let pat = match &c.name {
                    Some(n) => Pat::Bind(self.declare(&n.name, ty)),
                    None => Pat::Any,
                };
                Ok(Stmt::Let {
                    pat,
                    init: Some(init),
                })
            }
            ast::StmtKind::Expr { expr, .. } => {
                let e = self.infer(expr, None)?;
                if self.is_lang(&self.of(&e), "Checked") {
                    let what = match &expr.kind {
                        ExprKind::Call(f, _) => self.src(f.span).to_string(),
                        ExprKind::MethodCall { name, .. } => name.name.clone(),
                        _ => self.src(expr.span).to_string(),
                    };
                    return error(
                        expr.span,
                        format!("the `Checked` result of `{what}` is not used"),
                        format!(
                            "propagate it with `?`, or discard it on purpose with `let _ = {};`",
                            self.src(expr.span)
                        ),
                    );
                }
                Ok(Stmt::Expr(e))
            }
        }
    }

    // ---- expressions ----

    /// Types an expression as a value. `want` is a hint: the caller converts the result.
    fn infer(&mut self, e: &Ast, want: Option<&Ty>) -> Res<Expr> {
        let span = e.span;
        match &e.kind {
            ExprKind::Paren(e) => self.infer(e, want),
            ExprKind::Path(_)
            | ExprKind::SelfValue
            | ExprKind::Field(..)
            | ExprKind::TupleField(..)
            | ExprKind::Index(..)
            | ExprKind::Unary(UnOp::Deref, _) => {
                let place = self.place(e)?;
                if matches!(self.of(&place), Ty::Str | Ty::Slice(_)) {
                    let msg = format!("`{}` has no size known here", self.show(&self.of(&place)));
                    return error(span, msg, format!("`&{}`", self.src(span)));
                }
                Ok(self.read(place))
            }
            ExprKind::Lit(l) => self.literal(l, span, false),
            ExprKind::Format(parts) => self.format(parts, span),
            ExprKind::Tuple(es) => {
                let wants = match want.map(|w| self.shallow(w)) {
                    Some(Ty::Tuple(ts)) if ts.len() == es.len() => Some(ts),
                    _ => None,
                };
                let mut out = Vec::new();
                for (i, e) in es.iter().enumerate() {
                    // The elements are no site of a conversion, so they only get a hint.
                    let x = self.infer(e, wants.as_ref().map(|ts| &ts[i]))?;
                    out.push(x);
                }
                let ty = Ty::tuple(out.iter().map(|e| self.of(e)).collect());
                Ok(self.expr(Kind::List(out), ty, span))
            }
            ExprKind::Array(es) => {
                let elem = match want.map(|w| self.shallow(w)) {
                    Some(Ty::Array(t, _)) => (*t).clone(),
                    Some(Ty::Slice(t)) => (*t).clone(),
                    _ => self.fresh(),
                };
                let out: Res<Vec<_>> = es.iter().map(|e| self.check(e, &elem)).collect();
                let len = Rc::new(Ty::Len(es.len() as u64));
                Ok(self.expr(Kind::List(out?), Ty::Array(Rc::new(elem), len), span))
            }
            ExprKind::ArrayRepeat { len, value } => {
                let len = self.p.len(len, &self.scope)?;
                let elem = match want.map(|w| self.shallow(w)) {
                    Some(Ty::Array(t, _)) => (*t).clone(),
                    _ => self.fresh(),
                };
                let x = self.check(value, &elem)?;
                self.need(&elem, "Copy", value.span);
                let ty = Ty::Array(Rc::new(elem), Rc::new(len));
                Ok(self.expr(Kind::Repeat(Box::new(x)), ty, span))
            }
            ExprKind::Struct { path, fields, base } => {
                self.struct_literal(path, fields, base.as_deref(), want, span)
            }
            ExprKind::Unary(op, inner) => self.unary(*op, inner, want, span),
            ExprKind::Binary(op, a, b) => self.binary(*op, a, b, span),
            ExprKind::Assign(op, a, b) => self.assign(*op, a, b, span),
            ExprKind::Cast(e, t) => self.cast(e, t, span),
            ExprKind::Range { lo, hi, inclusive } => {
                let (Some(lo), Some(hi)) = (lo, hi) else {
                    let msg = format!(
                        "`{}` is not a value; a range with a missing bound is valid only as an index or a pattern",
                        self.src(span)
                    );
                    return error(span, msg, "write the index form");
                };
                let t = self.var(Var::Int);
                let lo = self.check(lo, &t)?;
                let hi = self.check(hi, &t)?;
                let name = if *inclusive {
                    "RangeInclusive"
                } else {
                    "Range"
                };
                let id = self.p.lang(name);
                let mut fields = vec![(0, lo), (1, hi)];
                if *inclusive {
                    fields.push((2, self.expr(Kind::Bool(false), Ty::Bool, span)));
                }
                let kind = Kind::Make {
                    adt: id,
                    variant: 0,
                    fields,
                    base: None,
                };
                Ok(self.expr(kind, Ty::Adt(id, vec![t].into()), span))
            }
            ExprKind::Call(f, args) => self.call(f, args, want, span),
            ExprKind::MethodCall {
                receiver,
                name,
                generics,
                args,
            } => self.method(receiver, name, generics.as_deref(), args, span),
            ExprKind::Try(e) => self.try_(e, span),
            ExprKind::Block(b) => self.block(b, want),
            ExprKind::Unsafe(b) => unsupported(b.span, "`unsafe` blocks"),
            ExprKind::If { cond, then, else_ } => {
                self.names.push(HashMap::new());
                let cond = self.cond(cond)?;
                let Some(else_) = else_ else {
                    let then = self.block(then, None)?;
                    self.names.pop();
                    let t = self.of(&then);
                    if t != Ty::Never && !self.unify(&t, &Ty::Void) {
                        let msg = format!(
                            "this branch has type `{}`, and an `if` without `else` has type `void`",
                            self.show(&t)
                        );
                        return error(then.span, msg, "add an `else` branch");
                    }
                    let kind = Kind::If(Box::new(cond), Box::new(then), None);
                    return Ok(self.expr(kind, Ty::Void, span));
                };
                let mut ty = None;
                let then = self.block(then, want)?;
                self.names.pop();
                let then = self.branch(then, want, &mut ty, "the branches of this `if`")?;
                let other = self.infer(else_, want)?;
                let other = self.branch(other, want, &mut ty, "the branches of this `if`")?;
                let kind = Kind::If(Box::new(cond), Box::new(then), Some(Box::new(other)));
                Ok(self.expr(kind, ty.unwrap_or(Ty::Never), span))
            }
            ExprKind::Match(e, arms) => {
                let on = self.place(e)?;
                let on_ty = self.known(&on)?;
                let mut ty = None;
                let mut out = Vec::new();
                for arm in arms {
                    self.names.push(HashMap::new());
                    let pat = self.pattern(&arm.pat, &on_ty, Site::Match, false)?;
                    let guard = match &arm.guard {
                        Some(g) => Some(self.check(g, &Ty::Bool)?),
                        None => None,
                    };
                    let body = self.infer(&arm.body, want)?;
                    let body = self.branch(body, want, &mut ty, "the arms of this `match`")?;
                    self.names.pop();
                    out.push(Arm { pat, guard, body });
                }
                crate::cover::check(self.p, &self.closed(&on_ty), &out, span)?;
                let kind = Kind::Match(Box::new(on), out);
                Ok(self.expr(kind, ty.unwrap_or(Ty::Never), span))
            }
            ExprKind::Loop(label, b) => {
                let id = self.enter(label);
                let body = self.check_block(b, &Ty::Void)?;
                self.open.pop();
                let ty = if self.loops[id].left {
                    Ty::Void
                } else {
                    Ty::Never
                };
                Ok(self.expr(Kind::Loop(id, Box::new(body)), ty, span))
            }
            ExprKind::While(label, cond, b) => {
                self.names.push(HashMap::new());
                let cond = self.cond(cond)?;
                let id = self.enter(label);
                let body = self.check_block(b, &Ty::Void)?;
                self.open.pop();
                self.names.pop();
                let kind = Kind::While(id, Box::new(cond), Box::new(body));
                Ok(self.expr(kind, Ty::Void, span))
            }
            ExprKind::For {
                label,
                pat,
                iter,
                body,
            } => self.for_(label, pat, iter, body, span),
            ExprKind::Closure { .. } => unsupported(span, "closures"),
            ExprKind::Return(e) => {
                let ret = self.ret.clone();
                let e = match e {
                    Some(e) => Some(Box::new(self.check(e, &ret)?)),
                    None if !self.unify(&ret, &Ty::Void) => {
                        let msg = format!("`return` needs a value of type `{}`", self.show(&ret));
                        return error(span, msg, "");
                    }
                    None => None,
                };
                Ok(self.expr(Kind::Return(e), Ty::Never, span))
            }
            ExprKind::Break(label) => {
                let id = self.target(label, span)?;
                self.loops[id].left = true;
                Ok(self.expr(Kind::Break(id), Ty::Never, span))
            }
            ExprKind::Continue(label) => {
                let id = self.target(label, span)?;
                Ok(self.expr(Kind::Continue(id), Ty::Never, span))
            }
        }
    }

    fn enter(&mut self, label: &Option<Ident>) -> LoopId {
        self.loops.push(Loop {
            label: label.as_ref().map(|l| l.name.clone()),
            left: false,
        });
        self.open.push(self.loops.len() - 1);
        self.loops.len() - 1
    }

    fn target(&self, label: &Option<Ident>, span: Span) -> Res<LoopId> {
        let found = self.open.iter().rev().find(|id| match label {
            None => true,
            Some(l) => self.loops[**id].label.as_ref() == Some(&l.name),
        });
        match (found, label) {
            (Some(id), _) => Ok(*id),
            (None, Some(l)) => error(
                l.span,
                format!("no enclosing loop is named `{}`", l.name),
                "",
            ),
            (None, None) => error(span, "this is not inside a loop", ""),
        }
    }

    /// Joins the type of one branch with the ones before it (5.1).
    fn branch(&mut self, e: Expr, want: Option<&Ty>, ty: &mut Option<Ty>, what: &str) -> Res<Expr> {
        if let Some(want) = want {
            let e = self.coerce(e, want)?;
            if self.of(&e) != Ty::Never {
                *ty = Some(want.clone());
            }
            return Ok(e);
        }
        let t = self.of(&e);
        if t == Ty::Never {
            return Ok(e);
        }
        match ty {
            None => *ty = Some(t),
            Some(first) => {
                let first = first.clone();
                if !self.unify(&first, &t) {
                    let (a, b) = (self.show(&first), self.show(&t));
                    let msg = format!("{what} have different types: `{a}` and `{b}`");
                    return error(
                        e.span,
                        msg,
                        "convert one branch, or write the type at the `let`",
                    );
                }
            }
        }
        Ok(e)
    }

    fn cond(&mut self, c: &ast::Cond) -> Res<Cond> {
        Ok(match c {
            ast::Cond::Expr(e) => Cond::Expr(self.check(e, &Ty::Bool)?),
            ast::Cond::Let(pat, e) => {
                let on = self.place(e)?;
                let ty = self.known(&on)?;
                Cond::Let(self.pattern(pat, &ty, Site::Match, false)?, on)
            }
        })
    }

    fn literal(&mut self, l: &Lit, span: Span, negative: bool) -> Res<Expr> {
        Ok(match l {
            Lit::Int { value, text } => {
                let ty = self.var(Var::Int);
                let Some(n) = value.and_then(|n| i128::try_from(n).ok()) else {
                    return error(span, format!("`{text}` does not fit any integer type"), "");
                };
                let n = if negative { -n } else { n };
                self.literals.push(Literal {
                    value: n,
                    span,
                    ty: ty.clone(),
                });
                self.expr(Kind::Int(n), ty, span)
            }
            Lit::Float { value, .. } => {
                let ty = self.var(Var::Float);
                let x = if negative { -value } else { *value };
                self.expr(Kind::Float(x), ty, span)
            }
            Lit::Str(s) => {
                let ty = Ty::reference(false, Ty::Str);
                self.expr(Kind::Str(Rc::new(s.clone())), ty, span)
            }
            Lit::Char(c) => self.expr(Kind::Char(*c), Ty::Char, span),
            Lit::Bool(b) => self.expr(Kind::Bool(*b), Ty::Bool, span),
            Lit::Void => self.expr(Kind::Void, Ty::Void, span),
        })
    }

    fn format(&mut self, parts: &[FmtPart], span: Span) -> Res<Expr> {
        let mut out = Vec::new();
        for part in parts {
            match part {
                FmtPart::Text(s) => out.push(Part::Text(s.clone())),
                FmtPart::Hole {
                    expr,
                    options,
                    span,
                } => {
                    let value = self.place(expr)?;
                    let ty = self.of(&value);
                    let options = options.as_deref().map(Options::read).unwrap_or_default();
                    let debug = options.form == Some('?');
                    self.need(&ty, if debug { "Debug" } else { "Display" }, *span);
                    self.options.push((options.clone(), value.ty, *span));
                    let value = self.borrow(value, false);
                    out.push(Part::Hole { value, options });
                }
            }
        }
        Ok(self.expr(Kind::Format(out), Ty::Format, span))
    }

    /// Notes a write to a place. An entry that `map[key]` gives is only read.
    fn write(&mut self, place: &Expr) {
        match &place.kind {
            Kind::Field(base, _) | Kind::Index(base, _) => self.write(base),
            Kind::Deref(e) if self.entries.contains(&e.span) && self.written.is_none() => {
                let at = self.src(e.span);
                let (map, key) = at.trim_end_matches(']').split_once('[').unwrap_or((at, ""));
                let msg = "`map[key]` only reads an entry";
                let help = format!(
                    "`{map}.insert(...)` writes one, and `{map}.get_mut({key})` changes one that is there"
                );
                self.written = error::<()>(place.span, msg, help).err();
            }
            _ => {}
        }
    }

    fn borrow(&mut self, e: Expr, mutable: bool) -> Expr {
        if mutable {
            self.write(&e);
        }
        let (ty, span) = (self.of(&e), e.span);
        self.expr(Kind::Borrow(Box::new(e)), Ty::reference(mutable, ty), span)
    }

    fn unary(&mut self, op: UnOp, inner: &Ast, want: Option<&Ty>, span: Span) -> Res<Expr> {
        match op {
            UnOp::Ref | UnOp::RefMut => {
                let hint = match want.map(|w| self.shallow(w)) {
                    Some(Ty::Ref(_, t)) => Some((*t).clone()),
                    _ => None,
                };
                let e = match &strip(inner).kind {
                    ExprKind::Path(_)
                    | ExprKind::SelfValue
                    | ExprKind::Field(..)
                    | ExprKind::TupleField(..)
                    | ExprKind::Index(..)
                    | ExprKind::Unary(UnOp::Deref, _) => self.place(inner)?,
                    _ => self.infer(inner, hint.as_ref())?,
                };
                let e = self.borrow(e, op == UnOp::RefMut);
                Ok(Expr { span, ..e })
            }
            UnOp::Copy => {
                let e = self.place(inner)?;
                let ty = self.of(&e);
                self.need(&ty, "Copy", span);
                Ok(self.expr(Kind::CopyOf(Box::new(e)), ty, span))
            }
            UnOp::RawConst | UnOp::RawMut => unsupported(span, "raw pointers"),
            UnOp::Neg
                if matches!(
                    inner.kind,
                    ExprKind::Lit(Lit::Int { .. } | Lit::Float { .. })
                ) =>
            {
                let ExprKind::Lit(l) = &inner.kind else {
                    unreachable!("the guard says so")
                };
                self.literal(l, span, true)
            }
            _ => {
                let e = self.place(inner)?;
                let t = self.known(&e)?;
                let int = matches!(&t, Ty::Int(_))
                    || matches!(&t, Ty::Var(v) if matches!(self.vars[*v as usize], Var::Int));
                let float = matches!(&t, Ty::F32 | Ty::F64)
                    || matches!(&t, Ty::Var(v) if matches!(self.vars[*v as usize], Var::Float));
                let written = self.src(inner.span);
                let ok = match op {
                    UnOp::Neg | UnOp::SatNeg if matches!(&t, Ty::Int(i) if !i.signed()) => {
                        let msg = "unary `-` is valid only on signed types";
                        return error(span, msg, "");
                    }
                    UnOp::Neg => int || float,
                    UnOp::SatNeg | UnOp::WrapNeg | UnOp::BitNot => int,
                    UnOp::Not if int => {
                        let msg = format!(
                            "`!` is the logical not of a `bool`; `{written}` is a `{}`",
                            self.show(&t)
                        );
                        let help =
                            format!("`{written} == 0` tests for zero; `~{written}` flips the bits");
                        return error(span, msg, help);
                    }
                    UnOp::Not => t == Ty::Bool,
                    _ => false,
                };
                if ok {
                    let e = self.read(e);
                    return Ok(self.expr(Kind::Unary(op, Box::new(e)), t, span));
                }
                let (trait_, name) = match op {
                    UnOp::Neg => ("Neg", "neg"),
                    UnOp::Not => ("Not", "not"),
                    UnOp::BitNot => ("BitNot", "bit_not"),
                    _ => return unsupported(span, format!("this operator on `{}`", self.show(&t))),
                };
                let me = self.borrow(e, false);
                self.operator(trait_, name, &t, None, vec![me], span)
            }
        }
    }

    /// A call to the trait of an operator, on a type that is not a number (5.2).
    fn operator(
        &mut self,
        trait_: &str,
        method: &str,
        t: &Ty,
        rhs: Option<&Ty>,
        args: Vec<Expr>,
        span: Span,
    ) -> Res<Expr> {
        let tr = self.p.lang_trait(trait_);
        let targs: Vec<Ty> = rhs.iter().map(|t| self.closed(t)).collect();
        let found = self.p.implements(&self.closed(t), tr, &targs, &self.env);
        let out = match &found {
            Some(Found::Impl(id, binds)) => {
                let i = &self.p.impls[*id];
                let out = i.assoc.iter().find(|(n, _)| **n == *"Output");
                out.map(|(_, t)| t.subst(binds))
            }
            Some(Found::Bound(_)) => {
                let need = self.p.bound(t, tr, &self.env);
                need.and_then(|n| n.assoc.into_iter().find(|(n, _)| **n == *"Output"))
                    .map(|(_, t)| t)
            }
            _ => None,
        };
        let Some(out) = out else {
            let t = self.show(t);
            let msg = match rhs {
                Some(r) => format!("`{t}` does not implement `{trait_}<{}>`", self.show(r)),
                None => format!("`{t}` does not implement `{trait_}`"),
            };
            return error(span, msg, "");
        };
        let mut ids = vec![self.ty(t.clone())];
        ids.extend(rhs.map(|r| self.ty(r.clone())));
        let f = self.p.traits[tr].fns[method];
        let call = self.reach(Callee::Trait(tr, f, ids));
        Ok(self.expr(Kind::Call(call, args), out, span))
    }

    fn binary(&mut self, op: BinOp, a: &Ast, b: &Ast, span: Span) -> Res<Expr> {
        if matches!(op, BinOp::And | BinOp::Or) {
            let a = Box::new(self.check(a, &Ty::Bool)?);
            let b = Box::new(self.check(b, &Ty::Bool)?);
            let kind = if op == BinOp::And {
                Kind::And(a, b)
            } else {
                Kind::Or(a, b)
            };
            return Ok(self.expr(kind, Ty::Bool, span));
        }
        let x = self.place(a)?;
        let y = self.place(b)?;
        self.known_at(&x, op)?;
        self.known_at(&y, op)?;
        if op.is_comparison() {
            return self.compare(op, x, y, span);
        }
        self.arithmetic(op, x, y, span)
    }

    fn known_at(&self, e: &Expr, op: BinOp) -> Res<()> {
        if self.known(e).is_err() {
            return error(
                e.span,
                format!(
                    "the type of `{}` is not known at `{}`",
                    self.src(e.span),
                    op.as_str()
                ),
                "write the type where the variable is declared",
            );
        }
        Ok(())
    }

    fn compare(&mut self, op: BinOp, x: Expr, y: Expr, span: Span) -> Res<Expr> {
        let mut peel = |mut e: Expr| {
            while let Ty::Ref(_, to) = self.of(&e) {
                let span = e.span;
                e = self.expr(Kind::Deref(Box::new(e)), (*to).clone(), span);
            }
            e
        };
        let (x, y) = (peel(x), peel(y));
        let (a, b) = (self.of(&x), self.of(&y));
        let text = |t: &Ty| *t == Ty::Str || self.is_lang(t, "String");
        let trait_ = if matches!(op, BinOp::Eq | BinOp::Ne) {
            "Equal"
        } else {
            "Compare"
        };
        if !(text(&a) && text(&b)) {
            if self.same_head(&a, &b) && self.unify(&a, &b) {
                self.need(&a, trait_, span);
            } else {
                let tr = self.p.lang_trait(trait_);
                let rhs = [self.closed(&b)];
                if self
                    .p
                    .implements(&self.closed(&a), tr, &rhs, &self.env)
                    .is_none()
                {
                    return self.different(&x, &y, op, span);
                }
            }
        }
        let kind = Kind::Compare(op, Box::new(x), Box::new(y));
        Ok(self.expr(kind, Ty::Bool, span))
    }

    fn different<T>(&self, x: &Expr, y: &Expr, op: BinOp, span: Span) -> Res<T> {
        let (a, b) = (self.of(x), self.of(y));
        let (s, t) = (self.src(x.span), self.src(y.span));
        let help = match (&a, &b) {
            (Ty::Int(i), Ty::Int(j)) if i.bits() < j.bits() => {
                let whole = |x: String| format!("{x} {} {t}", op.as_str());
                widen(
                    converted(s, *i, *j).map(whole),
                    whole(format!("({s} as {})", j.name())),
                )
            }
            (Ty::Int(i), Ty::Int(j)) if i.bits() > j.bits() => {
                let whole = |y: String| format!("{s} {} {y}", op.as_str());
                widen(
                    converted(t, *j, *i).map(whole),
                    whole(format!("({t} as {})", i.name())),
                )
            }
            _ => String::new(),
        };
        let msg = format!(
            "`{}` and `{}` are different types",
            self.show(&a),
            self.show(&b)
        );
        error(span, msg, help)
    }

    fn arithmetic(&mut self, op: BinOp, x: Expr, y: Expr, span: Span) -> Res<Expr> {
        let (a, b) = (self.of(&x), self.of(&y));
        let sym = op.as_str();
        for (e, t) in [(&x, &a), (&y, &b)] {
            let unsized_ = |t: &Ty| matches!(t, Ty::Ref(_, to) if matches!(self.shallow(to), Ty::Str | Ty::Slice(_)));
            if let Ty::Ref(..) = t
                && !(unsized_(t) && std::ptr::eq(e, &y))
            {
                let mut stars = String::new();
                let mut at = t.clone();
                while let Ty::Ref(_, to) = &at {
                    stars.push('*');
                    at = self.shallow(to);
                }
                let s = self.src(e.span);
                let msg = format!("`{s}` is a `{}`; `{sym}` needs the value", self.show(t));
                return error(e.span, msg, format!("`{stars}{s}`"));
            }
        }
        let shift = matches!(op, BinOp::Shl | BinOp::Shr);
        if self.is_number(&a) && (self.is_number(&b) || matches!(b, Ty::Bool | Ty::Char)) {
            if shift {
                // The amount is typed by itself.
                if let Ty::Var(v) = &b {
                    self.vars[*v as usize] = Var::Is(Ty::Int(IntTy::I32));
                }
            } else if !self.unify(&a, &b) {
                return self.different(&x, &y, op, span);
            }
            let t = self.shallow(&a);
            let float = matches!(&t, Ty::F32 | Ty::F64)
                || matches!(&t, Ty::Var(v) if matches!(self.vars[*v as usize], Var::Float));
            if float && !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div) {
                let help = if op == BinOp::Rem {
                    "the method `fmod` is the remainder with the sign of the dividend"
                } else {
                    ""
                };
                return error(span, format!("floats have no `{sym}` operator"), help);
            }
            let (x, y) = (self.read(x), self.read(y));
            if shift
                && let (Kind::Int(n), Ty::Int(i)) = (&y.kind, &t)
                && !(0..i128::from(i.bits())).contains(n)
            {
                let s = self.src(x.span);
                let (i, bits) = (i.name(), i.bits());
                let msg = format!(
                    "`{s}` is a `{i}`, and a shift of {bits} or more does not fit its {bits} bits"
                );
                return error(span, msg, "widen the left operand first");
            }
            return Ok(self.expr(Kind::Binary(op, Box::new(x), Box::new(y)), t, span));
        }
        if a == Ty::Bool && op.is_bitwise() {
            let help = "`&&` for \"and\", `||` for \"or\", `!=` for \"different\"";
            return error(span, format!("`{sym}` is not valid on `bool`"), help);
        }
        let Some((trait_, method)) = op_trait(op) else {
            let msg = format!("the operator `{sym}` on `{}`", self.show(&a));
            return unsupported(span, msg);
        };
        self.literal_operand(trait_, op, &x, &y, span)?;
        let (x, (y, rhs)) = (self.borrow(x, false), self.right(y));
        self.operator(trait_, method, &a, Some(&rhs), vec![x, y], span)
    }

    /// The right operand as a reference, and its type in the impls. A reference to a value
    /// without a size is passed as it is (5.2).
    fn right(&mut self, y: Expr) -> (Expr, Ty) {
        if let Ty::Ref(_, to) = self.of(&y)
            && let to @ (Ty::Str | Ty::Slice(_)) = self.shallow(&to)
        {
            return (self.read(y), to);
        }
        let t = self.of(&y);
        (self.borrow(y, false), t)
    }

    /// A literal operand takes its type from the only impl that fits it (5.2).
    fn literal_operand(
        &mut self,
        trait_: &str,
        op: BinOp,
        x: &Expr,
        y: &Expr,
        span: Span,
    ) -> Res<()> {
        let tr = self.p.lang_trait(trait_);
        let (a, b) = (self.of(x), self.of(y));
        let (lit, other, left) = match (&a, &b) {
            (_, Ty::Var(_)) => (&b, &a, false),
            (Ty::Var(_), _) => (&a, &b, true),
            _ => return Ok(()),
        };
        let fits = |t: &Ty| match lit {
            Ty::Var(v) => match self.vars[*v as usize] {
                Var::Int => matches!(t, Ty::Int(_)),
                _ => matches!(t, Ty::F32 | Ty::F64),
            },
            _ => false,
        };
        let mut found = Vec::new();
        for i in &self.p.impls {
            if let Some((t, args)) = &i.trait_
                && *t == tr
            {
                let (of, of_lit) = if left {
                    (&args[0], &i.ty)
                } else {
                    (&i.ty, &args[0])
                };
                let mut binds = vec![None; i.generics.len()];
                if fits(of_lit) && self.p.matches(of, &self.deep(other), &mut binds) {
                    found.push(of_lit.clone());
                }
            }
        }
        match found.as_slice() {
            [] => {}
            [one] => {
                self.unify(lit, one);
            }
            [one, two, ..] => {
                let (l, r) = (self.src(x.span), self.src(y.span));
                let (one, two) = (self.show(one), self.show(two));
                let msg = format!(
                    "`{}` could be `{one}` or `{two}`: `{}` implements `{trait_}<{one}>` and `{trait_}<{two}>`",
                    if left { l } else { r },
                    self.show(other)
                );
                let s = op.as_str();
                let help = if left {
                    format!("`let k: {one} = {l};` and `k {s} {r}`, or `({l} as {one}) {s} {r}`")
                } else {
                    format!("`let k: {one} = {r};` and `{l} {s} k`, or `{l} {s} ({r} as {one})`")
                };
                return error(span, msg, help);
            }
        }
        Ok(())
    }

    fn assign(&mut self, op: Option<BinOp>, a: &Ast, b: &Ast, span: Span) -> Res<Expr> {
        let place = self.place(a)?;
        if !is_place(&place) {
            return error(a.span, "only a place can be assigned", "");
        }
        self.write(&place);
        let ty = self.of(&place);
        let Some(op) = op else {
            let value = self.check(b, &ty)?;
            let kind = Kind::Assign(Box::new(place), Box::new(value));
            return Ok(self.expr(kind, Ty::Void, span));
        };
        let y = self.place(b)?;
        self.known_at(&place, op)?;
        self.known_at(&y, op)?;
        if !self.is_number(&ty) {
            return self.assign_by_trait(op, place, y, &ty, span);
        }
        // The operands follow the rules of the plain operator.
        let whole = self.arithmetic(op, place, y, span)?;
        match whole.kind {
            Kind::Binary(op, x, y) => {
                let Kind::Read(place) = x.kind else {
                    unreachable!("the left operand is a place")
                };
                Ok(self.expr(Kind::AssignOp(op, place, y), Ty::Void, span))
            }
            _ => unreachable!("an operator on numbers"),
        }
    }

    fn is_number(&self, t: &Ty) -> bool {
        matches!(t, Ty::Int(_) | Ty::F32 | Ty::F64)
            || matches!(t, Ty::Var(v) if !matches!(self.vars[*v as usize], Var::Open))
    }

    /// `a op= b` on another type: the in-place trait when it has it, or `a = a op b` (5.2).
    fn assign_by_trait(
        &mut self,
        op: BinOp,
        place: Expr,
        y: Expr,
        ty: &Ty,
        span: Span,
    ) -> Res<Expr> {
        let Some((trait_, method)) = op_trait(op) else {
            let msg = format!("`{}=` on `{}`", op.as_str(), self.show(ty));
            return unsupported(span, msg);
        };
        let rhs = match self.of(&y) {
            Ty::Ref(_, to) if matches!(self.shallow(&to), Ty::Str | Ty::Slice(_)) => {
                self.shallow(&to)
            }
            t => t,
        };
        let tr = self.p.lang_trait(&format!("{trait_}Assign"));
        let args = [self.closed(&rhs)];
        let in_place = self.p.implements(&self.closed(ty), tr, &args, &self.env);
        if in_place.is_some() {
            let me = self.borrow(place, true);
            let (y, rhs) = self.right(y);
            let ids = vec![self.ty(ty.clone()), self.ty(rhs)];
            let f = self.p.traits[tr].fns[&format!("{method}_assign")];
            let kind = Kind::Call(self.reach(Callee::Trait(tr, f, ids)), vec![me, y]);
            return Ok(self.expr(kind, Ty::Void, span));
        }
        // The place is written twice in the tree, so finding it must have no effect.
        if !is_simple(&place) {
            return unsupported(span, "this place in a compound assignment");
        }
        let value = self.arithmetic(op, place.clone(), y, span)?;
        let value = self.coerce(value, ty)?;
        let kind = Kind::Assign(Box::new(place), Box::new(value));
        Ok(self.expr(kind, Ty::Void, span))
    }

    fn cast(&mut self, e: &Ast, t: &ast::Type, span: Span) -> Res<Expr> {
        let to = self.written(t)?;
        let x = self.infer(e, None)?;
        let mut from = self.known(&x)?;
        if let Ty::Var(v) = from {
            let int = matches!(self.vars[v as usize], Var::Int);
            let same = match &to {
                Ty::Int(_) => int,
                Ty::F32 | Ty::F64 => !int,
                _ => false,
            };
            let default = if int { Ty::Int(IntTy::I32) } else { Ty::F64 };
            from = if same { to.clone() } else { default };
            self.vars[v as usize] = Var::Is(from.clone());
        }
        let ok = match (&from, &to) {
            (Ty::Int(_) | Ty::F32 | Ty::F64, Ty::Int(_) | Ty::F32 | Ty::F64) => true,
            (Ty::Bool | Ty::Char, Ty::Int(_)) => true,
            (Ty::Int(IntTy::U8), Ty::Char) => true,
            (Ty::Int(_), Ty::Char) => {
                let msg = "an integer converts to `char` with `as` only from `u8`";
                return error(span, msg, "");
            }
            (Ty::Adt(id, _), Ty::Int(_)) if self.p.adts[*id].is_enum => {
                let adt = &self.p.adts[*id];
                match adt.variants.iter().find(|v| v.form != Form::Unit) {
                    None => true,
                    Some(v) => {
                        let msg = format!(
                            "`as` converts only an enum whose variants have no fields; `{}::{}` has one",
                            adt.name, v.name
                        );
                        return error(span, msg, "a `match` that gives the number of each variant");
                    }
                }
            }
            _ => false,
        };
        if !ok {
            let (a, b) = (self.show(&from), self.show(&to));
            return error(span, format!("`as` does not convert `{a}` to `{b}`"), "");
        }
        Ok(self.expr(Kind::Cast(Box::new(x)), to, span))
    }

    fn struct_literal(
        &mut self,
        path: &ast::Path,
        fields: &[ast::FieldInit],
        base: Option<&Ast>,
        want: Option<&Ty>,
        span: Span,
    ) -> Res<Expr> {
        let (id, v, args) = match self.variant(path)? {
            Some(v) => v,
            None => {
                let last = &path.segments[path.segments.len() - 1];
                let t = match (last.name.name.as_str(), &self.scope.self_ty) {
                    ("Self", Some(t)) => t.clone(),
                    _ => match self.p.name(&last.name.name) {
                        Some(Name::Adt(id)) => {
                            let args = self.segment_args(last, self.p.adts[*id].params.len())?;
                            Ty::Adt(*id, args.into())
                        }
                        Some(Name::Other(_, what)) => return unsupported(path.span, *what),
                        Some(Name::Alias(_)) => {
                            return unsupported(path.span, "a literal of an alias");
                        }
                        _ => {
                            return self.undeclared(&last.name.name, path.span);
                        }
                    },
                };
                match t {
                    Ty::Adt(id, args) if !self.p.adts[id].is_enum => (id, 0, args.to_vec()),
                    t => {
                        let msg = format!("`{}` is not a struct", self.show(&t));
                        return error(path.span, msg, "");
                    }
                }
            }
        };
        if let Some(Stop::Unsupported(s, what)) = &self.p.adts[id].unsupported {
            return unsupported(*s, what.clone());
        }
        let ty = Ty::Adt(id, args.clone().into());
        self.hint(&ty, want);
        let p = self.p;
        let decl = &p.adts[id].variants[v];
        let mut out = Vec::new();
        for f in fields {
            let Some(i) = decl.fields.iter().position(|(n, _)| *n == f.name.name) else {
                let msg = format!("`{}` has no field `{}`", decl.name, f.name.name);
                return error(f.name.span, msg, "");
            };
            if out.iter().any(|(j, _)| *j == i as u32) {
                let msg = format!("the field `{}` is given twice", f.name.name);
                return error(f.name.span, msg, "");
            }
            let t = decl.fields[i].1.subst(&args);
            let x = match &f.value {
                Some(e) => self.check(e, &t)?,
                None => {
                    let name = Ast {
                        kind: ExprKind::Path(ast::Path {
                            segments: vec![ast::PathSegment {
                                name: f.name.clone(),
                                args: None,
                            }],
                            span: f.name.span,
                        }),
                        span: f.name.span,
                    };
                    self.check(&name, &t)?
                }
            };
            out.push((i as u32, x));
        }
        let base = match base {
            Some(b) => {
                let b = self.place(b)?;
                let t = self.of(&b);
                if !self.unify(&t, &ty) {
                    return self.mismatch(&b, &ty);
                }
                Some(Box::new(b))
            }
            None => {
                let missing: Vec<String> = decl
                    .fields
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| out.iter().all(|(j, _)| *j != *i as u32))
                    .map(|(_, (n, _))| format!("`{n}`"))
                    .collect();
                if !missing.is_empty() {
                    let msg = format!(
                        "a struct literal names every field or ends with `..base`; {} is missing",
                        missing.join(", ")
                    );
                    return error(span, msg, "");
                }
                None
            }
        };
        let kind = Kind::Make {
            adt: id,
            variant: v as u32,
            fields: out,
            base,
        };
        Ok(self.expr(kind, ty, span))
    }

    /// Lets the expected type fix the open arguments of a constructor (4.1).
    fn hint(&mut self, ty: &Ty, want: Option<&Ty>) {
        if let Some(want) = want
            && let (Ty::Adt(i, xs), Ty::Adt(j, ys)) = (ty, self.shallow(want))
            && *i == j
        {
            for (x, y) in xs.iter().zip(ys.iter()) {
                self.unify(x, y);
            }
        }
    }

    fn for_(
        &mut self,
        label: &Option<Ident>,
        pat: &ast::Pat,
        iter: &Ast,
        body: &ast::Block,
        span: Span,
    ) -> Res<Expr> {
        let mut it = self.infer(iter, None)?;
        let mut ty = self.known(&it)?;
        let iterator = self.p.lang_trait("Iterator");
        let iterable = self.p.lang_trait("Iterable");
        let closed = self.deep(&ty);
        let is = |t| self.p.implements(&closed, t, &[], &self.env).is_some();
        let (one, two) = (is(iterator), is(iterable));
        if one && two {
            let msg = format!(
                "`{}` is both an `Iterator` and an `Iterable`, so `for` cannot choose",
                self.show(&ty)
            );
            let help = format!("call `{}.iterate()` explicitly", self.src(iter.span));
            return error(iter.span, msg, help);
        }
        if two {
            let f = self.p.traits[iterable].fns["iterate"];
            let me = self.ty(ty.clone());
            ty = self.shallow(&Ty::Proj(Rc::new(ty), "Iter".into()));
            let call = self.reach(Callee::Trait(iterable, f, vec![me]));
            it = self.expr(Kind::Call(call, vec![it]), ty.clone(), iter.span);
        } else if !one {
            let s = self.src(iter.span);
            let shown = self.show(&ty);
            if *ty.peeled() == Ty::Str || self.is_lang(ty.peeled(), "String") {
                let help =
                    format!("`{s}.chars()` iterates characters, `{s}.bytes()` iterates bytes");
                return error(iter.span, "a `str` is not iterated directly", help);
            }
            return error(iter.span, format!("`{shown}` is not iterated by `for`"), "");
        }
        let f = self.p.traits[iterator].fns["next"];
        let me = self.ty(ty);
        // An `Iterable` has the same `Item` as its iterator.
        let item = self.shallow(&Ty::Proj(Rc::new(closed), "Item".into()));
        self.names.push(HashMap::new());
        let pat = self.pattern(pat, &item, Site::Own, false)?;
        let id = self.enter(label);
        let body = self.check_block(body, &Ty::Void)?;
        self.open.pop();
        self.names.pop();
        let kind = Kind::For {
            id,
            pat,
            iter: Box::new(it),
            next: self.reach(Callee::Trait(iterator, f, vec![me])),
            item: self.ty(item),
            body: Box::new(body),
        };
        Ok(self.expr(kind, Ty::Void, span))
    }

    fn try_(&mut self, e: &Ast, span: Span) -> Res<Expr> {
        let x = self.infer(e, None)?;
        let t = self.known(&x)?;
        let ret = self.shallow(&self.ret.clone());
        let (option, checked) = (self.is_lang(&t, "Option"), self.is_lang(&t, "Checked"));
        let Ty::Adt(_, args) = &t else {
            return error(
                span,
                format!(
                    "`?` needs an `Option` or a `Checked`, and this is `{}`",
                    self.show(&t)
                ),
                "",
            );
        };
        let s = self.src(e.span);
        let mut convert = None;
        match &ret {
            Ty::Adt(_, _) if option && self.is_lang(&ret, "Option") => {}
            Ty::Adt(_, outer) if checked && self.is_lang(&ret, "Checked") => {
                let (from, to) = (self.shallow(&args[1]), self.shallow(&outer[1]));
                let open = matches!(from, Ty::Var(_)) || matches!(to, Ty::Var(_));
                if from != Ty::Never && (open || self.deep(&from) == self.deep(&to)) {
                    self.unify(&from, &to);
                } else if from != Ty::Never {
                    let tr = self.p.lang_trait("From");
                    let (from, to) = (self.closed(&from), self.closed(&to));
                    let arg = std::slice::from_ref(&from);
                    if self.p.implements(&to, tr, arg, &self.env).is_none() {
                        let (a, b) = (self.show(&to), self.show(&from));
                        let help = if self.is_lang(&to, "AnyError") {
                            format!(
                                "write `impl std::error::Error on {b} {{}}`, which needs `Debug` and `Display`"
                            )
                        } else {
                            format!("write `impl From<{b}> on {a} {{ ... }}`")
                        };
                        let msg = format!("`{a}` does not implement `From<{b}>`");
                        return error(span, msg, help);
                    }
                    let f = self.p.traits[tr].fns["from"];
                    let ids = vec![self.ty(to), self.ty(from)];
                    convert = Some(self.reach(Callee::Trait(tr, f, ids)));
                }
            }
            _ if option && self.is_lang(&ret, "Checked") => {
                let msg = "`?` on an `Option` in a function that returns `Checked`";
                return error(span, msg, format!("`{s}.ok_or(err)?`"));
            }
            _ if checked && self.is_lang(&ret, "Option") => {
                let msg = "`?` on a `Checked` in a function that returns `Option`";
                return error(span, msg, format!("`{s}.ok()?`"));
            }
            _ => {
                let msg = "`?` needs a function that returns an `Option` or a `Checked`";
                return error(span, msg, "use `match` or `if let`, or `.expect(\"...\")`");
            }
        }
        let ty = args[0].clone();
        let kind = Kind::Try {
            value: Box::new(x),
            convert,
            option,
        };
        Ok(self.expr(kind, ty, span))
    }

    // ---- calls ----

    fn call(&mut self, f: &Ast, args: &[Ast], want: Option<&Ty>, span: Span) -> Res<Expr> {
        let fe = strip(f);
        // A call of a value whose type is a function pointer: a local, a field, or any
        // expression that is not a path to an item.
        let is_value = match &fe.kind {
            ExprKind::Path(p) => {
                p.segments.len() == 1 && self.lookup(&p.segments[0].name.name).is_some()
            }
            _ => true,
        };
        if is_value {
            let callee = self.infer(fe, None)?;
            return self.call_value(callee, args, span);
        }
        let ExprKind::Path(p) = &fe.kind else {
            unreachable!("a path call")
        };
        if let Some((id, v, targs)) = self.variant(p)? {
            let p = self.p;
            let decl = &p.adts[id].variants[v];
            if decl.form != Form::Tuple || decl.fields.len() != args.len() {
                let msg = format!("`{}` takes {} values", decl.name, decl.fields.len());
                return error(span, msg, "");
            }
            let ty = Ty::Adt(id, targs.clone().into());
            self.hint(&ty, want);
            let mut fields = Vec::new();
            for (i, a) in args.iter().enumerate() {
                let t = decl.fields[i].1.subst(&targs);
                fields.push((i as u32, self.check(a, &t)?));
            }
            let kind = Kind::Make {
                adt: id,
                variant: v as u32,
                fields,
                base: None,
            };
            return Ok(self.expr(kind, ty, span));
        }
        let t = self.function(p, f.span)?;
        let mut out = Vec::new();
        let sig = self.p.fns[t.f].sig.clone()?;
        let mut rest = args;
        if let Some(mode) = sig.receiver {
            // `Type::m(x)` and `Trait::m(x)` pass the place `x` as the receiver needs.
            let Some((first, others)) = args.split_first() else {
                return error(span, "this call needs its receiver", "");
            };
            rest = others;
            let me = self.p.fns[t.f].self_ty.clone().unwrap_or(Ty::Infer);
            let me = me.subst(&t.args);
            let mut x = self.place(first)?;
            while let ty @ Ty::Ref(..) = self.of(&x)
                && !matches!(self.shallow(&me), Ty::Ref(..))
            {
                x = self.behind(x, &ty).expect("a reference has a referent");
            }
            let ty = self.of(&x);
            if !self.unify(&ty, &me) {
                return self.mismatch(&x, &me);
            }
            out.push(self.receiver(x, mode));
        }
        // The argument of `Box::new` gets the expected type first (5.3).
        if self.p.fns[t.f].library && self.p.fns[t.f].name == "Box::new" {
            self.hint(&sig.ret.subst(&t.args), want);
        }
        self.finish_call(t, sig, out, rest, span)
    }

    fn receiver(&mut self, x: Expr, mode: SelfMode) -> Expr {
        match mode {
            SelfMode::Take => self.read(x),
            mode => self.borrow(x, mode != SelfMode::Read),
        }
    }

    /// A function with a name used as a value (4.10). Only a free function with no generics
    /// and no requirements becomes a function pointer; anything else is not supported here.
    fn fn_value(&mut self, id: FnId, span: Span) -> Res<Expr> {
        let f = &self.p.fns[id];
        let sig = f.sig.clone()?;
        if sig.receiver.is_some() || !f.generics.is_empty() || !sig.needs.is_empty() {
            return unsupported(span, "a function used as a value");
        }
        let ty = Ty::Fn(
            sig.params.iter().cloned().collect(),
            Rc::new(sig.ret.clone()),
        );
        let call = self.reach(Callee::Fn(id, Vec::new()));
        Ok(self.expr(Kind::FnItem(call), ty, span))
    }

    /// The signature of a value that can be called: a function pointer, or a type whose
    /// requirements include `Fn`, `FnMut` or `FnOnce` (4.10).
    fn fn_signature(&self, ty: &Ty) -> Option<(Vec<Ty>, Ty)> {
        // A `&F`, `&mut F` or `Box<F>` is called like the `F` it holds (4.10).
        if let Ty::Fn(params, ret) = ty.peeled() {
            return Some((params.to_vec(), (**ret).clone()));
        }
        let family =
            |tr: TraitId| matches!(self.p.traits[tr].name.as_str(), "Fn" | "FnMut" | "FnOnce");
        let base = ty.peeled();
        self.env.iter().find_map(|need| match need.args.first() {
            Some(Ty::Fn(params, ret)) if need.ty == *base && family(need.trait_) => {
                Some((params.to_vec(), (**ret).clone()))
            }
            _ => None,
        })
    }

    /// A call of a value whose type is a function pointer `fn(A) -> R`, or a type parameter
    /// with an `Fn`, `FnMut` or `FnOnce` requirement.
    fn call_value(&mut self, callee: Expr, args: &[Ast], span: Span) -> Res<Expr> {
        let cty = self.shallow(&self.of(&callee));
        let Some((params, ret)) = self.fn_signature(&cty) else {
            return unsupported(callee.span, "a call of a value");
        };
        if args.len() != params.len() {
            let n = params.len();
            let s = if n == 1 { "" } else { "s" };
            let msg = format!(
                "this function takes {n} argument{s}, and {} are given",
                args.len()
            );
            return error(span, msg, "");
        }
        let mut out = Vec::new();
        for (a, p) in args.iter().zip(params.iter()) {
            out.push(self.check(a, p)?);
        }
        Ok(self.expr(Kind::CallValue(Box::new(callee), out), ret, span))
    }

    fn finish_call(
        &mut self,
        t: Target,
        sig: Sig,
        mut out: Vec<Expr>,
        args: &[Ast],
        span: Span,
    ) -> Res<Expr> {
        let name = &self.p.fns[t.f].name;
        if args.len() != sig.params.len() {
            let n = sig.params.len();
            let s = if n == 1 { "" } else { "s" };
            let msg = format!(
                "`{name}` takes {n} argument{s}, and {} are given",
                args.len()
            );
            return error(span, msg, "");
        }
        for (i, (a, param)) in args.iter().zip(&sig.params).enumerate() {
            let want = param.subst(&t.args);
            let open = match self.end(&want) {
                Ty::Var(v) if matches!(self.vars[v as usize], Var::Open) => Some(v),
                _ => None,
            };
            let x = self.infer(a, Some(&want))?;
            // Two arguments that share a type parameter: neither is the wrong one.
            if let Ty::Param(..) = param
                && let Some(j) = sig.params[..i].iter().position(|p| p == param)
                && t.trait_.is_none()
                && sig.receiver.is_none()
                && !self.agree(&x, &want)
            {
                return self.unlike(name, &out[j], &x, &sig, param, span);
            }
            let x = self.coerce(x, &want).map_err(|e| self.blame(e, &want))?;
            out.push(x);
            if let Some(v) = open {
                let short = name.rsplit(':').next().unwrap_or(name);
                self.fixed.insert(v, short.to_string());
            }
        }
        for n in &sig.needs {
            self.needs.push((n.subst(&t.args), span));
        }
        // A type parameter in the signature of an `Fn`, `FnMut` or `FnOnce` requirement is
        // fixed by the argument that fills it, so the result is known at the call and not
        // only at the end of the caller's body (parameters fixed, Part 3).
        for n in &sig.needs {
            if matches!(
                self.p.traits[n.trait_].name.as_str(),
                "Fn" | "FnMut" | "FnOnce"
            ) && let Some(want) = n.args.first()
            {
                let subject = self.deep(&n.ty.subst(&t.args));
                // The subject is a function pointer, or a parameter whose own requirement
                // gives the signature (`fn_signature` reads both).
                if let Some((params, ret)) = self.fn_signature(&subject) {
                    let actual = Ty::Fn(params.into(), Rc::new(ret));
                    self.unify(&actual, &want.subst(&t.args));
                }
            }
        }
        let ret = self.settled(sig.ret.subst(&t.args));
        let mut ids = Vec::new();
        for a in &t.args {
            let id = self.ty(a.clone());
            self.args.push((id, span, name.clone()));
            ids.push(id);
        }
        let callee = match t.trait_ {
            Some(tr) => Callee::Trait(tr, t.f, ids),
            None => Callee::Fn(t.f, ids),
        };
        let call = self.reach(callee);
        Ok(self.expr(Kind::Call(call, out), ret, span))
    }

    /// Whether an argument has, or converts to, the type that an earlier one fixed.
    fn agree(&mut self, x: &Expr, want: &Ty) -> bool {
        let vars = self.vars.clone();
        let fits = self.coerce(x.clone(), want).is_ok();
        self.vars = vars;
        fits
    }

    fn unlike<T>(
        &self,
        name: &str,
        x: &Expr,
        y: &Expr,
        sig: &Sig,
        param: &Ty,
        span: Span,
    ) -> Res<T> {
        let (a, b) = (self.of(x), self.of(y));
        let (s, t) = (self.src(x.span), self.src(y.span));
        let shown = |e: &Expr, s: &str| match e.kind {
            Kind::Str(_) => s.to_string(),
            _ => format!("`{s}`"),
        };
        let equal = self.p.lang_trait("Equal");
        let compares = sig
            .needs
            .iter()
            .any(|n| n.ty == *param && n.trait_ == equal);
        let msg = format!(
            "{} is a `{}` and {} is a `{}`; `{name}` {} two values of one type",
            shown(x, s),
            self.show(&a),
            shown(y, t),
            self.show(&b),
            if compares { "compares" } else { "takes" }
        );
        let str = Ty::reference(false, Ty::Str);
        let help = if self.is_lang(&a, "String") && self.deep(&b) == str {
            format!("`{name}({s}.as_str(), {t})`")
        } else if self.is_lang(&b, "String") && self.deep(&a) == str {
            format!("`{name}({s}, {t}.as_str())`")
        } else {
            String::new()
        };
        error(span, msg, help)
    }

    /// The last variable that a type stands for, or the type itself.
    fn end(&self, t: &Ty) -> Ty {
        let mut t = t.clone();
        while let Ty::Var(v) = &t
            && let Var::Is(next @ Ty::Var(_)) = &self.vars[*v as usize]
        {
            t = next.clone();
        }
        t
    }

    /// Adds to a mismatch the earlier call that fixed the expected type (4.5).
    fn blame(&self, stop: Stop, want: &Ty) -> Stop {
        let Stop::Error(mut d) = stop else {
            return stop;
        };
        if let Ty::Var(v) = self.end(want)
            && let Some(name) = self.fixed.get(&v)
            && d.message
                .starts_with(&format!("expected `{}`, found", self.show(want)))
        {
            d.message.push_str(&format!(
                "; the element type was fixed at the first `{name}`"
            ));
            d.help = Some("write the element type where the collection is declared".to_string());
        }
        Stop::Error(d)
    }

    /// The function that a path names.
    fn function(&mut self, p: &ast::Path, span: Span) -> Res<Target> {
        let last = &p.segments[p.segments.len() - 1];
        let name = last.name.name.as_str();
        let first = p.segments[0].name.name.as_str();
        let found = if is_layer(first) {
            let path: Vec<&str> = p.segments[1..]
                .iter()
                .map(|s| s.name.name.as_str())
                .collect();
            match self.p.name(&path.join("::")) {
                None => return unsupported(span, format!("`{}`", self.src(span))),
                found => found,
            }
        } else if p.segments.len() == 1 {
            self.p.name(name)
        } else {
            let [owner, _] = p.segments.as_slice() else {
                return unsupported(span, "a path with more than two names");
            };
            if let Some(Name::Trait(tr)) = self.p.name(&owner.name.name) {
                let Some(&f) = self.p.traits[*tr].fns.get(name) else {
                    let msg = format!("`{}` has no function `{name}`", owner.name.name);
                    return error(last.name.span, msg, "");
                };
                let args = self.p.fns[f]
                    .generics
                    .iter()
                    .map(|_| self.fresh())
                    .collect();
                return Ok(Target {
                    f,
                    trait_: Some(*tr),
                    args,
                });
            }
            let ty = self.written(&ast::Type {
                kind: ast::TypeKind::Path(ast::Path {
                    segments: vec![owner.clone()],
                    span: owner.name.span,
                }),
                span: owner.name.span,
            })?;
            return match self.member(&ty, name, false, last.args.as_deref(), span)? {
                Some(t) => Ok(t),
                None => self.missing(&ty, name, span),
            };
        };
        match found {
            Some(Name::Fn(f)) => {
                let count = self.p.fns[*f].generics.len();
                Ok(Target {
                    f: *f,
                    trait_: None,
                    args: self.segment_args(last, count)?,
                })
            }
            Some(Name::Other(_, what)) => unsupported(span, *what),
            Some(_) => error(span, format!("`{name}` is not a function"), ""),
            None if is_prelude(name) => unsupported(
                span,
                format!("`{name}`, which the library does not have yet"),
            ),
            None => self.undeclared(name, span),
        }
    }

    /// A type without a member. The library is not complete, so a name that is missing in
    /// one of its types is not an error of the program.
    fn missing<T>(&self, ty: &Ty, name: &str, span: Span) -> Res<T> {
        let t = ty.peeled();
        let shown = self.show(t);
        match t {
            Ty::Adt(id, _) if !self.p.adts[*id].library => {
                error(span, format!("`{shown}` has no function `{name}`"), "")
            }
            Ty::Param(..) => error(
                span,
                format!("no bound of `{shown}` has a function `{name}`"),
                format!("add the trait that declares it: `{shown} needs ...`"),
            ),
            _ => unsupported(span, format!("`{name}` of `{shown}`")),
        }
    }

    /// Finds a function of a type by its name: its own first, then the ones of traits.
    fn member(
        &mut self,
        ty: &Ty,
        name: &str,
        method: bool,
        written: Option<&[ast::GenericArg]>,
        span: Span,
    ) -> Res<Option<Target>> {
        let t = self.deep(ty);
        let usable = |f: FnId| {
            !method
                || matches!(&self.p.fns[f].sig, Ok(s) if s.receiver.is_some())
                || matches!(
                    &self.p.fns[f].decl.params.first(),
                    Some(ast::Param::Receiver(..))
                )
        };
        let own = self.p.impls.iter().find_map(|i| {
            let f = *i.fns.get(name)?;
            let mut binds = vec![None; i.generics.len()];
            (i.trait_.is_none() && usable(f) && self.p.matches(&i.ty, &t, &mut binds))
                .then_some((f, i.ty.clone()))
        });
        if let Some((f, header)) = own {
            let args = self.fn_args(f, written, span)?;
            self.unify(&header.subst(&args), ty);
            return Ok(Some(Target {
                f,
                trait_: None,
                args,
            }));
        }
        let mut found = Vec::new();
        for (tr, decl) in self.p.traits.iter().enumerate() {
            if let Some(&f) = decl.fns.get(name)
                && usable(f)
                && let Some(how) = self.p.implements(&t, tr, &[], &self.env)
            {
                found.push((tr, f, how));
            }
        }
        if let [(a, ..), (b, ..), ..] = found.as_slice() {
            let (a, b) = (&self.p.traits[*a].name, &self.p.traits[*b].name);
            let x = self.src(span).split('.').next().unwrap_or("x");
            return error(
                span,
                format!("`{name}` is a method of both `{a}` and `{b}`"),
                format!("`{a}::{name}({x})` or `{b}::{name}({x})`"),
            );
        }
        let Some((tr, f, how)) = found.pop() else {
            return Ok(None);
        };
        let args = self.fn_args(f, written, span)?;
        self.unify(&args[0], ty);
        // With one impl the arguments of the trait are the ones of that impl.
        let known: Vec<Ty> = match how {
            Found::Bound(args) => args,
            Found::Impl(id, _) if self.sole(tr, &t) => {
                let i = &self.p.impls[id];
                let binds: Vec<Ty> = i.generics.iter().map(|_| self.fresh()).collect();
                self.unify(&i.ty.subst(&binds), &t);
                let (_, given) = i.trait_.as_ref().expect("the impl of a trait");
                given.iter().map(|a| a.subst(&binds)).collect()
            }
            _ => Vec::new(),
        };
        for (a, k) in args[1..].iter().zip(&known) {
            self.unify(a, k);
        }
        Ok(Some(Target {
            f,
            trait_: Some(tr),
            args,
        }))
    }

    /// Whether only one impl gives a trait to a type.
    fn sole(&self, tr: TraitId, t: &Ty) -> bool {
        let impls = self.p.impls.iter().filter(|i| {
            let mut binds = vec![None; i.generics.len()];
            matches!(&i.trait_, Some((x, _)) if *x == tr) && self.p.matches(&i.ty, t, &mut binds)
        });
        impls.count() == 1
    }

    /// The arguments of a function: open ones for its impl or trait, then its own.
    fn fn_args(
        &mut self,
        f: FnId,
        written: Option<&[ast::GenericArg]>,
        span: Span,
    ) -> Res<Vec<Ty>> {
        let f = &self.p.fns[f];
        let mut args: Vec<Ty> = (0..f.outer).map(|_| self.fresh()).collect();
        args.extend(self.generic_args(written, f.generics.len() - f.outer, span)?);
        Ok(args)
    }

    fn method(
        &mut self,
        receiver: &Ast,
        name: &Ident,
        written: Option<&[ast::GenericArg]>,
        args: &[Ast],
        span: Span,
    ) -> Res<Expr> {
        let x = self.place(receiver)?;
        self.method_on(x, receiver, name, written, args, span)
    }

    /// A method call whose receiver is typed already.
    fn method_on(
        &mut self,
        mut x: Expr,
        receiver: &Ast,
        name: &Ident,
        written: Option<&[ast::GenericArg]>,
        args: &[Ast],
        span: Span,
    ) -> Res<Expr> {
        let mut t = self.known(&x)?;
        if name.name == "unwrap_or" && self.is_lang(&t, "Checked") {
            let list: Vec<&str> = args.iter().map(|a| self.src(a.span)).collect();
            let help = format!(
                "`{}.ok().unwrap_or({})`",
                self.src(receiver.span),
                list.join(", ")
            );
            return error(name.span, "`Checked` has no `unwrap_or`", help);
        }
        if let Ty::Var(v) = t {
            // A receiver of open literal type takes its default type (4.1).
            t = self.closed(&t);
            self.vars[v as usize] = Var::Is(t.clone());
            self.defaulted.push(receiver.span);
        }
        let first = t.clone();
        // The lookup list of 6.3.
        loop {
            while let Ty::Ref(..) = &t {
                x = self.behind(x, &t).expect("a reference has a referent");
                t = self.known(&x)?;
            }
            if let Some(target) = self.member(&t, &name.name, true, written, span)? {
                if let Some(tr) = target.trait_
                    && tr == self.p.lang_trait("Drop")
                {
                    let help = format!("`drop({})` ends it early", self.src(receiver.span));
                    return error(span, "`drop` cannot be called as a method", help);
                }
                let sig = self.p.fns[target.f].sig.clone()?;
                let mode = sig.receiver.expect("a method has a receiver");
                let me = self.receiver(x, mode);
                return self.finish_call(target, sig, vec![me], args, span);
            }
            if let Ty::Adt(id, _) = &t
                && let Some(v) = self.p.adts[*id].variants.first()
                && !self.p.adts[*id].is_enum
                && !self.p.adts[*id].library
                && v.fields.iter().any(|(n, _)| *n == name.name)
            {
                let n = &name.name;
                let msg = format!("`{n}` is a field of `{}`, not a method", self.show(&t));
                let list: Vec<&str> = args.iter().map(|a| self.src(a.span)).collect();
                let help = format!("`({}.{n})({})`", self.src(receiver.span), list.join(", "));
                return error(span, msg, help);
            }
            let step = match &t {
                Ty::Adt(_, ts) if self.is_lang(&t, "Vec") => {
                    Some((Convert::Elements, Ty::Slice(Rc::new(ts[0].clone()))))
                }
                Ty::Array(e, _) => Some((Convert::Elements, Ty::Slice(e.clone()))),
                _ if self.is_lang(&t, "String") => Some((Convert::Text, Ty::Str)),
                _ => None,
            };
            if let Some((how, to)) = step {
                let whole = self.borrow(x, true);
                let ty = Ty::reference(true, to.clone());
                let view = self.expr(Kind::Convert(how, Box::new(whole)), ty, span);
                x = self.expr(Kind::Deref(Box::new(view)), to.clone(), span);
                t = to;
                continue;
            }
            match self.behind(x, &t) {
                Ok(b) => x = b,
                Err(_) => break,
            }
            t = self.known(&x)?;
        }
        let t = first.peeled();
        if let Ty::Adt(id, _) = t
            && !self.p.adts[*id].library
        {
            let msg = format!("`{}` has no method `{}`", self.show(t), name.name);
            return error(name.span, msg, "");
        }
        self.missing(t, &name.name, span)
    }

    // ---- patterns ----

    fn pattern(&mut self, pat: &ast::Pat, ty: &Ty, site: Site, through: bool) -> Res<Pat> {
        let span = pat.span;
        // A pattern that looks inside goes through references by itself.
        let inside = match &pat.kind {
            PatKind::Wild => false,
            PatKind::Paren(p) => return self.pattern(p, ty, site, through),
            PatKind::Name { name, .. } => self.names_a_value(&name.name, site),
            _ => true,
        };
        if let Ty::Ref(_, to) = self.shallow(ty)
            && inside
        {
            let p = self.pattern(pat, &to, site, true)?;
            return Ok(if self.shallow(&to) == Ty::Str {
                p
            } else {
                Pat::Behind(Box::new(p))
            });
        }
        match &pat.kind {
            PatKind::Wild => Ok(Pat::Any),
            PatKind::Paren(_) => unreachable!("handled above"),
            PatKind::Name { name, mutable } if !inside => {
                if *mutable && through {
                    let msg = format!(
                        "`{}` is already a place in the value behind the reference",
                        name.name
                    );
                    let help = format!("`let mut y = {};` for a copy", name.name);
                    return error(span, msg, help);
                }
                let scope = self.names.last().expect("a scope is open");
                // The sides of an or-pattern bind the same names.
                if let Some(&l) = scope.get(&name.name)
                    && self.in_or(l)
                {
                    let old = self.types[self.locals[l].ty].clone();
                    if !self.unify(&old, ty) {
                        let msg = format!(
                            "`{}` has type `{}` on one side and `{}` on the other",
                            name.name,
                            self.show(&old),
                            self.show(ty)
                        );
                        return error(span, msg, "");
                    }
                    return Ok(Pat::Bind(l));
                }
                let l = self.declare(&name.name, ty.clone());
                self.bindings.push(Binding {
                    local: l,
                    span,
                    through,
                    owned: site == Site::Own || *mutable,
                });
                Ok(Pat::Bind(l))
            }
            PatKind::Name { name, .. } => {
                let path = ast::Path {
                    segments: vec![ast::PathSegment {
                        name: name.clone(),
                        args: None,
                    }],
                    span,
                };
                self.path_pattern(&path, ty, span)
            }
            PatKind::Path(p) => self.path_pattern(p, ty, span),
            PatKind::Lit(e) => self.literal_pattern(e, ty),
            PatKind::Range { lo, hi, inclusive } => {
                let mut end = |e: &Option<Box<Ast>>| -> Res<Option<i128>> {
                    let Some(e) = e else { return Ok(None) };
                    match self.literal_pattern(e, ty)? {
                        Pat::Int(n) => Ok(Some(n)),
                        Pat::Char(c) => Ok(Some(i128::from(u32::from(c)))),
                        _ => error(e.span, "a range pattern holds integers or chars", ""),
                    }
                };
                Ok(Pat::Range(end(lo)?, end(hi)?, *inclusive))
            }
            PatKind::Tuple(ps) => {
                let wants: Vec<Ty> = ps.iter().map(|_| self.fresh()).collect();
                let want = Ty::tuple(wants.clone());
                self.fits(ty, &want, span)?;
                let mut out = Vec::new();
                for (i, (p, t)) in ps.iter().zip(&wants).enumerate() {
                    out.push((i as u32, self.pattern(p, t, site, through)?));
                }
                Ok(Pat::Parts(None, out))
            }
            PatKind::TupleStruct(path, ps) => {
                let Some((id, v, args)) = self.variant(path)? else {
                    let msg = format!("`{}` is not a variant", self.src(path.span));
                    return error(path.span, msg, "");
                };
                self.fits(ty, &Ty::Adt(id, args.clone().into()), span)?;
                self.irrefutable(id, site, span, pat)?;
                let p = self.p;
                let decl = &p.adts[id].variants[v];
                if decl.form != Form::Tuple || decl.fields.len() != ps.len() {
                    let msg = format!("`{}` has {} values", decl.name, decl.fields.len());
                    return error(span, msg, "");
                }
                let mut out = Vec::new();
                for (i, p) in ps.iter().enumerate() {
                    let t = decl.fields[i].1.subst(&args);
                    out.push((i as u32, self.pattern(p, &t, site, through)?));
                }
                Ok(Pat::Parts(Some(v as u32), out))
            }
            PatKind::Struct { path, fields, rest } => {
                let (id, v, args) = match self.variant(path)? {
                    Some(x) => x,
                    None => match self.shallow(ty) {
                        Ty::Adt(id, args)
                            if !self.p.adts[id].is_enum
                                && (self.p.adts[id].name
                                    == path.segments[path.segments.len() - 1].name.name
                                    || path.segments[0].name.name == "Self") =>
                        {
                            (id, 0, args.to_vec())
                        }
                        t => {
                            let msg = format!(
                                "expected `{}`, found the pattern `{}`",
                                self.show(&t),
                                self.src(path.span)
                            );
                            return error(span, msg, "");
                        }
                    },
                };
                self.fits(ty, &Ty::Adt(id, args.clone().into()), span)?;
                self.irrefutable(id, site, span, pat)?;
                let p = self.p;
                let decl = &p.adts[id].variants[v];
                let mut out: Vec<(u32, Pat)> = Vec::new();
                for f in fields {
                    let Some(i) = decl.fields.iter().position(|(n, _)| *n == f.name.name) else {
                        let msg = format!("`{}` has no field `{}`", decl.name, f.name.name);
                        return error(f.name.span, msg, "");
                    };
                    let t = decl.fields[i].1.subst(&args);
                    let whole = ast::Pat {
                        kind: PatKind::Name {
                            mutable: false,
                            name: f.name.clone(),
                        },
                        span: f.name.span,
                    };
                    let p = self.pattern(f.pat.as_ref().unwrap_or(&whole), &t, site, through)?;
                    out.push((i as u32, p));
                }
                if !rest && out.len() < decl.fields.len() {
                    let msg = format!("this pattern leaves out fields of `{}`", decl.name);
                    return error(span, msg, "end it with `..`");
                }
                let variant = self.p.adts[id].is_enum.then_some(v as u32);
                Ok(Pat::Parts(variant, out))
            }
            PatKind::Or(ps) => {
                let mut out = Vec::new();
                let mut names: Option<Vec<LocalId>> = None;
                for p in ps {
                    let p = self.pattern(p, ty, site, through)?;
                    let mut bound = Vec::new();
                    p.bindings(&mut bound);
                    bound.sort_unstable();
                    match &names {
                        None => {
                            for l in &bound {
                                self.locals[*l].alias = true;
                            }
                            names = Some(bound);
                        }
                        Some(first) if *first != bound => {
                            let msg = "the sides of this pattern bind different names";
                            return error(span, msg, "");
                        }
                        Some(_) => {}
                    }
                    out.push(p);
                }
                for l in names.into_iter().flatten() {
                    self.locals[l].alias = false;
                }
                Ok(Pat::Or(out))
            }
        }
    }

    /// While an or-pattern is read, the names of its first side are marked.
    fn in_or(&self, l: LocalId) -> bool {
        self.locals[l].alias
    }

    /// A pattern in a `let`, a `for` or a parameter always matches (5.8).
    fn irrefutable(&self, id: AdtId, site: Site, span: Span, _pat: &ast::Pat) -> Res<()> {
        if site == Site::Own && self.p.adts[id].variants.len() > 1 {
            return error(
                span,
                "this pattern can fail, and a `let` needs a pattern that always matches",
                "use `if let` or `match`",
            );
        }
        Ok(())
    }

    fn fits(&mut self, ty: &Ty, want: &Ty, span: Span) -> Res<()> {
        if self.unify(ty, want) {
            return Ok(());
        }
        let msg = format!(
            "expected `{}`, found a pattern of `{}`",
            self.show(ty),
            self.show(want)
        );
        error(span, msg, "")
    }

    /// Whether a bare name in a pattern is a variant or a constant, not a binding.
    fn names_a_value(&self, name: &str, site: Site) -> bool {
        self.p.bare_variant(name).is_some()
            || site == Site::Match && matches!(self.p.name(name), Some(Name::Const(_)))
    }

    fn path_pattern(&mut self, p: &ast::Path, ty: &Ty, span: Span) -> Res<Pat> {
        if let Some((id, v, args)) = self.variant(p)? {
            self.fits(ty, &Ty::Adt(id, args.into()), span)?;
            if self.p.adts[id].variants[v].form != Form::Unit {
                let msg = format!("`{}` has fields", self.p.adts[id].variants[v].name);
                return error(span, msg, "write them in the pattern, or `..`");
            }
            return Ok(Pat::Parts(Some(v as u32), Vec::new()));
        }
        if let [seg] = p.segments.as_slice()
            && let Some(Name::Const(c)) = self.p.name(&seg.name.name)
        {
            let k = &self.p.consts[*c];
            if let Some(t) = k.ty.clone()? {
                self.fits(ty, &t, span)?;
            }
            let value = k.value.clone();
            return match &strip(&value).kind {
                ExprKind::Lit(_) | ExprKind::Unary(UnOp::Neg, _) => {
                    self.literal_pattern(&value, ty)
                }
                _ => unsupported(span, "a pattern of a computed constant"),
            };
        }
        let msg = format!("`{}` is not a variant or a constant", self.src(span));
        error(span, msg, "")
    }

    fn literal_pattern(&mut self, e: &Ast, ty: &Ty) -> Res<Pat> {
        let e = strip(e);
        if let Some(n) = const_int(e) {
            let t = self.var(Var::Int);
            self.fits(ty, &t, e.span)?;
            self.literals.push(Literal {
                value: n,
                span: e.span,
                ty: t,
            });
            return Ok(Pat::Int(n));
        }
        match &e.kind {
            ExprKind::Lit(Lit::Str(s)) => {
                let t = self.shallow(ty);
                if t != Ty::Str && !self.is_lang(&t, "String") {
                    self.fits(ty, &Ty::Str, e.span)?;
                }
                Ok(Pat::Text(Rc::new(s.clone())))
            }
            ExprKind::Lit(Lit::Char(c)) => {
                self.fits(ty, &Ty::Char, e.span)?;
                Ok(Pat::Char(*c))
            }
            ExprKind::Lit(Lit::Bool(b)) => {
                self.fits(ty, &Ty::Bool, e.span)?;
                Ok(Pat::Bool(*b))
            }
            ExprKind::Lit(Lit::Void) => {
                self.fits(ty, &Ty::Void, e.span)?;
                Ok(Pat::Void)
            }
            ExprKind::Path(p) => self.path_pattern(p, ty, e.span),
            _ => unsupported(e.span, "this pattern"),
        }
    }

    // ---- the end of the body ----

    fn finish(mut self, params: Vec<(Pat, TyId)>, value: Expr) -> Res<Body> {
        if let Some(e) = self.written.take() {
            return Err(e);
        }
        for l in &self.literals {
            let fits = match self.closed(&l.ty) {
                Ty::Int(i) => i.holds(l.value),
                _ => true,
            };
            if !fits {
                let msg = format!("`{}` does not fit `{}`", self.src(l.span), self.show(&l.ty));
                return error(l.span, msg, "");
            }
        }
        // A type parameter that appears in the signature of an `Fn`, `FnMut` or `FnOnce`
        // requirement is fixed by the function the requirement is proved with (parameters
        // fixed, Part 3): unify the required signature with the function's own type.
        for (need, _) in &self.needs.clone() {
            if matches!(
                self.p.traits[need.trait_].name.as_str(),
                "Fn" | "FnMut" | "FnOnce"
            ) && let Some(sig) = need.args.first()
            {
                let subject = self.deep(&need.ty);
                if let Ty::Fn(..) = subject.peeled() {
                    self.unify(&subject.peeled().clone(), sig);
                }
            }
        }
        let unknown = |t: &Ty| t.any(&mut |t| matches!(t, Ty::Var(_) | Ty::Infer));
        for (i, l) in self.locals.iter().enumerate() {
            if unknown(&self.closed(&self.types[l.ty])) {
                let msg = format!("the type of `{}` is not known", l.name);
                let at = self.bindings.iter().find(|b| b.local == i);
                return error(
                    at.map_or(value.span, |b| b.span),
                    msg,
                    "write the type where the variable is declared",
                );
            }
        }
        for (id, span, name) in &self.args {
            if unknown(&self.closed(&self.types[*id])) {
                let msg = format!("a type that `{name}` uses is not known here");
                return error(*span, msg, "write the type where the variable is declared");
            }
        }
        for (need, span) in std::mem::take(&mut self.needs) {
            let ty = self.closed(&need.ty);
            let args: Vec<Ty> = need.args.iter().map(|a| self.closed(a)).collect();
            if ty == Ty::Never
                || self
                    .p
                    .implements(&ty, need.trait_, &args, &self.env)
                    .is_some()
            {
                continue;
            }
            let trait_ = &self.p.traits[need.trait_].name;
            let shown = self.p.show(&ty);
            if trait_ == "KeyForm" {
                let key = self.p.show(&args[0]);
                let msg = format!("a map with `{key}` keys is searched with a `&{key}`");
                return error(span, msg, "write `&` before the key");
            }
            // A library trait may lack an impl for a type of the library.
            if let Ty::Adt(id, _) = &ty
                && self.p.adts[*id].library
                && self.p.traits[need.trait_].library
            {
                return unsupported(span, format!("`{trait_}` on `{shown}`"));
            }
            let help = match trait_.as_str() {
                "Debug" | "Equal" | "Compare" | "Ord" | "Clone" | "Default" | "Hash"
                    if matches!(ty, Ty::Adt(..)) =>
                {
                    format!("`derive {trait_} on {shown};`")
                }
                "Display" => format!("write `impl Display on {shown} {{ ... }}`"),
                _ => String::new(),
            };
            return error(
                span,
                format!("`{shown}` does not implement `{trait_}`"),
                help,
            );
        }
        for (o, ty, span) in &self.options {
            let ty = self.closed(&self.types[*ty]);
            if let Some((option, what)) = invalid_option(o, self.p, ty.peeled()) {
                let msg = format!(
                    "{option} applies only to {what}, and `{}` is a `{}`",
                    self.src(*span),
                    self.p.show(&ty)
                );
                return error(*span, msg, "");
            }
        }
        let types: Vec<Ty> = self.types.iter().map(|t| self.closed(t)).collect();
        let copy: Vec<bool> = types.iter().map(|t| self.p.is_copy(t, &self.env)).collect();
        for b in &self.bindings {
            // Over an owned place, a binding that the arm uses by value takes its part.
            let ty = self.locals[b.local].ty;
            let taken = || self.uses.iter().any(|(l, t)| *l == b.local && !copy[*t]);
            self.locals[b.local].alias = b.through || !(b.owned || copy[ty] || taken());
        }
        Ok(Body {
            params,
            locals: self.locals,
            types,
            copy,
            calls: self.calls,
            value,
        })
    }
}

/// Whether finding a place runs nothing that could be seen twice.
fn is_simple(e: &Expr) -> bool {
    match &e.kind {
        Kind::Local(_) | Kind::Int(_) => true,
        Kind::Field(e, _) | Kind::Deref(e) | Kind::Read(e) => is_simple(e),
        Kind::Index(a, i) => is_simple(a) && is_simple(i),
        _ => false,
    }
}

/// The conversion of the library, which never changes the value, or nothing.
fn converted(s: &str, from: IntTy, to: IntTy) -> Option<String> {
    let sized = |t: IntTy| matches!(t, IntTy::Isize | IntTy::Usize);
    if sized(from) || sized(to) || from.signed() && !to.signed() {
        return None;
    }
    Some(format!("{}::from({s})", to.name()))
}

fn widen(library: Option<String>, cast: String) -> String {
    match library {
        Some(l) => format!("widen the narrower operand: `{l}`, or `{cast}`"),
        None => format!("widen the narrower operand: `{cast}`"),
    }
}

/// An option that the value of a hole cannot take, and what takes it (5.11).
fn invalid_option(o: &Options, p: &Program, ty: &Ty) -> Option<(String, &'static str)> {
    let float = matches!(ty, Ty::F32 | Ty::F64);
    let int = matches!(ty, Ty::Int(_));
    let string = matches!(ty, Ty::Adt(id, _) if *id == p.lang("String"));
    let numbers = "numbers";
    if o.precision.is_some() && !(float || string || *ty == Ty::Str) {
        return Some(("a precision".to_string(), "floats and text"));
    }
    if int || float && matches!(o.form, None | Some('e' | '?')) {
        return None;
    }
    match o.form {
        Some(c) if c != '?' && float => Some((format!("`{c}`"), "integers")),
        Some(c) if c != '?' => Some((format!("`{c}`"), numbers)),
        _ if o.plus => Some(("`+`".to_string(), numbers)),
        _ if o.zero => Some(("`0`".to_string(), numbers)),
        _ => None,
    }
}

/// The trait of a binary operator, and its method (5.2).
fn op_trait(op: BinOp) -> Option<(&'static str, &'static str)> {
    Some(match op {
        BinOp::Add => ("Add", "add"),
        BinOp::Sub => ("Sub", "sub"),
        BinOp::Mul => ("Mul", "mul"),
        BinOp::Div => ("Div", "div"),
        BinOp::Rem => ("Rem", "rem"),
        _ => return None,
    })
}

fn strip(e: &Ast) -> &Ast {
    match &e.kind {
        ExprKind::Paren(e) => strip(e),
        _ => e,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first stop of a program, as `error` or `unsupported` and its text.
    fn stop(source: &str) -> Option<String> {
        let parsed = crate::parse(source).expect("the program parses");
        let p = Program::collect(&parsed.file);
        check_bodies(&p, &parsed.text)
            .into_iter()
            .next()
            .map(|s| match s {
                Stop::Error(d) => format!("error: {}", d.message),
                Stop::Unsupported(_, what) => format!("unsupported: {what}"),
            })
    }

    #[track_caller]
    fn main_stops(body: &str, want: Option<&str>) {
        let found = stop(&format!("fn main() {{ {body} }}"));
        assert_eq!(found.as_deref(), want, "{body}");
    }

    #[test]
    fn a_later_use_fixes_an_open_type() {
        main_stops(
            "let mut v = Vec::new(); v.push(1); let x: i64 = v[0];",
            None,
        );
        main_stops("let x = None; let y: Option<char> = x;", None);
        main_stops(
            "let v = Vec::new(); print(v.len());",
            Some("error: the type of `v` is not known"),
        );
    }

    #[test]
    fn a_literal_takes_the_type_of_its_use() {
        main_stops("let a: u8 = 200; let b = a + 50;", None);
        main_stops("let a: u8 = 300;", Some("error: `300` does not fit `u8`"));
        main_stops(
            "let x: f64 = 1;",
            Some("error: expected `f64`, found an integer literal"),
        );
    }

    #[test]
    fn references_convert_at_known_sites_only() {
        main_stops("let s = String::from(\"a\"); let t: &str = &s;", None);
        main_stops(
            "let v = vec_of(1); let t: &[i32] = &v; ",
            Some("unsupported: the name `vec_of`"),
        );
        main_stops(
            "let s = String::from(\"a\"); let t: String = &s;",
            Some("error: expected `String`, found `&String`"),
        );
    }

    #[test]
    fn a_match_covers_every_value() {
        main_stops(
            "match Some(1) { Some(0) => {}, Some(_) => {}, None => {} }",
            None,
        );
        main_stops(
            "match Some(true) { Some(true) => {}, None => {} }",
            Some("error: this `match` does not cover `Some(false)`"),
        );
        main_stops(
            "match 3 { 0..=5 => {} }",
            Some("error: this `match` does not cover every `i32`"),
        );
    }

    #[test]
    fn a_match_on_a_recursive_type_ends() {
        let node = "struct Node { next: Option<Box<Node>> }
            fn f(n: &Node) -> i32 { match n { Node { next = Some(m) } => f(&m), _ => 0 } }";
        assert_eq!(stop(node), None);
        let node = "struct Node { next: Option<Box<Node>> }
            fn f(n: &Option<Box<Node>>) -> i32 { match n { Some(m) => 1 } }";
        assert_eq!(
            stop(node).as_deref(),
            Some("error: this `match` does not cover `None`")
        );
    }

    #[test]
    fn an_in_place_operator_uses_its_trait_or_the_plain_one() {
        main_stops(
            "let mut s = String::new(); s += \"a\"; s += 'b'; s += f\"{1}\";",
            None,
        );
        let vec = "use std::ops::Add; copy struct V { x: i32 }
            impl Add on V with Output = V { fn add(self, o: &V) -> V { V { x = self.x + o.x } } }";
        let main = "fn main() { let mut a = V { x = 1 }; a += V { x = 2 }; a = a + a; }";
        assert_eq!(stop(&format!("{vec} {main}")), None);
        let main = "fn main() { let mut a = V { x = 1 }; a -= a; }";
        assert_eq!(
            stop(&format!("{vec} {main}")).as_deref(),
            Some("error: `V` does not implement `Sub<V>`")
        );
    }

    #[test]
    fn mixed_integers_are_widened_without_loss() {
        let help = |from: &str| {
            let source = format!("fn f(a: {from}, b: i64) -> i64 {{ a + b }}");
            let parsed = crate::parse(&source).expect("the program parses");
            let p = Program::collect(&parsed.file);
            match check_bodies(&p, &parsed.text).pop() {
                Some(Stop::Error(d)) => d.help.expect("a help"),
                s => panic!("{s:?}"),
            }
        };
        let both = "widen the narrower operand: `i64::from(a) + b`, or `(a as i64) + b`";
        assert_eq!(help("i32"), both);
        assert_eq!(help("u32"), both);
    }

    #[test]
    fn a_method_of_two_traits_is_named_with_its_trait() {
        let traits = "trait A { fn go(self); } trait B { fn go(self); } struct S {}
            impl A on S { fn go(self) {} } impl B on S { fn go(self) {} }";
        assert_eq!(
            stop(&format!("{traits} fn main() {{ let s = S {{}}; s.go(); }}")).as_deref(),
            Some("error: `go` is a method of both `A` and `B`")
        );
        assert_eq!(
            stop(&format!(
                "{traits} fn main() {{ let s = S {{}}; A::go(s); }}"
            )),
            None
        );
    }

    #[test]
    fn a_bound_gives_its_methods() {
        let t = "trait Area { fn area(self) -> f64; }";
        assert_eq!(
            stop(&format!(
                "{t} fn f<T needs Area>(x: &T) -> f64 {{ x.area() }}"
            )),
            None
        );
        assert_eq!(
            stop(&format!("{t} fn f<T>(x: &T) -> f64 {{ x.area() }}")).as_deref(),
            Some("error: no bound of `T` has a function `area`")
        );
    }

    #[test]
    fn an_option_fits_the_value_of_its_hole() {
        main_stops(
            "let x = 1.5; let b = true; print(f\"{x:+08.2} {1:x} {b:>6}\");",
            None,
        );
        main_stops(
            "let n = 1; print(f\"{n:.2}\");",
            Some("error: a precision applies only to floats and text, and `{n:.2}` is a `i32`"),
        );
        main_stops(
            "let c = 'a'; print(f\"{c:x}\");",
            Some("error: `x` applies only to numbers, and `{c:x}` is a `char`"),
        );
    }

    #[test]
    fn what_is_missing_is_not_an_error() {
        main_stops("let f = fn(x) x + 1;", Some("unsupported: closures"));
        main_stops(
            "let v = [1]; let w = v.iter().fold(0);",
            Some("unsupported: `fold` of `Iter<i32>`"),
        );
    }

    #[test]
    fn the_library_is_typed() {
        let p = Program::collect(&ast::File { items: Vec::new() });
        let mut wrong = Vec::new();
        for (id, f) in p.fns.iter().enumerate() {
            let body = match f.decl.body {
                Some(_) if !f.is_native() => type_fn(&p, "", id).err(),
                _ => f.sig.clone().err(),
            };
            wrong.extend(body.map(|e| (&f.name, e)));
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
