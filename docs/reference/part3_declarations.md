## Part 3. Declarations

This part describes how names are introduced: variables, functions, type aliases, structs, enums, generic parameters and their requirements, `impl` blocks, traits and `derive`. How the declared things are used is described in Part 5; the types they name are described in Part 4.

---

## 3.1 Variables

A `let` statement declares one or more local names, and `mut` makes a name assignable.

```ebnf
let-statement = "let" , pattern , [ ":" , type ] , [ "=" , expression ] , ";" ;
pattern       = name | "mut" , name | "(" , pattern , { "," , pattern } , ")" | ... ;   (* see Part 5 *)
```

- `let x = 5;` declares `x` and gives it a value. The type is inferred.
- `let x: i32 = 5;` writes the type. The annotation is optional when the type can be inferred.
- A name is not assignable unless it is declared `mut`: `let mut x = 5;`.
- `mut` is written before each binding of a pattern: `let (mut a, b) = pair;`. `let mut (a, b)` is an error that shows that form.
- The pattern of a `let` must be irrefutable (see Part 5). A refutable pattern is an error that suggests `match` or `if let`.
- An integer literal that no use has typed is `i32`, and a float literal is `f64`.
- `let` has no other keyword beside it for variables. `const` and `static` declare constants and globals (see Part 8).
- A block holds `let` statements, expression statements and `const` items. Any other item in a block is an error (see 3.2).

```ofan
# compiles
fn main() {
    let count = 3;                   # i32, by default
    let ratio: f64 = 0.5;
    let mut total = 0;
    total += count;
    let (mut lo, hi) = (1, 10);
    lo += 1;
    print(f"{total} {ratio} {lo} {hi}");
}
```

```ofan
# error: `n` is not mutable, so it cannot be assigned
fn main() {
    let n = 1;
    n = 2;
}
```

### A variable without a value

- `let x;`, `let mut x;`, `let x: T;` and `let mut x: T;` declare a variable with no value. The pattern is a single name.
- `let (a, b);` is an error. Its help is `let a; let b;`.
- Every read, borrow, move or capture of `x` must come after an assignment on every control-flow path that reaches it.
- Conditions are not evaluated for this check. `if true` counts as a branch.
- A `while` or `for` body may run zero times. A `loop` is left only through its `break`s.
- An immutable `x` must not be assigned again on a path that has already assigned it. The error suggests `let mut`.
- The first assignment initializes the variable and drops nothing.
- The type comes from the annotation or from the assignments.
- The variable is dropped where a `let` with a value would be, and only on the paths where it was assigned (see Part 7).

```ofan
# compiles
fn sign(n: i32) -> i32 {
    let s;
    if n < 0 { s = -1; } else { s = 1; }
    s
}
```

```ofan
# error: `x` is assigned twice, but it is not mutable
#   help: `let mut x;`
fn main() {
    let x;
    x = 1;
    x = 2;
}
```

### Hiding a name

A new `let` may reuse a name, but only when its value is computed from the name it hides.

- A binding may hide a local name (a variable, a parameter or a pattern binding) only when the expression that gives it its value uses the hidden name.
- That expression is the initializer of a `let`, the matched expression of `match`, `if let` and `while let`, or the iterated expression of `for`.
- Otherwise it is an error that shows both declarations and asks for another name.
- A `let` without a value never hides a local name.
- A closure parameter never hides a local name.
- A local may hide a name of its module or of the prelude. A local never hides a built-in type name.
- The hidden value is not destroyed when it is hidden. It is destroyed at the end of its own scope (see Part 7).

```ofan
# compiles
fn main() {
    let line = "  hello  ";
    let line = line.trim();          # hides the first `line`; the new value uses it
    let n = line.len();
    let n = n + 1;                   # same
    print(f"{line} {n}");
}
```

```ofan
# compiles
fn double(x: i32) -> i32 {
    let x = x * 2;                   # hides the parameter; the value uses it
    x
}
```

```ofan
# error: `i` hides another `i`, and the new value does not use it
#   help: choose another name for the second `i`
fn main() {
    let i = 1;
    let i = 0;
    print(f"{i}");
}
```

---

## 3.2 Functions

A function is declared with `fn`, a name, typed parameters and an optional result type.

```ebnf
function  = "fn" , name , [ generics ] , "(" , [ parameter , { "," , parameter } , [ "," ] ] , ")"
            , [ "->" , type ] , ( block | ";" ) ;
parameter = receiver | pattern , ":" , type ;
receiver  = "self" | "mut self" | "move self" ;
```

- The keyword is `fn`. The result type follows `->`.
- The types of parameters and results are always written. Inference works inside the body only.
- A function with no result omits `->`. Its result type is `void`.
- Writing `-> void` is an error that suggests omitting it.
- A function that never returns is declared `-> never`. If its body can return, it is an error.
- A function body is a block. The value of the last expression, written without `;`, is the result. `return` leaves early.
- A parameter is an irrefutable pattern with a type. A binding in it may be written `mut`, as in a `let`: `fn f(mut n: i32)`.
- Parameters that share a type are not grouped. Each parameter writes its own type.
- A `;` in place of the body is valid only in a trait, where it ends a signature (see 3.8), and in an `extern` block (see Part 9).
- A block holds no function. A function is declared at module level, in an `impl` or in a `trait`.
- Calls are described in Part 5. The entry point `main` is described in Part 2.
- The prefix of a declaration is written in a fixed order, described in Part 2: doc comment, attributes, `pub` or `priv`, `unsafe`, `extern`, then the keyword. `unsafe fn` and `extern` functions are described in Part 9.

```ofan
# compiles
fn add(a: i32, b: i32) -> i32 {
    a + b
}

fn log_value(v: i32) {
    print(f"value = {v}");
}

fn halt() -> never {
    loop {}
}

fn clamp(v: i32, lo: i32, hi: i32) -> i32 {
    if v < lo { return lo; }
    if v > hi { return hi; }
    v
}
```

```ofan
# error: a function with no result leaves out `-> void`
#   help: `fn log_value(v: i32) { ... }`
fn log_value(v: i32) -> void {
    print(f"value = {v}");
}
```

```ofan
# error: parameters are not grouped; each parameter writes its own type
fn area(w, h: f32) -> f32 {
    w * h
}
```

```ofan
# error: a function is declared at module level, not inside a block
fn outer() {
    fn inner() {}
}
```

