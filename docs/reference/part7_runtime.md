## Part 7. Runtime semantics

This part describes what happens while a program runs: how failures end it, what the checks of the language fail on, when values are cleaned up, how errors travel, how the program exits and how assertions behave. The syntax of the operators and of `?` is in Part 5; the rules for borrows and moves are in Part 6.

---

## 7.1 Runtime failures and the panic handler

A runtime failure calls the panic handler, which reports it and ends the program; there is no unwinding and no way to catch a failure.

### What fails

These are runtime failures:

- integer `+`, `-` and `*` whose result does not fit the type, and unary `-` on the minimum value (see 7.2);
- integer division or remainder by zero, and `MIN / -1` and `MIN % -1`;
- a shift by a negative amount, or by the width of the type or more;
- an index that is out of range, and a slice or `str` range that is out of range;
- an index into an `Arena` with a handle that names nothing in it (see 6.10);
- a call to `panic`;
- a failed assertion, and `unreachable()` and `todo()` (see 7.6);
- `unwrap` and `expect` on `None` or `Err`;
- stack overflow, where the target can detect it;
- allocation failure;
- a write error of `print`, `print_inline` or `eprint` other than a closed pipe;
- the failures that library functions state, such as `pow` on overflow (see 7.2), `Arena::insert` with no position left, `Arena::with_capacity` over the limit, and `read_line` on a read error (see Part 10).

A closed pipe on standard output ends the program at once, with no message. Its exit status is the one of a program ended by a broken pipe (on Unix, the status of `SIGPIPE`).

Failures are bugs, not control flow. An expected failure is an `Option` or a `Checked` (see 7.4).

```ofan
# panics
fn at(v: &Vec<i32>, i: usize) -> i32 {
    v[i]          # the message gives the index, its type and the length
}

fn main() {
    let v: Vec<i32> = Vec::new();
    let x = at(&v, 3);
}
```

```ofan
# panics
fn ratio(a: i32, b: i32) -> i32 {
    a / b
}

fn main() {
    let r = ratio(7, 0);
}
```

```ofan
# panics
fn main() {
    panic("the state table is corrupt");
}
```

### The panic handler

The panic handler is a function whose result type is `never`.

- The default handler reports the message and the source location, then ends the program abnormally.
- `panic(msg)` takes any `Display` value. A failure in `panic`, an assertion, `unwrap`, `expect`, indexing and the other library functions marked for it carries the location of the code that called them, not a line inside the library (see 7.6).
- With `std`, the default handler also reports the name of the failing thread, and after the message and the location it prints a backtrace of that thread. The backtrace hides the frames of the failure machinery.
- `OFAN_BACKTRACE=0` turns the backtrace off. `OFAN_BACKTRACE=full` shows every frame.
- With `std`, the default handler flushes standard output before it ends the program, unless the output buffer is in use (see 7.5).
- With `std`, the default handler ends the whole process from any thread. `join` never returns a failed thread, and there is no poisoning.

### No unwinding

- A failure does not run destructors. Locals, temporaries and fields of the failing function and of its callers are not dropped (see 7.3).
- No code can catch a failure. No function, attribute or library call turns a failure into a value.
- Global values are never dropped.
- Code that must restore global state after a failure (terminal mode, a display, peripherals) does it from a replacement panic handler.
- After a failure in `unsafe` code, no cleanup runs, and other threads and interrupt handlers keep running until the process ends. Data they can reach must be valid at every point where a failure can happen, or be behind a lock that the failing thread holds.

```ofan
# panics
struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print(f"drop {self.name}"); }
}

fn main() {
    let g = Noisy { name = String::from("guard") };
    panic("stop");
    # the text "drop guard" is never printed
}
```

### Replacing the handler

Level 2: the attribute `@panic_handler` marks the function that replaces the default handler.

