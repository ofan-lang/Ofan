//! The functions of the library that the machine supplies.
//!
//! In the library their body is `{ todo() }`. Each one is found by the name that a message
//! gives it (`Vec::push`), and a program that reaches one that is missing does not start.

use std::cmp::Ordering;
use std::io;
use std::rc::Rc;

use crate::code::{Op, TypeId};
use crate::diag::Span;
use crate::program::IntTy;
use crate::run::*;

/// A call: the arguments, the type arguments, the place, and the integer type that a
/// function of a number belongs to.
struct Call<'c> {
    args: Vec<Value>,
    types: &'c [TypeId],
    span: Span,
    int: IntTy,
}

#[derive(Clone, Copy, Debug)]
pub struct Native {
    run: fn(&mut Machine<'_, '_>, Call<'_>) -> Eval,
    int: IntTy,
    /// Whether it works on numbers, which it gets by value.
    number: bool,
}

impl Native {
    pub fn call(
        self,
        m: &mut Machine<'_, '_>,
        mut args: Vec<Value>,
        types: &[TypeId],
        span: Span,
    ) -> Eval {
        if self.number
            && let Some(Value::Ref(p)) = args.first()
        {
            args[0] = m.get(p, span)?.clone();
        }
        let call = Call {
            args,
            types,
            span,
            int: self.int,
        };
        (self.run)(m, call)
    }
}

/// The function with this name.
pub fn find(name: &str) -> Option<Native> {
    let (owner, method) = name.rsplit_once("::").unwrap_or(("", name));
    let int = IntTy::from_name(owner);
    let run: Run = match owner {
        _ if int.is_some() => number(method)?,
        "f32" if method == "parse" => |_, c| Ok(parsed(c.args[0].str(), Value::F32)),
        "f64" if method == "parse" => |_, c| Ok(parsed(c.args[0].str(), Value::F64)),
        "f32" | "f64" => float(method)?,
        "[T]" | "Vec" | "[N of T]" => list(method)?,
        "String" | "str" => string(method)?,
        _ => other(name)?,
    };
    Some(Native {
        run,
        int: int.unwrap_or(IntTy::I32),
        number: int.is_some() || matches!(owner, "f32" | "f64"),
    })
}

type Run = fn(&mut Machine<'_, '_>, Call<'_>) -> Eval;

impl Call<'_> {
    /// The place behind an argument that is a reference to a value with a size.
    fn place(&self, i: usize) -> &Ptr {
        match &self.args[i] {
            Value::Ref(p) => p,
            v => unreachable!("a reference, not {v:?}"),
        }
    }

    fn view(&self, i: usize) -> &Rc<View> {
        match &self.args[i] {
            Value::Slice(v) => v,
            v => unreachable!("a slice, not {v:?}"),
        }
    }

    fn index(&self, i: usize) -> usize {
        usize::try_from(self.args[i].int()).expect("a `usize` fits")
    }

    /// The last argument, by value.
    fn last(&mut self) -> Value {
        self.args.pop().expect("the argument is there")
    }

    /// The `Vec` behind the receiver.
    fn vec<'m>(&self, m: &'m mut Machine<'_, '_>) -> Eval<&'m mut Vec<Value>> {
        match m.get_mut(self.place(0), self.span)? {
            Value::Vec(v) => Ok(v),
            Value::Gone => Err(Flow::Gap(self.span)),
            v => unreachable!("a `Vec`, not {v:?}"),
        }
    }

    /// The `String` behind the receiver.
    fn string<'m>(&self, m: &'m mut Machine<'_, '_>) -> Eval<&'m mut String> {
        match m.get_mut(self.place(0), self.span)? {
            Value::Owned(s) => Ok(Rc::make_mut(s)),
            Value::Gone => Err(Flow::Gap(self.span)),
            v => unreachable!("a `String`, not {v:?}"),
        }
    }

    /// A part of the text of the first argument, as a `&str`.
    fn part(&self, part: &str) -> Value {
        let Value::Str(s, ..) = &self.args[0] else {
            unreachable!("a `str`")
        };
        let lo = part.as_ptr() as usize - s.as_ptr() as usize;
        Value::Str(s.clone(), lo, lo + part.len())
    }

    /// The fields of the struct behind the receiver.
    fn fields<'m>(&self, m: &'m mut Machine<'_, '_>) -> Eval<&'m mut [Value]> {
        match m.get_mut(self.place(0), self.span)? {
            Value::Data(_, fields) => Ok(fields),
            Value::Gone => Err(Flow::Gap(self.span)),
            v => unreachable!("a struct, not {v:?}"),
        }
    }
}