### Receivers

A method is a function in an `impl` or a `trait` whose first parameter is a receiver. A function without a receiver is an associated function.

- `self` names the receiver place. It has type `Self`, the type of the enclosing `impl` or trait.
- A method writes one of three receivers: `self`, `mut self` or `move self`.
- `self` reads the value. `mut self` changes it. `move self` consumes it and is the only receiver that does.
- `Self` in a type position is the type of the enclosing `impl`. It is not valid outside an `impl` or a trait.
- A method is called with `.`. An associated function has no receiver and is called by path: `Counter::new()`.
- In a trait and in an exported method, the written receiver is the contract and the body is checked against it.
- In any other method, a written `self` lets the compiler choose between `self` and `mut self` from the body. `move self` is always written.
- A Rust-style `&self` is an error whose help is `self`. `&mut self` is an error whose help is `mut self`.
- How a receiver is inferred, how a method call is resolved and what a method may return are described in Part 6.

```ofan
# compiles
struct Counter { n: i32 }

impl Counter {
    fn new() -> Self { Counter { n = 0 } }    # associated function: no receiver
    fn get(self) -> i32 { self.n }            # reads
    fn bump(mut self) { self.n += 1; }        # writes
    fn finish(move self) -> i32 { self.n }    # consumes
}

fn main() {
    let mut c = Counter::new();
    c.bump();
    let n = c.get();
    print(f"{n}");
    let total = c.finish();
    print(f"{total}");
}
```

```ofan
# error: a receiver is written `self`, not `&self`
#   help: `fn get(self) -> i32`
struct Counter { n: i32 }

impl Counter {
    fn get(&self) -> i32 { self.n }
}
```

### Regions in signatures

Level 2: a function that returns a borrow with two possible sources names the borrow with a tag declared in its `<...>` list. Part 6 describes tags, `&static`, the region keyword `self` (`other: &self Entity`) and what a returned borrow may point to.

```ofan
# compiles
fn first_word(s: &str) -> &str { s }         # level 1: one source, no tag

fn longer<r1>(a: &r1 str, b: &r1 str) -> &r1 str {    # level 2: a declared tag
    if a.len() >= b.len() { a } else { b }
}
```

A function may also return an anonymous type described by its requirements: `-> needs Iterator with Item = u32`. This form is described in Part 4.

---

## 3.3 Type aliases

An alias gives a second name to a type, or a name to a set of requirements. It never makes a new type.

```ebnf
type-alias  = "alias" , name , [ "<" , parameters , ">" ] , "=" , type , ";" ;
bound-alias = "alias" , name , "needs" , bounds , ";" ;
```

- `alias Name = Type;` names the same type. The name is on the left and the value on the right.
- A generic alias declares its parameters with the name: `alias Result<T> = Checked<T, AppError>;`.
- Everything valid with the type is valid with the alias. That includes annotations, struct literals and patterns when the type is a struct or an enum, the variants of an enum, and the associated functions and constants of the type.
- The variants of an aliased enum are written with the alias (`Result::Ok(x)`) or imported with it (`use Shape::(Circle, Square);`).
- Two aliases of one type are one type.
- In an `impl` header the alias stands for its type, and the orphan rule of 3.8 checks that type.
- `derive` names the type itself, not an alias.
- Every parameter of an alias, type, length or region, is used in the type it names. An unused parameter is an error.
- An alias parameter takes no `needs`.
- A cycle of aliases is an error.
- An alias cannot name an associated type of its parameter (`alias Item<I> = I::Item;`). The error suggests writing the projection where it is used.
- Where a type is written in a signature, a typed `let` or a field, a use of the alias gives all its arguments. In an expression they are inferred, so `HashMap::new()` writes none.
- A `&` without a tag in an alias, outside a function type, is an error. Part 6 gives the help.
- An alias takes the visibility marks of Part 2. `pub alias` exports the name.
- An exported alias is part of the interface. Changing the type it names is a breaking change.
- `pub use` re-exports an alias like any other item (see Part 2).
- Errors and documentation show both the alias and the type it names: "`Result<i32>` (alias of `Checked<i32, AppError>`)".
- `@deprecated` is valid on an alias, so a library that renames a type keeps the old name with a warning.
- A type that must not be interchangeable with another is a struct with one field, never an alias.

```ofan
# compiles
struct ParseFailure { code: i32 }

alias Meters = f64;
alias Grid = [16 of [16 of u8]];
alias Pair<T> = (T, T);
alias Result<T> = Checked<T, ParseFailure>;

fn origin() -> Pair<Meters> { (0.0, 0.0) }

fn check(n: i32) -> Result<i32> {
    if n > 0 { Result::Ok(n) } else { Result::Err(ParseFailure { code = n }) }
}
```

```ofan
# error: an alias cannot name an associated type of its parameter
#   help: write the projection `I::Item` where it is used
alias Item<I> = I::Item;
```

```ofan
# error: the parameter `T` of the alias is not used in its type
alias Wrap<T> = i32;
```

```ofan
# error: aliases `A` and `B` name each other
alias A = B;
alias B = A;
```

### Aliases and visibility

An exported item may not name an item that is less visible than itself. For this check an alias is replaced by the type it names. Part 2 gives the full rule.

```ofan
# error: `Leak` is pub, but `Secret` (through `Hidden`) is visible only in this package
#   help: mark Secret pub: `pub move struct Secret` (or `pub copy struct`)
move struct Secret { id: i32 }
alias Hidden = Secret;
pub alias Leak = Hidden;
```

```ofan
# compiles
pub move struct Settings { width: i32 }
@deprecated("use Settings")
pub alias Config = Settings;               # the old name stays, with a warning at its uses
```

### Bound aliases

`alias Name needs Bounds;` names a set of requirements. The word after the name (`=` or `needs`) tells the two forms apart.

- A type satisfies a bound alias when it satisfies every member. No `impl` is needed, so a type of one package satisfies an alias of another.
- `Self` in a bound alias is the type that satisfies it. A bound alias has no methods or constants.
- Bindings are allowed, and every member must declare the bound names (see 3.6).
- An alias may use other aliases. A cycle is an error.
- `impl Alias on T` is an error that names the members to implement.
- An unsatisfied alias is an error that lists the missing members.
- A bound alias is not a type and cannot be used as `dyn`.
- The requirements of an exported bound alias are part of the interface.
- The subject of a bound alias is `Self`. A requirement on another type is not part of an alias.

