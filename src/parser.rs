//! The parser: builds the syntax tree of Parts 2 to 5 of the reference.
//!
//! The parser stops at the first error. Every error it reports is one the reference
//! describes, with the reference's wording when the reference gives one.

use crate::ast::*;
use crate::diag::{Diagnostic, Span};
use crate::token::{FPart, Hole, Kw, P, Tok, Token};

type PResult<T> = Result<T, Diagnostic>;

const PREFIX_ORDER: &str = "the order is doc comment, attributes, `pub` or `priv`, `unsafe`, `extern`, `copy` or `move`, then the keyword";

/// The attributes of version 1 (2.5).
const KNOWN_ATTRIBUTES: [&str; 18] = [
    "layout",
    "open",
    "default",
    "deprecated",
    "variance",
    "drops_only",
    "track_caller",
    "symbol",
    "thread_local",
    "entry",
    "panic_handler",
    "global_allocator",
    "interrupt",
    "target",
    "test",
    "allow",
    "generator",
    "file_generator",
];

/// The built-in types (2.3). No declaration or local binding may take these names.
const BUILT_IN_TYPES: [&str; 17] = [
    "bool", "char", "str", "void", "never", "i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64",
    "isize", "usize", "f32", "f64",
];

/// Parses the tokens of a file.
pub fn parse_file(tokens: Vec<Token>, text: &str) -> PResult<File> {
    let mut p = Parser::new(tokens, text);
    let items = p.items(ItemCtx::Module)?;
    Ok(File { items })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemCtx {
    Module,
    /// The body of `mod name { ... }`.
    Inline,
    Impl,
    Trait,
    Extern,
}

/// Where an expression stands, for the rules on assignments (2.1, 5.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssignCtx {
    /// An expression statement, a final expression, a match arm.
    Allowed,
    /// The condition of an `if` or `while`.
    Condition,
    /// Anywhere else.
    Other,
}

struct Parser<'a> {
    toks: Vec<Token>,
    pos: usize,
    src: &'a str,
    /// In a head (2.1): a `{` after a path starts the body, not a struct literal.
    no_struct: bool,
    /// In the guard of an arm: a name before `=>` ends the guard, and is not a closure.
    in_guard: bool,
}

fn binop_of(t: &Tok) -> Option<BinOp> {
    let Tok::P(p) = t else { return None };
    Some(match p {
        P::Star => BinOp::Mul,
        P::Slash => BinOp::Div,
        P::Percent => BinOp::Rem,
        P::StarWrap => BinOp::WrapMul,
        P::StarSat => BinOp::SatMul,
        P::Plus => BinOp::Add,
        P::Minus => BinOp::Sub,
        P::PlusWrap => BinOp::WrapAdd,
        P::MinusWrap => BinOp::WrapSub,
        P::PlusSat => BinOp::SatAdd,
        P::MinusSat => BinOp::SatSub,
        P::Shl => BinOp::Shl,
        P::Shr => BinOp::Shr,
        P::Amp => BinOp::BitAnd,
        P::Caret => BinOp::BitXor,
        P::Pipe => BinOp::BitOr,
        P::EqEq => BinOp::Eq,
        P::Ne => BinOp::Ne,
        P::Lt => BinOp::Lt,
        P::Le => BinOp::Le,
        P::Gt => BinOp::Gt,
        P::Ge => BinOp::Ge,
        P::AndAnd => BinOp::And,
        P::OrOr => BinOp::Or,
        _ => return None,
    })
}

/// `=` gives `Some(None)`, `op=` gives `Some(Some(op))`.
fn assign_op_of(t: &Tok) -> Option<Option<BinOp>> {
    let Tok::P(p) = t else { return None };
    Some(match p {
        P::Eq => None,
        P::PlusEq => Some(BinOp::Add),
        P::MinusEq => Some(BinOp::Sub),
        P::StarEq => Some(BinOp::Mul),
        P::SlashEq => Some(BinOp::Div),
        P::PercentEq => Some(BinOp::Rem),
        P::AmpEq => Some(BinOp::BitAnd),
        P::PipeEq => Some(BinOp::BitOr),
        P::CaretEq => Some(BinOp::BitXor),
        P::ShlEq => Some(BinOp::Shl),
        P::ShrEq => Some(BinOp::Shr),
        P::PlusWrapEq => Some(BinOp::WrapAdd),
        P::MinusWrapEq => Some(BinOp::WrapSub),
        P::StarWrapEq => Some(BinOp::WrapMul),
        P::PlusSatEq => Some(BinOp::SatAdd),
        P::MinusSatEq => Some(BinOp::SatSub),
        P::StarSatEq => Some(BinOp::SatMul),
        _ => return None,
    })
}

/// A token that can start an expression.
fn starts_expr(t: &Tok) -> bool {
    match t {
        Tok::Ident(_)
        | Tok::Int { .. }
        | Tok::Float { .. }
        | Tok::Str(_)
        | Tok::RawStr(_)
        | Tok::Char(_)
        | Tok::FStr(_)
        | Tok::Underscore => true,
        Tok::Kw(k) => matches!(
            k,
            Kw::True
                | Kw::False
                | Kw::Void
                | Kw::SelfValue
                | Kw::SelfType
                | Kw::If
                | Kw::Match
                | Kw::Loop
                | Kw::While
                | Kw::For
                | Kw::Unsafe
                | Kw::Fn
                | Kw::Copy
                | Kw::Move
                | Kw::Return
                | Kw::Break
                | Kw::Continue
        ),
        Tok::P(p) => matches!(
            p,
            P::LParen
                | P::LBracket
                | P::LBrace
                | P::Minus
                | P::MinusWrap
                | P::MinusSat
                | P::Bang
                | P::Tilde
                | P::Star
                | P::Amp
                | P::AndAnd
                | P::DotDot
                | P::DotDotEq
        ),
        Tok::Eof => false,
    }
}

/// A token that can start a type.
fn starts_type(t: &Tok) -> bool {
    match t {
        Tok::Ident(_) | Tok::Underscore => true,
        Tok::Kw(k) => matches!(
            k,
            Kw::SelfType | Kw::Void | Kw::Fn | Kw::Dyn | Kw::Needs | Kw::Mut
        ),
        Tok::P(p) => matches!(p, P::Amp | P::AndAnd | P::Star | P::LParen | P::LBracket),
        _ => false,
    }
}

fn is_short_closure(e: &Expr) -> bool {
    matches!(e.kind, ExprKind::Closure { braced: false, .. })
}

/// The rightmost operand of an expression, to find a path just before a `{` (2.1).
fn rightmost(e: &Expr) -> &Expr {
    match &e.kind {
        ExprKind::Binary(_, _, r) => rightmost(r),
        ExprKind::Unary(_, r) => rightmost(r),
        _ => e,
    }
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = if ca == *cb {
                prev
            } else {
                1 + prev.min(row[j]).min(row[j + 1])
            };
            prev = cur;
        }
    }
    row[b.len()]
}

