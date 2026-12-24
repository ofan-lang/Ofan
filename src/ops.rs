//! What the impls that the compiler writes do: `Display` and `Debug`, the comparisons,
//! `Clone` and `Default`, for the built-in types and for a `derive` (3.9).

use std::cmp::Ordering;
use std::fmt::Write;

use crate::code::{Op, Target, TypeId};
use crate::diag::Span;
use crate::program::*;
use crate::run::*;
use crate::tree::Options;

impl Machine<'_, '_> {
    /// Calls a method of an impl that the compiler writes.
    pub fn built(&mut self, op: Op, ty: TypeId, args: &[Value], span: Span) -> Eval {
        Ok(match op {
            Op::Display | Op::Debug => {
                let shown = self.to_text(op, &args[0], ty, span)?;
                let Value::Ref(f) = &args[1] else {
                    unreachable!("a formatter")
                };
                self.push(&f.part(0), &shown, span)?;
                Value::Void
            }
            Op::Equal => Value::Bool(self.equal(&args[0], &args[1], ty, ty, span)?),
            Op::Compare => match self.order(op, &args[0], &args[1], ty, ty, span)? {
                Some(o) => some(ordering(o)),
                None => none(),
            },
            Op::Ord => {
                let o = self.order(op, &args[0], &args[1], ty, ty, span)?;
                ordering(o.expect("a total order"))
            }
            Op::Clone => self.clone_of(&args[0], ty, span)?,
            Op::Default => self.default_of(ty, span)?,
            Op::Hash => {
                self.hash(&args[0], ty, &args[1], span)?;
                Value::Void
            }
        })
    }

    /// Adds to a `String` that a place holds.
    pub fn push(&mut self, at: &Ptr, more: &str, span: Span) -> Eval<()> {
        match self.get_mut(at, span)? {
            Value::Owned(s) => std::rc::Rc::make_mut(s).push_str(more),
            v => unreachable!("a `String`, not {v:?}"),
        }
        Ok(())
    }

    /// A reference to a part of a value behind a reference.
    fn inner(&self, v: &Value, i: usize) -> Value {
        match v {
            Value::Ref(p) => Value::Ref(p.part(i)),
            Value::Slice(view) => Value::Ref(view.list.part(view.at + i)),
            v => unreachable!("a value with parts, not {v:?}"),
        }
    }

    /// The value behind a reference.
    fn behind_ref<'v>(&'v self, v: &'v Value, span: Span) -> Eval<&'v Value> {
        match v {
            Value::Ref(p) => self.get(p, span),
            v => Ok(v),
        }
    }

    /// How many elements a list behind a reference has.
    fn count(&self, v: &Value, span: Span) -> Eval<usize> {
        Ok(match v {
            Value::Slice(view) => view.len,
            v => self.behind_ref(v, span)?.list().len(),
        })
    }

    // ---- text ----

