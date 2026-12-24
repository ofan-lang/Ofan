## Part 4. Types

This part describes the types of Ofan: numbers, `bool` and `char`, references, `Option` and `Checked`, arrays, tuples, `void` and `never`, function types, `dyn`, opaque and unsized types, Copy and Move types, and what the language says about layout and size. How values of these types are made and combined is described in Part 5. Borrow rules are in Part 6, and the library types are in Part 10.

---

## 4.1 Type annotations and type inference overview

A type is written after a `:`, and the compiler infers most types inside a function body.

```ebnf
annotation = name , ":" , type ;
```

- `:` means "a type follows". It is used in `let`, parameters, fields, constants and statics.
- Return types are written after `->`. A function with no result omits `->`.
- The types in signatures are always written: parameters, results, fields, constants and statics.
- There are two exceptions: a closure (see 4.10) and the hidden type of an opaque return (see 4.11).
- A `let` may omit its type. The compiler then infers it from the value and from later uses.

### Inference inside a body

- Inference is local to one body and goes in both directions.
- A type may be fixed by a use before or after the expression that has it.
- A call uses only the signature of the callee. Each body is checked on its own.
- The compiler never guesses from names or heuristics. Where it cannot decide, it asks for an annotation.

```ofan
# compiles
fn main() {
    let mut v = Vec::new();   # Vec<_>
    v.push(3);                # the element type is still open
    let b: u8 = v[0];         # fixes it: Vec<u8>, and 3 is a u8
}
```

### What must be known at a point

Some operations need the type of an operand from the code before them, or from the expected type.

- A method call `x.m()`, a field `x.f`, a tuple element `x.0` and an index `x[i]` need the type of `x`. Its outer type is enough: `Vec<_>` is enough to find `push`.
- An operator needs the types of both operands.
- An operand whose type is still an open literal type takes its type from the other operand. Two open literal types join.
- The right operand of `<<` and `>>` is typed by itself. An open literal there is `i32`.
- A receiver of open literal type takes its default type at that point. So `1.max(2)` is `i32::max`.
- Otherwise the error names the expression and suggests an annotation (`let v: Vec<u8> = ...`) or explicit generic arguments (`Vec::<u8>::new()`).

```ofan
# error: the type of `users[0]` is not known at this point
#   help: write the element type: `let users: Vec<User> = Vec::new();`
struct User { age: u32 }
fn main() {
    let users = Vec::new();
    let age = users[0].age;
}
```

```ofan
# error: the type of `n` is not known at `+`
#   help: `let n: i32 = s.parse().unwrap();`
fn main() {
    let s = "41";
    let n = s.parse().unwrap();
    let m: i32 = n + 1;
}
```

```ofan
# error: expected `i64`, found `i32`: `10` is `i32` because a method is called on it
#   help: `(10 as i64).pow(9) + 7`
fn main() {
    let modulus: i64 = 10.pow(9) + 7;
}
```

### Defaults at the end of the body

- At the end of a body, an integer literal that no use has typed is `i32`. A float literal is `f64`.
- An integer literal never has a float type. `let x: f64 = 1;` is an error with the help `1.0`.
- Any other type that is still unknown is an error that asks for an annotation.
- A type parameter has no default.

```ofan
# error: expected `f64`, found an integer literal
#   help: `1.0`
fn main() {
    let x: f64 = 1;
}
```

### Expected types in generic calls

- The expected type of a call is used after its arguments are checked. It fixes the type parameters they left open.
- A closure gets its parameter types from its expected type (see 4.10). The argument of a variant constructor or of `Box::new` is a known-type site too.
- So `let o: Option<&str> = Some(&owned);` is valid.

### Methods whose receiver is inferred

A method whose receiver is inferred has no known function type while types are checked. Naming it as a value (`items.iterate().map(Item::label)`) is an error. The help passes a closure: `map(fn(i) { i.label() })`. See 6.3.

---

## 4.2 Integer and float types, mixing them

Integers have fixed widths, floats are IEEE 754, and Ofan never converts between number types by itself.

| Kind | Types |
| --- | --- |
| signed integers | `i8` `i16` `i32` `i64` `isize` |
| unsigned integers | `u8` `u16` `u32` `u64` `usize` |
| floats | `f32` `f64` |

- `isize` and `usize` have the width of a data pointer on the target. `usize` holds any object size.
- `i128` and `u128` are reserved names. They are not part of version 1.
- Integers are two's complement.
- A literal takes the type its use requires. With no constraint an integer literal is `i32` and a float literal is `f64`.
- A literal that does not fit its type is a compile error.
- A `-` whose operand is the literal itself takes part in that check. `-128` and `- 128` are valid for `i8`. `-(128)` is not.
- Hexadecimal and binary literals have no signed reinterpretation. `0xFFFF_FFFF` does not fit `i32`.
- Unary `-` and `-|` are valid only on signed types. `-%` is valid on every integer type.
- `bool` and `char` take part in no arithmetic.

```ofan
# compiles
fn main() {
    let a: i8 = -128;        # fits: the `-` is part of the check
    let b = 7;               # i32
    let c = 2.5;             # f64
    let d: u64 = 4_000_000_000;
}
```

```ofan
# error: `256` does not fit `u8`
fn main() {
    let a: u8 = 256;
}
```

```ofan
# error: `0xFFFF_FFFF` does not fit `i32`
fn main() {
    let a: i32 = 0xFFFF_FFFF;
}
```

### Mixing number types

- A binary arithmetic, bitwise or comparison operator needs both operands to have the same type.
- There are no implicit conversions between number types.
- Convert with `as` (see 4.3) or with the library functions `from` and `try_from` (see Part 10).
- The error for mixed operands suggests widening the narrower one.
- The right operand of `<<` and `>>` may be any integer type.
- An index of any integer type is compared by value (see 4.7).

```ofan
# error: `i32` and `i64` are different types
#   help: widen the narrower operand: `i64::from(a) + b`, or `(a as i64) + b`
fn main() {
    let a: i32 = 1;
    let b: i64 = 2;
    let c = a + b;
}
```

```ofan
# compiles
fn main() {
    let a: i32 = 1;
    let b: i64 = 2;
    let c = i64::from(a) + b;
    let d = (a as i64) + b;
}
```

```ofan
# error: unary `-` is valid only on signed types
fn main() {
    let a: u32 = 5;
    let b = -a;
}
```

### Overflow and division

Integer `+`, `-` and `*` fail at run time when the result does not fit. A constant expression that overflows with a plain operator is a compile error. The suffixes `%` and `|` choose wrapping and saturation. Division, shifts and `!` are in Part 5, and the failure model is in Part 7.