impl<'a> Parser<'a> {
    fn new(toks: Vec<Token>, src: &'a str) -> Parser<'a> {
        Parser {
            toks,
            pos: 0,
            src,
            no_struct: false,
            in_guard: false,
        }
    }

    // ---- token helpers ----

    fn tok(&self) -> &Tok {
        &self.toks[self.pos].tok
    }

    fn token(&self) -> &Token {
        &self.toks[self.pos]
    }

    fn nth(&self, n: usize) -> &Tok {
        let i = (self.pos + n).min(self.toks.len() - 1);
        &self.toks[i].tok
    }

    fn nth_token(&self, n: usize) -> &Token {
        let i = (self.pos + n).min(self.toks.len() - 1);
        &self.toks[i]
    }

    fn span(&self) -> Span {
        self.toks[self.pos].span
    }

    fn prev_span(&self) -> Span {
        if self.pos == 0 {
            Span::default()
        } else {
            self.toks[self.pos - 1].span
        }
    }

    fn bump(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos + 1 < self.toks.len() {
            self.pos += 1;
        }
        t
    }

    fn at(&self, p: P) -> bool {
        self.tok().is(p)
    }

    fn at_kw(&self, k: Kw) -> bool {
        self.tok().is_kw(k)
    }

    fn eat(&mut self, p: P) -> bool {
        if self.at(p) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn eat_kw(&mut self, k: Kw) -> bool {
        if self.at_kw(k) {
            self.bump();
            true
        } else {
            false
        }
    }

    fn text(&self, s: Span) -> &'a str {
        &self.src[s.lo.min(self.src.len())..s.hi.min(self.src.len())]
    }

    fn found(&self) -> String {
        match self.tok() {
            Tok::Eof => "the end of the file".to_string(),
            t @ (Tok::Str(_) | Tok::RawStr(_) | Tok::Char(_) | Tok::FStr(_)) => t.to_string(),
            _ => format!("`{}`", self.text(self.span())),
        }
    }

    fn err_here(&self, msg: impl Into<String>) -> Diagnostic {
        Diagnostic::error(self.span(), msg)
    }

    fn expected(&self, what: &str) -> Diagnostic {
        self.err_here(format!("expected {what}, found {}", self.found()))
    }

    fn expect(&mut self, p: P) -> PResult<Span> {
        if self.at(p) {
            return Ok(self.bump().span);
        }
        if p == P::Colon && self.at(P::ColonColon) {
            return Err(self.err_here("found `::` where `:` was expected"));
        }
        Err(self.expected(&format!("`{}`", p.as_str())))
    }

    fn expect_kw(&mut self, k: Kw) -> PResult<Span> {
        if self.at_kw(k) {
            return Ok(self.bump().span);
        }
        Err(self.expected(&format!("`{}`", k.as_str())))
    }

    /// The `::` of `let x:: i32` (1.6): a `::` with a space after it, where `:` belongs.
    fn check_colon_colon(&self) -> PResult<()> {
        if self.at(P::ColonColon) && !self.nth_token(1).glued {
            return Err(self.err_here("found `::` where `:` was expected"));
        }
        Ok(())
    }

    /// Takes one `>`, splitting `>>`, `>=` and `>>=` (1.6).
    fn eat_gt(&mut self) -> bool {
        let rest = match self.tok() {
            Tok::P(P::Gt) => {
                self.bump();
                return true;
            }
            Tok::P(P::Shr) => P::Gt,
            Tok::P(P::Ge) => P::Eq,
            Tok::P(P::ShrEq) => P::Ge,
            _ => return false,
        };
        let t = self.toks[self.pos].clone();
        let first = Token {
            tok: Tok::P(P::Gt),
            span: Span::new(t.span.lo, t.span.lo + 1),
            ..t.clone()
        };
        let second = Token {
            tok: Tok::P(rest),
            span: Span::new(t.span.lo + 1, t.span.hi),
            glued: true,
            newline_before: false,
        };
        self.toks[self.pos] = first;
        self.toks.insert(self.pos + 1, second);
        self.bump();
        true
    }

    // ---- names ----

    fn reserved_error(&self, k: Kw, span: Span) -> Diagnostic {
        let w = k.as_str();
        if matches!(k, Kw::Async | Kw::Await | Kw::Yield) {
            Diagnostic::error(span, format!("`{w}` is reserved and has no meaning yet"))
                .with_help(format!("choose another name, such as `{w}_`"))
        } else {
            Diagnostic::error(
                span,
                format!("`{w}` is a reserved word and cannot be a name"),
            )
            .with_help(format!("choose another name, such as `{w}_`"))
        }
    }

    fn name(&mut self) -> PResult<Ident> {
        match self.tok().clone() {
            Tok::Ident(name) => {
                let span = self.bump().span;
                if name == "i128" || name == "u128" {
                    return Err(Diagnostic::error(
                        span,
                        format!("`{name}` is reserved and is not part of version 1"),
                    ));
                }
                Ok(Ident { name, span })
            }
            Tok::Kw(k) => Err(self.reserved_error(k, self.span())),
            _ => Err(self.expected("a name")),
        }
    }

    /// The name of a declaration, which may not be a built-in type (2.3).
    fn decl_name(&mut self) -> PResult<Ident> {
        let n = self.name()?;
        if BUILT_IN_TYPES.contains(&n.name.as_str()) {
            return Err(Diagnostic::error(
                n.span,
                format!("`{}` is a built-in type and cannot be declared", n.name),
            )
            .with_help("choose another name"));
        }
        Ok(n)
    }

    /// The bindings of a pattern may not be named like a built-in type (2.3).
    fn check_binding_names(&self, pat: &Pat) -> PResult<()> {
        match &pat.kind {
            PatKind::Name { name, .. } if BUILT_IN_TYPES.contains(&name.name.as_str()) => {
                Err(Diagnostic::error(
                    name.span,
                    format!("`{}` is a built-in type; choose another name", name.name),
                ))
            }
            PatKind::Tuple(ps) | PatKind::Or(ps) | PatKind::TupleStruct(_, ps) => {
                ps.iter().try_for_each(|p| self.check_binding_names(p))
            }
            PatKind::Paren(p) => self.check_binding_names(p),
            PatKind::Struct { fields, .. } => fields.iter().try_for_each(|f| match &f.pat {
                Some(p) => self.check_binding_names(p),
                None => Ok(()),
            }),
            _ => Ok(()),
        }
    }

    /// A field names the region of each reference and each region argument (6.7).
    fn check_field_type(&self, field: &Ident, owner: &str, ty: &Type) -> PResult<()> {
        match &ty.kind {
            TypeKind::Ref {
                region: None,
                ty: inner,
                ..
            } => {
                let inner = self.text(inner.span);
                Err(Diagnostic::error(
                    ty.span,
                    "a field that holds a reference must say how long the reference lives",
                )
                .with_help(format!(
                    "`{0}: String` if `{owner}` owns its text, `{0}: &static {inner}` if every value is a literal, or a declared region (level 2)",
                    field.name
                )))
            }
            TypeKind::Ref { ty: inner, .. }
            | TypeKind::RawPtr { ty: inner, .. }
            | TypeKind::Slice(inner) => self.check_field_type(field, owner, inner),
            TypeKind::Array { elem, .. } => self.check_field_type(field, owner, elem),
            TypeKind::Tuple(tys) => tys
                .iter()
                .try_for_each(|t| self.check_field_type(field, owner, t)),
            TypeKind::Path(path) => self.check_field_path(field, owner, path),
            TypeKind::Dyn { bounds, .. } => bounds
                .iter()
                .try_for_each(|b| self.check_field_bound(field, owner, b)),
            TypeKind::Infer => Err(Diagnostic::error(ty.span, "a field names its regions")
                .with_help("write the region by name")),
            // Inside a function type, an untagged `&` is quantified over all regions.
            TypeKind::Fn { .. } | TypeKind::Void | TypeKind::Opaque(_) => Ok(()),
        }
    }

    fn check_field_path(&self, field: &Ident, owner: &str, path: &Path) -> PResult<()> {
        for seg in &path.segments {
            for arg in seg.args.iter().flatten() {
                match arg {
                    GenericArg::Rest(span) => {
                        let fixed = format!("{}<r1>", seg.name.name);
                        return Err(Diagnostic::error(*span, "a field names its regions")
                            .with_help(format!("`{}: {fixed}`", field.name)));
                    }
                    GenericArg::Type(t) => self.check_field_type(field, owner, t)?,
                    GenericArg::Const(_) => {}
                }
            }
        }
        Ok(())
    }

    fn check_field_bound(&self, field: &Ident, owner: &str, b: &Bound) -> PResult<()> {
        match b {
            Bound::Trait { path, .. } => self.check_field_path(field, owner, path),
            Bound::Group { bounds, .. } => bounds
                .iter()
                .try_for_each(|b| self.check_field_bound(field, owner, b)),
        }
    }

    // ---- items ----

    fn items(&mut self, ctx: ItemCtx) -> PResult<Vec<Item>> {
        let mut items = Vec::new();
        loop {
            if matches!(self.tok(), Tok::Eof) {
                if ctx != ItemCtx::Module {
                    return Err(self.expected("`}`"));
                }
                break;
            }
            if ctx != ItemCtx::Module && self.at(P::RBrace) {
                break;
            }
            items.push(self.item(ctx)?);
        }
        Ok(items)
    }

    fn attribute(&mut self) -> PResult<Attribute> {
        let lo = self.span().lo;
        let unsafe_ = self.eat_kw(Kw::Unsafe);
        self.expect(P::At)?;
        if !self.token().glued {
            return Err(self.err_here("no space may stand between `@` and the attribute name"));
        }
        let first = match self.tok().clone() {
            Tok::Ident(n) => {
                self.bump();
                n
            }
            Tok::Kw(k) => {
                return Err(self.err_here(format!(
                    "`{}` is a reserved word, not an attribute name",
                    k.as_str()
                )));
            }
            _ => return Err(self.expected("an attribute name")),
        };
        let mut name = first.clone();
        let mut namespaced = false;
        if self.at(P::Dot) && self.token().glued {
            self.bump();
            let part = self.name()?;
            name = format!("{first}.{}", part.name);
            namespaced = true;
        }
        let name_span = Span::new(lo, self.prev_span().hi);
        let args = if self.at(P::LParen) && self.token().glued {
            self.bump();
            let mut args = Vec::new();
            while !self.at(P::RParen) {
                args.push(self.attr_arg()?);
                if !self.eat(P::Comma) {
                    break;
                }
            }
            self.expect(P::RParen)?;
            Some(args)
        } else {
            None
        };
        if !namespaced && !KNOWN_ATTRIBUTES.contains(&name.as_str()) {
            let mut d = Diagnostic::error(name_span, format!("unknown attribute `@{name}`"));
            if let Some(best) = KNOWN_ATTRIBUTES
                .iter()
                .map(|k| (levenshtein(&name, k), *k))
                .filter(|(d, _)| *d <= 2)
                .min()
            {
                d = d.with_help(format!("did you mean `@{}`?", best.1));
            }
            return Err(d);
        }
        if name == "layout" && args.as_ref().is_none_or(|a| a.is_empty()) {
            return Err(Diagnostic::error(name_span, "`@layout` needs a mode").with_help(
                "`@layout(c)`, `@layout(packed)` or `@layout(align = N)`, or `@layout(tag = T)` on a field-less enum",
            ));
        }
        Ok(Attribute {
            unsafe_,
            name,
            args,
            span: Span::new(lo, self.prev_span().hi),
        })
    }

    fn attr_arg(&mut self) -> PResult<AttrArg> {
        if let Tok::Ident(_) = self.tok() {
            if self.nth(1).is(P::Eq) {
                let n = self.name()?;
                self.bump();
                let v = self.attr_arg()?;
                return Ok(AttrArg::Named(n, Box::new(v)));
            }
            if self.nth(1).is(P::LParen) {
                let n = self.name()?;
                self.bump();
                let mut args = Vec::new();
                while !self.at(P::RParen) {
                    args.push(self.attr_arg()?);
                    if !self.eat(P::Comma) {
                        break;
                    }
                }
                self.expect(P::RParen)?;
                return Ok(AttrArg::Call(n, args));
            }
            return Ok(AttrArg::Path(self.expr_path()?));
        }
        match self.tok() {
            Tok::Int { .. }
            | Tok::Float { .. }
            | Tok::Str(_)
            | Tok::RawStr(_)
            | Tok::Char(_)
            | Tok::Kw(Kw::True)
            | Tok::Kw(Kw::False) => Ok(AttrArg::Lit(self.literal()?)),
            _ => Err(self.expected("an attribute argument")),
        }
    }

    fn attributes(&mut self) -> PResult<Vec<Attribute>> {
        let mut attrs = Vec::new();
        while self.at(P::At) || (self.at_kw(Kw::Unsafe) && self.nth(1).is(P::At)) {
            attrs.push(self.attribute()?);
        }
        Ok(attrs)
    }

    fn item(&mut self, ctx: ItemCtx) -> PResult<Item> {
        let lo = self.span().lo;
        let mut attrs = Vec::new();
        // The prefix: attributes, visibility, unsafe, extern, copy or move (2.5).
        let mut prefix: Vec<(u8, Span)> = Vec::new();
        let mut vis = Visibility::Package;
        let mut unsafe_ = false;
        let mut safe = false;
        let mut extern_abi = None;
        let mut movability = Movability::Inferred;
        loop {
            let (rank, span) = match self.tok() {
                Tok::P(P::At) => {
                    let a = self.attribute()?;
                    let s = a.span;
                    attrs.push(a);
                    (0, s)
                }
                Tok::Kw(Kw::Unsafe) if self.nth(1).is(P::At) => {
                    let a = self.attribute()?;
                    let s = a.span;
                    attrs.push(a);
                    (0, s)
                }
                Tok::Kw(Kw::Pub) | Tok::Kw(Kw::Priv) => {
                    vis = if self.at_kw(Kw::Pub) {
                        Visibility::Pub
                    } else {
                        Visibility::Priv
                    };
                    (1, self.bump().span)
                }
                Tok::Kw(Kw::Unsafe) if !self.nth(1).is(P::LBrace) => {
                    unsafe_ = true;
                    (2, self.bump().span)
                }
                Tok::Ident(s)
                    if s == "safe" && ctx == ItemCtx::Extern && self.nth(1).is_kw(Kw::Fn) =>
                {
                    safe = true;
                    (2, self.bump().span)
                }
                Tok::Kw(Kw::Extern)
                    if matches!(self.nth(1), Tok::Str(_)) && !self.nth(2).is(P::LBrace) =>
                {
                    let s = self.bump().span;
                    let Tok::Str(abi) = self.bump().tok else {
                        unreachable!()
                    };
                    extern_abi = Some(abi);
                    (3, s.to(self.prev_span()))
                }
                Tok::Kw(Kw::Copy) | Tok::Kw(Kw::Move)
                    if matches!(
                        self.nth(1),
                        Tok::Kw(Kw::Struct)
                            | Tok::Kw(Kw::Enum)
                            | Tok::Kw(Kw::Pub)
                            | Tok::Kw(Kw::Priv)
                            | Tok::P(P::At)
                            | Tok::Kw(Kw::Unsafe)
                    ) =>
                {
                    movability = if self.at_kw(Kw::Copy) {
                        Movability::Copy
                    } else {
                        Movability::Move
                    };
                    (4, self.bump().span)
                }
                _ => break,
            };
            prefix.push((rank, span));
        }
        // Check the order of the prefix.
        let mut max_seen: Option<(u8, Span)> = None;
        for &(rank, span) in &prefix {
            if let Some((m, mspan)) = max_seen
                && rank <= m
            {
                let mut sorted = prefix.clone();
                sorted.sort_by_key(|(r, _)| *r);
                let mut help: Vec<&str> = sorted.iter().map(|(_, s)| self.text(*s)).collect();
                help.push(self.text(self.span()));
                help.push(self.text(self.nth_token(1).span));
                let msg = if rank == 0 {
                    format!(
                        "attributes come before `{}`; {PREFIX_ORDER}",
                        self.text(mspan)
                    )
                } else {
                    format!(
                        "`{}` comes before `{}`; {PREFIX_ORDER}",
                        self.text(span),
                        self.text(mspan)
                    )
                };
                return Err(Diagnostic::error(span, msg).with_help(format!("`{}`", help.join(" "))));
            }
            if max_seen.is_none_or(|(m, _)| rank > m) {
                max_seen = Some((rank, span));
            }
        }

        let kind = match self.tok().clone() {
            Tok::Kw(Kw::Fn) => {
                let mut f = self.fn_decl()?;
                f.unsafe_ = unsafe_;
                f.safe = safe;
                f.extern_abi = extern_abi;
                ItemKind::Fn(f)
            }
            Tok::Kw(Kw::Struct) => ItemKind::Struct(self.struct_decl(movability)?),
            Tok::Kw(Kw::Enum) => {
                for a in &attrs {
                    if a.name == "layout" {
                        let is_tag = matches!(a.args.as_deref(), Some([AttrArg::Named(n, _)]) if n.name == "tag");
                        if !is_tag {
                            return Err(Diagnostic::error(
                                a.span,
                                format!("`{}` is not valid on an enum in version 1", self.text(a.span)),
                            )
                            .with_help("`@layout(tag = i32)`, or the integer type of the C header; C reads the value as that integer"));
                        }
                    }
                }
                ItemKind::Enum(self.enum_decl(movability)?)
            }
            Tok::Kw(Kw::Trait) => ItemKind::Trait(self.trait_decl()?),
            Tok::Kw(Kw::Impl) => ItemKind::Impl(self.impl_decl()?),
            Tok::Kw(Kw::Alias) => self.alias_decl()?,
            Tok::Kw(Kw::Const) => ItemKind::Const(self.const_decl()?),
            Tok::Kw(Kw::Static) => ItemKind::Static(self.static_decl()?),
            Tok::Kw(Kw::Use) => {
                if vis == Visibility::Priv {
                    return Err(Diagnostic::error(
                        prefix.last().map_or(self.span(), |p| p.1),
                        "`priv use` is not needed: an import with no mark is already private to its module",
                    ));
                }
                ItemKind::Use(self.use_decl()?)
            }
            Tok::Kw(Kw::Mod) => ItemKind::Mod(self.mod_decl()?),
            Tok::Kw(Kw::Derive) => ItemKind::Derive(self.derive_decl()?),
            Tok::Kw(Kw::Extern) if matches!(self.nth(1), Tok::Str(_)) => {
                self.bump();
                let Tok::Str(abi) = self.bump().tok else {
                    unreachable!()
                };
                self.expect(P::LBrace)?;
                let items = self.items(ItemCtx::Extern)?;
                self.expect(P::RBrace)?;
                ItemKind::Extern(ExternBlock { abi, items })
            }
            Tok::Ident(w) if matches!(w.as_str(), "import" | "module" | "using") => {
                let ofan = match w.as_str() {
                    "import" => "use",
                    "module" => "mod",
                    _ => "alias",
                };
                return Err(self
                    .err_here(format!("`{w}` where an item starts"))
                    .with_help(format!("use `{ofan}`")));
            }
            t if matches!(ctx, ItemCtx::Module | ItemCtx::Inline)
                && (t.is_kw(Kw::Let) || starts_expr(&t)) =>
            {
                return Err(self
                    .err_here("statements are not allowed at the top level of a file")
                    .with_help("write them inside `fn main`"));
            }
            _ => {
                let what = match ctx {
                    ItemCtx::Impl => "a function or a constant",
                    ItemCtx::Trait => "a function",
                    ItemCtx::Extern => "a function or a static",
                    ItemCtx::Module | ItemCtx::Inline => "an item",
                };
                return Err(self.expected(what));
            }
        };
        Ok(Item {
            attrs,
            vis,
            kind,
            span: Span::new(lo, self.prev_span().hi),
        })
    }

    fn generics_opt(&mut self) -> PResult<Vec<GenericEntry>> {
        if self.at(P::Lt) {
            self.generics()
        } else {
            Ok(Vec::new())
        }
    }

    fn generics(&mut self) -> PResult<Vec<GenericEntry>> {
        self.expect(P::Lt)?;
        let mut entries: Vec<GenericEntry> = Vec::new();
        loop {
            if self.eat_gt() {
                break;
            }
            let entry = if self.at(P::LParen) {
                self.bump();
                let mut names = Vec::new();
                loop {
                    names.push(self.name()?);
                    if !self.eat(P::Comma) || self.at(P::RParen) {
                        break;
                    }
                }
                self.expect(P::RParen)?;
                self.expect_kw(Kw::Needs)?;
                let bounds = self.bounds()?;
                GenericEntry::Group { names, bounds }
            } else if matches!(self.tok(), Tok::Ident(_))
                && (matches!(
                    self.nth(1),
                    Tok::P(P::Comma) | Tok::P(P::Eq) | Tok::Kw(Kw::Needs)
                ) || matches!(
                    self.nth(1),
                    Tok::P(P::Gt) | Tok::P(P::Shr) | Tok::P(P::Ge) | Tok::P(P::ShrEq)
                ))
            {
                let name = self.decl_name()?;
                let bounds = if self.eat_kw(Kw::Needs) {
                    self.bounds()?
                } else {
                    Vec::new()
                };
                let default = if self.eat(P::Eq) {
                    Some(self.ty()?)
                } else {
                    None
                };
                GenericEntry::Param {
                    name,
                    bounds,
                    default,
                }
            } else if matches!(self.tok(), Tok::Kw(k) if !matches!(k, Kw::SelfType | Kw::Fn | Kw::Dyn | Kw::Void))
            {
                let Tok::Kw(k) = self.tok().clone() else {
                    unreachable!()
                };
                return Err(self.reserved_error(k, self.span()));
            } else {
                let ty = self.ty()?;
                if let TypeKind::Ref { region: None, .. } = ty.kind {
                    return Err(Diagnostic::error(
                        ty.span,
                        "an untagged `&` in a requirement has no region to name",
                    )
                    .with_help(
                        "declare a region and tag the `&`: `<r1, C, &r1 C needs Iterable>`",
                    ));
                }
                if let TypeKind::Path(path) = &ty.kind
                    && path.segments.len() >= 2
                {
                    let first = &path.segments[0].name.name;
                    let declared = entries.iter().find_map(|e| match e {
                        GenericEntry::Param { name, bounds, .. } if &name.name == first => {
                            Some(bounds)
                        }
                        _ => None,
                    });
                    if let Some(owner_bounds) = declared {
                        if !self.at_kw(Kw::Needs) {
                            return Err(self.expected("`needs`"));
                        }
                        self.bump();
                        let start = self.span().lo;
                        self.bounds()?;
                        let req = self.text(Span::new(start, self.prev_span().hi));
                        let owner = match owner_bounds.first() {
                            Some(Bound::Trait { path, .. }) => self.text(path.span),
                            _ => "...",
                        };
                        let assoc = &path.segments[1].name.name;
                        return Err(Diagnostic::error(
                            ty.span,
                            format!(
                                "a requirement on `{}` is written in the bound of `{first}`",
                                self.text(ty.span)
                            ),
                        )
                        .with_help(format!(
                            "`<{first} needs {owner} with ({assoc} needs {req})>`"
                        )));
                    }
                }
                self.expect_kw(Kw::Needs)?;
                let bounds = self.bounds()?;
                GenericEntry::Requirement { ty, bounds }
            };
            entries.push(entry);
            if self.eat(P::Comma) {
                continue;
            }
            if self.eat_gt() {
                break;
            }
            return Err(self.expected("`,` or `>`"));
        }
        Ok(entries)
    }

    fn bounds(&mut self) -> PResult<Vec<Bound>> {
        let mut bounds = vec![self.bound()?];
        while self.eat(P::Plus) {
            bounds.push(self.bound()?);
        }
        Ok(bounds)
    }

    fn bound(&mut self) -> PResult<Bound> {
        if self.eat(P::LParen) {
            let bounds = self.bounds()?;
            self.expect(P::RParen)?;
            let bindings = self.bindings_opt()?;
            return Ok(Bound::Group { bounds, bindings });
        }
        let path = self.type_path(true)?;
        let bindings = self.bindings_opt()?;
        Ok(Bound::Trait { path, bindings })
    }

    fn bindings_opt(&mut self) -> PResult<Vec<Binding>> {
        if !self.eat_kw(Kw::With) {
            return Ok(Vec::new());
        }
        if self.eat(P::LParen) {
            let mut out = Vec::new();
            loop {
                out.push(self.binding()?);
                if !self.eat(P::Comma) || self.at(P::RParen) {
                    break;
                }
            }
            self.expect(P::RParen)?;
            return Ok(out);
        }
        let name = self.name()?;
        self.expect(P::Eq)?;
        Ok(vec![Binding::Eq(name, self.ty()?)])
    }

    fn binding(&mut self) -> PResult<Binding> {
        let name = self.name()?;
        if self.eat_kw(Kw::Needs) {
            return Ok(Binding::Needs(name, self.bounds()?));
        }
        self.expect(P::Eq)?;
        Ok(Binding::Eq(name, self.ty()?))
    }

    fn fn_decl(&mut self) -> PResult<FnDecl> {
        self.expect_kw(Kw::Fn)?;
        let name = self.decl_name()?;
        let generics = self.generics_opt()?;
        self.expect(P::LParen)?;
        let mut params = Vec::new();
        while !self.at(P::RParen) {
            self.attributes()?;
            params.push(self.param()?);
            if !self.eat(P::Comma) {
                break;
            }
        }
        self.expect(P::RParen)?;
        let ret = if self.eat(P::Arrow) {
            let ty = self.ty()?;
            if ty.kind == TypeKind::Void {
                return Err(Diagnostic::error(
                    ty.span,
                    "a function with no result leaves out `-> void`",
                ));
            }
            Some(ty)
        } else {
            None
        };
        if matches!(self.tok(), Tok::Ident(w) if w == "where") {
            return Err(self
                .err_here("Ofan writes requirements in the `<...>` list")
                .with_help("move each requirement into the `<...>` list, with `needs`"));
        }
        let body = if self.at(P::LBrace) {
            Some(self.block()?)
        } else if self.eat(P::Semi) {
            None
        } else {
            return Err(self.expected("`{` or `;` after the signature"));
        };
        Ok(FnDecl {
            unsafe_: false,
            safe: false,
            extern_abi: None,
            name,
            generics,
            params,
            ret,
            body,
        })
    }

    fn param(&mut self) -> PResult<Param> {
        let lo = self.span();
        if self.at(P::Amp)
            && (self.nth(1).is_kw(Kw::SelfValue)
                || (self.nth(1).is_kw(Kw::Mut) && self.nth(2).is_kw(Kw::SelfValue)))
        {
            let mutable = self.nth(1).is_kw(Kw::Mut);
            let (written, fix) = if mutable {
                ("&mut self", "mut self")
            } else {
                ("&self", "self")
            };
            return Err(Diagnostic::error(
                lo,
                format!("a receiver is written `{fix}`, not `{written}`"),
            )
            .with_help(format!("`{fix}`")));
        }
        if self.at_kw(Kw::SelfValue) {
            return Ok(Param::Receiver(Receiver::Inferred, self.bump().span));
        }
        if (self.at_kw(Kw::Mut) || self.at_kw(Kw::Move)) && self.nth(1).is_kw(Kw::SelfValue) {
            let r = if self.at_kw(Kw::Mut) {
                Receiver::Mut
            } else {
                Receiver::Move
            };
            self.bump();
            let s = self.bump().span;
            return Ok(Param::Receiver(r, lo.to(s)));
        }
        let pat = self.pattern_no_alt()?;
        self.check_binding_names(&pat)?;
        self.check_colon_colon()?;
        if self.eat(P::Colon) {
            let ty = self.ty()?;
            return Ok(Param::Typed { pat, ty });
        }
        if self.at(P::Comma) {
            return Err(Diagnostic::error(
                pat.span,
                "parameters are not grouped; each parameter writes its own type",
            ));
        }
        Err(Diagnostic::error(
            pat.span,
            format!("the parameter `{}` writes its type", self.text(pat.span)),
        ))
    }

    fn fields(&mut self, owner: &str, of_variant: bool) -> PResult<Vec<Field>> {
        self.expect(P::LBrace)?;
        let mut fields = Vec::new();
        while !self.at(P::RBrace) {
            let attrs = self.attributes()?;
            let vis = if self.eat_kw(Kw::Pub) {
                Visibility::Pub
            } else if self.eat_kw(Kw::Priv) {
                Visibility::Priv
            } else {
                Visibility::Package
            };
            let name = self.name()?;
            self.check_colon_colon()?;
            if self.at(P::Comma) {
                let msg = if of_variant {
                    "fields of a variant are not grouped; each field writes its own type"
                } else {
                    "fields are not grouped; each field writes its own type"
                };
                return Err(Diagnostic::error(name.span, msg));
            }
            self.expect(P::Colon)?;
            let ty = self.ty()?;
            self.check_field_type(&name, owner, &ty)?;
            fields.push(Field {
                attrs,
                vis,
                name,
                ty,
            });
            if !self.eat(P::Comma) {
                break;
            }
        }
        self.expect(P::RBrace)?;
        Ok(fields)
    }

    fn struct_decl(&mut self, movability: Movability) -> PResult<StructDecl> {
        self.expect_kw(Kw::Struct)?;
        let name = self.decl_name()?;
        let generics = self.generics_opt()?;
        if self.at(P::Semi) {
            return Err(self
                .err_here(format!(
                    "a struct without fields is written `struct {} {{}}`",
                    name.name
                ))
                .with_help(format!("`struct {} {{}}`", name.name)));
        }
        if self.at(P::LParen) {
            return Err(self
                .err_here("there are no tuple structs; a struct names its fields")
                .with_help(format!("`struct {} {{ value: T }}`", name.name)));
        }
        let fields = self.fields(&name.name, false)?;
        Ok(StructDecl {
            movability,
            name,
            generics,
            fields,
        })
    }

    fn enum_decl(&mut self, movability: Movability) -> PResult<EnumDecl> {
        self.expect_kw(Kw::Enum)?;
        let name = self.decl_name()?;
        let generics = self.generics_opt()?;
        self.expect(P::LBrace)?;
        let mut variants = Vec::new();
        while !self.at(P::RBrace) {
            let attrs = self.attributes()?;
            let vname = self.name()?;
            let data = if self.at(P::LParen) {
                self.bump();
                let mut tys = Vec::new();
                while !self.at(P::RParen) {
                    tys.push(self.ty()?);
                    if !self.eat(P::Comma) {
                        break;
                    }
                }
                self.expect(P::RParen)?;
                VariantData::Tuple(tys)
            } else if self.at(P::LBrace) {
                VariantData::Struct(self.fields(&name.name, true)?)
            } else if self.eat(P::Eq) {
                VariantData::Discriminant(self.expr_no_assign()?)
            } else {
                VariantData::Unit
            };
            variants.push(Variant {
                attrs,
                name: vname,
                data,
            });
            if !self.eat(P::Comma) {
                break;
            }
        }
        self.expect(P::RBrace)?;
        Ok(EnumDecl {
            movability,
            name,
            generics,
            variants,
        })
    }

    /// After a bound list where a `{` or `;` follows: a `,` between bounds (1.3).
    fn check_bound_comma(&self, bounds_lo: usize) -> PResult<()> {
        if self.at(P::Comma) {
            let mut rest_end = self.pos;
            while !matches!(
                self.toks[rest_end].tok,
                Tok::P(P::LBrace) | Tok::P(P::Semi) | Tok::Eof
            ) {
                rest_end += 1;
            }
            let all = self.text(Span::new(bounds_lo, self.toks[rest_end - 1].span.hi));
            return Err(self
                .err_here("a comma between bounds; bounds are combined with `+`")
                .with_help(format!("`{}`", all.replace(", ", " + ").replace(',', " +"))));
        }
        Ok(())
    }

    fn trait_decl(&mut self) -> PResult<TraitDecl> {
        self.expect_kw(Kw::Trait)?;
        let name = self.decl_name()?;
        let generics = self.generics_opt()?;
        let mut assoc = Vec::new();
        if self.eat_kw(Kw::With) {
            loop {
                if self.eat(P::LParen) {
                    let n = self.name()?;
                    self.expect_kw(Kw::Needs)?;
                    let bounds = self.bounds()?;
                    self.expect(P::RParen)?;
                    assoc.push(AssocType { name: n, bounds });
                } else {
                    let n = self.name()?;
                    assoc.push(AssocType {
                        name: n,
                        bounds: Vec::new(),
                    });
                }
                if !self.eat(P::Comma) {
                    break;
                }
            }
        }
        let supertraits = if self.eat_kw(Kw::Needs) {
            let lo = self.span().lo;
            let b = self.bounds()?;
            self.check_bound_comma(lo)?;
            b
        } else {
            Vec::new()
        };
        self.expect(P::LBrace)?;
        let items = self.items(ItemCtx::Trait)?;
        self.expect(P::RBrace)?;
        Ok(TraitDecl {
            name,
            generics,
            assoc,
            supertraits,
            items,
        })
    }

    fn impl_decl(&mut self) -> PResult<ImplDecl> {
        self.expect_kw(Kw::Impl)?;
        let generics = self.generics_opt()?;
        let first = self.ty()?;
        let (trait_, ty) = if self.eat_kw(Kw::On) {
            let TypeKind::Path(path) = first.kind else {
                return Err(Diagnostic::error(
                    first.span,
                    "expected a trait before `on`",
                ));
            };
            (Some(path), self.ty()?)
        } else {
            (None, first)
        };
        let mut assoc = Vec::new();
        if self.eat_kw(Kw::With) {
            loop {
                let n = self.name()?;
                self.expect(P::Eq)?;
                assoc.push((n, self.ty()?));
                if !self.eat(P::Comma) {
                    break;
                }
            }
        }
        self.expect(P::LBrace)?;
        let items = self.items(ItemCtx::Impl)?;
        self.expect(P::RBrace)?;
        Ok(ImplDecl {
            generics,
            trait_,
            ty,
            assoc,
            items,
        })
    }

    fn alias_decl(&mut self) -> PResult<ItemKind> {
        self.expect_kw(Kw::Alias)?;
        let name = self.decl_name()?;
        if self.eat_kw(Kw::Needs) {
            let lo = self.span().lo;
            let bounds = self.bounds()?;
            self.check_bound_comma(lo)?;
            self.expect(P::Semi)?;
            return Ok(ItemKind::BoundAlias(BoundAlias { name, bounds }));
        }
        let generics = self.generics_opt()?;
        self.expect(P::Eq)?;
        let ty = self.ty()?;
        self.expect_semi()?;
        Ok(ItemKind::TypeAlias(TypeAlias { name, generics, ty }))
    }

    fn const_decl(&mut self) -> PResult<ConstDecl> {
        self.expect_kw(Kw::Const)?;
        let name = if matches!(self.tok(), Tok::Underscore) {
            self.bump();
            None
        } else {
            Some(self.decl_name()?)
        };
        self.check_colon_colon()?;
        let ty = if self.eat(P::Colon) {
            Some(self.ty()?)
        } else {
            None
        };
        self.expect(P::Eq)?;
        let value = self.expr_no_assign()?;
        self.expect_semi()?;
        Ok(ConstDecl { name, ty, value })
    }

    fn static_decl(&mut self) -> PResult<StaticDecl> {
        self.expect_kw(Kw::Static)?;
        let mutable = self.eat_kw(Kw::Mut);
        let name = self.decl_name()?;
        self.check_colon_colon()?;
        self.expect(P::Colon)?;
        let ty = self.ty()?;
        let value = if self.eat(P::Eq) {
            Some(self.expr_no_assign()?)
        } else {
            None
        };
        self.expect_semi()?;
        Ok(StaticDecl {
            mutable,
            name,
            ty,
            value,
        })
    }

    fn use_decl(&mut self) -> PResult<UseDecl> {
        let use_span = self.expect_kw(Kw::Use)?;
        let lo = self.span().lo;
        let mut segments = vec![PathSegment {
            name: self.name()?,
            args: None,
        }];
        let tree = loop {
            if self.eat(P::ColonColon) {
                if self.at(P::Star) {
                    let prefix = self.text(Span::new(lo, self.prev_span().lo));
                    return Err(Diagnostic::error(
                        use_span.to(self.span()),
                        "`use` with `*` does not exist; name what you import",
                    )
                    .with_help(format!("`use {prefix}::(Name, other_name);`")));
                }
                if self.eat(P::LParen) {
                    let mut entries = Vec::new();
                    while !self.at(P::RParen) {
                        let n = self.name()?;
                        if self.at(P::ColonColon) {
                            return Err(self
                                .err_here("a `use` group cannot nest")
                                .with_help("write one `use` line for each group"));
                        }
                        let r = if self.eat_kw(Kw::As) {
                            Some(self.name()?)
                        } else {
                            None
                        };
                        entries.push((n, r));
                        if !self.eat(P::Comma) {
                            break;
                        }
                    }
                    self.expect(P::RParen)?;
                    let prefix = Path {
                        segments,
                        span: Span::new(lo, self.prev_span().hi),
                    };
                    break UseTree::Group { prefix, entries };
                }
                segments.push(PathSegment {
                    name: self.name()?,
                    args: None,
                });
                continue;
            }
            let path = Path {
                segments,
                span: Span::new(lo, self.prev_span().hi),
            };
            let rename = if self.eat_kw(Kw::As) {
                Some(self.name()?)
            } else {
                None
            };
            break UseTree::Single { path, rename };
        };
        self.expect_semi()?;
        Ok(UseDecl { tree })
    }

    fn mod_decl(&mut self) -> PResult<ModDecl> {
        self.expect_kw(Kw::Mod)?;
        let name = self.decl_name()?;
        if self.at(P::Semi) {
            return Err(self
                .err_here(format!(
                    "there is no `mod {};`: each file is a module",
                    name.name
                ))
                .with_help(format!("put the items in `{}.ofan`", name.name)));
        }
        self.expect(P::LBrace)?;
        let items = self.items(ItemCtx::Inline)?;
        self.expect(P::RBrace)?;
        Ok(ModDecl { name, items })
    }

    fn derive_decl(&mut self) -> PResult<DeriveDecl> {
        self.expect_kw(Kw::Derive)?;
        let mut traits = Vec::new();
        loop {
            traits.push(self.type_path(true)?);
            if !self.eat(P::Comma) {
                break;
            }
        }
        self.expect_kw(Kw::On)?;
        let ty = self.ty()?;
        self.expect_semi()?;
        Ok(DeriveDecl { traits, ty })
    }

    fn expect_semi(&mut self) -> PResult<()> {
        if self.eat(P::Semi) {
            return Ok(());
        }
        Err(Diagnostic::error(
            Span::new(self.prev_span().hi, self.prev_span().hi),
            "expected `;` after the statement",
        )
        .with_help("a statement ends with `;`; a newline does not end it"))
    }

    // ---- types ----

    /// A region tag after `&` or `dyn` (6.7): a name followed by a type.
    fn at_region(&self) -> bool {
        let is_name = matches!(
            self.tok(),
            Tok::Ident(_) | Tok::Kw(Kw::Static) | Tok::Kw(Kw::SelfValue)
        );
        is_name && starts_type(self.nth(1)) && !self.nth(1).is_kw(Kw::Needs)
    }

    fn region(&mut self) -> PResult<Ident> {
        let t = self.bump();
        let name = match t.tok {
            Tok::Ident(n) => n,
            Tok::Kw(k) => k.as_str().to_string(),
            _ => unreachable!(),
        };
        Ok(Ident { name, span: t.span })
    }

    fn ty(&mut self) -> PResult<Type> {
        let lo = self.span();
        let kind = match self.tok().clone() {
            Tok::P(P::Amp) | Tok::P(P::AndAnd) => {
                let double = self.at(P::AndAnd);
                self.bump();
                let region = if self.at_region() {
                    Some(self.region()?)
                } else {
                    None
                };
                let mutable = self.eat_kw(Kw::Mut);
                let inner = self.ty()?;
                let kind = TypeKind::Ref {
                    region,
                    mutable,
                    ty: Box::new(inner),
                };
                if double {
                    let inner = Type {
                        kind,
                        span: Span::new(lo.lo + 1, self.prev_span().hi),
                    };
                    TypeKind::Ref {
                        region: None,
                        mutable: false,
                        ty: Box::new(inner),
                    }
                } else {
                    kind
                }
            }
            Tok::P(P::Star) => {
                self.bump();
                let mutable = if self.eat_kw(Kw::Mut) {
                    true
                } else {
                    self.eat_kw(Kw::Const);
                    false
                };
                TypeKind::RawPtr {
                    mutable,
                    ty: Box::new(self.ty()?),
                }
            }
            Tok::P(P::LBracket) => {
                self.bump();
                let save = self.pos;
                let len = self.with_no_struct(false, |p| p.expr_no_assign());
                if let Ok(len) = len
                    && self.eat_kw(Kw::Of)
                {
                    let elem = self.ty()?;
                    self.expect(P::RBracket)?;
                    let kind = TypeKind::Array {
                        len: Box::new(len),
                        elem: Box::new(elem),
                    };
                    return Ok(Type {
                        kind,
                        span: lo.to(self.prev_span()),
                    });
                }
                self.pos = save;
                let elem = self.ty()?;
                if self.at(P::Semi) {
                    return Err(self
                        .err_here("an array type is written `[N of T]`")
                        .with_help("`[N of T]`"));
                }
                self.expect(P::RBracket)?;
                TypeKind::Slice(Box::new(elem))
            }
            Tok::P(P::LParen) => {
                self.bump();
                if self.at(P::RParen) {
                    return Err(Diagnostic::error(
                        lo.to(self.span()),
                        "write `void`; `()` is not a type or a value",
                    ));
                }
                let mut tys = Vec::new();
                let mut trailing = false;
                while !self.at(P::RParen) {
                    tys.push(self.ty()?);
                    trailing = self.eat(P::Comma);
                    if !trailing {
                        break;
                    }
                }
                self.expect(P::RParen)?;
                if tys.len() == 1 {
                    if trailing {
                        return Err(Diagnostic::error(
                            lo.to(self.prev_span()),
                            "there are no one-element tuples",
                        )
                        .with_help("use the plain value, or a struct"));
                    }
                    return Ok(tys.pop().unwrap());
                }
                TypeKind::Tuple(tys)
            }
            Tok::Kw(Kw::Fn) => {
                self.bump();
                self.expect(P::LParen)?;
                let mut params = Vec::new();
                while !self.at(P::RParen) {
                    params.push(self.ty()?);
                    if !self.eat(P::Comma) {
                        break;
                    }
                }
                self.expect(P::RParen)?;
                let ret = if self.eat(P::Arrow) {
                    Some(Box::new(self.ty()?))
                } else {
                    None
                };
                TypeKind::Fn { params, ret }
            }
            Tok::Kw(Kw::Dyn) => {
                self.bump();
                let region = if self.at_region()
                    && !matches!(self.nth(1), Tok::P(P::Lt) | Tok::P(P::ColonColon))
                {
                    Some(self.region()?)
                } else {
                    None
                };
                TypeKind::Dyn {
                    region,
                    bounds: self.bounds()?,
                }
            }
            Tok::Kw(Kw::Needs) => {
                self.bump();
                TypeKind::Opaque(self.bounds()?)
            }
            Tok::Kw(Kw::Void) => {
                self.bump();
                TypeKind::Void
            }
            Tok::Underscore => {
                self.bump();
                TypeKind::Infer
            }
            Tok::Kw(Kw::SelfValue) => {
                return Err(self
                    .err_here("`self` where a type is expected")
                    .with_help("write `Self`"));
            }
            Tok::Ident(_) | Tok::Kw(Kw::SelfType) => TypeKind::Path(self.type_path(true)?),
            Tok::Kw(k) => return Err(self.reserved_error(k, self.span())),
            _ => return Err(self.expected("a type")),
        };
        Ok(Type {
            kind,
            span: lo.to(self.prev_span()),
        })
    }

    /// A path in a type: `Vec<u8>`, `I::Item`, `Self::Item::Output`.
    fn type_path(&mut self, allow_args: bool) -> PResult<Path> {
        let lo = self.span();
        let mut segments = Vec::new();
        loop {
            let name = match self.tok().clone() {
                Tok::Kw(Kw::SelfType) => Ident {
                    name: "Self".into(),
                    span: self.bump().span,
                },
                Tok::Kw(Kw::SelfValue) => {
                    return Err(self
                        .err_here("`self` where a type is expected")
                        .with_help("write `Self`"));
                }
                _ => self.name()?,
            };
            let mut args = None;
            if allow_args && self.at(P::Lt) {
                args = Some(self.generic_args()?);
            } else if self.at(P::ColonColon) && self.nth(1).is(P::Lt) {
                self.bump();
                args = Some(self.generic_args()?);
            }
            segments.push(PathSegment { name, args });
            if self.at(P::ColonColon) && !self.nth(1).is(P::Lt) && self.nth_token(1).glued {
                self.bump();
                continue;
            }
            break;
        }
        Ok(Path {
            segments,
            span: lo.to(self.prev_span()),
        })
    }

    fn generic_args(&mut self) -> PResult<Vec<GenericArg>> {
        self.expect(P::Lt)?;
        let mut args = Vec::new();
        loop {
            if self.eat_gt() {
                break;
            }
            let arg = match self.tok() {
                Tok::P(P::DotDot) => GenericArg::Rest(self.bump().span),
                Tok::Int { .. }
                | Tok::P(P::Minus)
                | Tok::P(P::LBrace)
                | Tok::Char(_)
                | Tok::Kw(Kw::True)
                | Tok::Kw(Kw::False) => GenericArg::Const(self.prefix()?),
                _ => GenericArg::Type(self.ty()?),
            };
            args.push(arg);
            if self.eat(P::Comma) {
                continue;
            }
            if self.eat_gt() {
                break;
            }
            return Err(self.expected("`,` or `>`"));
        }
        Ok(args)
    }

    // ---- patterns ----

    fn pattern(&mut self) -> PResult<Pat> {
        let first = self.pattern_no_alt()?;
        if !self.at(P::Pipe) {
            return Ok(first);
        }
        let lo = first.span;
        let mut alts = vec![first];
        while self.eat(P::Pipe) {
            alts.push(self.pattern_no_alt()?);
        }
        Ok(Pat {
            kind: PatKind::Or(alts),
            span: lo.to(self.prev_span()),
        })
    }

    fn pat_literal(&mut self) -> PResult<Option<Expr>> {
        let lo = self.span();
        match self.tok() {
            Tok::P(P::Minus) if matches!(self.nth(1), Tok::Int { .. } | Tok::Float { .. }) => {
                self.bump();
                let lit = self.literal()?;
                Ok(Some(Expr {
                    kind: ExprKind::Unary(UnOp::Neg, Box::new(lit)),
                    span: lo.to(self.prev_span()),
                }))
            }
            Tok::Int { .. }
            | Tok::Float { .. }
            | Tok::Str(_)
            | Tok::RawStr(_)
            | Tok::Char(_)
            | Tok::Kw(Kw::True)
            | Tok::Kw(Kw::False)
            | Tok::Kw(Kw::Void) => Ok(Some(self.literal()?)),
            _ => Ok(None),
        }
    }

    /// The end of a range pattern: a literal, a path or an expression in parentheses.
    fn range_end(&mut self) -> PResult<Option<Expr>> {
        if let Some(l) = self.pat_literal()? {
            return Ok(Some(l));
        }
        match self.tok() {
            Tok::Ident(_) | Tok::Kw(Kw::SelfType) => {
                let path = self.expr_path()?;
                let span = path.span;
                Ok(Some(Expr {
                    kind: ExprKind::Path(path),
                    span,
                }))
            }
            Tok::P(P::LParen) => {
                let lo = self.bump().span;
                let e = self.expr_no_assign()?;
                self.expect(P::RParen)?;
                Ok(Some(Expr {
                    kind: ExprKind::Paren(Box::new(e)),
                    span: lo.to(self.prev_span()),
                }))
            }
            _ => Ok(None),
        }
    }

    fn maybe_range_pat(&mut self, lo: Span, start: Expr) -> PResult<Pat> {
        if self.at(P::DotDot) || self.at(P::DotDotEq) {
            let inclusive = self.at(P::DotDotEq);
            self.bump();
            let hi = self.range_end()?;
            if inclusive && hi.is_none() {
                return Err(self.expected("the end of the range"));
            }
            return Ok(Pat {
                kind: PatKind::Range {
                    lo: Some(Box::new(start)),
                    hi: hi.map(Box::new),
                    inclusive,
                },
                span: lo.to(self.prev_span()),
            });
        }
        let span = start.span;
        match start.kind {
            ExprKind::Path(p) => Ok(Pat {
                kind: PatKind::Path(p),
                span,
            }),
            _ => Ok(Pat {
                kind: PatKind::Lit(Box::new(start)),
                span,
            }),
        }
    }

    fn pattern_no_alt(&mut self) -> PResult<Pat> {
        let lo = self.span();
        if let Some(lit) = self.pat_literal()? {
            return self.maybe_range_pat(lo, lit);
        }
        let kind = match self.tok().clone() {
            Tok::Underscore => {
                self.bump();
                PatKind::Wild
            }
            Tok::Kw(Kw::Mut) => {
                self.bump();
                PatKind::Name {
                    mutable: true,
                    name: self.name()?,
                }
            }
            Tok::P(P::DotDotEq) => {
                self.bump();
                let hi = self
                    .range_end()?
                    .ok_or_else(|| self.expected("the end of the range"))?;
                PatKind::Range {
                    lo: None,
                    hi: Some(Box::new(hi)),
                    inclusive: true,
                }
            }
            Tok::P(P::LParen) => {
                self.bump();
                if self.at(P::RParen) {
                    return Err(Diagnostic::error(
                        lo.to(self.span()),
                        "write `void`; `()` is not a type or a value",
                    ));
                }
                let mut pats = Vec::new();
                let mut trailing = false;
                while !self.at(P::RParen) {
                    pats.push(self.pattern()?);
                    trailing = self.eat(P::Comma);
                    if !trailing {
                        break;
                    }
                }
                self.expect(P::RParen)?;
                if pats.len() == 1 && !trailing {
                    PatKind::Paren(Box::new(pats.pop().unwrap()))
                } else if pats.len() == 1 {
                    return Err(Diagnostic::error(
                        lo.to(self.prev_span()),
                        "there are no one-element tuples",
                    )
                    .with_help("use the plain value, or a struct"));
                } else {
                    PatKind::Tuple(pats)
                }
            }
            Tok::P(P::Amp) | Tok::P(P::AndAnd) => {
                return Err(self
                    .err_here("reference patterns are not in version 1")
                    .with_help("bind the reference, and write `*x` where the value is used"));
            }
            Tok::Ident(_) | Tok::Kw(Kw::SelfType) => {
                let path = self.expr_path()?;
                if self.at(P::LParen) {
                    self.bump();
                    let mut pats = Vec::new();
                    while !self.at(P::RParen) {
                        pats.push(self.pattern()?);
                        if !self.eat(P::Comma) {
                            break;
                        }
                    }
                    self.expect(P::RParen)?;
                    PatKind::TupleStruct(path, pats)
                } else if self.at(P::LBrace) && !self.no_struct {
                    self.struct_pat(path)?
                } else if path.segments.len() == 1
                    && path.segments[0].args.is_none()
                    && !self.at(P::DotDot)
                    && !self.at(P::DotDotEq)
                {
                    PatKind::Name {
                        mutable: false,
                        name: path.segments[0].name.clone(),
                    }
                } else {
                    let span = path.span;
                    let e = Expr {
                        kind: ExprKind::Path(path),
                        span,
                    };
                    return self.maybe_range_pat(lo, e);
                }
            }
            Tok::Kw(k) => return Err(self.reserved_error(k, self.span())),
            Tok::P(P::Pipe) | Tok::P(P::OrOr) => {
                return Err(self.expected("a pattern"));
            }
            _ => return Err(self.expected("a pattern")),
        };
        Ok(Pat {
            kind,
            span: lo.to(self.prev_span()),
        })
    }

    fn struct_pat(&mut self, path: Path) -> PResult<PatKind> {
        self.expect(P::LBrace)?;
        let mut fields = Vec::new();
        let mut rest = false;
        while !self.at(P::RBrace) {
            if self.eat(P::DotDot) {
                rest = true;
                self.eat(P::Comma);
                break;
            }
            let name = self.name()?;
            let pat = if self.eat(P::Eq) {
                Some(self.pattern()?)
            } else {
                if self.at(P::Colon) {
                    return Err(self
                        .err_here("a field pattern is written `field = pattern`")
                        .with_help(format!("`{} = ...`", name.name)));
                }
                None
            };
            fields.push(FieldPat { name, pat });
            if !self.eat(P::Comma) {
                break;
            }
        }
        self.expect(P::RBrace)?;
        Ok(PatKind::Struct { path, fields, rest })
    }

    // ---- statements and blocks ----

    fn with_no_struct<T>(&mut self, no_struct: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let saved = self.no_struct;
        self.no_struct = no_struct;
        let r = f(self);
        self.no_struct = saved;
        r
    }

    fn block(&mut self) -> PResult<Block> {
        let lo = self.expect(P::LBrace)?;
        self.with_no_struct(false, |p| p.block_body(lo))
    }

    fn at_item_in_block(&self) -> Option<&'static str> {
        match self.tok() {
            Tok::Kw(Kw::Fn) if matches!(self.nth(1), Tok::Ident(_)) => {
                Some("a function is declared")
            }
            Tok::Kw(Kw::Struct) => Some("a `struct` is declared"),
            Tok::Kw(Kw::Enum) => Some("an `enum` is declared"),
            Tok::Kw(Kw::Trait) => Some("a `trait` is declared"),
            Tok::Kw(Kw::Impl) => Some("an `impl` is written"),
            Tok::Kw(Kw::Mod) => Some("a `mod` is declared"),
            Tok::Kw(Kw::Use) => Some("a `use` is written"),
            Tok::Kw(Kw::Alias) => Some("an `alias` is declared"),
            Tok::Kw(Kw::Static) => Some("a `static` is declared"),
            Tok::Kw(Kw::Derive) => Some("a `derive` is written"),
            Tok::Kw(Kw::Pub) | Tok::Kw(Kw::Priv) => Some("an item is declared"),
            Tok::Kw(Kw::Extern) => Some("an `extern` item is declared"),
            Tok::Kw(Kw::Copy) | Tok::Kw(Kw::Move)
                if matches!(self.nth(1), Tok::Kw(Kw::Struct) | Tok::Kw(Kw::Enum)) =>
            {
                Some("a type is declared")
            }
            _ => None,
        }
    }

