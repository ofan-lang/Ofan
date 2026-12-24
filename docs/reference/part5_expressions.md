# The Ofan Reference

## Part 5. Expressions

This part describes how Ofan code computes values: expressions and statements, operators, paths, field access and calls, literals of structs and variants, control flow, ranges, patterns and `match`, closures, the `?` operator and format literals. The statements that hold expressions are described in Part 2; the declarations that introduce names are described in Part 3; the types of the values are described in Part 4.

---

## 5.1 Expressions and statements, evaluation order

An expression computes a value, a statement runs for its effect, and every expression is evaluated from left to right.

### Expressions

- Almost every form of code is an expression: literals, paths, operators, calls, field accesses, indexes, blocks, `if`, `match`, loops, closures, `return`, `break`, `continue` and assignment.
- Every expression has one type.
- `void` is the type with one value, also written `void`. A block with no final expression has type `void`.
- `never` is the type of an expression that does not complete: `return`, `break`, `continue`, a `loop` that no `break` leaves, and a call to a function declared `-> never`. A `never` expression may stand where any type is expected.
- A place expression names storage: a variable, a field path, a dereference `*r` or an index `a[i]`. Only a place may stand on the left of `=` (see 5.2).
- The value of a block is its final expression, written without `;` (see 2.1).

### Statements

- A block holds `let` statements, expression statements and `const` items. See 2.1 for how they end and 3.1 for `let`.
- An expression statement whose type is `Checked` is an error, because a failure must not be dropped by accident. The error suggests `?` or a `let`.
- To discard such a result on purpose, write `let _ = expr;`. The `_` binds nothing.
- The rule is shallow: it applies only when the type is directly `Checked`, not `Option<Checked<..>>` or a tuple that holds one.

```ofan
# compiles
fn half(n: i32) -> Checked<i32, String> {
    if n % 2 == 0 { Ok(n / 2) } else { Err(String::from("odd")) }
}

fn main() {
    let _ = half(5);        # the result is discarded on purpose
}
```

```ofan
# error: the `Checked` result of `half` is not used
#   help: propagate it with `?`, or discard it on purpose with `let _ = half(4);`
fn half(n: i32) -> Checked<i32, String> {
    if n % 2 == 0 { Ok(n / 2) } else { Err(String::from("odd")) }
}

fn main() {
    half(4);
}
```

### Heads

- A head is the condition of `if` and `while`, the scrutinee of `match`, the expression after `=` in `if let` and `while let`, and the expression of `for ... in`.
- In a head, a struct or variant literal must be inside parentheses, brackets or braces that the head itself opens. See 2.1.
- A closure without a block body may not stand at the top level of a head (see 5.9).

### Branch types

- `if ... else` and `match` are expressions. All their branches, and all the arms of a `match`, must have the same type, up to regions (see Part 6).
- A branch of type `never` takes any type.
- At a site whose type is known (a typed `let`, an argument, a result), each branch is such a site, so the reference conversions of Part 4 apply in each branch.
- Elsewhere two different types do not join. The error names both types. When a conversion links them, the help writes the type at the `let`. Otherwise the help converts one branch (`a as i64` for numbers).
- An `if` without `else` has type `void`. A branch of it whose type is neither `void` nor `never` is an error that suggests `else`.
- `while` and `for` have type `void`. A `loop` has type `never` when no `break` leaves it, and `void` otherwise (see 5.5).

```ofan
# compiles
fn main() {
    let name = String::from("Ana");
    let short = true;
    let shown: &str = if short { &name } else { "anonymous" };   # each branch is a known site
    let n = if short { 1 } else { return };                      # `never` joins with i32
    print(f"{shown} {n}");
}
```

```ofan
# error: the branches of this `if` have different types: `i32` and `i64`
#   help: convert one branch: `a as i64`
fn main() {
    let a: i32 = 1;
    let b: i64 = 2;
    let flag = true;
    let c = if flag { a } else { b };
}
```

```ofan
# error: this branch has type `i32`, and an `if` without `else` has type `void`
#   help: add an `else` branch
fn main() {
    let ready = true;
    if ready { 5 }
    print("done");
}
```

### Assignment

- `a = b` and `a op= b` are expressions of type `void`.
- An assignment is valid as an expression statement, as the final expression of a block and as a match arm. Anywhere else (an argument, an operand, a condition) it is an error that suggests a statement of its own.
- `if x = 5 { ... }` is an error whose message says that `=` assigns and `==` compares.
- An assignment without `*` to a variable of reference type rebinds the variable and never writes through it. `*r = value` writes through `r`.

### Where a type must be known

Inference works inside one body and goes in both directions: a use after a `let` can fix its type. Some operations need a type known at that point in the body.

- A method call `x.m()`, a field `x.f`, a tuple element `x.0` and an index `x[i]` need the type of `x`. Its outer type is enough: `Vec<_>` is enough to find `push`.
- An operator needs the types of both operands. An operand whose type is still open (a literal, or a variable given only literals so far) takes its type from the other operand.
- A receiver of open literal type takes its default type at that point (`1.max(2)` is `i32::max`). When that causes a type error, the help writes the type at the literal, `(10 as i64).pow(9)`, or at the `let` of the variable, `let mut best: u64 = 0;`.
- At the end of the body, an integer literal that nothing typed is `i32`, and a float literal is `f64`. An integer literal never has a float type: `let x: f64 = 1;` is an error that suggests `1.0`.
- Any other type that is still unknown is an error that suggests an annotation (`let v: Vec<u8> = ...`) or explicit generic arguments (see 5.3).

```ofan
# compiles
fn main() {
    let mut v = Vec::new();    # Vec<_>
    v.push(3);                 # the element type is still open
    let b: u8 = v[0];          # fixes it: Vec<u8>
    print(f"{b}");
}
```

```ofan
# error: the type of `users[0]` is not known at this point
#   help: write the element type: `let users: Vec<User> = Vec::new();`
struct User { age: i32 }

fn main() {
    let users = Vec::new();
    let age = users[0].age;
}
```

### Evaluation order

- Evaluation is left to right, always, with no exceptions: the operands of an operator, the arguments of a call and the fields of a literal in the order written.
- `&&` and `||` evaluate the right side only when it is needed.
- In an assignment, the place on the left is evaluated first (its index and dereference operands). Then the right side is evaluated. Then the old value of the place, if it holds one, is dropped, and the new value is stored.
- In a compound assignment `a op= b`, the place `a` is evaluated once, then `b`, then the old value of `a` is read and `a op b` is stored.
- In a method call, the receiver place is evaluated first and reserved. Then the arguments are evaluated, and then the reservation becomes the borrow of the receiver. The same holds for an operator that calls a trait method of a type that is not a primitive scalar.
- While the arguments run, the reserved place may be read and borrowed with `&`, but not written, moved or borrowed with `&mut`. The error suggests computing the argument into a `let` first. See Part 6.
- While the right side of an assignment or compound assignment runs, the place on the left reserves only what the right side could invalidate. That is each value it indexes and each `Box` it dereferences. So `x *= x` and `self.pos += self.skip_ws()` are valid, and `v[i] = { v.clear(); 1 }` is an error.
- Explicit `&mut` arguments are borrowed from left to right, so `f(&mut v, v.len())` is an error that suggests computing the value first.

```ofan
# compiles
fn trace(n: i32) -> i32 {
    print(f"{n}");
    n
}

fn idx(n: usize) -> usize {
    print(f"index {n}");
    n
}

fn main() {
    let r = trace(1) + trace(2) * trace(3);   # prints 1, 2, 3
    let mut a = [0, 0, 0];
    a[idx(1)] = trace(7);                     # prints "index 1", then 7
    let mut v: Vec<usize> = Vec::new();
    v.push(v.len());                          # the argument only reads `v`
    let mut x = 3;
    x *= x;                                   # 9
    print(f"{r}");
}
```

```ofan
# error: `v[0]` is reserved as the receiver of `push`, and the argument borrows `v` with `&mut`
#   help: `let items = take_all(&mut v); v[0].push(items);`
fn take_all(v: &mut Vec<Vec<i32>>) -> i32 { 0 }

fn main() {
    let mut v: Vec<Vec<i32>> = Vec::new();
    v[0].push(take_all(&mut v));
}
```

---

## 5.2 Operators and precedence

Operators bind in 15 levels, integer overflow fails unless the operator is marked, and every operator on a user type is a trait.

### The table

Levels go from the tightest binding (1) to the loosest (15). This table is the complete list of the operators.

| Level | Operators | Associativity |
| --- | --- | --- |
| 1 | paths, literals, `( )`, blocks, `if`, `match`, `loop`, `while`, `for`, `unsafe { }`, closures with a block body (`fn`, `copy fn`, `move fn`) | none |
| 2 | postfix: `.field`, `.0`, `.m(args)`, a call `f(args)`, an index `a[i]`, `?` | left to right |
| 3 | prefix: `-` `-%` `-\|` `!` `~` `*` `&` `&mut` `&raw const` `&raw mut` `copy` | right to left |
| 4 | `as` | left |
| 5 | `*` `/` `%` `*%` `*\|` | left |
| 6 | `+` `-` `+%` `-%` `+\|` `-\|` | left |
| 7 | `<<` `>>` | left |
| 8 | `&` | left |
| 9 | `^` | left |
| 10 | `\|` | left |
| 11 | `==` `!=` `<` `<=` `>` `>=` | none |
| 12 | `&&` | left |
| 13 | `\|\|` | left |
| 14 | `..` `..=` (and the index and pattern forms `a..`, `..b`, `..=b`, `..`) | none |
| 15 | `=` and every `op=` | none |

- Each suffixed operator (`+%`, `*|` and the others) has the level and the associativity of its base operator.
- The operand of a prefix operator is a postfix expression. So `*r.f` is `*(r.f)`, and `copy grid.cells[i] + 1` is `(copy grid.cells[i]) + 1`.
- `&&` in prefix position is two borrows, not the logical operator.
- `return`, `break` and `continue` take everything to their right as their operand.
- A closure without a block body takes everything to its right except an assignment (see 5.9). `copy fn(` and `move fn(` start a closure, never the prefix `copy`.
- Level 3: `&raw const` and `&raw mut` take raw pointers; they are described in Part 9.
- `as` is described in Part 4. `copy` is described in Part 6. Ranges are described in 5.7.

```ofan
# compiles
fn main() {
    let hi: u16 = 1;
    let lo: u16 = 2;
    let word = hi << 8 | lo;            # a shift inside `|` needs no parentheses
    let sum = 1 + 2 * 3;                # 7
    let ok = 1 + 2 < 4 && !false;       # comparison binds tighter than `&&`
    let n: i32 = 5;
    let b = -n as u8;                   # (-n) as u8: prefix binds tighter than `as`
    let len = "abc".len().max(1);        # postfix operators apply left to right
    print(f"{word} {sum} {ok} {b} {len}");
}
```

