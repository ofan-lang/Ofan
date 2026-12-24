# The Ofan Reference

## Part 2. Program structure

This part describes how an Ofan program is put together: statements and blocks, packages and files, the module tree, imports and names, visibility, attributes, the entry point and the order of items. What each statement and item means is given in later parts.

---

## 2.1 Statements and blocks

A block holds statements and ends with an optional value; a statement ends with `;` unless it is a block-like expression of type `void` or `never`.

### What a block holds

- A block is written with braces `{ }`. The braces are never optional (see 1.3).
- A block holds `let` statements, expression statements and `const` items.
- A `const` of a block is visible from its line to the end of the block.
- Any other item in a block is an error that says to declare it at module level.
- There are no statements at the top level of a file. Code runs from `main` (see 2.6).

### Statement termination

- An expression statement ends with `;`. A `let`, a `const`, a `use`, an `alias`, a `derive` and a signature without a body also end with `;`.
- A newline never ends a statement.
- The exception is a block-like expression at the start of a statement: `if`, `match`, `loop`, `while`, `for`, `unsafe { }` or a block.
- It ends at its closing `}` and needs no `;` when its type is `void` or `never`.
- A block-like statement of any other type needs `;` unless it is the last expression of its block.
- A result that a statement ignores may also be an error. See Part 5.
- Match arms are separated by `,`, including after a block. The comma after the last arm is optional. A missing comma is an error that says to add it after the `}`.

```ebnf
block          = "{" , { statement } , [ expression ] , "}" ;
statement      = let-statement | const-item | expression-statement ;
expression-statement = expression , ";"
                     | block-like-expression ;   (* only when its type is void or never *)
block-like-expression = if | match | loop | while | for | unsafe-block | block ;
```

```ofan
# compiles
fn run(n: i32, flag: bool) {
    const LIMIT: i32 = 10;
    let mut total = 0;
    for i in 0..n { total += i; }          # block-like and void: no `;`
    if total > LIMIT { print("big"); }
    match flag {
        true => { print("on"); },
        false => print("off"),
    }
    let kind = if flag { 1 } else { 2 };   # a `let` ends with `;`
    if flag { 1 } else { 2 };              # type i32, not last: needs `;`
    print(f"{kind}");
}
```

```ofan
# error: expected `;` after the statement
#   help: a statement ends with `;`; a newline does not end it
fn run() {
    let a = 1
    let b = 2;
}
```

```ofan
# error: this `if` has type `i32` and is not the last expression of its block
#   help: end it with `;`
fn run(flag: bool) {
    if flag { 1 } else { 2 }
    print("done");
}
```

### After a block-like statement

- After a block-like statement, `.`, `?`, `as` or a binary operator that cannot start an expression is an error. It suggests parentheses or a `let`.
- A token that can start an expression (`*`, `-`, `&`, `(`, `[`) starts the next statement.
- When that token is on the same line as the `}`, it is a warning that suggests a new line or parentheses.

```ofan
# error: `+` cannot continue a statement that ended at `}`
#   help: write `(if flag { 1 } else { 2 }) + 3`, or bind the `if` with `let`
fn pick(flag: bool) -> i32 {
    if flag { 1 } else { 2 } + 3
}
```

```ofan
# compiles
# warning: `*p` starts a new statement here, not an operand of the `if`
#   help: put it on a new line, or write the `if` in parentheses
fn read(flag: bool, p: &i32) -> i32 {
    if flag { print("flag"); } *p
}
```

### Block values

- The value of a block is its final expression, written without `;`.
- A block with no final expression has type `void`. Ending an expression with `;` makes it a statement.
- The value of a function body is the value of its block (see Part 3).
- An `if` without `else` has type `void`; `while` and `for` have type `void`.
- A branch of an `if` without `else` whose type is neither `void` nor `never` is an error that suggests `else`.
- A `loop` has type `never` when no `break` leaves it, and `void` otherwise. `break` carries no value.
- The branches of `if ... else` and the arms of a `match` must all have one type. A branch of type `never` takes any type. See Part 5.

