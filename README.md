# Ofan

[![CI](https://github.com/ofan-lang/Ofan/actions/workflows/ci.yml/badge.svg)](https://github.com/ofan-lang/Ofan/actions/workflows/ci.yml)

Ofan is a memory-safe systems programming language that is easy to read, learn and review, with errors that teach.

The compiler infers the ownership of data, so code carries few annotations, and each construct has one defined form. A programmer starts without knowing about memory and learns each concept when the program needs it. When the compiler rejects a program, the error gives the rule and the fix.

No lifetime annotations: the compiler works out that `name` returns a borrow of the user.

```ofan
struct User { name: String }

impl User {
    fn name(self) -> &str { &self.name }       # the result borrows from `self`
}

fn app_name() -> &static str { "ofan" }

fn main() {
    let u = User { name = String::from("ana") };
    print(u.name());
    print(app_name());
}
```

## Status

Ofan is in design and early implementation. The language is specified in [*The Ofan Reference*](docs/reference/) (draft, Parts 1-7). The compiler front end is being built against it:

- [x] Conformance suite: every example of the reference, with its expected result, in `tests/conformance/`
- [x] Lexer and parser: every valid example parses, and every syntax error gives the error of the reference
- [ ] Names and types
- [ ] Region inference and borrow checking
- [ ] `ofan run`: an interpreter, for programs of one file
- [ ] Code generation

Nothing here is ready for real programs yet.

## Pillars

1. **Safe.** Outside `unsafe` there are no memory errors, and every failure at run time is explicit.
2. **Inferred.** The compiler infers copy, move, regions and receivers. You annotate only where inference cannot decide or where a public contract needs it.
3. **Progressive.** Three levels: values, stored borrows, full control. A level 1 program never needs a region annotation.
4. **Every valid form is defined.** The specification lists every valid form of every construct, and nothing else compiles.
5. **One binary.** One install, no other toolchain, C included.
6. **Errors that teach.** Each error gives the context, the rule and the fix.

See [docs/PHILOSOPHY.md](docs/PHILOSOPHY.md).

## Building

```sh
cargo build
cargo test
cargo run -- check path/to/file.ofan
cargo run -- run path/to/file.ofan
```

`ofan run` executes a program directly, without producing a binary. It covers part of the language: functions, structs, enums, `match`, traits, generics and printing. A program that needs something it does not support yet, such as closures or `dyn`, does not start, and the message names what is missing and where.

The library has what a first program needs: `String` and `&str`, `Vec`, `HashMap`, `Option`, `Checked`, `AnyError`, the iterators that take no closure, `std::io::read_line` and `std::io::read_all`. Most of it is written in Ofan, in `src/library.ofan` and `src/prelude.ofan`.

Requires a stable Rust toolchain.

## Editor support

[ofan-lang/VSCode](https://github.com/ofan-lang/VSCode) provides syntax highlighting for Visual Studio Code.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Security issues: [SECURITY.md](SECURITY.md).

## License

Apache License 2.0. See [LICENSE](LICENSE).