    pub fn show_built(
        &mut self,
        out: &mut String,
        op: Op,
        v: &Value,
        ty: TypeId,
        span: Span,
    ) -> Eval<()> {
        let info = &self.code.types[ty];
        let debug = op == Op::Debug;
        let part = |i: usize| info.parts[0][i];
        match &info.ty {
            Ty::Ref(..) => {
                let to = self.behind_ref(v, span)?.clone();
                self.show(out, op, &to, part(0), span)
            }
            Ty::Format => {
                let Value::Format(pieces) = self.behind_ref(v, span)?.clone() else {
                    unreachable!("a format literal")
                };
                for p in pieces.iter() {
                    match p {
                        Piece::Text(s) => out.push_str(s),
                        Piece::Hole { value, ty, options } => {
                            self.hole(out, value, *ty, options, span)?;
                        }
                    }
                }
                Ok(())
            }
            Ty::Str => {
                let s = self.text(v, span)?;
                if debug {
                    quote(out, s)
                } else {
                    out.push_str(s)
                }
                Ok(())
            }
            Ty::Tuple(ts) => {
                out.push('(');
                for i in 0..ts.len() {
                    out.push_str(if i > 0 { ", " } else { "" });
                    self.show(out, op, &self.inner(v, i), part(i), span)?;
                }
                out.push(')');
                Ok(())
            }
            Ty::Array(..) | Ty::Slice(_) => self.show_list(out, v, part(0), span),
            Ty::Adt(id, _) => {
                let adt = &self.code.program.adts[*id];
                match adt.name.as_str() {
                    "Box" if adt.library => {
                        return self.show(out, op, &self.inner(v, 0), part(0), span);
                    }
                    "Vec" if adt.library => return self.show_list(out, v, part(0), span),
                    _ => {}
                }
                let Value::Data(variant, _) = self.behind_ref(v, span)? else {
                    unreachable!("a struct or an enum")
                };
                let variant = *variant as usize;
                let decl = &adt.variants[variant];
                // A variant of the prelude is written as it is used, without its enum.
                if adt.is_enum && !matches!(adt.name.as_str(), "Option" | "Checked") {
                    let _ = write!(out, "{}::", adt.name);
                }
                out.push_str(&decl.name);
                let (open, close) = match decl.form {
                    Form::Unit => return Ok(()),
                    Form::Tuple => ("(", ")"),
                    Form::Named if decl.fields.is_empty() => (" {", "}"),
                    Form::Named => (" { ", " }"),
                };
                out.push_str(open);
                for (i, (name, _)) in decl.fields.iter().enumerate() {
                    out.push_str(if i > 0 { ", " } else { "" });
                    if decl.form == Form::Named {
                        let _ = write!(out, "{name} = ");
                    }
                    let ty = info.parts[variant][i];
                    self.show(out, op, &self.inner(v, i), ty, span)?;
                }
                out.push_str(close);
                Ok(())
            }
            _ => {
                let _ = match self.behind_ref(v, span)? {
                    Value::Int(n) => write!(out, "{n}"),
                    Value::Bool(b) => write!(out, "{b}"),
                    Value::Char(c) if debug => write!(out, "'{}'", escape(*c, '\'')),
                    Value::Char(c) => write!(out, "{c}"),
                    Value::F32(x) => write!(out, "{}", float(&format!("{x:e}"))),
                    Value::F64(x) => write!(out, "{}", float(&format!("{x:e}"))),
                    _ => write!(out, "void"),
                };
                Ok(())
            }
        }
    }

    fn show_list(&mut self, out: &mut String, v: &Value, ty: TypeId, span: Span) -> Eval<()> {
        out.push('[');
        for i in 0..self.count(v, span)? {
            out.push_str(if i > 0 { ", " } else { "" });
            self.show(out, Op::Debug, &self.inner(v, i), ty, span)?;
        }
        out.push(']');
        Ok(())
    }

    /// Writes the value of a hole with its options (5.11).
    fn hole(
        &mut self,
        out: &mut String,
        v: &Value,
        ty: TypeId,
        o: &Options,
        span: Span,
    ) -> Eval<()> {
        let op = if o.form == Some('?') {
            Op::Debug
        } else {
            Op::Display
        };
        if *o == Options::default() {
            return self.show(out, op, v, ty, span);
        }
        let mut value = v;
        while let Value::Ref(p) = value {
            value = self.get(p, span)?;
        }
        let number = matches!(value, Value::Int(_) | Value::F32(_) | Value::F64(_));
        let int = |n: i128, bits: u32| match o.form {
            // A negative number shows the bits of its type.
            Some('x') => format!("{:x}", low_bits(n, bits)),
            Some('X') => format!("{:X}", low_bits(n, bits)),
            Some('b') => format!("{:b}", low_bits(n, bits)),
            Some('o') => format!("{:o}", low_bits(n, bits)),
            Some('e') => exponent(&format!("{n:e}")),
            _ => n.to_string(),
        };
        let mut shown = match value {
            Value::Int(n) => int(*n, self.bits(ty)),
            Value::F32(x) => float_with(f64::from(*x), &format!("{x:e}"), o),
            Value::F64(x) => float_with(*x, &format!("{x:e}"), o),
            _ => self.to_text(op, v, ty, span)?,
        };
        if number && o.plus && !shown.starts_with('-') && shown != "NaN" {
            shown.insert(0, '+');
        }
        if let (false, Some(p)) = (number, o.precision) {
            shown = shown.chars().take(p).collect();
        }
        let missing = o.width.unwrap_or(0).saturating_sub(shown.chars().count());
        // The zeros go after the sign. An alignment wins over them.
        if o.zero && o.align.is_none() && number {
            let sign = usize::from(shown.starts_with(['+', '-']));
            shown.insert_str(sign, &"0".repeat(missing));
            out.push_str(&shown);
            return Ok(());
        }
        let left = match o.align {
            Some('<') => 0,
            Some('^') => missing / 2,
            Some(_) => missing,
            None if number => missing,
            None => 0,
        };
        let fill = o.fill.unwrap_or(' ');
        out.extend(std::iter::repeat_n(fill, left));
        out.push_str(&shown);
        out.extend(std::iter::repeat_n(fill, missing - left));
        Ok(())
    }