```ofan
# compiles
fn area(side: i32) -> i32 {
    let doubled = {
        let half = side / 2;
        half * 2
    };
    doubled * side
}
```

### Declaring a variable without a value

- `let x;`, `let mut x;`, `let x: T;` and `let mut x: T;` declare a variable without a value. The pattern is a single name.
- Every read, borrow, move or capture of `x` must come after an assignment on every path that reaches it.
- Branch conditions are not evaluated for this check: `if true` counts as a branch.
- An immutable variable must not be assigned again on a path that has already assigned it. The error suggests `let mut`.
- A `while` or `for` body may run zero times. A `loop` is left only through its `break`s.
- The first assignment initializes the variable and drops nothing. The variable is dropped only on the paths where it was assigned.
- A `let` without a value never hides a local name.

```ofan
# compiles
fn show(n: i32) {
    let label;
    if n > 0 { label = "positive"; } else { label = "not positive"; }
    print(label);
}
```

```ofan
# error: `total` may be unassigned here: it is assigned only when `ready` is true
#   help: assign it in an `else` branch, or give it a value at the `let`
fn show(ready: bool) {
    let total: u32;
    if ready { total = 1; }
    print(f"{total}");
}
```

```ofan
# error: a `let` without a value binds one name
#   help: `let a; let b;`
fn pair() {
    let (a, b);
}
```

### Assignment

- `a = b` and `a op= b` are expressions of type `void`.
- An assignment is valid as an expression statement, as the final expression of a block and as a match arm.
- Anywhere else (an argument, an operand, a condition) it is an error that suggests its own statement.

```ofan
# error: `x = 5` assigns and has type `void`, and a condition needs a `bool`
#   help: `x == 5` compares
fn check(mut x: i32) {
    if x = 5 { print("five"); }
}
```

### Struct literals in heads

- The head of an `if` or `while`, the scrutinee of `match`, the expression after `=` in `if let` and `while let`, and the expression of `for ... in` are heads.
- In a head, a struct or variant literal must be inside parentheses, brackets or braces that the head itself opens.
- After a path, a `{` in a head always starts the body.
- A `{` that follows a type, such as the return type of a closure, is never a literal.
- A `{` directly after the `)` of a closure's parameters is the closure's body. A closure without a block body at the top level of a head is an error.
- Patterns are not affected: `if let Event::Key { code, .. } = e { ... }` is valid.
- When the body looks like the fields of a literal (`name = expr,`), the error suggests parentheses.

```ofan
# compiles
struct Point { x: i32, y: i32 }

fn norm1(p: Point) -> i32 { p.x + p.y }

fn home() {
    if norm1(Point { x = 0, y = 0 }) == 0 { print("home"); }
    if (Point { x = 1, y = 1 }).x == 1 { print("one"); }
}
```

```ofan
# error: `Point { x = 0, y = 0 }` is read as the body of the `if`
#   help: write the literal in parentheses: `(Point { x = 0, y = 0 })`
struct Point { x: i32, y: i32 }

fn home() {
    if Point { x = 0, y = 0 }.x == 0 { print("home"); }
}
```

Evaluation order inside statements is left to right; see Part 5 and Part 7.

---

## 2.2 Packages, files and the module tree

A package is a directory of `.ofan` files under `src/`, and each file is a module.

### Packages

- A package is a directory with a root file. Its source files are the `.ofan` files under `src/`.
- A single file is also a package, so `ofan run hello.ofan` needs nothing else.
- A package with a manifest `Ofan.toml` states its name, edition, layers and dependencies there. See Part 11.
- A single-file package may state its edition in a comment on its first line (see 1.2).
- The root file is `src/main.ofan` or `src/lib.ofan`; for a single file, the file.
- A package with both `src/main.ofan` and `src/lib.ofan` is an error that names both. A program and its library are two packages of one workspace.
- No file under `src/` other than the root may be named `main.ofan` or `lib.ofan`.