```ofan
# panics
fn add(a: u8, b: u8) -> u8 { a + b }
fn main() {
    let x = add(255, 1);
}
```

### Floats

- `f32` and `f64` are IEEE 754 binary32 and binary64.
- The same program gives the same float results in every build mode and on every target. Only the choice of NaN may differ.
- Division by zero and overflow give infinities and NaN. They never fail.
- Floats have no `%` operator. The error suggests the method `fmod`.
- A float literal that rounds to infinity, or that is not zero but rounds to zero, is a compile error.
- Float operations are described in Part 5, and their library methods in Part 10.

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

---

## 4.3 The `as` conversion and other conversions in summary

`as` converts between number types, never fails and never checks.

```ebnf
cast-expr = expr , "as" , type ;
```

- Integer to integer keeps the low bits.
- Float to integer rounds toward zero and saturates at the bounds of the target. NaN gives 0.
- Integer to float and float to float round to nearest.
- `bool` and `char` convert to integers. `false` is 0 and `true` is 1.
- An integer converts to `char` only from `u8`.
- An integer never converts to `bool`. Write `x != 0`.
- A field-less enum converts to an integer through its discriminant (see 4.13). No integer converts to an enum.
- A constant operand that does not fit the target is a compile error.
- A literal operand takes the target type when the target has the same kind (an integer literal and an integer type, a float literal and a float type). Otherwise it takes its default type first.
- Casts of raw pointers are a closed table. See Part 9.
- `as` is not valid on a generic type. Generic code uses the library trait `CastFrom`.

```ofan
# compiles
fn main() {
    let big = 4_000_000_000 as u32;     # a u32 literal
    let p = (10 as i64).pow(9);         # an i64 literal: no i32 overflow
    let f = 3 as f64;                   # converts from its default type i32
    let wide: i32 = 300;
    let low = wide as u8;               # 44: the low bits
    let t = -1.5 as i32;                # -1: rounds toward zero
    let flag = true as i32;             # 1
    let code = 'a' as u32;              # 97
    let b: u8 = 97;
    let c = b as char;                  # 'a'
}
```

```ofan
# error: `-1` does not fit `u32`
#   help: `u32::MAX`, or `(-1 as i32) as u32` to keep the bits
fn main() {
    let m = -1 as u32;
}
```

```ofan
# error: an integer converts to `char` with `as` only from `u8`
fn main() {
    let n: i32 = 65;
    let c = n as char;
}
```

### Conversions at a glance

| Need | Written |
| --- | --- |
| lossless widening | `i64::from(x)` |
| checked narrowing | `u8::try_from(x)?` (error `OutOfRange`) |
| silent narrowing | `x as u8` |
| generic silent narrowing | `T::cast_from(x)` |
| text to a value | `i64::parse(text)?` |
| enum from an integer | `derive TryFrom on E;` and `E::try_from(x)` |
| reference to another reference type | implicit, see 4.5 |

- `From` exists only for conversions that lose nothing on every target. `u32` into `usize` is not one.
- `TryFrom` exists between every pair of integer types, and from `u32` into `char`.
- There is no `Into`. A conversion is written `Target::from(x)`.
- The traits `From`, `TryFrom`, `CastFrom` and `Parse`, the list of conversions and the text grammar are described in Part 10.

```ofan
# compiles
fn main() -> Checked<void, AnyError> {
    let n = i64::parse("42")?;      # Checked<i64, ParseIntError>
    let small = u8::try_from(n)?;   # OutOfRange if n > 255
    let wide = i64::from(small);    # never fails
    print(wide);
    Ok(void)
}
```

---

## 4.4 `bool` and `char`

`bool` has the values `true` and `false`, and `char` is one Unicode scalar value.

### `bool`

- `bool` has two values: `true` and `false`.
- `&&`, `||` and `!` work on `bool`. `&&` and `||` do not evaluate the right operand when the left decides.
- `& | ^` are not valid on `bool`. The error suggests `&&`, `||` or `!=`.
- `bool` takes part in no arithmetic. `true as i32` is 1.
- No integer converts to `bool`. Write `x != 0`.
- `!` is not valid on integers. The error suggests `x == 0` or `~x`.

```ofan
# compiles
fn main() {
    let ready = true;
    let done = false;
    let go = ready && !done;
    let differ = ready != done;    # the exclusive or of two bools
    let n = 5;
    let nonzero = n != 0;
}
```

```ofan
# error: `&` is not valid on `bool`
#   help: `&&` for "and", `||` for "or", `!=` for "different"
fn main() {
    let a = true;
    let b = false;
    let c = a & b;
}
```

### `char`

- A `char` is a Unicode scalar value, stored in 32 bits.
- A `char` literal is written in single quotes: `'a'`. See Part 1.
- `char` values compare with `==`, `<` and the other comparisons.
- `c as u32` gives the scalar value. `u8 as char` is the only `as` into `char`.
- `char::from(b)` converts a `u8`, and `u32::from(c)` converts a `char`. `char::try_from(n)` checks a `u32` and fails with `NotAChar`.

```ofan
# compiles
fn main() {
    let c = 'a';
    let after = 'b' > c;
    let code = c as u32;                  # 97
    let back = char::try_from(code);      # Ok('a')
}
```

### `str` and `String` in summary

- `str` is always valid UTF-8, and `String` is its owned, growable form. A string literal has type `&static str`.
- `s.len()` is the number of bytes. `s.as_bytes()` gives them as `&[u8]`.
- A `str` is not indexed by a number. `s[i]` is an error that suggests `s.as_bytes()[i]` or `s.chars().nth(i)`.
- A range index `s[a..b]` counts bytes and gives a `str`. A bound that is not on a character boundary is a runtime failure. `s.get(a..b)` returns an `Option` instead.
- A `str` is not iterated directly. `for c in s` is an error that suggests `s.chars()` or `s.bytes()`.
- Strings compare and hash by bytes. There is no normalization.
- Bytes become text only through a check: `str::from_utf8(bytes)` returns `Checked<&str, Utf8Error>`.
- `str` has no size known at compile time. See 4.11.
- The methods of `str` and `String` are in Part 10.

```ofan
# error: a `str` is not indexed by position
#   help: `s.as_bytes()[i]` for a byte, or `s.chars().nth(i)` for a character
fn main() {
    let s = "año";
    let n = s.len();            # 4 bytes
    let c = s[1];
}
```