```ofan
# compiles
alias Key needs Equal + Hash + Clone;

fn count_keys<K needs Key>(keys: &[K]) -> usize {
    keys.len()
}
```

---

## 3.4 Structs

A struct is a named type with named fields.

```ebnf
struct-decl = [ "copy" | "move" ] , "struct" , name , [ "<" , parameters , ">" ] ,
              "{" , [ field , { "," , field } , [ "," ] ] , "}" ;
field       = [ visibility ] , name , ":" , type ;
```

- A struct is written `struct Name<params> { field: Type, ... }`.
- Fields are separated by commas. A trailing comma is optional.
- An empty body is valid: `struct Marker {}`. It is the only form of a struct without fields.
- There are no unit structs (`struct Marker;`) and no tuple structs.
- Fields that share a type are not grouped. `x, y: f32` is not valid.
- A field has no default value.
- A duplicate field name is an error.
- A struct that contains itself without indirection is an error. The help suggests `Box<T>`, and then `Handle<T>`, for elements that live in an `Arena` (see 6.10).
- The order of the fields is significant: it fixes the order of derived `Compare`, `Hash` and `Debug`.
- A struct is Copy or Move. It is inferred from its fields. `copy struct` and `move struct` write the choice (see Part 6).
- An exported struct writes `copy` or `move`. A missing mark is an error that says which one is inferred today.
- A field with no mark is visible in the whole package. `pub` exports it. `priv` limits it to its module. A `pub` struct with an unmarked field is opaque outside its package.
- A parameter of a struct carries a bound only to name its projections (see 3.6). Region parameters are declared in the same list and are described in Part 6.
- Doc comments and attributes go before the struct and before a field (see Part 1 and Part 2).

```ofan
# compiles
struct Point { x: f32, y: f32 }
struct Marker {}
copy struct Rgb { r: u8, g: u8, b: u8 }
move struct Job { id: u32, retries: u8 }
struct Pair<T> { first: T, second: T }
pub copy struct Token { pub kind: u8, pos: u32 }     # `pos` is seen inside the package only
```

```ofan
# error: struct `List` contains itself without indirection
#   help: `Box<List>`
#   help: or `Handle<List>`, if the elements live in an `Arena`
struct List { value: i32, next: Option<List> }
```

```ofan
# error: an exported type states whether it is copied
#   help: `pub copy struct Span` (inferred Copy today) or `pub move struct Span`
pub struct Span { a: u32, b: u32 }
```

```ofan
# error: duplicate field `x` in `Point`
struct Point { x: f32, x: f32 }
```

```ofan
# error: a struct without fields is written `struct Marker {}`
struct Marker;
```

Level 2: a struct that stores a reference declares the region in its parameter list and names it in the field.

```ofan
# compiles
struct Parser<r1> {
    source: &r1 str,
    pos: usize,
}
```

### Struct literals

A literal names the struct and gives each field with `=`. The evaluation of a literal is described in Part 5.

- `Point { x = 1.0, y = 2.0 }` writes every field.
- A field whose value is a variable of the same name may be written alone: `Point { x, y }` means `Point { x = x, y = y }`. Both forms are valid.
- `..base` as the last element takes every field not written from `base`, a value of the same type.
- The fields taken follow the rules for partial moves (see Part 6). For a type with `Drop`, `..base` is an error unless every field taken is Copy.
- A literal must write every field or end with `..base`.

```ofan
# compiles
struct Point { x: f32, y: f32 }

fn main() {
    let x = 1.0;
    let y = 2.0;
    let p = Point { x, y };
    let q = Point { x = 0.0, ..p };
    print(f"{p.x} {q.x} {q.y}");
}
```

### Layout

- Without `@layout` the layout of a struct is unspecified. The compiler may reorder the fields. The layout is the same for one compiler version and target.
- `@layout(c)`, `@layout(packed)` and `@layout(align = N)` fix the layout. Fields stay in declaration order.
- Reading a field offset, or reinterpreting a value as bytes, needs `@layout`. Either one on a struct without it is an error.
- A struct passed by value across `extern`, or used as a field of one, needs `@layout(c)`.
- The modes of `@layout` are listed in Part 2. Pointers and `extern` are described in Part 9.

```ofan
# compiles
@layout(c)
struct Rect { x: i32, y: i32, w: i32, h: i32 }
```

### Types that may grow

`@open` on a `pub` struct or enum lets its package add fields or variants in a compatible release. Outside the package, a struct with `@open` has no literal (with or without `..base`), a struct pattern on it needs `..`, and a `match` over an enum with `@open` needs an arm that matches any value. Inside its package `@open` changes nothing. `@open` on an item that is not `pub`, on a variant or on a field is an error.

```ofan
# compiles
@open
pub move struct Settings { pub width: i32, height: i32 }
```

---

## 3.5 Enums and variants

An enum is a type with a fixed set of variants, each with no payload, a positional payload or named fields.

```ebnf
enum-decl = [ "copy" | "move" ] , "enum" , name , [ "<" , parameters , ">" ] ,
            "{" , [ variant , { "," , variant } , [ "," ] ] , "}" ;
variant   = [ "@default" ] , name , [ "(" , type , { "," , type } , ")"
            | "{" , field , { "," , field } , "}" | "=" , constant ] ;
```

- A variant has one of three forms: no payload (`Quit`), positional (`Click(i32, i32)`) or named fields (`Key { code: char, shift: bool }`).
- Variants are separated by commas. A trailing comma is optional.
- A duplicate variant name in one enum is an error.
- A variant with named fields is built like a struct and matched with a struct pattern. Its fields are not grouped.
- The fields of a variant carry no visibility marks. The variants of an enum are as visible as the enum.
- A variant with named fields is built as `Event::Key { code = 'a', shift = false }`. Struct literals are described in 3.4.
- An enum may be generic. `Option<T>` and `Checked<T, E>` are enums declared in this form.
- `copy enum` and `move enum` write the choice, as for structs. An exported enum writes one of them.
- An enum is a path: variants are written `Direction::North`. Inside the module that declares the enum, a variant is written bare when its name is unique in that module. In another module, a variant is written bare only when its name is in scope through the prelude or a `use` (see Part 2).
- A variant whose name is the name of a prelude trait (`Debug`) is written with its path.
- Matching on enums is described in Part 5.