### Files and modules

- Each file `x.ofan` is the module `x`.
- A directory `x/` holds the submodules of `x`. The items of `x` itself are in `x.ofan`, next to the directory. There is no second form (`x/mod.ofan`).
- A file has no declaration in any other file. There is no `mod name;`.
- Every `.ofan` file under `src/` is compiled. A file listed in the `modules` key of a target table of the manifest is compiled only in the builds that list it. See Part 11.
- A file under a directory `x/` is compiled only in a build that compiles `x.ofan`.
- Moving a file changes the paths of its items.
- A file carries no attributes. Settings for a whole file go in the manifest.

```
src/main.ofan            root file
src/lexer.ofan           module `lexer`
src/lexer/numbers.ofan   module `lexer::numbers`
```

### Inline modules

- `mod name { ... }` declares an inline module. It is the only form of `mod`.
- An inline module sees every name that is in scope where it is written: the declarations and imports of the enclosing module, out to the module of the file, then the prelude.
- Its own declarations and imports hide those names inside it, with no error and no warning. Among its own names, one name still cannot repeat (see 2.3).
- A `use` inside an inline module still starts at the root (see 2.3).
- A name that an inline module sees is not one of its members: `use util::parse;` is valid only when `parse` is declared in `util` or re-exported there with `pub use`.
- Only an inline module sees an enclosing module. A file module sees nothing of the module of its directory or of the root, except through paths and `use`.
- A `priv` item of the enclosing module is visible inside an inline module.
- Items and imports of a test-only inline module (`@target(test)`) are in scope only for other test-only items.

```ofan
# compiles
fn parse(s: &str) -> i32 { s.len() as i32 }

mod util {
    fn trimmed(s: &str) -> i32 { parse(s) }      # the `parse` of the enclosing module
}

mod fake {
    fn parse(s: &str) -> i32 { (s.len() as i32) + 1 } # hides the outer `parse` inside `fake`
    fn seven() -> i32 { parse("seven") }         # the inner one
}

@target(test)
mod tests {
    @test
    fn counts() {
        if parse("21") != 2 { panic("parse is wrong"); }
    }
}

fn main() {
    let n = util::trimmed("abc");
    print(f"{n}");
}
```

```ofan
# error: `parse` is not a member of `util`; `util` only sees it from src/main.ofan
#   help: `parse` is a fn of the root file; write `use parse;`
# src/main.ofan is the file above
# src/lexer.ofan
use util::parse;
```

---

## 2.3 Imports, names and the prelude

Every name in a file comes from a declaration, a `use`, an enclosing inline module or the prelude.

### use

- `use path::Name;` brings a name into the module.
- `use path::Name as Other;` renames it.
- `use path::(a, b);` brings several. A group holds names and `name as other`.
- A group cannot nest. `use a::(b::(c, d), e);` is an error that shows two `use` lines.
- Any visible item can be imported: modules, types, aliases, functions, constants, statics, traits and the variants of an enum.
- `use` is written at module level only, inside a file module or an inline module.
- `priv use` is an error: an import with no mark is already private to its module.
- There is no `use path::*`. The error names the `use` that lists the names.
- `import`, `module` and `using` are not Ofan words for these forms; see 1.5.
- Without `use`, the full path works anywhere: `math::sqrt(x)`.
- An import that nothing uses is a warning.

```ebnf
use-item  = "use" , path , [ "as" , name ] , ";"
          | "use" , path , "::" , "(" , use-entry , { "," , use-entry } , [ "," ] , ")" , ";" ;
use-entry = name , [ "as" , name ] ;
path      = name , { "::" , name } ;
```

```ofan
# compiles
# src/lexer.ofan
struct Token { kind: u8 }
fn tokenize(text: &str) -> Token { Token { kind = text.len() as u8 } }

# src/main.ofan
use lexer::(Token, tokenize);

fn main() {
    let t: Token = tokenize("abc");
    print(f"{t.kind}");
}
```

