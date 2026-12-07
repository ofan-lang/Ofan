# The Ofan Reference

## Part 1. Lexical structure

This part describes how Ofan source text is split into tokens: files, comments, whitespace, names, reserved words, symbols and literals. The meaning of each token is given in later parts. Lexical errors are described here by their meaning; their exact wording is in the diagnostics catalog.

---

## 1.1 Source files and encoding

An Ofan source file is UTF-8 text.

- Source files are encoded in UTF-8.
- A byte order mark at the start of a file is ignored.
- Bidirectional control characters are an error anywhere in a file. This includes comments and string literals.
- To put such a character in a string, write it with `\u{...}` (see 1.8).
- LF and CRLF end a line. CRLF is read as LF everywhere in a file, inside raw strings too, so a program means the same text whatever line ends its checkout uses.
- A CR that is not followed by LF is an error.
- A file may start with a `#!` line, such as `#!/usr/bin/env ofan`. It is read as a comment (see 1.2).
- A single-file program may state its edition in a comment on its first line. See 1.2.

```ofan
# compiles
fn main() {
    let arrow = "\u{2067}";   # a bidirectional control, written as an escape
}
```

```ofan
# error: bidirectional control character in source
#   help: in a string, write it as `\u{...}`
fn main() {
    let s = "abc‮def";
}
```

```text
# error: a CR that is not followed by LF
#   help: end lines with LF or CRLF
let a = 1;<CR>let b = 2;      (<CR> stands for the single byte 0D)
```

---

## 1.2 Comments

A comment starts with `#`; there are line comments, block comments and doc comments.

### Line comments

- `#` starts a comment that runs to the end of the line.
- `##` followed by text, and any line of four or more `#`, are also line comments.
- A line comment ends at the end of the line.

### Block comments and doc comments

- A line that holds only `##` (spaces and tabs aside) opens a block comment.
- The block closes at the next line that holds only `##`.
- A line that holds only `###` opens a doc block. It closes at the next line that holds only `###`.
- Block comments do not nest.
- `### text` is a one-line doc comment. Consecutive ones form a single doc comment.
- A bare marker line right after a one-line comment with the same marker continues that comment as an empty line. It opens nothing.

### Doc comments

- A doc comment attaches to the next item, field or variant.
- It is written before the item's attributes.
- A doc comment that attaches to nothing is a warning.
- `ofan doc` renders doc comments as Markdown.

### Comment markers inside literals

Markers are recognized only outside literals. A line inside a string, raw string or format literal is text, even if it holds only `##` or `###`.

### Special comments

- A single-file package may state its edition on its first line, or on its second line when the first is a `#!` line: `# ofan edition = 2027`.
- A comment that starts with `# ofan edition` but is not that form is an error that shows the form.
- The same line anywhere else is an error that says where it goes. Inside a block comment, doc comment or literal it is plain text.
- In a package with a manifest, the line is an error that says the edition is set in `Ofan.toml`.
- A line comment that starts with `#[` or `#![` is a warning, because attributes are written `@name`. A space after the `#` (`# [derive(Debug)]`) keeps it a plain comment.
- A line comment at the start of a line whose `#` is directly followed by a C directive is a warning: `include <` or `include "`; `define`, `undef`, `ifdef` or `ifndef` followed by a space and a name; `endif`; `pragma` followed by a space; or `if 0`, `if 1` or `if defined`.
- A comment with a space after `#`, a doc comment and a comment after code never get this warning. A space after `#` (`# include`) keeps the line a plain comment.

```ebnf
line-comment  = "#" , { any character except newline } ;
block-comment = marker-line , { any line } , marker-line ;   (* same marker, "##" or "###" *)
marker-line   = ( "##" | "###" ) alone on its line ;
```

```ofan
# compiles
# a line comment
fn main() {
    let x = 1;  # a trailing comment
}

##
a block comment
that spans lines
##

### Adds two numbers.
fn add(a: i32, b: i32) -> i32 { a + b }
```