- The handler is a function `fn(info: &PanicInfo) -> never`. `PanicInfo` has `message()` and `location()` and implements `Display`, which writes the message, ` at `, and the location (see 7.6).
- At most one `@panic_handler` may exist in a whole program, its dependencies included. Two are an error that names both places. With none, the default handler stays (with `std`).
- A program without `std` must give one.
- A replacement handler does its own flushing of standard output.
- A failure while the same thread, or the same interrupt context, is already running the panic handler traps at once. This holds on every target and with any handler, default or replaced.
- A failure in another thread or interrupt context calls the handler again. A handler may run in several contexts at once and must be sound for that.
- If a replacement handler parks its thread instead of ending the process, the locks that thread holds stay held. That is a deadlock, not undefined behavior.

```ofan
# compiles
use std::panic::PanicInfo;
use std::process::abort;

@panic_handler
fn on_failure(info: &PanicInfo) -> never {
    eprint(f"fatal: {info}");
    abort()
}

fn main() {
    print("started");
}
```

---

## 7.2 Integer overflow at run time

A plain integer `+`, `-` or `*` fails when its result does not fit the type, in every build.

The operators and their suffixed forms are described in 5.2. This chapter says what fails and when.

- Integer `+`, `-` and `*` fail on overflow. So do `+=`, `-=` and `*=`.
- Unary `-` fails on the minimum value of a signed type.
- `/` and `%` fail when the divisor is zero, and on `MIN / -1` and `MIN % -1`.
- `<<` and `>>` fail when the amount is negative or not less than the width of the type. They never fail because bits are discarded.
- An index fails when it is not less than the length, or is negative. The index is compared by value with the length. Nothing is truncated first.
- No build mode, flag or profile changes any of this. The checks are the same in a debug build and in a release build.
- The suffixed forms never fail: `+% -% *%` wrap modulo 2^N, and `+| -| *|` saturate at the bounds. Unary `-%` leaves the minimum as it is, and `-|` gives the maximum.
- Casts with `as` never fail. Between integer types they keep the low bits (see 5.2 for the other casts).
- Floating point never fails. It follows IEEE 754 (see 5.2).
- A constant expression that overflows with a plain operator is a compile error, not a run-time failure. So is a constant shift amount that is negative or too large, and a constant index known to be invalid.
- The message of an overflow names the operands, the type and the location. Its help suggests `+%` or `+|`.
- The library function `pow` fails on overflow as `*` does, and `abs` of the minimum value fails as unary `-` does. `next_power_of_two` fails on overflow, and `div_euclid`, `rem_euclid` and `mul_mod` fail on a zero divisor. `wrapping_pow` and `saturating_pow` never fail.
- The library functions `checked_add`, `checked_sub`, `checked_mul`, `checked_div`, `checked_rem`, `checked_neg`, `checked_pow`, `checked_shl` and `checked_shr` do not fail. They return `Checked<T, Overflow>`. A zero divisor, `MIN / -1` and a shift by the width or more give `Err(Overflow)` there.

```ofan
# panics
fn last_index(v: &Vec<i32>) -> usize {
    v.len() - 1       # fails on an empty list: 0 - 1 does not fit usize
}

fn main() {
    let v: Vec<i32> = Vec::new();
    let i = last_index(&v);
}
```

```ofan
# panics
fn negate(x: i8) -> i8 {
    -x
}

fn main() {
    let n = negate(-128);      # 128 does not fit i8
}
```

```ofan
# panics
fn shift(x: u8, n: u32) -> u8 {
    x << n
}

fn main() {
    let r = shift(1, 8);       # 8 is the width of u8
}
```

```ofan
# compiles
fn main() {
    let a: u8 = 250;
    let b: u8 = 10;
    print(f"{a +% b} {a +| b}");           # 4 255
    match a.checked_add(b) {
        Ok(sum) => print(f"{sum}"),
        Err(e) => print("does not fit u8"),
    }
}
```

Two cases need care.