```ofan
# error: `use` with `*` does not exist; name what you import
#   help: `use lexer::(Token, tokenize);`
use lexer::*;
```

### Paths

- `::` names the items of modules and types: `Dir::South`, `Point::new(0.0, 0.0)`, `math::sqrt(x)`.
- `.` accesses fields and calls methods on values: `shape.area()`.
- They never overlap. `.` on a type or module name, or `::` on a value, is an error with a suggestion.
- Casing plays no role in name resolution.
- Every `use` path starts at the root. Its first segment is a name of the root namespace, the name of a dependency or a library layer the package uses (`core`, `alloc`, `std`).
- There are no relative paths and no `crate::`, `super::` or `self::`.
- A dependency, or a layer, with the name of an item or module of the root is an error that names both and asks to rename the dependency in the manifest.

### The root namespace

- The root namespace holds the items declared in the root file and the modules of the root (the files and directories next to it under `src/`).
- It is one namespace. A file `lexer.ofan` and a `fn lexer` in the root file are an error that names both.
- A name of the root namespace may be the first segment of every `use` path and of every path of two or more segments, so `use Config;` and `Direction::North` are valid in every module.
- A path of one segment is a name in scope. In another module a root item is written bare only after a `use`.
- The error for a bare root item that is not in scope names the root file and suggests `use Name;`.
- The first segment of a path of two or more segments is looked up in scope first, and then in the root namespace, the dependencies and the layers.
- The first segment of a `use` is looked up only in the root namespace, the dependencies and the layers.
- The imports of the root file are not names of the root namespace.

### Scopes

Names are looked up in this order, innermost first:

1. the locals and pattern bindings of the enclosing blocks;
2. the parameters of the function or closure;
3. the generic parameters of the function, then of its impl or trait;
4. `Self`;
5. the declarations and imports of the module;
6. the enclosing inline modules;
7. the prelude;
8. the built-in types.

- A one-segment name takes the innermost match.
- The first segment of a longer path takes the innermost module, type, alias, enum, trait or type parameter.
- A local, parameter or pattern binding that has the name of one of these, when the binding's scope uses that name as the first segment of a path, is an error. It names both and suggests a rename.
- A local may hide a name of the module or of the prelude. It may not hide a built-in type name.

```ofan
# compiles
# src/main.ofan
enum Direction { North, South, East, West }
struct Config { verbose: bool }
fn parse(s: &str) -> i32 { s.len() as i32 }
fn main() { print("ok"); }

# src/lexer.ofan
use Config;                         # an item of the root file
use Direction::(North, South);      # a path that starts at a root item
use parse as parse_root;

fn start(cfg: &Config) -> bool { cfg.verbose }
fn turn(up: bool) -> Direction { if up { North } else { Direction::East } }
fn count(src: &str) -> i32 { parse_root(src) }
```

```ofan
# error: `parse` is not in scope in `lexer`; it is a fn of the root file src/main.ofan
#   help: `use parse;`
# src/lexer.ofan
fn count(src: &str) -> i32 { parse(src) }
```

```ofan
# error: the local `json` has the name of the module `json`, which its scope uses as the start of a path
#   help: rename the local: `let doc = json::parse(s)?;`
# the package depends on `json`
fn reformat(s: &str) -> Checked<String, json::Error> {
    let json = json::parse(s)?;
    json::write(&json)
}
```

### One namespace per module

- A module has one namespace: types, aliases, functions, constants, statics, traits, submodules and imported names do not repeat a name.
- Two imports of one name, or an import and a declaration, are an error that suggests `as`.
- A `pub use` of a submodule of the writing module adds no name and is the exception (see 2.4).
- A function and a type cannot share a name.

### Variants