// ---- lists ----

fn list(method: &str) -> Option<Run> {
    Some(match method {
        "new" | "with_capacity" => |_, _| Ok(Value::Vec(Vec::new())),
        "push" => |m, mut c| {
            let v = c.last();
            c.vec(m)?.push(v);
            Ok(Value::Void)
        },
        "pop" => |m, c| Ok(c.vec(m)?.pop().map_or_else(none, some)),
        "insert" => |m, mut c| {
            let v = c.last();
            let (at, len) = (c.index(1), c.vec(m)?.len());
            if at > len {
                return m.fail(
                    c.span,
                    format!("cannot insert at {at}: the length is {len}"),
                );
            }
            c.vec(m)?.insert(at, v);
            Ok(Value::Void)
        },
        "remove" => |m, c| {
            let (at, len) = (c.index(1), c.vec(m)?.len());
            if at >= len {
                return m.fail(
                    c.span,
                    format!("cannot remove index {at}: the length is {len}"),
                );
            }
            Ok(c.vec(m)?.remove(at))
        },
        "clear" => |m, c| cut(m, &c, 0),
        "truncate" => |m, c| {
            let n = c.index(1);
            cut(m, &c, n)
        },
        "iterate" => |_, mut c| {
            // An array gives its elements from the end of a reversed list.
            let Value::Data(_, items) = c.last() else {
                unreachable!("an array")
            };
            let items = items.into_iter().rev().collect();
            Ok(Value::Data(0, Box::new([Value::Vec(items)])))
        },
        "len" => |_, c| Ok(Value::Int(c.view(0).len as i128)),
        "get" | "get_mut" => |_, c| {
            let (v, at) = (c.view(0), c.index(1));
            Ok(if at < v.len {
                some(item(v, at))
            } else {
                none()
            })
        },
        "iter" | "iter_mut" => |_, mut c| Ok(Value::Data(0, Box::new([c.last()]))),
        "reverse" => |m, c| {
            m.view_mut(c.view(0), c.span)?.reverse();
            Ok(Value::Void)
        },
        "swap" => |m, c| {
            let (a, b, len) = (c.index(1), c.index(2), c.view(0).len);
            if a >= len || b >= len {
                return m.fail(
                    c.span,
                    format!("cannot swap {a} and {b}: the length is {len}"),
                );
            }
            m.view_mut(c.view(0), c.span)?.swap(a, b);
            Ok(Value::Void)
        },
        "sort" => |m, c| {
            let view = c.view(0).clone();
            let order = sorted(m, &view, (0..view.len).collect(), c.types[0], c.span)?;
            let list = m.view_mut(&view, c.span)?;
            let mut old: Vec<Value> = list
                .iter_mut()
                .map(|v| std::mem::replace(v, Value::Gone))
                .collect();
            for (to, from) in order.into_iter().enumerate() {
                list[to] = std::mem::replace(&mut old[from], Value::Gone);
            }
            Ok(Value::Void)
        },
        _ => return None,
    })
}

/// A reference to an element of a slice.
fn item(v: &View, at: usize) -> Value {
    Value::Ref(v.list.part(v.at + at))
}

/// Drops the elements from `n` on, in order.
fn cut(m: &mut Machine<'_, '_>, c: &Call<'_>, n: usize) -> Eval {
    let v = c.vec(m)?;
    let rest = v.split_off(n.min(v.len()));
    for v in rest {
        m.drop_value(v, c.types[0])?;
    }
    Ok(Value::Void)
}

/// Sorts the positions of a slice by their elements. Equal elements keep their order.
fn sorted(
    m: &mut Machine<'_, '_>,
    v: &View,
    at: Vec<usize>,
    ty: TypeId,
    span: Span,
) -> Eval<Vec<usize>> {
    if at.len() < 2 {
        return Ok(at);
    }
    let (left, right) = at.split_at(at.len() / 2);
    let left = sorted(m, v, left.to_vec(), ty, span)?;
    let right = sorted(m, v, right.to_vec(), ty, span)?;
    let mut out = Vec::with_capacity(at.len());
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        let (a, b) = (item(v, right[j]), item(v, left[i]));
        if m.order(Op::Ord, &a, &b, ty, ty, span)? == Some(Ordering::Less) {
            out.push(right[j]);
            j += 1;
        } else {
            out.push(left[i]);
            i += 1;
        }
    }
    out.extend_from_slice(&left[i..]);
    out.extend_from_slice(&right[j..]);
    Ok(out)
}