```ofan
# compiles
enum Direction { North, South, East, West }

enum Event {
    Quit,
    Click(i32, i32),
    Key { code: char, shift: bool },
}

enum Tree<T> {
    Leaf,
    Node(Box<Tree<T>>, T, Box<Tree<T>>),
}

move enum Handle { Fd(i32), Null }

fn describe(e: Event) -> i32 {
    match e {
        Event::Quit => 0,
        Event::Click(x, y) => x + y,
        Event::Key { shift, .. } => if shift { 1 } else { 2 },
    }
}

fn main() {
    let a = Event::Key { code = 'q', shift = false };
    let b = Direction::North;
    print(f"{describe(a)}");
}
```

```ofan
# error: fields of a variant are not grouped; each field writes its own type
enum Shape { Rect { w, h: f32 } }
```

### Discriminants

- An enum is field-less when no variant has a payload.
- Each variant of a field-less enum has a discriminant, an integer of the enum's discriminant type. A variant may write it: `Load = 0x10`.
- A written discriminant is a constant expression of that type (see Part 8). It may not name a variant of its own enum.
- A variant that writes none takes the previous value plus one. The first takes 0.
- Two variants with one value, a value that does not fit, and an implicit value that overflows are errors that name the variants.
- An enum with a payload in any variant writes no discriminants.
- `e as T`, for a field-less enum `e` and an integer type `T`, gives the discriminant. `as` from an enum with a payload, or to a float, `bool` or `char`, is an error. No integer converts to an enum with `as`: the error suggests `derive TryFrom on E;` (see 3.9).
- `@layout(tag = T)` on a field-less enum chooses the integer type of the discriminant and the size of the enum. The default type is `i32`.
- `@layout(tag = T)` is the only `@layout` valid on an enum, and only on a field-less one. Without it the size and bits of an enum are unspecified.
- The discriminants of a `pub` enum are part of its interface when every variant writes one, when it derives `TryFrom`, or when it has `@layout(tag = T)`. Only then may another package use `as` on it.

```ofan
# compiles
enum Op { Load = 0x10, Store, Halt = 0x20 }

fn code(op: Op) -> i32 {
    op as i32                      # Store is 0x11
}
```

```ofan
# error: an integer never converts to an enum with `as`, because most integers name no variant
#   help: `derive TryFrom on Op;` and `Op::try_from(x)`
enum Op { Load, Store }

fn from_code(x: i32) -> Op {
    x as Op
}
```

### A default variant

`@default` marks the variant that `derive Default` builds. It is valid only on a variant without fields, and only when its enum has `derive Default` (see 3.9).

---

## 3.6 Generic parameters, requirements and projections

A generic item lists its compile-time parameters in `<...>` and states what its types must provide with `needs`.

```ebnf
generics    = "<" , entry , { "," , entry } , [ "," ] , ">" ;
entry       = declaration | requirement ;
declaration = name , [ "needs" , bounds ]
            | "(" , name , { "," , name } , ")" , "needs" , bounds ;
requirement = type , "needs" , bounds ;
bounds      = bound , { "+" , bound } ;
bound       = ( path , [ "<" , type-arguments , ">" ] | "(" , bounds , ")" ) , [ "with" , bindings ] ;
bindings    = name , "=" , type | "(" , binding , { "," , binding } , ")" ;
binding     = name , "=" , type | name , "needs" , bounds ;
```

### Parameters

- A type, a length and a region are all compile-time parameters. They are listed together in one `<...>` list, in any order.
- The role of a parameter is inferred from its use: after `&` it is a region, in `[N of T]` it is a length, in a type position it is a type.
- A parameter that is never used is an error. The help is to use it or to remove it.
- Parameters are declared on functions, methods, `impl` headers, traits, structs, enums, aliases and `derive` statements.
- Every region tag is declared in the list of an item that encloses it. An undeclared tag is an error that shows the declaration to write. `static` and `self` are region words and cannot be declared.
- The order of the parameters is significant. It is the order that `::<...>` follows at a call (see Part 5).
- A bound on a parameter is written `T needs Bound`. Bounds are joined by `+`: `T needs Ord + Clone`. A comma starts the next entry.
- Parameters that share a bound may be grouped: `<(K, V) needs Clone + Debug>`. `<K needs Clone + Debug, V needs Clone + Debug>` is also valid.
- A bound names a trait or a bound alias. `T needs Copy` requires a type that the compiler infers to be Copy.
- A bound in `<...>` is assumed in the body and checked at each use.
- A name in the list hides an outer name of the same spelling. A parameter with the name of a built-in type is an error.
- A mistyped name in a header is an ordinary "unknown type" error. A type argument that is not a declared parameter must be an existing concrete type.

```ofan
# compiles
fn largest<T needs Ord>(a: T, b: T) -> T {
    if a > b { a } else { b }
}

fn twice<T needs Clone>(x: T) -> (T, T) {
    (x.clone(), x)
}

fn show_pair<(K, V) needs Display>(k: K, v: V) {
    print(f"{k} = {v}");
}

fn sum<N>(a: [N of i32]) -> i32 {
    let mut total = 0;
    let mut i = 0;
    while i < a.len() {
        total += a[i];
        i += 1;
    }
    total
}
```

```ofan
# error: the parameter `T` of `unused` is never used
#   help: use `T` in the signature, or remove it from the list
fn unused<T>() {}
```

### Bindings and groups in bounds

- `with` attaches bindings to the trait just before it. One binding is written bare: `T needs Add with Output = T`.
- Two or more bindings are written in parentheses: `Iterator with (Item = i32, Other = u8)`.
- Parentheses around one binding are allowed.
- A bare binding ends at the next `+`, `,`, `>` or `)`.
- A parenthesized list of traits followed by `with` shares the bindings among its members: `(Add+Sub+Mul) with Output = Self`. Every member must declare each bound name.
- A binding may be a requirement on an associated type, written in parentheses: `I needs Iterator with (Item needs Ord + Clone)`.

```ofan
# compiles
fn total<I needs Iterator with Item = i32>(it: I) -> i32 {
    let mut s = 0;
    for x in it { s += x; }
    s
}

fn show_each<I needs Iterator with (Item needs Display)>(it: I) {
    for x in it { print(f"{x}"); }
}
```

### Requirements on other types

An entry of the list may be a requirement on a type that is not a parameter declared in the same list. It reads "before `needs` goes the type that needs it".

