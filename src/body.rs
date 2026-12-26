//! Function bodies as control-flow graphs over places.
//!
//! The ownership rules of Part 6 speak of places (a variable, a path of fields, a
//! dereference) and of the points of a program. This stage turns a body into that form:
//! blocks of simple statements, each of which reads, moves, borrows or assigns a place, in
//! the evaluation order of 5.1. It types the places as it goes, with the partial model of
//! [`crate::types`].
//!
//! What the model does not cover becomes `Unknown`, and an operand of unknown meaning is a
//! [`Operand::Peek`]: it says that a variable is used, and claims nothing else.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;
use crate::diag::{Diagnostic, Span};
use crate::types::{Items, Lookup, Region, Scope, SelfMode, Sig, Ty, type_key};

pub type LocalId = usize;
pub type BlockId = usize;
/// A block and a statement in it.
pub type Point = (BlockId, usize);

/// The local that holds the result of the body.
pub const RESULT: LocalId = 0;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Proj {
    /// A field, a tuple element, or a part of a variant (`Some.0`).
    Field(String),
    /// Through a reference or a `Box`.
    Deref,
    /// An element. An index borrows the whole value (6.2).
    Index,
    /// A `Vec` or an array seen as a slice, or a `String` seen as a `str`.
    View,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Place {
    pub local: LocalId,
    pub proj: Vec<Proj>,
}

impl Place {
    pub fn local(local: LocalId) -> Place {
        Place {
            local,
            proj: Vec::new(),
        }
    }

    /// Whether the path goes through an index, as in `v[0].name`.
    fn is_element(&self) -> bool {
        self.proj
            .iter()
            .any(|s| matches!(s, Proj::Index | Proj::View))
    }

    fn then(&self, p: Proj) -> Place {
        let mut place = self.clone();
        place.proj.push(p);
        place
    }

    /// Whether `self` is `other` or contains it.
    pub fn is_prefix_of(&self, other: &Place) -> bool {
        self.local == other.local && other.proj.starts_with(&self.proj)
    }
}

/// How a value is used.
#[derive(Debug, Clone, PartialEq)]
pub enum Operand {
    /// A constant, or a value that no rule follows.
    Const,
    /// A use by value: a copy or a move, as the type of the place decides.
    Value(Place),
    /// `copy x`: never a move.
    Copy(Place),
    /// A use that the model cannot describe further.
    Peek(LocalId),
}

/// The kind of a borrow. The receiver of a method whose `self` is inferred is only known
/// once every body has been seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Access {
    Shared,
    Mut,
    /// What the receiver of this method (type key, name) turns out to need.
    Receiver(String, String),
}

#[derive(Debug, Clone)]
pub enum Rvalue {
    Use(Operand),
    Borrow(Access, Place),
    Call {
        sig: Rc<Sig>,
        /// The type arguments, in the order of `sig.type_params`.
        types: Vec<Ty>,
        /// The receiver comes first.
        args: Vec<Operand>,
    },
    /// A call through a value with a function type. The value comes first in `args`.
    CallValue {
        /// The signature, when it comes from a requirement and not from the type of the value.
        sig: Option<Ty>,
        args: Vec<Operand>,
    },
    /// A named function used as a value.
    Function(Ty),
    /// A struct, variant, tuple or array value. Each part goes into the named field, or
    /// into an element.
    Make(Vec<(Proj, Operand)>),
    /// The next element of an iterator held in a local.
    Next(LocalId),
    /// A value that holds no borrow the model can follow.
    Other(Vec<Operand>),
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    Assign(Place, Rvalue),
    /// Reads a place: an operand of a comparison, or a hole of a format literal.
    Read(Place),
    /// Tests the value that a `match` inspects, and none of the parts it does not bind.
    Test(Place),
    /// Keeps a variable in use.
    Peek(LocalId),
    /// The variable goes out of scope.
    End(LocalId),
    Nop,
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
    /// The call that takes the value, when it would do the same with a borrow of it.
    pub lends: Option<Rc<Lends>>,
}

/// A call of a function that takes any value and only reads it, so that its help is to
/// lend the argument: `print` and the two others like it (5.11), `assert_eq` and
/// `assert_ne` (7.6).
#[derive(Debug, PartialEq)]
pub struct Lends {
    pub name: String,
    pub args: Vec<Span>,
}

impl Lends {
    /// The functions of the library that this holds for. One of the program with the same
    /// name counts only if it takes any value too.
    fn new(sig: &Sig, args: &[Expr]) -> Option<Rc<Lends>> {
        let known = matches!(
            sig.name.as_str(),
            "print" | "print_inline" | "eprint" | "assert_eq" | "assert_ne"
        );
        let any = sig.params.iter().all(|t| matches!(t, Ty::Param { .. }));
        (known && any && sig.owner.is_none()).then(|| {
            Rc::new(Lends {
                name: sig.name.clone(),
                args: args.iter().map(|a| a.span).collect(),
            })
        })
    }
}

#[derive(Debug, Clone, Default)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub next: Vec<BlockId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalKind {
    Param,
    /// A `let`, or a binding that owns its part.
    Let,
    /// The hidden borrow behind the binding of a pattern.
    Binding,
    /// A place held for reading while the arguments of a method call or the right side of
    /// an assignment run (6.2). It has the name of the method, if there is one.
    Held,
    /// What a closure captures. When the capture is a move, its name is the path that the
    /// body of the closure moves.
    Capture,
    Temp,
}

#[derive(Debug, Clone)]
pub struct Local {
    pub name: Option<String>,
    pub ty: Ty,
    pub span: Span,
    pub kind: LocalKind,
}

#[derive(Debug, Clone)]
pub struct Body {
    pub name: String,
    /// From the name to the end of the result type.
    pub signature: Span,
    /// The type key and receiver, for a method.
    pub owner: Option<(String, SelfMode)>,
    pub locals: Vec<Local>,
    pub params: usize,
    pub blocks: Vec<Block>,
    /// Parts of the body that are not supported yet: the program must not run, but it is not
    /// rejected. Each gives a span and a reason (code 3).
    pub holes: Vec<Diagnostic>,
}

impl Body {
    /// The type of a place, or `Unknown`.
    pub fn place_ty(&self, items: &Items, place: &Place) -> Ty {
        let base = self.locals[place.local].ty.clone();
        project(items, base, &place.proj)
    }

    /// A place as the source writes it. References are followed silently, as `.` does.
    pub fn written(&self, place: &Place) -> String {
        let local = &self.locals[place.local];
        let mut out = local.name.clone().unwrap_or_else(|| "a value".to_string());
        // `self` is a reference inside a method, and a binding stands for its referent.
        let hidden = local.kind == LocalKind::Binding || local.name.as_deref() == Some("self");
        let last = place.proj.len().wrapping_sub(1);
        for (i, p) in place.proj.iter().enumerate() {
            match p {
                // The payload of a variant has no path: the value itself is named.
                Proj::Field(f) if f.contains('.') => return out,
                Proj::Field(f) => out = format!("{out}.{f}"),
                Proj::Index => out = format!("{out}[..]"),
                Proj::Deref if i == last && !(hidden && i == 0) => out = format!("*{out}"),
                Proj::Deref | Proj::View => {}
            }
        }
        out
    }
}

/// The type of a part of a value.
pub fn project(items: &Items, base: Ty, proj: &[Proj]) -> Ty {
    let mut ty = base;
    for p in proj {
        ty = match (p, ty) {
            (Proj::Field(f), t) => items.field(&t, f).unwrap_or(Ty::Unknown),
            (Proj::Deref, Ty::Ref { to, .. }) => *to,
            (Proj::Deref, Ty::Adt { name, mut args, .. }) if name == "Box" => args.remove(0),
            (Proj::Index, t) => element(&t).unwrap_or(Ty::Unknown),
            (Proj::View, t) => view(&t).unwrap_or(Ty::Unknown),
            _ => Ty::Unknown,
        };
    }
    ty
}

/// Whether a type may hold a reference, so a value of it could borrow. A type not yet known
/// counts as yes (6.4).
fn may_ref(ty: &Ty) -> bool {
    match ty {
        Ty::Ref { .. } | Ty::Dyn(_) | Ty::Unknown | Ty::Var(_) | Ty::Param { .. } => true,
        Ty::Adt { regions, args, .. } => !regions.is_empty() || args.iter().any(may_ref),
        Ty::Tuple(ts) | Ty::Closure(ts) => ts.iter().any(may_ref),
        Ty::Array(t) | Ty::Slice(t) => may_ref(t),
        _ => false,
    }
}

fn element(ty: &Ty) -> Option<Ty> {
    match ty {
        Ty::Array(t) | Ty::Slice(t) => Some((**t).clone()),
        Ty::Adt { name, args, .. } if name == "Vec" => Some(args[0].clone()),
        // `map[key]` is a value of the map.
        Ty::Adt { name, args, .. } if name == "HashMap" => Some(args[1].clone()),
        _ => None,
    }
}

fn view(ty: &Ty) -> Option<Ty> {
    match ty {
        Ty::Array(t) => Some(Ty::Slice(t.clone())),
        Ty::Adt { name, args, .. } if name == "Vec" => Some(Ty::Slice(Box::new(args[0].clone()))),
        Ty::Adt { name, .. } if name == "String" => Some(Ty::Str),
        // A range of a slice or a `str` has the type it came from.
        Ty::Slice(_) | Ty::Str => Some(ty.clone()),
        _ => None,
    }
}

/// What a `for` loop gives for each step over a value of this type.
pub fn next_item(ty: &Ty) -> Ty {
    let item = |t: &Ty| match t {
        Ty::Adt { name, .. } if name != "Vec" => None,
        t => element(t),
    };
    match ty {
        Ty::Ref {
            region,
            mutable,
            to,
        } => match (&**to, item(to)) {
            (_, Some(t)) => Ty::reference(region.clone(), *mutable, t),
            (Ty::Adt { name, args, .. }, _) if name == "HashMap" => Ty::Tuple(vec![
                Ty::reference(region.clone(), false, args[0].clone()),
                Ty::reference(region.clone(), *mutable, args[1].clone()),
            ]),
            _ => Ty::Unknown,
        },
        Ty::Scalar => Ty::Scalar,
        Ty::Adt {
            name,
            regions,
            args,
        } => match name.as_str() {
            "Iter" => Ty::reference(regions[0].clone(), false, args[0].clone()),
            "IterMut" => Ty::reference(regions[0].clone(), true, args[0].clone()),
            "Chars" => Ty::Scalar,
            "Vec" => args[0].clone(),
            "HashMap" => Ty::Tuple(args.clone()),
            _ => Ty::Unknown,
        },
        t => item(t).unwrap_or(Ty::Unknown),
    }
}

/// Lowers every function body of a file.
pub fn lower_file(file: &File, items: &Items) -> Vec<Body> {
    let mut out = Vec::new();
    for item in &file.items {
        match &item.kind {
            ItemKind::Fn(f) => {
                let scope = items.scope(&[&f.generics], None);
                let sig = items.sig(f, &scope, None, true);
                out.extend(lower_fn(f, sig, scope, items));
            }
            ItemKind::Impl(i) => {
                let header = items.impl_scope(i);
                let key = header.self_ty.as_ref().and_then(type_key);
                for method in &i.items {
                    let ItemKind::Fn(f) = &method.kind else {
                        continue;
                    };
                    let scope = items.scope(&[&i.generics, &f.generics], header.self_ty.clone());
                    let fixed = i.trait_.is_some() || method.vis == Visibility::Pub;
                    let sig = items.sig(f, &scope, key.as_deref(), fixed);
                    out.extend(lower_fn(f, sig, scope, items));
                }
            }
            // A trait's default method bodies are checked with `Self` bound by the trait.
            ItemKind::Trait(t) => {
                for method in &t.items {
                    let ItemKind::Fn(f) = &method.kind else {
                        continue;
                    };
                    let scope = items.trait_scope(t, &f.generics);
                    let sig = items.sig(f, &scope, Some(&t.name.name), true);
                    out.extend(lower_fn(f, sig, scope, items));
                }
            }
            _ => {}
        }
    }
    out
}