- A difference of timestamps fails when the counter wraps. Use `-%` or a library time type.
- A program that reads untrusted input should use the `checked_` functions, because a failure ends the process.

---

## 7.3 Deterministic cleanup: `Drop`

When an owned value goes out of scope without having been moved, it is dropped at that point, and a type may run its own code first by implementing `Drop`.

```ebnf
drop-impl = "impl" , [ generics ] , "Drop" , "on" , type , "{" , "fn" , "drop" , "(" , "mut" , "self" , ")" , block , "}" ;
```

### The `Drop` trait

- `Drop` is in the prelude. Its method is `fn drop(mut self)`.
- `impl Drop` is valid only on a struct or enum of the same package. It names the type with its own parameters, and with no bounds other than those the type declares (see 3.6).
- A type with `Drop` is always `Move`. `copy` on it is a compile error.
- `x.drop()` is a compile error. A value is dropped by scope, or early with the function `drop(x)`.
- When a value is dropped, its `drop` runs first. Then its fields are dropped, in declaration order.
- `Vec`, `String`, `HashMap` and `Box` free their memory and drop their elements. `Box` is known to the compiler.
- A type with `Drop` uses regions as Part 6 says. The errors name the point where the value is dropped.

### When values are dropped

Cleanup runs on every normal exit of a scope: the end of a block, `return`, `break`, `continue` and `?`. It does not run after a runtime failure (see 7.1), and it does not run for global values at program exit.

- Locals are dropped in reverse order of declaration. Then the parameters are dropped, in reverse order of declaration.
- The elements of an array or a `Vec` are dropped in index order.
- A temporary is dropped at the end of its full statement. The temporaries of one statement are dropped in reverse order of creation.
- The value that a `match` inspects lives to the end of the `match`.
- The temporaries of the expression of an `if let` live to the end of the `if let`, its `else` included. Those of a `while let` live to the end of the iteration that evaluated them.
- The temporary of the condition of an `if` or a `while` is dropped as soon as the condition has been evaluated.
- A temporary of the final expression of a block is dropped when the block ends, before the block's locals, in reverse order of creation. This holds for the body of a function too.
- When a format literal is the value of a `let` initializer, the temporaries that hold the values of its computed holes are dropped as locals of that `let`, just after its bindings, in reverse order of creation. They are dropped only on the paths where the literal was evaluated (see 5.11).
- The values that a closure captures by move are its fields. When the closure is dropped, they are dropped in the order of their first use in its body.
- Assigning to a place that holds a value evaluates the right side, then drops the old value, then stores the new one. The first assignment of a variable declared without a value drops nothing.
- A value moved on only some paths is dropped on the others. The compiler tracks this for whole values and for moved paths.

```ofan
# compiles
struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print(f"drop {self.name}"); }
}

fn make(name: &str) -> Noisy {
    Noisy { name = String::from(name) }
}

fn main() {
    let a = make("a");
    let b = make("b");
    print("end of main");
}
# end of main
# drop b
# drop a
```

```ofan
# compiles
struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print(f"drop {self.name}"); }
}

struct Pair { first: Noisy, second: Noisy }

impl Drop on Pair {
    fn drop(mut self) { print("drop pair"); }
}

fn make(name: &str) -> Noisy {
    Noisy { name = String::from(name) }
}

fn main() {
    let p = Pair { first = make("first"), second = make("second") };
}
# drop pair
# drop first
# drop second
```

```ofan
# compiles
struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print(f"drop {self.name}"); }
}

fn make(name: &str) -> Noisy {
    Noisy { name = String::from(name) }
}

fn both(p: Noisy, q: Noisy) {
    let l = make("local");
}

fn main() {
    both(make("p"), make("q"));
    let mut v: Vec<Noisy> = Vec::new();
    v.push(make("x0"));
    v.push(make("x1"));
}
# drop local
# drop q
# drop p
# drop x0
# drop x1
```