### Mixes that need parentheses

Some mixes have a meaning in the table but are errors without parentheses. The error shows how Ofan reads the expression, how languages that read it differently do, and both parenthesized forms.

- A bitwise operator (`&`, `|`, `^`, `<<`, `>>`) with an arithmetic operator (levels 5 and 6), or with a comparison: `x & MASK == 0`, `1 << k - 1`.
- Two bitwise operators of different levels. The exceptions are a shift, or an `&`, used as an operand of `|`: `hi << 8 | lo` and `a & m | b` are valid.
- `&&` with `||`.
- `!` applied to the left operand of a comparison: `!a == b`.
- A comparison, `&&`, `||` or a range used as an operand of `..` or `..=`, and a range used as an operand of any binary operator.
- A cast used as an operand of a binary operator of levels 5 to 11 (`a + b as i64`, `n as i64 < limit`, `x as u32 >> 4`), and `as T` followed directly by `.`, `?` or `[`.
- A prefix `-` written directly before a numeric literal that is followed by a postfix operator: `-1.abs()`.
- A prefix `-` whose operand starts with another prefix `-`: `--x`, `- -x`.
- A chain of the same operator (`a | b | c`, `a + b - c`) needs no parentheses.
- If a later version accepts one of these mixes without parentheses, it keeps the meaning that the table gives it today, so no valid program changes meaning.

```ofan
# error: `&` and `==` together need parentheses
#   Ofan and Go read `(x & MASK) == 0`; C reads `x & (MASK == 0)`
#   help: `(x & MASK) == 0`, or `x & (MASK == 0)`
const MASK: u32 = 0x0F;

fn main() {
    let x: u32 = 32;
    if x & MASK == 0 { print("aligned"); }
}
```

```ofan
# error: `<<` and `-` together need parentheses
#   Ofan, C and Rust read `1 << (k - 1)`; Go and Swift read `(1 << k) - 1`
#   help: `1 << (k - 1)`, or `(1 << k) - 1`
fn main() {
    let k: u32 = 3;
    let n = 1 << k - 1;
}
```

```ofan
# error: `&&` and `||` together need parentheses
#   help: `(a && b) || c`, or `a && (b || c)`
fn main() {
    let a = true;
    let b = false;
    let c = true;
    let ok = a && b || c;
}
```

```ofan
# error: a cast next to `<` needs parentheses
#   Ofan reads `(n as i64) < limit`; after `as`, `<` could also start generic arguments
#   help: `(n as i64) < limit`
fn main() {
    let n: i32 = 3;
    let limit: i64 = 10;
    if n as i64 < limit { print("small"); }
}
```

```ofan
# error: a cast next to `+` needs parentheses
#   Ofan and Rust read `sum + (extra as i64)`; Swift reads `(sum + extra) as i64`
#   help: `sum + (extra as i64)`, or `(sum + extra) as i64`
fn main() {
    let sum: i64 = 1;
    let extra: i32 = 2;
    let total = sum + extra as i64;
}
```

```ofan
# error: `.abs()` binds before the `-`
#   help: `(-1).abs()` for 1, or `-(1.abs())` for -1
fn main() {
    let v = -1.abs();
}
```

```ofan
# error: `--n` is two negations, not a decrement
#   help: `n -= 1;` to decrement, or `-(-n)` for a double negation
fn main() {
    let mut n = 3;
    while n > 0 { --n; }
}
```

### Operators that do not chain

- Operators of levels 11, 14 and 15 do not chain.
- `a == b == c` is an error: comparisons do not chain. The help is `a == b && b == c`. `a < b < c` is the same error.
- `a..b..c` is an error: a range takes two bounds.
- `a = b = c` and `a += b += c` are errors: an assignment has type `void` and does not chain. The help is `b = c; a = b;`.
- The left side of an assignment is a place: a variable, a field path, a dereference, or an index. An index assigns through `IndexMut`.

```ofan
# error: comparisons do not chain
#   help: `a < b && b < c`
fn main() {
    let a = 1;
    let b = 2;
    let c = 3;
    let ok = a < b < c;
}
```

### Forms from other languages

Each of these is an error that names the Ofan form.

| Written | Help |
| --- | --- |
| `x ** y` (when `*y` is not valid) | Ofan has no power operator: `x.pow(y)` or `x.powf(y)` |
| `>>>` | `(x as u32) >> n`, or `x.shr_logical(n)` in generic code |
| `&^` | `a & ~b` |
| unary `^x` | `~x` |
| `++x`, `x++`, `x--` | `x += 1` or `x -= 1` |
| `a if c else b` | `if c { a } else { b }` |
| `c ? a : b` | `if c { a } else { b }` |
| `a ?: b` | `a.unwrap_or(b)` |

- `x ^ y` with two decimal integer literals (`2 ^ 10`) is a warning: `^` is exclusive or, and a power is written `2.pow(10)`.
- There is no operator for a fallback. A fallback for an `Option` is `opt.unwrap_or(v)`, or `opt.unwrap_or_else(fn() { ... })` when it must be computed only when needed.

```ofan
# error: Ofan has no `c ? x : y`; `if` is an expression
#   help: `if a > b { a } else { b }`
fn main() {
    let a = 1;
    let b = 2;
    let m = a > b ? a : b;
}
```

### Arithmetic and overflow

- The operators `+`, `-`, `*`, `/` and `%` work on integers; `+`, `-`, `*` and `/` also work on floats.
- Both operands of an arithmetic, bitwise or comparison operator have the same type. There are no implicit conversions between numeric types. The error suggests widening the narrower operand with `as` or a library conversion.
- The exception is the right operand of `<<` and `>>`, which may be any integer type.
- `bool` and `char` take part in no arithmetic.
- A plain `+`, `-` or `*` on integers fails when the result does not fit its type. See Part 7.
- The suffix of an operator selects what happens instead: `%` wraps modulo 2^N, and `|` saturates at the bounds of the type.
- Binary forms: `+% -% *%` (wrap) and `+| -| *|` (saturate). Unary forms: `-` (fails on the minimum), `-%` (the minimum stays the minimum) and `-|` (the minimum gives the maximum).
- A suffixed operator is one token. No space may stand inside it.
- On floats a suffixed operator is an error that suggests the plain one.
- `-` and `-|` are valid only on signed types. `-%` is valid on every integer type.
- A constant integer expression that overflows with a plain operator is a compile error.
- A literal that does not fit its type is an error even with a saturating operator.
- No build mode or flag changes any of this. `/`, `%`, shifts, `pow` and `abs` have no suffixed forms; the other variants (`wrapping_div`, `rotate_left`, `checked_add`) are library functions (see Part 10).

```ofan
# compiles
fn wrap(a: u8, b: u8) -> u8 { a +% b }       # 250 +% 10 is 4
fn clamp(a: u8, b: u8) -> u8 { a +| b }      # 250 +| 10 is 255

fn main() {
    print(f"{wrap(250, 10)} {clamp(250, 10)}");
}
```

```ofan
# panics
fn add(a: u8, b: u8) -> u8 { a + b }

fn main() {
    let r = add(250, 10);
}
```

```ofan
# error: `200 + 100` does not fit `u8`
#   help: `200 +% 100` wraps, `200 +| 100` saturates
const TOTAL: u8 = 200 + 100;
```

```ofan
# error: `i32` and `i64` are different types
#   help: widen the narrower operand: `i64::from(a) + b`, or `(a as i64) + b`
fn main() {
    let a: i32 = 1;
    let b: i64 = 2;
    let c = a + b;
}
```

### Integer semantics

- Integers are two's complement.
- `/` rounds toward zero. `%` has the sign of the dividend. So `a == (a / b) * b + a % b` always holds: `-7 / 2` is `-3` and `-7 % 2` is `-1`.
- Euclidean division and remainder are the library functions `div_euclid` and `rem_euclid`.
- A divisor of zero, `MIN / -1` and `MIN % -1` are failures (see Part 7).
- `>>` on a signed type is arithmetic: it copies the sign bit. On an unsigned type it is logical. `<<` is the same for both.
- A logical shift of a signed value is written through its unsigned type: `(x as u32) >> n`. Generic code converts through `CastFrom` (see Part 10).
- The shift amount is typed by itself. An open literal amount takes its default type (`i32`), never the type of the left operand.
- A constant amount that is negative, or not less than the width of the left operand, is a compile error that names the width. Its help widens the left operand first: `(hi as u16) << 8`. A non-constant amount that is out of range is a failure.
- `!` is for `bool` and for types that implement `Not`. Integers do not, so `!x` on an integer is an error. Its help gives both meanings: `x == 0` and `~x`.
- `~` is for integers and types that implement `BitNot`. `~b` on a `bool` is an error that suggests `!b`.
- `&`, `|` and `^` are for integers and types that implement their traits. On `bool` they are an error that suggests `&&`, `||` or `!=`.
- `i128` and `u128` are reserved names and are not part of v1.

```ofan
# compiles
fn main() {
    let q = -7 / 2;                 # -3: rounds toward zero
    let r = -7 % 2;                 # -1: the sign of the dividend
    let e = (-7).rem_euclid(2);     # 1
    let s: i8 = -128;
    let a = s >> 1;                 # -64: arithmetic shift
    let l = (s as u8) >> 1;         # 64: logical shift
    print(f"{q} {r} {e} {a} {l}");
}
```

```ofan
# error: `hi` is a `u8`, and a shift of 8 or more does not fit its 8 bits
#   help: widen first: `(hi as u16) << 8`
fn main() {
    let hi: u8 = 1;
    let w = hi << 8;
}
```

```ofan
# error: `!` is the logical not of a `bool`; `mask` is a `u32`
#   help: `mask == 0` tests for zero; `~mask` flips the bits
fn main() {
    let mask: u32 = 5;
    let m = !mask;
}
```

### Float semantics

- `f32` and `f64` are IEEE 754 binary32 and binary64.
- `+`, `-`, `*`, `/`, `sqrt` and the conversions of `as` give the correctly rounded result (to nearest, ties to even), in the type of the operands.
- No build mode, flag or target changes a result, except which NaN is produced. There is no wider intermediate precision, no fusing of `a * b + c`, no reordering and no fast-math mode.
- `a.mul_add(b, c)` is the explicit fused multiply-add.
- Constant expressions give the same results as the same operations at run time.
- Division by zero, overflow and invalid operations give infinities and NaN. They never fail.
- Floats have no `%` operator. `a % b` on floats is an error that suggests `a.fmod(b)`, the truncated remainder with the sign of the dividend: `(-7.5).fmod(2.0)` is `-1.5`.
- `-0.0` is negative zero, and `-0.0 == 0.0` is true. Subnormal numbers are kept.
- Which NaN an operation produces is unspecified, except that `-x`, `abs` and `copysign` change only the sign bit, and `to_bits` and `from_bits` keep every bit.
- A float literal is rounded to the nearest value of its type. A literal that rounds to infinity, or that is not zero but rounds to zero, is a compile error that names the range of the type.
- The math functions (`sin`, `cos`, `exp`, `ln`, `powf` and others) are methods of `f32` and `f64`. They are the same code on every target, so one compiler version gives the same results everywhere, except which NaN is produced.
- `Display` of a float prints the shortest decimal text that reads back as the same value, always with a `.`. It uses an exponent when the decimal exponent is below -4 or at least 16, in the literal form `1.0e20`. `-0.0` prints `-0.0`, and the special values print `NaN`, `inf` and `-inf`. The printed text of a finite value is a valid literal of the same value.
- Parsing a float from text is correctly rounded.

