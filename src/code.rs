//! What a program runs: every function that `main` reaches, with concrete types.
//!
//! A generic function gives one [`Inst`] for each set of type arguments. Everything is
//! found before the program starts, so a program that needs something that is not
//! implemented yet never runs halfway: it says so first.

use std::collections::HashMap;
use std::rc::Rc;

use crate::diag::Span;
use crate::infer::{type_const, type_fn};
use crate::native::{self, Native};
use crate::program::*;
use crate::tree::*;

pub type TypeId = usize;
pub type InstId = usize;

/// How many functions with concrete types a program may have. A generic function that calls
/// itself with a larger type each time has no end.
const LIMIT: usize = 20_000;

/// A concrete type.
#[derive(Debug)]
pub struct TypeInfo {
    pub ty: Ty,
    pub copy: bool,
    /// The function `drop` of the type itself.
    pub drop: Option<InstId>,
    /// Whether dropping a value of the type runs any code of the program.
    pub needs_drop: bool,
    /// The types of the parts: the fields of each variant, or one list with the parts of a
    /// tuple, the element of a list, or the referent.
    pub parts: Vec<Vec<TypeId>>,
}

/// What a trait of the library does to a value of any type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Op {
    Display,
    Debug,
    Equal,
    Compare,
    Ord,
    Clone,
    Default,
    Hash,
}

const OPS: [(&str, Op); 8] = [
    ("Display", Op::Display),
    ("Debug", Op::Debug),
    ("Equal", Op::Equal),
    ("Compare", Op::Compare),
    ("Ord", Op::Ord),
    ("Clone", Op::Clone),
    ("Default", Op::Default),
    ("Hash", Op::Hash),
];

/// What a call reaches.
#[derive(Clone, Debug)]
pub enum Target {
    Inst(InstId),
    /// A function that the machine supplies, with its type arguments.
    Native(Native, Rc<[TypeId]>),
    /// The impl that the compiler writes for a type.
    Built(Op, TypeId),
}

pub struct Inst {
    pub f: Option<FnId>,
    pub body: Rc<Body>,
    pub args: Vec<TypeId>,
    /// The concrete types and calls of the body.
    pub types: Vec<TypeId>,
    pub calls: Vec<Target>,
    /// A failure inside reports the place of the call (7.6).
    pub track_caller: bool,
    pub library: bool,
    /// The place in the program that first needed it.
    origin: Span,
}

pub struct Code<'a> {
    pub program: &'a Program,
    pub text: &'a str,
    pub types: Vec<TypeInfo>,
    pub insts: Vec<Inst>,
    pub consts: HashMap<ConstId, InstId>,
    /// The impls of the library traits that values need while the program runs, by the
    /// types of the two operands.
    pub ops: HashMap<(Op, TypeId, TypeId), Target>,
    pub main: InstId,
    ids: HashMap<Ty, TypeId>,
    known: HashMap<(FnId, Vec<TypeId>), InstId>,
    bodies: HashMap<FnId, Rc<Body>>,
    /// Instances whose bodies have not been looked at.
    open: Vec<InstId>,
}