```ofan
# compiles
struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print(f"drop {self.name}"); }
}

fn make(name: &str) -> Noisy {
    Noisy { name = String::from(name) }
}

fn tail() -> usize {
    let local = make("local");
    print(f"{local.name}");
    make("temp").name.len()
}

fn main() {
    let n = make("t").name.len();          # the temporary is dropped here
    print("after the let");
    match make("m") {
        _ => print("in the arm"),
    }                                      # the scrutinee is dropped here
    if make("c").name.len() > 0 {          # the condition's temporary is dropped first
        print("then");
    }
    let k = tail();
}
# drop t
# after the let
# in the arm
# drop m
# drop c
# then
# local
# drop temp
# drop local
```

```ofan
# compiles
struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print(f"drop {self.name}"); }
}

fn make(name: &str) -> Noisy {
    Noisy { name = String::from(name) }
}

fn main() {
    let mut slot = make("old");
    slot = make("new");        # `make` runs, then `old` is dropped, then `new` is stored
    print("assigned");
}
# drop old
# assigned
# drop new
```

### `drop` and `forget`

- `drop(x)` is in the prelude. It moves `x` into the function, so `x` is dropped at once. It has no result.
- `forget(x)` is `std::mem::forget` (`core::mem::forget` in a package without `std`). It consumes `x` without running `drop`, and without dropping the fields. The value is leaked.
- After either call, `x` is moved, and using it is an error.

```ofan
# compiles
use std::mem::forget;

struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print(f"drop {self.name}"); }
}

fn make(name: &str) -> Noisy {
    Noisy { name = String::from(name) }
}

fn main() {
    let a = make("a");
    let b = make("b");
    drop(a);
    forget(b);
    print("end");
}
# drop a
# end
```

### Drop and moves

- A moved value is not dropped where it was moved from. It is dropped where it now lives.
- A move on some paths: the value is dropped at the end of the scope on the paths that did not move it.
- Moving a field out of a type with `Drop` is a compile error. A `Copy` field can be read.
- Parts of a value that were moved out of a type without `Drop` are not dropped again. The parts that were not moved are dropped in declaration order at the end of the scope (see Part 6).
- `..base` in a struct literal with a type that has `Drop` is an error unless every field taken is `Copy` (see 5.4).

```ofan
# compiles
struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print(f"drop {self.name}"); }
}

fn make(name: &str) -> Noisy {
    Noisy { name = String::from(name) }
}

fn maybe(flag: bool) {
    let a = make("a");
    if flag { drop(a); }
    print("end of maybe");
}

fn main() {
    maybe(true);       # drop a, end of maybe
    maybe(false);      # end of maybe, drop a
}
```

```ofan
# error: cannot move the field `a.name` out of `Noisy`, which implements `Drop`
struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print("drop"); }
}

fn main() {
    let a = Noisy { name = String::from("a") };
    let n = a.name;
}
```

```ofan
# error: `drop` cannot be called as a method
struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print("drop"); }
}

fn main() {
    let a = Noisy { name = String::from("a") };
    a.drop();
}
```

### The limit of `Drop`

`Drop` is for the normal flow of a program. It is not a safety guarantee: after a failure nothing is cleaned up, `exit` skips it (see 7.5), and `forget` skips it.

---

## 7.4 Errors

An operation that can fail with data returns a `Checked<T, E>`, `?` passes the error up and converts it with `From`, and a `Checked` that is not used is an error.

### `Checked` and `Option`