    fn at_block_like(&self) -> bool {
        match self.tok() {
            Tok::P(P::LBrace) => true,
            Tok::Kw(Kw::If)
            | Tok::Kw(Kw::Match)
            | Tok::Kw(Kw::Loop)
            | Tok::Kw(Kw::While)
            | Tok::Kw(Kw::For) => true,
            Tok::Kw(Kw::Unsafe) => self.nth(1).is(P::LBrace),
            Tok::Ident(_) => {
                self.nth(1).is(P::Colon)
                    && matches!(
                        self.nth(2),
                        Tok::Kw(Kw::Loop) | Tok::Kw(Kw::While) | Tok::Kw(Kw::For)
                    )
            }
            _ => false,
        }
    }

    fn block_body(&mut self, lo: Span) -> PResult<Block> {
        let mut stmts = Vec::new();
        let mut tail = None;
        loop {
            if self.at(P::RBrace) {
                break;
            }
            if matches!(self.tok(), Tok::Eof) {
                return Err(self.expected("`}`"));
            }
            if self.eat(P::Semi) {
                continue;
            }
            let slo = self.span();
            let attrs = self.attributes()?;
            if let Some(what) = self.at_item_in_block() {
                return Err(self
                    .err_here(format!("{what} at module level, not inside a block"))
                    .with_help("move it out of the function"));
            }
            if self.at_kw(Kw::Let) {
                let kind = self.let_stmt()?;
                stmts.push(Stmt {
                    attrs,
                    kind,
                    span: slo.to(self.prev_span()),
                });
                continue;
            }
            if self.at_kw(Kw::Const) && matches!(self.nth(1), Tok::Ident(_) | Tok::Underscore) {
                let c = self.const_decl()?;
                stmts.push(Stmt {
                    attrs,
                    kind: StmtKind::Const(c),
                    span: slo.to(self.prev_span()),
                });
                continue;
            }
            if self.at_block_like() {
                let e = self.primary()?;
                if self.at(P::RBrace) {
                    tail = Some(Box::new(e));
                    break;
                }
                if self.eat(P::Semi) {
                    stmts.push(Stmt {
                        attrs,
                        kind: StmtKind::Expr {
                            expr: e,
                            semi: true,
                        },
                        span: slo.to(self.prev_span()),
                    });
                    continue;
                }
                let continues = matches!(
                    self.tok(),
                    Tok::P(P::Dot) | Tok::P(P::Question) | Tok::Kw(Kw::As)
                ) || ((binop_of(self.tok()).is_some()
                    || assign_op_of(self.tok()).is_some())
                    && !starts_expr(self.tok()));
                if continues {
                    let kw = match &e.kind {
                        ExprKind::If { .. } => "if",
                        ExprKind::Match(..) => "match",
                        ExprKind::Loop(..) => "loop",
                        ExprKind::While(..) => "while",
                        ExprKind::For { .. } => "for",
                        _ => "block",
                    };
                    let op = self.text(self.span());
                    let et = self.text(e.span);
                    return Err(self
                        .err_here(format!(
                            "`{op}` cannot continue a statement that ended at `}}`"
                        ))
                        .with_help(format!(
                            "write `({et}) {op} ...`, or bind the `{kw}` with `let`"
                        )));
                }
                stmts.push(Stmt {
                    attrs,
                    kind: StmtKind::Expr {
                        expr: e,
                        semi: false,
                    },
                    span: slo.to(self.prev_span()),
                });
                continue;
            }
            let e = self.expr(AssignCtx::Allowed)?;
            if self.at(P::RBrace) {
                tail = Some(Box::new(e));
                break;
            }
            self.expect_semi()?;
            stmts.push(Stmt {
                attrs,
                kind: StmtKind::Expr {
                    expr: e,
                    semi: true,
                },
                span: slo.to(self.prev_span()),
            });
        }
        let hi = self.expect(P::RBrace)?;
        Ok(Block {
            stmts,
            tail,
            span: lo.to(hi),
        })
    }