```ofan
# compiles
fn main() {
    let s = "año";
    for ch in s.chars() { print(ch); }
    let t = &s[0..1];           # "a"
}
```

---

## 4.5 References and pointers in overview

A reference `&T` borrows a value without owning it, and a raw pointer `*T` is unchecked.

- `&T` is a shared reference, and `&mut T` is a mutable reference.
- A mutable reference is written at the call site too: `bump(&mut c)`. The variable must be `let mut`.
- `*r` reads or writes through a reference. `.` and indexing go through references by themselves, so `(*a).b` is never needed.
- Assignment without `*` rebinds a reference variable. It never writes through it.
- Arithmetic and bitwise operators do not go through references. `n + 1` with `n: &i32` is an error that suggests `*n`.
- Taking a value that is not `Copy` out of a reference (`let s = *r;` with a `String`) is an error that suggests cloning.
- A reference is never null and always points to a valid value. The borrow rules that keep it valid are in Part 6.
- `Box<T>` is an owning pointer to a value on the heap. `Box<T>` is in the prelude with `alloc`.
- A raw pointer is written `*T` or `*mut T`. Making one is safe. Dereferencing one needs `unsafe`. See Part 9.
- `*` is multiplication, the raw pointer type, or dereference. Its position tells which.

```ofan
# compiles
fn bump(n: &mut i32) { *n += 1; }

fn main() {
    let x = 5;
    let r = &x;
    let y = *r + 1;
    let mut c = 0;
    bump(&mut c);
    bump(&mut c);                  # c is 2
    let b = Box::new(5);
    let p = &x as *i32;            # a raw pointer: making it is safe
}
```

Level 2: a reference that is stored, or returned with two possible sources, carries a region tag declared in the `<...>` list: `&r1 T`, `&r1 mut T`. `&static T` lives for the whole program. A string literal is a `&static str`. Tags are described in Part 6.

```ofan
# compiles
fn longer<r1>(a: &r1 str, b: &r1 str) -> &r1 str {
    if a.len() >= b.len() { a } else { b }
}
fn main() {
    let w = longer("one", "three");
}
```

### Reference conversions

At a place whose expected type is known, a reference converts to the expected reference type by following steps from a closed table.

| From | To |
| --- | --- |
| `&mut T` | `&T` |
| `&&T`, `&mut &T`, ... | the inner reference |
| `&String`, `&mut String` | `&str`, `&mut str` |
| `&Vec<T>`, `&mut Vec<T>` | `&[T]`, `&mut [T]` |
| `&[N of T]`, `&mut [N of T]` | `&[T]`, `&mut [T]` |
| `&Box<T>`, `&mut Box<T>` | `&T`, `&mut T` |
| `&Rc<T>`, `&mut Rc<T>` | `&T` |
| `&Arc<T>`, `&mut Arc<T>` | `&T` |

- The known-type places are: a `let` with a type, an argument of a call, a field initializer, a returned value or the final expression of a block, an element of an array or collection literal whose type is expected, the initializer of a `const` or `static`, the right side of `=` when the type of the left side is known, and each branch of an `if` or `match` in those places.
- The steps are tried in table order and stop at the first type equal to the expected one. So `&Box<String>` becomes `&str`.
- The form of the expected reference type must be known at that point in the code. An expected type that is a bare type parameter still being inferred takes the value unchanged. So `names.push(&owned)` makes `names` a `Vec<&String>` unless its type was already fixed.
- A `&mut` result needs a `&mut` source at every step. The result borrows the same place.
- The conversion applies to the whole value, never inside a tuple, an array or an `Option`.
- It never applies to the operands of an operator, or to the receiver of a method call.
- A place of type `&mut T` at such a site is reborrowed, not moved, when the expected type is a `&mut` type that is not a bare type parameter. So `f(self.cursor)` leaves `self.cursor` usable afterwards. Elsewhere it is moved.
- Anywhere else a mismatch is an error. The help is `s.as_str()`, `&v[..]` or `&*b`.
- User types add no steps in version 1.

```ofan
# compiles
fn greet(name: &str) { print(f"hello {name}"); }
fn total(xs: &[i32]) -> i32 {
    let mut t: i32 = 0;
    let mut i = 0;
    while i < xs.len() { t += xs[i]; i += 1; }
    t
}

fn main() {
    let owned = String::from("ana");
    greet(&owned);                       # &String -> &str
    let v: Vec<i32> = Vec::new();
    let t = total(&v);                   # &Vec<i32> -> &[i32]
    let arr = [1, 2, 3];
    let u = total(&arr);                 # &[3 of i32] -> &[i32]
    let b = Box::new(5);
    let r: &i32 = &b;                    # &Box<i32> -> &i32
    let o: Option<&str> = Some(&owned);  # the argument of a variant constructor
}
```

```ofan
# error: expected `(&str, i32)`, found `(&String, i32)`; a reference converts only as a whole value
#   help: `(pair.0.as_str(), pair.1)`
fn main() {
    let owned = String::from("ana");
    let pair = (&owned, 1);
    let p: (&str, i32) = pair;
}
```

```ofan
# error: expected `&String`, found `&str`; the element type was fixed at the first `push`
#   help: `let mut names: Vec<&str> = Vec::new();`
fn main() {
    let owned = String::from("ana");
    let mut names = Vec::new();
    names.push(&owned);
    names.push("bob");
}
```

---

## 4.6 `Option` and `Checked`

`Option<T>` is a value that may be absent, and `Checked<T, E>` is an operation that may fail.

```ebnf
option  = "Option" , "<" , type , ">" ;
checked = "Checked" , "<" , type , "," , type , ">" ;
```

- `Option<T>` has the variants `Some(T)` and `None`.
- `Checked<T, E>` has the variants `Ok(T)` and `Err(E)`. `E` may be any type.
- Both types and their four variants are in the prelude. The variants are ordinary names, not reserved words.
- A `match` on either type covers both variants. See Part 5.
- Both are `copy enum`s. Each is `Copy` exactly when its parameters are.
- A failure that is a bug stops the program (see Part 7). A failure that the caller may expect is a `Checked`. An absence is an `Option`.

```ofan
# compiles
fn find_even(a: i32, b: i32) -> Option<i32> {
    if a % 2 == 0 { Some(a) } else if b % 2 == 0 { Some(b) } else { None }
}

fn main() {
    let r = find_even(3, 4);
    match r {
        Some(n) => print(f"found {n}"),
        None => print("none"),
    }
}
```

### `void` as the success value

Success without data is written `Ok(void)`. It is the only form.