```ofan
# compiles
fn main() {
    let a = 0.1;
    let b = 0.2;
    let y = a * b + 1.0;             # two roundings, never fused
    let z = a.mul_add(b, 1.0);       # one rounding, written
    print(0.1 + 0.2);                # 0.30000000000000004
    print(84.0);                     # 84.0
    print(f"{y} {z}");
}
```

```ofan
# error: floats have no `%` operator
#   help: `(-7.5).fmod(2.0)` is the remainder with the sign of the dividend (-1.5)
fn main() {
    let r = -7.5 % 2.0;
}
```

```ofan
# error: `1.0e-50` is not zero but rounds to zero in `f32` (smallest positive value about 1.4e-45)
#   help: write `0.0`, or use `f64`
fn main() {
    let tiny: f32 = 1.0e-50;
}
```

### Comparison

- `==`, `!=`, `<`, `<=`, `>` and `>=` give a `bool`. `==` and `!=` use `Equal`; the other four use `Compare`.
- `Compare` gives an `Option<Ordering>`. `a < b` is true exactly when it is `Some(Ordering::Less)`. `None` makes all four false.
- Integers, `bool`, `char` and `str` have all three traits `Equal`, `Compare` and `Ord`. Floats have `Equal` and `Compare` with IEEE 754 rules: NaN is unequal to everything, itself included, and is unordered. Floats have no `Ord`.
- Mixed types go through the right-hand parameter of the trait, so `String == str` works.
- A comparison removes every `&` and `&mut` from the type of each operand, then compares what is left. Nothing is copied or moved. So `x > 10` with `x: &&i32` compares the `i32` values.
- A literal operand takes its type from the impls on the other side. Both operand types must be known at that point.
- When no impl exists, the error names both types and gives a conversion, such as `name.as_str() == other` or `*x`.
- Arithmetic and bitwise operators remove no reference. `n + 1` with `n: &i32` is an error that suggests `*n`.
- An impl of `Equal` or `Compare` whose right-hand type is a reference, on a type that is not a reference, is an error, because no operator can select it.
- Raw pointers are not references. Comparing two raw pointers compares their addresses. A raw pointer compared with a reference is an error whose help casts the reference.
- `&a == &b` and `a == b` mean the same comparison. To compare addresses of references, use `core::ptr::eq` (see Part 10).

```ofan
# compiles
fn count_big(nums: &[i32]) -> usize {
    nums.iter().filter(fn(x) x > 10).count()          # x: &&i32; compares the values
}

fn has_ana(names: &[&str]) -> bool {
    names.iter().any(fn(n) n == "ana")                # n: &&str
}

fn main() {
    let name = String::from("quit");
    if name == "quit" { print("bye"); }              # String == str
    let nan = 0.0 / 0.0;
    print(nan == nan);                               # false
}
```

```ofan
# error: `x` is a `&&i32`; `%` needs the value
#   help: `**x % 2 == 0`
fn count_even(nums: &[i32]) -> usize {
    nums.iter().filter(fn(x) x % 2 == 0).count()
}
```

### Logical operators

- `&&` and `||` take `bool` operands and give a `bool`. The right side is evaluated only when needed.
- `!` takes a `bool`.
- There are no `&&=` and `||=` operators.
- They cannot be overloaded.

### Compound assignment

- Every binary arithmetic and bitwise operator has a compound form: `+= -= *= /= %= &= |= ^= <<= >>=`, and the suffixed forms (`+%=`, `-|=` and the others).
- `a op= b` evaluates the place `a` once, then `b`, then reads the old value of `a` and stores `a op b`.
- On a type that is not a primitive scalar, `a` is reserved while `b` is evaluated.
- A type may implement the optional in-place traits (`AddAssign` and the others), and then `a op= b` calls them. Both paths must give the same result.
- `a += a` through an in-place trait is a conflict, because the receiver and the operand borrow `a` together. The error suggests `a = a + a`. Integers and floats are not affected.

```ofan
# compiles
fn main() {
    let mut flags: u32 = 0;
    flags |= 4;
    flags <<= 1;
    let mut h: u32 = 7;
    h ^= flags;
    let mut n: u8 = 250;
    n +|= 10;                    # saturates at 255
    print(f"{flags} {h} {n}");
}
```

### Operators are traits

Operators borrow their operands and never consume them. A user type gets an operator by implementing the trait in this table.

| Operator | Trait | Method |
| --- | --- | --- |
| `+` `-` `*` `/` `%` | `Add` `Sub` `Mul` `Div` `Rem` | `add` and the like, `fn add(self, rhs: &Rhs) -> Self::Output` |
| `&` `\|` `^` `<<` `>>` | `BitAnd` `BitOr` `BitXor` `Shl` `Shr` | the same shape |
| unary `-` | `Neg` | `fn neg(self) -> Self::Output` |
| `!` | `Not` | the same shape |
| `~` | `BitNot` | `fn bit_not(self) -> Self::Output` |
| `==` `!=` | `Equal<Rhs>` | `fn equal(self, other: &Rhs) -> bool` |
| `<` `<=` `>` `>=` | `Compare<Rhs>` | `fn compare(self, other: &Rhs) -> Option<Ordering>` |
| `+%` `-%` `*%`, `+\|` `-\|` `*\|` | `Wrapping`, `Saturating` | see Part 10 |
| unary `-%`, `-\|` | `WrappingNeg`, `SaturatingNeg` | see Part 10 |
| `a[i]` | `Index<I>`, `IndexMut<I>` | `fn index(self, i: I) -> &Self::Output`; in `IndexMut`, `mut self` and `&mut Self::Output` |
| `+=` and the other compound forms | `AddAssign` and the like (optional) | `fn add_assign(mut self, rhs: &Rhs)` |

- `a + b` calls `Add::add` and leaves `a` and `b` valid.
- Applying an arithmetic operator to a reference (`&a + &b`) is an error that suggests `a + b`.
- The right operand of type `&U`, where `U` has no size (`str`, `[T]`), is passed as that reference. The left operand is never a reference.
- `a[i]` at an array or a slice is built in: the index may be of any integer type, and an index out of range fails. At any other type it calls `Index` or `IndexMut`. It is `IndexMut` when the element, or a place inside it, needs mutable access: `a[i] = v`, `a[i] op= v`, `a[i].f = v`, `&mut a[i]` or a `mut self` method on it. Otherwise it is `Index`.
- When a literal operand could take the type of more than one impl (`v * 2.0` with `Mul<f32>` and `Mul<f64>`), the error lists the impls and asks for the type. With one impl the literal takes its type. With none it has its default type.
- The integer types implement the arithmetic, bitwise and shift traits, `Wrapping`, `Saturating`, `WrappingNeg`, `BitNot`, `Equal`, `Compare` and `Ord`. `Neg` and `SaturatingNeg` are only on signed types. No integer type implements `Not`.
- The float types implement `Add`, `Sub`, `Mul`, `Div`, `Neg`, `Equal` and `Compare`. `bool` implements `Not`.
- Not overloadable: `&&`, `||`, `=`, `as`, `?`, `..` and `.`.

```ofan
# compiles
use std::ops::Add;

struct Vec2 { x: f32, y: f32 }

impl Add on Vec2 with Output = Vec2 {
    fn add(self, rhs: &Vec2) -> Vec2 {
        Vec2 { x = self.x + rhs.x, y = self.y + rhs.y }
    }
}

fn main() {
    let a = Vec2 { x = 1.0, y = 2.0 };
    let b = Vec2 { x = 3.0, y = 4.0 };
    let c = a + b;                  # `a` and `b` stay valid
    print(f"{c.x} {a.x} {b.x}");
}
```

```ofan
# error: `2.0` could be `f32` or `f64`: `Vec2` implements `Mul<f32>` and `Mul<f64>`
#   help: `let k: f32 = 2.0;` and `v * k`, or `v * (2.0 as f32)`
use std::ops::Mul;

struct Vec2 { x: f32, y: f32 }

impl Mul<f32> on Vec2 with Output = Vec2 {
    fn mul(self, k: &f32) -> Vec2 { Vec2 { x = self.x * *k, y = self.y * *k } }
}

impl Mul<f64> on Vec2 with Output = Vec2 {
    fn mul(self, k: &f64) -> Vec2 { Vec2 { x = self.x * (*k as f32), y = self.y * (*k as f32) } }
}

fn main() {
    let v = Vec2 { x = 1.0, y = 2.0 };
    let w = v * 2.0;
}
```

---

## 5.3 Paths, field access and method calls

`::` names items, `.` reaches into values, and a call may carry generic arguments written `::<T>`.

### Paths

```ebnf
path          = segment , { "::" , segment } ;
segment       = name , [ "::" , "<" , generic-args , ">" ] ;
generic-args  = generic-arg , { "," , generic-arg } ;
```

- `::` names items of modules and types: enum variants, associated functions and constants. `Direction::South`, `Point::new(0.0, 0.0)`, `std::io::read_line()`.
- `.` accesses fields and calls methods on values: `shape.area()`, `p.x`.
- Reading a variable, a field, a `const` or a `static` runs no code of the program. A computed value is a call, with its parentheses: `v.len()`. An index or an operator on a user type does call the trait of that type.
- The two never overlap. `.` on a type or module name, and `::` on a value, is an error with a suggestion.
- Whether a name is uppercase or lowercase plays no role in name resolution.
- `X::Name`, where `X` is a type parameter, `Self` or a projection, names an associated type. Chains such as `Self::Item::Output` are valid.
- A path with a single segment is looked up in scope (see 2.3).

```ofan
# compiles
enum Direction { North, South }

struct Point { x: f64, y: f64 }

impl Point {
    fn new(x: f64, y: f64) -> Point { Point { x, y } }
    fn norm1(self) -> f64 { self.x + self.y }
}

fn main() {
    let d = Direction::South;                 # `::` names a variant
    let p = Point::new(1.0, 2.0);             # `::` names an associated function
    let n = p.norm1();                        # `.` calls a method on a value
    print(n);
}
```

```ofan
# error: `Point` is a type, and a path through a type is written with `::`
#   help: `Point::new(1.0, 2.0)`
struct Point { x: f64, y: f64 }
impl Point { fn new(x: f64, y: f64) -> Point { Point { x, y } } }

fn main() {
    let p = Point.new(1.0, 2.0);
}
```