    fn let_stmt(&mut self) -> PResult<StmtKind> {
        self.expect_kw(Kw::Let)?;
        if matches!(self.tok(), Tok::Ident(_)) {
            self.bump();
            let colons = self.check_colon_colon();
            self.pos -= 1;
            colons?;
        }
        let pat = self.pattern()?;
        self.check_binding_names(&pat)?;
        self.check_colon_colon()?;
        let ty = if self.eat(P::Colon) {
            Some(self.ty()?)
        } else {
            None
        };
        let init = if self.eat(P::Eq) {
            Some(self.expr(AssignCtx::Other)?)
        } else {
            None
        };
        if init.is_none() && !matches!(pat.kind, PatKind::Name { .. }) {
            let names = self.text(pat.span);
            let fix = names
                .trim_matches(['(', ')'])
                .split(',')
                .map(|n| format!("let {};", n.trim()))
                .collect::<Vec<_>>()
                .join(" ");
            return Err(
                Diagnostic::error(pat.span, "a `let` without a value binds one name")
                    .with_help(format!("`{fix}`")),
            );
        }
        self.expect_semi()?;
        Ok(StmtKind::Let { pat, ty, init })
    }

    // ---- expressions ----

    /// A whole expression where no assignment may stand.
    fn expr_no_assign(&mut self) -> PResult<Expr> {
        self.expr(AssignCtx::Other)
    }