fn lower_fn(f: &FnDecl, sig: Sig, scope: Scope, items: &Items) -> Option<Body> {
    let body = f.body.as_ref()?;
    let mut lw = Lower {
        items,
        scope,
        vars: Vec::new(),
        locals: Vec::new(),
        blocks: vec![Block::default()],
        current: 0,
        names: vec![HashMap::new()],
        ended: vec![Vec::new()],
        loops: Vec::new(),
        flexible: Vec::new(),
        result: RESULT,
        holes: Vec::new(),
        pending_from: Vec::new(),
    };
    let ret_span = f.ret.as_ref().map_or(f.name.span, |t| t.span);
    lw.local(None, sig.ret.clone(), ret_span, LocalKind::Temp);

    // The parameters come first, and patterns take them apart afterwards.
    let mut patterns = Vec::new();
    let mut tys = sig.params.iter();
    for p in &f.params {
        match p {
            Param::Receiver(_, span) => {
                let (mode, self_ty) = sig.receiver.clone()?;
                let ty = match mode {
                    SelfMode::Take => self_ty,
                    mode => Ty::reference(
                        Region::Named("self".to_string()),
                        mode != SelfMode::Read,
                        self_ty,
                    ),
                };
                let id = lw.local(Some("self"), ty, *span, LocalKind::Param);
                let place = match mode {
                    SelfMode::Take => Place::local(id),
                    _ => Place::local(id).then(Proj::Deref),
                };
                lw.bind("self", place);
                lw.ended[0].push(id);
            }
            Param::Typed { pat, .. } => {
                let ty = tys.next()?.clone();
                let name = match &pat.kind {
                    PatKind::Name { name, .. } => Some(name.name.as_str()),
                    _ => None,
                };
                let id = lw.local(name, ty.clone(), pat.span, LocalKind::Param);
                lw.ended[0].push(id);
                match name {
                    Some(n) => lw.bind(n, Place::local(id)),
                    None => patterns.push((pat, id, ty)),
                }
            }
        }
    }
    let params = lw.locals.len() - 1;
    for (pat, id, ty) in patterns {
        lw.pattern(pat, Some(Place::local(id)), &ty, Bind::Own);
    }

    let ret = sig.ret.clone();
    let (op, ty) = lw.block(body, Some(&ret));
    let op = lw.coerce(op, &ty, &ret, body.span);
    lw.emit(
        StmtKind::Assign(Place::local(RESULT), Rvalue::Use(op)),
        body.span,
    );
    lw.end_scopes(0, end_of(body.span));
    Some(lw.finish(sig, params, f.name.span.to(ret_span)))
}

/// The point just before a block closes.
fn end_of(span: Span) -> Span {
    Span::new(span.hi.saturating_sub(1), span.hi)
}

/// How a pattern binds (5.8).
#[derive(Clone, Copy, PartialEq)]
enum Bind {
    /// The bindings own their parts: `let`, `for` and parameters.
    Own,
    /// Over an owned place in a `match`: each binding borrows its part, or takes it when
    /// the arm uses it by value.
    Flexible,
    /// Behind a reference: the bindings are places in the referent.
    Through { mutable: bool },
}

struct Loop {
    label: Option<String>,
    /// Where `continue` and `break` go.
    head: BlockId,
    exit: BlockId,
    /// The scopes open outside the loop.
    depth: usize,
}

/// A binding over an owned place, which borrows its part unless the arm takes it.
struct Flexible {
    holder: LocalId,
    part: Place,
    borrow: (BlockId, usize),
}

struct Lower<'a> {
    items: &'a Items,
    scope: Scope,
    vars: Vec<Option<Ty>>,
    locals: Vec<Local>,
    blocks: Vec<Block>,
    current: BlockId,
    names: Vec<HashMap<String, Place>>,
    /// The locals that each open scope ends, in order of declaration.
    ended: Vec<Vec<LocalId>>,
    loops: Vec<Loop>,
    flexible: Vec<Flexible>,
    /// Where `return` puts its value: the result of the function or of a closure.
    result: LocalId,
    /// Parts not supported yet: the program must not run, but it is not rejected (code 3).
    holes: Vec<Diagnostic>,
    /// `From` conversions with no single matching impl: the temporary that holds the result,
    /// decided a hole after the body is lowered if its type may hold a reference.
    pending_from: Vec<(Span, LocalId)>,
}