### Field access

- `x.f` reads the field `f` of the value `x`. `x` may be a value or a reference to one, at any depth; the lookup is the one of method calls (see Part 6).
- `t.0`, `t.1`, ... access an element of a tuple by position. The index is a decimal number written directly after the `.`, and it is checked at compile time.
- After a `.`, digits are read as an index and not as a number, so `t.0.1` is the second element of the first element.
- Reading a field of a `Copy` type copies it.
- A field whose type is not `Copy`, used by value, is moved, and the rest of the value stays usable. See Part 6.
- A field cannot be moved out from behind `&`, `&mut`, a raw pointer, an index or a `static`. The error names that step and suggests `clone`, a borrow, or the library functions `replace` and `take`.
- Assigning to a field through `&` is an error that suggests `&mut`. Assigning needs a place that is owned or reached through `&mut`.
- Which fields a module may name is described in 2.4.

```ofan
# compiles
struct Person { name: String, age: i32 }

fn main() {
    let p = Person { name = String::from("ana"), age = 30 };
    let t = ((1, 2), 3);
    let inner = t.0.1;             # 2: the second element of the first element
    let a = p.age;                 # copies
    let n = p.name;                # moves `p.name`; `p.age` stays usable
    print(f"{inner} {a} {p.age}");
}
```

```ofan
# error: cannot move `r.name` out from behind `&mut`
#   help: `r.name.clone()`, or `replace(&mut r.name, new_value)`
struct Person { name: String, age: i32 }

fn into_name(r: &mut Person) -> String { r.name }
```

```ofan
# error: `(i32, i32)` has 2 elements, and index 2 is out of range
fn main() {
    let pair = (1, 2);
    let z = pair.2;
}
```

### Calls

- A call is `f(args)`. The arguments are evaluated from left to right (see 5.1).
- A call is checked against the signature of the callee only. Each body is checked on its own.
- What looks like a function is a function. A function of the library follows the same rules as a function of the program: its signature can be written in Ofan, and nothing outside the signature changes how its arguments are passed. The compiler may supply its body, as for `size_of::<T>()`.
- A form whose operands follow other rules has its own syntax: an operator, a format literal, `if`, `match`.
- A few library functions have a rule that the signature does not show. The list is closed. `include_bytes` and `include_str` take only a string literal. `package_version` and `package_name` depend on the calling package. The ordering arguments of atomics and fences are constant expressions. The argument of `Box::new` and of a variant constructor gets the expected type first (see Part 4). Some functions may be called in more places of a constant expression than others (see Part 8).
- A function name is a value, and its type is a function type (see 5.9).
- A parameter that the function modifies through is declared `&mut T`, and the call writes `&mut x`. The variable must be declared `mut`.
- At a site whose type is known, an argument of type `&mut T` that is a place is reborrowed, not moved. See Part 6.
- A reference converts to the expected reference type at such sites from a closed table (`&String` to `&str`, `&Vec<T>` to `&[T]`, `&mut T` to `&T`, and a few more). See Part 4.

```ofan
# compiles
fn greet(name: &str) { print(f"hello {name}"); }
fn bump(n: &mut i32) { *n += 1; }

fn main() {
    let owned = String::from("ana");
    greet(&owned);                 # &String converts to &str at an argument
    let mut count = 0;
    bump(&mut count);              # the call writes `&mut`
    bump(&mut count);
    print(f"{count}");
}
```

### Method calls

- `x.m(args)` calls the method `m` on `x`. The compiler removes every `&` and `&mut` from the type of `x`, then looks for `m` in that type and in what it dereferences to. The details are in Part 6.
- Only functions with a receiver (`self`, `mut self`, `move self`) are found by `x.m(args)`. An associated function such as `Parse::parse`, `From::from` or `Default::default` is reached by path only.
- `x.f(args)` is always a method call. A callable field is called as `(x.f)(args)`.
- A method whose receiver is inferred is not a value. Naming it without a call (`items.iter().map(Item::label)`) is an error that suggests a closure, `fn(i) i.label()`. See 6.3.
- The receiver place is evaluated first and reserved while the arguments run (see 5.1). So `v.push(v.len())` is valid.

```ofan
# compiles
fn main() {
    let mut v: Vec<usize> = Vec::new();
    v.push(v.len());              # the argument reads `v`, which is reserved for `push`
    v.push(v.len());
    print(f"{v.len()}");
}
```

### Explicit generic arguments

- `::<args>` supplies generic arguments explicitly: `parse::<i64>(line)`, `Vec::<u8>::new()`, `.collect::<Vec<_>>()`.
- Any segment of a path in an expression may carry it.
- On a type, trait or enum segment, the arguments are that item's type and length parameters, in declaration order: `Vec::<u8>::new()`.
- On the last segment, which names a function or method, they are that function's own type and length parameters: `zeros::<16>()`.
- A struct or variant literal may carry them: `Pair::<i32> { a = 1, b = 2 }`.
- Every parameter of the segment is given. `_` stands for one that the compiler infers. A missing one is an error that lists the parameters.
- A parameter that a requirement fixes by a binding counts like the others, and a type given for it must equal the binding's. Requirement entries, and the enclosing parameters that a method's list names, are not parameters of the method.
- Regions are never written in an expression. A type that declares regions takes only its other arguments after `::`.
- `_` is valid only in a type argument of an expression, and as a region argument of a type in a signature, a `let` or a constant.
- `name<T>(args)` without `::` is not valid, because it conflicts with the `<` operator.

```ofan
# compiles
struct Pair<T> { a: T, b: T }

fn zeros<N>() -> [N of u8] { [N of 0] }

fn main() {
    let z = zeros::<16>();
    let v = Vec::<u8>::new();
    let p = Pair::<i32> { a = 1, b = 2 };
    let doubled = z.iter().map(fn(x) *x * 2).collect::<Vec<_>>();
    print(f"{v.len()} {p.a} {doubled.len()}");
}
```

```ofan
# error: `zeros<16>()` is not valid: generic arguments in an expression are written `::<...>`, because `<` is also the comparison
#   help: `zeros::<16>()`
fn zeros<N>() -> [N of u8] { [N of 0] }

fn main() {
    let z = zeros<16>();
}
```

---

## 5.4 Struct and variant literals

A struct literal names a type and gives each field a value with `=`; a variant is built like a struct, like a call, or by its bare name.

```ebnf
struct-literal = path , "{" , [ field-init , { "," , field-init } , [ "," ] ] , [ ".." , expression ] , "}" ;
field-init     = name , "=" , expression
               | name ;                         (* shorthand: the value is the variable `name` *)
```

(When `..base` is written, it is the last element and follows the fields, with a comma between.)

- A field value is written `name = expr`. The separator is `=`, as in every binding of the language.
- Fields are matched by name. The order in a literal is independent of the order in the declaration. `Point { y = 1.0, x = 0.0 }` is `Point { x = 0.0, y = 1.0 }`.
- The fields are evaluated in the order written (see 5.1).
- Fields and parameters that share a type are not grouped in a declaration, and a declaration has no default values.
- A field whose value is a variable of the same name may be written alone: `Point { x, y }` is `Point { x = x, y = y }`. Both forms are valid.
- `..base` as the last element takes every field that is not written from `base`, a value of the same type: `Config { port = 8080, ..Config::default() }`.
- The fields taken from `base` are moved or copied out of it. It is an error for a type with `Drop`, unless every field taken is `Copy`.
- A literal may carry generic arguments: `Pair::<i32> { a = 1, b = 2 }`.
- In a head a literal needs parentheses (see 2.1).
- A struct marked `@open` has no literal outside its package (see 3.4).

```ofan
# compiles
struct Point { x: i32, y: i32 }

struct Config { port: u16, verbose: bool }
derive Default on Config;

fn main() {
    let x = 1;
    let y = 2;
    let a = Point { x, y };                         # shorthand
    let b = Point { y = 5, x = 4 };                 # any order
    let cfg = Config { port = 8080, ..Config::default() };
    if (Point { x = 1, y = 2 }).x == a.x { print("same x"); }
    print(f"{b.x} {cfg.port} {cfg.verbose}");
}
```

### Variants

- A variant has one of three forms: no payload (`Quit`), positional (`Click(i32, i32)`) or named fields (`Key { code: char, shift: bool }`).
- A variant without a payload is a path: `Event::Quit`. A positional variant is built like a call: `Event::Click(3, 4)`.
- A variant with named fields is built like a struct, with its path: `Event::Key { code = 'a', shift = false }`.
- The fields of a variant carry no visibility marks.
- A bare variant name is valid where the module declares it, or where it is in scope through the prelude or a `use` (see 2.3). `Some`, `None`, `Ok` and `Err` are in the prelude.

```ofan
# compiles
enum Event {
    Quit,
    Click(i32, i32),
    Key { code: char, shift: bool },
}

fn main() {
    let a = Event::Quit;
    let b = Event::Click(3, 4);
    let c = Event::Key { code = 'q', shift = false };
    let d: Option<Event> = Some(Event::Quit);
}
```

### Other literals

- A tuple literal is `(a, b)`. A trailing comma is allowed. `(a,)` is an error, since there are no one-element tuples. `()` is an error that suggests `void`.
- An array literal is `[a, b, c]` or `[N of value]`, where `value` is `Copy`.
- These types are described in Part 4.

```ofan
# error: a struct literal names every field or ends with `..base`; `y` is missing
#   help: `Point { x = 1, y = 0 }`, or `Point { x = 1, ..other }`
struct Point { x: i32, y: i32 }

fn main() {
    let p = Point { x = 1 };
}
```

```ofan
# error: there are no one-element tuples
#   help: use the plain value, or a struct
fn main() {
    let w = (5,);
}
```

---

## 5.5 `if`, `if let`, `while`, `while let`, `loop`, labels, `break` and `continue`

Conditions and loops are written without parentheses, with braces around every body, and `if` and `match` are expressions.

```ebnf
if-expr     = "if" , condition , block , { "else" , "if" , condition , block } , [ "else" , block ] ;
condition   = expression | "let" , pattern , "=" , expression ;
while-expr  = [ label ] , "while" , condition , block ;
loop-expr   = [ label ] , "loop" , block ;
label       = name , ":" ;
break-expr  = "break" , [ name ] ;
continue-expr = "continue" , [ name ] ;
```

### `if`

- `if cond { ... } else if cond { ... } else { ... }`. The condition has type `bool`.
- `if` is an expression. The branches have one type (see 5.1).
- An `if` without `else` has type `void`.

### `if let` and `while let`