- A requirement is `Subject needs Bounds`. Its subject is `Self`, a parameter of the enclosing `impl` or trait, a projection (`Self::Item`), a reference with a declared tag (`&r1 C`) or a type with arguments (`Vec<T>`).
- A requirement declares nothing.
- Inside an `impl` or a trait, a bare name that is a parameter of the enclosing item is a requirement on that parameter, for this method only. Without `needs` it is an error.
- The same name twice in one list is an error that shows the merged entry.
- A group is a declaration when every member is a new name, and a requirement when none is. A group that mixes them is an error.
- Requirements come after every declaration. A requirement before a declaration is an error that shows the reordered list.
- A requirement whose subject mentions no parameter is an error: it is always true or always false.
- A requirement on an associated type has one spelling. When `S` is declared in the same list and its bound there names the trait that declares `Name`, write it in the bound of `S`: `<I needs Iterator with (Item needs Ord)>`. In every other case (`S` is `Self`, an enclosing parameter or a projection, or the trait comes through a supertrait or a bound alias) write the entry `S::Name needs B`. The other spelling is an error whose help gives this one.
- A requirement that repeats a bound already known for its subject is an error, unless it adds an equality binding (`Self needs Iterator with Item = &r1 T`). The list of a trait impl's method is the exception, since it copies the trait's list (see 3.7).
- Equality of two types is written as a binding. There is no `=` between types.
- A requirement is assumed in the body and checked at each use. It never selects which method a call reaches. An unmet one is an error at the call.
- A method with a requirement is not callable through `dyn`.
- Requirements are part of the signature. Adding one to an exported item is a breaking change. Removing one is compatible, except on a method of an exported trait.
- Level 3: a region word after `needs` (`T needs static`) is valid only when the subject is a type parameter of the item or of the enclosing `impl` or trait (see Part 9).
- Requirements are not valid in the list of a trait header, a `struct`, an `enum`, an alias or a `derive`, and not in a bound alias, an opaque return or a `dyn`. The error says where to write them.
- A tuple type is not a subject.

```ofan
# compiles
struct Pair<T> { a: T, b: T }

impl<T> Pair<T> {
    fn bigger<T needs Ord>(self) -> bool {      # `T` is the impl's parameter: a requirement for this method
        self.a > self.b
    }
}

trait Stats needs Iterator {
    fn top<Self::Item needs Ord + Clone>(move self, n: usize) -> Vec<Self::Item>;
}
```

```ofan
# error: a requirement on `I::Item` is written in the bound of `I`
#   help: `<I needs Iterator with (Item needs Ord)>`
fn f<I needs Iterator, I::Item needs Ord>(it: I) { }
```

### `where` is not used

`where` is an ordinary name. A `where` after the parameters or the result of a function, or after the type of an `impl`, is an error whose help rewrites each clause as an entry. A `where` after a `struct`, `enum` or `trait` header or an alias is the same error, and its help moves each clause to the impls and functions that need it.

```ofan
# error: Ofan writes requirements in the `<...>` list
#   help: `fn g<T needs Display>(x: T) -> String`
fn g<T>(x: T) -> String where T: Display { todo() }
```

```ofan
# error: Ofan writes requirements in the `<...>` list
#   help: `fn m<I needs Iterator with (Item needs Ord)>(it: I)`
fn m<I>(it: I) where I: Iterator, I::Item: Ord { }
```

### Fixed parameters

A parameter of a list is fixed when it follows from other types of the same declaration. A fixed parameter is inferred at the call.

- A parameter is fixed when it appears in a parameter, receiver or result type of a function, or in the type of an `impl`, the type after `on` or the trait's arguments.
- It is also fixed when it appears, outside a projection, in the value of a `with` binding of a bound whose subject uses only fixed parameters, `Self` or enclosing parameters, or, outside a projection, in the result type of the function type of an `Fn`, `FnMut` or `FnOnce` bound whose subject is fixed.
- In an `impl`, every declared parameter must be fixed. A parameter that is not is an error.
- A parameter that appears in a binding is used.
- `::<...>` at a call counts every type and length parameter in declaration order, fixed ones included. Requirement entries, enclosing names and regions are not counted. Calls are described in Part 5.

```ofan
# compiles
use std::ops::(Add, Mul);

fn sum_and_product<A, M, T needs Copy + Add with Output = A + Mul with Output = M>(x: T, y: T) -> (A, M) {
    (x + y, x * y)
}
```

Level 2: a requirement on a reference names its region with a declared tag. An untagged `&` or `_` in an entry is an error that shows the tag to declare. Inside a function type in an entry (`F needs Fn<fn(&str) -> bool>`), an untagged `&` is valid and stands for every region (see Part 6).

```ofan
# compiles
fn show_all<r1, C, &r1 C needs Iterable with (Item needs Display)>(c: &r1 C) {
    for x in c { print(f"{x}"); }
}
```

```ofan
# error: an untagged `&` in a requirement has no region to name
#   help: `fn h<r1, C, &r1 C needs Iterable>(c: &r1 C)`
fn h<C, &C needs Iterable>(c: &C) { }
```

### Bounds on type declarations

- A function or an `impl` carries bounds. A struct or enum does not, with one exception.
- A parameter of a struct or an enum may carry a bound only so that its fields can name its projections, or to meet the bound of a type that a field names.
- Requirement entries are not valid on a struct or an enum.
- Any other bound on a type is an error. The constraints of a type are written on the `impl` blocks and functions that need them.
- Every use of a type with such a bound must meet it, and every `impl` on the type writes the bound in its own list.
- A bound on an exported type is part of its signature.

```ofan
# compiles
struct Peekable<I needs Iterator> {
    iter: I,
    peeked: Option<Option<I::Item>>,
}
```

### Projections

`X::Name` names the associated type `Name` of `X`.

- `X` is a type parameter, `Self` or another projection. Chains are valid: `Self::Item::Output`. A chain in a field, a variant or an alias body is an error.
- `Name` is looked up in the traits that `X` is known to implement at that point: the bounds and requirements in scope, and the supertraits and `with` declarations of the enclosing trait. Bound aliases are expanded.
- The projection resolves when exactly one such trait declares `Name`, or when several do and the bounds bind `Name` to the same type in all of them.
- If none declares it, it is an error that names the bound to add.
- If two or more declare it with different bindings, it is an error that lists the traits. The fix is one parameter for each trait, fixed by its binding.
- When `X` becomes a concrete type, the projection is the binding of the `impl`.
- A projection of a type that is not a parameter, `Self` or a projection (`Vec<T>::Item`) is not written. The help gives a requirement with a binding to a new parameter.
- There is no qualified form that names the trait.