// ---- text ----

fn string(method: &str) -> Option<Run> {
    Some(match method {
        "new" => |_, _| Ok(text(String::new())),
        "push" => |m, c| {
            let Value::Char(x) = c.args[1] else {
                unreachable!("a `char`")
            };
            c.string(m)?.push(x);
            Ok(Value::Void)
        },
        "push_str" => |m, c| {
            c.string(m)?.push_str(c.args[1].str());
            Ok(Value::Void)
        },
        "clear" => |m, c| {
            c.string(m)?.clear();
            Ok(Value::Void)
        },
        "as_str" => |m, c| match m.get(c.place(0), c.span)? {
            Value::Owned(s) => Ok(whole(s.clone())),
            v => unreachable!("a `String`, not {v:?}"),
        },
        "cmp" => |m, c| {
            let (a, b) = (m.text(&c.args[0], c.span)?, m.text(&c.args[1], c.span)?);
            Ok(ordering(a.cmp(b)))
        },
        "len" => |_, c| Ok(Value::Int(c.args[0].str().len() as i128)),
        "to_string" => |_, c| Ok(text(c.args[0].str().to_string())),
        "to_uppercase" => |_, c| Ok(text(c.args[0].str().to_uppercase())),
        "to_lowercase" => |_, c| Ok(text(c.args[0].str().to_lowercase())),
        "trim_start" => |_, c| Ok(c.part(c.args[0].str().trim_start())),
        "trim_end" => |_, c| Ok(c.part(c.args[0].str().trim_end())),
        "split_whitespace" => |_, c| {
            let parts = c.args[0].str().split_whitespace();
            Ok(into_iter(parts.map(|s| c.part(s)).collect()))
        },
        "lines" => |_, c| {
            let parts = c.args[0].str().lines();
            Ok(into_iter(parts.map(|s| c.part(s)).collect()))
        },
        "pieces" => |_, c| {
            let parts = c.args[0].str().split(c.args[1].str());
            Ok(into_iter(parts.map(|s| c.part(s)).collect()))
        },
        "char_indices" => |_, c| {
            let pair = |(i, x)| Value::Data(0, Box::new([Value::Int(i as i128), Value::Char(x)]));
            Ok(into_iter(
                c.args[0].str().char_indices().map(pair).collect(),
            ))
        },
        "bytes" => |_, c| {
            let bytes = c.args[0].str().bytes();
            Ok(into_iter(
                bytes.map(|b| Value::Int(i128::from(b))).collect(),
            ))
        },
        "position" => |_, c| {
            let at = c.args[0].str().find(c.args[1].str());
            Ok(at.map_or_else(none, |i| some(Value::Int(i as i128))))
        },
        "exchange" => |_, c| {
            let new = c.args[0].str().replace(c.args[1].str(), c.args[2].str());
            Ok(text(new))
        },
        "pop" => |m, c| {
            let last = c.string(m)?.pop();
            Ok(last.map_or_else(none, |x| some(Value::Char(x))))
        },
        "starts" => |_, c| Ok(Value::Bool(c.args[0].str().starts_with(c.args[1].str()))),
        "ends" => |_, c| Ok(Value::Bool(c.args[0].str().ends_with(c.args[1].str()))),
        "chars" => |_, mut c| Ok(Value::Data(0, Box::new([c.last()]))),
        "as_bytes" => |m, c| {
            let Value::Str(s, lo, hi) = &c.args[0] else {
                unreachable!("a `str`")
            };
            let key = Rc::as_ptr(s);
            if !m.bytes.contains_key(&key) {
                let bytes = s.bytes().map(|b| Value::Int(i128::from(b))).collect();
                let list = m.alloc(Value::Vec(bytes));
                m.bytes.insert(key, (s.clone(), list));
            }
            Ok(Value::Slice(Rc::new(View {
                list: m.bytes[&key].1.clone(),
                at: *lo,
                len: hi - lo,
            })))
        },
        _ => return None,
    })
}

// ---- numbers ----