impl Lower<'_> {
    // ---- types ----

    fn var(&mut self) -> Ty {
        self.vars.push(None);
        Ty::Var(self.vars.len() - 1)
    }

    /// The outer shape of a type, with its inference variable followed.
    fn shallow(&self, ty: &Ty) -> Ty {
        let mut ty = ty;
        while let Ty::Var(v) = ty
            && let Some(t) = &self.vars[*v]
        {
            ty = t;
        }
        ty.clone()
    }

    fn deep(&self, ty: &Ty) -> Ty {
        ty.map(&mut |t| match self.shallow(&t) {
            Ty::Var(v) => Ty::Var(v),
            s if s == t => t,
            s => self.deep(&s),
        })
    }

    /// Makes two types equal where they are still open. A mismatch is a type error, which
    /// another stage reports, so it is ignored here.
    fn unify(&mut self, a: &Ty, b: &Ty) {
        let (a, b) = (self.shallow(a), self.shallow(b));
        match (&a, &b) {
            (Ty::Unknown, _) | (_, Ty::Unknown) | (Ty::Never, _) | (_, Ty::Never) => {}
            (Ty::Var(v), Ty::Var(w)) if v == w => {}
            (Ty::Var(v), t) | (t, Ty::Var(v)) => {
                let mut occurs = false;
                self.deep(t).map(&mut |p| {
                    occurs |= p == Ty::Var(*v);
                    p
                });
                if !occurs {
                    self.vars[*v] = Some(t.erased());
                }
            }
            (Ty::Ref { to: a, .. }, Ty::Ref { to: b, .. })
            | (Ty::Array(a), Ty::Array(b))
            | (Ty::Slice(a), Ty::Slice(b)) => self.unify(a, b),
            (Ty::Tuple(xs), Ty::Tuple(ys)) | (Ty::Closure(xs), Ty::Closure(ys))
                if xs.len() == ys.len() =>
            {
                xs.iter().zip(ys).for_each(|(x, y)| self.unify(x, y));
            }
            (
                Ty::Adt {
                    name: n, args: xs, ..
                },
                Ty::Adt {
                    name: m, args: ys, ..
                },
            ) if n == m => xs.iter().zip(ys).for_each(|(x, y)| self.unify(x, y)),
            _ => {}
        }
    }

    // ---- the graph ----

    fn local(&mut self, name: Option<&str>, ty: Ty, span: Span, kind: LocalKind) -> LocalId {
        self.locals.push(Local {
            name: name.map(str::to_string),
            ty,
            span,
            kind,
        });
        self.locals.len() - 1
    }

    /// A temporary, which ends with the statement around it.
    fn temp(&mut self, ty: Ty, span: Span) -> LocalId {
        let id = self.local(None, ty.erased(), span, LocalKind::Temp);
        self.scope_locals().push(id);
        id
    }

    fn scope_locals(&mut self) -> &mut Vec<LocalId> {
        self.ended.last_mut().expect("a scope is open")
    }

    fn emit(&mut self, kind: StmtKind, span: Span) {
        self.blocks[self.current].stmts.push(Stmt {
            kind,
            span,
            lends: None,
        });
    }

    fn new_block(&mut self) -> BlockId {
        self.blocks.push(Block::default());
        self.blocks.len() - 1
    }

    fn goto(&mut self, to: BlockId) {
        self.blocks[self.current].next.push(to);
    }

    /// The code that follows is never reached from here.
    fn unreachable(&mut self) {
        self.current = self.new_block();
    }

    fn bind(&mut self, name: &str, place: Place) {
        let scope = self.names.last_mut().expect("a scope is open");
        scope.insert(name.to_string(), place);
    }

    fn lookup(&self, name: &str) -> Option<Place> {
        self.names.iter().rev().find_map(|s| s.get(name).cloned())
    }

    fn open(&mut self) {
        self.names.push(HashMap::new());
        self.ended.push(Vec::new());
    }

    fn close(&mut self, span: Span) {
        let depth = self.ended.len() - 1;
        self.end_scopes(depth, span);
        self.ended.pop();
        self.names.pop();
    }

    /// Ends the locals of every scope from `depth` in, the last one declared first.
    fn end_scopes(&mut self, depth: usize, span: Span) {
        let ending: Vec<LocalId> = self.ended[depth..].iter().flatten().copied().collect();
        for id in ending.into_iter().rev() {
            self.emit(StmtKind::End(id), span);
        }
    }

    /// Resolves the types and settles the flexible bindings.
    fn finish(mut self, sig: Sig, params: usize, signature: Span) -> Body {
        for i in 0..self.locals.len() {
            let ty = self.deep(&self.locals[i].ty).map(&mut |t| match t {
                Ty::Var(_) => Ty::Unknown,
                t => t,
            });
            self.locals[i].ty = ty;
        }
        let mut blocks = std::mem::take(&mut self.blocks);
        for b in &mut blocks {
            for s in &mut b.stmts {
                if let StmtKind::Assign(_, Rvalue::Call { types, .. }) = &mut s.kind {
                    for t in types {
                        *t = self.deep(t).map(&mut |t| match t {
                            Ty::Var(_) => Ty::Unknown,
                            t => t,
                        });
                    }
                }
            }
        }
        // A `From` conversion with no single impl is a hole only if its result, with the
        // types now resolved, may hold a reference (6.4).
        let mut holes = std::mem::take(&mut self.holes);
        for (span, local) in std::mem::take(&mut self.pending_from) {
            if may_ref(&self.deep(&self.locals[local].ty)) {
                holes.push(Diagnostic::error(
                    span,
                    "the `From` impl for this conversion cannot be chosen from the argument"
                        .to_string(),
                ));
            }
        }
        let mut body = Body {
            name: sig.name,
            signature,
            owner: sig.owner.zip(sig.receiver.map(|(mode, _)| mode)),
            locals: self.locals,
            params,
            blocks,
            holes,
        };
        for f in self.flexible.iter().rev() {
            settle(&mut body, self.items, f);
        }
        body
    }

    // ---- statements ----

    fn block(&mut self, block: &crate::ast::Block, expect: Option<&Ty>) -> (Operand, Ty) {
        self.open();
        for stmt in &block.stmts {
            self.stmt(stmt);
        }
        let result = match &block.tail {
            Some(tail) => {
                // The value outlives the locals of the block, so it moves out first.
                let (op, ty) = self.expr(tail, expect);
                let ty =
                    expect
                        .filter(|e| self.shallow(e) != Ty::Unknown)
                        .map_or(ty.clone(), |e| {
                            self.unify(&ty, e);
                            e.clone()
                        });
                self.keep(op, ty, tail.span)
            }
            None => (Operand::Const, Ty::Scalar),
        };
        self.close(end_of(block.span));
        result
    }

    /// Puts a value in a temporary of the scope around the current one.
    fn keep(&mut self, op: Operand, ty: Ty, span: Span) -> (Operand, Ty) {
        if op == Operand::Const {
            return (op, ty);
        }
        let id = self.local(None, ty.erased(), span, LocalKind::Temp);
        let outer = self.ended.len() - 2;
        self.ended[outer].push(id);
        self.emit(StmtKind::Assign(Place::local(id), Rvalue::Use(op)), span);
        (Operand::Value(Place::local(id)), ty)
    }

    fn stmt(&mut self, stmt: &crate::ast::Stmt) {
        match &stmt.kind {
            crate::ast::StmtKind::Expr { expr, .. } => {
                self.open();
                let (op, _) = self.expr(expr, None);
                // `x;` uses the value: a move when it is not Copy.
                if op != Operand::Const {
                    let t = self.temp(Ty::Unknown, expr.span);
                    self.emit(
                        StmtKind::Assign(Place::local(t), Rvalue::Other(vec![op])),
                        expr.span,
                    );
                }
                self.close(stmt.span);
            }
            crate::ast::StmtKind::Const(c) => {
                // A constant holds no borrow of a local. It only hides a name.
                if let Some(n) = &c.name {
                    let id = self.local(None, Ty::Unknown, n.span, LocalKind::Temp);
                    self.bind(&n.name, Place::local(id));
                }
            }
            crate::ast::StmtKind::Let { pat, ty, init } => {
                // In a body the region of a `dyn` is inferred (6.7).
                let written = ty.as_ref().map(|t| {
                    let t = self.items.ty(t, &self.scope);
                    t.map_regions(&mut |r| match r {
                        Region::Default => Region::Erased,
                        r => r.clone(),
                    })
                });
                let is_written = written.is_some();
                let ty = written.clone().unwrap_or_else(|| self.var());
                // The bindings belong to the scope around the `let`, and its temporaries
                // end with it.
                let outer = self.ended.len() - 1;
                self.open();
                let bare = matches!(pat.kind, PatKind::Name { .. });
                if let Some(init) = init
                    && written.is_none()
                    && !bare
                    && scrutinee_bind(init) == Bind::Flexible
                {
                    // A pattern over a place takes only the parts that it binds (6.5).
                    let (place, ty) = self.scrutinee(init);
                    self.pattern(pat, place, &ty, Bind::Own);
                    self.lift(outer);
                    self.close(stmt.span);
                    return;
                }
                let mut value = None;
                if let Some(init) = init {
                    let (op, found) = self.expr(init, written.as_ref());
                    let op = match &written {
                        Some(w) => self.coerce(op, &found, w, init.span),
                        None => {
                            self.unify(&ty, &found);
                            op
                        }
                    };
                    let known = written.unwrap_or(found);
                    value = Some((op, known, init.span));
                }
                if let PatKind::Name { name, .. } = &pat.kind {
                    // Only a written type fixes a region.
                    let ty = match (&value, is_written) {
                        (Some((_, t, _)), false) => t.erased(),
                        _ => ty,
                    };
                    let id = self.local(Some(&name.name), ty, name.span, LocalKind::Let);
                    self.ended[outer].push(id);
                    if let Some((op, _, span)) = value {
                        self.emit(StmtKind::Assign(Place::local(id), Rvalue::Use(op)), span);
                    }
                    self.names[outer].insert(name.name.clone(), Place::local(id));
                } else if let Some((op, t, span)) = value {
                    let id = self.local(None, t.clone(), span, LocalKind::Temp);
                    self.emit(StmtKind::Assign(Place::local(id), Rvalue::Use(op)), span);
                    // The parts that the pattern leaves alone end with the block.
                    self.ended[outer].push(id);
                    self.pattern(pat, Some(Place::local(id)), &t, Bind::Own);
                    self.lift(outer);
                }
                self.close(stmt.span);
            }
        }
    }

    /// Hands the bindings of the current scope to an outer one.
    fn lift(&mut self, outer: usize) {
        let names = std::mem::take(self.names.last_mut().expect("a scope is open"));
        self.names[outer].extend(names);
        let inner = std::mem::take(self.scope_locals());
        let (bound, temps) = inner
            .into_iter()
            .partition(|&id| matches!(self.locals[id].kind, LocalKind::Let | LocalKind::Binding));
        *self.scope_locals() = temps;
        self.ended[outer].extend::<Vec<LocalId>>(bound);
    }

    // ---- patterns ----

    /// Binds the names of a pattern to the parts of a value. `place` is `None` when the
    /// value is not followed.
    fn pattern(&mut self, pat: &Pat, place: Option<Place>, ty: &Ty, bind: Bind) {
        let mut place = place;
        let mut ty = self.shallow(ty);
        let mut bind = bind;
        let bare = matches!(&pat.kind, PatKind::Name { name, .. } if !self.is_constant(&name.name));
        if !bare && !matches!(pat.kind, PatKind::Wild) {
            while let Ty::Ref { mutable, to, .. } = &ty {
                let outer = match bind {
                    Bind::Through { mutable } => mutable,
                    _ => true,
                };
                bind = Bind::Through {
                    mutable: outer && *mutable,
                };
                place = place.map(|p| p.then(Proj::Deref));
                ty = self.shallow(to);
            }
        }
        if matches!(ty, Ty::Unknown | Ty::Var(_)) && !bare {
            place = None;
        }
        match &pat.kind {
            PatKind::Wild | PatKind::Lit(_) | PatKind::Range { .. } | PatKind::Path(_) => {}
            PatKind::Paren(p) => self.pattern(p, place, &ty, bind),
            // Every alternative binds the same names (5.8), so the first one stands for all.
            PatKind::Or(ps) => self.pattern(&ps[0], place, &ty, bind),
            PatKind::Name { mutable, name } => {
                if bare {
                    self.binding(name, *mutable, place, ty, bind);
                }
            }
            PatKind::Tuple(ps) => {
                for (i, p) in ps.iter().enumerate() {
                    self.part(p, &place, &ty, i.to_string(), bind);
                }
            }
            PatKind::TupleStruct(path, ps) => {
                let variant = last_name(path);
                for (i, p) in ps.iter().enumerate() {
                    self.part(p, &place, &ty, format!("{variant}.{i}"), bind);
                }
            }
            PatKind::Struct { path, fields, .. } => {
                let is_struct = matches!(&ty, Ty::Adt { name, .. } if name == last_name(path));
                for f in fields {
                    let field = if is_struct {
                        f.name.name.clone()
                    } else {
                        format!("{}.{}", last_name(path), f.name.name)
                    };
                    match &f.pat {
                        Some(p) => self.part(p, &place, &ty, field, bind),
                        None => {
                            let short = Pat {
                                kind: PatKind::Name {
                                    mutable: false,
                                    name: f.name.clone(),
                                },
                                span: f.name.span,
                            };
                            self.part(&short, &place, &ty, field, bind);
                        }
                    }
                }
            }
        }
    }

    fn part(&mut self, pat: &Pat, place: &Option<Place>, ty: &Ty, field: String, bind: Bind) {
        let inner = self.items.field(ty, &field);
        let place = match (&inner, place) {
            (Some(_), Some(p)) => Some(p.then(Proj::Field(field))),
            _ => None,
        };
        self.pattern(pat, place, &inner.unwrap_or(Ty::Unknown), bind);
    }

    fn binding(&mut self, name: &Ident, mutable: bool, place: Option<Place>, ty: Ty, bind: Bind) {
        let Some(place) = place else {
            let id = self.local(Some(&name.name), Ty::Unknown, name.span, LocalKind::Let);
            self.scope_locals().push(id);
            self.bind(&name.name, Place::local(id));
            return;
        };
        let access = match bind {
            Bind::Own => None,
            Bind::Flexible if mutable => None,
            Bind::Flexible | Bind::Through { mutable: false } => Some(Access::Shared),
            Bind::Through { mutable: true } => Some(Access::Mut),
        };
        let Some(access) = access else {
            let id = self.local(Some(&name.name), ty.erased(), name.span, LocalKind::Let);
            self.scope_locals().push(id);
            self.emit(
                StmtKind::Assign(Place::local(id), Rvalue::Use(Operand::Value(place))),
                name.span,
            );
            self.bind(&name.name, Place::local(id));
            return;
        };
        let ty = Ty::reference(Region::Erased, access == Access::Mut, ty.erased());
        let holder = self.local(Some(&name.name), ty, name.span, LocalKind::Binding);
        self.scope_locals().push(holder);
        if bind == Bind::Flexible {
            self.flexible.push(Flexible {
                holder,
                part: place.clone(),
                borrow: (self.current, self.blocks[self.current].stmts.len()),
            });
        }
        self.emit(
            StmtKind::Assign(Place::local(holder), Rvalue::Borrow(access, place)),
            name.span,
        );
        self.bind(&name.name, Place::local(holder).then(Proj::Deref));
    }

    /// Whether a bare name in a pattern is a variant or a constant. A capitalized name that
    /// the file does not declare may be an imported one.
    fn is_constant(&self, name: &str) -> bool {
        self.items.variants.contains_key(name)
            || self.items.consts.contains(name)
            || name.starts_with(char::is_uppercase)
    }

    // ---- places ----

    /// Lowers an expression to a place. `None` means a value that is not followed; its
    /// parts have been lowered.
    fn place(&mut self, e: &Expr) -> (Option<Place>, Ty) {
        match &e.kind {
            ExprKind::Paren(e) => self.place(e),
            ExprKind::SelfValue => self.named("self"),
            ExprKind::Path(p) if p.segments.len() == 1 => self.named(&p.segments[0].name.name),
            ExprKind::Field(base, f) => self.field(base, &f.name),
            ExprKind::TupleField(base, i, _) => self.field(base, &i.to_string()),
            ExprKind::Unary(UnOp::Deref, base) => {
                let (place, ty) = self.place(base);
                match (place, self.shallow(&ty)) {
                    (Some(p), Ty::Ref { to, .. }) => (Some(p.then(Proj::Deref)), *to),
                    (Some(p), Ty::Adt { name, args, .. }) if name == "Box" => {
                        (Some(p.then(Proj::Deref)), args[0].clone())
                    }
                    (p, _) => self.lost(p, e.span),
                }
            }
            ExprKind::Index(base, index) => {
                let (place, ty) = self.place(base);
                let (place, ty) = match place {
                    Some(p) => self.autoderef(p, ty, |t| element(t).is_some() || view(t).is_some()),
                    None => (None, Ty::Unknown),
                };
                // The value that is indexed stays reserved while the index runs.
                let is_range = matches!(strip(index).kind, ExprKind::Range { .. });
                self.operand(index, None);
                let (step, ty) = if is_range {
                    (Proj::View, view(&ty))
                } else {
                    (Proj::Index, element(&ty))
                };
                match (place, ty) {
                    (Some(p), Some(t)) => (Some(p.then(step)), t),
                    (p, _) => self.lost(p, e.span),
                }
            }
            _ => {
                let (op, ty) = self.expr(e, None);
                let id = self.store(op, ty.clone(), e.span);
                (Some(Place::local(id)), ty)
            }
        }
    }

    fn store(&mut self, op: Operand, ty: Ty, span: Span) -> LocalId {
        if let Operand::Value(p) = &op
            && p.proj.is_empty()
            && self.locals[p.local].kind == LocalKind::Temp
        {
            return p.local;
        }
        let id = self.temp(ty, span);
        self.emit(StmtKind::Assign(Place::local(id), Rvalue::Use(op)), span);
        id
    }

    fn named(&mut self, name: &str) -> (Option<Place>, Ty) {
        match self.lookup(name) {
            Some(p) => {
                let ty = self.place_ty(&p);
                (Some(p), ty)
            }
            None => (None, Ty::Unknown),
        }
    }

    fn place_ty(&self, p: &Place) -> Ty {
        let mut ty = self.locals[p.local].ty.clone();
        for step in &p.proj {
            ty = project(self.items, self.shallow(&ty), std::slice::from_ref(step));
        }
        ty
    }

    /// The model stops following a place here. The variable under it is still used.
    fn lost(&mut self, place: Option<Place>, span: Span) -> (Option<Place>, Ty) {
        if let Some(p) = place {
            self.emit(StmtKind::Peek(p.local), span);
        }
        (None, Ty::Unknown)
    }

    fn field(&mut self, base: &Expr, field: &str) -> (Option<Place>, Ty) {
        let (place, ty) = self.place(base);
        let Some(place) = place else {
            return (None, Ty::Unknown);
        };
        let items = self.items;
        let (place, ty) = self.autoderef(place, ty, |t| items.field(t, field).is_some());
        match (place, items.field(&ty, field)) {
            (Some(p), Some(t)) => (Some(p.then(Proj::Field(field.to_string()))), t),
            (p, _) => self.lost(p, base.span),
        }
    }

    /// Follows references and boxes until a type is `found` (the lookup list of 6.3).
    fn autoderef(&self, place: Place, ty: Ty, found: impl Fn(&Ty) -> bool) -> (Option<Place>, Ty) {
        let mut place = place;
        let mut ty = self.shallow(&ty);
        loop {
            if found(&ty) {
                return (Some(place), ty);
            }
            let next = match &ty {
                Ty::Ref { to, .. } => (**to).clone(),
                Ty::Adt { name, args, .. } if name == "Box" => args[0].clone(),
                _ => return (Some(place), ty),
            };
            place = place.then(Proj::Deref);
            ty = self.shallow(&next);
        }
    }

    // ---- expressions ----

    /// Lowers an expression for its value and gives it the expected type, if there is one.
    fn operand(&mut self, e: &Expr, expect: Option<&Ty>) -> Operand {
        let (op, ty) = self.expr(e, expect);
        let op = match expect {
            Some(t) => self.coerce(op, &ty, t, e.span),
            None => op,
        };
        self.element(op, &ty, e.span)
    }

    /// An element that moves gets a statement of its own: an error quotes the element, and
    /// the text of a larger statement is not it.
    fn element(&mut self, op: Operand, ty: &Ty, span: Span) -> Operand {
        match &op {
            Operand::Value(p)
                if p.is_element() && self.items.is_copy(&self.deep(ty)) == Some(false) =>
            {
                Operand::Value(Place::local(self.store(op, ty.clone(), span)))
            }
            _ => op,
        }
    }

    /// The result of a rvalue, in a new temporary.
    fn result(&mut self, rv: Rvalue, ty: Ty, span: Span) -> (Operand, Ty) {
        let id = self.temp(ty.clone(), span);
        self.emit(StmtKind::Assign(Place::local(id), rv), span);
        (Operand::Value(Place::local(id)), ty)
    }

    /// Uses a place by value.
    fn read(&mut self, place: Option<Place>, ty: Ty) -> (Operand, Ty) {
        match place {
            Some(p) => (Operand::Value(p), ty),
            None => (Operand::Const, ty),
        }
    }

    /// Converts a value to an expected type: a `&mut` is reborrowed (6.2) and a reference
    /// follows the steps of 4.5. Anything else passes through.
    fn coerce(&mut self, op: Operand, ty: &Ty, expect: &Ty, span: Span) -> Operand {
        let (from, to) = (self.shallow(ty), self.shallow(expect));
        let (
            Ty::Ref {
                mutable: from_mut,
                to: inner,
                ..
            },
            Operand::Value(place),
        ) = (&from, &op)
        else {
            self.unify(&from, &to);
            return op;
        };
        let Ty::Ref {
            mutable: to_mut,
            to: target,
            ..
        } = &to
        else {
            if to == Ty::Unknown && *from_mut {
                // Whether an unknown callee reborrows or takes the `&mut` is not known.
                return Operand::Peek(place.local);
            }
            self.unify(&from, &to);
            return op;
        };
        let target = self.shallow(target);
        let mut place = place.then(Proj::Deref);
        let mut at = self.shallow(inner);
        let mut steps = 0;
        while !same_head(&at, &target) {
            let (step, next) = match &at {
                Ty::Ref { to, .. } => (Proj::Deref, Some((**to).clone())),
                Ty::Adt { name, args, .. } if name == "Box" => (Proj::Deref, Some(args[0].clone())),
                Ty::Slice(_) | Ty::Str => (Proj::View, None),
                t => (Proj::View, view(t)),
            };
            let Some(next) = next else {
                return Operand::Peek(place.local);
            };
            place = place.then(step);
            at = self.shallow(&next);
            steps += 1;
        }
        self.unify(&at, &target);
        if steps == 0 && !from_mut {
            return op;
        }
        let access = if *to_mut { Access::Mut } else { Access::Shared };
        let ty = Ty::reference(Region::Erased, *to_mut, at);
        self.result(Rvalue::Borrow(access, place), ty, span).0
    }

    fn expr(&mut self, e: &Expr, expect: Option<&Ty>) -> (Operand, Ty) {
        let span = e.span;
        match &e.kind {
            ExprKind::Lit(Lit::Str(_)) => {
                let ty = Ty::reference(Region::Static, false, Ty::Str);
                (Operand::Const, ty)
            }
            ExprKind::Lit(_) => (Operand::Const, Ty::Scalar),
            ExprKind::Format(parts) => {
                for p in parts {
                    if let FmtPart::Hole { expr, .. } = p {
                        // A hole borrows its place (5.11), and the value is written before
                        // anything can change it unless the literal is stored.
                        if let (Some(p), _) = self.place(expr) {
                            self.emit(StmtKind::Read(p), expr.span);
                        }
                    }
                }
                (Operand::Const, Ty::Unknown)
            }
            ExprKind::Path(p) => match p.segments.as_slice() {
                [seg] if self.lookup(&seg.name.name).is_some() => {
                    let (place, ty) = self.place(e);
                    self.read(place, ty)
                }
                [seg]
                    if self
                        .items
                        .fns
                        .get(&seg.name.name)
                        .is_some_and(|s| s.as_value().is_some()) =>
                {
                    let ty = self.items.fns[&seg.name.name]
                        .as_value()
                        .expect("it is a value");
                    self.result(Rvalue::Function(ty.clone()), ty, span)
                }
                _ => self.unit_variant(p),
            },
            ExprKind::SelfValue
            | ExprKind::Field(..)
            | ExprKind::TupleField(..)
            | ExprKind::Index(..)
            | ExprKind::Unary(UnOp::Deref, _) => {
                let (place, ty) = self.place(e);
                self.read(place, ty)
            }
            ExprKind::Paren(e) => self.expr(e, expect),
            ExprKind::Tuple(es) => {
                let expected = match expect.map(|t| self.shallow(t)) {
                    Some(Ty::Tuple(ts)) if ts.len() == es.len() => ts,
                    _ => es.iter().map(|_| self.var()).collect(),
                };
                let mut parts = Vec::new();
                for (i, (e, t)) in es.iter().zip(&expected).enumerate() {
                    parts.push((Proj::Field(i.to_string()), self.argument(e, t)));
                }
                self.result(Rvalue::Make(parts), Ty::Tuple(expected), span)
            }
            ExprKind::Array(es) => {
                let elem = self.expected_element(expect);
                let mut parts = Vec::new();
                for e in es {
                    parts.push((Proj::Index, self.argument(e, &elem)));
                }
                self.result(Rvalue::Make(parts), Ty::Array(Box::new(elem)), span)
            }
            ExprKind::ArrayRepeat { value, .. } => {
                let elem = self.expected_element(expect);
                let part = (Proj::Index, self.argument(value, &elem));
                self.result(Rvalue::Make(vec![part]), Ty::Array(Box::new(elem)), span)
            }
            ExprKind::Struct { path, fields, base } => {
                self.struct_literal(path, fields, base.as_deref(), expect, span)
            }
            ExprKind::Unary(op @ (UnOp::Ref | UnOp::RefMut), inner) => {
                self.borrow(*op == UnOp::RefMut, inner, expect, span)
            }
            ExprKind::Unary(UnOp::Copy, inner) => match self.place(inner) {
                (Some(p), ty) => (Operand::Copy(p), ty),
                (None, ty) => (Operand::Const, ty),
            },
            ExprKind::Unary(UnOp::RawConst | UnOp::RawMut, inner) => {
                let (place, _) = self.place(inner);
                self.lost(place, span);
                (Operand::Const, Ty::Scalar)
            }
            ExprKind::Unary(_, inner) => self.scalar(&[inner], span),
            ExprKind::Cast(inner, _) => self.scalar(&[inner], span),
            ExprKind::Binary(BinOp::And | BinOp::Or, a, b) => {
                let (op, _) = self.expr(a, None);
                self.discard(op, a.span);
                // The right side runs only when it is needed.
                let (rhs, end) = (self.new_block(), self.new_block());
                self.goto(rhs);
                self.goto(end);
                self.current = rhs;
                self.open();
                let (op, _) = self.expr(b, None);
                self.discard(op, b.span);
                self.close(b.span);
                self.goto(end);
                self.current = end;
                (Operand::Const, Ty::Scalar)
            }
            ExprKind::Binary(op, a, b) if op.is_comparison() => {
                // A comparison reads its operands and takes neither.
                for side in [a, b] {
                    if let (Some(p), _) = self.place(side) {
                        self.emit(StmtKind::Read(p), side.span);
                    }
                }
                (Operand::Const, Ty::Scalar)
            }
            ExprKind::Binary(_, a, b) => self.scalar(&[a, b], span),
            ExprKind::Assign(op, lhs, rhs) => {
                self.assign(*op, lhs, rhs, span);
                (Operand::Const, Ty::Scalar)
            }
            ExprKind::Range { lo, hi, .. } => {
                for e in lo.iter().chain(hi) {
                    let (op, _) = self.expr(e, None);
                    self.discard(op, e.span);
                }
                (Operand::Const, Ty::Scalar)
            }
            ExprKind::Call(callee, args) => self.call(callee, args, expect, span),
            ExprKind::MethodCall {
                receiver,
                name,
                args,
                ..
            } => self.method_call(receiver, name, args, expect, span),
            ExprKind::Try(inner) => self.try_(inner, span),
            ExprKind::Block(b) | ExprKind::Unsafe(b) => self.block(b, expect),
            ExprKind::If { cond, then, else_ } => {
                self.if_(cond, then, else_.as_deref(), expect, span)
            }
            ExprKind::Match(scrutinee, arms) => self.match_(scrutinee, arms, expect, span),
            ExprKind::Loop(label, body) => {
                let (head, exit) = self.enter_loop(label);
                self.current = head;
                self.loop_body(body);
                self.loops.pop();
                self.current = exit;
                (Operand::Const, Ty::Scalar)
            }
            ExprKind::While(label, cond, body) => {
                let (head, exit) = self.enter_loop(label);
                self.current = head;
                self.open();
                self.condition(cond, exit);
                self.loop_body(body);
                self.names.pop();
                self.ended.pop();
                self.loops.pop();
                self.current = exit;
                (Operand::Const, Ty::Scalar)
            }
            ExprKind::For {
                label,
                pat,
                iter,
                body,
            } => {
                let (op, ty) = self.expr(iter, None);
                let it = self.temp(ty.clone(), iter.span);
                self.emit(
                    StmtKind::Assign(Place::local(it), Rvalue::Use(op)),
                    iter.span,
                );
                let (head, exit) = self.enter_loop(label);
                self.current = head;
                self.goto(exit);
                self.open();
                let ty = next_item(&self.deep(&ty));
                let item = self.temp(ty.clone(), pat.span);
                self.emit(
                    StmtKind::Assign(Place::local(item), Rvalue::Next(it)),
                    iter.span,
                );
                self.pattern(pat, Some(Place::local(item)), &ty, Bind::Own);
                self.loop_body(body);
                self.names.pop();
                self.ended.pop();
                self.loops.pop();
                self.current = exit;
                (Operand::Const, Ty::Scalar)
            }
            ExprKind::Closure {
                movability,
                params,
                body,
                ..
            } => self.closure(*movability, params, body, span),
            ExprKind::Return(value) => {
                if let Some(v) = value {
                    let ret = self.locals[self.result].ty.clone();
                    let op = self.operand(v, Some(&ret));
                    self.emit(
                        StmtKind::Assign(Place::local(self.result), Rvalue::Use(op)),
                        span,
                    );
                }
                self.leave(0, None, span);
                (Operand::Const, Ty::Never)
            }
            ExprKind::Break(label) | ExprKind::Continue(label) => {
                let wanted = label.as_ref().map(|l| &l.name);
                let target = self
                    .loops
                    .iter()
                    .rev()
                    .find(|l| wanted.is_none() || l.label.as_ref() == wanted)
                    .map(|l| (l.depth, l.head, l.exit));
                if let Some((depth, head, exit)) = target {
                    let is_break = matches!(e.kind, ExprKind::Break(_));
                    self.leave(depth, Some(if is_break { exit } else { head }), span);
                } else {
                    self.unreachable();
                }
                (Operand::Const, Ty::Never)
            }
        }
    }

    /// Leaves the scopes from `depth` in, and goes on at `to` or returns.
    fn leave(&mut self, depth: usize, to: Option<BlockId>, span: Span) {
        self.end_scopes(depth, span);
        if let Some(to) = to {
            self.goto(to);
        }
        self.unreachable();
    }

    /// A value that an expression computes and drops at once.
    fn discard(&mut self, op: Operand, span: Span) {
        if op != Operand::Const {
            self.result(Rvalue::Other(vec![op]), Ty::Scalar, span);
        }
    }

    /// An operator on scalars, or one of a type that the model does not follow.
    fn scalar(&mut self, operands: &[&Expr], span: Span) -> (Operand, Ty) {
        let mut ops = Vec::new();
        let mut all_scalar = true;
        for e in operands {
            let (op, ty) = self.expr(e, None);
            all_scalar &= matches!(self.shallow(&ty), Ty::Scalar);
            ops.push(self.element(op, &ty, e.span));
        }
        let ty = if all_scalar { Ty::Scalar } else { Ty::Unknown };
        self.result(Rvalue::Other(ops), ty, span)
    }

    fn expected_element(&mut self, expect: Option<&Ty>) -> Ty {
        match expect.map(|t| self.shallow(t)) {
            Some(Ty::Array(t)) => *t,
            _ => self.var(),
        }
    }

    /// An operand whose type also fixes what is open in the expected one.
    fn argument(&mut self, e: &Expr, expect: &Ty) -> Operand {
        self.operand(e, Some(expect))
    }

    fn borrow(
        &mut self,
        mutable: bool,
        inner: &Expr,
        expect: Option<&Ty>,
        span: Span,
    ) -> (Operand, Ty) {
        // The expected element type reaches an array literal behind the `&`.
        let wanted = match expect.map(|t| self.shallow(t)) {
            Some(Ty::Ref { to, .. }) => match self.shallow(&to) {
                Ty::Slice(t) => Some(Ty::Array(t)),
                t => Some(t),
            },
            _ => None,
        };
        if !mutable && is_constant_expr(inner) {
            let (_, ty) = self.expr(inner, wanted.as_ref());
            // A constant is promoted unless its type runs code when it is dropped (6.2).
            if self.items.is_copy(&self.deep(&ty)) != Some(false) {
                return (Operand::Const, Ty::reference(Region::Static, false, ty));
            }
        }
        let (place, ty) = match (&strip(inner).kind, &wanted) {
            (ExprKind::Array(_) | ExprKind::ArrayRepeat { .. }, Some(w)) => {
                let (op, ty) = self.expr(inner, Some(w));
                let id = self.store(op, ty.clone(), inner.span);
                (Some(Place::local(id)), ty)
            }
            _ => self.place(inner),
        };
        let ty = Ty::reference(Region::Erased, mutable, ty);
        match place {
            Some(p) => {
                let access = if mutable { Access::Mut } else { Access::Shared };
                self.result(Rvalue::Borrow(access, p), ty, span)
            }
            None => (Operand::Const, ty),
        }
    }

    fn assign(&mut self, op: Option<BinOp>, lhs: &Expr, rhs: &Expr, span: Span) {
        let (place, ty) = self.place(lhs);
        // Only what the right side could invalidate is reserved: the value that is indexed.
        let held = place.as_ref().and_then(|p| {
            let at = p
                .proj
                .iter()
                .position(|s| matches!(s, Proj::Index | Proj::View))?;
            Some(Place {
                local: p.local,
                proj: p.proj[..at].to_vec(),
            })
        });
        let held = held.map(|p| self.reserve(p, None, lhs.span));
        let value = match op {
            None => {
                let ty = self.shallow(&ty);
                self.operand(rhs, Some(&ty))
            }
            Some(_) => self.expr(rhs, None).0,
        };
        if let Some(held) = held {
            self.emit(StmtKind::Peek(held), lhs.span);
        }
        let Some(place) = place else {
            self.discard(value, span);
            return;
        };
        match op {
            None => self.emit(StmtKind::Assign(place, Rvalue::Use(value)), span),
            Some(_) => {
                self.emit(StmtKind::Read(place.clone()), lhs.span);
                self.emit(StmtKind::Assign(place, Rvalue::Other(vec![value])), span);
            }
        }
    }

    /// Holds a place for reading until the returned local is last used.
    fn reserve(&mut self, place: Place, method: Option<&str>, span: Span) -> LocalId {
        let ty = Ty::reference(Region::Erased, false, self.place_ty(&place).erased());
        let id = self.local(method, ty, span, LocalKind::Held);
        self.scope_locals().push(id);
        self.emit(
            StmtKind::Assign(Place::local(id), Rvalue::Borrow(Access::Shared, place)),
            span,
        );
        id
    }

    // ---- values of declared types ----

    /// A new instance of a type of the file or the prelude, with open arguments.
    fn instance(&mut self, name: &str, expect: Option<&Ty>) -> Option<Ty> {
        let adt = self.items.adts.get(name)?;
        let regions = adt.params.iter().filter(|p| p.1).count();
        let args = adt.params.len() - regions;
        if let Some(t) = expect.map(|t| self.shallow(t))
            && matches!(&t, Ty::Adt { name: n, .. } if n == name)
        {
            return Some(t);
        }
        Some(Ty::Adt {
            name: name.to_string(),
            regions: vec![Region::Erased; regions],
            args: (0..args).map(|_| self.var()).collect(),
        })
    }

    /// The enum and the variant that a path names.
    fn variant(&self, p: &Path) -> Option<(String, String)> {
        match p.segments.as_slice() {
            [v] => {
                let owner = self.items.variants.get(&v.name.name)?;
                Some((owner.clone(), v.name.name.clone()))
            }
            [t, v] => {
                let owner = match t.name.name.as_str() {
                    "Self" => type_key(self.scope.self_ty.as_ref()?)?,
                    n => n.to_string(),
                };
                let adt = self.items.adts.get(&owner)?;
                let prefix = format!("{}.", v.name.name);
                let is_variant = adt.fields.iter().any(|(f, _)| f.starts_with(&prefix));
                is_variant.then(|| (owner, v.name.name.clone()))
            }
            _ => None,
        }
    }

    fn unit_variant(&mut self, p: &Path) -> (Operand, Ty) {
        let owner = match p.segments.as_slice() {
            [v] => self.items.variants.get(&v.name.name).cloned(),
            [t, v] if v.name.name.starts_with(char::is_uppercase) => Some(t.name.name.clone()),
            _ => None,
        };
        let ty = owner.and_then(|o| self.instance(&o, None));
        (Operand::Const, ty.unwrap_or(Ty::Unknown))
    }

    fn struct_literal(
        &mut self,
        path: &Path,
        fields: &[FieldInit],
        base: Option<&Expr>,
        expect: Option<&Ty>,
        span: Span,
    ) -> (Operand, Ty) {
        let (name, prefix) = match self.variant(path) {
            Some((owner, variant)) => (owner, format!("{variant}.")),
            None => match last_name(path) {
                "Self" => {
                    let key = self.scope.self_ty.as_ref().and_then(type_key);
                    (key.unwrap_or_default(), String::new())
                }
                n => (n.to_string(), String::new()),
            },
        };
        let ty = self.instance(&name, expect).unwrap_or(Ty::Unknown);
        let mut parts = Vec::new();
        for f in fields {
            let field = format!("{prefix}{}", f.name.name);
            let wanted = self.items.field(&ty, &field).unwrap_or(Ty::Unknown);
            let op = match &f.value {
                Some(v) => self.argument(v, &wanted),
                None => {
                    let (place, found) = self.named(&f.name.name);
                    let (op, found) = self.read(place, found);
                    self.coerce(op, &found, &wanted, f.name.span)
                }
            };
            parts.push((Proj::Field(field), op));
        }
        if let Some(base) = base
            && let (Some(from), from_ty) = self.place(base)
        {
            // `..base` takes the fields that the literal does not write.
            self.unify(&ty, &from_ty);
            let rest: Vec<String> = match self.items.adts.get(&name) {
                Some(adt) => adt.fields.iter().map(|(f, _)| f.clone()).collect(),
                None => Vec::new(),
            };
            for f in rest {
                let step = Proj::Field(f);
                if !parts.iter().any(|(p, _)| *p == step) {
                    parts.push((step.clone(), Operand::Value(from.then(step))));
                }
            }
        }
        self.result(Rvalue::Make(parts), ty, span)
    }

    // ---- calls ----

    /// Calls a function that the model does not know: its arguments are used by value.
    fn unknown_call(&mut self, args: &[Expr], mut ops: Vec<Operand>, span: Span) -> (Operand, Ty) {
        for a in args {
            ops.push(self.argument(a, &Ty::Unknown));
        }
        self.result(Rvalue::Other(ops), Ty::Unknown, span)
    }

    fn call(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        expect: Option<&Ty>,
        span: Span,
    ) -> (Operand, Ty) {
        let ExprKind::Path(path) = &callee.kind else {
            let (place, ty) = self.place(callee);
            if let Some(p) = &place
                && let Some(r) = self.call_value(p.clone(), &ty, args, span)
            {
                return r;
            }
            self.lost(place, callee.span);
            return self.unknown_call(args, Vec::new(), span);
        };
        if let [seg] = path.segments.as_slice()
            && let Some(p) = self.lookup(&seg.name.name)
        {
            let ty = self.place_ty(&p);
            if let Some(r) = self.call_value(p.clone(), &ty, args, span) {
                return r;
            }
            return self.unknown_call(args, vec![Operand::Peek(p.local)], span);
        }
        if let Some((owner, variant)) = self.variant(path)
            && let Some(ty) = self.instance(&owner, expect)
        {
            let mut parts = Vec::new();
            for (i, a) in args.iter().enumerate() {
                let field = format!("{variant}.{i}");
                let wanted = self.items.field(&ty, &field).unwrap_or(Ty::Unknown);
                parts.push((Proj::Field(field), self.argument(a, &wanted)));
            }
            return self.result(Rvalue::Make(parts), ty, span);
        }
        // `Head::m(args)`: the signature comes from a trait, a type parameter's
        // requirements, or the concrete type. The result is checked like a method call,
        // with the first argument as the receiver (6.3, 6.4).
        if let [head, m] = path.segments.as_slice() {
            if m.name.name == "from"
                && args.len() == 1
                && let Some(r) = self.convert_call(head, &args[0], expect, span)
            {
                return r;
            }
            let sig = self
                .items
                .trait_methods
                .get(&(head.name.name.clone(), m.name.name.clone()))
                .cloned()
                .or_else(|| self.trait_method_for_param(&head.name.name, &m.name.name))
                .or_else(|| {
                    let key = match head.name.name.as_str() {
                        "Self" => self.scope.self_ty.as_ref().and_then(type_key)?,
                        n => n.to_string(),
                    };
                    match self.items.method(&key, &m.name.name) {
                        Lookup::Found(sig) => Some(sig),
                        // Not written on the type: it may be inherited as a trait default.
                        _ => self.items.inherited_method(&key, &m.name.name),
                    }
                });
            if let Some(sig) = sig {
                if sig.receiver.is_some() {
                    return self.call_with_receiver(sig, args, expect, span);
                }
                if sig.params.len() == args.len() {
                    let types: Vec<Ty> = sig.type_params.iter().map(|_| self.var()).collect();
                    return self.known_call(sig, types, Vec::new(), args, expect, span);
                }
            }
        }
        let sig = match path.segments.as_slice() {
            [f] => self.items.fns.get(&f.name.name).cloned(),
            _ => None,
        };
        match sig {
            Some(sig) if sig.receiver.is_none() && sig.params.len() == args.len() => {
                let types: Vec<Ty> = sig.type_params.iter().map(|_| self.var()).collect();
                self.known_call(sig, types, Vec::new(), args, expect, span)
            }
            _ => self.unknown_call(args, Vec::new(), span),
        }
    }

    /// A call that names its method explicitly (`Head::m(x, ..)`): the first argument is the
    /// receiver, borrowed as the signature says, and the result checked like a method call.
    fn call_with_receiver(
        &mut self,
        sig: Rc<Sig>,
        args: &[Expr],
        expect: Option<&Ty>,
        span: Span,
    ) -> (Operand, Ty) {
        if let Some((first, rest)) = args.split_first()
            && rest.len() == sig.params.len()
            && let (Some(place), ty) = self.place(first)
        {
            let mut place = place;
            let mut ty = self.shallow(&ty);
            while let Ty::Ref { to, .. } = &ty {
                place = place.then(Proj::Deref);
                ty = self.shallow(to);
            }
            return self.call_method(sig, (place, ty, first.span), rest, expect, span);
        }
        self.unknown_call(args, Vec::new(), span)
    }

    /// A call through a variable, a field, an element or a parameter (6.8). The regions that
    /// the signature quantifies are chosen again at each call, by the borrow stage.
    fn call_value(
        &mut self,
        place: Place,
        ty: &Ty,
        args: &[Expr],
        span: Span,
    ) -> Option<(Operand, Ty)> {
        let known = |t: &Ty| matches!(t, Ty::Fn { .. } | Ty::Param { .. });
        let (place, ty) = self.autoderef(place, ty.clone(), known);
        let place = place?;
        let (sig, held) = match &ty {
            Ty::Fn { .. } => (None, ty.clone()),
            Ty::Param { name, .. } => {
                let sig = self.scope.fns.get(name)?.clone();
                (Some(sig.clone()), sig)
            }
            _ => return None,
        };
        let Ty::Fn { params, ret, .. } = held else {
            return None;
        };
        if params.len() != args.len() {
            return None;
        }
        let mut ops = vec![Operand::Copy(place)];
        for (a, t) in args.iter().zip(&params) {
            ops.push(self.argument(a, &t.open(&mut |_| Region::Erased)));
        }
        let ret = ret.open(&mut |_| Region::Erased);
        Some(self.result(Rvalue::CallValue { sig, args: ops }, ret, span))
    }

    /// `T::from(x)`: picks the `From` impl for the kind of `x`, evaluated once, so the
    /// result keeps the borrow the argument lends. `None` when the type has no `From` impl
    /// indexed, so the usual resolution runs. An argument whose kind no impl takes is left
    /// `Unknown` without an error.
    fn convert_call(
        &mut self,
        head: &PathSegment,
        arg: &Expr,
        expect: Option<&Ty>,
        span: Span,
    ) -> Option<(Operand, Ty)> {
        let key = match head.name.name.as_str() {
            "Self" => type_key(self.scope.self_ty.as_ref()?)?,
            // `From::from(x)`: the target is the type expected at the call. When it is not
            // known here, the result goes in a temporary and the body decides: a hole if its
            // type may hold a reference.
            "From" => match expect.map(|e| self.shallow(e)).as_ref().and_then(type_key) {
                Some(k) => k,
                None => {
                    let (op, _) = self.expr(arg, None);
                    let ty = self.var();
                    let (res, ty) = self.result(Rvalue::Other(vec![op]), ty, span);
                    if let Operand::Value(p) = &res {
                        self.pending_from.push((span, p.local));
                    }
                    return Some((res, ty));
                }
            },
            // A type name, or an alias that resolves to one.
            n => self.items.from_target(n),
        };
        if !self.items.has_from(&key) {
            return None;
        }
        let (op, aty) = self.expr(arg, None);
        let aty = self.shallow(&aty);
        let matches = self.items.from_fits(&key, &aty);
        let [sig] = matches.as_slice() else {
            // Zero or several impls fit. The result is the target type, with its type
            // parameters fresh; after the body is lowered, if that type may hold a reference
            // the conversion is a hole (code 3), else it just runs.
            let ty = match self.items.from_result(&key) {
                Some((params, ret)) => {
                    let map: HashMap<String, Ty> =
                        params.into_iter().map(|p| (p, self.var())).collect();
                    ret.subst(&map, &HashMap::new())
                }
                None => self.var(),
            };
            let (res, ty) = self.result(Rvalue::Other(vec![op]), ty, span);
            if let Operand::Value(p) = &res {
                self.pending_from.push((span, p.local));
            }
            return Some((res, ty));
        };
        let sig = sig.clone();
        let types: Vec<Ty> = sig.type_params.iter().map(|_| self.var()).collect();
        let map: HashMap<String, Ty> = sig
            .type_params
            .iter()
            .cloned()
            .zip(types.iter().cloned())
            .collect();
        let none = HashMap::new();
        let wanted = sig.params[0].subst(&map, &none);
        let op = self.coerce(op, &aty, &wanted, arg.span);
        let op = self.element(op, &aty, arg.span);
        let ret = sig.ret.subst(&map, &none);
        if let Some(e) = expect
            && !matches!(self.shallow(&ret), Ty::Ref { .. })
        {
            self.unify(&ret, e);
        }
        Some(self.result(
            Rvalue::Call {
                sig,
                types,
                args: vec![op],
            },
            ret,
            span,
        ))
    }

    fn known_call(
        &mut self,
        sig: Rc<Sig>,
        types: Vec<Ty>,
        receiver: Vec<Operand>,
        args: &[Expr],
        expect: Option<&Ty>,
        span: Span,
    ) -> (Operand, Ty) {
        let map: HashMap<String, Ty> = sig
            .type_params
            .iter()
            .cloned()
            .zip(types.iter().cloned())
            .collect();
        let none = HashMap::new();
        let mut ops = receiver;
        let lends = Lends::new(&sig, args);
        for (a, t) in args.iter().zip(&sig.params) {
            let wanted = t.subst(&map, &none);
            let op = self.argument(a, &wanted);
            // An element that moves has a statement of its own, with the span of the argument.
            if let Some(Stmt {
                kind: StmtKind::Assign(to, Rvalue::Use(Operand::Value(from))),
                span: written,
                lends: moved,
            }) = self.blocks[self.current].stmts.last_mut()
                && from.is_element()
                && *written == a.span
                && op == Operand::Value(to.clone())
            {
                moved.clone_from(&lends);
            }
            ops.push(op);
        }
        for (p, wanted) in &sig.fn_reqs {
            // The function given for `F` fixes what its requirement leaves open.
            let given = map.get(p).map(|t| self.shallow(t));
            if let (
                Some(Ty::Fn {
                    params: a, ret: x, ..
                }),
                Ty::Fn {
                    params: b, ret: y, ..
                },
            ) = (given, wanted.subst(&map, &none))
                && a.len() == b.len()
            {
                let open = |t: &Ty| t.open(&mut |_| Region::Erased);
                for (a, b) in a.iter().zip(&b) {
                    self.unify(&open(a), &open(b));
                }
                self.unify(&open(&x), &open(&y));
            }
        }
        let ret = sig.ret.subst(&map, &none);
        if let Some(e) = expect
            && !matches!(self.shallow(&ret), Ty::Ref { .. })
        {
            self.unify(&ret, e);
        }
        let never = ret == Ty::Never;
        let rv = Rvalue::Call {
            sig,
            types,
            args: ops,
        };
        let result = self.result(rv, ret, span);
        if let Some(call) = self.blocks[self.current].stmts.last_mut() {
            call.lends = lends;
        }
        if never {
            self.unreachable();
        }
        result
    }

    /// The signature of a method reached through a type parameter's requirements and their
    /// supertraits. `None` when none, or more than one distinct trait, provides it.
    fn trait_method_for_param(&self, param: &str, method: &str) -> Option<Rc<Sig>> {
        let direct = self.scope.reqs.get(param)?;
        let mut traits: Vec<String> = Vec::new();
        let mut queue: Vec<String> = direct.clone();
        while let Some(t) = queue.pop() {
            if traits.contains(&t) {
                continue;
            }
            if let Some(supers) = self.items.supertraits.get(&t) {
                queue.extend(supers.iter().cloned());
            }
            traits.push(t);
        }
        let mut found: Option<Rc<Sig>> = None;
        for t in &traits {
            if let Some(sig) = self
                .items
                .trait_methods
                .get(&(t.clone(), method.to_string()))
            {
                if found.is_some() {
                    return None;
                }
                found = Some(sig.clone());
            }
        }
        found
    }

    fn method_call(
        &mut self,
        receiver: &Expr,
        name: &Ident,
        args: &[Expr],
        expect: Option<&Ty>,
        span: Span,
    ) -> (Operand, Ty) {
        let (place, ty) = self.place(receiver);
        let Some(place) = place else {
            return self.unknown_call(args, Vec::new(), span);
        };
        // The lookup list of 6.3: every reference is removed first.
        let mut place = place;
        let mut ty = self.shallow(&ty);
        while let Ty::Ref { to, .. } = &ty {
            place = place.then(Proj::Deref);
            ty = self.shallow(to);
        }
        // A receiver whose type is a type parameter, possibly inside a `Box`: resolve the
        // method through the parameter's requirements and their supertraits (6.3).
        {
            let mut p_place = place.clone();
            let mut p_ty = ty.clone();
            loop {
                if let Ty::Param { name: p, .. } = &p_ty
                    && let Some(sig) = self.trait_method_for_param(p, &name.name)
                    && sig.receiver.is_some()
                    && sig.params.len() == args.len()
                {
                    return self.call_method(
                        sig,
                        (p_place, p_ty, receiver.span),
                        args,
                        expect,
                        span,
                    );
                }
                match &p_ty {
                    Ty::Adt { name, args: a, .. } if name == "Box" && a.len() == 1 => {
                        p_place = p_place.then(Proj::Deref);
                        p_ty = self.shallow(&a[0]);
                    }
                    _ => break,
                }
            }
        }
        if name.name == "clone" && args.is_empty() && !matches!(ty, Ty::Str) {
            // A clone has the type of the value and shares nothing but the borrows in it.
            self.emit(StmtKind::Read(place.clone()), receiver.span);
            let holds = match self.items.is_copy(&self.deep(&ty)) {
                Some(true) => Operand::Copy(place),
                _ => Operand::Const,
            };
            return self.result(Rvalue::Use(holds), ty, span);
        }
        let sig = loop {
            let Some(key) = type_key(&ty) else {
                break None;
            };
            match self.items.method(&key, &name.name) {
                Lookup::Found(sig) => break sig.receiver.is_some().then_some(sig),
                Lookup::Unclear => break None,
                // Not written on the type: it may be inherited as a trait default.
                Lookup::Missing => {
                    if let Some(sig) = self.items.inherited_method(&key, &name.name) {
                        break sig.receiver.is_some().then_some(sig);
                    }
                }
            }
            let (step, next) = match &ty {
                Ty::Adt { name, args, .. } if name == "Box" => (Proj::Deref, args[0].clone()),
                Ty::Str | Ty::Slice(_) => break None,
                t => match view(t) {
                    Some(next) => (Proj::View, next),
                    None => break None,
                },
            };
            place = place.then(step);
            ty = self.shallow(&next);
            if matches!(ty, Ty::Ref { .. }) {
                break None;
            }
        };
        // An array has no key of its own: its methods are those of the slice.
        let sig = match (sig, &ty) {
            (None, Ty::Array(t)) => match self.items.method("[]", &name.name) {
                Lookup::Found(sig) => {
                    let slice = Ty::Slice(t.clone());
                    place = place.then(Proj::View);
                    ty = slice;
                    Some(sig)
                }
                _ => None,
            },
            (sig, _) => sig,
        };
        let Some(sig) = sig.filter(|s| s.params.len() == args.len()) else {
            return self.unknown_call(args, vec![Operand::Peek(place.local)], span);
        };
        self.call_method(sig, (place, ty, receiver.span), args, expect, span)
    }

    /// Calls a method on a known receiver place: it borrows the receiver as the signature
    /// says and models the result the same way a direct call does.
    fn call_method(
        &mut self,
        sig: Rc<Sig>,
        receiver: (Place, Ty, Span),
        args: &[Expr],
        expect: Option<&Ty>,
        span: Span,
    ) -> (Operand, Ty) {
        let (place, ty, rec_span) = receiver;
        let (mode, self_ty) = sig.receiver.clone().expect("a method has a receiver");
        let types: Vec<Ty> = sig.type_params.iter().map(|_| self.var()).collect();
        let map = sig
            .type_params
            .iter()
            .cloned()
            .zip(types.iter().cloned())
            .collect();
        self.unify(&self_ty.subst(&map, &HashMap::new()), &ty);

        let borrowed = |mutable| Ty::reference(Region::Erased, mutable, ty.clone());
        match mode {
            SelfMode::Take => {
                // The receiver moves when it is evaluated.
                let id = self.temp(ty.clone(), rec_span);
                self.emit(
                    StmtKind::Assign(Place::local(id), Rvalue::Use(Operand::Value(place))),
                    rec_span,
                );
                let first = vec![Operand::Value(Place::local(id))];
                self.known_call(sig, types, first, args, expect, span)
            }
            SelfMode::Read => {
                let id = self.temp(borrowed(false), rec_span);
                self.emit(
                    StmtKind::Assign(Place::local(id), Rvalue::Borrow(Access::Shared, place)),
                    rec_span,
                );
                let first = vec![Operand::Value(Place::local(id))];
                self.known_call(sig, types, first, args, expect, span)
            }
            SelfMode::Write | SelfMode::Inferred => {
                // The place is reserved while the arguments run, and borrowed after them.
                let held = self.reserve(place.clone(), Some(&sig.name), rec_span);
                let access = match (mode, &sig.owner) {
                    (SelfMode::Inferred, Some(owner)) => {
                        Access::Receiver(owner.clone(), sig.name.clone())
                    }
                    _ => Access::Mut,
                };
                let id = self.temp(borrowed(true), rec_span);
                let first = vec![Operand::Value(Place::local(id))];
                let mut ops = first;
                for (a, t) in args.iter().zip(&sig.params) {
                    let wanted = t.subst(&map, &HashMap::new());
                    ops.push(self.argument(a, &wanted));
                }
                self.emit(StmtKind::Peek(held), rec_span);
                self.emit(
                    StmtKind::Assign(Place::local(id), Rvalue::Borrow(access, place)),
                    rec_span,
                );
                self.known_call(sig, types, ops, &[], expect, span)
            }
        }
    }

    /// Lowers a closure to the value that holds its captures (6.2). Its body is lowered
    /// apart, to resolve its names and find how it uses the places around it.
    fn closure(
        &mut self,
        movability: Movability,
        params: &[ClosureParam],
        body: &Expr,
        span: Span,
    ) -> (Operand, Ty) {
        let first_own = self.locals.len();
        let outer = (
            std::mem::replace(&mut self.blocks, vec![Block::default()]),
            std::mem::replace(&mut self.current, 0),
            std::mem::replace(&mut self.ended, vec![Vec::new()]),
            std::mem::take(&mut self.loops),
            std::mem::take(&mut self.flexible),
            self.result,
        );
        self.names.push(HashMap::new());
        let ret = self.var();
        self.result = self.local(None, ret, body.span, LocalKind::Temp);
        for p in params {
            let ty = match &p.ty {
                Some(t) => self.items.ty(t, &self.scope),
                None => Ty::Unknown,
            };
            let id = self.local(None, ty.clone(), p.pat.span, LocalKind::Param);
            self.pattern(&p.pat, Some(Place::local(id)), &ty, Bind::Own);
        }
        let (op, _) = self.expr(body, None);
        self.discard(op, body.span);
        self.names.pop();

        let uses: Vec<(Place, Capture)> = self
            .blocks
            .iter()
            .flat_map(|b| &b.stmts)
            .flat_map(|s| self.outside_uses(s))
            .filter(|(p, _)| p.local < first_own)
            .collect();
        (
            self.blocks,
            self.current,
            self.ended,
            self.loops,
            self.flexible,
            self.result,
        ) = outer;

        let mut ops = Vec::new();
        for (place, how) in captures(uses, movability) {
            let ty = self.place_ty(&place).erased();
            // A place that is not owned cannot move, whatever the closure asks: the model
            // leaves that to a later stage.
            let owned = !place.proj.contains(&Proj::Deref);
            let (rv, ty, name, lends) = match how {
                Capture::Unclear => {
                    ops.push(Operand::Peek(place.local));
                    continue;
                }
                Capture::Move(..)
                    if !owned || self.locals[place.local].kind == LocalKind::Binding =>
                {
                    ops.push(Operand::Peek(place.local));
                    continue;
                }
                Capture::Move(path, lends) => {
                    (Rvalue::Use(Operand::Value(place)), ty, Some(path), lends)
                }
                Capture::Copy => (Rvalue::Use(Operand::Copy(place)), ty, None, None),
                Capture::Borrow(access) => {
                    let mutable = access != Access::Shared;
                    let ty = Ty::reference(Region::Erased, mutable, ty);
                    (Rvalue::Borrow(access, place), ty, None, None)
                }
            };
            let id = self.local(name.as_deref(), ty, span, LocalKind::Capture);
            self.scope_locals().push(id);
            self.emit(StmtKind::Assign(Place::local(id), rv), span);
            if let Some(capture) = self.blocks[self.current].stmts.last_mut() {
                capture.lends = lends;
            }
            ops.push(Operand::Value(Place::local(id)));
        }
        let types = ops.iter().map(|op| match op {
            Operand::Value(p) => self.locals[p.local].ty.clone(),
            _ => Ty::Unknown,
        });
        let ty = Ty::Closure(types.collect());
        let parts = ops.into_iter().enumerate();
        let parts = parts.map(|(i, op)| (Proj::Field(i.to_string()), op));
        self.result(Rvalue::Make(parts.collect()), ty, span)
    }

    /// How a statement of a closure uses each place, as a capture of it.
    fn outside_uses(&self, stmt: &Stmt) -> Vec<(Place, Capture)> {
        let kind = &stmt.kind;
        let read = || Capture::Borrow(Access::Shared);
        let mut out = Vec::new();
        for op in operands(kind) {
            match op {
                Operand::Value(p) => {
                    let how = match self.items.is_copy(&self.deep(&self.place_ty(p))) {
                        Some(true) => read(),
                        Some(false) => Capture::Move(self.path_text(p), stmt.lends.clone()),
                        None => Capture::Unclear,
                    };
                    out.push((p.clone(), how));
                }
                Operand::Copy(p) => out.push((p.clone(), read())),
                Operand::Peek(l) => out.push((Place::local(*l), Capture::Unclear)),
                Operand::Const => {}
            }
        }
        match kind {
            StmtKind::Assign(to, rv) => {
                if let Rvalue::Borrow(access, p) = rv {
                    out.push((p.clone(), Capture::Borrow(access.clone())));
                }
                out.push((to.clone(), Capture::Borrow(Access::Mut)));
            }
            StmtKind::Read(p) | StmtKind::Test(p) => out.push((p.clone(), read())),
            StmtKind::Peek(l) => out.push((Place::local(*l), Capture::Unclear)),
            StmtKind::End(_) | StmtKind::Nop => {}
        }
        out
    }

    fn path_text(&self, p: &Place) -> String {
        let mut out = self.locals[p.local].name.clone().unwrap_or_default();
        for step in &p.proj {
            if let Proj::Field(f) = step
                && !f.contains('.')
            {
                out = format!("{out}.{f}");
            }
        }
        out
    }

    fn try_(&mut self, inner: &Expr, span: Span) -> (Operand, Ty) {
        let (op, ty) = self.expr(inner, None);
        let ty = self.shallow(&ty);
        let id = self.store(op, ty.clone(), inner.span);
        // The early return ends every local and gives back no borrow that this follows.
        let (early, on) = (self.new_block(), self.new_block());
        self.goto(early);
        self.goto(on);
        self.current = early;
        self.end_scopes(0, span);
        self.current = on;
        let part = match &ty {
            Ty::Adt { name, .. } if name == "Option" => "Some.0",
            Ty::Adt { name, .. } if name == "Checked" => "Ok.0",
            _ => {
                let (_, ty) = self.lost(Some(Place::local(id)), span);
                return (Operand::Const, ty);
            }
        };
        let inner = self.items.field(&ty, part).unwrap_or(Ty::Unknown);
        let place = Place::local(id).then(Proj::Field(part.to_string()));
        (Operand::Value(place), inner)
    }

    // ---- branches and loops ----

    /// Joins the values of several branches in one temporary.
    fn join(&mut self, result: LocalId, op: Operand, ty: &Ty, span: Span) {
        let wanted = self.locals[result].ty.clone();
        let op = self.coerce(op, ty, &wanted, span);
        if self.shallow(ty) != Ty::Never {
            self.emit(
                StmtKind::Assign(Place::local(result), Rvalue::Use(op)),
                span,
            );
        }
    }

    fn branch_result(&mut self, expect: Option<&Ty>, span: Span) -> LocalId {
        let ty = match expect {
            Some(t) if self.shallow(t) != Ty::Unknown => t.clone(),
            _ => self.var(),
        };
        self.temp(ty, span)
    }

    /// Lowers a condition. The code that follows runs when it holds, and `otherwise` runs
    /// when it does not.
    fn condition(&mut self, cond: &Cond, otherwise: BlockId) {
        match cond {
            Cond::Expr(e) => {
                self.open();
                let (op, _) = self.expr(e, None);
                self.discard(op, e.span);
                self.close(e.span);
                self.goto(otherwise);
                let then = self.new_block();
                self.goto(then);
                self.current = then;
            }
            Cond::Let(pat, e) => {
                let (place, ty) = self.scrutinee(e);
                self.goto(otherwise);
                let then = self.new_block();
                self.goto(then);
                self.current = then;
                let bind = scrutinee_bind(e);
                self.pattern(pat, place, &ty, bind);
            }
        }
    }

    fn scrutinee(&mut self, e: &Expr) -> (Option<Place>, Ty) {
        let (place, ty) = self.place(e);
        if let Some(p) = &place {
            self.emit(StmtKind::Test(p.clone()), e.span);
        }
        (place, ty)
    }

    fn if_(
        &mut self,
        cond: &Cond,
        then: &crate::ast::Block,
        else_: Option<&Expr>,
        expect: Option<&Ty>,
        span: Span,
    ) -> (Operand, Ty) {
        let result = self.branch_result(expect, span);
        let (other, end) = (self.new_block(), self.new_block());
        let wanted = self.locals[result].ty.clone();
        self.open();
        self.condition(cond, other);
        let (op, ty) = self.block(then, Some(&wanted));
        if else_.is_some() {
            self.join(result, op, &ty, then.span);
        }
        self.close(end_of(then.span));
        self.goto(end);
        self.current = other;
        if let Some(e) = else_ {
            self.open();
            let (op, ty) = self.expr(e, Some(&wanted));
            self.join(result, op, &ty, e.span);
            self.close(end_of(e.span));
        }
        self.goto(end);
        self.current = end;
        match else_ {
            Some(_) => (Operand::Value(Place::local(result)), wanted),
            None => (Operand::Const, Ty::Scalar),
        }
    }

    fn match_(
        &mut self,
        scrutinee: &Expr,
        arms: &[Arm],
        expect: Option<&Ty>,
        span: Span,
    ) -> (Operand, Ty) {
        let result = self.branch_result(expect, span);
        let wanted = self.locals[result].ty.clone();
        let (place, ty) = self.scrutinee(scrutinee);
        let bind = scrutinee_bind(scrutinee);
        let head = self.current;
        let end = self.new_block();
        // An arm runs from the test, or from the guard of an earlier arm that failed.
        let mut from = vec![head];
        for arm in arms {
            let start = self.new_block();
            for b in &from {
                self.blocks[*b].next.push(start);
            }
            self.current = start;
            self.open();
            self.pattern(&arm.pat, place.clone(), &ty, bind);
            if let Some(g) = &arm.guard {
                let (op, _) = self.expr(g, None);
                self.discard(op, g.span);
                from.push(self.current);
                let body = self.new_block();
                self.goto(body);
                self.current = body;
            }
            let (op, ty) = self.expr(&arm.body, Some(&wanted));
            self.join(result, op, &ty, arm.body.span);
            self.close(end_of(arm.body.span));
            self.goto(end);
        }
        self.current = end;
        (Operand::Value(Place::local(result)), wanted)
    }

    fn enter_loop(&mut self, label: &Option<Ident>) -> (BlockId, BlockId) {
        let (head, exit) = (self.new_block(), self.new_block());
        self.goto(head);
        self.loops.push(Loop {
            label: label.as_ref().map(|l| l.name.clone()),
            head,
            exit,
            depth: self.ended.len(),
        });
        (head, exit)
    }

    /// Lowers the body of the innermost loop and goes back to its head. The scope that
    /// holds the bindings of the loop, if there is one, ends here too.
    fn loop_body(&mut self, body: &crate::ast::Block) {
        let (depth, head) = {
            let l = self.loops.last().expect("a loop is open");
            (l.depth, l.head)
        };
        let (op, _) = self.block(body, None);
        self.discard(op, body.span);
        self.end_scopes(depth, end_of(body.span));
        self.goto(head);
    }
}