- Inside the module that declares an enum, its variants are written bare when the name is unique there: no other item, import, prelude name or variant of another enum of that module has it.
- A variant with a repeated name hides nothing and is written with its path.
- In another module a variant is written bare only when its name is in scope, through the prelude or a `use`. Otherwise it is written with its path (`Direction::North`).
- A bare name in a pattern is a variant when it resolves to one in scope; otherwise it is a binding.

### The prelude

The prelude is the set of names every module sees without `use`; the full list is in Part 10.

- It holds `Option` and `Checked` with their variants, `Ordering` (its variants are written with their path), the basic traits (copying, comparison, hashing, formatting, iteration, conversion, closures and thread safety), and a few functions (`drop`, `panic`, the assertions, `unreachable` and `todo`).
- With the `alloc` layer it adds `Box`, `Vec`, `String`, `ToString` and `AnyError`. With `std` it adds `print`, `print_inline` and `eprint`.
- Each library layer includes the layers below it: `std` includes `alloc` and `core`.
- A package that does not use a layer has none of its names in its prelude, and the error for one names the layer.
- The prelude comes from the layers of the manifest only. A feature never changes it.
- Everything else is reached by a path or a `use`, and a path to the library starts with its layer: `use std::io::read_line;`.
- A declaration or an import of a module hides a prelude name. In an inline module, a name seen from an enclosing module also hides it.
- The prelude changes only with an edition.
- A variant whose name is a prelude trait (`enum Level { Debug, Info }`) is written with its path, and the error names the prelude trait.

```ofan
# compiles
enum Level { Debug, Info }

fn code(l: Level) -> i32 {
    match l {
        Level::Debug => 0,
        Level::Info => 1,
    }
}
```

### Built-in types

- `bool`, `char`, `str`, `void`, `never`, `i8`, `i16`, `i32`, `i64`, `u8`, `u16`, `u32`, `u64`, `isize`, `usize`, `f32` and `f64` are in a scope outside the prelude that every module sees. So `str::from_utf8` and `i64::parse` always resolve.
- A declaration, an import, a generic parameter or a local binding with one of these names is an error that says the name is a built-in type. A field may have such a name.
- The library modules `core::str` and `core::char` are reached only by a path of two or more segments that starts at `core`, `alloc` or `std`. Importing them under their own name is an error.
- A path whose first segment is `str` or `char` always starts at the built-in type.

```ofan
# error: `str` is a built-in type and cannot be declared
struct str {}
```

```ofan
# error: `i32` is a built-in type; choose another name
fn f() {
    let i32 = 5;
}
```

---

## 2.4 Visibility

An item with no mark is visible in its package, `pub` exports it, and `priv` limits it to its module.

### The three levels

- With no mark an item is visible in its whole package.
- `pub` makes an item visible to other packages when a path reaches it.
- `priv` limits an item to its module and the modules inside it.
- Exported means marked `pub`. The contract rules for exported items (Part 3) apply to exactly those items.
- The marks are written on functions, types, traits, aliases, constants, statics, inline modules, methods and fields.
- The variants of an enum are as visible as the enum. The methods of a trait impl follow the trait.
- A field with no mark of a `pub` type is not visible outside the package: the type is opaque outside and open inside.
- `priv` is a reserved word.
- An error for an item that is not visible says where it is declared and which mark would make it visible.

### Reaching an item from another package

From another package, an item is reached by a path whose modules are all exported.

- The root module is exported.
- A file module is exported when the module that contains it writes `pub use` with the module's full path from the root. The root writes `pub use lexer;`, and `lexer.ofan` writes `pub use lexer::numbers;` for its submodule `numbers`.
- Such a `use` names a submodule of the module that writes it. It adds no second name, and a module carries no `pub` mark.
- A `pub use` of a module that is not a submodule of the writing module re-exports nothing. It is an error that shows the line to write in the module that contains it.
- An inline module is exported when it is `pub mod`.
- `pub use` of an item adds another path to it. That path is reachable when the module that writes it is exported.
- A `pub` item that no reachable path reaches is a warning. The help shows the `pub use` line in the root. A program has no dependents and gets no such warning.
- Splitting, moving or renaming a file that is not exported never changes the public paths.