impl<'a> Code<'a> {
    /// Finds everything that `main` reaches.
    pub fn new(program: &'a Program, text: &'a str) -> Res<Code<'a>> {
        let mut c = Code {
            program,
            text,
            types: Vec::new(),
            insts: Vec::new(),
            consts: HashMap::new(),
            ops: HashMap::new(),
            main: 0,
            ids: HashMap::new(),
            known: HashMap::new(),
            bodies: HashMap::new(),
            open: Vec::new(),
        };
        let Some(Name::Fn(main)) = program.name("main") else {
            return unsupported(Span { lo: 0, hi: 0 }, "a program without `main`");
        };
        let main = *main;
        c.main = c.inst(main, Vec::new(), program.fns[main].decl.name.span)?;
        c.report(main)?;
        while let Some(id) = c.open.pop() {
            c.fill(id)?;
        }
        for id in 0..c.types.len() {
            c.types[id].needs_drop = c.runs_drop(id, &mut Vec::new());
        }
        Ok(c)
    }

    /// The error of `main` is written when the program ends (7.5).
    fn report(&mut self, main: FnId) -> Res<()> {
        let span = self.program.fns[main].decl.name.span;
        let ret = self.program.fns[main].sig.clone()?.ret;
        if let Ty::Adt(_, args) = &ret {
            let e = self.ty(&args[1], span)?;
            let op = self.main_error(e);
            self.need(op, e, e, span)?;
        }
        Ok(())
    }

    /// Whether the report uses `Display` or `Debug` of the error.
    pub fn main_error(&self, e: TypeId) -> Op {
        let error = self.program.lang_trait("Error");
        match self.program.implements(&self.types[e].ty, error, &[], &[]) {
            // An `AnyError` shows its causes too, in lines of their own.
            Some(_) if !self.is_any_error(e) => Op::Display,
            _ => Op::Debug,
        }
    }

    fn is_any_error(&self, e: TypeId) -> bool {
        let adts = &self.program.adts;
        matches!(self.types[e].ty, Ty::Adt(id, _) if adts[id].library && adts[id].name == "AnyError")
    }

    // ---- types ----

    /// The concrete type for a closed type.
    pub fn ty(&mut self, ty: &Ty, span: Span) -> Res<TypeId> {
        let ty = &self.program.normal(ty, &[]);
        if let Some(id) = self.ids.get(ty) {
            return Ok(*id);
        }
        if ty.any(&mut |t| matches!(t, Ty::Var(_) | Ty::Infer | Ty::Param(..) | Ty::Proj(..))) {
            return unsupported(span, format!("the type `{}`", self.program.show(ty)));
        }
        let id = self.types.len();
        self.ids.insert(ty.clone(), id);
        self.types.push(TypeInfo {
            ty: ty.clone(),
            copy: self.program.is_copy(ty, &[]),
            drop: None,
            needs_drop: false,
            parts: Vec::new(),
        });
        let parts = match ty {
            Ty::Ref(_, t) | Ty::Array(t, _) | Ty::Slice(t) => vec![vec![self.ty(t, span)?]],
            Ty::Tuple(ts) => vec![self.all(ts, span)?],
            Ty::Adt(adt, args) => {
                let adt = &self.program.adts[*adt];
                if let Some(stop) = &adt.unsupported {
                    return Err(stop.clone());
                }
                if let Some(f) = adt.drop {
                    let args = self.all(args, span)?;
                    self.types[id].drop = Some(self.inst(f, args, span)?);
                }
                let mut parts = Vec::new();
                for v in &adt.variants {
                    let fields: Vec<Ty> = v.fields.iter().map(|(_, t)| t.subst(args)).collect();
                    parts.push(self.all(&fields, span)?);
                }
                parts
            }
            _ => Vec::new(),
        };
        self.types[id].parts = parts;
        Ok(id)
    }

    fn all(&mut self, ts: &[Ty], span: Span) -> Res<Vec<TypeId>> {
        ts.iter().map(|t| self.ty(t, span)).collect()
    }

    fn runs_drop(&self, id: TypeId, open: &mut Vec<TypeId>) -> bool {
        let t = &self.types[id];
        if t.drop.is_some() {
            return true;
        }
        if t.copy || matches!(t.ty, Ty::Ref(..) | Ty::Slice(_)) || open.contains(&id) {
            return false;
        }
        open.push(id);
        t.parts.iter().flatten().any(|p| self.runs_drop(*p, open))
    }

    // ---- functions ----

    /// The function with these type arguments.
    fn inst(&mut self, f: FnId, args: Vec<TypeId>, span: Span) -> Res<InstId> {
        let key = (f, args);
        if let Some(id) = self.known.get(&key) {
            return Ok(*id);
        }
        if self.insts.len() == LIMIT {
            return unsupported(
                span,
                format!("more than {LIMIT} functions with concrete types"),
            );
        }
        let decl = &self.program.fns[f];
        let body = match self.bodies.get(&f) {
            Some(b) => b.clone(),
            None => {
                let text = if decl.library { "" } else { self.text };
                let b = Rc::new(type_fn(self.program, text, f)?);
                self.bodies.insert(f, b.clone());
                b
            }
        };
        let id = self.insts.len();
        self.insts.push(Inst {
            f: Some(f),
            body,
            args: key.1.clone(),
            types: Vec::new(),
            calls: Vec::new(),
            track_caller: decl.track_caller,
            library: decl.library,
            origin: span,
        });
        self.known.insert(key, id);
        self.open.push(id);
        Ok(id)
    }

    /// Finds the types and the calls of a body.
    fn fill(&mut self, id: InstId) -> Res<()> {
        let body = self.insts[id].body.clone();
        let args: Vec<Ty> = {
            let args = self.insts[id].args.iter();
            args.map(|a| self.types[*a].ty.clone()).collect()
        };
        // A body of the library is not a place that the program can be shown.
        let origin = self.insts[id].library.then_some(self.insts[id].origin);
        let whole = origin.unwrap_or(body.value.span);
        let mut types = Vec::with_capacity(body.types.len());
        for t in &body.types {
            types.push(self.ty(&t.subst(&args), whole)?);
        }
        let mut calls = Vec::with_capacity(body.calls.len());
        for c in &body.calls {
            calls.push(self.reach(c, &types, whole)?);
        }
        let mut found = Vec::new();
        body.value.walk(&mut |e| found.push(e));
        for e in found {
            match &e.kind {
                Kind::Const(c) if !self.consts.contains_key(c) => {
                    let k = &self.program.consts[*c];
                    let text = if k.library { "" } else { self.text };
                    let body = Rc::new(type_const(self.program, text, *c)?);
                    self.insts.push(Inst {
                        f: None,
                        body,
                        args: Vec::new(),
                        types: Vec::new(),
                        calls: Vec::new(),
                        track_caller: false,
                        library: k.library,
                        origin: e.span,
                    });
                    self.consts.insert(*c, self.insts.len() - 1);
                    self.open.push(self.insts.len() - 1);
                }
                Kind::Format(parts) => {
                    for part in parts {
                        if let Part::Hole { value, options } = part {
                            let t = self.types[types[value.ty]].parts[0][0];
                            let debug = options.form == Some('?');
                            let op = if debug { Op::Debug } else { Op::Display };
                            self.need(op, t, t, origin.unwrap_or(e.span))?;
                        }
                    }
                }
                Kind::Compare(op, x, y) => {
                    let (a, b) = (types[x.ty], types[y.ty]);
                    let equal = matches!(op, crate::ast::BinOp::Eq | crate::ast::BinOp::Ne);
                    if !(self.is_text(a) && self.is_text(b)) {
                        let op = if equal { Op::Equal } else { Op::Compare };
                        self.need(op, a, b, origin.unwrap_or(e.span))?;
                    }
                }
                _ => {}
            }
        }
        self.insts[id].types = types;
        self.insts[id].calls = calls;
        Ok(())
    }

    pub fn is_text(&self, t: TypeId) -> bool {
        match &self.types[t].ty {
            Ty::Str => true,
            Ty::Adt(id, _) => *id == self.program.lang("String"),
            _ => false,
        }
    }

    /// What a call of a body reaches, now that every type is concrete.
    fn reach(&mut self, callee: &Callee, types: &[TypeId], span: Span) -> Res<Target> {
        let (tr, f, ids) = match callee {
            Callee::Fn(f, ids) => {
                let args = ids.iter().map(|i| types[*i]).collect();
                return self.target(*f, args, span);
            }
            Callee::Trait(tr, f, ids) => (*tr, *f, ids),
        };
        let args: Vec<TypeId> = ids.iter().map(|i| types[*i]).collect();
        self.method(tr, f, args, span)
    }

    /// The function that implements a method of a trait. The arguments are the type, the ones
    /// of the trait, and the ones of the method.
    fn method(&mut self, tr: TraitId, f: FnId, args: Vec<TypeId>, span: Span) -> Res<Target> {
        let decl = &self.program.traits[tr];
        let name = &self.program.fns[f].decl.name.name;
        let me = self.types[args[0]].ty.clone();
        let own = decl.generics.len();
        let of_trait: Vec<Ty> = args[1..own]
            .iter()
            .map(|a| self.types[*a].ty.clone())
            .collect();
        match self.program.implements(&me, tr, &of_trait, &[]) {
            Some(Found::Impl(id, binds)) => match self.program.impls[id].fns.get(name) {
                Some(&f) => {
                    let mut all = self.all(&binds, span)?;
                    all.extend(&args[own..]);
                    self.target(f, all, span)
                }
                None => self.target(f, args, span),
            },
            Some(Found::Builtin) if self.program.fns[f].decl.body.is_none() => {
                match OPS.iter().find(|(n, _)| *n == decl.name) {
                    Some((_, op)) => {
                        if *op == Op::Hash && args[own] != self.hasher(span)? {
                            return unsupported(span, "a hasher that the program defines");
                        }
                        self.need(*op, args[0], args[0], span)?;
                        Ok(Target::Built(*op, args[0]))
                    }
                    None => unsupported(
                        span,
                        format!("`{}` on `{}`", decl.name, self.program.show(&me)),
                    ),
                }
            }
            Some(_) => self.target(f, args, span),
            None => unsupported(
                span,
                format!("`{}` on `{}`", decl.name, self.program.show(&me)),
            ),
        }
    }

    fn target(&mut self, f: FnId, args: Vec<TypeId>, span: Span) -> Res<Target> {
        let decl = &self.program.fns[f];
        if !decl.is_native() {
            return Ok(Target::Inst(self.inst(f, args, span)?));
        }
        let Some(native) = native::find(&decl.name) else {
            return unsupported(span, format!("`{}`", decl.name));
        };
        // What the signature asks for is what the machine may use.
        let tys: Vec<Ty> = args.iter().map(|a| self.types[*a].ty.clone()).collect();
        for n in &decl.sig.clone()?.needs {
            let name = &self.program.traits[n.trait_].name;
            if let Some((_, op)) = OPS.iter().find(|(o, _)| o == name) {
                let t = self.ty(&n.ty.subst(&tys), span)?;
                self.need(*op, t, t, span)?;
            }
        }
        Ok(Target::Native(native, args.into()))
    }

    /// The hasher of the library, the one that built-in impls of `Hash` write to.
    fn hasher(&mut self, span: Span) -> Res<TypeId> {
        let adts = &self.program.adts;
        let id = adts
            .iter()
            .position(|a| a.library && a.name == "DefaultHasher");
        self.ty(&Ty::Adt(id.expect("the library has it"), Rc::new([])), span)
    }

    /// Finds what gives a library trait to a type, and to its parts.
    fn need(&mut self, op: Op, a: TypeId, b: TypeId, span: Span) -> Res<()> {
        if self.ops.contains_key(&(op, a, b)) {
            return Ok(());
        }
        let name = OPS
            .iter()
            .find(|(_, o)| *o == op)
            .expect("every op is listed")
            .0;
        let tr = self.program.lang_trait(name);
        let ty = self.types[a].ty.clone();
        let args = [self.types[b].ty.clone()];
        let args = if a == b { &[][..] } else { &args[..] };
        match self.program.implements(&ty, tr, args, &[]) {
            Some(Found::Impl(id, binds)) => {
                let mut binds = self.all(&binds, span)?;
                if op == Op::Hash {
                    binds.push(self.hasher(span)?);
                }
                let f = self.program.impls[id].fns.values().next();
                let Some(&f) = f else {
                    return unsupported(span, format!("an impl of `{name}` without its method"));
                };
                let target = self.target(f, binds, span)?;
                self.ops.insert((op, a, b), target);
            }
            Some(_) => {
                self.ops.insert((op, a, b), Target::Built(op, a));
                if op == Op::Clone && self.types[a].copy {
                    return Ok(());
                }
                let parts: Vec<TypeId> = self.types[a].parts.iter().flatten().copied().collect();
                for p in parts {
                    self.need(op, p, p, span)?;
                }
            }
            None if ty == Ty::Never => {
                self.ops.insert((op, a, b), Target::Built(op, a));
            }
            None => {
                return unsupported(span, format!("`{name}` on `{}`", self.program.show(&ty)));
            }
        }
        Ok(())
    }
}