/// How a closure captures a place.
#[derive(Debug, Clone, PartialEq)]
enum Capture {
    Borrow(Access),
    Copy,
    /// The whole variable moves, because the body moves this path of it. The call is the
    /// one that takes the path, when it could borrow it.
    Move(String, Option<Rc<Lends>>),
    Unclear,
}

/// Joins the uses of a closure body into its captures: one for each path, up to an index
/// or a method call on what it holds, and the strongest use wins.
fn captures(uses: Vec<(Place, Capture)>, movability: Movability) -> Vec<(Place, Capture)> {
    let mut out: Vec<(Place, Capture)> = Vec::new();
    for (mut place, how) in uses {
        let whole = matches!(how, Capture::Move(..) | Capture::Unclear);
        let end = place
            .proj
            .iter()
            .position(|s| matches!(s, Proj::Index | Proj::View));
        let end = end.unwrap_or(place.proj.len());
        place
            .proj
            .truncate(if whole || movability == Movability::Move {
                0
            } else {
                end
            });
        let how = match (movability, how) {
            (_, Capture::Unclear) => Capture::Unclear,
            // A `move fn` moves its variables whatever the body does with them.
            (Movability::Move, Capture::Move(path, _)) => Capture::Move(path, None),
            (Movability::Move, _) => Capture::Move(String::new(), None),
            (Movability::Copy, _) => Capture::Copy,
            (Movability::Inferred, how) => how,
        };
        // The paths that overlap become one: the shorter place, with the stronger use.
        let mut merged = (place, how);
        out.retain(|(p, h)| {
            if !p.is_prefix_of(&merged.0) && !merged.0.is_prefix_of(p) {
                return true;
            }
            if p.proj.len() < merged.0.proj.len() {
                merged.0 = p.clone();
            }
            if rank(h) >= rank(&merged.1) {
                merged.1 = h.clone();
            }
            false
        });
        out.push(merged);
    }
    out
}