```ofan
# compiles
fn check(n: i32) -> Checked<void, String> {
    if n < 0 { return Err(String::from("negative")); }
    Ok(void)
}
fn main() {
    let r = check(5);
}
```

### The operator `?`

- `?` on an `Option<T>`, in a function that returns `Option<U>`, gives the `Some` value. On `None` it cleans up the locals and returns `None`. `T` and `U` may differ.
- `?` on a `Checked<T, E2>`, in a function that returns `Checked<U, E1>`, gives the `Ok` value. On `Err` it converts the error to `E1` and returns it.
- If `E1` and `E2` are the same type, nothing is called. Otherwise `E1` must implement `From<E2>`. The error shows the impl to write.
- An error type `never` needs no conversion.
- `?` never converts between `Option` and `Checked`. The help gives `.ok_or(err)?` or `.ok()?`.
- In a function that returns neither type, the error says that `?` needs an `Option` or `Checked` result. The help gives `match`, `if let` or `.expect("...")`.
- A statement `x?;` on an `Option` discards the `Some` value. This is allowed.
- In a closure, `?` returns from the closure. The result type must be known there: from the expected signature or written.
- `?` cannot be overloaded.

```ofan
# compiles
fn half(n: i32) -> Option<i32> {
    if n % 2 == 0 { Some(n / 2) } else { None }
}
fn quarter(n: i32) -> Option<i32> {
    let h = half(n)?;
    half(h)
}
fn port(text: &str) -> Checked<u16, AnyError> {
    let p = u16::parse(text)?;     # ParseIntError becomes AnyError
    Ok(p)
}
fn main() {
    let q = quarter(8);
}
```

```ofan
# error: `?` on an `Option` in a function that returns `Checked`
#   help: `o.ok_or(err)?`
fn need(o: Option<i32>) -> Checked<i32, AnyError> {
    let v = o?;
    Ok(v)
}
fn main() {}
```

### Ignored results and fallbacks

- An expression statement whose type is `Checked` is a compile error. To discard one on purpose, write `let _ = expr;`.
- `Option` has `unwrap_or(v)` and `unwrap_or_else(f)`. `Checked` has no `unwrap_or`; the error gives `.ok().unwrap_or(v)`.
- Ofan has no fallback operator `?:` and no conditional `c ? a : b`. `if` is an expression. Both forms are errors that show the Ofan form.
- The methods of both types are in Part 10.

```ofan
# error: the `Checked` result of `u16::parse` is not used
#   help: propagate it with `?`, or discard it on purpose with `let _ = u16::parse("80");`
fn main() {
    u16::parse("80");
}
```

```ofan
# error: Ofan has no `?:` operator
#   help: `timeout.unwrap_or(30)`
fn main() {
    let timeout: Option<i32> = None;
    let t = timeout ?: 30;
}
```

```ofan
# error: Ofan has no `c ? x : y`; `if` is an expression
#   help: `if a > b { a } else { b }`
fn main() {
    let a = 1;
    let b = 2;
    let m = a > b ? a : b;
}
```

---

## 4.7 Arrays and slices (`[N of T]`, indexing)

`[N of T]` is an array of N elements of type T, and `[T]` is a slice, a view of elements behind a reference.

```ebnf
array-type    = "[" , length , "of" , type , "]" ;
slice-type    = "[" , type , "]" ;
array-literal = "[" , expr , { "," , expr } , [ "," ] , "]"
              | "[" , length , "of" , expr , "]" ;
```

- `N` must be a constant expression: a literal, a `const` item or a compile-time parameter.
- A run-time length is a compile error. The help suggests `const` or the growable `Vec`.
- Two lengths are equal when they are the same parameter or the same value.
- `[a, b, c]` lists the elements. `[N of value]` repeats one value N times. `value` must be `Copy`.
- `of` is a reserved word.
- `[T]` has no size. It appears only behind `&`, `&mut` or `Box`. See 4.11.
- A Rust-style `[T; N]` is an error that shows the Ofan form.
- Arrays are `Copy` or `Move` by their element type, with no limit on size. See 4.12.

```ofan
# compiles
const CELLS: usize = 16;
fn main() {
    let a = [1, 2, 3];                    # [3 of i32]
    let zeros: [8 of u8] = [8 of 0];
    let grid: [CELLS of i32] = [CELLS of 0];
}
```

```ofan
# error: the length of an array must be a constant
#   help: use a `const`, or a growable `Vec`
fn make(n: usize) {
    let a: [n of i32] = [n of 0];
}
fn main() {}
```

A generic length is a compile-time parameter whose role is inferred from its use.

```ofan
# compiles
fn dot<N>(a: [N of f32], b: [N of f32]) -> f32 {
    let mut s: f32 = 0.0;
    let mut i = 0;
    while i < a.len() { s += a[i] * b[i]; i += 1; }
    s
}
fn main() {
    let d = dot([1.0, 2.0], [3.0, 4.0]);
}
```

### Indexing

- `a[i]` at an array or a slice is built-in indexing. The index may be of any integer type.
- The position is valid when `i >= 0` and `i < length`, compared by value. Nothing is truncated first.
- An invalid position is a runtime failure. The message gives the value, its type and the length.
- A constant index known to be invalid is a compile error.
- A range index `a[x..y]` gives a slice. Its bounds are of one integer type. It fails when start is greater than end or end is greater than the length. When all three are constants, that is a compile error.
- A literal index takes its default type, `i32`.
- A non-failing lookup is the library method `get`, which returns an `Option`.
- At other types, `a[i]` calls the `Index` or the `IndexMut` trait (see 5.2).

```ofan
# compiles
fn main() {
    let a = [10, 20, 30];
    let first = a[0];
    let i: u8 = 2;
    let last = a[i];                 # any integer type
    let mid = &a[1..3];              # a slice: &[i32]
    let n = mid.len();               # 2
}
```

```ofan
# error: index 5 is out of range for an array of 3 elements
fn main() {
    let a = [10, 20, 30];
    let x = a[5];
}
```

```ofan
# panics
fn main() {
    let a = [10, 20, 30];
    let i: i32 = -1;
    let x = a[i];     # index -1 of type i32, length 3
}
```

---

## 4.8 Tuples

A tuple `(A, B, ...)` groups two or more values of different types.

```ebnf
tuple-type    = "(" , type , "," , type , { "," , type } , [ "," ] , ")" ;
tuple-literal = "(" , expr , "," , expr , { "," , expr } , [ "," ] , ")" ;
```