    fn expr(&mut self, ctx: AssignCtx) -> PResult<Expr> {
        let lhs = self.range()?;
        let Some(op) = assign_op_of(self.tok()) else {
            return Ok(lhs);
        };
        let op_span = self.bump().span;
        let rhs = self.range()?;
        let span = lhs.span.to(rhs.span);
        if assign_op_of(self.tok()).is_some() {
            return Err(self
                .err_here("an assignment has type `void` and does not chain")
                .with_help("write each assignment as its own statement"));
        }
        match ctx {
            AssignCtx::Allowed => {}
            AssignCtx::Condition => {
                let whole = self.text(span);
                let mut d = Diagnostic::error(
                    span,
                    format!(
                        "`{whole}` assigns and has type `void`, and a condition needs a `bool`"
                    ),
                );
                if op.is_none() {
                    d = d.with_help(format!(
                        "`{} == {}` compares",
                        self.text(lhs.span),
                        self.text(rhs.span)
                    ));
                }
                return Err(d);
            }
            AssignCtx::Other => {
                return Err(Diagnostic::error(
                    op_span,
                    format!(
                        "`{}` assigns and has type `void`; it is not a value",
                        self.text(span)
                    ),
                )
                .with_help("write the assignment as its own statement"));
            }
        }
        Ok(Expr {
            kind: ExprKind::Assign(op, Box::new(lhs), Box::new(rhs)),
            span,
        })
    }

    fn operand_closure_error(&self, e: &Expr) -> Diagnostic {
        Diagnostic::error(e.span, "a closure without braces cannot be an operand").with_help(
            format!(
                "write it in parentheses, `({})`, or give it a block body",
                self.text(e.span)
            ),
        )
    }

    /// Level 14: ranges.
    fn range(&mut self) -> PResult<Expr> {
        let lo = self.span();
        if self.at(P::DotDot) || self.at(P::DotDotEq) {
            self.bump();
            if starts_expr(self.tok()) && !(self.no_struct && self.at(P::LBrace)) {
                self.binary(13)?;
            }
            let text = self.text(lo.to(self.prev_span()));
            return Err(Diagnostic::error(
                lo.to(self.prev_span()),
                format!("`{text}` is not a value; a range with a missing bound is valid only as an index or a pattern"),
            )
            .with_help(format!("write the index form, `v[{text}]`")));
        }
        let start = self.binary(13)?;
        if !(self.at(P::DotDot) || self.at(P::DotDotEq)) {
            return Ok(start);
        }
        let inclusive = self.at(P::DotDotEq);
        self.bump();
        let end = if starts_expr(self.tok()) && !(self.no_struct && self.at(P::LBrace)) {
            Some(self.binary(13)?)
        } else {
            None
        };
        let span = lo.to(self.prev_span());
        let Some(end) = end else {
            let text = self.text(span);
            return Err(Diagnostic::error(
                span,
                format!("`{text}` is not a value; a range with a missing bound is valid only as an index or a pattern"),
            )
            .with_help(format!("write the index form, `v[{text}]`")));
        };
        for side in [&start, &end] {
            if let ExprKind::Binary(op, ..) = side.kind
                && op.level() >= 11
            {
                return Err(Diagnostic::error(
                    side.span,
                    format!("`{}` and `..` together need parentheses", op.as_str()),
                )
                .with_help(format!("`({})`", self.text(side.span))));
            }
            if is_short_closure(side) {
                return Err(self.operand_closure_error(side));
            }
        }
        if self.at(P::DotDot) || self.at(P::DotDotEq) {
            return Err(self.err_here("a range takes two bounds"));
        }
        Ok(Expr {
            kind: ExprKind::Range {
                lo: Some(Box::new(start)),
                hi: Some(Box::new(end)),
                inclusive,
            },
            span,
        })
    }

    /// An index: an expression, or a range with either bound left out (5.7).
    fn index_expr(&mut self) -> PResult<Expr> {
        let lo = self.span();
        let start = if self.at(P::DotDot) || self.at(P::DotDotEq) {
            None
        } else {
            Some(self.binary(13)?)
        };
        if !(self.at(P::DotDot) || self.at(P::DotDotEq)) {
            return Ok(start.expect("an index expression"));
        }
        let inclusive = self.at(P::DotDotEq);
        self.bump();
        let end = if !self.at(P::RBracket) {
            Some(self.binary(13)?)
        } else {
            None
        };
        if inclusive && end.is_none() {
            return Err(self.expected("the end of the range"));
        }
        if self.at(P::DotDot) || self.at(P::DotDotEq) {
            return Err(self.err_here("a range takes two bounds"));
        }
        Ok(Expr {
            kind: ExprKind::Range {
                lo: start.map(Box::new),
                hi: end.map(Box::new),
                inclusive,
            },
            span: lo.to(self.prev_span()),
        })
    }