- `if let PATTERN = expr { ... } else { ... }` runs the first block when the pattern matches. `else` and `else if` follow as in `if`.
- `while let PATTERN = expr { ... }` repeats while the pattern matches.
- The pattern may be refutable (see 5.8).
- The expression after `=` cannot have `&&` or `||` at its top level. `if let Some(x) = f() && ok { ... }` is an error that suggests a nested `if`, or parentheses when the whole is the value.
- A struct or variant literal in `expr` needs parentheses (see 2.1).
- The temporaries of `expr` live as Part 7 says.

```ofan
# compiles
fn find(id: i32) -> Option<i32> { if id > 0 { Some(id * 2) } else { None } }

fn main() {
    if let Some(user) = find(3) { print(f"user {user}"); } else { print("no user"); }

    let mut queue: Vec<i32> = Vec::new();
    queue.push(1);
    queue.push(2);
    while let Some(job) = queue.pop() { print(f"job {job}"); }
}
```

```ofan
# error: `&&` after `if let ... =` is not allowed
#   help: `if let Some(user) = find(id) { if ready { ... } }`
fn find(id: i32) -> Option<i32> { Some(id) }

fn main() {
    let ready = true;
    if let Some(user) = find(1) && ready { print("go"); }
}
```

### `while`

- `while cond { ... }` repeats while the condition is true.
- It has type `void`. It leaves the loop when the condition is false, or at a `break`.

### `loop`

- `loop { ... }` repeats until a `break` leaves it.
- A `loop` has type `never` when no `break` leaves it, and `void` otherwise.
- `break` carries no value in v1. `break value` is an error. Its help shows a `let mut` before the loop, assigned before the `break`.

```ofan
# compiles
fn done() -> bool { true }
fn step() { print("step"); }

fn main() {
    loop { if done() { break } step(); }       # `break` is `never`, so the `if` needs no `else`

    let mut result = 0;
    loop {
        result += 1;
        if result == 10 { break; }
    }
    print(f"{result}");
}
```

```ofan
# error: `break` carries no value
#   help: declare `let mut result = 0;` before the loop, assign `result = 5;` and then `break;`
fn main() {
    let result = loop { break 5; };
}
```

### Labels, `break` and `continue`

- A loop may carry a label: `name: loop { ... }`, and the same for `while` and `for`.
- `break name;` and `continue name;` act on the labeled loop.
- Without a label, `break` leaves the innermost enclosing loop, and `continue` skips to its next iteration.
- A label with the name of a variable visible at that point is an error. So is a variable declared inside the labeled loop with the label's name. So `break name` and `continue name` always name a label.
- A `break` with a label carries no value.
- `break` and `continue` have type `never`.

```ofan
# compiles
fn contains(grid: &Vec<Vec<i32>>, target: i32) -> bool {
    let mut found = false;
    rows: for row in grid {
        for cell in row {
            if cell == target { found = true; break rows; }
        }
    }
    found
}

fn main() {
    let mut grid: Vec<Vec<i32>> = Vec::new();
    grid.push(Vec::new());
    print(contains(&grid, 3));
}
```

```ofan
# error: `rows` is the name of the enclosing label
#   help: choose another name for the variable
fn main() {
    let grid: Vec<i32> = Vec::new();
    rows: for r in grid { let rows = 2; }
}
```

### Hiding a name

A binding may hide a local name (a variable, a parameter or a pattern binding) only when the expression that gives it its value uses the hidden name. This covers the initializer of a `let`, the matched expression of `match`, `if let` and `while let`, and the iterated expression of `for`. Otherwise it is an error that shows both declarations. A closure parameter never hides a local. See 3.1.

---

## 5.6 `for` and the iteration protocol

`for pattern in expr { ... }` repeats once for each value that `expr` produces, through the traits `Iterator` and `Iterable`.

```ebnf
for-expr = [ label ] , "for" , pattern , "in" , expression , block ;
```

- The type of `expr` must implement `Iterator`, which is used directly, or `Iterable`, which is converted by calling `iterate`.
- A type that implements both makes the loop ambiguous. The error suggests an explicit `iterate()` call.
- `Iterator` has the associated type `Item` and the method `next(mut self) -> Option<Self::Item>`. The loop ends when `next` returns `None`.
- The pattern of a `for` must be irrefutable (see 5.8). The loop variable has the type `Self::Item`, which is one type for each implementing type.
- `for` has type `void`.
- A collection supports the three forms `for x in c`, `for x in &c` and `for x in &mut c` by implementing `Iterable` on `C`, on `&C` and on `&mut C`.
- `for x in c` consumes the collection. `for x in &c` borrows it, and `x` is a reference to each element. `for x in &mut c` borrows it mutably, and `x` is a mutable reference.
- For a `Vec<T>`, the three forms give `T`, `&T` and `&mut T`. For a map they give `(K, V)`, `(&K, &V)` and `(&K, &mut V)`.
- Ranges and iterators are `Iterator`, never `Iterable`. `str`, `String`, `Option` and `Checked` are neither. `for c in s` over a string is an error that suggests `s.chars()` or `s.bytes()`.
- A `for` over `&e` or `&mut e` whose type has no `Iterable` impl for that form is an error that suggests the impl.
- Each collection also has `iter()` and `iter_mut()`, the same iterators as `for` over `&c` and `&mut c`. The adapters (`map`, `filter`, `enumerate`, `zip`, `rev` and others) are described in Part 10.
- Level 2: `impl Iterable on &Grid` returns an iterator that stores a borrow, so it needs a declared region (see 3.7 and Part 6).

```ofan
# compiles
move struct Countdown { n: i32 }                        # an iterator is not Copy (see 6.1)

impl Iterator on Countdown with Item = i32 {
    fn next(mut self) -> Option<Self::Item> {
        if self.n > 0 { self.n -= 1; Some(self.n + 1) } else { None }
    }
}

fn main() {
    let c = Countdown { n = 3 };
    for i in c { print(f"{i}"); }                       # 3, 2, 1

    let mut scores: Vec<i32> = Vec::new();
    scores.push(10);
    for x in &mut scores { *x += 1; }                   # x: &mut i32
    for x in &scores { print(f"{x}"); }                 # x: &i32
    for (i, x) in scores.iter().enumerate() { print(f"{i}: {x}"); }
    for x in scores { print(f"{x}"); }                  # consumes `scores`
}
```

```ofan
# error: a `str` is not iterated directly
#   help: `s.chars()` iterates characters, `s.bytes()` iterates bytes
fn main() {
    let s = "año";
    for ch in s { print(ch); }
}
```

```ofan
# error: `Countdown` is both an `Iterator` and an `Iterable`, so `for` cannot choose
#   help: call `c.iterate()` explicitly
move struct Countdown { n: i32 }

impl Iterator on Countdown with Item = i32 {
    fn next(mut self) -> Option<Self::Item> { None }
}

impl Iterable on Countdown with Item = i32, Iter = Countdown {
    fn iterate(move self) -> Countdown { self }
}

fn main() {
    let c = Countdown { n = 3 };
    for i in c { print(f"{i}"); }
}
```

---

## 5.7 Ranges

`a..b` is the half-open range and `a..=b` is the closed range; both are values and both are iterators.

- `a..b` excludes `b`. `a..=b` includes `b`.
- Their types are `Range<T>` and `RangeInclusive<T>`. In v1 the bounds have an integer type.
- `..` binds looser than arithmetic (level 14), so `0..n + 1` is `0..(n + 1)`.
- `5..2` is an empty range: zero iterations, no error.
- Iterating `0..=MAX` of an integer type visits `MAX` and terminates.
- Ranges are iterators and are `move` types: `for i in r` consumes `r`.
- A method on a range needs parentheses: `(0..n).rev()`. A range used as an operand of a binary operator is an error that suggests parentheses.
- `a..`, `..b`, `..=b` and `..` are not values. They are valid as an index (`a[2..]`), and `a..` and `..=b` are also valid as patterns (see 5.8). `let r = ..3;` is an error that suggests the index form.
- A lone `..` in a pattern is the rest of a struct pattern.
- Slicing with a range fails when the start is greater than the end or the end is greater than the length. It is a compile error when all of them are constants. The non-failing form is the library function `get` (see Part 10).
- Ranges of `char` are valid in patterns only.

```ofan
# compiles
fn main() {
    let n = 3;
    let mut total = 0;
    for i in 0..n + 1 { total += i; }       # 0, 1, 2, 3
    for i in (0..n).rev() { total += i; }   # 2, 1, 0
    for i in 5..2 { total += i; }           # no iterations
    let mut v: Vec<i32> = Vec::new();
    v.push(1);
    v.push(2);
    v.push(3);
    let tail = &v[1..];                     # an index form
    let head = &v[..=1];
    print(f"{total} {tail.len()} {head.len()}");
}
```

```ofan
# error: `..3` is not a value; a range with a missing bound is valid only as an index or a pattern
#   help: write the index form, `v[..3]`
fn main() {
    let r = ..3;
}
```

```ofan
# error: a range takes two bounds
fn main() {
    let r = 1..2..3;
}
```

---

## 5.8 `match` and patterns

`match` compares a value with patterns in order and runs the first arm that matches; the compiler checks that the arms cover every value.

```ebnf
match-expr = "match" , expression , "{" , [ arm , { "," , arm } , [ "," ] ] , "}" ;
arm        = pattern , [ "if" , expression ] , "=>" , expression ;
```

- `match` is an expression. Its arms have one type (see 5.1).
- The scrutinee is written without parentheses.
- Arms are separated by `,`, including after a block. The comma after the last arm is optional. A missing comma is an error.
- An arm body is an expression. A multi-statement body is a block.
- `pattern => expr` and `pattern => { expr }` are both valid. The formatter keeps the form written; it changes only whitespace, line breaks and trailing commas.
- Arms are tried in order. The first pattern that matches, and whose guard is true, runs.

### Pattern forms

| Form | Example | Matches |
| --- | --- | --- |
| wildcard | `_` | any value, binds nothing |
| binding | `x`, `mut x` | any value, binds it |
| literal | `0`, `-1`, `'a'`, `true`, `"quit"`, `void` | an equal value (not a float) |
| range | `0..10`, `'a'..='z'`, `10..`, `..=9` | a value in the range, for integers and chars |
| constant | `OK` | a value equal to the `const` |
| variant | `Some(p)`, `Shape::Rect { w, h }` | that variant, with its parts matched |
| tuple | `(p, q)` | a tuple, element by element |
| struct | `Point { x, y = py, .. }` | a struct, field by field |
| or-pattern | `p \| q` | a value that matches either side, at any depth |