- A tuple has at least two elements.
- `()` is an error that suggests `void`. `(a,)` is an error that says there are no one-element tuples and suggests the plain value or a struct.
- The comma tells `(a, b)` from the parenthesized expression `(a + b)`. A trailing comma is allowed.
- `t.0`, `t.1`, ... read an element by position. The index is a decimal number written right after the `.`.
- The index is checked at compile time. An index out of range is an error that names the number of elements.
- `.` goes through references, as for fields. After a `.`, digits are an index, so `t.0.1` is the second element of the first element.
- Tuple patterns `(p1, p2)` are valid in `let`, `for` and `match`. They nest, and `_` may stand inside.
- The compiler implements `Equal`, `Compare`, `Ord`, `Hash`, `Clone`, `Default` and `Debug` for tuples, element by element, with no limit on size, when every element has them. Comparison is lexicographic.
- A tuple is `Copy` when its elements are.
- Elements must have a size. See 4.11.
- The layout of a tuple is unspecified. A fixed layout needs a `struct` with `@layout`.
- `impl Trait on (A, B)` is valid for a fixed number of elements, including generic ones: `impl<A, B> Trait on (A, B)`.
- A tuple of a public API fixes the order of its elements in the interface. A struct with named fields is the better tool for more than three elements.

```ofan
# compiles
fn divmod(a: i32, b: i32) -> (i32, i32) { (a / b, a % b) }

fn main() {
    let (q, r) = divmod(17, 5);        # destructures
    let pair = divmod(17, 5);
    let q2 = pair.0;                   # by position
    let t: (i32, f32) = (1, 2.0);      # each element takes the type its use requires
    let nested = ((1, 2), 3);
    let x = nested.0.1;                # 2
    let same = (1, 2) == (1, 2);
    let less = (1, 'a') < (1, 'b');
}
```

```ofan
# error: write `void`; `()` is not a type or a value
fn main() {
    let u = ();
}
```

```ofan
# error: there are no one-element tuples
#   help: use the plain value, or a struct
fn main() {
    let w = (5,);
}
```

```ofan
# error: `(i32, i32)` has 2 elements, and index 2 is out of range
fn main() {
    let pair = (1, 2);
    let z = pair.2;
}
```

---

## 4.9 `void` and `never`

`void` is the type with one value, and `never` is the type of expressions that do not complete.

### `void`

- `void` has exactly one value, also written `void`.
- A function with no result omits `->`. Writing `-> void` is an error that suggests omitting it.
- `void` is valid as a type argument: `Checked<void, E>`. Success without data is `Ok(void)`.
- These expressions have type `void`: a block with no final value, an `if` without `else`, an assignment, `while` and `for`.
- `return;` returns `void` from the function. The expression `return;` itself has type `never`.
- A `loop` has type `void` when a `break` leaves it, and `never` when none does.

```ofan
# compiles
fn log(msg: &str) {
    print(msg);
}
fn main() {
    log("hi");
    let v = log("again");     # v is void
}
```

```ofan
# error: a function with no result leaves out `-> void`
#   help: `fn log(msg: &str) { ... }`
fn log(msg: &str) -> void {
    print(msg);
}
fn main() {}
```

### `never`

- `never` is the type of expressions that do not complete: `return`, `break`, `continue`, a `loop` without `break`, and calls to functions that return `never`.
- An expression of type `never` may stand where any type is expected.
- `never` is valid as a type argument and as the binding of an associated type: `Checked<String, never>`.
- A variant whose payload has type `never` cannot be built.
- A `match` is exhaustive without an arm for `never`. An arm for it is allowed.
- `?` on a `Checked<T, never>` converts nothing.
- A function declared `-> never` whose body can return is a compile error.

```ofan
# compiles
fn die(msg: &str) -> never {
    panic(msg)
}

fn main() {
    let opt: Option<i32> = Some(3);
    let n: i32 = match opt {
        Some(n) => n,
        None => return,            # `return` has type never
    };
    let m: i32 = if n > 0 { n } else { die("not positive") };
}
```

---

## 4.10 Function types and closures' types in summary

`fn(A, B) -> R` is the type of a function pointer, and closures have types that cannot be written.

```ebnf
fn-type = "fn" , "(" , [ type , { "," , type } ] , ")" , [ "->" , type ] ;
```

- The result is `void` when `->` is omitted.
- A function item converts to its function pointer type where the expected type is known. So does a closure with no captures.
- A closure with captures where `fn(A) -> R` is expected is an error. The help suggests `F needs Fn<fn(A) -> R>`.
- `Fn<S>`, `FnMut<S>` and `FnOnce<S>` are traits. `S` is a function type that gives the signature: `F needs Fn<fn(i32) -> i32>`.
- `Fn<S>` implies `FnMut<S>`, which implies `FnOnce<S>`.
- Functions, closures and function pointers can satisfy them. So can `&F` when `F` is `Fn<S>`, `&mut F` when `F` is `FnMut<S>`, and `Box<F>` with the kind of `F`. `F` may be a `dyn`. Only the compiler implements them.
- Function pointer types are invariant in their regions. See Part 6.
- In a function type, an untagged `&` stands for every region. This holds in a field or an alias as well.
- A function type whose result may come from two inputs is an error. The help is a trait method with a tag.
- A call through a field is written with parentheses: `(op.run)(3)`. `op.run(3)` is always a method call. The error for it says that `run` is a field and shows the parenthesized form.

```ofan
# compiles
fn double(x: i32) -> i32 { x * 2 }
alias ParseFn = fn(&str) -> Option<i64>;
struct Op { name: &static str, run: fn(i32) -> i32 }

fn parse_len(s: &str) -> Option<i64> { Some(s.len() as i64) }
fn apply_twice<F needs Fn<fn(i32) -> i32>>(f: F, x: i32) -> i32 { f(f(x)) }

fn main() {
    let f: fn(i32) -> i32 = double;
    let g: fn(i32) -> i32 = fn(x) { x + 1 };    # no captures
    let p: ParseFn = parse_len;
    let op = Op { name = "double", run = double };
    let y = (op.run)(3);
    let base = 10;
    let add = copy fn(x: i32) { x + base };      # base stays usable
    let z = apply_twice(add, 1);
}
```

```ofan
# error: `run` is a field of `Op`, not a method
#   help: `(op.run)(3)`
fn double(x: i32) -> i32 { x * 2 }
struct Op { run: fn(i32) -> i32 }
fn main() {
    let op = Op { run = double };
    let y = op.run(3);
}
```

```ofan
# error: this type accepts only functions without captures
#   help: take `F needs Fn<fn(i32) -> i32>` instead
fn main() {
    let k = 3;
    let f: fn(i32) -> i32 = fn(x) { x + k };
}
```

