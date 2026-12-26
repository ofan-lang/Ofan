//! Runs a program from its typed tree (Part 7).
//!
//! Every place that a reference can point at is a slot, and a reference is a slot with the
//! path of the part inside it. A slot that ends changes its generation, and a value that is
//! moved leaves a mark. So a reference that outlives its value, or a use after a move, is
//! found when it happens: the program stops, and nothing invalid is ever read. The checker
//! should have reported such a program, so the message says that it has a gap.
//!
//! [`run`] stops before the program starts when the program is wrong, or when it reaches
//! something that is not implemented yet.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{self, BufRead, Write};
use std::rc::Rc;

use crate::ast::{BinOp, UnOp};
use crate::code::{Code, InstId, Op, Target, TypeId};
use crate::diag::{Diagnostic, Span};
use crate::program::*;
use crate::tree::*;

/// How a program ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Ended {
    /// It did not start: it has these errors.
    Rejected(Vec<Diagnostic>),
    /// It did not start: this part of it is not implemented yet.
    Unsupported(Span, String),
    /// It ran to its end, or called `exit`.
    Exit(i32),
    /// A runtime failure ended it (7.1).
    Failed(Span, String),
    /// It read a value that no longer exists, which the checker should have found.
    Gap(Span, String),
}

/// The memory for the calls of a program. The system gives it as it is used.
const STACK: usize = 256 << 20;
/// What stays free for the work of one more call.
const MARGIN: usize = 1 << 20;

/// Checks a program and runs it.
pub fn run(
    source: &str,
    input: &mut (dyn BufRead + Send),
    out: &mut (dyn Write + Send),
    err: &mut (dyn Write + Send),
) -> Ended {
    match crate::check(source) {
        crate::CheckOutcome::Rejected(errors) => return Ended::Rejected(errors),
        // A located gap: the program must not start.
        crate::CheckOutcome::Incomplete(span, what) => return Ended::Unsupported(span, what),
        _ => {}
    }
    let parsed = crate::parse(source).expect("the check parsed it");
    std::thread::scope(|s| {
        let work = || {
            let program = Program::collect(&parsed.file);
            // Everything in the file must be typed, not only what runs.
            if let Some(Stop::Unsupported(span, what)) =
                crate::infer::check_bodies(&program, &parsed.text).pop()
            {
                return Ended::Unsupported(span, what);
            }
            match Code::new(&program, &parsed.text) {
                Err(Stop::Unsupported(span, what)) => Ended::Unsupported(span, what),
                Err(Stop::Error(d)) => Ended::Rejected(vec![d]),
                Ok(code) => Machine::new(&code, input, out, err).main(),
            }
        };
        let thread = std::thread::Builder::new().stack_size(STACK);
        let thread = thread.spawn_scoped(s, work).expect("a thread starts");
        thread.join().expect("the machine does not panic")
    })
}

// ---- values ----

#[derive(Debug, Clone)]
pub enum Value {
    /// What a place holds before its first value, and after a move.
    Gone,
    Void,
    Bool(bool),
    Char(char),
    Int(i128),
    F32(f32),
    F64(f64),
    /// A tuple, an array, a struct (variant 0) or a variant, with its fields.
    Data(u32, Box<[Value]>),
    Boxed(Box<Value>),
    Vec(Vec<Value>),
    /// A `String`.
    Owned(Rc<String>),
    /// A `&str`: bytes of a text.
    Str(Rc<String>, usize, usize),
    /// A reference to a value with a size.
    Ref(Ptr),
    /// A `&[T]`: the list, the first element and the length.
    Slice(Rc<View>),
    Format(Rc<Vec<Piece>>),
    /// A function pointer: what it reaches when it is called.
    Func(Target),
}

/// A place: a slot, and the way to a part of its value.
#[derive(Debug, Clone, PartialEq)]
pub struct Ptr {
    slot: u32,
    generation: u32,
    path: Rc<[u32]>,
}

#[derive(Debug)]
pub struct View {
    pub list: Ptr,
    pub at: usize,
    pub len: usize,
}

/// A part of a format literal that was evaluated.
#[derive(Debug)]
pub enum Piece {
    Text(String),
    Hole {
        /// A reference to the value.
        value: Value,
        ty: TypeId,
        options: Options,
    },
}

impl Ptr {
    pub fn part(&self, i: usize) -> Ptr {
        let path = self.path.iter().copied().chain([i as u32]);
        Ptr {
            path: path.collect(),
            ..*self
        }
    }
}

/// What a place expression names.
#[derive(Debug, Clone)]
enum Place {
    At(Ptr),
    /// The value behind a `&str` or a `&[T]`.
    Wide(Value),
}

impl Place {
    fn reference(self) -> Value {
        match self {
            Place::At(p) => Value::Ref(p),
            Place::Wide(v) => v,
        }
    }

    /// The place of a part: a field, an element or the value of a `Box`.
    fn part(&self, i: usize) -> Place {
        match self {
            Place::At(p) => Place::At(p.part(i)),
            Place::Wide(Value::Slice(v)) => Place::At(v.list.part(v.at + i)),
            Place::Wide(_) => unreachable!("a text has no parts"),
        }
    }

    fn of(reference: Value) -> Place {
        match reference {
            Value::Ref(p) => Place::At(p),
            v => Place::Wide(v),
        }
    }
}

/// Why the evaluation of an expression did not give a value.
#[derive(Debug)]
pub enum Flow {
    Break(LoopId),
    Continue(LoopId),
    Return(Value),
    Fail(Span, String),
    Gap(Span),
    Exit(i32),
}

impl Flow {
    /// Whether the scopes that are left drop their values. A failure drops nothing (7.1).
    fn cleans(&self) -> bool {
        matches!(self, Flow::Break(_) | Flow::Continue(_) | Flow::Return(_))
    }
}

pub type Eval<T = Value> = Result<T, Flow>;

pub fn some(v: Value) -> Value {
    Value::Data(0, Box::new([v]))
}

pub fn none() -> Value {
    Value::Data(1, Box::new([]))
}

pub fn ok(v: Value) -> Value {
    Value::Data(0, Box::new([v]))
}

pub fn err(v: Value) -> Value {
    Value::Data(1, Box::new([v]))
}

/// A value of the error types that only say what went wrong.
pub fn unit() -> Value {
    Value::Data(0, Box::new([Value::Void]))
}

pub fn ordering(o: std::cmp::Ordering) -> Value {
    Value::Data((o as i8 + 1) as u32, Box::new([]))
}

pub fn text(s: String) -> Value {
    Value::Owned(Rc::new(s))
}

/// A `&str` over all of a text.
pub fn whole(s: Rc<String>) -> Value {
    let len = s.len();
    Value::Str(s, 0, len)
}