fn number(method: &str) -> Option<Run> {
    /// The value when it fits the type.
    fn checked(c: &Call<'_>, n: Option<i128>) -> Eval {
        Ok(match n {
            Some(n) if c.int.holds(n) => ok(Value::Int(n)),
            _ => err(unit()),
        })
    }
    /// The remainder that is never negative, with its quotient.
    fn euclid(m: &Machine<'_, '_>, c: &Call<'_>) -> Eval<(i128, i128)> {
        let (a, b) = (c.args[0].int(), c.args[1].int());
        if b == 0 {
            m.fail(c.span, format!("`{a}` divided by zero"))?;
        }
        Ok((a.div_euclid(b), a.rem_euclid(b)))
    }
    fn fitted(m: &Machine<'_, '_>, c: &Call<'_>, n: Option<i128>, what: &str) -> Eval {
        match n {
            Some(n) if c.int.holds(n) => Ok(Value::Int(n)),
            _ => m.fail(c.span, format!("`{what}` does not fit `{}`", c.int.name())),
        }
    }
    Some(match method {
        "pow" => |m, c| {
            let (n, e) = (c.args[0].int(), c.args[1].int());
            let power = n.checked_pow(e as u32);
            fitted(m, &c, power, &format!("{n}.pow({e})"))
        },
        "div_euclid" => |m, c| {
            let q = euclid(m, &c)?.0;
            let what = format!("{}.div_euclid({})", c.args[0].int(), c.args[1].int());
            fitted(m, &c, Some(q), &what)
        },
        "rem_euclid" => |m, c| {
            let r = euclid(m, &c)?.1;
            Ok(Value::Int(r))
        },
        "checked_add" => |_, c| checked(&c, Some(c.args[0].int() + c.args[1].int())),
        "checked_sub" => |_, c| checked(&c, Some(c.args[0].int() - c.args[1].int())),
        "checked_mul" => |_, c| checked(&c, c.args[0].int().checked_mul(c.args[1].int())),
        "checked_div" => |_, c| checked(&c, c.args[0].int().checked_div(c.args[1].int())),
        "checked_rem" => |_, c| {
            let (a, b) = (c.args[0].int(), c.args[1].int());
            // `MIN % -1` does not fit, as `MIN / -1`.
            let fits = a.checked_div(b).is_some_and(|q| c.int.holds(q));
            checked(&c, fits.then(|| a % b))
        },
        "try_from" => |_, c| checked(&c, Some(c.args[0].int())),
        "parse" => |_, c| {
            let s = c.args[0].str();
            let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
            let valid = !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
                && (c.int.signed() || !s.starts_with('-'));
            checked(&c, if valid { s.parse().ok() } else { None })
        },
        _ => return None,
    })
}

/// Reads a float. The special values have the words that a float is shown with (5.2).
fn parsed<T: std::str::FromStr>(s: &str, value: fn(T) -> Value) -> Value {
    let special = matches!(s.trim_start_matches(['+', '-']), "inf" | "NaN");
    let plain = |b: u8| b.is_ascii_digit() || b"+-.eE".contains(&b);
    match s.parse() {
        Ok(x) if special || s.bytes().all(plain) => ok(value(x)),
        _ => err(unit()),
    }
}