### Closure types

- A closure is written `fn(params) body`. Its type has no name and cannot be written. A closure cannot call itself.
- Its parameter types come from its expected type. Elsewhere they are written: `fn(x: i32) { x + base }`.
- Its kind follows its body. A closure that moves a capture out is `FnOnce`. One that mutates a capture is `FnMut`. Any other is `Fn`.
- A closure is `Copy` when all its captures are, except one that mutates a capture it holds by value.
- Captures, `move fn` and `copy fn` are described in Part 5. A closure that is returned has an opaque type or a `Box<dyn ...>` (see 4.11).

---

## 4.11 `dyn` trait objects, opaque types and unsized types

`dyn Trait` is a value of any type that implements a trait, `needs` in a return type hides a type, and some types have no size known at compile time.

### `dyn`

```ebnf
dyn-type = "dyn" , [ region ] , trait-bound ;
```

- `dyn T` names one trait. It has no size and appears only behind `&`, `&mut` or `Box`.
- Several traits in one object type are not valid. A trait with supertraits does that job.
- `dyn (Tr + Send)`, `dyn (Tr + Share)` and `dyn (Tr + Send + Share)` name an object type that is `Send`, `Share` or both. A bare `dyn Tr` is neither. A `dyn (Tr + Send)` converts to `dyn Tr`.
- Every associated type of the trait must be bound with `with`: `&mut dyn Iterator with Item = i32`. A missing binding is an error that names it.
- A method is callable through `dyn` when its receiver is `self` or `mut self`, it has no generic parameters and no requirement entries, and `Self` does not appear in its parameters or its result.
- A `move self` method is callable on a `Box<dyn T>`. It consumes the box.
- The other methods exist but cannot be called through `dyn`. The error names the method and suggests the concrete type.
- A trait with no callable method is an error at `dyn T`. So `Clone`, `Hash` and `Default` cannot be used as `dyn`.
- `&T`, `&mut T` and `Box<T>` convert to `&dyn Tr`, `&mut dyn Tr` and `Box<dyn Tr>` when `T` implements `Tr`. The expected type must be known, at the places listed in 4.5.
- One place applies one conversion: the `dyn` conversion or a reference conversion, not both.
- Dropping a `Box<dyn T>` drops the concrete value.
- The layout of the pointer and of the dispatch table is unspecified.

```ofan
# compiles
trait Shape {
    fn area(self) -> f64;
    fn scaled(self, k: f64) -> Self;      # exists, but cannot be called through dyn
}
struct Circle { r: f64 }
struct Square { side: f64 }
impl Shape on Circle {
    fn area(self) -> f64 { 3.14 * self.r * self.r }
    fn scaled(self, k: f64) -> Circle { Circle { r = self.r * k } }
}
impl Shape on Square {
    fn area(self) -> f64 { self.side * self.side }
    fn scaled(self, k: f64) -> Square { Square { side = self.side * k } }
}

fn total(shapes: &[Box<dyn Shape>]) -> f64 {
    let mut sum = 0.0;
    let mut i = 0;
    while i < shapes.len() { sum += shapes[i].area(); i += 1; }
    sum
}

fn main() {
    let mut shapes: Vec<Box<dyn Shape>> = Vec::new();
    shapes.push(Box::new(Circle { r = 1.0 }));     # Box<Circle> becomes Box<dyn Shape>
    shapes.push(Box::new(Square { side = 2.0 }));
    print(total(&shapes));
}
```

```ofan
# error: `Twin` has no method that can be called through `dyn`: `twin` returns `Self`
trait Twin { fn twin(self) -> Self; }
fn use_it(t: Box<dyn Twin>) {}
fn main() {}
```

```ofan
# error: the associated type `Item` of `Iterator` is not bound
#   help: `&mut dyn Iterator with Item = i32`
fn use_it(it: &mut dyn Iterator) {}
fn main() {}
```

```ofan
# compiles
fn sum_all(it: &mut dyn Iterator with Item = i32) -> i32 {
    let mut t = 0;
    while let Some(x) = it.next() { t += x; }
    t
}
fn main() {}
```

Level 2: a `dyn` type has a region for the data it holds. `dyn r1 T` names it, as `&r1 T` does. In a signature or a field, an unnamed region directly behind `&` or `&mut` is the region of that reference, and anywhere else it is `static` (`Box<dyn T>`). In a body it is inferred. Part 6 describes it.

### Opaque return types

- `needs Bounds` in the return type of a function with a body denotes an anonymous type chosen by the body. The caller knows only the listed requirements.
- It may also stand inside the arguments of the return type: `Checked<needs Iterator with Item = i32, E>`. Each occurrence is its own type.
- Requirement entries are written in the function's `<...>` list, not in the opaque type.
- Every return path, `return` and `?` included, must produce the same concrete type. Otherwise the error names both types and suggests `Box<dyn ...>`.
- Only the declared requirements are visible. A property such as `Copy`, `Send` or `Share` that the compiler infers for the hidden type is not, unless it is a requirement.
- All type parameters in scope are captured.
- A recursive function cannot return an opaque type that contains its own result.
- An opaque type is valid only in the return type of a function or method with a body. It is not valid in parameters, fields, `let`, aliases or trait method signatures.
- Two calls of one function with the same type arguments give the same type. The types of different functions differ.
- An opaque value converts to `&dyn T`, `&mut dyn T` or `Box<dyn T>` when `T` is one of its requirements and allows `dyn`.
- Opaque types are invariant in their regions.

```ofan
# compiles
fn adder(n: i32) -> needs Fn<fn(i32) -> i32> { copy fn(x) { x + n } }

fn squares(n: u32) -> needs Iterator with Item = u32 {
    (0..n).map(fn(i) { i * i })
}

fn main() {
    let add3 = adder(3);
    let y = add3(4);
}
```

```ofan
# error: the return paths have different types
#   help: return `Box<dyn Iterator with Item = i32>`
fn numbers(flag: bool) -> needs Iterator with Item = i32 {
    if flag { (0..3) } else { (0..3).map(fn(i) { i * 2 }) }
}
fn main() {}
```

Level 2: when the hidden type borrows from two or more inputs, the region is named: `needs r1 Iterator with Item = &r1 i32`. In a method, an unnamed region comes from `self`. Such a value converts to `Box<dyn r1 T>`, never to the `static` `Box<dyn T>` of a signature. See Part 6.

### Unsized types