    /// The mixes of 5.2 that need parentheses.
    fn check_mix(&self, op: BinOp, lhs: &Expr, rhs: &Expr) -> PResult<()> {
        for (child, left) in [(lhs, true), (rhs, false)] {
            match &child.kind {
                ExprKind::Binary(cop, ..) => {
                    let cop = *cop;
                    if cop.level() == op.level() {
                        continue;
                    }
                    let bitwise_mix = (op.is_bitwise() || cop.is_bitwise())
                        && (op.is_arithmetic()
                            || cop.is_arithmetic()
                            || op.is_comparison()
                            || cop.is_comparison());
                    let two_bitwise = op.is_bitwise()
                        && cop.is_bitwise()
                        && !(op == BinOp::BitOr
                            && matches!(cop, BinOp::Shl | BinOp::Shr | BinOp::BitAnd));
                    let logic =
                        matches!((op, cop), (BinOp::And, BinOp::Or) | (BinOp::Or, BinOp::And));
                    if bitwise_mix || two_bitwise || logic {
                        let (a, b) = if left { (cop, op) } else { (op, cop) };
                        let inner = self.text(child.span);
                        let alt = if left {
                            let rest = &self.src[child.span.hi..rhs.span.hi];
                            format!("`({inner}){rest}`")
                        } else {
                            let head = &self.src[lhs.span.lo..child.span.lo];
                            format!("`{head}({inner})`")
                        };
                        return Err(Diagnostic::error(
                            lhs.span.to(rhs.span),
                            format!(
                                "`{}` and `{}` together need parentheses",
                                a.as_str(),
                                b.as_str()
                            ),
                        )
                        .with_help(alt));
                    }
                }
                ExprKind::Cast(..) if (5..=11).contains(&op.level()) => {
                    return Err(Diagnostic::error(
                        child.span,
                        format!("a cast next to `{}` needs parentheses", op.as_str()),
                    )
                    .with_help(format!("`({})`", self.text(child.span))));
                }
                ExprKind::Unary(UnOp::Not, _) if left && op.is_comparison() => {
                    return Err(Diagnostic::error(
                        lhs.span.to(rhs.span),
                        format!("`!` and `{}` together need parentheses", op.as_str()),
                    )
                    .with_help(format!(
                        "`({})`, or `!({})`",
                        self.text(lhs.span),
                        self.text(lhs.span.to(rhs.span)).trim_start_matches('!')
                    )));
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// `zeros<16>()`: a path followed by what looks like generic arguments and a call (5.3).
    fn looks_like_generic_call(&self) -> Option<usize> {
        let mut depth = 0i32;
        let mut i = self.pos;
        loop {
            match &self.toks[i].tok {
                Tok::P(P::Lt) => depth += 1,
                Tok::P(P::Gt) => depth -= 1,
                Tok::P(P::Shr) => depth -= 2,
                Tok::P(P::Semi)
                | Tok::P(P::LBrace)
                | Tok::P(P::RBrace)
                | Tok::P(P::AndAnd)
                | Tok::P(P::OrOr)
                | Tok::P(P::Eq)
                | Tok::Eof => {
                    return None;
                }
                _ => {}
            }
            if depth <= 0 {
                let next = &self.toks.get(i + 1)?.tok;
                return (depth == 0 && (next.is(P::LParen) || next.is(P::ColonColon))).then_some(i);
            }
            i += 1;
        }
    }

    /// Levels 5 to 13: binary operators.
    fn binary(&mut self, level: u8) -> PResult<Expr> {
        if level == 4 {
            return self.cast();
        }
        let mut lhs = self.binary(level - 1)?;
        while let Some(op) = binop_of(self.tok()) {
            if op.level() != level {
                break;
            }
            // Forms from other languages (5.2).
            if op == BinOp::Shr && self.nth(1).is(P::Gt) && self.nth_token(1).glued {
                return Err(self
                    .err_here("Ofan has no `>>>` operator")
                    .with_help("`(x as u32) >> n`, or `x.shr_logical(n)` in generic code"));
            }
            if op == BinOp::BitAnd && self.nth(1).is(P::Caret) && self.nth_token(1).glued {
                return Err(self
                    .err_here("Ofan has no `&^` operator")
                    .with_help("`a & ~b`"));
            }
            if (op == BinOp::Add && self.nth(1).is(P::Plus)
                || op == BinOp::Sub && self.nth(1).is(P::Minus))
                && self.nth_token(1).glued
                && !starts_expr(self.nth(2))
            {
                let o = if op == BinOp::Add { "++" } else { "--" };
                let fix = if op == BinOp::Add { "+= 1" } else { "-= 1" };
                return Err(self
                    .err_here(format!("Ofan has no `{o}` operator"))
                    .with_help(format!("`{} {fix}`", self.text(lhs.span))));
            }
            if op == BinOp::Lt
                && matches!(lhs.kind, ExprKind::Path(_))
                && let Some(gt) = self.looks_like_generic_call()
            {
                let path = self.text(lhs.span);
                let args = self.text(Span::new(self.span().lo + 1, self.toks[gt].span.lo));
                let call = if self.toks[gt + 2].tok.is(P::RParen) {
                    "()"
                } else {
                    "(...)"
                };
                return Err(Diagnostic::error(
                        lhs.span.to(self.toks[gt].span),
                        format!("`{path}<{args}>{call}` is not valid: generic arguments in an expression are written `::<...>`, because `<` is also the comparison"),
                    )
                    .with_help(format!("`{path}::<{args}>{call}`")));
            }
            self.bump();
            let rhs = self.binary(level - 1)?;
            if is_short_closure(&rhs) {
                return Err(self.operand_closure_error(&rhs));
            }
            if is_short_closure(&lhs) {
                return Err(self.operand_closure_error(&lhs));
            }
            self.check_mix(op, &lhs, &rhs)?;
            let span = lhs.span.to(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)),
                span,
            };
            if level == 11 && binop_of(self.tok()).is_some_and(|o| o.level() == 11) {
                let ExprKind::Binary(_, _, b) = &lhs.kind else {
                    unreachable!()
                };
                let next_op = self.text(self.span());
                let save = self.pos;
                self.bump();
                let c = self.binary(10);
                self.pos = save;
                let help = match c {
                    Ok(c) => format!(
                        "`{} && {} {next_op} {}`",
                        self.text(lhs.span),
                        self.text(b.span),
                        self.text(c.span)
                    ),
                    Err(_) => "compare twice and join with `&&`".into(),
                };
                return Err(self.err_here("comparisons do not chain").with_help(help));
            }
        }
        Ok(lhs)
    }

    /// Level 4: `as`.
    fn cast(&mut self) -> PResult<Expr> {
        let mut e = self.prefix()?;
        while self.at_kw(Kw::As) {
            if is_short_closure(&e) {
                return Err(self.operand_closure_error(&e));
            }
            self.bump();
            let ty = if matches!(self.tok(), Tok::Ident(_) | Tok::Kw(Kw::SelfType)) {
                let path = self.type_path(false)?;
                let span = path.span;
                Type {
                    kind: TypeKind::Path(path),
                    span,
                }
            } else {
                self.ty()?
            };
            if self.at(P::Lt) || self.at(P::Shl) {
                let whole = self.text(e.span.to(ty.span));
                return Err(self
                    .err_here("a cast next to `<` needs parentheses")
                    .with_help(format!("`({whole}) < ...`")));
            }
            let span = e.span.to(ty.span);
            e = Expr {
                kind: ExprKind::Cast(Box::new(e), ty),
                span,
            };
        }
        if matches!(e.kind, ExprKind::Cast(..))
            && matches!(
                self.tok(),
                Tok::P(P::Dot) | Tok::P(P::Question) | Tok::P(P::LBracket)
            )
        {
            let what = self.text(self.span());
            return Err(self
                .err_here(format!("a cast followed by `{what}` needs parentheses"))
                .with_help(format!("`({}){what}`", self.text(e.span))));
        }
        Ok(e)
    }

    /// Level 3: prefix operators.
    fn prefix(&mut self) -> PResult<Expr> {
        let lo = self.span();
        let op = match self.tok() {
            Tok::P(P::Minus) => UnOp::Neg,
            Tok::P(P::MinusWrap) => UnOp::WrapNeg,
            Tok::P(P::MinusSat) => UnOp::SatNeg,
            Tok::P(P::Bang) => UnOp::Not,
            Tok::P(P::Tilde) => UnOp::BitNot,
            Tok::P(P::Star) => UnOp::Deref,
            Tok::P(P::Amp) | Tok::P(P::AndAnd) => {
                let double = self.at(P::AndAnd);
                self.bump();
                let op = if matches!(self.tok(), Tok::Ident(w) if w == "raw")
                    && matches!(self.nth(1), Tok::Kw(Kw::Const) | Tok::Kw(Kw::Mut))
                {
                    self.bump();
                    if self.eat_kw(Kw::Mut) {
                        UnOp::RawMut
                    } else {
                        self.bump();
                        UnOp::RawConst
                    }
                } else if self.eat_kw(Kw::Mut) {
                    UnOp::RefMut
                } else {
                    UnOp::Ref
                };
                let operand = self.prefix()?;
                if is_short_closure(&operand) {
                    return Err(Diagnostic::error(
                        operand.span,
                        "a closure without braces cannot be an operand",
                    )
                    .with_help(format!("`let f = {};`", self.text(operand.span))));
                }
                let mut e = Expr {
                    kind: ExprKind::Unary(op, Box::new(operand)),
                    span: lo.to(self.prev_span()),
                };
                if double {
                    let span = e.span;
                    e = Expr {
                        kind: ExprKind::Unary(UnOp::Ref, Box::new(e)),
                        span,
                    };
                }
                return Ok(e);
            }
            Tok::Kw(Kw::Copy) if !(self.nth(1).is_kw(Kw::Fn) && self.nth(2).is(P::LParen)) => {
                UnOp::Copy
            }
            Tok::P(P::Plus) if self.nth(1).is(P::Plus) && self.nth_token(1).glued => {
                let operand_span = self.nth_token(2).span;
                return Err(self
                    .err_here("Ofan has no `++` operator")
                    .with_help(format!("`{} += 1`", self.text(operand_span))));
            }
            Tok::P(P::Caret) => {
                return Err(self
                    .err_here("Ofan has no unary `^`")
                    .with_help("`~x` flips the bits"));
            }
            _ => return self.postfix(),
        };
        self.bump();
        let operand = self.prefix()?;
        if is_short_closure(&operand) {
            return Err(self.operand_closure_error(&operand));
        }
        let span = lo.to(operand.span);
        if op == UnOp::Neg {
            if let ExprKind::Unary(UnOp::Neg, _) = operand.kind {
                let text = self.text(span);
                let inner = self.text(operand.span).trim_start_matches('-').trim_start();
                return Err(Diagnostic::error(
                    span,
                    format!("`{text}` is two negations, not a decrement"),
                )
                .with_help(format!(
                    "`{inner} -= 1;` to decrement, or `-(-{inner})` for a double negation"
                )));
            }
            // `-1.abs()`: a postfix operator on a literal binds before the `-` (5.2).
            let mut base = &operand;
            let mut has_postfix = false;
            loop {
                match &base.kind {
                    ExprKind::MethodCall { receiver, .. } => base = receiver,
                    ExprKind::Field(r, _)
                    | ExprKind::TupleField(r, ..)
                    | ExprKind::Index(r, _)
                    | ExprKind::Try(r)
                    | ExprKind::Call(r, _) => base = r,
                    _ => break,
                }
                has_postfix = true;
            }
            if has_postfix
                && matches!(
                    base.kind,
                    ExprKind::Lit(Lit::Int { .. } | Lit::Float { .. })
                )
            {
                let lit = self.text(base.span);
                let post = &self.src[base.span.hi..operand.span.hi];
                return Err(
                    Diagnostic::error(span, format!("`{post}` binds before the `-`"))
                        .with_help(format!("`(-{lit}){post}`, or `-({lit}{post})`")),
                );
            }
        }
        Ok(Expr {
            kind: ExprKind::Unary(op, Box::new(operand)),
            span,
        })
    }

    fn call_args(&mut self) -> PResult<Vec<Expr>> {
        self.expect(P::LParen)?;
        self.with_no_struct(false, |p| {
            let mut args = Vec::new();
            while !p.at(P::RParen) {
                args.push(p.expr_no_assign()?);
                if !p.eat(P::Comma) {
                    break;
                }
            }
            p.expect(P::RParen)?;
            Ok(args)
        })
    }

    /// Level 2: postfix operators.
    fn postfix(&mut self) -> PResult<Expr> {
        let mut e = self.primary()?;
        if is_short_closure(&e) {
            return Ok(e);
        }
        loop {
            let lo = e.span;
            match self.tok().clone() {
                Tok::P(P::Dot) => {
                    self.bump();
                    match self.tok().clone() {
                        Tok::Int { text, value } => {
                            let s = self.bump().span;
                            let idx =
                                value.and_then(|v| u32::try_from(v).ok()).ok_or_else(|| {
                                    Diagnostic::error(
                                        s,
                                        format!("`{text}` is too large for an element index"),
                                    )
                                })?;
                            e = Expr {
                                kind: ExprKind::TupleField(Box::new(e), idx, s),
                                span: lo.to(s),
                            };
                        }
                        Tok::Ident(_) => {
                            let name = self.name()?;
                            let generics = if self.at(P::ColonColon) && self.nth(1).is(P::Lt) {
                                self.bump();
                                Some(self.generic_args()?)
                            } else {
                                None
                            };
                            if self.at(P::LParen) {
                                let args = self.call_args()?;
                                e = Expr {
                                    kind: ExprKind::MethodCall {
                                        receiver: Box::new(e),
                                        name,
                                        generics,
                                        args,
                                    },
                                    span: lo.to(self.prev_span()),
                                };
                            } else {
                                let span = lo.to(name.span);
                                e = Expr {
                                    kind: ExprKind::Field(Box::new(e), name),
                                    span,
                                };
                            }
                        }
                        Tok::Kw(k) => return Err(self.reserved_error(k, self.span())),
                        _ => return Err(self.expected("a field or a method after `.`")),
                    }
                }
                Tok::P(P::LParen) => {
                    let args = self.call_args()?;
                    e = Expr {
                        kind: ExprKind::Call(Box::new(e), args),
                        span: lo.to(self.prev_span()),
                    };
                }
                Tok::P(P::LBracket) => {
                    self.bump();
                    let idx = self.with_no_struct(false, |p| p.index_expr())?;
                    self.expect(P::RBracket)?;
                    e = Expr {
                        kind: ExprKind::Index(Box::new(e), Box::new(idx)),
                        span: lo.to(self.prev_span()),
                    };
                }
                Tok::P(P::Question) => {
                    if self.nth(1).is(P::Colon) {
                        let a = self.text(e.span);
                        return Err(self
                            .err_here("Ofan has no `?:` operator")
                            .with_help(format!("`{a}.unwrap_or(...)`")));
                    }
                    let ternary = matches!(
                        self.nth(1),
                        Tok::Ident(_)
                            | Tok::Int { .. }
                            | Tok::Float { .. }
                            | Tok::Str(_)
                            | Tok::Char(_)
                            | Tok::Kw(Kw::True)
                            | Tok::Kw(Kw::False)
                            | Tok::Kw(Kw::SelfValue)
                    ) || (self.nth(1).is(P::LParen) && !self.nth_token(1).glued);
                    if ternary {
                        return Err(self
                            .err_here("Ofan has no `c ? x : y`; `if` is an expression")
                            .with_help("`if c { x } else { y }`"));
                    }
                    let s = self.bump().span;
                    e = Expr {
                        kind: ExprKind::Try(Box::new(e)),
                        span: lo.to(s),
                    };
                }
                _ => break,
            }
        }
        Ok(e)
    }

    /// A path in an expression or pattern: `a::b`, `Vec::<u8>::new`.
    fn expr_path(&mut self) -> PResult<Path> {
        let lo = self.span();
        let mut segments = Vec::new();
        loop {
            let name = match self.tok().clone() {
                Tok::Kw(Kw::SelfType) => Ident {
                    name: "Self".into(),
                    span: self.bump().span,
                },
                _ => self.name()?,
            };
            let mut args = None;
            if self.at(P::ColonColon) && self.nth(1).is(P::Lt) {
                self.bump();
                args = Some(self.generic_args()?);
            }
            segments.push(PathSegment { name, args });
            if self.at(P::ColonColon)
                && matches!(self.nth(1), Tok::Ident(_) | Tok::Kw(Kw::SelfType))
            {
                self.bump();
                continue;
            }
            if self.at(P::ColonColon) && matches!(self.nth(1), Tok::Kw(_)) {
                self.bump();
                let Tok::Kw(k) = self.tok().clone() else {
                    unreachable!()
                };
                return Err(self.reserved_error(k, self.span()));
            }
            break;
        }
        Ok(Path {
            segments,
            span: lo.to(self.prev_span()),
        })
    }

    fn literal(&mut self) -> PResult<Expr> {
        let t = self.bump();
        let kind = match t.tok {
            Tok::Int { text, value } => ExprKind::Lit(Lit::Int { text, value }),
            Tok::Float { text, value } => ExprKind::Lit(Lit::Float { text, value }),
            Tok::Str(s) | Tok::RawStr(s) => ExprKind::Lit(Lit::Str(s)),
            Tok::Char(c) => ExprKind::Lit(Lit::Char(c)),
            Tok::Kw(Kw::True) => ExprKind::Lit(Lit::Bool(true)),
            Tok::Kw(Kw::False) => ExprKind::Lit(Lit::Bool(false)),
            Tok::Kw(Kw::Void) => ExprKind::Lit(Lit::Void),
            Tok::FStr(parts) => {
                let mut out = Vec::new();
                for part in parts {
                    match part {
                        FPart::Text(s) => out.push(FmtPart::Text(s)),
                        FPart::Hole(h) => out.push(self.hole(h)?),
                    }
                }
                ExprKind::Format(out)
            }
            _ => {
                self.pos -= 1;
                return Err(self.expected("a literal"));
            }
        };
        Ok(Expr { kind, span: t.span })
    }

    fn hole(&self, h: Hole) -> PResult<FmtPart> {
        let mut p = Parser::new(h.tokens, self.src);
        let expr = p.hole_expr(h.span)?;
        if !matches!(p.tok(), Tok::Eof) {
            return Err(p.hole_form_error(h.span));
        }
        Ok(FmtPart::Hole {
            expr: Box::new(expr),
            options: h.options,
            span: h.span,
        })
    }

    // ---- primary expressions ----

    fn primary(&mut self) -> PResult<Expr> {
        let lo = self.span();
        let kind = match self.tok().clone() {
            Tok::Int { .. }
            | Tok::Float { .. }
            | Tok::Str(_)
            | Tok::RawStr(_)
            | Tok::Char(_)
            | Tok::FStr(_)
            | Tok::Kw(Kw::True)
            | Tok::Kw(Kw::False)
            | Tok::Kw(Kw::Void) => return self.literal(),
            Tok::Kw(Kw::SelfValue) => {
                self.bump();
                ExprKind::SelfValue
            }
            Tok::Ident(_)
                if self.nth(1).is(P::Colon)
                    && matches!(
                        self.nth(2),
                        Tok::Kw(Kw::Loop) | Tok::Kw(Kw::While) | Tok::Kw(Kw::For)
                    ) =>
            {
                let label = self.name()?;
                self.bump();
                return self.loop_expr(Some(label), lo);
            }
            Tok::Ident(w) if w == "lambda" && matches!(self.nth(1), Tok::Ident(_)) => {
                return Err(self
                    .err_here("closures are written `fn(params) body`")
                    .with_help("`fn(x) expr`"));
            }
            Tok::Ident(_) | Tok::Kw(Kw::SelfType) => {
                let path = self.expr_path()?;
                if self.at(P::FatArrow) && path.segments.len() == 1 && !self.in_guard {
                    return Err(self
                        .err_here("closures are written `fn(params) body`")
                        .with_help(format!("`fn({}) ...`", path.segments[0].name.name)));
                }
                if self.at(P::LBrace) && !self.no_struct {
                    return self.struct_lit(path);
                }
                ExprKind::Path(path)
            }
            Tok::P(P::LParen) => return self.paren(),
            Tok::P(P::LBracket) => {
                self.bump();
                return self.with_no_struct(false, |p| p.array(lo));
            }
            Tok::P(P::LBrace) => ExprKind::Block(self.block()?),
            Tok::Kw(Kw::Unsafe) if self.nth(1).is(P::LBrace) => {
                self.bump();
                ExprKind::Unsafe(self.block()?)
            }
            Tok::Kw(Kw::If) => return self.if_expr(),
            Tok::Kw(Kw::Match) => return self.match_expr(),
            Tok::Kw(Kw::Loop) | Tok::Kw(Kw::While) | Tok::Kw(Kw::For) => {
                return self.loop_expr(None, lo);
            }
            Tok::Kw(Kw::Fn) if self.nth(1).is(P::LParen) => {
                return self.closure(Movability::Inferred);
            }
            Tok::Kw(Kw::Copy) | Tok::Kw(Kw::Move)
                if self.nth(1).is_kw(Kw::Fn) && self.nth(2).is(P::LParen) =>
            {
                let m = if self.at_kw(Kw::Copy) {
                    Movability::Copy
                } else {
                    Movability::Move
                };
                self.bump();
                return self.closure(m);
            }
            Tok::Kw(Kw::Move) | Tok::Kw(Kw::Copy)
                if matches!(self.nth(1), Tok::P(P::Pipe) | Tok::P(P::OrOr)) =>
            {
                return Err(self
                    .err_here("closures are written `fn(params) body`")
                    .with_help("`move fn(x) expr`"));
            }
            Tok::P(P::Pipe) | Tok::P(P::OrOr) => {
                let help = self.pipe_closure_help();
                return Err(self
                    .err_here("closures are written `fn(params) body`")
                    .with_help(help));
            }
            Tok::Kw(Kw::Return) => {
                self.bump();
                let value = if starts_expr(self.tok()) && !(self.no_struct && self.at(P::LBrace)) {
                    Some(Box::new(self.range()?))
                } else {
                    None
                };
                ExprKind::Return(value)
            }
            Tok::Kw(Kw::Break) | Tok::Kw(Kw::Continue) => {
                let is_break = self.at_kw(Kw::Break);
                self.bump();
                let label = if matches!(self.tok(), Tok::Ident(_))
                    && !self.nth(1).is(P::LParen)
                    && !self.nth(1).is(P::Dot)
                    && binop_of(self.nth(1)).is_none()
                {
                    Some(self.name()?)
                } else {
                    None
                };
                if label.is_none()
                    && starts_expr(self.tok())
                    && !(self.no_struct && self.at(P::LBrace))
                {
                    let w = if is_break { "break" } else { "continue" };
                    return Err(self.err_here(format!("`{w}` carries no value")).with_help(
                        "declare `let mut result = 0;` before the loop, assign `result = 5;` and then `break;`",
                    ));
                }
                if is_break {
                    ExprKind::Break(label)
                } else {
                    ExprKind::Continue(label)
                }
            }
            Tok::Kw(Kw::Fn) => {
                return Err(self
                    .err_here("a function is declared at module level, not inside a block")
                    .with_help("move it out of the function"));
            }
            Tok::Kw(k)
                if !matches!(
                    k,
                    Kw::Let | Kw::Else | Kw::In | Kw::As | Kw::On | Kw::Needs | Kw::With | Kw::Of
                ) =>
            {
                return Err(self.reserved_error(k, self.span()));
            }
            Tok::Underscore => {
                return Err(self
                    .err_here("`_` is not a value")
                    .with_help("`let _ = expr;` discards a value"));
            }
            _ => return Err(self.expected("an expression")),
        };
        Ok(Expr {
            kind,
            span: lo.to(self.prev_span()),
        })
    }

    fn pipe_closure_help(&self) -> String {
        let mut i = self.pos + 1;
        if self.at(P::OrOr) {
            return "`fn() expr`".into();
        }
        let start = self.toks[i].span.lo;
        while !matches!(self.toks[i].tok, Tok::P(P::Pipe) | Tok::Eof) {
            i += 1;
        }
        let params = self.text(Span::new(start, self.toks[i].span.lo));
        let mut j = i + 1;
        let body_lo = self.toks[j].span.lo;
        let mut depth = 0;
        while !matches!(self.toks[j].tok, Tok::Eof) {
            match self.toks[j].tok {
                Tok::P(P::LParen) | Tok::P(P::LBracket) | Tok::P(P::LBrace) => depth += 1,
                Tok::P(P::RParen) | Tok::P(P::RBracket) | Tok::P(P::RBrace) if depth == 0 => break,
                Tok::P(P::RParen) | Tok::P(P::RBracket) | Tok::P(P::RBrace) => depth -= 1,
                Tok::P(P::Comma) | Tok::P(P::Semi) if depth == 0 => break,
                _ => {}
            }
            j += 1;
        }
        let body = self.text(Span::new(body_lo, self.toks[j - 1].span.hi));
        format!("`fn({params}) {body}`")
    }

    fn paren(&mut self) -> PResult<Expr> {
        let lo = self.expect(P::LParen)?;
        if self.at(P::RParen) {
            let s = lo.to(self.span());
            return Err(Diagnostic::error(
                s,
                "write `void`; `()` is not a type or a value",
            ));
        }
        self.with_no_struct(false, |p| {
            let first = p.expr_no_assign()?;
            if p.eat(P::RParen) {
                return Ok(Expr {
                    kind: ExprKind::Paren(Box::new(first)),
                    span: lo.to(p.prev_span()),
                });
            }
            p.expect(P::Comma)?;
            if p.at(P::RParen) {
                p.bump();
                return Err(Diagnostic::error(
                    lo.to(p.prev_span()),
                    "there are no one-element tuples",
                )
                .with_help("use the plain value, or a struct"));
            }
            let mut elems = vec![first];
            while !p.at(P::RParen) {
                elems.push(p.expr_no_assign()?);
                if !p.eat(P::Comma) {
                    break;
                }
            }
            p.expect(P::RParen)?;
            Ok(Expr {
                kind: ExprKind::Tuple(elems),
                span: lo.to(p.prev_span()),
            })
        })
    }

    fn array(&mut self, lo: Span) -> PResult<Expr> {
        if self.eat(P::RBracket) {
            return Ok(Expr {
                kind: ExprKind::Array(Vec::new()),
                span: lo.to(self.prev_span()),
            });
        }
        let first = self.expr_no_assign()?;
        if self.eat_kw(Kw::Of) {
            let value = self.expr_no_assign()?;
            self.expect(P::RBracket)?;
            return Ok(Expr {
                kind: ExprKind::ArrayRepeat {
                    len: Box::new(first),
                    value: Box::new(value),
                },
                span: lo.to(self.prev_span()),
            });
        }
        if self.at(P::Semi) {
            return Err(self
                .err_here("an array that repeats a value is written `[N of value]`")
                .with_help("`[N of value]`"));
        }
        let mut elems = vec![first];
        while self.eat(P::Comma) {
            if self.at(P::RBracket) {
                break;
            }
            elems.push(self.expr_no_assign()?);
        }
        self.expect(P::RBracket)?;
        Ok(Expr {
            kind: ExprKind::Array(elems),
            span: lo.to(self.prev_span()),
        })
    }

    fn struct_lit(&mut self, path: Path) -> PResult<Expr> {
        let lo = path.span;
        self.expect(P::LBrace)?;
        self.with_no_struct(false, |p| {
            let mut fields = Vec::new();
            let mut base = None;
            while !p.at(P::RBrace) {
                if p.eat(P::DotDot) {
                    base = Some(Box::new(p.expr_no_assign()?));
                    break;
                }
                let name = p.name()?;
                let value = if p.eat(P::Eq) {
                    Some(p.expr_no_assign()?)
                } else if p.at(P::Colon) {
                    return Err(p
                        .err_here("a field value is written `name = value`")
                        .with_help(format!("`{} = ...`", name.name)));
                } else {
                    None
                };
                fields.push(FieldInit { name, value });
                if !p.eat(P::Comma) {
                    break;
                }
            }
            p.expect(P::RBrace)?;
            Ok(Expr {
                kind: ExprKind::Struct { path, fields, base },
                span: lo.to(p.prev_span()),
            })
        })
    }

    /// The condition of an `if` or `while` (5.5).
    fn cond(&mut self, kw: &'static str) -> PResult<Cond> {
        let r = self.with_no_struct(true, |p| {
            if p.eat_kw(Kw::Let) {
                let pat = p.pattern()?;
                p.expect(P::Eq)?;
                let e = p.range()?;
                if let ExprKind::Binary(op @ (BinOp::And | BinOp::Or), ..) = e.kind {
                    return Err(Diagnostic::error(
                        e.span,
                        format!("`{}` after `{kw} let ... =` is not allowed", op.as_str()),
                    )
                    .with_help(format!(
                        "`{kw} let {} = ... {{ if ... {{ ... }} }}`",
                        p.text(pat.span)
                    )));
                }
                return Ok(Cond::Let(pat, e));
            }
            Ok(Cond::Expr(p.expr(AssignCtx::Condition)?))
        });
        let c = r?;
        let e = match &c {
            Cond::Expr(e) | Cond::Let(_, e) => e,
        };
        self.check_head_end(e, kw)?;
        Ok(c)
    }

    /// After a head: a literal that the head would read as its body (2.1), or a closure
    /// without braces.
    fn check_head_end(&self, e: &Expr, kw: &str) -> PResult<()> {
        let last = rightmost(e);
        if is_short_closure(last) {
            return Err(Diagnostic::error(
                last.span,
                format!("a closure in the head of `{kw}` needs a block body or parentheses"),
            ));
        }
        if !matches!(last.kind, ExprKind::Path(_)) || !self.at(P::LBrace) {
            return Ok(());
        }
        // Does the body look like the fields of a literal: `name = value,` or `name,`?
        let looks_like_fields = matches!(self.nth(1), Tok::Ident(_))
            && (self.nth(2).is(P::Comma)
                || (self.nth(2).is(P::Eq) && {
                    let mut i = self.pos + 3;
                    let mut depth = 0;
                    loop {
                        match &self.toks[i].tok {
                            Tok::P(P::LParen) | Tok::P(P::LBracket) | Tok::P(P::LBrace) => {
                                depth += 1
                            }
                            Tok::P(P::RParen) | Tok::P(P::RBracket) => depth -= 1,
                            Tok::P(P::RBrace) if depth == 0 => break false,
                            Tok::P(P::RBrace) => depth -= 1,
                            Tok::P(P::Comma) if depth == 0 => break true,
                            Tok::P(P::Semi) | Tok::Eof => break false,
                            _ => {}
                        }
                        i += 1;
                    }
                }));
        if !looks_like_fields {
            return Ok(());
        }
        let mut i = self.pos;
        let mut depth = 0;
        loop {
            match &self.toks[i].tok {
                Tok::P(P::LBrace) => depth += 1,
                Tok::P(P::RBrace) => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Tok::Eof => break,
                _ => {}
            }
            i += 1;
        }
        let lit = self.text(Span::new(last.span.lo, self.toks[i].span.hi));
        Err(Diagnostic::error(
            Span::new(last.span.lo, self.toks[i].span.hi),
            format!("`{lit}` is read as the body of the `{kw}`"),
        )
        .with_help(format!("write the literal in parentheses: `({lit})`")))
    }

    fn if_expr(&mut self) -> PResult<Expr> {
        let lo = self.expect_kw(Kw::If)?;
        let cond = self.cond("if")?;
        let then = self.block()?;
        let else_ = if self.eat_kw(Kw::Else) {
            if self.at_kw(Kw::If) {
                Some(Box::new(self.if_expr()?))
            } else {
                let b = self.block()?;
                let span = b.span;
                Some(Box::new(Expr {
                    kind: ExprKind::Block(b),
                    span,
                }))
            }
        } else {
            None
        };
        Ok(Expr {
            kind: ExprKind::If {
                cond: Box::new(cond),
                then,
                else_,
            },
            span: lo.to(self.prev_span()),
        })
    }

    fn match_expr(&mut self) -> PResult<Expr> {
        let lo = self.expect_kw(Kw::Match)?;
        let scrutinee = self.with_no_struct(true, |p| p.expr_no_assign())?;
        self.check_head_end(&scrutinee, "match")?;
        self.expect(P::LBrace)?;
        let arms = self.with_no_struct(false, |p| {
            let mut arms = Vec::new();
            while !p.at(P::RBrace) {
                let pat = p.pattern()?;
                let guard = if p.eat_kw(Kw::If) {
                    let outer = std::mem::replace(&mut p.in_guard, true);
                    let guard = p.expr_no_assign();
                    p.in_guard = outer;
                    Some(guard?)
                } else {
                    None
                };
                p.expect(P::FatArrow)?;
                let body = p.expr(AssignCtx::Allowed)?;
                let block_body = body.kind.is_block_like();
                arms.push(Arm { pat, guard, body });
                if p.eat(P::Comma) {
                    continue;
                }
                if p.at(P::RBrace) {
                    break;
                }
                let d = p.err_here("match arms are separated by `,`");
                return Err(if block_body {
                    d.with_help("add `,` after the `}`")
                } else {
                    d.with_help("add `,` after the arm")
                });
            }
            Ok(arms)
        })?;
        self.expect(P::RBrace)?;
        Ok(Expr {
            kind: ExprKind::Match(Box::new(scrutinee), arms),
            span: lo.to(self.prev_span()),
        })
    }

    fn loop_expr(&mut self, label: Option<Ident>, lo: Span) -> PResult<Expr> {
        let kind = match self.tok() {
            Tok::Kw(Kw::Loop) => {
                self.bump();
                ExprKind::Loop(label, self.block()?)
            }
            Tok::Kw(Kw::While) => {
                self.bump();
                let cond = self.cond("while")?;
                ExprKind::While(label, Box::new(cond), self.block()?)
            }
            Tok::Kw(Kw::For) => {
                self.bump();
                let pat = self.pattern()?;
                self.expect_kw(Kw::In)?;
                let iter = self.with_no_struct(true, |p| p.expr_no_assign())?;
                self.check_head_end(&iter, "for")?;
                let body = self.block()?;
                ExprKind::For {
                    label,
                    pat,
                    iter: Box::new(iter),
                    body,
                }
            }
            _ => return Err(self.expected("`loop`, `while` or `for` after the label")),
        };
        Ok(Expr {
            kind,
            span: lo.to(self.prev_span()),
        })
    }

    fn closure(&mut self, movability: Movability) -> PResult<Expr> {
        let lo = self.span();
        self.expect_kw(Kw::Fn)?;
        self.expect(P::LParen)?;
        let mut params = Vec::new();
        while !self.at(P::RParen) {
            let pat = self.pattern_no_alt()?;
            let ty = if self.eat(P::Colon) {
                Some(self.ty()?)
            } else {
                None
            };
            params.push(ClosureParam { pat, ty });
            if !self.eat(P::Comma) {
                break;
            }
        }
        let params_end = self.expect(P::RParen)?;
        if self.at(P::FatArrow) {
            return Err(self
                .err_here("closures are written `fn(params) body`")
                .with_help(format!("`{} body`", self.text(lo.to(params_end)))));
        }
        let ret = if self.eat(P::Arrow) {
            let t = self.ty()?;
            if !self.at(P::LBrace) {
                return Err(self
                    .err_here("a closure with a result type has a block body")
                    .with_help(format!("`{} {{ ... }}`", self.text(lo.to(t.span)))));
            }
            Some(t)
        } else {
            None
        };
        let (body, braced) = if self.at(P::LBrace) {
            let b = self.block()?;
            let span = b.span;
            (
                Expr {
                    kind: ExprKind::Block(b),
                    span,
                },
                true,
            )
        } else {
            let body = self.range()?;
            if assign_op_of(self.tok()).is_some() {
                let op = self.text(self.span());
                self.bump();
                let rhs = self.range()?;
                let head = self.text(lo.to(params_end));
                return Err(Diagnostic::error(
                    body.span.to(rhs.span),
                    "an assignment in a closure is written in braces",
                )
                .with_help(format!(
                    "`{head} {{ {} {op} {} }}`",
                    self.text(body.span),
                    self.text(rhs.span)
                )));
            }
            (body, false)
        };
        Ok(Expr {
            kind: ExprKind::Closure {
                movability,
                params,
                ret,
                body: Box::new(body),
                braced,
            },
            span: lo.to(self.prev_span()),
        })
    }

    // ---- holes of format literals (5.11) ----

    fn hole_form_error(&self, hole: Span) -> Diagnostic {
        let (form, help) = match self.tok() {
            Tok::P(P::EqEq | P::Ne | P::Lt | P::Le | P::Gt | P::Ge) => ("comparison", None),
            Tok::P(P::AndAnd) => ("`&&`", None),
            Tok::P(P::OrOr) => ("`||`", None),
            Tok::P(P::Amp | P::Pipe | P::Caret | P::Shl | P::Shr | P::Tilde) => {
                ("bitwise operator", None)
            }
            Tok::Kw(Kw::As) => ("cast", None),
            Tok::P(P::Question) => (
                "`?`",
                Some(format!(
                    "`{{{}:?}}` formats with `Debug`",
                    self.text(Span::new(hole.lo + 1, self.span().lo))
                )),
            ),
            Tok::P(P::Bang) => ("`!`", Some("`{x:?}` formats with `Debug`".to_string())),
            Tok::P(P::ColonColon) => ("`::` path", None),
            Tok::P(P::Eq) => (
                "assignment",
                Some(format!(
                    "`{0} = {{{0}}}`",
                    self.text(Span::new(hole.lo + 1, self.span().lo))
                )),
            ),
            Tok::P(P::DotDot | P::DotDotEq) => ("range outside an index", None),
            Tok::Kw(Kw::Fn | Kw::Copy | Kw::Move) => ("closure", None),
            Tok::Kw(Kw::If) => ("`if`", None),
            Tok::Kw(Kw::Match) => ("`match`", None),
            Tok::Str(_) | Tok::RawStr(_) | Tok::FStr(_) => ("string", None),
            Tok::Char(_) => ("`char` literal", None),
            Tok::Kw(Kw::True | Kw::False) => ("`bool` literal", None),
            Tok::Kw(k) => {
                return Diagnostic::error(
                    self.span(),
                    format!("a format hole holds no reserved word `{}`", k.as_str()),
                )
                .with_help("put the value in a `let` before the literal");
            }
            _ if assign_op_of(self.tok()).is_some() => ("assignment", None),
            _ => ("such expression", None),
        };
        let d = Diagnostic::error(hole, format!("a format hole holds no {form}"));
        d.with_help(help.unwrap_or_else(|| {
            "put the value in a `let` before the literal, and write its name in the hole".into()
        }))
    }

    fn hole_expr(&mut self, hole: Span) -> PResult<Expr> {
        let mut lhs = self.hole_term(hole)?;
        while let Some(
            op @ (BinOp::Add
            | BinOp::Sub
            | BinOp::WrapAdd
            | BinOp::WrapSub
            | BinOp::SatAdd
            | BinOp::SatSub),
        ) = binop_of(self.tok())
        {
            self.bump();
            let rhs = self.hole_term(hole)?;
            let span = lhs.span.to(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)),
                span,
            };
        }
        Ok(lhs)
    }