    fn bits(&self, ty: TypeId) -> u32 {
        match self.code.types[ty].ty.peeled() {
            Ty::Int(t) => t.bits(),
            _ => 128,
        }
    }

    // ---- comparisons ----

    /// Whether two values behind references are equal.
    pub fn equal(
        &mut self,
        a: &Value,
        b: &Value,
        ta: TypeId,
        tb: TypeId,
        span: Span,
    ) -> Eval<bool> {
        let target = &self.code.ops[&(Op::Equal, ta, tb)];
        if !matches!(target, Target::Built(..)) {
            let v = self.call(target, vec![a.clone(), b.clone()], span)?;
            return Ok(matches!(v, Value::Bool(true)));
        }
        let same = |o: Option<Ordering>| o == Some(Ordering::Equal);
        match self.walk(a, b, ta, span)? {
            Walk::Order(o) => Ok(same(o)),
            Walk::Parts(parts, na, nb) => {
                if na != nb {
                    return Ok(false);
                }
                for (i, ty) in parts.iter(na) {
                    if !self.equal(&self.inner(a, i), &self.inner(b, i), ty, ty, span)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Walk::Behind(a, b, ty) => self.equal(&a, &b, ty, ty, span),
        }
    }

    /// The order of two values behind references: `Compare`, or `Ord`.
    pub fn order(
        &mut self,
        op: Op,
        a: &Value,
        b: &Value,
        ta: TypeId,
        tb: TypeId,
        span: Span,
    ) -> Eval<Option<Ordering>> {
        let target = &self.code.ops[&(op, ta, tb)];
        if !matches!(target, Target::Built(..)) {
            let v = self.call(target, vec![a.clone(), b.clone()], span)?;
            return Ok(match v {
                Value::Data(0, inside) if op == Op::Compare => Some(order_of(&inside[0])),
                Value::Data(..) if op == Op::Compare => None,
                v => Some(order_of(&v)),
            });
        }
        match self.walk(a, b, ta, span)? {
            Walk::Order(o) => Ok(o),
            Walk::Parts(parts, na, nb) => {
                for (i, ty) in parts.iter(na.min(nb)) {
                    let (x, y) = (self.inner(a, i), self.inner(b, i));
                    let o = self.order(op, &x, &y, ty, ty, span)?;
                    if o != Some(Ordering::Equal) {
                        return Ok(o);
                    }
                }
                Ok(Some(na.cmp(&nb)))
            }
            Walk::Behind(a, b, ty) => self.order(op, &a, &b, ty, ty, span),
        }
    }

    /// One step of a comparison that the compiler writes.
    fn walk(&self, a: &Value, b: &Value, ty: TypeId, span: Span) -> Eval<Walk> {
        let info = &self.code.types[ty];
        let (x, y) = (self.behind_ref(a, span)?, self.behind_ref(b, span)?);
        Ok(match &info.ty {
            Ty::Ref(..) => Walk::Behind(x.clone(), y.clone(), info.parts[0][0]),
            Ty::Str => Walk::Order(Some(x.str().cmp(y.str()))),
            Ty::Void | Ty::Never => Walk::Order(Some(Ordering::Equal)),
            Ty::Array(..) | Ty::Slice(_) => Walk::Parts(
                Parts::Each(info.parts[0][0]),
                self.count(a, span)?,
                self.count(b, span)?,
            ),
            Ty::Tuple(_) | Ty::Adt(..) => match (x, y) {
                (Value::Boxed(_), _) => Walk::Parts(Parts::Each(info.parts[0][0]), 1, 1),
                (Value::Vec(x), Value::Vec(y)) => {
                    Walk::Parts(Parts::Each(info.parts[0][0]), x.len(), y.len())
                }
                (Value::Data(v, _), Value::Data(w, _)) if v != w => Walk::Order(Some(v.cmp(w))),
                (Value::Data(v, x), _) => {
                    let parts = info.parts[*v as usize].clone();
                    Walk::Parts(Parts::Listed(parts), x.len(), x.len())
                }
                _ => unreachable!("a value with parts, not {x:?}"),
            },
            _ => Walk::Order(scalar_order(x, y)),
        })
    }

    /// Feeds the value behind a reference to the hasher of the library.
    pub fn hash(&mut self, v: &Value, ty: TypeId, state: &Value, span: Span) -> Eval<()> {
        let target = &self.code.ops[&(Op::Hash, ty, ty)];
        if !matches!(target, Target::Built(..)) {
            self.call(target, vec![v.clone(), state.clone()], span)?;
            return Ok(());
        }
        let info = &self.code.types[ty];
        let x = self.behind_ref(v, span)?;
        let (first, parts, len) = match (&info.ty, x) {
            (Ty::Ref(..), to) => {
                let to = to.clone();
                return self.hash(&to, info.parts[0][0], state, span);
            }
            // The length ends the text, so that two texts in a row have one reading.
            (Ty::Str, _) | (_, Value::Owned(_)) => {
                let s = self.text(v, span)?.to_string();
                self.mix(state, s.as_bytes(), span)?;
                (s.len() as i128, None, 0)
            }
            (_, Value::Int(n)) => (*n, None, 0),
            (_, Value::Bool(b)) => (i128::from(*b), None, 0),
            (_, Value::Char(c)) => (i128::from(u32::from(*c)), None, 0),
            (_, Value::Boxed(_)) => {
                return self.hash(&self.inner(v, 0), info.parts[0][0], state, span);
            }
            (_, Value::Data(variant, items)) => {
                let listed = matches!(info.ty, Ty::Tuple(_) | Ty::Adt(..));
                let types = listed.then(|| info.parts[*variant as usize].clone());
                (i128::from(*variant), types, items.len())
            }
            (_, Value::Vec(_) | Value::Slice(_)) => {
                let len = self.count(v, span)?;
                (len as i128, None, len)
            }
            _ => (0, None, 0),
        };
        self.mix(state, &first.to_le_bytes(), span)?;
        for i in 0..len {
            let ty = parts.as_ref().map_or_else(|| info.parts[0][0], |p| p[i]);
            self.hash(&self.inner(v, i), ty, state, span)?;
        }
        Ok(())
    }

    /// Adds bytes to the state of the hasher of the library (FNV-1a).
    pub fn mix(&mut self, state: &Value, bytes: &[u8], span: Span) -> Eval<()> {
        let Value::Ref(p) = state else {
            unreachable!("a hasher")
        };
        let state = self.get_mut(&p.part(0), span)?;
        let mut n = state.int() as u64;
        for b in bytes {
            n = (n ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
        *state = Value::Int(i128::from(n));
        Ok(())
    }

    // ---- copies ----

    pub fn clone_of(&mut self, v: &Value, ty: TypeId, span: Span) -> Eval {
        let info = &self.code.types[ty];
        if info.copy {
            return Ok(self.behind_ref(v, span)?.clone());
        }
        let target = &self.code.ops[&(Op::Clone, ty, ty)];
        if !matches!(target, Target::Built(..)) {
            return self.call(target, vec![v.clone()], span);
        }
        let (variant, len) = match self.behind_ref(v, span)? {
            Value::Boxed(_) => {
                let inside = self.clone_of(&self.inner(v, 0), info.parts[0][0], span)?;
                return Ok(Value::Boxed(Box::new(inside)));
            }
            Value::Vec(vs) => (None, vs.len()),
            Value::Data(variant, vs) => (Some(*variant), vs.len()),
            v => return Ok(v.clone()),
        };
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            let ty = match (&info.ty, variant) {
                (Ty::Tuple(_), _) => info.parts[0][i],
                (Ty::Adt(..), Some(v)) => info.parts[v as usize][i],
                _ => info.parts[0][0],
            };
            out.push(self.clone_of(&self.inner(v, i), ty, span)?);
        }
        Ok(match variant {
            Some(v) => Value::Data(v, out.into()),
            None => Value::Vec(out),
        })
    }

    pub fn default_of(&mut self, ty: TypeId, span: Span) -> Eval {
        let target = &self.code.ops[&(Op::Default, ty, ty)];
        if !matches!(target, Target::Built(..)) {
            return self.call(target, Vec::new(), span);
        }
        let info = &self.code.types[ty];
        let (variant, types) = match &info.ty {
            Ty::Int(_) => return Ok(Value::Int(0)),
            Ty::F32 => return Ok(Value::F32(0.0)),
            Ty::F64 => return Ok(Value::F64(0.0)),
            Ty::Bool => return Ok(Value::Bool(false)),
            Ty::Char => return Ok(Value::Char('\0')),
            Ty::Void => return Ok(Value::Void),
            Ty::Array(_, len) => match **len {
                Ty::Len(n) => (0, vec![info.parts[0][0]; n as usize]),
                _ => unreachable!("a concrete length"),
            },
            Ty::Adt(id, _) => {
                let v = self.code.program.adts[*id].default.unwrap_or(0);
                (v, info.parts[v].clone())
            }
            _ => (0, info.parts[0].clone()),
        };
        let out: Eval<Vec<Value>> = types.iter().map(|t| self.default_of(*t, span)).collect();
        Ok(Value::Data(variant as u32, out?.into()))
    }
}

/// What a step of a comparison finds.
enum Walk {
    Order(Option<Ordering>),
    /// The parts decide in order, and then the lengths.
    Parts(Parts, usize, usize),
    /// The values behind two references decide.
    Behind(Value, Value, TypeId),
}

enum Parts {
    Each(TypeId),
    Listed(Vec<TypeId>),
}

impl Parts {
    fn iter(&self, n: usize) -> impl Iterator<Item = (usize, TypeId)> {
        (0..n).map(move |i| match self {
            Parts::Each(ty) => (i, *ty),
            Parts::Listed(tys) => (i, tys[i]),
        })
    }
}

fn order_of(v: &Value) -> Ordering {
    match v {
        Value::Data(0, _) => Ordering::Less,
        Value::Data(1, _) => Ordering::Equal,
        _ => Ordering::Greater,
    }
}

fn low_bits(n: i128, bits: u32) -> u128 {
    let all = n as u128;
    if bits < 128 {
        all & ((1 << bits) - 1)
    } else {
        all
    }
}

fn quote(out: &mut String, s: &str) {
    out.push('"');
    s.chars().for_each(|c| out.push_str(&escape(c, '"')));
    out.push('"');
}

/// A character as a literal writes it (1.8).
fn escape(c: char, quote: char) -> String {
    match c {
        '\n' => "\\n".to_string(),
        '\r' => "\\r".to_string(),
        '\t' => "\\t".to_string(),
        '\0' => "\\0".to_string(),
        '\\' => "\\\\".to_string(),
        c if c == quote => format!("\\{c}"),
        c if c.is_control() => format!("\\u{{{:x}}}", u32::from(c)),
        c => c.to_string(),
    }
}

/// `1.5e3` always has a `.` in its first part.
fn exponent(shortest: &str) -> String {
    match shortest.split_once('e') {
        Some((m, e)) if !m.contains('.') => format!("{m}.0e{e}"),
        _ => shortest.to_string(),
    }
}

/// The text of a float (5.2), from its shortest digits with an exponent.
fn float(shortest: &str) -> String {
    let Some((digits, exp)) = shortest.split_once('e') else {
        return shortest.to_string();
    };
    let exp: i32 = exp.parse().expect("an exponent is a number");
    if !(-4..16).contains(&exp) {
        return exponent(shortest);
    }
    let (sign, digits) = match digits.strip_prefix('-') {
        Some(d) => ("-", d),
        None => ("", digits),
    };
    let digits = digits.replace('.', "");
    if exp < 0 {
        let zeros = "0".repeat((-exp - 1) as usize);
        return format!("{sign}0.{zeros}{digits}");
    }
    let whole = exp as usize + 1;
    if digits.len() <= whole {
        return format!("{sign}{digits}{}.0", "0".repeat(whole - digits.len()));
    }
    format!("{sign}{}.{}", &digits[..whole], &digits[whole..])
}

fn float_with(x: f64, shortest: &str, o: &Options) -> String {
    if !x.is_finite() {
        return float(shortest);
    }
    match (o.precision, o.form) {
        (Some(p), Some('e')) => format!("{x:.p$e}"),
        (Some(p), _) => format!("{x:.p$}"),
        (None, Some('e')) => exponent(shortest),
        (None, _) => float(shortest),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_float_shows_its_shortest_digits_with_a_point() {
        let shown = |x: f64| float(&format!("{x:e}"));
        for (x, want) in [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (3.0, "3.0"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1234.5, "1234.5"),
            (0.0001, "0.0001"),
            (0.00001, "1.0e-5"),
            (1e15, "1000000000000000.0"),
            (1e16, "1.0e16"),
            (1e20, "1.0e20"),
            (-2.5e-7, "-2.5e-7"),
            (f64::INFINITY, "inf"),
            (f64::NAN, "NaN"),
        ] {
            assert_eq!(shown(x), want);
        }
    }

    #[test]
    fn a_character_is_escaped_as_a_literal_writes_it() {
        let mut out = String::new();
        quote(&mut out, "a\"b'\n\u{1}");
        assert_eq!(out, "\"a\\\"b'\\n\\u{1}\"");
        assert_eq!(escape('\'', '\''), "\\'");
    }
}