```ofan
# compiles
use std::ops::(Add, Mul);

fn first_of<I needs Iterator>(it: I) -> Option<I::Item> {
    for x in it { return Some(x); }
    None
}

fn add_both<T needs (Add+Mul) with Output = T>(a: T, b: T) -> T::Output {
    a + b                          # `T::Output`: Add and Mul both bind `Output` to `T`
}
```

```ofan
# error: `T::Output` could be the `Output` of `Add` or of `Mul`
#   help: name each one: `fn f<A, M, T needs Add with Output = A + Mul with Output = M>(x: T) -> A`
use std::ops::(Add, Mul);

fn f<T needs Add + Mul>(x: T) -> T::Output { todo() }
```

---

## 3.7 `impl` blocks and their headers

An `impl` block attaches functions and constants to a type, or implements a trait for it.

```ebnf
inherent-impl = "impl" , [ generics ] , type , "{" , { impl-item } , "}" ;
trait-impl    = "impl" , [ generics ] , trait-ref , "on" , type ,
                [ "with" , name , "=" , type , { "," , name , "=" , type } ] ,
                "{" , { impl-item } , "}" ;
impl-item     = function | constant ;
```

- `impl<params> Type<args> { ... }` is an inherent impl. It adds methods and associated functions to the type.
- `impl<params> Trait<args> on Type with Bindings { ... }` implements a trait. `on` joins the trait and the type.
- The bounds of an impl are written in its `<...>` list, as in a function (`impl<T needs Ord> Bigger on Wrapper<T>`). An `impl` header has no `needs` clause.
- `with` in an `impl` header binds the associated types of the trait: `impl Iterator on Counter with Item = i32`. Bindings are separated by commas, each `Name = Type`.
- The list may hold requirement entries (see 3.6).
- Parameters are declared in the list before the type. A type argument in the header that is not a declared parameter must be an existing concrete type, which writes an impl for one instantiation: `impl Vec2<f32> { ... }`.
- An undeclared name in a header is an error that suggests the declaration, for example `impl<T> Wrapper<T>`.
- A declared parameter that is not fixed is an error (see 3.6).
- Region parameters follow the same rule: `impl<r1> Parser<r1>`.
- An untagged `&` and an `_` as region argument in an impl header stand for one anonymous region of the impl. The positions are the type after `on`, the trait arguments and the `with` bindings. A header with two or more untagged positions, one of them in an invariant position, is an error that shows the tags to write.
- The anonymous region cannot be named in the methods. A method that must name it uses `Self` or an associated type, or the header writes the tag.
- An untagged `&` inside a function type in the header stands for every region, not for the impl's region. In a trait header and in a `derive`, an untagged `&` or `_` is an error that suggests a tag.
- An `impl` holds functions and constants. It holds no other statement or expression.
- An `impl` block may be written in any module of the package that declares the type (inherent impls, see 3.8 for trait impls). A type may have any number of `impl` blocks. They add to one set of names.
- Two inherent impls of one package that give the same name to types that can overlap are an error that shows both.
- A method of a trait impl writes the receiver and the list of the trait's method, up to the names of the method's own parameters.
- The order of the items in an `impl` carries no meaning.
- Methods and receivers are described in 3.2. Method calls are described in Part 5 and Part 6.

```ofan
# compiles
struct Vec2<T> { x: T, y: T }

impl<T> Vec2<T> {
    fn new(x: T, y: T) -> Self { Vec2 { x, y } }
}

impl Vec2<f32> {
    fn length_squared(self) -> f32 { self.x * self.x + self.y * self.y }
}

struct Wrapper<T> { value: T }
trait Bigger { fn bigger_than(self, other: &Self) -> bool; }

impl<T needs Ord> Bigger on Wrapper<T> {
    fn bigger_than(self, other: &Self) -> bool { self.value > other.value }
}
```

```ofan
# error: `T` is not declared
#   help: `impl<T> Wrapper<T>`
struct Wrapper<T> { value: T }

impl Wrapper<T> {
    fn get(self) -> i32 { 0 }
}
```

```ofan
# error: duplicate method `draw` on `Entity`
struct Entity { x: i32 }

impl Entity {
    fn draw(self) { }
}

impl Entity {
    fn draw(self) { }
}
```

In the next example the two untagged `&` of the header are one region of the impl.

```ofan
# compiles
struct Cell { alive: bool }
struct Grid { cells: Vec<Cell>, w: usize }
trait Lookup with Item { fn first(self) -> Option<Self::Item>; }

impl Lookup on &Grid with Item = &Cell {      # one region for both `&`
    fn first(self) -> Option<Self::Item> { self.cells.get(0) }
}
```

```ofan
# error: the untagged `&` of this header are one region, and `&str` sits behind `&mut`, where regions must be equal
#   help: `impl<r1, r2> Size on &r1 mut Vec<&r2 str>`
trait Size { fn size(self) -> usize; }
impl Size on &mut Vec<&str> {
    fn size(self) -> usize { self.len() }
}
```

### Constants in an impl

`const NAME: Type = expr;` in an `impl` block of a type is an associated constant, reached as `Vec2::ZERO`. Constants are described in Part 8. Constants in traits are not in this version.

---

## 3.8 Traits

A trait names a set of methods and associated types that a type may implement.

```ebnf
trait-decl = "trait" , name , [ "<" , trait-parameters , ">" ] ,
             [ "with" , assoc-types ] , [ "needs" , bounds ] , "{" , { trait-item } , "}" ;
assoc-types = assoc , { "," , assoc } ;
assoc       = name | "(" , name , "needs" , bounds , ")" ;
trait-item  = function ;           (* a body is optional *)
```

### Declaration