    fn hole_term(&mut self, hole: Span) -> PResult<Expr> {
        let mut lhs = self.hole_unary(hole)?;
        while let Some(
            op @ (BinOp::Mul | BinOp::Div | BinOp::Rem | BinOp::WrapMul | BinOp::SatMul),
        ) = binop_of(self.tok())
        {
            self.bump();
            let rhs = self.hole_unary(hole)?;
            let span = lhs.span.to(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary(op, Box::new(lhs), Box::new(rhs)),
                span,
            };
        }
        Ok(lhs)
    }

    fn hole_unary(&mut self, hole: Span) -> PResult<Expr> {
        let lo = self.span();
        let op = match self.tok() {
            Tok::P(P::Minus) => Some(UnOp::Neg),
            Tok::P(P::Star) => Some(UnOp::Deref),
            _ => None,
        };
        if let Some(op) = op {
            self.bump();
            let e = self.hole_postfix(hole)?;
            return Ok(Expr {
                kind: ExprKind::Unary(op, Box::new(e)),
                span: lo.to(self.prev_span()),
            });
        }
        self.hole_postfix(hole)
    }

    fn hole_postfix(&mut self, hole: Span) -> PResult<Expr> {
        let lo = self.span();
        let mut e = match self.tok().clone() {
            Tok::Ident(_) => {
                if self.nth(1).is(P::ColonColon) {
                    self.bump();
                    return Err(self.hole_form_error(hole));
                }
                let n = self.name()?;
                let span = n.span;
                Expr {
                    kind: ExprKind::Path(Path {
                        segments: vec![PathSegment {
                            name: n,
                            args: None,
                        }],
                        span,
                    }),
                    span,
                }
            }
            Tok::Kw(Kw::SelfValue) => Expr {
                kind: ExprKind::SelfValue,
                span: self.bump().span,
            },
            Tok::Int { .. } | Tok::Float { .. } => self.literal()?,
            Tok::P(P::LParen) => {
                self.bump();
                let inner = self.hole_expr(hole)?;
                if !self.at(P::RParen) {
                    return Err(self.hole_form_error(hole));
                }
                self.bump();
                Expr {
                    kind: ExprKind::Paren(Box::new(inner)),
                    span: lo.to(self.prev_span()),
                }
            }
            _ => return Err(self.hole_form_error(hole)),
        };
        loop {
            let lo = e.span;
            match self.tok() {
                Tok::P(P::Dot) => {
                    self.bump();
                    match self.tok().clone() {
                        Tok::Int { value, .. } => {
                            let s = self.bump().span;
                            e = Expr {
                                kind: ExprKind::TupleField(
                                    Box::new(e),
                                    value.unwrap_or(0) as u32,
                                    s,
                                ),
                                span: lo.to(s),
                            };
                        }
                        Tok::Ident(_) => {
                            let name = self.name()?;
                            if self.at(P::LParen) {
                                let args = self.hole_args(hole)?;
                                e = Expr {
                                    kind: ExprKind::MethodCall {
                                        receiver: Box::new(e),
                                        name,
                                        generics: None,
                                        args,
                                    },
                                    span: lo.to(self.prev_span()),
                                };
                            } else {
                                let span = lo.to(name.span);
                                e = Expr {
                                    kind: ExprKind::Field(Box::new(e), name),
                                    span,
                                };
                            }
                        }
                        _ => return Err(self.hole_form_error(hole)),
                    }
                }
                Tok::P(P::LParen) => {
                    let args = self.hole_args(hole)?;
                    e = Expr {
                        kind: ExprKind::Call(Box::new(e), args),
                        span: lo.to(self.prev_span()),
                    };
                }
                Tok::P(P::LBracket) => {
                    self.bump();
                    let ilo = self.span();
                    let start = if self.at(P::DotDot) || self.at(P::DotDotEq) {
                        None
                    } else {
                        Some(self.hole_expr(hole)?)
                    };
                    let idx = if self.at(P::DotDot) || self.at(P::DotDotEq) {
                        let inclusive = self.at(P::DotDotEq);
                        self.bump();
                        let end = if self.at(P::RBracket) {
                            None
                        } else {
                            Some(self.hole_expr(hole)?)
                        };
                        Expr {
                            kind: ExprKind::Range {
                                lo: start.map(Box::new),
                                hi: end.map(Box::new),
                                inclusive,
                            },
                            span: ilo.to(self.prev_span()),
                        }
                    } else {
                        start.unwrap()
                    };
                    if !self.at(P::RBracket) {
                        return Err(self.hole_form_error(hole));
                    }
                    self.bump();
                    e = Expr {
                        kind: ExprKind::Index(Box::new(e), Box::new(idx)),
                        span: lo.to(self.prev_span()),
                    };
                }
                _ => break,
            }
        }
        Ok(e)
    }