impl Value {
    pub fn int(&self) -> i128 {
        match self {
            Value::Int(n) => *n,
            v => unreachable!("an integer, not {v:?}"),
        }
    }

    pub fn str(&self) -> &str {
        match self {
            Value::Owned(s) => s,
            Value::Str(s, lo, hi) => &s[*lo..*hi],
            v => unreachable!("a text, not {v:?}"),
        }
    }

    pub fn list(&self) -> &[Value] {
        match self {
            Value::Vec(v) => v,
            Value::Data(_, v) => v,
            v => unreachable!("a list, not {v:?}"),
        }
    }

    fn list_mut(&mut self) -> &mut [Value] {
        match self {
            Value::Vec(v) => v,
            Value::Data(_, v) => v,
            v => unreachable!("a list, not {v:?}"),
        }
    }

    fn part(&self, i: usize) -> Option<&Value> {
        match self {
            Value::Boxed(v) => Some(v),
            Value::Vec(v) => v.get(i),
            Value::Data(_, v) => v.get(i),
            _ => None,
        }
    }

    fn part_mut(&mut self, i: usize) -> Option<&mut Value> {
        match self {
            Value::Boxed(v) => Some(v),
            Value::Vec(v) => v.get_mut(i),
            Value::Data(_, v) => v.get_mut(i),
            _ => None,
        }
    }
}

// ---- the machine ----

struct Slot {
    generation: u32,
    value: Value,
}

/// Where the name of a local leads.
#[derive(Debug, Clone)]
enum Name {
    Unset,
    Slot(Ptr),
    /// A binding that is a name for a part of another place (5.8).
    Alias(Place),
}

struct Frame<'a> {
    id: InstId,
    inst: &'a crate::code::Inst,
    names: Vec<Name>,
    /// Where a failure is reported, when it is not where it happens.
    at: Option<Span>,
}

impl Frame<'_> {
    fn ty(&self, e: &Expr) -> TypeId {
        self.inst.types[e.ty]
    }

    fn span(&self, e: &Expr) -> Span {
        self.at.unwrap_or(e.span)
    }
}

pub struct Machine<'a, 'o> {
    pub code: &'a Code<'a>,
    pub input: &'o mut (dyn BufRead + Send),
    pub out: &'o mut (dyn Write + Send),
    pub err: &'o mut (dyn Write + Send),
    slots: Vec<Slot>,
    free: Vec<u32>,
    /// The locals and temporaries that are alive, in the order they were made, with the type
    /// that drops them.
    scope: Vec<(Ptr, TypeId)>,
    consts: HashMap<ConstId, Ptr>,
    /// The values that borrows of constant expressions keep, by function and place.
    kept: HashMap<(InstId, Span), Ptr>,
    empty: Rc<[u32]>,
    /// The bytes of the texts that `as_bytes` has shown, which are not a list of values
    /// themselves. Holding the text keeps its address its own.
    pub bytes: HashMap<*const String, (Rc<String>, Ptr)>,
    /// The address of the stack where the program started.
    base: usize,
}

fn address() -> usize {
    let here = 0u8;
    std::ptr::addr_of!(here) as usize
}

impl<'a, 'o> Machine<'a, 'o> {
    fn new(
        code: &'a Code<'a>,
        input: &'o mut (dyn BufRead + Send),
        out: &'o mut (dyn Write + Send),
        err: &'o mut (dyn Write + Send),
    ) -> Machine<'a, 'o> {
        Machine {
            code,
            input,
            out,
            err,
            slots: Vec::new(),
            free: Vec::new(),
            scope: Vec::new(),
            consts: HashMap::new(),
            kept: HashMap::new(),
            empty: Rc::new([]),
            bytes: HashMap::new(),
            base: address(),
        }
    }

    fn main(mut self) -> Ended {
        let f = self.code.insts[self.code.main]
            .f
            .expect("`main` is a function");
        let span = self.code.program.fns[f].decl.name.span;
        let result = self.call_inst(self.code.main, Vec::new(), span);
        let result = result.and_then(|v| self.report(v, span));
        let ended = match result {
            Ok(code) | Err(Flow::Exit(code)) => Ended::Exit(code),
            Err(Flow::Fail(span, message)) => Ended::Failed(span, message),
            Err(Flow::Gap(span)) => Ended::Gap(
                span,
                "a value is used after it was moved or dropped".to_string(),
            ),
            Err(_) => unreachable!("a function catches the flow of its body"),
        };
        // A closed output has nobody to tell.
        let _ = self.out.flush();
        ended
    }

    /// The exit code for the result of `main`, after its error is written (7.5).
    fn report(&mut self, v: Value, span: Span) -> Eval<i32> {
        let Value::Data(1, fields) = v else {
            return Ok(0);
        };
        let main = &self.code.insts[self.code.main];
        let ty = main.types[main.body.value.ty];
        let ty = self.code.types[ty].parts[1][0];
        let op = self.code.main_error(ty);
        let ptr = self.alloc(fields.into_iter().next().expect("the error"));
        let mut message = String::from("error: ");
        self.show(&mut message, op, &Value::Ref(ptr), ty, span)?;
        let _ = self.out.flush();
        let _ = writeln!(self.err, "{message}");
        Ok(1)
    }

    // ---- slots ----

    pub fn alloc(&mut self, value: Value) -> Ptr {
        let slot = match self.free.pop() {
            Some(i) => {
                self.slots[i as usize].value = value;
                i
            }
            None => {
                self.slots.push(Slot {
                    generation: 0,
                    value,
                });
                self.slots.len() as u32 - 1
            }
        };
        Ptr {
            slot,
            generation: self.slots[slot as usize].generation,
            path: self.empty.clone(),
        }
    }

    /// Ends a slot and gives its value.
    pub fn end(&mut self, p: &Ptr) -> Value {
        let slot = &mut self.slots[p.slot as usize];
        slot.generation = slot.generation.wrapping_add(1);
        self.free.push(p.slot);
        std::mem::replace(&mut slot.value, Value::Gone)
    }

    /// A value that the scope drops.
    fn keep(&mut self, value: Value, ty: TypeId) -> Ptr {
        let p = self.alloc(value);
        self.scope.push((p.clone(), ty));
        p
    }

    pub fn get(&self, p: &Ptr, span: Span) -> Eval<&Value> {
        self.find(p).ok_or(Flow::Gap(span))
    }

    fn find(&self, p: &Ptr) -> Option<&Value> {
        let slot = &self.slots[p.slot as usize];
        if slot.generation != p.generation {
            return None;
        }
        let mut v = &slot.value;
        for i in p.path.iter() {
            v = v.part(*i as usize)?;
        }
        (!matches!(v, Value::Gone)).then_some(v)
    }

