//! Typed function bodies: what [`crate::infer`] builds and a program runs from.
//!
//! A node says exactly what happens: which function a call reaches, where a reference
//! converts, where a value is read from a place. The types are kept in a table of the
//! body, because a type may be found after the node that has it.

use std::rc::Rc;

use crate::ast::{BinOp, UnOp};
use crate::diag::Span;
use crate::program::{AdtId, ConstId, FnId, TraitId, Ty};

pub type LocalId = usize;
pub type TyId = usize;
pub type LoopId = usize;
/// A call of the body, by its place in `Body::calls`.
pub type CallId = usize;

#[derive(Debug, Clone)]
pub struct Body {
    pub params: Vec<(Pat, TyId)>,
    pub locals: Vec<Local>,
    pub types: Vec<Ty>,
    /// For each type, whether it is Copy.
    pub copy: Vec<bool>,
    pub calls: Vec<Callee>,
    pub value: Expr,
}

#[derive(Debug, Clone)]
pub struct Local {
    pub name: String,
    pub ty: TyId,
    /// The binding is a name for a part of another place, not a place of its own (5.8).
    pub alias: bool,
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: Kind,
    pub ty: TyId,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Kind {
    Int(i128),
    Float(f64),
    Bool(bool),
    Char(char),
    Str(Rc<String>),
    Void,
    Format(Vec<Part>),
    /// A length parameter used as a value.
    Length(u32),

    // Places.
    Local(LocalId),
    Field(Box<Expr>, u32),
    Deref(Box<Expr>),
    Index(Box<Expr>, Box<Expr>),

    /// Reads a place: a copy, or a move.
    Read(Box<Expr>),
    /// `copy e`
    CopyOf(Box<Expr>),
    /// A borrow of a place, or of a value kept in a temporary.
    Borrow(Box<Expr>),
    /// A borrow of a range of elements, or of a part of a text.
    Slice {
        base: Box<Expr>,
        lo: Option<Box<Expr>>,
        hi: Option<Box<Expr>>,
        inclusive: bool,
    },
    /// Follows one step of the table of reference conversions (4.5).
    Convert(Convert, Box<Expr>),
    Const(ConstId),
    /// The elements of a tuple or an array.
    List(Vec<Expr>),
    Repeat(Box<Expr>),
    /// A struct (variant 0) or a variant, with its fields in the order written.
    Make {
        adt: AdtId,
        variant: u32,
        fields: Vec<(u32, Expr)>,
        base: Option<Box<Expr>>,
    },
    Unary(UnOp, Box<Expr>),
    /// Arithmetic on numbers. Shifts take a right operand of another type.
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// `==` and the others. The operands are borrowed (5.2).
    Compare(BinOp, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Cast(Box<Expr>),
    /// The place, and the value.
    Assign(Box<Expr>, Box<Expr>),
    AssignOp(BinOp, Box<Expr>, Box<Expr>),
    Call(CallId, Vec<Expr>),
    /// A function with a name used as a value: the call that resolves it.
    FnItem(CallId),
    /// A call of a value whose type is a function pointer: the callee and the arguments.
    CallValue(Box<Expr>, Vec<Expr>),
    Block(Vec<Stmt>, Option<Box<Expr>>),
    If(Box<Cond>, Box<Expr>, Option<Box<Expr>>),
    Match(Box<Expr>, Vec<Arm>),
    Loop(LoopId, Box<Expr>),
    While(LoopId, Box<Cond>, Box<Expr>),
    For {
        id: LoopId,
        pat: Pat,
        /// The iterator, and the function that gives its next value.
        iter: Box<Expr>,
        next: CallId,
        /// The type of a value of the iterator.
        item: TyId,
        body: Box<Expr>,
    },
    Return(Option<Box<Expr>>),
    Break(LoopId),
    Continue(LoopId),
    /// `?`, with the conversion of the error when the two error types differ.
    Try {
        value: Box<Expr>,
        convert: Option<CallId>,
        option: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Convert {
    /// `&&T` to `&T`
    Inner,
    /// `&String` to `&str`
    Text,
    /// `&Vec<T>` or `&[N of T]` to `&[T]`
    Elements,
    /// `&Box<T>` to `&T`
    Boxed,
}

#[derive(Debug, Clone)]
pub enum Callee {
    Fn(FnId, Vec<TyId>),
    /// A method of a trait. The type of `Self` comes first, then the arguments of the
    /// trait, then the ones of the method. The impl is found when the call runs.
    Trait(TraitId, FnId, Vec<TyId>),
}

#[derive(Debug, Clone)]
pub enum Part {
    Text(String),
    Hole { value: Expr, options: Options },
}

/// The options of a hole (5.11): `[[fill]align][+][0][width][.precision][type]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Options {
    pub fill: Option<char>,
    pub align: Option<char>,
    pub plus: bool,
    pub zero: bool,
    pub width: Option<usize>,
    pub precision: Option<usize>,
    /// `?`, `x`, `X`, `b`, `o` or `e`.
    pub form: Option<char>,
}

impl Options {
    /// Reads options that the lexer has accepted.
    pub fn read(text: &str) -> Options {
        let mut o = Options::default();
        let mut rest = text;
        let is_align = |c: &char| matches!(c, '<' | '>' | '^');
        let mut chars = text.chars();
        let (first, second) = (chars.next(), chars.next());
        if let Some(align) = second.filter(is_align) {
            (o.fill, o.align) = (first, Some(align));
            rest = chars.as_str();
        } else if let Some(align) = first.filter(is_align) {
            o.align = Some(align);
            rest = &text[1..];
        }
        let mut flag = |c: char| match rest.strip_prefix(c) {
            Some(r) => {
                rest = r;
                true
            }
            None => false,
        };
        (o.plus, o.zero) = (flag('+'), flag('0'));
        let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let (width, mut rest) = rest.split_at(digits(rest));
        o.width = width.parse().ok();
        if let Some(r) = rest.strip_prefix('.') {
            let (precision, r) = r.split_at(digits(r));
            o.precision = precision.parse().ok();
            rest = r;
        }
        o.form = rest.chars().next();
        o
    }
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let { pat: Pat, init: Option<Expr> },
    Expr(Expr),
}

#[derive(Debug, Clone)]
pub enum Cond {
    Expr(Expr),
    Let(Pat, Expr),
}

#[derive(Debug, Clone)]
pub struct Arm {
    pub pat: Pat,
    pub guard: Option<Expr>,
    pub body: Expr,
}

#[derive(Debug, Clone)]
pub enum Pat {
    Any,
    Bind(LocalId),
    Int(i128),
    Bool(bool),
    Char(char),
    Void,
    Text(Rc<String>),
    Range(Option<i128>, Option<i128>, bool),
    /// The fields of a tuple, a struct or a variant, by position.
    Parts(Option<u32>, Vec<(u32, Pat)>),
    /// The value behind a reference.
    Behind(Box<Pat>),
    Or(Vec<Pat>),
}

impl Expr {
    /// Calls `f` with the expression and with every one inside it.
    pub fn walk<'a>(&'a self, f: &mut impl FnMut(&'a Expr)) {
        f(self);
        let mut list = |es: &mut dyn Iterator<Item = &'a Expr>| {
            for e in es {
                e.walk(f);
            }
        };
        match &self.kind {
            Kind::Field(e, _)
            | Kind::Deref(e)
            | Kind::Read(e)
            | Kind::CopyOf(e)
            | Kind::Borrow(e)
            | Kind::Convert(_, e)
            | Kind::Repeat(e)
            | Kind::Unary(_, e)
            | Kind::Cast(e)
            | Kind::Loop(_, e)
            | Kind::Try { value: e, .. } => e.walk(f),
            Kind::Index(a, b)
            | Kind::Binary(_, a, b)
            | Kind::Compare(_, a, b)
            | Kind::And(a, b)
            | Kind::Or(a, b)
            | Kind::Assign(a, b)
            | Kind::AssignOp(_, a, b) => list(&mut [&**a, &**b].into_iter()),
            Kind::Slice { base, lo, hi, .. } => {
                base.walk(f);
                lo.iter().chain(hi).for_each(|e| e.walk(f));
            }
            Kind::List(es) | Kind::Call(_, es) => list(&mut es.iter()),
            Kind::CallValue(callee, es) => list(&mut std::iter::once(&**callee).chain(es)),
            Kind::Make { fields, base, .. } => {
                list(&mut fields.iter().map(|(_, e)| e).chain(base.as_deref()));
            }
            Kind::Format(parts) => list(&mut parts.iter().filter_map(|p| match p {
                Part::Hole { value, .. } => Some(value),
                Part::Text(_) => None,
            })),
            Kind::Block(stmts, tail) => {
                let inside = |s: &'a Stmt| match s {
                    Stmt::Let { init, .. } => init.as_ref(),
                    Stmt::Expr(e) => Some(e),
                };
                list(&mut stmts.iter().filter_map(inside).chain(tail.as_deref()));
            }
            Kind::If(c, then, other) => {
                c.expr().walk(f);
                then.walk(f);
                other.iter().for_each(|e| e.walk(f));
            }
            Kind::While(_, c, body) => {
                c.expr().walk(f);
                body.walk(f);
            }
            Kind::Match(on, arms) => {
                on.walk(f);
                for a in arms {
                    a.guard.iter().for_each(|e| e.walk(f));
                    a.body.walk(f);
                }
            }
            Kind::For { iter, body, .. } => list(&mut [&**iter, &**body].into_iter()),
            Kind::Return(e) => e.iter().for_each(|e| e.walk(f)),
            Kind::Int(_)
            | Kind::Float(_)
            | Kind::Bool(_)
            | Kind::Char(_)
            | Kind::Str(_)
            | Kind::Void
            | Kind::Length(_)
            | Kind::Local(_)
            | Kind::Const(_)
            | Kind::Break(_)
            | Kind::Continue(_)
            | Kind::FnItem(_) => {}
        }
    }
}

impl Cond {
    pub fn expr(&self) -> &Expr {
        match self {
            Cond::Expr(e) | Cond::Let(_, e) => e,
        }
    }
}

/// Whether an expression names a place.
pub fn is_place(e: &Expr) -> bool {
    matches!(
        e.kind,
        Kind::Local(_) | Kind::Field(..) | Kind::Deref(_) | Kind::Index(..)
    )
}

impl Pat {
    pub fn bindings(&self, out: &mut Vec<LocalId>) {
        match self {
            Pat::Bind(l) => out.push(*l),
            Pat::Parts(_, ps) => ps.iter().for_each(|(_, p)| p.bindings(out)),
            Pat::Behind(p) => p.bindings(out),
            // Every side binds the same names.
            Pat::Or(ps) => ps[0].bindings(out),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_read_in_order() {
        let o = Options::read(":>+08.3e");
        assert_eq!((o.fill, o.align), (Some(':'), Some('>')));
        assert!(o.plus && o.zero);
        assert_eq!(
            (o.width, o.precision, o.form),
            (Some(8), Some(3), Some('e'))
        );
        let o = Options::read("<5");
        assert_eq!((o.fill, o.align, o.width), (None, Some('<'), Some(5)));
        assert_eq!(Options::read("?").form, Some('?'));
    }
}
