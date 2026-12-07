# Contributing to Ofan

Thanks for your interest in Ofan. The project is small and early, so the process is light but strict about one thing: the reference is the source of truth.

## Before you start

- `feat:`, `fix:`, `refactor:` and `test:` changes start from an issue. Describe the change there and wait for the maintainer to confirm the scope.
- `docs:` and `chore:` changes can go straight to a pull request.
- Language changes (new syntax, new rules) are discussed in an issue first and need a change to *The Ofan Reference* before any code.

## Setup

```sh
cargo build
cargo test
```

A stable Rust toolchain is all you need.

## Making a change

1. Branch from `main`: `feat/short-name`, `fix/short-name`, `docs/short-name`.
2. Keep each pull request to one change.
3. Every rule you implement has a conformance case in `tests/conformance/`. If the reference has no example for it, add one to the reference first.
4. Run `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test`.
5. Open a pull request that links the issue with `Closes #N`.

The full rules for branches, commits, reviews, labels and releases are in [docs/GITHUB_POLICY.md](docs/GITHUB_POLICY.md).

## Commit messages

[Conventional Commits](https://www.conventionalcommits.org/): `feat:`, `fix:`, `docs:`, `chore:`, `refactor:`, `test:`, `ci:`.

## Review and merging

Anyone may review. The maintainer approves and merges every pull request, with a merge commit. Before merging, the base branch of the pull request is checked explicitly.

Every change that touches the compiler is reviewed against the six pillars in [docs/PHILOSOPHY.md](docs/PHILOSOPHY.md): does it keep programs safe, does it make the user write something inference could decide, does it push a level 1 program to level 2, does it add a form the reference does not define, does it add an install step, and does each new error say the rule and the fix?

## Code of conduct

See [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