### Signatures

- An exported signature may not name an item less visible than itself. The error names each part and the mark it needs, or the `pub use` line in the root for an item of a file module that is not exported.
- An exported signature is every type and trait that an exported item names anywhere in what another package can see of it, type arguments included. An alias is replaced by the type it names.
- A type is as visible as its least visible part. An impl is as visible as its least visible part: its trait, its type and its trait arguments.
- An item that is not visible outside the package is not checked.
- A supertrait less visible than its `pub` trait is allowed and seals the trait: other packages use it but cannot implement it. The error for such an impl says so.

```ofan
# compiles
# src/lexer.ofan
pub copy struct Token { pub kind: u8, pos: u32 }   # exported; `pos` is seen inside the package only
pub fn width(t: &Token) -> u32 { t.pos + 1 }       # exported
fn is_space(c: char) -> bool { c == ' ' }          # the whole package
priv fn skip(n: usize) -> usize { n + 1 }          # `lexer` and its submodules only
```

```ofan
# compiles
# src/lib.ofan, root of the package lexkit
pub use lexer::(Token, width);    # lexkit::Token and lexkit::width
pub use ast;                      # the file module src/ast.ofan is exported

# src/lexer.ofan: not exported
pub copy struct Token { pub kind: u8, pos: u32 }
pub fn width(t: &Token) -> u32 { t.pos + 1 }

# src/ast.ofan
pub use ast::visit;               # its submodule src/ast/visit.ofan is exported
pub move struct Node { pub kind: u8 }

# src/ast/visit.ofan
pub fn walk(kind: u8) -> u8 { kind }
```

```ofan
# error: `lexkit::lexer` is not exported by `lexkit`
#   help: `use lexkit::Token;`
# in another package
use lexkit::lexer::Token;
```

```ofan
# error: `Leak` is pub, but `Secret` (through `Hidden`) is visible only in this package
#   help: mark `Secret` pub: `pub move struct Secret` (or `pub copy struct Secret`)
move struct Secret { v: u32 }
alias Hidden = Secret;
pub alias Leak = Hidden;
```

---

## 2.5 Attributes

An attribute configures how a declaration is compiled, linked or checked; it never adds code.

### Syntax

- An attribute is `@name`, optionally followed by arguments in parentheses. There is no space between `@` and the name, inside the name, or between the name and `(`.
- A name may be namespaced: `@ns.name`, where `ns` is the local name of a dependency that declares generated attributes.
- An attribute name, and each part of a namespaced name, is an identifier. A reserved word is not an attribute name, and a generator that declares one gets an error in its own package.
- Arguments are constant. An identifier or path argument is read by the attribute and is never looked up as a name (`c`, `packed` and `u8` in `@layout(tag = u8)`). The exceptions are a namespaced attribute whose definition says it resolves a path, and `@drops_only`, which compares its arguments with the parameters of its impl.
- The parser accepts any whitespace between attributes. The formatter puts one per line before the item.
- Some attributes make a promise the compiler cannot check. They are written with `unsafe` before the `@`: `unsafe @drops_only(T)`.

```ebnf
attribute = [ "unsafe" ] , "@" , name , [ "(" , [ arg , { "," , arg } , [ "," ] ] , ")" ] ;
name      = ident , [ "." , ident ] ;
arg       = literal | path | ident , "=" , ( literal | path )
          | ident , "(" , [ arg , { "," , arg } , [ "," ] ] , ")" ;
```

### Where attributes go