- `str`, `[T]`, `dyn T`, `Formatter`, `OsStr` and `Path` have no size known at compile time.
- Such a value exists only directly behind `&`, `&mut` or `Box`. It cannot be a local, a parameter, a result, an element or a field.
- `Sized` is a trait with no methods. The compiler implements it for every sized type. A user cannot implement it or use it as `dyn`.

Level 2: a type parameter of a function, impl or trait may stand for an unsized type when its declaration uses it only behind `&`, `&mut` or `Box`, and no requirement needs a sized type.

- Any other use makes the parameter sized: a parameter or result of type `T`, an element of a tuple, array or slice, an argument of another type such as `Option<T>`, or `impl Trait on T`.
- The parameters of a `struct` or `enum` are always sized.
- `T needs Sized` makes any parameter sized.
- A body never changes what a caller may pass. A body that needs the size of a parameter that may be unsized is an error that suggests `T needs Sized`.
- A method that takes or returns `Self` by value exists only when `Self` is sized. A method with a `move self` receiver exists for an unsized `Self` and is called on a `Box<Self>`.
- A trait needs a sized `Self` when a required method does, when a supertrait does, or when it says `needs Sized`. `Clone` and `Default` do. `Equal`, `Hash`, `Iterator` and the `Fn` traits do not.
- An impl of a trait on an unsized type is an error only when the trait needs a sized `Self`.
- `dyn T` implements `T` when every required method of `T` and its supertraits can be called through `dyn`.
- The sizedness inferred for a public item is part of its interface.

```ofan
# compiles
trait Named { fn name(self) -> &str; }
struct Person { name: String }
impl Named on Person { fn name(self) -> &str { &self.name } }

fn name_len<T needs Named>(x: &T) -> usize { x.name().len() }   # T only behind &: may be unsized
fn twice<T needs Clone>(x: T) -> (T, T) { (x.clone(), x) }       # T by value: sized

fn main() {
    let p = Person { name = String::from("Ana") };
    let a = name_len(&p);
    let boxed: Box<dyn Named> = Box::new(Person { name = String::from("Bo") });
    let b = name_len(&*boxed);                                   # T is dyn Named
}
```

```ofan
# error: `size_of::<T>()` needs the size of `T`, but `T` can be unsized: it appears only behind `&` in the signature
#   help: if this function needs a sized `T`, write `<T needs Sized>`
use std::mem::size_of;
fn bytes<T>(x: &T) -> usize { size_of::<T>() }
fn main() {}
```

---

## 4.12 Copy and Move types in summary

A `Copy` type is duplicated when it is used again, and any other type is moved.

- A type is `Copy` when all its parts are `Copy` and it has no `Drop`.
- These are `Copy`: numbers, `bool`, `char`, `void`, `never`, shared references, raw pointers, function pointers and function items. So are the tuples, arrays, structs, enums and closures made of `Copy` parts.
- There is no size limit.
- `&mut T`, `Box<T>`, `String` and `Vec<T>` are not `Copy`.
- The library types `Marker<T>` and `Handle<T>` are `Copy` for every `T` (see 6.1).
- The compiler infers `Copy` for a struct or enum from its fields. No marker is needed.
- `move struct` and `move enum` make a type never `Copy`.
- `copy struct` and `copy enum` state in the signature that the type is `Copy` exactly when all its type parameters are. The compiler checks the fields. The error names the field that is not `Copy`.
- An exported struct or enum writes `copy` or `move`.
- A type with a `Drop` impl is never `Copy`. `impl Drop` is valid only on a type of the same package, and it names the type with all its own parameters.
- `T needs Copy` is a valid requirement. Only the compiler grants it.
- Regions never decide whether a type is `Copy`.
- `copy x` is a prefix operator that makes a visible copy of a `Copy` value. It is never a deep copy. A deep copy is `.clone()`.
- A type that is `Copy` also has `Clone`, and its `clone` is the copy.
- A copy of more than 16 scalars made without a mark is a warning, only when the place is used again afterwards. It never changes which programs compile.
- A binding that copies a value out of a mutable place and then changes the copy is a warning that names the source.
- An iterator type that would be `Copy` is an error that asks for `move struct` or `move enum`, because a copied iterator repeats its position.
- An unmarked struct or enum that would be `Copy` and holds a raw pointer is an error that asks for `move` or `copy`.
- A hand-written `impl Clone` on a type that is `Copy` for every argument is an error.
- The rules for use after a move, partial moves and borrows are in Part 6. Drop is in Part 7.

```ofan
# compiles
struct Vec3 { x: f32, y: f32, z: f32 }       # Copy, with no marker
move struct Ticket { id: u32 }               # never Copy

fn main() {
    let v = Vec3 { x = 1.0, y = 2.0, z = 3.0 };
    let a = v;
    let b = v;                               # v is still usable
    let grid: [1024 of u8] = [1024 of 0];
    let g = copy grid;                       # the copy is written: no warning
    let t = Ticket { id = 1 };
    let u = t;                               # moved
}
```

```ofan
# error: `a` was moved on line 3
#   help: `a.clone()` if you need two independent values
fn main() {
    let a = String::from("ana");
    let b = a;
    print(a);
}
```

```ofan
# compiles
# warning: this copies 1024 scalars without a mark
#   help: `copy grid` to keep the copy, `&grid` to borrow, or `move struct` on the type that holds it
fn main() {
    let grid: [1024 of u8] = [1024 of 0];
    let g2 = grid;
    let n = grid[0];
}
```

```ofan
# compiles
# warning: this changes a copy of `counters[1]`; `counters[1]` stays the same
#   help: `let c = &mut counters[1];` to change the element, or `copy counters[1]` if the copy is intended
struct Counter { hits: u32, misses: u32 }
fn main() {
    let mut counters = [4 of Counter { hits = 0, misses = 0 }];
    let mut c = counters[1];
    c.hits += 1;
}
```

```ofan
# error: `Countdown` would be Copy, and a copied iterator repeats its position
#   help: `move struct Countdown { n: u32 }`
struct Countdown { n: u32 }
impl Iterator on Countdown with Item = u32 {
    fn next(mut self) -> Option<u32> { None }
}
fn main() {}
```

---

## 4.13 Layout and size: what is specified

Ofan leaves the layout of a type unspecified unless it says otherwise, and a short list of sizes is guaranteed.

### What is specified