    /// The place itself, which may be empty.
    pub fn get_mut(&mut self, p: &Ptr, span: Span) -> Eval<&mut Value> {
        let slot = &mut self.slots[p.slot as usize];
        if slot.generation != p.generation {
            return Err(Flow::Gap(span));
        }
        let mut v = &mut slot.value;
        for i in p.path.iter() {
            v = v.part_mut(*i as usize).ok_or(Flow::Gap(span))?;
        }
        Ok(v)
    }

    pub fn take(&mut self, p: &Ptr, span: Span) -> Eval {
        match std::mem::replace(self.get_mut(p, span)?, Value::Gone) {
            Value::Gone => Err(Flow::Gap(span)),
            v => Ok(v),
        }
    }

    /// The elements behind a `&[T]`.
    pub fn view(&self, v: &View, span: Span) -> Eval<&[Value]> {
        let list = self.get(&v.list, span)?.list();
        list.get(v.at..v.at + v.len).ok_or(Flow::Gap(span))
    }

    pub fn view_mut(&mut self, v: &View, span: Span) -> Eval<&mut [Value]> {
        let list = self.get_mut(&v.list, span)?.list_mut();
        list.get_mut(v.at..v.at + v.len).ok_or(Flow::Gap(span))
    }

    // ---- drops ----

    /// Leaves a scope: its values are dropped from the last one to the first.
    fn leave<T>(&mut self, mark: usize, result: Eval<T>) -> Eval<T> {
        if matches!(&result, Err(f) if !f.cleans()) {
            return result;
        }
        while self.scope.len() > mark {
            let (p, ty) = self.scope.pop().expect("the scope is not empty");
            let v = self.end(&p);
            self.drop_value(v, ty)?;
        }
        result
    }