- A literal integer pattern may carry a leading `-`.
- The ends of a range pattern are a literal (a negative one included), a `const` name or path, or an expression in parentheses. So a `|` after an end always separates two patterns: `0..A | B` is the range `0..A` and the constant `B`.
- `(p)` without a comma groups a pattern and is not a tuple: `Some((1 | 2))`.
- In a struct pattern, `x` alone binds the field `x`, `field = pattern` matches the field, and `..` is required when fields are left out. A lone `..` is this rest, never a range.
- The sides of an or-pattern bind the same names with the same types.
- A string literal pattern, and a constant pattern of type `&str`, match a value of type `&str`, `str` or `String` and compare the text. A `match` on text needs a `_` or binding arm.
- Slice and array patterns, and a form that binds the whole value while destructuring, are not in v1. A guard covers the common case.
- A bare name in a pattern is a variant when it resolves to one in scope (see 2.3). Otherwise it is a binding. A binding spelled like a variant of the matched enum is an error that suggests the path.
- There is no `ref` keyword (see Bindings below).

```ofan
# compiles
enum Event {
    Quit,
    Close,
    Click(i32, i32),
    Key { code: char, shift: bool },
}

fn handle(event: Event) -> i32 {
    match event {
        Event::Key { code = 'a'..='z', shift = false } => 1,
        Event::Key { code, .. } => code as i32,
        Event::Click(x, y) if x < 0 || y < 0 => -1,
        Event::Click(x, y) => x + y,
        Event::Quit | Event::Close => 0,
    }
}

fn main() {
    print(handle(Event::Click(1, 2)));
}
```

```ofan
# compiles
const OK: u16 = 200;
const NOT_FOUND: u16 = 404;

fn kind(status: u16) -> i32 {
    match status {
        OK => 0,
        NOT_FOUND => 1,
        500..=599 => 2,
        other => if other < 200 { 3 } else { 4 },
    }
}

fn sign(n: i32) -> i32 {
    match n { -1 => -1, 0..=9 => 0, 10.. => 1, _ => -2 }
}

fn command(line: &str) -> i32 {
    match line { "quit" => 1, "help" => 2, _ => 0 }
}

fn main() {
    let c = command("quit");                     # a hole holds no string literal
    print(f"{kind(404)} {sign(5)} {c}");
}
```

### Constant patterns

- In `match`, `if let` and `while let`, a bare name or a path that resolves to a visible `const` of an integer, `char`, `bool` or `&str` type is a constant pattern. It matches a value equal to the constant.
- In `let`, `for` and the parameters of functions and closures, a bare name that resolves to a `const` is a binding. It hides a module-level `const` freely. A bare name that resolves to a variant stays a variant there, so `let Quit = event;` is the error for a refutable pattern.
- A name or path that resolves to a `const` of another type, or to a `static`, is an error in a refutable pattern. The help suggests a guard: `p if p == ORIGIN`.
- A binding whose name is the name of a `const` or `static` of the package that is not in scope is a warning that names the item and its path.
- A `const` whose value needs a call that Part 8 allows, in its own package, is not a constant pattern in 1.0.
- Adding a `const` to a module changes the meaning of a binding with the same name in a `match`, `if let` or `while let` of that module.

```ofan
# error: `ORIGIN` is a `const` of type `Point`; a pattern compares only integers, chars, bools and strings
#   help: `p if p == ORIGIN => home(),`
struct Point { x: i32, y: i32 }
const ORIGIN: Point = Point { x = 0, y = 0 };

fn home() {}
fn away() {}

fn go(p: Point) {
    match p { ORIGIN => home(), _ => away() }
}
```

### Refutable and irrefutable patterns

- A pattern is irrefutable when it cannot fail: `_`, bindings, and tuples and structs of irrefutable patterns.
- `let`, `for` and the parameters of functions and closures take irrefutable patterns. `match`, `if let` and `while let` take any.
- A refutable pattern in a `let` is an error that suggests `match` or `if let`.
- `mut` is written before each binding: `let (mut a, b) = pair;`. `let mut (a, b)` is an error that shows that form.

```ofan
# error: this pattern can fail, and a `let` needs a pattern that always matches
#   help: use `if let Some(x) = opt { ... }` or `match opt { ... }`
fn main() {
    let opt = Some(1);
    let Some(x) = opt;
}
```

### Bindings

A binding is a name for the part it matches and has the type of that part. There is no `ref` keyword.

- Through references. When a pattern that is not a bare binding or `_` meets a value of type `&T` or `&mut T`, it matches the `T` behind the reference, behind every level for `&&T`. This holds at any depth, in `match`, `if let`, `while let`, `let`, `for` and parameters alike.
- The bindings inside are places in the referent. They are writable only when every reference on the way from the scrutinee to the binding is `&mut` and the scrutinee itself gives mutable access. One `&` on the way makes them read-only.
- Assigning to a writable binding writes into the referent, and no `*` is written. A writable binding borrows the scrutinee mutably, and a read-only one borrows it shared, from the `match` to the binding's last use. Assigning to a read-only one is an error: "`qty` is part of a value behind `&`, so it cannot be changed".
- A binding written `mut x` under a reference is an error: `x` is already a place in the referent. Its help is `let mut y = x;` in the arm, for a copy.
- A use by value, of a binding under a reference, of a type that is not `Copy`, is an error: "`content` is part of a borrowed value and cannot be moved out of it". Its help is `content.clone()`, or `&content` where a borrow is enough.
- A bare binding binds the value it meets, references included: `let r = &mut x;`, `for x in &mut v { *x += 1; }`.
- Over an owned place (a variable, a field path or a dereference) in `match`, `if let` and `while let`, each binding is inferred from its use in the arm, as the captures of a closure are. A binding that is only read borrows its part. A binding used by value, or declared `mut`, takes the part: it moves it, or copies it when the type is `Copy`.
- Changing a binding that is not declared `mut` is an error: "`count` is not `mut`". Its help is `match &mut self.state` to change the part in place, or `mut count` to change a copy.
- Over an owned value that is not a place (a call result, a literal), and over any owned value in `let`, `for` and parameters, the bindings own their parts.
- A guard sees the bindings by shared borrow. A move happens only when the arm is chosen. The error for a value moved by an arm names the line that used the binding by value and suggests `.clone()` or a read.
- To move one part and borrow another in one `match`, match `&mut value` and use the library functions `take` or `replace`.
- The details of moves and borrows are in Part 6.

```ofan
# compiles
enum State { Idle, Running(i32) }

fn bump(s: &mut State) {
    match s {                                    # `count` is a place in the referent
        State::Running(count) => count += 1,
        _ => {},
    }
}

fn main() {
    let mut s = State::Running(1);
    bump(&mut s);
    let table: Vec<(String, u32)> = Vec::new();
    for (name, score) in &table { print(f"{name}: {score}"); }   # read-only places
    let mut scores: Vec<i32> = Vec::new();
    for x in &mut scores { *x += 1; }                           # a bare binding keeps the `&mut i32`
}
```

```ofan
# error: `content` is part of a borrowed value and cannot be moved out of it
#   help: `keep(content.clone())` for an owned copy, or declare `keep(s: &str)` and pass `&content`
enum Shape { Circle(f64), Text { content: String } }

fn keep(s: String) {}

fn show(shape: &Shape) {
    match shape {
        Shape::Text { content } => keep(content),
        _ => {},
    }
}
```

### Exhaustiveness

- A `match` must be exhaustive. The check is exact for every arity and depth.
- An arm with a guard covers nothing.
- Ranges cover an integer or `char` type when together they cover all its values. Otherwise a `_` or binding arm is required.
- For `usize` and `isize`, ranges never cover the type. A `_` or binding arm is required, and it is never reported as unreachable.
- A variant whose payload is `never` is covered without an arm. An arm for it is allowed and is neither an error nor a warning.
- Constant patterns count by their values, like literals.
- A non-exhaustive `match` is an error that shows a value that no arm covers.
- Level 2: a value of an `@open` type of another package is covered only by an arm that matches any value (`_` or a bare binding) at that position. The error says that the type is open and that its package may add variants (see 3.4).

```ofan
# compiles
fn byte_kind(b: u8) -> i32 {
    match b { 0..=127 => 0, 128..=255 => 1 }     # the ranges cover every `u8`
}

fn main() {
    print(byte_kind(200));
}
```

```ofan
# error: this `match` does not cover `Direction::West`
#   help: add an arm `Direction::West => ...`, or `_ => ...`
enum Direction { North, South, East, West }

fn turn(d: Direction) -> i32 {
    match d {
        Direction::North => 0,
        Direction::South => 1,
        Direction::East => 2,
    }
}
```

```ofan
# error: this `match` does not cover every `usize`; ranges never cover `usize`
#   help: add an arm `_ => ...`
fn digits(n: usize) -> i32 {
    match n { 0..=9 => 1, 10.. => 2 }
}
```

```ofan
# error: this `match` does not cover every `i32`: a guard covers nothing
#   help: add an arm `_ => ...`
fn sign(n: i32) -> i32 {
    match n {
        x if x > 0 => 1,
        x if x <= 0 => 2,
    }
}
```

### Unreachable arms

- An arm that can never be reached is an error.
- Two cases are warnings and not errors. The first is a constant pattern, in the arm or in an earlier arm that covers it, because the values may come from another package or depend on the target.
- The second is an arm that matches any value at a position whose type is declared in another package, because that package may add a variant later. This warning has a code, and `@allow` silences it (see Part 11).

```ofan
# error: this arm is unreachable: the arm `_` before it matches every value
fn f(n: i32) -> i32 {
    match n {
        _ => 1,
        5 => 2,
    }
}
```

### The limit of the check

- The check for exhaustiveness and for unreachable arms computes usefulness over the matrix of the arms' patterns, with or-patterns expanded.
- The check is limited to 1,000,000 steps. The limit is the same on every compiler and target, so a program compiles everywhere or nowhere. It may be raised in a later version and never lowered.
- A `match`, `if let` or `while let` whose check needs more steps is an error that names the construct and suggests splitting it into nested matches or moving some patterns into a function.
- This error replaces the other diagnostics of that construct: no arm is called unreachable and no catch-all arm is suggested.

```text
# error: checking this `match` needs more than 1,000,000 steps
#   help: split it into nested `match` expressions, or move part of the patterns into a function
match flags { ... }          (a generated match with very many or-patterns)
```

---

## 5.9 Closures and short closures

A closure is a function without a name, written `fn(params) body`, where the body is an expression; its captures are inferred from the body.

```ebnf
closure     = [ "copy" | "move" ] , "fn" , "(" , [ params ] , ")" , ( block | "->" , type , block | expression ) ;
```

### Forms

- `fn` followed by `(` starts a closure. `fn` followed by a name starts a function.
- The body is an expression. When the body starts with `{`, it is a block. `fn(x) { x * 2 }` is that case, not a second form.
- With a written result type the body is a block: `fn(x: i32) -> i32 { x * 2 }`. `fn(x) -> i32 x * 2` is an error that shows the block form.
- `move fn(params) body` and `copy fn(params) body` take the same bodies. `copy` or `move` directly followed by `fn` and `(` always starts a closure.
- A function type `fn(A) -> R` is written only where a type is expected, with no body after it. The result is `void` without `->`.
- Parameters take irrefutable patterns (see 5.8).

### Parameter types