fn rank(c: &Capture) -> u8 {
    match c {
        Capture::Borrow(Access::Shared) | Capture::Copy => 0,
        Capture::Borrow(Access::Receiver(..)) => 1,
        Capture::Borrow(Access::Mut) => 2,
        Capture::Move(..) => 3,
        Capture::Unclear => 4,
    }
}

/// A binding over an owned place takes its part when the arm uses it by value. Then every
/// use of the binding is a use of the part, and there is no borrow.
fn settle(body: &mut Body, items: &Items, f: &Flexible) {
    let through = Place::local(f.holder).then(Proj::Deref);
    let mut taken = false;
    for b in &body.blocks {
        for s in &b.stmts {
            for op in operands(&s.kind) {
                if let Operand::Value(p) = op
                    && through.is_prefix_of(p)
                    && items.is_copy(&body.place_ty(items, p)) == Some(false)
                {
                    taken = true;
                }
            }
        }
    }
    // No part moves out of an element, so there the binding stays a borrow and the error
    // names it.
    if !taken || f.part.is_element() {
        return;
    }
    let (block, stmt) = f.borrow;
    body.blocks[block].stmts[stmt].kind = StmtKind::Nop;
    for b in &mut body.blocks {
        for s in &mut b.stmts {
            for p in places_mut(&mut s.kind) {
                if through.is_prefix_of(p) {
                    let mut proj = f.part.proj.clone();
                    proj.extend_from_slice(&p.proj[1..]);
                    *p = Place {
                        local: f.part.local,
                        proj,
                    };
                }
            }
        }
    }
}