- `usize` and `isize` have the width of a data pointer.
- A `char` is stored in 32 bits.
- `Option<P>` has the size and alignment of `P` when `P` is `&T`, `&mut T`, `Box<T>`, a function pointer `fn(A) -> R` or an `extern "C" fn(A) -> R`. This holds for sized and unsized `T`: `Option<&str>` is two words.
- That is a guarantee. `size_of` in a constant can observe it. The list can only grow. The library may document more of its own types, such as `Rc<T>`.
- Which bits stand for `None` is unspecified, except that `Option<extern "C" fn(...)>` uses the null pointer (see Part 9).
- Other uses of unused bit patterns (in a `bool`, a `char` or an enum) are allowed and never guaranteed.
- `Option<u32>` takes a tag. There are no non-zero integer types in version 1.
- The valid values of each type, and what is undefined behavior, are in Part 9. For example, a `bool` is 0 or 1, and a reference is never null.

```ofan
# compiles
use std::mem::size_of;
struct Node { value: i32, next: Option<Box<Node>> }    # `next` is one pointer wide
struct Button { label: String, on_click: Option<fn()> } # one pointer, no tag

fn main() {
    assert(size_of::<Option<&i32>>() == size_of::<&i32>());
    assert(size_of::<Option<Box<i32>>>() == size_of::<Box<i32>>());
}
```

### Structs and tuples

- Without `@layout`, the layout of a struct or tuple is unspecified. The compiler may reorder fields. For one compiler version and target it is deterministic.
- `@layout(c)`, `@layout(packed)` and `@layout(align = N)` fix the layout of a struct. Every mode keeps declaration order. See 2.5.
- Reading a field offset or reinterpreting a value as bytes needs `@layout` on the struct. Either one without it is a compile error.
- A struct passed by value across `extern`, or used as a field of one, needs `@layout(c)`. See Part 9.
- The size of a type without `@layout` is not covered by the version rules of a package.

```ofan
# compiles
@layout(c)
struct Rect { x: i32, y: i32, w: i32, h: i32 }
fn main() {}
```

Level 3: sizes and layout belong to code that talks to hardware or foreign code. Most programs never need them.

### Enum representation and discriminants

- An enum is field-less when no variant has a payload.
- Each variant of a field-less enum has a discriminant: an integer of the enum's discriminant type. That type is the one named by `@layout(tag = T)`, otherwise `i32`.
- A variant may write its discriminant as a constant expression of that type: `Load = 0x10`. The expression may not name a variant of its own enum.
- A variant with no written value takes the previous value plus one. The first takes 0.
- Two variants with one value, a value that does not fit the type, and an implicit value that overflows are errors that name the variants.
- An enum with a payload in any variant writes no discriminants.
- `e as T`, with `e` a field-less enum and `T` an integer type, gives the discriminant, converted as in 4.3. It is a constant expression when `e` is one.
- `as` from an enum with payloads, or to a float, `bool` or `char`, is an error.
- No integer converts to an enum with `as`. The error suggests `derive TryFrom on E;`.
- `derive TryFrom on E;` is valid only on a field-less enum. It makes `E::try_from(x)`, where `x` has the discriminant type. The error for another value is `NoVariant<D>`, which holds the value. See Part 10.
- `E::try_from(x)` with `x` of another integer type is a missing-impl error. Its help writes `E::try_from(x as D)` with `D` written out.
- `@layout(tag = T)`, with `T` one of `u8`, `u16`, `u32`, `u64`, `i8`, `i16`, `i32`, `i64`, `usize` and `isize`, is valid only on a field-less enum. The enum then has the size and alignment of `T`, and its bits are the discriminant.
- It is the only `@layout` valid on an enum in version 1. `@layout(c)`, `packed` and `align`, and any `@layout` on an enum with payloads, are errors.
- Without `@layout`, the size and bits of an enum are unspecified. Only `as` reads its discriminant.
- An enum value whose bits name no variant is invalid. A C enum crosses as its integer and becomes an enum through `try_from`.
- The discriminants of a `pub` enum are interface when every variant writes one, when the enum derives `TryFrom`, or when it has `@layout(tag = T)`. From another package, `as` on an enum is valid only then.
- Derived `Compare`, `Ord` and `Hash` follow declaration order, not discriminant values.

```ofan
# compiles
@layout(tag = u8)
pub copy enum Opcode { Nop = 0x00, Load = 0x10, Store = 0x11, Halt = 0xFF }
derive Equal, Debug, TryFrom on Opcode;

enum Tile { Empty, Wall, Water = 10, Lava }    # 0, 1, 10, 11, of type i32

fn decode(byte: u8) -> Option<Opcode> {
    match Opcode::try_from(byte) { Ok(op) => Some(op), Err(_) => None }
}

fn main() {
    let byte = Opcode::Load as u8;             # 0x10
    let n = Tile::Lava as usize;               # 11
    let op = decode(0x11);
}
```

```ofan
# error: `as` converts only an enum whose variants have no fields; `Shape::Circle` has one
#   help: a `match` that gives the number of each variant
enum Shape { Circle(f32), Square(f32) }
fn main() {
    let k = Shape::Circle(1.0) as u8;
}
```

```ofan
# error: an integer never converts to an enum with `as`, because most integers name no variant
#   help: `derive TryFrom on Tile;` and `Tile::try_from(3)`
enum Tile { Empty, Wall }
fn main() {
    let t = 3 as Tile;
}
```

```ofan
# error: `Low` and `High` have the same discriminant 1
enum Level { Low = 1, High = 1 }
fn main() {}
```

```ofan
# error: `@layout(c)` is not valid on an enum in version 1
#   help: `@layout(tag = i32)`, or the integer type of the C header; C reads the value as that integer
@layout(c)
enum Mode { Off, On }
fn main() {}
```

### Movability

- A move or a copy copies the bytes of the value to its new place. It runs no user code. There are no move constructors and no copy constructors.
- After a copy both places hold the value. After a move, the place moved from holds no value and is not dropped.
- Moving the content out of a `Box` (`*b`) consumes the box. Its allocation is freed without dropping the content.
- Every type can be moved. A value can be moved whenever no borrow of it is live.
- A value that borrows from itself stays borrowed, so it cannot be moved while that borrow lives.
- A raw pointer to a value does not follow it when it moves. An address stays fixed only while the value is borrowed, or kept in a place that is not moved: a `static`, the content of a `Box`, or a local that the code does not move.
- No later feature adds a type that cannot be moved, or code that runs on a move.

```ofan
# error: `names` is moved while `first` still borrows it
#   help: use `first` before the move, or clone what you need
fn main() {
    let a = String::from("ana");
    let b = a;                     # the bytes of `a` are copied to `b`; no code runs
    let mut names = Vec::new();
    names.push(b);
    let first = &names[0];
    let other = names;
    let n = first.len();
}
```
