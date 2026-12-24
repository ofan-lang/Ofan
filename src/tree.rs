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

#[derive(Debug, Clone)]
pub struct Body {
    pub params: Vec<Pat>,
    pub locals: Vec<Local>,
    pub types: Vec<Ty>,
    /// For each type, whether it is Copy.
    pub copy: Vec<bool>,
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
    Str(Rc<str>),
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
    Call(Callee, Vec<Expr>),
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
        next: Callee,
        body: Box<Expr>,
    },
    Return(Option<Box<Expr>>),
    Break(LoopId),
    Continue(LoopId),
    /// `?`, with the conversion of the error when the two error types differ.
    Try {
        value: Box<Expr>,
        convert: Option<Callee>,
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
    Hole {
        value: Expr,
        options: Option<String>,
    },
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
    Text(Rc<str>),
    Range(Option<i128>, Option<i128>, bool),
    /// The fields of a tuple, a struct or a variant, by position.
    Parts(Option<u32>, Vec<(u32, Pat)>),
    /// The value behind a reference.
    Behind(Box<Pat>),
    Or(Vec<Pat>),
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
