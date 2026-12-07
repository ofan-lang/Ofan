//! The syntax tree that the parser builds (Parts 2 to 5 of the reference).

use crate::diag::Span;

#[derive(Debug, Clone, PartialEq)]
pub struct Ident {
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub items: Vec<Item>,
}

// ---- items ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Package,
    Pub,
    Priv,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Movability {
    Inferred,
    Copy,
    Move,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    pub unsafe_: bool,
    /// The name, with its namespace when it has one (`ns.name`).
    pub name: String,
    pub args: Option<Vec<AttrArg>>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AttrArg {
    Lit(Expr),
    Path(Path),
    Named(Ident, Box<AttrArg>),
    Call(Ident, Vec<AttrArg>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub attrs: Vec<Attribute>,
    pub vis: Visibility,
    pub kind: ItemKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ItemKind {
    Fn(FnDecl),
    Struct(StructDecl),
    Enum(EnumDecl),
    Trait(TraitDecl),
    Impl(ImplDecl),
    TypeAlias(TypeAlias),
    BoundAlias(BoundAlias),
    Const(ConstDecl),
    Static(StaticDecl),
    Use(UseDecl),
    Mod(ModDecl),
    Derive(DeriveDecl),
    Extern(ExternBlock),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FnDecl {
    pub unsafe_: bool,
    /// `safe fn`, only in an extern block.
    pub safe: bool,
    pub extern_abi: Option<String>,
    pub name: Ident,
    pub generics: Vec<GenericEntry>,
    pub params: Vec<Param>,
    pub ret: Option<Type>,
    pub body: Option<Block>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Receiver {
    /// `self`
    Inferred,
    /// `mut self`
    Mut,
    /// `move self`
    Move,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Param {
    Receiver(Receiver, Span),
    Typed { pat: Pat, ty: Type },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub attrs: Vec<Attribute>,
    pub vis: Visibility,
    pub name: Ident,
    pub ty: Type,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StructDecl {
    pub movability: Movability,
    pub name: Ident,
    pub generics: Vec<GenericEntry>,
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum VariantData {
    Unit,
    Tuple(Vec<Type>),
    Struct(Vec<Field>),
    Discriminant(Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub attrs: Vec<Attribute>,
    pub name: Ident,
    pub data: VariantData,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumDecl {
    pub movability: Movability,
    pub name: Ident,
    pub generics: Vec<GenericEntry>,
    pub variants: Vec<Variant>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AssocType {
    pub name: Ident,
    pub bounds: Vec<Bound>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraitDecl {
    pub name: Ident,
    pub generics: Vec<GenericEntry>,
    pub assoc: Vec<AssocType>,
    pub supertraits: Vec<Bound>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImplDecl {
    pub generics: Vec<GenericEntry>,
    pub trait_: Option<Path>,
    pub ty: Type,
    pub assoc: Vec<(Ident, Type)>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeAlias {
    pub name: Ident,
    pub generics: Vec<GenericEntry>,
    pub ty: Type,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoundAlias {
    pub name: Ident,
    pub bounds: Vec<Bound>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConstDecl {
    /// `None` for `const _`.
    pub name: Option<Ident>,
    pub ty: Option<Type>,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StaticDecl {
    pub mutable: bool,
    pub name: Ident,
    pub ty: Type,
    pub value: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UseTree {
    /// `use a::b [as c];`
    Single { path: Path, rename: Option<Ident> },
    /// `use a::(b, c as d);`
    Group {
        prefix: Path,
        entries: Vec<(Ident, Option<Ident>)>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct UseDecl {
    pub tree: UseTree,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModDecl {
    pub name: Ident,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeriveDecl {
    pub traits: Vec<Path>,
    pub ty: Type,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternBlock {
    pub abi: String,
    pub items: Vec<Item>,
}

// ---- generics ----

#[derive(Debug, Clone, PartialEq)]
pub enum GenericEntry {
    /// `T`, `T needs Bounds`, `Rhs = Self`
    Param {
        name: Ident,
        bounds: Vec<Bound>,
        default: Option<Type>,
    },
    /// `(A, B) needs Bounds`
    Group {
        names: Vec<Ident>,
        bounds: Vec<Bound>,
    },
    /// `Type needs Bounds`
    Requirement { ty: Type, bounds: Vec<Bound> },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Binding {
    Eq(Ident, Type),
    Needs(Ident, Vec<Bound>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Bound {
    Trait {
        path: Path,
        bindings: Vec<Binding>,
    },
    Group {
        bounds: Vec<Bound>,
        bindings: Vec<Binding>,
    },
}

// ---- types ----

#[derive(Debug, Clone, PartialEq)]
pub struct PathSegment {
    pub name: Ident,
    pub args: Option<Vec<GenericArg>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub segments: Vec<PathSegment>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum GenericArg {
    Type(Type),
    Const(Expr),
    /// `..` as a region argument.
    Rest(Span),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Type {
    pub kind: TypeKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TypeKind {
    Path(Path),
    Void,
    Infer,
    Ref {
        region: Option<Ident>,
        mutable: bool,
        ty: Box<Type>,
    },
    RawPtr {
        mutable: bool,
        ty: Box<Type>,
    },
    Array {
        len: Box<Expr>,
        elem: Box<Type>,
    },
    Slice(Box<Type>),
    Tuple(Vec<Type>),
    Fn {
        params: Vec<Type>,
        ret: Option<Box<Type>>,
    },
    Dyn {
        region: Option<Ident>,
        bounds: Vec<Bound>,
    },
    /// `needs Bounds` in a return type.
    Opaque(Vec<Bound>),
}

// ---- patterns ----

#[derive(Debug, Clone, PartialEq)]
pub struct Pat {
    pub kind: PatKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldPat {
    pub name: Ident,
    /// `None` for the shorthand `x`.
    pub pat: Option<Pat>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PatKind {
    Wild,
    /// A bare name: a binding, or a variant or constant in scope.
    Name {
        mutable: bool,
        name: Ident,
    },
    Lit(Box<Expr>),
    Range {
        lo: Option<Box<Expr>>,
        hi: Option<Box<Expr>>,
        inclusive: bool,
    },
    Path(Path),
    TupleStruct(Path, Vec<Pat>),
    Struct {
        path: Path,
        fields: Vec<FieldPat>,
        rest: bool,
    },
    Tuple(Vec<Pat>),
    Or(Vec<Pat>),
    Paren(Box<Pat>),
}

// ---- expressions ----

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    WrapNeg,
    SatNeg,
    Not,
    BitNot,
    Deref,
    Ref,
    RefMut,
    RawConst,
    RawMut,
    Copy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Mul,
    Div,
    Rem,
    WrapMul,
    SatMul,
    Add,
    Sub,
    WrapAdd,
    WrapSub,
    SatAdd,
    SatSub,
    Shl,
    Shr,
    BitAnd,
    BitXor,
    BitOr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinOp {
    /// The level in the table of 5.2.
    pub fn level(self) -> u8 {
        use BinOp::*;
        match self {
            Mul | Div | Rem | WrapMul | SatMul => 5,
            Add | Sub | WrapAdd | WrapSub | SatAdd | SatSub => 6,
            Shl | Shr => 7,
            BitAnd => 8,
            BitXor => 9,
            BitOr => 10,
            Eq | Ne | Lt | Le | Gt | Ge => 11,
            And => 12,
            Or => 13,
        }
    }

    pub fn as_str(self) -> &'static str {
        use BinOp::*;
        match self {
            Mul => "*",
            Div => "/",
            Rem => "%",
            WrapMul => "*%",
            SatMul => "*|",
            Add => "+",
            Sub => "-",
            WrapAdd => "+%",
            WrapSub => "-%",
            SatAdd => "+|",
            SatSub => "-|",
            Shl => "<<",
            Shr => ">>",
            BitAnd => "&",
            BitXor => "^",
            BitOr => "|",
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            And => "&&",
            Or => "||",
        }
    }

    pub fn is_bitwise(self) -> bool {
        (7..=10).contains(&self.level())
    }

    pub fn is_arithmetic(self) -> bool {
        (5..=6).contains(&self.level())
    }

    pub fn is_comparison(self) -> bool {
        self.level() == 11
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Lit {
    Int { text: String, value: Option<u128> },
    Float { text: String, value: f64 },
    Str(String),
    Char(char),
    Bool(bool),
    Void,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FmtPart {
    Text(String),
    Hole {
        expr: Box<Expr>,
        options: Option<String>,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldInit {
    pub name: Ident,
    /// `None` for the shorthand `x`.
    pub value: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Cond {
    Expr(Expr),
    Let(Pat, Expr),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arm {
    pub pat: Pat,
    pub guard: Option<Expr>,
    pub body: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClosureParam {
    pub pat: Pat,
    pub ty: Option<Type>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ExprKind {
    Lit(Lit),
    Format(Vec<FmtPart>),
    Path(Path),
    SelfValue,
    Paren(Box<Expr>),
    Tuple(Vec<Expr>),
    Array(Vec<Expr>),
    ArrayRepeat {
        len: Box<Expr>,
        value: Box<Expr>,
    },
    Struct {
        path: Path,
        fields: Vec<FieldInit>,
        base: Option<Box<Expr>>,
    },
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// `a = b` (op `None`) and `a op= b`.
    Assign(Option<BinOp>, Box<Expr>, Box<Expr>),
    Cast(Box<Expr>, Type),
    Range {
        lo: Option<Box<Expr>>,
        hi: Option<Box<Expr>>,
        inclusive: bool,
    },
    Call(Box<Expr>, Vec<Expr>),
    MethodCall {
        receiver: Box<Expr>,
        name: Ident,
        generics: Option<Vec<GenericArg>>,
        args: Vec<Expr>,
    },
    Field(Box<Expr>, Ident),
    TupleField(Box<Expr>, u32, Span),
    Index(Box<Expr>, Box<Expr>),
    Try(Box<Expr>),
    Block(Block),
    Unsafe(Block),
    If {
        cond: Box<Cond>,
        then: Block,
        else_: Option<Box<Expr>>,
    },
    Match(Box<Expr>, Vec<Arm>),
    Loop(Option<Ident>, Block),
    While(Option<Ident>, Box<Cond>, Block),
    For {
        label: Option<Ident>,
        pat: Pat,
        iter: Box<Expr>,
        body: Block,
    },
    Closure {
        movability: Movability,
        params: Vec<ClosureParam>,
        ret: Option<Type>,
        body: Box<Expr>,
        /// The body is a block.
        braced: bool,
    },
    Return(Option<Box<Expr>>),
    Break(Option<Ident>),
    Continue(Option<Ident>),
}

impl ExprKind {
    /// `if`, `match`, `loop`, `while`, `for`, `unsafe { }` and blocks (2.1).
    pub fn is_block_like(&self) -> bool {
        matches!(
            self,
            ExprKind::Block(_)
                | ExprKind::Unsafe(_)
                | ExprKind::If { .. }
                | ExprKind::Match(..)
                | ExprKind::Loop(..)
                | ExprKind::While(..)
                | ExprKind::For { .. }
        )
    }
}

// ---- statements ----

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub tail: Option<Box<Expr>>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stmt {
    pub attrs: Vec<Attribute>,
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StmtKind {
    Let {
        pat: Pat,
        ty: Option<Type>,
        init: Option<Expr>,
    },
    Const(ConstDecl),
    /// An expression statement. `semi` is false for a block-like expression without `;`.
    Expr {
        expr: Expr,
        semi: bool,
    },
}