- `Checked<T, E>` has the variants `Ok(T)` and `Err(E)`. `Option<T>` has `Some(T)` and `None`. Both are in the prelude.
- Success without data is `Ok(void)`.
- Both types are `Copy` exactly when their parameters are.
- Use `Option` for a value that may be absent. Use `Checked` for an operation that may fail with a reason.
- The methods fixed in version 1: `is_some`, `is_none`, `is_ok`, `is_err`, `unwrap`, `expect(msg)`, `map`, `and_then`, `ok_or(e)`, `ok_or_else(f)` (on `Option`), `ok()`, `err()`, `map_err(f)` (on `Checked`), `context(m)` (on `Checked`), `unwrap_or(v)`, `unwrap_or_else(f)` and `unwrap_or_default()` (on `Option` only), `as_ref`, `as_mut`, `take`, `replace`, `filter` and `iter` (on `Option`).
- `unwrap` and `expect` on `None` or `Err` are runtime failures. On a `Checked`, the message writes the error with `Debug`.
- There is no `unwrap_or` on `Checked`. The error gives `.ok().unwrap_or(v)`.

### The `?` operator and conversion

The syntax and the typing of `?` are in 5.10. This chapter adds the run-time order.

- On `Err(e)`, `?` converts `e` to the error type of the enclosing function, then cleans up the locals (see 7.3), then returns.
- If the two error types are the same, nothing is called.
- Otherwise the enclosing error type `E1` must implement `From<E2>`, written `impl From<E2> on E1`. The error names the missing impl and shows the impl to write.
- `From` is a conversion that never fails and loses nothing: `trait From<T> { fn from(value: T) -> Self; }`. A conversion is written `Target::from(x)`. There is no `Into`.
- There is no `From<T> on T`. `?` does not need one.
- An error type of `never` needs no conversion.
- `?` does not convert between `Option` and `Checked`. The library functions `ok_or` and `ok` do.
- In a closure, `?` returns from the closure.
- A conversion that can fail is `TryFrom`, with the result `Checked<Self, Self::Error>`. Between integer types its error is `OutOfRange`.

```ofan
# compiles
struct Noisy { name: String }

impl Drop on Noisy {
    fn drop(mut self) { print(f"drop {self.name}"); }
}

enum AppError { Msg(String) }

impl From<String> on AppError {
    fn from(e: String) -> AppError {
        print("convert");
        AppError::Msg(e)
    }
}

fn parse(n: i32) -> Checked<i32, String> {
    if n < 0 { Err(String::from("negative")) } else { Ok(n) }
}

fn run(n: i32) -> Checked<i32, AppError> {
    let guard = Noisy { name = String::from("guard") };
    let v = parse(n)?;
    print("parsed");
    Ok(v)
}

fn main() {
    let r = run(-1);
}
# convert
# drop guard
```

```ofan
# error: `AppError` does not implement `From<String>`
#   help: write `impl From<String> on AppError { ... }`
enum AppError { Msg(String) }

fn run() -> Checked<void, AppError> {
    let r: Checked<void, String> = Err(String::from("bad"));
    r?;
    Ok(void)
}
```

### The `Error` trait

- `Error` is `core::error::Error` (`std::error::Error` in a package with `std`). It is not in the prelude.
- It is declared `trait Error needs Debug + Display { fn source(self) -> Option<&dyn Error> { None } }`.
- The `Display` of an error is one line that describes this error only. It is in lower case, has no final period (`cannot open file`), and does not repeat its source.
- An error that wraps another returns it from `source`. The chain of causes is walked only by the `Debug` of `AnyError` and by the report of `main` (see 7.5).
- An error type with a readable report needs a hand-written `Display` and an empty `impl Error`. There is no `derive Error`.
- Guideline for libraries: a public error type is an `@open pub enum` or a struct with private fields, implements `Error`, and is never an integer or a `String`.
- The error types of the standard library implement `Error`, `Debug` and `Display`.

```ofan
# compiles
use std::error::Error;
use std::fmt::Formatter;

enum ConfigError { Missing, Bad(i64) }

derive Debug on ConfigError;

impl Display on ConfigError {
    fn fmt(self, f: &mut Formatter) {
        match self {
            ConfigError::Missing => f.write_str("config is missing"),
            ConfigError::Bad(n) => f.write(f"bad value {n}"),
        }
    }
}

impl Error on ConfigError {}

fn main() {
    let e = ConfigError::Bad(3);
    print(f"{e}");
}
```