- Parameter types are inferred when the closure's expected type gives a signature. The expected type is known at these places:
  - the argument of a call whose parameter has a function requirement;
  - a site with a known type, when the type is a function pointer type, a `dyn` of an `Fn` trait behind `&`, `&mut` or `Box`, or an opaque result with an `Fn` requirement;
  - the operand of `&` or `&mut` at such a site, and the argument of `Box::new` at such a site.
- Elsewhere, such as a `let` without a type, the parameter types are written. The error is "the type of `x` is not known here", with the help "write it, or give the binding a type".
- Parameter types never come from the body or from later uses.
- The result type is inferred from the body, except when it contains a reference and there is no expected signature. Then it is written.

### Where the body ends (short closures)

A closure whose body is not a block is a closure without braces. Its body is the longest expression that follows.

- The body is read with the operators of levels 1 to 14 of the table in 5.2: postfix and prefix operators, casts, binary operators and ranges. It does not include an assignment.
- It ends at the first token that cannot continue such an expression: `,`, `;`, `=>`, a closing `)`, `]` or `}`, or, in a head, the `{` of the head's body.
- `f(fn(x) x + 1, y)` passes two arguments. `fn(x) x * y.abs()` has the body `x * (y.abs())`, because postfix operators bind tightest. The method on the product is written `fn(x) (x * y).abs()`.
- A closure with a block body is a primary expression (level 1). In `xs.iter().map(fn(x) { x * 2 }).sum()`, `.sum()` applies to the result of `map`.
- A closure without braces stands only where a whole expression starts and nothing can follow it:
  - an argument of a call or a method call;
  - an element of an array or tuple literal;
  - the value of a field in a struct or variant literal;
  - inside parentheses;
  - the initializer of a `let`;
  - the right side of `=`;
  - the operand of `return`;
  - the expression of a match arm;
  - the final expression of a block, and an expression statement;
  - the body of another closure without braces.
- Anywhere else (the operand of `&`, `&mut`, `!`, `-`, `*`, a binary operator or `as`, or a range bound) it is an error: "a closure without braces cannot be an operand". The help puts it in parentheses or gives it a block body. When the `&` is the whole initializer of a `let` or the whole right side of `=`, the help drops it.
- It is never followed by an operator, a method or a call. Called at once, it is written `(fn(x: i32) x + 1)(2)`.
- A closure in the initializer of a `const` or `static` is an error, since a closure is not a constant expression.
- The body of a closure without braces is never an assignment. `fn(c) *c += 1` is an error that suggests `fn(c) { *c += 1 }`. A block whose final expression is an assignment is valid, and the closure's result is then `void`.
- In a head, a `{` directly after the `)` of the parameters, or after the written result type, is the closure's block body. A closure without braces at the top level of a head is an error. Inside the parentheses and brackets that the head opens, it follows the rules above.
- The formatter keeps the body as written. It never adds or removes the braces.
- When a closure with a block body is the left operand of an operator or the receiver of a method, and the expression is a type error, the error adds the note that a body that starts with `{` is exactly that block.

```ofan
# compiles
struct Item { price: u64, qty: u32 }
struct User { name: String }

fn total(items: &Vec<Item>) -> u64 {
    items.iter().map(fn(it) it.price * u64::from(it.qty)).sum()
}

fn has(users: &Vec<User>, name: &str) -> bool {
    users.iter().any(fn(u) u.name == name)
}

fn main() {
    let base = 10;
    let add = copy fn(x: i32) x + base;                      # an untyped `let`: the parameter type is written
    let parse = fn(s: &str) -> Option<i32> { Some(s.len() as i32) };   # a written result type: block body
    let limit = 3;
    let xs: Vec<i32> = Vec::new();
    if xs.iter().any(fn(x) *x > limit) { print("found"); }   # the `)` of `any` ends the body
    let mut n = 0;
    let mut bump = fn() { n += 1 };                          # an assignment is written in braces
    bump();
    let two = (fn(x: i32) x + 1)(2);                         # called at once: parentheses
    print(f"{add(1)} {two} {n}");
}
```

```ofan
# error: an assignment in a closure is written in braces
#   help: `fn() { n += 1 }`
fn main() {
    let mut n = 0;
    let mut bump = fn() n += 1;
}
```

```ofan
# error: a closure without braces cannot be an operand
#   help: `let f = fn(x: i32) x + 1;`
fn main() {
    let f = &fn(x: i32) x + 1;
}
```

```ofan
# error: closures are written `fn(params) body`
#   help: `xs.iter().map(fn(x) x * 2)`
fn main() {
    let xs: Vec<i32> = Vec::new();
    let g = xs.iter().map(|x| x * 2);
}
```

```ofan
# error: the type of `x` is not known here
#   help: write it, or give the binding a type: `fn(x: i32) x + 1`
fn main() {
    let f = fn(x) x + 1;
}
```

### Habits from other languages

Each of these is an error whose help writes the Ofan form.

| Written | Help |
| --- | --- |
| `\|x\| expr`, `\|\| expr`, `move \|x\| expr` | `fn(x) expr`, `fn() expr`, `move fn(x) expr` |
| `\|x: T\| -> R { ... }` | `fn(x: T) -> R { ... }` |
| `\|&x\| expr` | `fn(x) expr`, with each use of `x` written `*x` (reference patterns are not in 1.0) |
| `x => expr`, `(x, y) => expr`, `fn(x) => expr` | `fn(x) expr` |
| `lambda x: expr` | `fn(x) expr` |

### Captures

Captures are inferred from the body, for each variable or path of a variable. The details are in Part 6.

- A place that is only read is borrowed shared.
- A place that is assigned, passed as `&mut` or used with a `mut self` method is borrowed mutably.
- A variable with a part whose type is not `Copy`, used by value (passed, returned, stored, or used with a `move self` method), is moved into the closure whole.
- `move fn(...)` moves every captured variable. The original cannot be used afterwards, even when its type is `Copy`.
- `copy fn(...)` copies each path it uses and leaves the originals usable. It is an error when the type of such a path is not `Copy`. The error names the path and suggests a local copy first, or `move fn`.
- A closure that borrows a variable and outlives it is an error that names the variable and suggests `move fn` or `copy fn`.
- Every error from this inference states the rule applied.

### Kinds and function types

- The kind of a closure follows its body. A closure that moves a capture out is `FnOnce`. One that mutates a capture is `FnMut`. Otherwise it is `Fn`. They correspond to the receivers `move self`, `mut self` and `self`.
- `fn(A, B) -> R` is the type of a function pointer.
- `Fn<S>`, `FnMut<S>` and `FnOnce<S>` are traits whose parameter `S` is a function type: `F needs FnMut<fn(Self::Item) -> U>`. `Fn<S>` implies `FnMut<S>`, which implies `FnOnce<S>`.
- Only the compiler implements these traits in v1.
- A function, or a closure with no captures, converts to `fn(A) -> R` at a site with a known type. A closure with captures given where `fn(A) -> R` is expected is an error that suggests `F needs Fn<fn(A) -> R>`.
- A closure has no name and cannot call itself.
- `?` and `return` inside a closure leave the closure.
- A closure is `Copy` or `Clone` when all its captures are, except that a closure that mutates a capture it holds by value is not `Copy`.
- A closure can be returned as a `Box<dyn ...>` or as an opaque type.

```ofan
# compiles
fn make_adder(n: i32) -> Box<dyn Fn<fn(i32) -> i32>> {
    Box::new(copy fn(x) x + n)               # without `copy` the closure would borrow `n`
}

fn apply_twice<F needs Fn<fn(i32) -> i32>>(f: F, x: i32) -> i32 { f(f(x)) }

fn consume(v: Vec<i32>) {}

fn main() {
    let r = apply_twice(fn(x) x * 2, 5);     # 20
    let data: Vec<i32> = Vec::new();
    let job = fn() consume(data);            # moves `data`: a `FnOnce`
    job();                                   # consumes the closure
    print(r);
}
```

---

## 5.10 The `?` operator

`expr?` unwraps an `Option` or a `Checked`, and on `None` or `Err` returns early from the enclosing function or closure.

- `?` is a postfix operator (level 2). It is defined only for `Option` and `Checked`, and it cannot be overloaded.
- `expr?` on an `Option<T>`, inside a function or closure that returns `Option<U>`, gives the `Some` value. On `None` it cleans up the locals and returns `None`. `T` and `U` may differ.
- `expr?` on a `Checked<T, E2>`, inside a function that returns `Checked<U, E1>`, gives the `Ok` value. On `Err` it returns the error converted to `E1`.
- If `E1` and `E2` are the same type, nothing is called. Otherwise `E1` must implement `From<E2>`, and the error names the missing impl and shows it. An error type `never` needs no conversion. See Part 7.
- The conversion runs first, then the locals are cleaned up, then the function returns.
- `?` does not convert between `Option` and `Checked`. `?` on an `Option` where the result is `Checked`, or on a `Checked` where the result is `Option`, is an error. Its help gives `.ok_or(err)?` or `.ok()?`.
- In a function that returns neither, the error says that `?` needs an `Option` or `Checked` result. Its help gives `match`, `if let` or `.expect("...")`, and for `main` it gives a `Checked` result (see 2.6).
- In a closure, the result type must be known at the `?`, from the expected signature or from a written `-> R`. Otherwise the error asks for it.
- An expression statement `x?;` on an `Option` discards the `Some` value. This is allowed.
- A user type cannot take part in `?` in v1.

```ofan
# compiles
enum AppError { Msg(String) }

impl From<String> on AppError {
    fn from(e: String) -> AppError { AppError::Msg(e) }
}

fn second(v: &Vec<i32>) -> Option<i32> {
    let a = v.get(0)?;
    let b = v.get(1)?;
    Some(*a + *b)
}

fn half(n: i32) -> Checked<i32, String> {
    if n % 2 == 0 { Ok(n / 2) } else { Err(String::from("odd")) }
}

fn quarter(n: i32) -> Checked<i32, String> {
    let h = half(n)?;                 # same error type: nothing is called
    half(h)
}

fn run(n: i32) -> Checked<i32, AppError> {
    let h = half(n)?;                 # `String` converts to `AppError` through `From`
    Ok(h)
}

fn main() {
    let first = fn(v: &Vec<i32>) -> Option<i32> { let a = v.get(0)?; Some(*a) };
    let e: Vec<i32> = Vec::new();
    let n = second(&e).unwrap_or(0);
    print(f"{n}");
}
```

```ofan
# error: `?` on an `Option` in a function that returns `Checked`
#   help: `v.get(0).ok_or(String::from("empty"))?`
fn head(v: &Vec<i32>) -> Checked<i32, String> {
    let a = v.get(0)?;
    Ok(*a)
}
```

```ofan
# error: the result type of this closure is not known at `?`
#   help: write it: `fn(v: &Vec<i32>) -> Option<i32> { ... }`
fn main() {
    let f = fn(v: &Vec<i32>) { let a = v.get(0)?; Some(*a) };
}
```