fn float(method: &str) -> Option<Run> {
    fn one(c: &Call<'_>, narrow: fn(f32) -> f32, wide: fn(f64) -> f64) -> Eval {
        Ok(match &c.args[0] {
            Value::F32(x) => Value::F32(narrow(*x)),
            Value::F64(x) => Value::F64(wide(*x)),
            v => unreachable!("a float, not {v:?}"),
        })
    }
    fn two(c: &Call<'_>, narrow: fn(f32, f32) -> f32, wide: fn(f64, f64) -> f64) -> Eval {
        Ok(match (&c.args[0], &c.args[1]) {
            (Value::F32(x), Value::F32(y)) => Value::F32(narrow(*x, *y)),
            (Value::F64(x), Value::F64(y)) => Value::F64(wide(*x, *y)),
            (x, y) => unreachable!("two floats, not {x:?} and {y:?}"),
        })
    }
    Some(match method {
        "abs" => |_, c| one(&c, f32::abs, f64::abs),
        "sqrt" => |_, c| one(&c, f32::sqrt, f64::sqrt),
        "floor" => |_, c| one(&c, f32::floor, f64::floor),
        "ceil" => |_, c| one(&c, f32::ceil, f64::ceil),
        "round" => |_, c| one(&c, f32::round, f64::round),
        "trunc" => |_, c| one(&c, f32::trunc, f64::trunc),
        "exp" => |_, c| one(&c, f32::exp, f64::exp),
        "ln" => |_, c| one(&c, f32::ln, f64::ln),
        "log10" => |_, c| one(&c, f32::log10, f64::log10),
        "sin" => |_, c| one(&c, f32::sin, f64::sin),
        "cos" => |_, c| one(&c, f32::cos, f64::cos),
        "tan" => |_, c| one(&c, f32::tan, f64::tan),
        "powf" => |_, c| two(&c, f32::powf, f64::powf),
        "powi" => |_, c| {
            let n = c.args[1].int() as i32;
            Ok(match &c.args[0] {
                Value::F32(x) => Value::F32(x.powi(n)),
                Value::F64(x) => Value::F64(x.powi(n)),
                v => unreachable!("a float, not {v:?}"),
            })
        },
        "fmod" => |_, c| two(&c, |x, y| x % y, |x, y| x % y),
        "max" => |_, c| two(&c, f32::max, f64::max),
        "min" => |_, c| two(&c, f32::min, f64::min),
        "mul_add" => |_, c| {
            Ok(match (&c.args[0], &c.args[1], &c.args[2]) {
                (Value::F32(x), Value::F32(y), Value::F32(z)) => Value::F32(x.mul_add(*y, *z)),
                (Value::F64(x), Value::F64(y), Value::F64(z)) => Value::F64(x.mul_add(*y, *z)),
                _ => unreachable!("three floats"),
            })
        },
        _ => return None,
    })
}

// ---- the rest ----

fn other(name: &str) -> Option<Run> {
    Some(match name {
        "Box::new" => |_, mut c| Ok(Value::Boxed(Box::new(c.last()))),
        "T::to_string" => |m, c| {
            let s = m.to_text(Op::Display, &c.args[0], c.types[0], c.span)?;
            Ok(text(s))
        },
        "replace" => |m, mut c| {
            let new = c.last();
            let old = std::mem::replace(m.get_mut(c.place(0), c.span)?, new);
            Ok(old)
        },
        "swap" => |m, c| {
            let a = m.take(c.place(0), c.span)?;
            let b = std::mem::replace(m.get_mut(c.place(1), c.span)?, a);
            *m.get_mut(c.place(0), c.span)? = b;
            Ok(Value::Void)
        },
        "forget" => |_, _| Ok(Value::Void),
        "char::try_from" => |_, c| {
            let n = u32::try_from(c.args[0].int()).ok();
            Ok(match n.and_then(char::from_u32) {
                Some(x) => ok(Value::Char(x)),
                None => err(unit()),
            })
        },
        "Range::next" => |m, c| {
            let f = c.fields(m)?;
            let (n, end) = (f[0].int(), f[1].int());
            if n >= end {
                return Ok(none());
            }
            f[0] = Value::Int(n + 1);
            Ok(some(Value::Int(n)))
        },
        "Range::next_back" => |m, c| {
            let f = c.fields(m)?;
            let (start, n) = (f[0].int(), f[1].int() - 1);
            if n < start {
                return Ok(none());
            }
            f[1] = Value::Int(n);
            Ok(some(Value::Int(n)))
        },
        "RangeInclusive::next" => |m, c| inclusive(c.fields(m)?, 0),
        "RangeInclusive::next_back" => |m, c| inclusive(c.fields(m)?, 1),
        "Iter::next" | "IterMut::next" => |m, c| {
            let Value::Slice(v) = &c.fields(m)?[0] else {
                unreachable!("a slice")
            };
            let v = v.clone();
            if v.len == 0 {
                return Ok(none());
            }
            c.fields(m)?[0] = Value::Slice(Rc::new(View {
                list: v.list.clone(),
                at: v.at + 1,
                len: v.len - 1,
            }));
            Ok(some(item(&v, 0)))
        },
        "Iter::next_back" => |m, c| {
            let Value::Slice(v) = &c.fields(m)?[0] else {
                unreachable!("a slice")
            };
            let v = v.clone();
            if v.len == 0 {
                return Ok(none());
            }
            c.fields(m)?[0] = Value::Slice(Rc::new(View {
                list: v.list.clone(),
                at: v.at,
                len: v.len - 1,
            }));
            Ok(some(item(&v, v.len - 1)))
        },
        "Chars::next" => |m, c| {
            let Value::Str(s, lo, hi) = &mut c.fields(m)?[0] else {
                unreachable!("a `str`")
            };
            Ok(match s[*lo..*hi].chars().next() {
                Some(x) => {
                    *lo += x.len_utf8();
                    some(Value::Char(x))
                }
                None => none(),
            })
        },
        "Chars::next_back" => |m, c| {
            let Value::Str(s, lo, hi) = &mut c.fields(m)?[0] else {
                unreachable!("a `str`")
            };
            Ok(match s[*lo..*hi].chars().next_back() {
                Some(x) => {
                    *hi -= x.len_utf8();
                    some(Value::Char(x))
                }
                None => none(),
            })
        },
        "char::is_whitespace" => |m, c| {
            let Value::Char(x) = m.get(c.place(0), c.span)? else {
                unreachable!("a `char`")
            };
            Ok(Value::Bool(x.is_whitespace()))
        },
        "hasher" => |_, _| {
            Ok(Value::Data(
                0,
                Box::new([Value::Int(0xcbf2_9ce4_8422_2325)]),
            ))
        },
        "mix" => |m, c| {
            let v = c.view(1);
            let mut bytes = Vec::with_capacity(v.len);
            for i in 0..v.len {
                let Value::Ref(p) = item(v, i) else {
                    unreachable!("a reference")
                };
                bytes.push(m.get(&p, c.span)?.int() as u8);
            }
            m.mix(&c.args[0], &bytes, c.span)?;
            Ok(Value::Void)
        },
        "read_line" => |m, c| {
            let mut line = Vec::new();
            let _ = m.out.flush();
            let read = m.input.read_until(b'\n', &mut line);
            if line.pop_if(|b| *b == b'\n').is_some() {
                line.pop_if(|b| *b == b'\r');
            } else if line.is_empty() && read.is_ok() {
                return Ok(none());
            }
            Ok(some(typed(m, &c, read, line)?))
        },
        "read_all" => |m, c| {
            let mut all = Vec::new();
            let _ = m.out.flush();
            let read = m.input.read_to_end(&mut all);
            typed(m, &c, read, all)
        },
        "IntoIter::next" => |m, c| {
            let Value::Vec(items) = &mut c.fields(m)?[0] else {
                unreachable!("a `Vec`")
            };
            Ok(items.pop().map_or_else(none, some))
        },
        "write_out" => |m, c| m.print(c.args[0].str(), c.span),
        "write_err" => |m, c| m.eprint(c.args[0].str(), c.span),
        "fail" => |m, c| m.fail(c.span, c.args[0].str()),
        "exit" => |_, c| Err(Flow::Exit(c.args[0].int() as i32)),
        // The code of a process that `SIGABRT` ended.
        "abort" => |_, _| Err(Flow::Exit(134)),
        _ => return None,
    })
}