/// The operands of a statement, in the order they are evaluated.
pub fn operands(kind: &StmtKind) -> Vec<&Operand> {
    match kind {
        StmtKind::Assign(_, rv) => match rv {
            Rvalue::Use(op) => vec![op],
            Rvalue::Call { args, .. } | Rvalue::CallValue { args, .. } | Rvalue::Other(args) => {
                args.iter().collect()
            }
            Rvalue::Make(parts) => parts.iter().map(|(_, op)| op).collect(),
            Rvalue::Borrow(..) | Rvalue::Next(_) | Rvalue::Function(_) => Vec::new(),
        },
        _ => Vec::new(),
    }
}

fn places_mut(kind: &mut StmtKind) -> Vec<&mut Place> {
    fn of(op: &mut Operand) -> Option<&mut Place> {
        match op {
            Operand::Value(p) | Operand::Copy(p) => Some(p),
            Operand::Const | Operand::Peek(_) => None,
        }
    }
    match kind {
        StmtKind::Read(p) | StmtKind::Test(p) => vec![p],
        StmtKind::Assign(to, rv) => {
            let mut out = vec![to];
            match rv {
                Rvalue::Use(op) => out.extend(of(op)),
                Rvalue::Borrow(_, p) => out.push(p),
                Rvalue::Call { args, .. }
                | Rvalue::CallValue { args, .. }
                | Rvalue::Other(args) => {
                    out.extend(args.iter_mut().filter_map(of));
                }
                Rvalue::Make(parts) => out.extend(parts.iter_mut().filter_map(|(_, op)| of(op))),
                Rvalue::Next(_) | Rvalue::Function(_) => {}
            }
            out
        }
        StmtKind::Peek(_) | StmtKind::End(_) | StmtKind::Nop => Vec::new(),
    }
}