### `AnyError`

- `AnyError` is in the prelude when the package has `alloc`. It holds any error that implements `Error`, is `static`, and is `Send` and `Share`.
- `?` converts every such error to `AnyError`. A function that calls libraries with different error types can return `Checked<T, AnyError>`.
- `AnyError` implements `Error`, `Debug` and `Display`. It is transparent: its `Display` and its `source` are those of the error it holds.
- `AnyError::msg(m)` makes one that holds a message and no source. `m` is any `Display` value; its text is written to a `String` at once.
- `AnyError::from(e)` on an `AnyError` holds it and adds nothing, so a conversion never adds a line.
- The `Debug` of `AnyError` writes its `Display`, then each source on its own line after `caused by: `.
- There is no downcast from `AnyError` to the concrete error in version 1. An error that holds an `Rc` cannot be converted; use `msg`.

### Error context

`context(m)` adds a layer with a message above an error.

- `e.context(m)` on an `AnyError` takes `self` and any `Display` value `m`, writes `m` to a `String` at once, and returns a new `AnyError`. Its `Display` is that text, and its `source` is `e`.
- `r.context(m)` on a `Checked<T, E>` needs `E` to be a `static` `Error` that is `Send` and `Share`. It returns a `Checked<T, AnyError>`.
- On `Ok(v)` it gives `Ok(v)` and drops `m` without writing it. On `Err(e)` it gives `Err(AnyError::from(e).context(m))`.
- A context added to a `Checked` that already holds an `AnyError` adds exactly one layer.
- `m` may be a `&str`, a `String` or a format literal that borrows locals (`f"cannot read {path}"`).
- A format literal writes nothing until it is written, so the call allocates nothing on success. Its holes are evaluated when the literal is, so a hole that calls a function calls it on success too.
- The text of a context follows the contract of `Display`: one line, lower case, no final period, no repetition of its source.
- A lazy form `with_context(f)` is not in version 1; the name is reserved. A context with a costly hole is written with `map_err`: `.map_err(fn(e) AnyError::from(e).context(f"{costly()}"))`.

```ofan
# compiles
struct Config { text: String, max: usize }

fn load(path: &str, max_text: &str) -> Checked<Config, AnyError> {
    let text = std::fs::read_to_string(path).context(f"cannot read the config {path}")?;
    let max = max_text.parse::<usize>().context("<max> must be a number")?;
    Ok(Config { text = text, max = max })
}

fn main() -> Checked<void, AnyError> {
    let cfg = load("app.conf", "ten")?;
    Ok(void)
}
# when app.conf can be read, the program writes:
# error: <max> must be a number
# caused by: (the Display of the parse error)
```

### Discarding a `Checked`

- An expression statement whose type is `Checked` is a compile error. The error suggests `?` or a `let`.
- Discarding one on purpose is written `let _ = expr;`. The `_` binds nothing: a temporary is dropped at the end of the statement, and a variable is not moved.
- The rule is shallow. It applies only when the type is directly `Checked`, not `Option<Checked<...>>` or a tuple that holds one.
- `x?;` on an `Option` discards the `Some` value. This is allowed.

```ofan
# error: the `Checked` result of `save` is not used
#   help: propagate it with `?`, or discard it on purpose with `let _ = save(n);`
fn save(n: i32) -> Checked<void, String> {
    if n > 0 { Ok(void) } else { Err(String::from("not positive")) }
}

fn main() {
    save(3);
}
```

```ofan
# compiles
fn save(n: i32) -> Checked<void, String> {
    if n > 0 { Ok(void) } else { Err(String::from("not positive")) }
}

fn main() {
    let _ = save(3);
}
```

---

## 7.5 Program exit

A program ends when `main` returns, when `std::process::exit` is called, or when a runtime failure ends it.