    pub fn drop_value(&mut self, v: Value, ty: TypeId) -> Eval<()> {
        let info = &self.code.types[ty];
        if !info.needs_drop || matches!(v, Value::Gone) {
            return Ok(());
        }
        let mut v = v;
        if let Some(f) = info.drop {
            let p = self.alloc(v);
            let span = Span { lo: 0, hi: 0 };
            self.call_inst(f, vec![Value::Ref(p.clone())], span)?;
            v = self.end(&p);
        }
        let list = !matches!(info.ty, Ty::Tuple(_) | Ty::Adt(..));
        match v {
            Value::Boxed(v) => self.drop_value(*v, info.parts[0][0])?,
            Value::Vec(vs) => {
                for v in vs {
                    self.drop_value(v, info.parts[0][0])?;
                }
            }
            Value::Data(variant, vs) => {
                let variant = if list { 0 } else { variant as usize };
                for (i, v) in vs.into_iter().enumerate() {
                    let i = if list { 0 } else { i };
                    self.drop_value(v, info.parts[variant][i])?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    // ---- calls ----

    pub fn call(&mut self, target: &Target, args: Vec<Value>, span: Span) -> Eval {
        match target {
            Target::Inst(id) => self.call_inst(*id, args, span),
            Target::Native(native, types) => native.call(self, args, types, span),
            Target::Built(op, ty) => self.built(*op, *ty, &args, span),
        }
    }

    pub fn call_inst(&mut self, id: InstId, args: Vec<Value>, span: Span) -> Eval {
        if self.base.abs_diff(address()) > STACK - MARGIN {
            return Err(Flow::Fail(span, "stack overflow".to_string()));
        }
        let inst = &self.code.insts[id];
        let mut fr = Frame {
            id,
            inst,
            names: vec![Name::Unset; inst.body.locals.len()],
            at: inst.track_caller.then_some(span),
        };
        let mark = self.scope.len();
        for ((pat, ty), v) in inst.body.params.iter().zip(args) {
            self.bind_value(&mut fr, pat, v, inst.types[*ty], span)?;
        }
        let result = match self.eval(&mut fr, &inst.body.value) {
            Err(Flow::Return(v)) => Ok(v),
            r => r,
        };
        self.leave(mark, result)
    }

    /// The impl that gives an operation to a type.
    pub fn op(&mut self, op: Op, a: TypeId, b: TypeId, args: Vec<Value>, span: Span) -> Eval {
        let target = &self.code.ops[&(op, a, b)];
        self.call(target, args, span)
    }

    // ---- patterns ----

    /// Binds a value that nothing owns yet.
    fn bind_value(
        &mut self,
        fr: &mut Frame<'a>,
        pat: &'a Pat,
        v: Value,
        ty: TypeId,
        span: Span,
    ) -> Eval<()> {
        let p = self.keep(v, ty);
        match pat {
            Pat::Bind(l) => fr.names[*l] = Name::Slot(p),
            _ => self.bind(fr, pat, &Place::At(p), false, span)?,
        }
        Ok(())
    }

    /// Gives the bindings of a pattern their parts of a place. With `peek` nothing is moved:
    /// a guard only looks at the value.
    fn bind(
        &mut self,
        fr: &mut Frame<'a>,
        pat: &'a Pat,
        at: &Place,
        peek: bool,
        span: Span,
    ) -> Eval<()> {
        match pat {
            Pat::Bind(l) => {
                let local = &fr.inst.body.locals[*l];
                fr.names[*l] = if local.alias || peek {
                    Name::Alias(at.clone())
                } else {
                    let ty = fr.inst.types[local.ty];
                    let v = self.read(at, ty, span)?;
                    Name::Slot(self.keep(v, ty))
                };
            }
            Pat::Parts(_, parts) => {
                for (i, p) in parts {
                    self.bind(fr, p, &at.part(*i as usize), peek, span)?;
                }
            }
            Pat::Behind(p) => {
                let to = self.behind(at, span)?;
                self.bind(fr, p, &to, peek, span)?;
            }
            Pat::Or(ps) => {
                for p in ps {
                    if self.fits(p, at, span)? {
                        return self.bind(fr, p, at, peek, span);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The place behind a reference that a place holds.
    fn behind(&self, at: &Place, span: Span) -> Eval<Place> {
        match at {
            Place::At(p) => Ok(Place::of(self.get(p, span)?.clone())),
            Place::Wide(_) => Ok(at.clone()),
        }
    }

    fn fits(&self, pat: &Pat, at: &Place, span: Span) -> Eval<bool> {
        let value = || match at {
            Place::At(p) => self.get(p, span),
            Place::Wide(v) => Ok(v),
        };
        Ok(match pat {
            Pat::Any | Pat::Bind(_) | Pat::Void => true,
            Pat::Int(n) => matches!(value()?, Value::Int(m) if m == n),
            Pat::Bool(b) => matches!(value()?, Value::Bool(c) if b == c),
            Pat::Char(c) => matches!(value()?, Value::Char(d) if c == d),
            Pat::Text(s) => value()?.str() == s.as_str(),
            Pat::Range(lo, hi, inclusive) => {
                let n = match value()? {
                    Value::Char(c) => i128::from(u32::from(*c)),
                    v => v.int(),
                };
                lo.is_none_or(|lo| lo <= n) && hi.is_none_or(|hi| n < hi || *inclusive && n == hi)
            }
            Pat::Parts(variant, parts) => {
                if let Some(v) = variant
                    && !matches!(value()?, Value::Data(w, _) if v == w)
                {
                    return Ok(false);
                }
                for (i, p) in parts {
                    if !self.fits(p, &at.part(*i as usize), span)? {
                        return Ok(false);
                    }
                }
                true
            }
            Pat::Behind(p) => self.fits(p, &self.behind(at, span)?, span)?,
            Pat::Or(ps) => {
                for p in ps {
                    if self.fits(p, at, span)? {
                        return Ok(true);
                    }
                }
                false
            }
        })
    }

    // ---- places ----

    /// Reads a place: a copy, or a move.
    fn read(&mut self, at: &Place, ty: TypeId, span: Span) -> Eval {
        match at {
            Place::Wide(v) => Ok(v.clone()),
            Place::At(p) if self.code.types[ty].copy => Ok(self.get(p, span)?.clone()),
            Place::At(p) => self.take(p, span),
        }
    }

    /// The value of a place that is reached without running anything.
    fn peek<'m>(&'m self, fr: &'m Frame<'a>, e: &Expr) -> Option<&'m Value> {
        match &e.kind {
            Kind::Local(l) => match &fr.names[*l] {
                Name::Slot(p) | Name::Alias(Place::At(p)) => self.find(p),
                Name::Alias(Place::Wide(v)) => Some(v),
                Name::Unset => None,
            },
            Kind::Field(b, i) => self.peek(fr, b)?.part(*i as usize),
            Kind::Deref(b) => match self.peek(fr, b)? {
                Value::Boxed(v) => Some(v),
                Value::Ref(p) => self.find(p),
                _ => None,
            },
            _ => None,
        }
    }

    /// The place that an expression names, or a temporary with its value.
    fn place(&mut self, fr: &mut Frame<'a>, e: &'a Expr) -> Eval<Place> {
        let span = fr.span(e);
        Ok(match &e.kind {
            Kind::Local(l) => match &fr.names[*l] {
                Name::Slot(p) => Place::At(p.clone()),
                Name::Alias(p) => p.clone(),
                Name::Unset => return Err(Flow::Gap(span)),
            },
            Kind::Field(b, i) => self.place(fr, b)?.part(*i as usize),
            Kind::Deref(b) => {
                let at = if is_place(b) {
                    self.place(fr, b)?
                } else {
                    let v = self.eval(fr, b)?;
                    if matches!(self.code.types[fr.ty(b)].ty, Ty::Ref(..)) {
                        return Ok(Place::of(v));
                    }
                    Place::At(self.keep(v, fr.ty(b)))
                };
                match self.code.types[fr.ty(b)].ty {
                    Ty::Ref(..) => self.behind(&at, span)?,
                    _ => at.part(0),
                }
            }
            Kind::Index(b, i) => {
                let at = self.place(fr, b)?;
                let i = self.eval(fr, i)?.int();
                let len = self.len(&at, span)?;
                at.part(self.in_range(i, len, span)?)
            }
            Kind::Const(c) => Place::At(self.constant(*c, span)?),
            _ => {
                let v = self.eval(fr, e)?;
                Place::At(self.keep(v, fr.ty(e)))
            }
        })
    }

    fn len(&self, at: &Place, span: Span) -> Eval<usize> {
        Ok(match at {
            Place::Wide(Value::Slice(v)) => v.len,
            Place::At(p) => self.get(p, span)?.list().len(),
            Place::Wide(_) => unreachable!("a text has no elements"),
        })
    }

    fn in_range(&self, i: i128, len: usize, span: Span) -> Eval<usize> {
        match usize::try_from(i) {
            Ok(i) if i < len => Ok(i),
            _ => {
                let msg = format!("index {i} is out of range: the length is {len}");
                Err(Flow::Fail(span, msg))
            }
        }
    }

    fn constant(&mut self, id: ConstId, span: Span) -> Eval<Ptr> {
        if let Some(p) = self.consts.get(&id) {
            return Ok(p.clone());
        }
        let v = self.call_inst(self.code.consts[&id], Vec::new(), span)?;
        let p = self.alloc(v);
        self.consts.insert(id, p.clone());
        Ok(p)
    }

    // ---- expressions ----

    fn eval(&mut self, fr: &mut Frame<'a>, e: &'a Expr) -> Eval {
        let span = fr.span(e);
        Ok(match &e.kind {
            Kind::Int(n) => match self.code.types[fr.ty(e)].ty {
                Ty::F32 => Value::F32(*n as f32),
                Ty::F64 => Value::F64(*n as f64),
                _ => Value::Int(*n),
            },
            Kind::Float(x) => match self.code.types[fr.ty(e)].ty {
                Ty::F32 => Value::F32(*x as f32),
                _ => Value::F64(*x),
            },
            Kind::Bool(b) => Value::Bool(*b),
            Kind::Char(c) => Value::Char(*c),
            Kind::Str(s) => whole(s.clone()),
            Kind::Void => Value::Void,
            Kind::Format(parts) => {
                let mut out = Vec::with_capacity(parts.len());
                for part in parts {
                    out.push(match part {
                        Part::Text(s) => Piece::Text(s.clone()),
                        Part::Hole { value, options } => Piece::Hole {
                            value: self.eval(fr, value)?,
                            ty: self.code.types[fr.ty(value)].parts[0][0],
                            options: options.clone(),
                        },
                    });
                }
                Value::Format(Rc::new(out))
            }
            Kind::Length(i) => match self.code.types[fr.inst.args[*i as usize]].ty {
                Ty::Len(n) => Value::Int(i128::from(n)),
                _ => unreachable!("a length parameter"),
            },
            Kind::Local(_) | Kind::Field(..) | Kind::Deref(_) | Kind::Index(..) => {
                unreachable!("a place is read by `Read`")
            }
            Kind::Const(c) => {
                let p = self.constant(*c, span)?;
                self.get(&p, span)?.clone()
            }
            Kind::Read(p) | Kind::CopyOf(p) => {
                if !is_place(p) {
                    return self.eval(fr, p);
                }
                let ty = fr.ty(p);
                if self.code.types[ty].copy {
                    if let Some(v) = self.peek(fr, p) {
                        return Ok(v.clone());
                    }
                    if let Kind::Index(b, i) = &p.kind
                        && self.peek(fr, b).is_some()
                    {
                        let i = self.eval(fr, i)?.int();
                        let v = self.peek(fr, b).ok_or(Flow::Gap(span))?;
                        if matches!(v, Value::Vec(_) | Value::Data(..)) {
                            let list = v.list();
                            let i = self.in_range(i, list.len(), span)?;
                            return Ok(list[i].clone());
                        }
                    }
                }
                let at = self.place(fr, p)?;
                self.read(&at, ty, span)?
            }
            Kind::Borrow(p)
                if is_constant(p) && matches!(self.code.types[fr.ty(e)].ty, Ty::Ref(false, _)) =>
            {
                let key = (fr.id, e.span);
                if let Some(p) = self.kept.get(&key) {
                    return Ok(Value::Ref(p.clone()));
                }
                let v = self.eval(fr, p)?;
                let p = self.alloc(v);
                self.kept.insert(key, p.clone());
                Value::Ref(p)
            }
            Kind::Borrow(p) => self.place(fr, p)?.reference(),
            Kind::Slice {
                base,
                lo,
                hi,
                inclusive,
            } => self.slice(fr, base, lo.as_deref(), hi.as_deref(), *inclusive, span)?,
            Kind::Convert(how, r) => {
                let v = self.eval(fr, r)?;
                self.convert(*how, v, span)?
            }
            Kind::List(es) => {
                let types: Vec<TypeId> = es.iter().map(|e| fr.ty(e)).collect();
                Value::Data(0, self.eval_all(fr, es, &types)?.into())
            }
            Kind::Repeat(x) => {
                let v = self.eval(fr, x)?;
                let Ty::Array(_, len) = &self.code.types[fr.ty(e)].ty else {
                    unreachable!("an array")
                };
                let Ty::Len(n) = **len else {
                    unreachable!("a concrete length")
                };
                Value::Data(0, vec![v; n as usize].into())
            }
            Kind::Make {
                variant,
                fields,
                base,
                ..
            } => self.make(fr, e, *variant, fields, base.as_deref())?,
            Kind::Unary(op, x) => {
                let v = self.eval(fr, x)?;
                self.unary(*op, v, fr.ty(e), span)?
            }
            Kind::Binary(op, x, y) => {
                let x = self.eval(fr, x)?;
                let y = self.eval(fr, y)?;
                self.binary(*op, &x, &y, fr.ty(e), span)?
            }
            Kind::Compare(op, x, y) => {
                let (a, b) = (self.operand(fr, x)?, self.operand(fr, y)?);
                Value::Bool(self.compare(*op, &a, &b, (fr.ty(x), fr.ty(y)), span)?)
            }
            Kind::And(x, y) => match self.eval(fr, x)? {
                Value::Bool(true) => self.eval(fr, y)?,
                v => v,
            },
            Kind::Or(x, y) => match self.eval(fr, x)? {
                Value::Bool(false) => self.eval(fr, y)?,
                v => v,
            },
            Kind::Cast(x) => {
                let v = self.eval(fr, x)?;
                self.cast(v, fr.ty(x), fr.ty(e))
            }
            Kind::Assign(p, x) => {
                let ty = fr.ty(p);
                let at = self.place(fr, p)?;
                let v = self.eval(fr, x)?;
                let Place::At(at) = at else {
                    unreachable!("a value with a size")
                };
                let old = std::mem::replace(self.get_mut(&at, span)?, Value::Gone);
                self.drop_value(old, ty)?;
                *self.get_mut(&at, span)? = v;
                Value::Void
            }
            Kind::AssignOp(op, p, x) => {
                let ty = fr.ty(p);
                let at = self.place(fr, p)?;
                let y = self.eval(fr, x)?;
                let Place::At(at) = at else {
                    unreachable!("a number")
                };
                let x = self.get(&at, span)?.clone();
                let v = self.binary(*op, &x, &y, ty, span)?;
                *self.get_mut(&at, span)? = v;
                Value::Void
            }
            Kind::Call(call, args) => {
                let types: Vec<TypeId> = args.iter().map(|e| fr.ty(e)).collect();
                let args = self.eval_all(fr, args, &types)?;
                let target = &fr.inst.calls[*call];
                self.call(target, args, span)?
            }
            Kind::FnItem(call) => Value::Func(fr.inst.calls[*call].clone()),
            Kind::CallValue(callee, args) => {
                // The value may be a function pointer, or a reference or box that holds one:
                // `&F`, `&mut F` and `Box<F>` all satisfy the closure traits (4.10).
                let mut v = self.eval(fr, callee)?;
                let target = loop {
                    match v {
                        Value::Func(t) => break t,
                        Value::Ref(p) => v = self.get(&p, span)?.clone(),
                        Value::Boxed(b) => v = *b,
                        other => unreachable!("a call of a function pointer, not {other:?}"),
                    }
                };
                let types: Vec<TypeId> = args.iter().map(|e| fr.ty(e)).collect();
                let args = self.eval_all(fr, args, &types)?;
                self.call(&target, args, span)?
            }
            Kind::Block(stmts, tail) => {
                let mark = self.scope.len();
                let result = self.block(fr, stmts, tail.as_deref());
                self.leave(mark, result)?
            }
            Kind::If(cond, then, other) => {
                let mark = self.scope.len();
                let result = self.branch(fr, cond, mark).and_then(|yes| match other {
                    _ if yes => self.eval(fr, then),
                    Some(other) => self.eval(fr, other),
                    None => Ok(Value::Void),
                });
                self.leave(mark, result)?
            }
            Kind::Match(on, arms) => {
                let mark = self.scope.len();
                let result = self.match_(fr, on, arms, span);
                self.leave(mark, result)?
            }
            Kind::Loop(id, body) => loop {
                let result = self.eval(fr, body);
                if self.leaves_loop(*id, result)? {
                    break Value::Void;
                }
            },
            Kind::While(id, cond, body) => loop {
                let mark = self.scope.len();
                let result = self.branch(fr, cond, mark).and_then(|yes| match yes {
                    true => self.eval(fr, body),
                    false => Err(Flow::Break(*id)),
                });
                let result = self.leave(mark, result);
                if self.leaves_loop(*id, result)? {
                    break Value::Void;
                }
            },
            Kind::For {
                id,
                pat,
                iter,
                next,
                item,
                body,
            } => {
                let mark = self.scope.len();
                let result = self.for_(fr, *id, (pat, *item), iter, *next, body, span);
                self.leave(mark, result)?
            }
            Kind::Return(x) => {
                let v = match x {
                    Some(x) => self.eval(fr, x)?,
                    None => Value::Void,
                };
                return Err(Flow::Return(v));
            }
            Kind::Break(id) => return Err(Flow::Break(*id)),
            Kind::Continue(id) => return Err(Flow::Continue(*id)),
            Kind::Try {
                value,
                convert,
                option,
            } => {
                let v = self.eval(fr, value)?;
                let Value::Data(variant, fields) = v else {
                    unreachable!("an `Option` or a `Checked`")
                };
                let field = fields.into_iter().next();
                match (variant, field) {
                    (0, Some(v)) => v,
                    (_, Some(e)) => {
                        let e = match convert {
                            Some(c) => {
                                let target = &fr.inst.calls[*c];
                                self.call(target, vec![e], span)?
                            }
                            None => e,
                        };
                        return Err(Flow::Return(err(e)));
                    }
                    (_, None) => {
                        debug_assert!(*option);
                        return Err(Flow::Return(none()));
                    }
                }
            }
        })
    }

    /// Evaluates a list from left to right. When it is left early, the values that are
    /// already there are dropped.
    fn eval_all(
        &mut self,
        fr: &mut Frame<'a>,
        es: &'a [Expr],
        types: &[TypeId],
    ) -> Eval<Vec<Value>> {
        let mut out = Vec::with_capacity(es.len());
        for e in es {
            match self.eval(fr, e) {
                Ok(v) => out.push(v),
                Err(f) => {
                    if f.cleans() {
                        for (v, ty) in out.into_iter().zip(types).rev() {
                            self.drop_value(v, *ty)?;
                        }
                    }
                    return Err(f);
                }
            }
        }
        Ok(out)
    }

    fn make(
        &mut self,
        fr: &mut Frame<'a>,
        e: &'a Expr,
        variant: u32,
        fields: &'a [(u32, Expr)],
        base: Option<&'a Expr>,
    ) -> Eval {
        let types = &self.code.types[fr.ty(e)].parts[variant as usize];
        let mut out = vec![Value::Gone; types.len()];
        for (i, x) in fields {
            match self.eval(fr, x) {
                Ok(v) => out[*i as usize] = v,
                Err(f) => {
                    if f.cleans() {
                        for (v, ty) in out.into_iter().zip(types).rev() {
                            self.drop_value(v, *ty)?;
                        }
                    }
                    return Err(f);
                }
            }
        }
        if let Some(b) = base {
            let at = self.place(fr, b)?;
            for i in 0..out.len() {
                if fields.iter().all(|(j, _)| *j as usize != i) {
                    out[i] = self.read(&at.part(i), types[i], fr.span(b))?;
                }
            }
        }
        Ok(Value::Data(variant, out.into()))
    }

    /// The value of a condition. Its temporaries end at once, but the ones of a `let`
    /// condition stay for the branch.
    fn branch(&mut self, fr: &mut Frame<'a>, cond: &'a Cond, mark: usize) -> Eval<bool> {
        match cond {
            Cond::Expr(e) => {
                let result = self.eval(fr, e);
                Ok(matches!(self.leave(mark, result)?, Value::Bool(true)))
            }
            Cond::Let(pat, e) => {
                let span = fr.span(e);
                let at = self.place(fr, e)?;
                let fits = self.fits(pat, &at, span)?;
                if fits {
                    self.bind(fr, pat, &at, false, span)?;
                }
                Ok(fits)
            }
        }
    }

    fn match_(&mut self, fr: &mut Frame<'a>, on: &'a Expr, arms: &'a [Arm], span: Span) -> Eval {
        let at = self.place(fr, on)?;
        for arm in arms {
            if !self.fits(&arm.pat, &at, span)? {
                continue;
            }
            let mark = self.scope.len();
            if let Some(g) = &arm.guard {
                self.bind(fr, &arm.pat, &at, true, span)?;
                let result = self.eval(fr, g);
                if matches!(self.leave(mark, result)?, Value::Bool(false)) {
                    continue;
                }
            }
            self.bind(fr, &arm.pat, &at, false, span)?;
            let result = self.eval(fr, &arm.body);
            return self.leave(mark, result);
        }
        unreachable!("a match covers every value")
    }

    /// Whether the body of a loop ended the loop.
    fn leaves_loop(&self, id: LoopId, result: Eval) -> Eval<bool> {
        match result {
            Ok(_) => Ok(false),
            Err(Flow::Continue(to)) if to == id => Ok(false),
            Err(Flow::Break(to)) if to == id => Ok(true),
            Err(f) => Err(f),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn for_(
        &mut self,
        fr: &mut Frame<'a>,
        id: LoopId,
        (pat, item): (&'a Pat, TyId),
        iter: &'a Expr,
        next: CallId,
        body: &'a Expr,
        span: Span,
    ) -> Eval {
        let it = self.eval(fr, iter)?;
        let it = self.keep(it, fr.ty(iter));
        let target = &fr.inst.calls[next];
        let item = fr.inst.types[item];
        loop {
            let v = self.call(target, vec![Value::Ref(it.clone())], span)?;
            let Value::Data(0, fields) = v else {
                return Ok(Value::Void);
            };
            let v = fields.into_iter().next().expect("the item");
            let mark = self.scope.len();
            self.bind_value(fr, pat, v, item, span)?;
            let result = self.eval(fr, body);
            let result = self.leave(mark, result);
            if self.leaves_loop(id, result)? {
                return Ok(Value::Void);
            }
        }
    }

    fn block(&mut self, fr: &mut Frame<'a>, stmts: &'a [Stmt], tail: Option<&'a Expr>) -> Eval {
        for s in stmts {
            let mark = self.scope.len();
            match s {
                Stmt::Expr(e) => {
                    let result = match self.eval(fr, e) {
                        Ok(v) => self.drop_value(v, fr.ty(e)),
                        Err(f) => Err(f),
                    };
                    self.leave(mark, result)?;
                }
                Stmt::Let { pat, init: None } => {
                    if let Pat::Bind(l) = pat {
                        let ty = fr.inst.types[fr.inst.body.locals[*l].ty];
                        fr.names[*l] = Name::Slot(self.keep(Value::Gone, ty));
                    }
                }
                Stmt::Let { pat, init: Some(e) } => self.let_(fr, pat, e, mark)?,
            }
        }
        match tail {
            Some(e) => self.eval(fr, e),
            None => Ok(Value::Void),
        }
    }

    fn let_(&mut self, fr: &mut Frame<'a>, pat: &'a Pat, e: &'a Expr, mark: usize) -> Eval<()> {
        let span = fr.span(e);
        // The temporaries of a format literal live as long as its variable (5.11).
        let format = self.code.types[fr.ty(e)].ty == Ty::Format;
        let bound = if let Pat::Bind(l) = pat {
            let v = self.eval(fr, e)?;
            let p = self.alloc(v);
            fr.names[*l] = Name::Slot(p.clone());
            vec![(p, fr.ty(e))]
        } else {
            let at = self.place(fr, e)?;
            let first = self.scope.len();
            self.bind(fr, pat, &at, false, span)?;
            self.scope.split_off(first)
        };
        if !format {
            self.leave(mark, Ok(()))?;
        }
        self.scope.extend(bound);
        Ok(())
    }

    // ---- references ----

    fn convert(&mut self, how: Convert, v: Value, span: Span) -> Eval {
        Ok(match (how, v) {
            (Convert::Inner, Value::Ref(p)) => self.get(&p, span)?.clone(),
            (Convert::Text, Value::Ref(p)) => match self.get(&p, span)? {
                Value::Owned(s) => whole(s.clone()),
                v => unreachable!("a `String`, not {v:?}"),
            },
            (Convert::Elements, Value::Ref(list)) => {
                let len = self.get(&list, span)?.list().len();
                Value::Slice(Rc::new(View { list, at: 0, len }))
            }
            (Convert::Boxed, Value::Ref(p)) => Value::Ref(p.part(0)),
            (_, v) => v,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn slice(
        &mut self,
        fr: &mut Frame<'a>,
        base: &'a Expr,
        lo: Option<&'a Expr>,
        hi: Option<&'a Expr>,
        inclusive: bool,
        span: Span,
    ) -> Eval {
        let at = self.place(fr, base)?;
        let mut bound = |e: Option<&'a Expr>| -> Eval<Option<i128>> {
            e.map(|e| Ok(self.eval(fr, e)?.int())).transpose()
        };
        let (lo, hi) = (bound(lo)?, bound(hi)?);
        // A text is a value of its own, and a list stays where it is.
        let view = match at {
            Place::Wide(v) => v,
            Place::At(p) => match self.get(&p, span)? {
                Value::Owned(s) => whole(s.clone()),
                v => Value::Slice(Rc::new(View {
                    len: v.list().len(),
                    list: p,
                    at: 0,
                })),
            },
        };
        let len = match &view {
            Value::Slice(v) => v.len,
            v => v.str().len(),
        };
        let first = lo.unwrap_or(0);
        let last = hi.map_or(len as i128, |h| h + i128::from(inclusive));
        if first < 0 || last < first || last > len as i128 {
            let shown = |n: Option<i128>| n.map(|n| n.to_string()).unwrap_or_default();
            let dots = if inclusive { "..=" } else { ".." };
            let (lo, hi) = (shown(lo), shown(hi));
            let msg = format!("the range {lo}{dots}{hi} is out of range: the length is {len}");
            return Err(Flow::Fail(span, msg));
        }
        let (first, last) = (first as usize, last as usize);
        Ok(match view {
            Value::Slice(v) => Value::Slice(Rc::new(View {
                list: v.list.clone(),
                at: v.at + first,
                len: last - first,
            })),
            Value::Str(s, start, _) => {
                let (lo, hi) = (start + first, start + last);
                for n in [first, last] {
                    if !s.is_char_boundary(start + n) {
                        let msg = format!("byte {n} is inside a character of the text");
                        return Err(Flow::Fail(span, msg));
                    }
                }
                Value::Str(s, lo, hi)
            }
            _ => unreachable!("a list or a text"),
        })
    }

    // ---- operators ----

    /// An operand of a comparison: a number, or a reference to anything else.
    fn operand(&mut self, fr: &mut Frame<'a>, e: &'a Expr) -> Eval {
        if self.is_scalar(fr.ty(e)) {
            if !is_place(e) {
                return self.eval(fr, e);
            }
            if let Some(v) = self.peek(fr, e) {
                return Ok(v.clone());
            }
            let at = self.place(fr, e)?;
            return self.read(&at, fr.ty(e), fr.span(e));
        }
        Ok(self.place(fr, e)?.reference())
    }

    pub fn is_scalar(&self, ty: TypeId) -> bool {
        use Ty::*;
        matches!(self.code.types[ty].ty, Int(_) | F32 | F64 | Bool | Char)
    }

    fn compare(
        &mut self,
        op: BinOp,
        a: &Value,
        b: &Value,
        (ta, tb): (TypeId, TypeId),
        span: Span,
    ) -> Eval<bool> {
        if matches!(op, BinOp::Eq | BinOp::Ne) {
            let same = if self.is_scalar(ta) && ta == tb {
                scalar_order(a, b) == Some(std::cmp::Ordering::Equal)
            } else if self.code.is_text(ta) && self.code.is_text(tb) {
                self.text(a, span)? == self.text(b, span)?
            } else {
                self.equal(a, b, ta, tb, span)?
            };
            return Ok(same == (op == BinOp::Eq));
        }
        let order = if self.is_scalar(ta) && ta == tb {
            scalar_order(a, b)
        } else if self.code.is_text(ta) && self.code.is_text(tb) {
            Some(self.text(a, span)?.cmp(self.text(b, span)?))
        } else {
            self.order(Op::Compare, a, b, ta, tb, span)?
        };
        Ok(order.is_some_and(|o| match op {
            BinOp::Lt => o.is_lt(),
            BinOp::Le => o.is_le(),
            BinOp::Gt => o.is_gt(),
            _ => o.is_ge(),
        }))
    }

    /// The text behind a reference to a `String` or a `str`.
    pub fn text<'v>(&'v self, v: &'v Value, span: Span) -> Eval<&'v str> {
        Ok(match v {
            Value::Ref(p) => self.get(p, span)?.str(),
            v => v.str(),
        })
    }

    fn unary(&self, op: UnOp, v: Value, ty: TypeId, span: Span) -> Eval {
        let t = match &self.code.types[ty].ty {
            Ty::Int(t) => *t,
            _ => {
                return Ok(match v {
                    Value::Bool(b) => Value::Bool(!b),
                    Value::F32(x) => Value::F32(-x),
                    Value::F64(x) => Value::F64(-x),
                    v => unreachable!("a number, not {v:?}"),
                });
            }
        };
        let n = v.int();
        Ok(Value::Int(match op {
            UnOp::BitNot => t.wrap(!n),
            UnOp::WrapNeg => t.wrap(-n),
            UnOp::SatNeg => (-n).clamp(t.min(), t.max()),
            _ if t.holds(-n) => -n,
            _ => {
                let msg = format!("`-({n})` does not fit `{}`", t.name());
                return Err(Flow::Fail(span, msg));
            }
        }))
    }

    fn binary(&self, op: BinOp, x: &Value, y: &Value, ty: TypeId, span: Span) -> Eval {
        let t = match &self.code.types[ty].ty {
            Ty::Int(t) => *t,
            _ => {
                return Ok(match (x, y) {
                    (Value::F32(x), Value::F32(y)) => Value::F32(match op {
                        BinOp::Add => x + y,
                        BinOp::Sub => x - y,
                        BinOp::Mul => x * y,
                        _ => x / y,
                    }),
                    (Value::F64(x), Value::F64(y)) => Value::F64(match op {
                        BinOp::Add => x + y,
                        BinOp::Sub => x - y,
                        BinOp::Mul => x * y,
                        _ => x / y,
                    }),
                    _ => unreachable!("two floats, not {x:?} and {y:?}"),
                });
            }
        };
        let (x, y) = (x.int(), y.int());
        let fail = |msg: String| Err(Flow::Fail(span, msg));
        let n = match op {
            BinOp::Add | BinOp::WrapAdd | BinOp::SatAdd => x + y,
            BinOp::Sub | BinOp::WrapSub | BinOp::SatSub => x - y,
            // Two 64-bit factors always fit in 128 bits with a sign, except the largest ones.
            BinOp::Mul | BinOp::WrapMul | BinOp::SatMul => match x.checked_mul(y) {
                Some(n) => n,
                None if op == BinOp::WrapMul => x.wrapping_mul(y),
                None => i128::MAX,
            },
            BinOp::Div | BinOp::Rem if y == 0 => {
                return fail(format!("`{x} {} 0`: the divisor is zero", op.as_str()));
            }
            BinOp::Div => x / y,
            BinOp::Rem if t.holds(x / y) => x % y,
            BinOp::Rem => t.max() + 1,
            BinOp::Shl | BinOp::Shr => {
                if !(0..i128::from(t.bits())).contains(&y) {
                    let msg = format!(
                        "a shift by {y} does not fit the {} bits of `{}`",
                        t.bits(),
                        t.name()
                    );
                    return fail(msg);
                }
                return Ok(Value::Int(match op {
                    BinOp::Shl => t.wrap(x << y),
                    _ => x >> y,
                }));
            }
            BinOp::BitAnd => x & y,
            BinOp::BitOr => x | y,
            BinOp::BitXor => x ^ y,
            _ => unreachable!("an arithmetic operator"),
        };
        Ok(Value::Int(match op {
            BinOp::WrapAdd | BinOp::WrapSub | BinOp::WrapMul => t.wrap(n),
            BinOp::SatAdd | BinOp::SatSub | BinOp::SatMul => n.clamp(t.min(), t.max()),
            _ if t.holds(n) => n,
            _ => {
                return fail(format!(
                    "`{x} {} {y}` does not fit `{}`",
                    op.as_str(),
                    t.name()
                ));
            }
        }))
    }

    fn cast(&self, v: Value, from: TypeId, to: TypeId) -> Value {
        let n = match &v {
            Value::Int(n) => *n,
            Value::Bool(b) => i128::from(*b),
            Value::Char(c) => i128::from(u32::from(*c)),
            Value::Data(variant, _) => match &self.code.types[from].ty {
                Ty::Adt(id, _) => {
                    self.code.program.adts[*id].variants[*variant as usize].discriminant
                }
                _ => unreachable!("an enum"),
            },
            Value::F32(x) => {
                return match &self.code.types[to].ty {
                    // The conversion saturates, and NaN gives 0.
                    Ty::Int(t) => Value::Int((*x as i128).clamp(t.min(), t.max())),
                    Ty::F64 => Value::F64(f64::from(*x)),
                    _ => v,
                };
            }
            Value::F64(x) => {
                return match &self.code.types[to].ty {
                    Ty::Int(t) => Value::Int((*x as i128).clamp(t.min(), t.max())),
                    Ty::F32 => Value::F32(*x as f32),
                    _ => v,
                };
            }
            v => unreachable!("a number, not {v:?}"),
        };
        match &self.code.types[to].ty {
            Ty::Int(t) => Value::Int(t.wrap(n)),
            Ty::F32 => Value::F32(n as f32),
            Ty::F64 => Value::F64(n as f64),
            Ty::Char => Value::Char(char::from(n as u8)),
            _ => v,
        }
    }

    // ---- output ----

    pub fn print(&mut self, s: &str, span: Span) -> Eval {
        written(self.out.write_all(s.as_bytes()), span)
    }

    /// Standard error is written after what standard output already holds.
    pub fn eprint(&mut self, s: &str, span: Span) -> Eval {
        written(self.err.write_all(s.as_bytes()), span)
    }

    pub fn fail(&self, span: Span, message: impl Into<String>) -> Eval {
        Err(Flow::Fail(span, message.into()))
    }

    /// Writes a value as a text of its own.
    pub fn to_text(&mut self, op: Op, v: &Value, ty: TypeId, span: Span) -> Eval<String> {
        let mut out = String::new();
        self.show(&mut out, op, v, ty, span)?;
        Ok(out)
    }

    /// Writes a value behind a reference with `Display` or `Debug`.
    pub fn show(
        &mut self,
        out: &mut String,
        op: Op,
        v: &Value,
        ty: TypeId,
        span: Span,
    ) -> Eval<()> {
        let target = &self.code.ops[&(op, ty, ty)];
        if let Target::Built(..) = target {
            return self.show_built(out, op, v, ty, span);
        }
        // The formatter holds what is written so far while the program writes to it.
        let so_far = text(std::mem::take(out));
        let f = self.alloc(Value::Data(0, Box::new([so_far])));
        self.call(target, vec![v.clone(), Value::Ref(f.clone())], span)?;
        if let Value::Data(_, fields) = self.end(&f) {
            let _ = write!(out, "{}", fields[0].str());
        }
        Ok(())
    }
}

/// A closed pipe ends the program without a message (7.1).
fn written(result: io::Result<()>, span: Span) -> Eval {
    match result {
        Ok(()) => Ok(Value::Void),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Err(Flow::Exit(141)),
        Err(e) => Err(Flow::Fail(span, format!("cannot write the output: {e}"))),
    }
}

/// Whether a borrow of the expression borrows a constant, which lives as long as the program.
fn is_constant(e: &Expr) -> bool {
    match &e.kind {
        Kind::Int(_) | Kind::Float(_) | Kind::Bool(_) | Kind::Char(_) | Kind::Str(_) => true,
        Kind::Unary(_, e) => is_constant(e),
        Kind::List(es) => es.iter().all(is_constant),
        _ => false,
    }
}

pub fn scalar_order(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Int(a), Value::Int(b)) => Some(a.cmp(b)),
        (Value::Bool(a), Value::Bool(b)) => Some(a.cmp(b)),
        (Value::Char(a), Value::Char(b)) => Some(a.cmp(b)),
        (Value::F32(a), Value::F32(b)) => a.partial_cmp(b),
        (Value::F64(a), Value::F64(b)) => a.partial_cmp(b),
        _ => unreachable!("two numbers, not {a:?} and {b:?}"),
    }
}