```ofan
# error: `?` needs a function that returns an `Option` or a `Checked`
#   help: use `match` or `if let`, or `.expect("...")`
fn first(v: &Vec<i32>) -> i32 {
    let a = v.get(0)?;
    *a
}
```

---

## 5.11 Format literals and holes

A format literal `f"..."` is a string with holes that hold expressions; its value is a `Format`, which allocates nothing and can be printed.

The lexical form of the literal, its escapes and where it ends are described in 1.8. This chapter describes what a hole may hold, what the options mean and when a hole is evaluated.

```ebnf
format-literal = "f" , '"' , { text | "{{" | "}}" | hole } , '"' ;
hole           = "{" , hole-expr , [ ":" , options ] , "}" ;
options        = [ [ fill ] , align ] , [ "+" ] , [ "0" ] , [ width ] , [ "." , precision ] , [ type ] ;
align          = "<" | ">" | "^" ;
type           = "?" | "x" | "X" | "b" | "o" | "e" ;

hole-expr = term , { add-op , term } ;
term      = unary , { mul-op , unary } ;
unary     = [ "-" | "*" ] , postfix ;
postfix   = primary , { "." , name | "." , digits | "." , name , "(" , [ args ] , ")"
                      | "(" , [ args ] , ")" | "[" , index , "]" } ;
primary   = name | "self" | integer-literal | float-literal | "(" , hole-expr , ")" ;
args      = hole-expr , { "," , hole-expr } , [ "," ] ;
index     = hole-expr | [ hole-expr ] , ".." , [ hole-expr ] | [ hole-expr ] , "..=" , hole-expr ;
add-op    = "+" | "-" | "+%" | "-%" | "+|" | "-|" ;
mul-op    = "*" | "/" | "%" | "*%" | "*|" ;
```

### What a hole may hold

- A hole holds names, `self`, fields, `.digit` elements, calls, method calls, indexes, ranges in an index, and arithmetic: `{x}`, `{p.x}`, `{t.0}`, `{cart.total()}`, `{pts[lo].0}`, `{i + 1}`, `{line[start..end]}`, `{self.w * self.h}`.
- Each form means what it means outside a format literal. The operators keep their levels and the mixing rules of 5.2.
- Literals keep their typing. A hole is checked as an expression with no expected type.
- A hole uses `Display` of its value. `{x:?}` uses `Debug`.
- Anything else in a hole is an error that names the form and suggests a `let` before the literal. This covers a comparison, `&&`, `||`, a bitwise operator, `as`, `?`, `!`, `&`, a closure, a block, `if`, `match`, a `::` path or turbofish, a string, char or format literal, an assignment, a struct literal, and a reserved word other than `self`.
- Some of these get a more specific help:
  - `{x?}` gives `{x:?}`;
  - `{x!r}` gives `{x:?}`;
  - `{x=}` gives `x = {x}`;
  - `{a ? b : c}` is the error of 5.2, with `if` in a `let`;
  - `{m['k']}` and `{m["k"]}` give a `let` for the key and `{m[key]}`;
  - `{x:>{w}}` says that a width is literal digits, and gives `let`s for the value and a padded `String`.
- `{{` and `}}` write braces. A brace outside an escape starts or ends a hole.
- A plain string literal has no holes: `"{x}"` is the text `{x}`. `ofan check` and the editor warn when a plain literal holds a `{...}` that looks like a hole whose first name is in scope.

### Where a hole ends

- A hole ends at the first `}`. Neither the expression part nor the options can hold a brace.
- The expression part ends at the first `:` that is not inside the hole's own `( )` or `[ ]`. Everything after that `:` is options. So `{n::>5}` has the fill `:`, the align `>` and the width 5.
- In the expression part, `{`, `'`, an escape, and a `:` inside `( )` or `[ ]` are errors. For `a[b:c]` the help gives `a[b..c]`.
- A `"` ends the literal, so a hole cannot hold a string. The error says: "a hole holds no string; put it in a `let` before the literal".
- Whitespace may stand between the tokens of the expression part. Whitespace before its first token or after its last is an error that shows the hole without it. A space as the fill character is valid: `{x: >5}`.
- The formatter writes the expression part as code: one space around each binary operator, and none elsewhere.

### Options

After `:` come options in one order: `[[fill]align][+][0][width][.precision][type]`.

- `align` is `<`, `>` or `^`. `fill` is one character other than a brace, written before `align`. An escape in the options is valid only as the fill, and gives that character, so a `"` fill is written `\"`.
- `width` and `precision` are literal digits. They count Unicode scalar values. Precision cuts at a scalar boundary.
- `type` is `?`, `x`, `X`, `b`, `o` or `e`.
- Fill, alignment and width apply to every value. `Display` and `Debug` never receive them. With a width, the value's `fmt` may be called more than once, and it must write the same text each time.
- `+`, `0` and the number types (`x`, `X`, `b`, `o`, `e`) apply only to numbers. Precision applies to floats and `str`.
- Any other option on a value, or a value without the trait, is a compile-time error that names the hole.

```ofan
# compiles
fn main() {
    let name = "Ana";
    let score = 9.41;
    let n = 42;
    let c = 'x';
    print(f"{name} scored {score:.1}");       # Ana scored 9.4
    print(f"[{n:>8}] [{n:<8}] [{n:^8}] [{n:08}]");
    print(f"{n::>5}");                        # the fill is `:`
    print(f"[{c:'^9}] {{literal braces}}");
    print(f"{score * 2.0:.2}");
}
```

### Evaluation and lifetime

- The value of a format literal is a `Format`, a type of `core` that holds borrows of its holes. It allocates nothing. It is not `Copy`, and it is neither `Send` nor `Share`.
- Level 1 code never names the type. A signature writes `Format<_>`. Level 2: `Format<r1>` has one covariant region that every hole outlives, and a signature may name it.
- A `Format` implements `Display`. It can be printed, written to any `Write` target, or turned into a `String` with `f"...".to_string()`.
- When the literal is evaluated, each hole is evaluated once, from left to right, before the `Format` exists. Index bounds checks and arithmetic overflow of a hole happen then. Writing the `Format` later, once or several times, reads the borrowed values and never runs a hole expression again.
- A place hole is a place whose root is a variable, `self` or a static, reached through fields, `.digit`, indexes and `*`: `{p.x}`, `{pts[lo].0}`, `{*r}`. It borrows that place.
- Every other hole is a computed hole: a call, a method call, an arithmetic operator, a literal, a name that is neither a variable nor a static, or a place rooted in one of these. It holds its value in a temporary and borrows it.
- Every hole is evaluated as the operand of `&` is, and it follows every borrow rule. A `static mut` or a field of a packed struct in a place hole is an error, as it is for `&`. A hole that reads a copy (`{h.len + 1}`) is valid.
- The temporaries of computed holes live as Part 7 says, with one case. When the literal is the value of a `let` initializer (the initializer itself, or at any depth the final expression of a block, a branch of an `if` or an arm of a `match` that gives that value), the temporaries of its computed holes are dropped as locals of that `let`, so the `Format` may be used as long as the variable lives.
- Everywhere else, the temporaries are dropped as for any expression, and the table of borrows is stored until the end of the block that directly contains the statement with the literal. The blocks inside the statement do not count: the branches of an `if`, the arms of a `match`, a block used as a value.
- A function cannot return a format literal. It returns `f"...".to_string()`, or writes to a `Write` target that it receives.
- Using a `Format` after the temporaries of its holes are dropped is an error that names the hole. Its help is a `let` before the literal.

```ofan
# compiles
struct Cart { items: Vec<i32> }

impl Cart {
    fn total(self) -> i32 { 0 }
}

fn label(n: i32) -> String { f"item {n}".to_string() }

fn main() {
    let name = "ana";
    let s = f"hello, {name.to_uppercase()}";     # the literal is the value of the `let`
    print(s);                                     # the temporary lives as long as `s`
    let ok = true;
    let files = 3;
    let msg = if ok { f"saved {files} files" } else { f"failed" };
    print(msg);                                   # a branch of the `let`'s value
    let cart = Cart { items = Vec::new() };
    print(f"total: {cart.total()}");              # a temporary of the `print` statement
    eprint(f"{files} done");
    print(label(2));
}
```

```ofan
# error: the value of the hole `{name.to_uppercase()}` is dropped at the end of its statement, and `label` is used after it
#   help: `let upper = name.to_uppercase();` before the literal, and `{upper}`
fn main() {
    let name = "ana";
    let label;
    label = f"{name.to_uppercase()}";
    print(label);
}
```

```ofan
# error: a format hole holds no comparison
#   help: `let same = a == b;` before the literal, and `{same}`
fn main() {
    let a = 1;
    let b = 2;
    print(f"{a == b}");
}
```

```ofan
# error: a format hole holds no `::` path
#   help: `let max = i64::MAX;` before the literal
fn main() {
    print(f"{i64::MAX}");
}
```

```ofan
# error: whitespace before or after the expression in a hole
#   help: `{x}`
fn main() {
    let x = 1;
    print(f"{ x }");
}
```

```ofan
# compiles
# warning: this plain string holds `{x}`, which looks like a hole, and plain strings have no holes
#   help: write `f"..."` to format
fn main() {
    let x = 1;
    print("{x}");                # prints the text {x}
}
```

### Printing

- In `std`, `print(x)` writes `x` and a newline to standard output. `print_inline(x)` writes it without a newline. `eprint(x)` writes `x` and a newline to standard error. Each takes any `Display` value.
- They are ordinary functions: `fn print<T needs Display>(x: T)`. `print(name)` moves a `String`. `print(f"{name}")` borrows it, and so does `print(&name)`.
- To print a variable, write `print(f"{name}")`: a hole only reads.
- When an argument of these functions moves a value that is used later, or cannot be moved, the help gives `print(f"{name}")` first and `print(&name)` second. A form that is not valid for that argument is left out.
- Standard output is buffered. See 7.5 for when it is flushed.
- `Display` is written by hand, and `Debug` is derived or written. A user type formats through these two traits only. See Part 10.

```ofan
# compiles
struct Contact { name: String }

fn main() {
    let c = Contact { name = String::from("Ana") };
    for i in 0..2 {
        print(f"{c.name}");      # a hole borrows
    }
    print(&c.name);              # a written borrow
    print(c.name);               # moves: `c.name` is not used again
}
```

```ofan
# error: `name` was moved on line 3
#   help: `print(f"{name}")` or `print(&name)` on line 3 to keep it
fn main() {
    let name = String::from("Ana");
    print(name);
    print(name);
}
```

```ofan
# error: cannot move `c.name` out from behind `&`
#   help: `print(f"{c.name}")` or `print(&c.name)`
struct Contact { name: String }

fn show(c: &Contact) {
    print(c.name);
}
```