### Return from `main`

- When `main` returns, the program ends with exit code 0. Cleanup of `main`'s locals runs first (see 7.3). Global values are not dropped.
- `main` returns `void` or `Checked<void, E>` where `E` implements `Debug` (see 2.6).
- When `main` returns `Err(e)`, the program writes the report below to the error output and ends with exit code 1.
- If `E` implements `Error`, the report is `error: ` and the `Display` of `e`, then one line `caused by: ...` for each `source`.
- If `E` does not implement `Error`, the report is `error: ` and the `Debug` of `e`. The choice is made at compile time.
- `?` in a `main` that returns `void` is an error. Its help writes the whole signature `fn main() -> Checked<void, AnyError>` and the final `Ok(void)`.
- When `main` returns or `exit` runs, every other thread stops, and no destructors run on it (see Part 9).
- A runtime failure ends the program as 7.1 says. The exit code is not part of the result of `main`.

```ofan
# compiles
enum AppError { Missing, Bad(i64) }

derive Debug on AppError;

fn run() -> Checked<void, AppError> {
    Err(AppError::Bad(3))
}

fn main() -> Checked<void, AppError> {
    run()
}
# error: AppError::Bad(3)       (exit code 1; AppError has no Error impl, so Debug is used)
```

```ofan
# error: `?` in a `main` that returns `void`
#   help: `fn main() -> Checked<void, AnyError> { ... Ok(void) }`
fn main() {
    let n = "7".parse::<i32>()?;
}
```

### Other exit codes

- `std::process::exit(code: i32) -> never` ends the program with that code. It does not return and runs no destructors. It flushes standard output.
- `std::process::abort() -> never` ends the program abnormally. It does not flush.
- The arguments of the program are read with `std::env::args`.

```ofan
# compiles
use std::process::exit;

fn main() {
    print("usage: tool <file>");
    exit(2);               # the exit code is 2; "usage" is flushed
}
```

### Flushing output

Standard output is buffered. It is flushed:

- at a newline, when standard output is a terminal;
- before each read of standard input from the operating system, when it holds data, whether or not either is a terminal;
- by `std::io::flush()`;
- at a normal exit;
- by `exit`;
- by the default panic handler, which skips the flush when the buffer is in use.

A replacement panic handler flushes for itself. `abort` does not flush. The buffer is sound when any thread uses it.

A write error of `print` is handled as 7.1 says. A program that wants to see the error writes to `std::io::stdout()`.

---

## 7.6 Assertions at run time

An assertion is a function that fails when its condition is false, and it is always checked.

- `assert(cond: bool)`, `assert_msg(cond: bool, msg: M)`, `assert_eq(left: T, right: T)`, `assert_ne(left: T, right: T)`, `unreachable() -> never` and `todo() -> never` are in the prelude of `core`.
- `msg` of `assert_msg` is any `Display` value.
- A failed assertion is a runtime failure (see 7.1).
- Assertions are always checked. No build mode removes them, and there is no `debug_assert`.
- `assert_eq` and `assert_ne` are ordinary functions: `fn assert_eq<T needs Equal + Debug>(left: T, right: T)`. They can be named as values.
- Both operands have one type. An untyped literal takes it from the other operand, but not through a reference: `assert_eq(*r, 5)`. When the first operand fixes the type, the second may convert to it (see Part 4).
- An operand that is not Copy is moved. `assert_eq(&a, &b)` compares two values and keeps both.
- The error for two types that `==` would compare gives a call that compiles: `assert_eq(name.as_str(), "Ana")`. When no conversion gives both operands one type, it gives `assert(a == b)`.
- The four assertions are also allowed in constant expressions (see Part 8).
- `assert` cannot print the text of its condition. Use `assert_msg` or `assert_eq` for a readable message.

The messages:

| Call | Message |
| --- | --- |
| `assert(c)` | `assertion failed` |
| `assert_msg(c, m)` | `m` |
| `assert_eq(l, r)` | `assertion failed: left == right`, then `left:` and `right:` with `Debug`, each on its own line |
| `assert_ne(l, r)` | the same, with `!=` |
| `unreachable()` | `entered unreachable code` |
| `todo()` | `not implemented yet` |

Each message is followed by the location of the caller.

### The caller's location

- The failing functions of the library report the location of the code that called them. A failure inside `panic`, an assertion, `unwrap` or `expect` reports the line that called it, not a line inside the library.
- `Location` is `core::panic::Location`. It has `file()`, `line()` and `column()` (in characters, from 1) and implements `Display` (`src/main.ofan:12:5`).
- `PanicInfo` has `message()` and `location()`. Its `Display` is the message, ` at `, and the location. This is what the default handler writes.

Level 2: the attribute `@track_caller` on a function or method makes every failure it raises, and `Location::caller()` inside it, report the location of its caller.

- A marked function called from a marked function passes its own caller on.
- It is valid on a function with a body and on a method declaration of a trait. It is not valid on an `extern` or `@interrupt` function.
- On a trait's method declaration it marks the method of every impl. Calls through generic code and through `dyn` pass the caller's location.
- On an impl method whose trait declaration is unmarked, it applies only to calls that name the impl's type directly.
- Through a function pointer, the location is that of the call inside the target.
- The library marks `panic`, the assertions, `unwrap`, `expect`, the `Index` and `IndexMut` methods, slicing and `str` ranges, `RefCell` access, `Vec::remove`, `insert` and `swap_remove`, `Arena::insert` and `with_capacity`, `Duration` arithmetic, `step_by(0)` and `Scanner::next`.

```ofan
# compiles
fn main() {
    let parts: Vec<&str> = "a,b".split(',').collect();
    assert_eq(parts.len(), 2);                 # 2 is typed usize from the left side
    assert_eq(parts[0], "a");
    let name = String::from("Ana");
    assert_eq(name.as_str(), "Ana");           # both are a &str; name is not moved
    assert_msg(name.len() == 3, f"name was {name}");
}
```

```ofan
# panics
fn main() {
    let a = 2 + 2;
    assert_eq(a, 5);
    # assertion failed: left == right
    # left: 4
    # right: 5
}
```

```ofan
# compiles
struct Grid { rows: usize, cols: usize, data: Vec<u8> }

@track_caller
fn cell(grid: &Grid, r: usize, c: usize) -> u8 {
    assert_msg(r < grid.rows, f"row {r} out of {grid.rows}");   # reports the caller's line
    grid.data[r * grid.cols + c]
}

fn main() {
    let g = Grid { rows = 1, cols = 1, data = Vec::new() };
}
```

```ofan
# panics
fn pick(n: i32) -> i32 {
    if n == 1 { return 10; }
    unreachable()
}

fn main() {
    let x = pick(2);
}
```

```ofan
# compiles
move struct Point { x: i32, y: i32 }
derive Equal, Debug on Point;

fn main() {
    let a = Point { x = 1, y = 2 };
    let b = Point { x = 1, y = 2 };
    assert_eq(&a, &b);           # borrows both
    assert_eq(a, b);             # moves both: neither is used again
}
```

```ofan
# error: `a` was moved on line 7
#   help: `assert_eq(&a, &b)` on line 7 to keep both
move struct Point { x: i32, y: i32 }
derive Equal, Debug on Point;

fn main() {
    let a = Point { x = 1, y = 2 };
    let b = Point { x = 1, y = 2 };
    assert_eq(a, b);
    print(f"{a.x}");
}
```

```ofan
# error: `name` is a `String` and "Ana" is a `&str`; `assert_eq` compares two values of one type
#   help: `assert_eq(name.as_str(), "Ana")`
fn main() {
    let name = String::from("Ana");
    assert_eq(name, "Ana");
}
```