- A trait header is `trait Name<params> with AssociatedTypes needs Supertraits {`. Both clauses are optional and appear in that order.
- The supertraits are a bound list joined by `+`. `trait Error needs Debug + Display {`. A comma there is an error that shows `+`.
- The items of a `with` list are separated by commas. Each is `Name` or `(Name needs Bounds)`.
- A requirement on an associated type is always in parentheses, even one bound. So in `trait Name with Item needs X {`, `X` is a supertrait, never a requirement on `Item`.
- A `with` after a bound inside a `needs` clause attaches to that bound.
- A method signature in a trait is a function with `;` in place of the body, or with a body (see Default bodies).
- The receiver mode is always written in a trait signature: `self`, `mut self` or `move self`. It is never inferred in a trait.
- `Self` in a trait is the type that implements it.
- A trait impl is checked against the trait: each method writes the receiver the trait declares. A written `self` is also accepted where the trait declares `mut self`, and it then means `mut self`. Any other mismatch is an error that shows the trait's receiver.
- The methods of a trait carry no order.
- Constants in traits are not in this version.
- Calling methods through `dyn Trait` is described in Part 4. `unsafe trait` is described in Part 9.

```ofan
# compiles
trait Counter {
    fn peek(self) -> i32;
    fn increment(mut self);
    fn into_total(move self) -> i32;
}

struct Tally { n: i32 }

impl Counter on Tally {
    fn peek(self) -> i32 { self.n }
    fn increment(mut self) { self.n += 1; }
    fn into_total(move self) -> i32 { self.n }
}

trait Animal { fn legs(self) -> u32; }
trait Pet needs Animal + Debug { fn tricks(self) -> u32; }
```

### Associated types

- `with Item` declares an associated type of the trait. An impl binds it: `with Item = i32`.
- It is named `Self::Item`, or `I::Item` for a parameter `I`. See 3.6.
- A trait with an associated type has one binding per implementing type.

```ofan
# compiles
trait Container with (Item needs Display) {
    fn first(self) -> Self::Item;
}

struct Bytes { a: u8, b: u8 }

impl Container on Bytes with Item = u8 {
    fn first(self) -> Self::Item { self.a }
}

struct Countdown { n: i32, limit: i32 }
trait Source with Item { fn next(mut self) -> Option<Self::Item>; }

impl Source on Countdown with Item = i32 {
    fn next(mut self) -> Option<Self::Item> {
        if self.n < self.limit { self.n += 1; Some(self.n) } else { None }
    }
}
```

### Trait parameters