- Attributes go on items (`fn`, `struct`, `enum`, `trait`, `impl`, `const`, `static`, `mod`, `alias`, `use`, extern blocks and the declarations in them), fields, variants, statements and the final expression of a block.
- There are no file-level attributes.
- Each attribute lists where it is valid. One in another place is an error.
- A repeated attribute is an error unless its definition says it is repeatable. `@allow` is repeatable once per code.
- An unnamed constant `const _` takes only `@target` and `@allow`.
- A `derive` statement is an item for `@target` and takes no other attribute.
- The prefix of an item is written in this order: doc comment, attributes, visibility (`pub` or `priv`), `unsafe` (or `safe`, only on a function declaration inside an extern block), `extern "C"`, `copy` or `move`, then the keyword. Any other order is an error that shows this one.
- The vocabulary is closed. An unknown attribute is an error that suggests the closest known one. A namespaced attribute is checked against the declaration of its generator, and an unknown one is an error too.

```ofan
# compiles
@deprecated("use total")
pub fn sum(a: i32, b: i32) -> i32 { a + b }

@layout(c)
struct Pixel { r: u8, g: u8, b: u8 }

@open
pub move enum Event { Quit, Key(char) }
```

```ofan
# error: attributes come before `pub`; the order is doc comment, attributes, `pub` or `priv`, `unsafe`, `extern`, `copy` or `move`, then the keyword
#   help: `@open pub move enum Event`
pub @open move enum Event { Quit, Key(char) }
```

```ofan
# error: unknown attribute `@tset`
#   help: did you mean `@test`?
@tset
fn adds() {}
```

```ofan
# error: `@layout` needs a mode
#   help: `@layout(c)`, `@layout(packed)` or `@layout(align = N)`, or `@layout(tag = T)` on a field-less enum
@layout
struct Pixel { r: u8, g: u8, b: u8 }
```

### The attributes of version 1

The table lists each attribute, where it is valid and the part that defines it.

| Attribute | Valid on | Defined in |
| --- | --- | --- |
| `@layout(c)`, `@layout(packed)`, `@layout(align = N)` and their combinations | `struct` | 2.5, Part 3 |
| `@layout(tag = T)` | field-less `enum` | 2.5, Part 3 |
| `@open` | `pub enum`, `pub struct` | Part 3 |
| `@default` | enum variant without fields | Part 3 |
| `@deprecated("message")` | items, `alias`, `use` | Part 11 |
| `@variance(r1 = covariant, ...)` | `struct`, `enum` | Part 6 |
| `unsafe @drops_only(names)` | `Drop` impl | Part 6 |
| `@track_caller` | function with a body, method | Part 7 |
| `@symbol("name")` | imported or exported function, static of an extern block | Part 9 |
| `@thread_local` | `static` | Part 9 |
| `@entry` | `extern "C" fn` | Part 11 |
| `@panic_handler` | function | Part 11 |
| `@global_allocator` | `static` | Part 11 |
| `@interrupt("name")` | function | Part 11 |
| `@target(predicate)` | items, inline modules, `const _`, `derive` | Part 11 |
| `@test`, `@test(fails)`, `@test(fails = "text")` | free function | Part 11 |
| `@allow(code, "reason")` | items, fields, variants, statements, final expressions | Part 11 |
| `@generator(Trait, description = N)` | free function in the module that declares `Trait` | Part 11 |
| `@file_generator(description = N)` | public function of a dev-dependency | Part 11 |
| `@ns.name(args)` | declared by a generator | Part 11 |

- `@layout`, `@target` and `@test` change the configuration of a declaration: `@target` and `@test` decide in which builds it exists.
- A build with tests changes which functions exist, never what any function does. `not(test)` is an error.
- `@open` on an item that is not `pub`, on a variant or on a field is an error.
- `@deprecated("message")` gives a warning wherever the item is used.
- `@panic_handler` replaces the default panic handler. A program has at most one, dependencies included; two is an error that names both places.

### The modes of `@layout`