```ofan
# compiles
fn main() {
    let doc = `
    ##
    ##
    `;   # inside a raw string, `##` is text, not a comment marker
}
```

```ofan
# compiles
# warning: this line is a comment in Ofan; attributes are written `@name`, and derivation is the statement `derive Debug on T;`
#   help: `derive Debug on P;` after the type
#[derive(Debug)]
struct P { x: i32 }
```

```ofan
# compiles
# warning: this line is a comment in Ofan; C directives do not exist
#   help: `use` imports a module; integer types are built in (`u32`); write `# include` to keep this as a comment
#include <stdio.h>
```

---

## 1.3 Whitespace, lines and statement separators

Whitespace separates tokens, and `;`, `,` and `+` are the separators.

- The parser accepts any whitespace between tokens.
- Spacing is never significant to the compiler. The formatter chooses it.
- An expression statement ends with `;`. The exception is a block-like expression (`if`, `match`, `loop`, `while`, `for`, `unsafe { }` or a block) at the start of a statement: it ends at its closing `}` and needs no `;` when its type is `void` or `never`. See Part 5.
- LF and CRLF end a line (see 1.1). A line comment ends at the line end, and a newline between tokens is whitespace.
- A newline never ends a statement, and there is no automatic insertion of `;`.
- `;` terminates a statement or declaration: `let`, `const`, `use`, `alias`, `derive`, expression statements and bodiless signatures.
- `;` never separates elements inside brackets.
- A block is written with braces `{ }`. The braces are never optional, even around one statement. `if c { return x; }` may stand on one line.
- A closure body is an expression, so it may be written without braces (`fn(x) x + 1`). See Part 5.
- `,` separates independent elements: parameters, arguments, fields, variants, tuple and array elements, match arms, `use` list entries, attribute arguments, `with` bindings and `derive` lists.
- An optional trailing comma is accepted everywhere.
- `+` combines requirements on one type, only inside bound lists: `T needs Equal+Ord`.
- `|` means "any of" in patterns.
- There is no `and` for conjunction of bounds, and no repeated `needs`.
- The formatter writes no trailing comma on a single line. On broken lines it writes one element per line, each with a trailing comma.

```ofan
# compiles
fn main() {
    let a = 1;
    let b =
        2;
    let t = (1, 2, 3,);
}
```

```ofan
# error: expected `;` after the statement
#   help: a statement ends with `;`; a newline does not end it
fn main() {
    let a = 1
    let b = 2;
}
```

```ofan
# compiles
fn same<T needs Equal+Ord>(a: T, b: T) -> bool { a == b }
```

```ofan
# error: a comma between bounds; bounds are combined with `+`
#   help: `trait Error needs Debug + Display {`
trait Error needs Debug, Display { }
```

See Part 3 (declarations) and Part 5 (expressions) for how statements are formed.

---

## 1.4 Identifiers

An identifier names a variable, function, type, field or module; in v1 it is a run of ASCII letters, digits and `_` that does not start with a digit.

- An identifier contains only the ASCII letters `a`-`z` and `A`-`Z`, the ASCII digits `0`-`9` and `_`.
- It does not start with a digit. It may start with `_`.
- Names in other alphabets are not valid in v1.
- Letter case plays no role. The compiler neither requires nor warns about any casing style. Paths and fields are told apart by `::` and `.`, not by case.
- A reserved word cannot be used as an identifier. See 1.5 for the list and its exceptions.
- A reserved word is not an attribute name.
- A lone `_` is the wildcard in patterns and the discard in other positions. It is not a name.
- `_1000` is an identifier, not a number.
- The language sets no length limit on names.

```ebnf
identifier = ( letter | "_" ) , { letter | digit | "_" } ;
letter     = "a".."z" | "A".."Z" ;
digit      = "0".."9" ;
```

```ofan
# compiles
fn main() {
    let _tmp = 1;
    let total_2 = 2;
    let MyVar1 = 3;   # any casing is accepted
}
```

```ofan
# error: `copy` is a reserved word and cannot be a name
#   help: the compiler suggests another name
fn main() {
    let copy = 3;
}
```

---

## 1.5 Reserved words

Reserved words cannot be used as names anywhere, with the exceptions listed below.

### The reserved list

```text
fn let mut const static struct enum trait impl mod use alias
pub priv if else while for in loop match return break continue
true false void copy move unsafe as self Self
on needs with of derive dyn extern async await yield
```

- `i128` and `u128` are also reserved names. They are not part of v1.
- `true`, `false` and `void` are literals.
- `copy` and `move` are reserved everywhere.
- `alias` is reserved everywhere.
- `of` is reserved and is used for arrays only.
- `with` is reserved. Associated types are written with it.
- `async`, `await` and `yield` are reserved ahead of need. Using one as a name is an error that says it is reserved and has no meaning yet, and suggests another name.

### Words that are not reserved

- `type` is an ordinary name.
- `never`, `Option`, `Checked`, `Ok`, `Err`, `Some`, `None` and `where` are ordinary names.
- `safe` and `raw` are contextual. `safe` is a word only directly before `fn` in a declaration inside an extern block. `raw` is a word only after `&` and before `const` or `mut`.

### Words from other languages

- `import`, `module` and `using` are ordinary names, except where an item starts.
- An item starts at its first token, after its doc comments and attributes. This holds for items in a file and in the body of a `mod`, `impl`, `trait` or `extern`.
- Where an item starts, each gets an error that names the Ofan word: `use`, `mod` or `alias`.
- `alias` applied to something that is not a type is an error that says `alias` renames types and `use ... as` renames imports.
- Using `self` where a type is expected (`-> self`) suggests `Self`. Using `Self` as a value suggests `self`.

```ofan
# compiles
fn main() {
    let module = 3;
    let type = 4;
}
```

```ofan
# error: `import` where an item starts
#   help: use `use`
import math;
```

```ofan
# error: `alias` renames types; `use ... as` renames imports
alias f = math::sqrt;
```

```ofan
# error: `self` where a type is expected
#   help: write `Self`
fn make() -> self { }
```

---

## 1.6 Symbols and operators

This chapter lists the tokens only; their meaning is in the later parts named on each line.

### Delimiters and punctuation

```text
(  )  [  ]  {  }
,  ;  :  ::  .  ->  =>  ?  @  $  #  `
```

- `::` is the namespace path operator. See Part 4.
- `::<` starts explicit generic arguments in an expression: `parse::<i64>(s)`. See Part 4.
- `.` accesses fields and calls methods. See Part 5.
- `->` and `=>` appear in function signatures and match arms. See Part 5.
- `?` is the postfix error-propagation operator. See Part 5.
- `@` starts an attribute. There is no space between `@` and the name, inside the name, or between the name and `(`. See Part 2.
- `$` is reserved for the holes of generator templates.
- A backtick delimits a raw string (see 1.8).
- `#` starts a comment (see 1.2).

### Operators

```text
Arithmetic       +  -  *  /  %
Wrapping         +%  -%  *%     (-% is also unary)
Saturating       +|  -|  *|     (-| is also unary)
Bitwise          &  |  ^  ~  <<  >>
Logical          !  &&  ||
Comparison       ==  !=  <  <=  >  >=
Range            ..  ..=
Assignment       =  +=  -=  *=  /=  %=  &=  |=  ^=  <<=  >>=
                 +%=  -%=  *%=  +|=  -|=  *|=
```

- A suffixed operator such as `+%` is one token. No space may stand inside it.
- `&&` is one token. In prefix position, in an expression or a type, the parser reads it as two borrows.
- There are no `&&=` or `||=` operators.
- Precedence and associativity are in Part 5.
- The meanings of `*`, `&`, `|`, `_`, `<>`, `[ ]`, `%` and `as` depend on position.

### Splitting `>`

Inside the `<...>` of type or generic arguments, a token that starts with `>` (`>>`, `>=`, `>>=`) is split. Its first `>` closes the innermost open list, and the rest is read again.

```ofan
# compiles
fn main() {
    let v: Vec<Vec<u8>>= Vec::new();
}
```

A `::` where a single `:` belongs gets a targeted error.

```ofan
# error: found `::` where `:` was expected
fn main() {
    let x:: i32 = 1;
}
```

---

## 1.7 Numeric literals

A numeric literal is a decimal, hexadecimal or binary integer, or a decimal float.

### Integer literals

- A decimal integer is a run of decimal digits.
- `0x` followed by hexadecimal digits (`0`-`9`, `a`-`f`, `A`-`F`) is a hexadecimal integer.
- `0b` followed by `0` and `1` digits is a binary integer.
- Prefixes are lower case only. `0X` is an error that shows `0x`.
- There is no octal form in v1. `0o17` is an error that suggests `0x` or decimal.
- In every number literal, `_` may stand only between two digits. `1_000` and `0xFF_FF` are valid. `0x_FF`, `1__0` and `1_` are errors.
- A literal is never signed. A `-` before it is the prefix operator.
- A literal that does not fit its type is a compile error. A `-` whose operand is the literal itself, with or without spaces, takes part in that check.
- Hexadecimal and binary literals have no signed reinterpretation. `0xFFFF_FFFF` does not fit `i32`.
- An integer literal takes the type its use requires. With no constraint it is `i32`.
- A pattern admits `-` before an integer literal.
- A literal has no type suffix. `5u8` and `2.0f32` do not exist. The type comes from the annotation or from the use.
- A number directly followed by a letter or `_` is an error. It says that Ofan has no literal suffixes and, if these are two tokens, to add a space.
- After a `.` that accesses a field, digits are an index, not a number: `t.0.1` is the second element of the first element.

### Float literals

- A float literal has digits on both sides of the point: `1.0`.
- It may end with an exponent: `e`, an optional `+` or `-`, and decimal digits. `_` may appear between digits (`6.674e-11`, `1.0e9`, `2.5e+3`).
- `E` is an error that suggests `e`.
- `1e9` is an error. It suggests `1.0e9` for a float and `1_000_000_000` for an integer.
- A hexadecimal literal has no exponent: `0x1e5` is the integer 485.
- With no constraint, a float literal is `f64`.
- A float literal is rounded to the nearest value of its type. A literal that rounds to infinity, or a literal that is not zero but rounds to zero, is a compile error that names the range of the type.

### A number followed by a dot

- After an integer literal, `.` followed by a digit continues a float.
- `..` after an integer literal starts a range.
- `.` followed by a letter or `_` is a field or a method call: `1.max(2)`.
- `1.` alone is an error that suggests `1.0`.

```ebnf
integer   = decimal | "0x" , hexdigit , { [ "_" ] , hexdigit }
                    | "0b" , bindigit , { [ "_" ] , bindigit } ;
decimal   = digit , { [ "_" ] , digit } ;
float     = decimal , "." , decimal , [ exponent ] ;
exponent  = "e" , [ "+" | "-" ] , decimal ;
```

```ofan
# compiles
fn main() {
    let a = 1_000;
    let b = 0xFF_FF;
    let c = 0b1010;
    let d = 6.674e-11;
    let e = 1.max(2);
    let r = 0..10;
    let t = ((1, 2), 3);
    let f = t.0.1;   # two field accesses, not the number 0.1
    let x: i8 = - 128;   # the `-` takes part in the fit check
}
```

```ofan
# error: `5u8` is a number directly followed by `u`; Ofan has no literal suffixes
#   help: write `let a: u8 = 5;`
fn main() {
    let a = 5u8;
}
```

```ofan
# error: `0X` is not a valid prefix
#   help: use `0x`
fn main() {
    let a = 0XFF;
}
```

```ofan
# error: octal literals do not exist
#   help: use `0x` or decimal
fn main() {
    let a = 0o17;
}
```

```ofan
# error: `_` may stand only between two digits
fn main() {
    let a = 0x_FF;
}
```

```ofan
# error: `1.` is not a float literal
#   help: `1.0`
fn main() {
    let a = 1.;
}
```

```ofan
# error: `1e9` is neither a float nor an integer literal
#   help: `1.0e9` for a float, or `1_000_000_000` for an integer
fn main() {
    let a = 1e9;
}
```

```ofan
# error: `128` does not fit `i8`
fn main() {
    let a: i8 = -(128);
}
```

```ofan
# error: `0xFFFF_FFFF` does not fit `i32`
fn main() {
    let a: i32 = 0xFFFF_FFFF;
}
```

Integer and float types are described in Part 4.

---

## 1.8 Character and string literals

A string literal is text in double quotes, a raw string is text in backticks, and `f"..."` is a format literal.

### Escapes

The escapes of string, char and format literals are:

| Escape | Meaning |
| --- | --- |
| `\n` | line feed |
| `\r` | carriage return |
| `\t` | tab |
| `\\` | backslash |
| `\"` | double quote |
| `\'` | single quote |
| `\0` | the NUL character |
| `\u{H}` | the character with that code |

- `\u{H}` takes one to six hexadecimal digits.
- A value that is not a Unicode scalar value is an error that says the valid range.
- Any other `\` sequence is an error that lists the valid escapes.

### String literals

- A string literal has type `&static str`.
- A string literal ends on the line where it starts. A line break inside one is an error that suggests `\n` or a raw string.
- It contains no holes: `"{x}"` is the text `{x}`.
- The compiler warns when a plain literal contains a `{...}` whose content is a hole expression whose first name is in scope.

### Raw strings

- A raw string is written between backticks. Its text is read exactly as written.
- It has no escapes.
- It may span lines and contain double quotes. It keeps its indentation exactly as written.
- It cannot contain a backtick.
- There is no `r"..."` form. A name `r` directly followed by `"` is an error that says raw strings are written between backticks.

### Characters

- A `char` literal is exactly one character in single quotes: `'a'`.
- A `char` is a Unicode scalar value. A `char` literal is not a one-character string; it has its own type.
- The escapes in the table are valid in `char` literals. `\'` is how a `char` holds a single quote.
- A line break inside a `char` literal is an error. A tab is allowed.
- An empty `''` or a literal with more than one character is an error.
- A single quote followed by a name and no closing quote is an error. Regions are named without a quote.

### Format literals

- `f` directly followed by `"` starts a format literal. `f "x"` is a name followed by a string.
- A format literal ends on the line where it starts, as a plain string does. Use `\n` for a line break.
- Escapes are read first. `\u{7B}` is text, never a brace.
- A brace outside an escape starts or ends a hole. `{{` and `}}` write braces.
- The first `"` that is not part of an escape ends the literal, inside a hole or not.
- A hole starts at a `{` that is not part of `{{`, and ends at the first `}` after it.
- The expression part of a hole ends at the first `:` that is not inside its own `( )` or `[ ]`.
- Everything between that `:` and the `}` is the options.
- Whitespace may stand between tokens of the expression part.
- Whitespace before the first or after the last token of the expression part is an error that shows the hole without it.
- In the expression part, `{`, `'`, an escape and a `:` inside `( )` or `[ ]` are errors. For `a[b:c]` the help gives `a[b..c]`.
- A `"` in the expression part ends the literal, so the hole is unclosed. The error says: a hole holds no string; put it in a `let` before the literal.
- In the options, the fill is any one character other than a brace: `{x:*>6}`.
- A space is a valid fill: `{x: >5}`.
- An escape in the options is valid only as the fill and gives that character, so a `"` fill is written `{x:\"^9}`. An escape that gives a brace, and any other escape in the options, is an error.
- Width and precision are literal digits.
- A raw format literal is not available.

```ebnf
hole      = "{" , hole-expr , [ ":" , options ] , "}" ;
options   = [ [ fill ] , align ] , [ "+" ] , [ "0" ] , [ width ] , [ "." , precision ] , [ type ] ;
align     = "<" | ">" | "^" ;
type      = "?" | "x" | "X" | "b" | "o" | "e" ;
```

The hole expressions and their meaning are in Part 8.

```ofan
# compiles
fn main() {
    let smile = "\u{1F600}";
    let nul = "end\0";
    let c = 'a';
    let q = '\'';
    let json = `{"name": "ana", "age": 30}`;
    let path = `C:\tools\ofan`;
}
```

```ofan
# compiles
fn main() {
    let name = "Ana";
    let score = 9.41;
    let n = 42;
    print(f"{name} scored {score:.1}");   # Ana scored 9.4
    print(f"{n::>5}");                     # fill `:`, align `>`, width 5
    print(f"{{braces}}");                  # writes {braces}
    print("{x}");                         # plain string: the text {x}
}
```

```ofan
# error: a `char` literal holds exactly one character
fn main() {
    let c = 'ab';
}
```

```ofan
# error: a string literal ends on the line where it starts
#   help: write `\n` for a line break, or use a raw string between backticks
fn main() {
    let s = "first
    second";
}
```

```ofan
# error: a format literal ends on the line where it starts
#   help: write `\n` for a line break
fn main() {
    print(f"x = {x}
    ");
}
```

```ofan
# error: a line break inside a `char` literal
#   help: write `'\n'`
fn main() {
    let c = '
    ';
}
```

```ofan
# error: raw strings are written between backticks
#   help: write `` `C:\tools` ``
fn main() {
    let p = r"C:\tools";
}
```

```ofan
# error: invalid escape `\q`
#   help: the escapes are \n \r \t \\ \" \' \0 and \u{H}
fn main() {
    let s = "a\qb";
}
```

```ofan
# error: `\u{D800}` is not a Unicode scalar value
#   help: valid values are 0 to 10FFFF, excluding D800 to DFFF
fn main() {
    let s = "\u{D800}";
}
```

```ofan
# error: a backtick cannot appear inside a raw string
fn main() {
    let s = `a`b`;
}
```

```ofan
# error: whitespace before the expression of a hole
#   help: write `{x}`
fn main() {
    print(f"{ x}");
}
```

```ofan
# error: a hole holds no string
#   help: put it in a `let` before the literal
fn main() {
    print(f"{f("a")}");
}
```

```ofan
# error: a lifetime `'a` is not valid; regions are named without a quote
#   help: `<r1>` with `&r1 T`
fn f<'a>(x: &'a str) { }
```

---

## 1.9 Boolean and other literals

`true`, `false` and `void` are literals, and they are reserved words.

- `true` and `false` are the two `bool` values.
- `void` is a literal as well as a type. The type `void` has exactly one value, which is also written `void`. `Ok(void)` is a value.
- `bool` and `char` take part in no arithmetic.
- Struct, variant, array and tuple literals are built from the tokens in 1.6. Their forms are in Part 5.
- Array literals are `[a, b, c]` and `[N of value]`.

```ofan
# compiles
fn main() {
    let ok = true;
    let r: Checked<void, String> = Ok(void);
    let a = [1, 2, 3];
    let z = [16 of 0];
}
```