/// What the person typed, as a `String`.
fn typed(m: &Machine<'_, '_>, c: &Call<'_>, read: io::Result<usize>, bytes: Vec<u8>) -> Eval {
    match (read, String::from_utf8(bytes)) {
        (Ok(_), Ok(s)) => Ok(text(s)),
        (Err(e), _) => m.fail(c.span, format!("cannot read the input: {e}")),
        (_, Err(_)) => m.fail(c.span, "the input is not valid UTF-8"),
    }
}

/// The iterator that gives these values, which it takes from the end of its list.
fn into_iter(mut items: Vec<Value>) -> Value {
    items.reverse();
    Value::Data(0, Box::new([Value::Vec(items)]))
}

/// The next value of `start..=end` from one of its ends. The range is over once the two
/// ends have met.
fn inclusive(f: &mut [Value], side: usize) -> Eval {
    let (start, end) = (f[0].int(), f[1].int());
    if start > end || matches!(f[2], Value::Bool(true)) {
        return Ok(none());
    }
    let n = f[side].int();
    if start == end {
        f[2] = Value::Bool(true);
    } else {
        f[side] = Value::Int(if side == 0 { n + 1 } else { n - 1 });
    }
    Ok(some(Value::Int(n)))
}

#[cfg(test)]
mod tests {
    use crate::ast;
    use crate::program::Program;

    /// What the library leaves to the machine, the machine has.
    #[test]
    fn no_function_is_missing() {
        let p = Program::collect(&ast::File { items: Vec::new() });
        let names = p.fns.iter().filter(|f| f.is_native()).map(|f| &f.name);
        let missing: Vec<_> = names.filter(|n| super::find(n).is_none()).collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
}