- Any `@layout` mode fixes the layout and lays the fields out in declaration order. Without `@layout` the layout is unspecified.
- `c` follows the C ABI of the target. `packed` means no padding and alignment 1.
- `align = N`, with `N` a power of two, raises the alignment to at least `N` and rounds the size up to a multiple of it. It never lowers either.
- `c` combines with `packed` or with `align`: `@layout(c, align = 8)`. `packed` together with `align` is an error.
- A bare `@layout` is an error that lists the modes.
- Level 3: `@layout`, `@symbol`, `@entry`, `@interrupt`, `@global_allocator` and `unsafe @drops_only` belong to code that works with layout, foreign code or hardware.
- `#[...]` is not an attribute form; see 1.2.

---

## 2.6 The entry point

A program starts at `fn main` in its root file.

- A program is a package whose root file declares `fn main`, or a package with `@entry`. A library is a package with neither.
- `main` has no parameters and no generic parameters.
- The result of `main` is `void` or `Checked<void, E>`, where `E` implements `Debug`.
- When `main` returns, the program ends with exit code 0.
- When `main` returns `Err(e)`, the program writes `e` to the error output and ends with code 1. See 7.5.
- A runtime failure follows Part 7.
- Another exit code is given with `std::process::exit(code)`. It does not return, runs no destructors and flushes standard output.
- The arguments of the program are read with `std::env::args`.
- There are no statements at the top level of a file. Code runs from `main`.
- A program without an operating system declares its entry with `@entry`; there is no `main`. A package with `@entry` is a program. See Part 11.
- The entry is one `extern "C" fn` with no parameters whose result is `never`. It may be in any file under `src/`.
- `@entry` together with the `std` layer is an error.
- A program is never a dependency. A dependency on one is an error that names it.
- A script of three lines still writes `fn main() { }`.

```ofan
# compiles
fn check(n: i32) -> Checked<i32, AnyError> { Ok(n) }

fn main() -> Checked<void, AnyError> {
    let n = check(3)?;
    print(f"{n}");
    Ok(void)
}
```

```ofan
# compiles
fn main() {
    print("hello");
}
```

```ofan
# error: `main` takes no parameters
#   help: read the arguments with `std::env::args`
fn main(args: Vec<String>) {
    print("hello");
}
```

```ofan
# error: `main` returns `void` or `Checked<void, E>`
fn main() -> i32 {
    0
}
```

```ofan
# error: statements are not allowed at the top level of a file
#   help: write them inside `fn main`
print("hello");
```

---

## 2.7 Item order

Each list of items is either order-significant, and written order is used, or order-insensitive, and the compiler never reports an error about order.

- The formatter never moves an item or a list entry. It decides spacing and line breaks only.
- An editor may offer an optional sort action, never an automatic one.

### Order-significant

- statements, and the evaluation of operands, left to right;
- function parameters and call arguments;
- generic parameters;
- the fields of a struct and the variants of an enum: they fix the order of derived `Compare`, `Hash` and `Debug`, and the implicit discriminants;
- match arms: the first match wins;
- the initializers of a struct literal: they are evaluated as written.

### Order-insensitive

- the traits in a `derive` list;
- the bounds in a `needs` list (`Equal+Ord`);
- the bindings of a `with` list;
- the attributes on one item;
- the entries of a `use` list;
- the methods inside an `impl` or `trait`;
- the items of a module: any item may be used before it appears.

The prefix of one item (attributes, `pub`, `unsafe`, `copy`) has a fixed order; see 2.5.

- Reordering the fields or variants of a type with a derived `Compare`, `Ord`, `Hash` or `Debug` changes its behavior. The editor hints when an edit does it.
- `ofan api-diff` classifies a reorder in a `pub` type.

```ofan
# compiles
fn main() {
    print(f"{double(21)}");
}

fn double(n: i32) -> i32 { helper(n) * 2 }   # used before `helper` appears

fn helper(n: i32) -> i32 { n }
```

```ofan
# error: `later` is not declared before this statement
#   help: a `let` is visible only after its line
fn main() {
    print(f"{later}");
    let later = 1;
}
```