- A trait may declare parameters: `trait Convert<T>`. Bounds on them are written as in functions. Requirements are not valid in the header.
- A type may implement one trait several times when the arguments differ.
- Guideline: if the implementor fixes the type (an iterator's `Item`), use `with`. If one type may have several, use a parameter.
- A trait parameter may have a default: `trait Scale<Rhs = Self>`. Defaults are valid on traits only.
- Two impls of one trait for one type must not overlap. If any type could match both, it is an error that shows that type.
- The impl for a call is chosen from the argument types and the expected type known at the call, in source order. A later use of the result does not choose.
- When that is not enough, it is an error that lists the candidates and the way to choose: `From::<IoError>::from(x)`.
- There is no specialization.

```ofan
# compiles
struct Celsius { deg: f32 }

trait Convert<T> { fn convert(self) -> T; }

impl Convert<i32> on Celsius { fn convert(self) -> i32 { self.deg as i32 } }
impl Convert<f64> on Celsius { fn convert(self) -> f64 { self.deg as f64 } }

struct Meters { v: f32 }
trait Scale<Rhs = Self> { fn scale(self, by: &Rhs) -> Self; }

impl Scale on Meters {
    fn scale(self, by: &Meters) -> Meters { Meters { v = self.v * by.v } }
}

fn main() {
    let c = Celsius { deg = 21.5 };
    let whole: i32 = c.convert();           # the expected type chooses the impl
    print(f"{whole}");
}
```

```ofan
# error: the impl of `Convert` for `c.convert()` cannot be chosen at the call; a later use does not choose
#   help: `let y: i32 = c.convert();`
struct Celsius { deg: f32 }
trait Convert<T> { fn convert(self) -> T; }
impl Convert<i32> on Celsius { fn convert(self) -> i32 { self.deg as i32 } }
impl Convert<f64> on Celsius { fn convert(self) -> f64 { self.deg as f64 } }
fn take_i32(n: i32) { }

fn main() {
    let c = Celsius { deg = 1.0 };
    let y = c.convert();
    take_i32(y);
}
```

### Default bodies

- A trait method may have a body. An impl may leave it out or replace it with a method of the same name and signature.
- A default body is checked against the receiver written in the trait.
- A default body uses only what the trait guarantees: its other methods, the bounds in its header and its associated types. It knows no fields of `Self`.
- A replacement cannot call the default it replaces.
- A missing method is an error that lists the required methods that are missing and those that already have a body.
- If two traits give the same method name to a type, `x.name()` is an error that lists the traits and suggests `Trait::name(x)`.
- If the type's own method and a trait method share a name, the type's own method is chosen. The help shows the full form for the trait one.
- Adding a method with a body to a published trait does not break existing impls.

```ofan
# compiles
trait Scorer {
    fn score(self) -> i32;
    fn is_high(self) -> bool { self.score() > 100 }
}

struct Player { points: i32 }

impl Scorer on Player {
    fn score(self) -> i32 { self.points }
}
```

```ofan
# error: `Square` does not implement `area`; `name_len` already has a body
trait Shape {
    fn area(self) -> f64;
    fn name_len(self) -> usize { 5 }
}

struct Square { side: f64 }

impl Shape on Square { }
```

```ofan
# error: `id` is a method of both `A` and `B`
#   help: `A::id(s)` or `B::id(s)`
trait A { fn id(self) -> i32; }
trait B { fn id(self) -> i32; }
struct S { n: i32 }
impl A on S { fn id(self) -> i32 { self.n } }
impl B on S { fn id(self) -> i32 { self.n + 1 } }

fn main() {
    let s = S { n = 1 };
    let k = s.id();
}
```

### Who may write an impl

An impl is allowed only where no two packages can write the same one.

- An inherent impl is written only in the package that declares the type, in any of its modules. For the types of the compiler (`str`, `[T]`, the numbers) that package is the standard library. `impl dyn Tr { ... }` is written in the package of `Tr`.
- A trait impl `impl Trait<A1, ..., An> on T` is allowed when the trait is declared in the package.
- Otherwise it is allowed when one of the types `T, A1, ..., An`, read in that order, is local and no type before it is a bare parameter.
- A local type is a struct or enum declared in the package, or `dyn Tr` with `Tr` a trait of the package. `&L`, `&mut L` and `Box<L>` are local when `L` is.
- A bare parameter is a type parameter, or `&T`, `&mut T` or `Box<T>` with `T` a bare parameter, at any depth. A projection of a parameter (`I::Item`) is also a bare parameter.
- A local type inside another type does not count: `impl Display on Vec<Meters>` is refused.
- An impl on a bare parameter as `T` (`impl<T needs Display> Show on T`) is written only in the package of its trait.
- The overlap check assumes that every impl that another package could add without a breaking change may exist. `impl<T needs Display> Show on T` and `impl Show on geo::Point` overlap even if `Point` has no `Display` today.
- The closure traits are the exception: a type implements them only as Part 5 says.
- The requirements of an impl count in the overlap check as the bounds of its parameters do. They never make a type local.
- An impl may not rely on a local type lacking an impl that another package can write.
- A refused impl is an error that starts with one sentence that states the rule for its case. The help suggests a struct of the package that holds the foreign type, a trait of the package, or, when a bare parameter comes before the local type, one impl for each concrete type.
- `derive` is written in the module of the type, so it always meets these rules.
- A program (an entry point, see Part 2) may write a trait impl whose trait and types are all declared in other packages, when none of `T, A1, ..., An` is a bare parameter. The overlap check still assumes the impls that the library layers (`core`, `alloc`, `std`) may add. If a dependency later adds an overlapping impl, the build fails at the update that brings it in, and the error suggests deleting the program's own impl. A program is never a dependency.
- For a library: adding an impl in which a bare parameter stands as `T` or as a trait argument is a breaking change, unless the trait is new in the same release or the type is new and not a bare parameter. Adding any other impl is compatible, except `impl Drop` on an exported type and an impl of a closure trait.
- Adding a general impl to a published trait is a breaking change, because it can overlap impls written downstream.

```ofan
# compiles
struct Vec2 { x: f32, y: f32 }
struct Meters { v: f32 }

impl Equal on Vec2 {                     # the type is local
    fn equal(self, other: &Vec2) -> bool { self.x == other.x && self.y == other.y }
}

impl From<Meters> on f32 {               # a trait argument is local
    fn from(m: Meters) -> f32 { m.v }
}
```

```ofan
# error: `T` comes before the local type `Meters`, so another package could write the same impl
#   help: write one impl for each concrete type
struct Meters { v: f32 }

impl<T> From<Meters> on T {
    fn from(m: Meters) -> T { todo() }
}
```

```ofan
# error: neither `Equal` nor `geo::Point` is declared in this package
#   help: a struct of this package can hold it: `struct PointView { inner: geo::Point }`
impl Equal on geo::Point {
    fn equal(self, other: &geo::Point) -> bool { todo() }
}
```

---

## 3.9 `derive`

`derive` asks the compiler to write an `impl` of a standard trait for a type, field by field.

```ebnf
derive-statement = "derive" , trait-name , { "," , trait-name } , "on" , type , ";" ;
```

- `derive Equal, Compare, Clone on Type<T>;` is a statement that ends with `;`. It names one type.
- It is written in the same module as the type. The editor suggests placing it right below the type.
- The order of the traits in the list carries no meaning.
- `derive` is the only way to generate an impl. There are no macros and no user-defined syntax. An attribute never adds code.
- The traits that `derive` knows are `Equal`, `Compare`, `Ord`, `Hash`, `Clone`, `Default`, `Debug` and `TryFrom`. `TryFrom` is valid on field-less enums only. A library trait derives through its generator, in the same statement (see Part 8).
- The code is generated field by field in declaration order. For an enum it is generated variant by variant, in order.
- Every field must implement the trait. The error names the field.
- Deriving a trait that the type already implements by hand is an error.
- `Copy` is not derived. It is inferred, or written with `copy struct` (see Part 6).
- In a generic type, each parameter that appears in a field automatically needs the derived trait. A length parameter needs nothing. `derive Default` on an enum adds no requirement on any parameter.
- The type is written with the names of its own declared parameters: `derive Debug on View<r1, T>;`. Any other argument is an error. The statement declares them.
- On a type whose parameters carry a bound (see 3.6), the generated impl has the same bound, and each projection a field names needs the derived trait.
- `derive Default` on a struct calls `default` for each field. On an enum it builds the variant marked `@default`: exactly one variant without fields must carry it, and the error says which is missing or repeated.
- `derive Ord` needs `Equal` and `Compare` on the type, derived or written. The error shows `derive Equal, Compare, Ord on T;`.
- A `derive` statement takes `@target` and no other attribute.
- The generated code is ordinary code. An error in it points at the `derive` and at the field it came from.
- What each trait means is described in Part 10: `Equal`, `Compare` and `Ord`, `Clone`, `Hash`, `Default` and `Debug`.

```ofan
# compiles
struct Point { x: i32, y: i32 }
derive Equal, Clone, Debug on Point;

struct Pair<T> { a: T, b: T }
derive Equal, Debug on Pair<T>;              # `T` needs `Equal` and `Debug`

struct Stats { hits: u32, misses: u32, ratio: f32 }
derive Default on Stats;

enum Mode {
    @default
    Normal,
    Fast,
    Safe,
}
derive Default on Mode;

enum Op { Load = 0x10, Store }
derive TryFrom on Op;

fn main() {
    let mut s = Stats::default();
    s.hits += 1;
    print(f"{s.hits}");
}
```

```ofan
# error: field `value` of type `f32` has no `Ord`
struct Reading { value: f32 }
derive Equal, Compare, Ord on Reading;
```

```ofan
# error: a derive names the type with its own parameters
#   help: `derive Equal on Pair<T>;`
struct Pair<T> { a: T, b: T }
derive Equal on Pair<i32>;
```

### Generating other code

- Apart from the impls that the compiler supplies on its own, items are generated for a type only where its author writes `derive`.
- A library generator receives a read-only description of the declaration: name, parameters, fields or variants with their names, types, visibility and attributes. It never sees function bodies and never reads files, the network or the environment.
- A generator gives the same output for the same input. Its output is ordinary code, checked like written code.
- A generator adds only impls of its own trait for the derived type, and helper items (functions, constants and types, never impls) that written code cannot name. It cannot change the type or touch other items.
- A generator declares the attributes it reads. They are written with the local name of the generator's package: `@json.rename("e-mail")`. An unknown one is an error that suggests the closest name.
- Code generated from external files is made before compiling and committed with the package (see Part 11).