fn strip(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Paren(e) => strip(e),
        _ => e,
    }
}

fn last_name(p: &Path) -> &str {
    p.segments.last().map_or("", |s| s.name.name.as_str())
}

/// Over a value that is not a place, the bindings of a pattern own their parts (5.8).
fn scrutinee_bind(e: &Expr) -> Bind {
    match &strip(e).kind {
        ExprKind::Path(_)
        | ExprKind::SelfValue
        | ExprKind::Field(..)
        | ExprKind::TupleField(..)
        | ExprKind::Index(..)
        | ExprKind::Unary(UnOp::Deref, _) => Bind::Flexible,
        _ => Bind::Own,
    }
}

fn same_head(a: &Ty, b: &Ty) -> bool {
    match (a, b) {
        (Ty::Unknown | Ty::Var(_), _) | (_, Ty::Unknown | Ty::Var(_)) => true,
        // Any value converts to a `dyn` behind a reference.
        (_, Ty::Dyn(_)) => true,
        (Ty::Adt { name: a, .. }, Ty::Adt { name: b, .. }) => a == b,
        (Ty::Param { name: a, .. }, Ty::Param { name: b, .. }) => a == b,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// Whether `&e` is a borrow of a constant (6.2), as far as the syntax shows.
fn is_constant_expr(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Lit(_) => true,
        ExprKind::Paren(e) | ExprKind::Unary(UnOp::Neg | UnOp::Not | UnOp::BitNot, e) => {
            is_constant_expr(e)
        }
        ExprKind::Tuple(es) | ExprKind::Array(es) => es.iter().all(is_constant_expr),
        ExprKind::ArrayRepeat { value, .. } => is_constant_expr(value),
        ExprKind::Binary(_, a, b) => is_constant_expr(a) && is_constant_expr(b),
        ExprKind::Struct { fields, base, .. } => {
            base.is_none()
                && fields
                    .iter()
                    .all(|f| f.value.as_ref().is_some_and(is_constant_expr))
        }
        // A variant or a constant written with its path.
        ExprKind::Path(p) => last_name(p).starts_with(char::is_uppercase),
        _ => false,
    }
}