    fn hole_args(&mut self, hole: Span) -> PResult<Vec<Expr>> {
        self.expect(P::LParen)?;
        let mut args = Vec::new();
        while !self.at(P::RParen) {
            args.push(self.hole_expr(hole)?);
            if !self.eat(P::Comma) {
                break;
            }
        }
        if !self.at(P::RParen) {
            return Err(self.hole_form_error(hole));
        }
        self.bump();
        Ok(args)
    }
}

#[cfg(test)]
mod tests {
    use crate::ast::*;

    fn tail(src: &str) -> Expr {
        let file = crate::parse(&format!("fn f() {{ {src} }}")).unwrap().file;
        let ItemKind::Fn(f) = &file.items[0].kind else {
            panic!()
        };
        *f.body.as_ref().unwrap().tail.clone().unwrap()
    }

    fn error(src: &str) -> String {
        crate::parse(src).unwrap_err().message
    }

    #[test]
    fn precedence() {
        // `1 + 2 * 3` is `1 + (2 * 3)`.
        let ExprKind::Binary(BinOp::Add, _, r) = tail("1 + 2 * 3").kind else {
            panic!()
        };
        assert!(matches!(r.kind, ExprKind::Binary(BinOp::Mul, ..)));
        // A shift inside `|` needs no parentheses.
        assert!(matches!(
            tail("hi << 8 | lo").kind,
            ExprKind::Binary(BinOp::BitOr, ..)
        ));
        // Prefix binds tighter than `as`.
        assert!(matches!(tail("-n as u8").kind, ExprKind::Cast(..)));
        // `..` binds looser than arithmetic.
        let ExprKind::Range { hi, .. } = tail("0..n + 1").kind else {
            panic!()
        };
        assert!(matches!(hi.unwrap().kind, ExprKind::Binary(BinOp::Add, ..)));
    }

    #[test]
    fn mixes_that_need_parentheses() {
        assert_eq!(
            error("fn f() { a & b | c ^ d; }"),
            "`|` and `^` together need parentheses"
        );
        assert_eq!(error("fn f() { a == b == c; }"), "comparisons do not chain");
        assert_eq!(
            error("fn f() { x as u32 >> 4; }"),
            "a cast next to `>>` needs parentheses"
        );
        assert_eq!(
            error("fn f() { !a == b; }"),
            "`!` and `==` together need parentheses"
        );
    }

    #[test]
    fn closing_angle_brackets_split() {
        crate::parse("fn main() { let v: Vec<Vec<u8>>= Vec::new(); }").unwrap();
        crate::parse("fn f<T needs Into<Vec<u8>>>(x: T) {}").unwrap();
    }

    #[test]
    fn heads_and_literals() {
        crate::parse("fn f() { if (P { x = 1 }).x == 1 { } }").unwrap();
        assert_eq!(
            error("fn f() { if P { x = 0, y = 0 }.x == 0 { } }"),
            "`P { x = 0, y = 0 }` is read as the body of the `if`"
        );
        // An assignment in the body of an `if` is not a literal.
        crate::parse("fn f() { if ready { x = 1; } }").unwrap();
    }

    #[test]
    fn a_guard_may_end_with_a_name() {
        let arms = "Some(b) if b >= v => 1, Some(b) if v => 2, _ => 3";
        let source = format!("fn f(o: Option<i32>, v: i32) -> i32 {{ match o {{ {arms} }} }}");
        crate::parse(&source).unwrap();
    }

    #[test]
    fn short_closures() {
        let ExprKind::Call(_, args) = tail("f(fn(x) x + 1, y)").kind else {
            panic!()
        };
        assert_eq!(args.len(), 2);
        assert_eq!(
            error("fn f() { let g = fn(x: i32) x + 1 + fn(y: i32) y; }"),
            "a closure without braces cannot be an operand"
        );
    }
}
