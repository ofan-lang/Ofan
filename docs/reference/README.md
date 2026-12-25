# The Ofan Reference (draft)

The reference defines the language: every rule, with examples that compile and examples that fail with the error the compiler gives.

| Part | Topic |
| --- | --- |
| [1](part1_lexical.md) | Lexical structure |
| [2](part2_structure.md) | Program structure |
| [3](part3_declarations.md) | Declarations |
| [4](part4_types.md) | Types |
| [5](part5_expressions.md) | Expressions |
| [6](part6_ownership.md) | Ownership and regions |
| [7](part7_runtime.md) | Runtime semantics |
| 8 | Compile-time evaluation (to be written) |
| 9 | Concurrency and interop (to be written) |
| 10 | Standard library (to be written) |
| 11 | Tools and platforms (to be written) |

In the messages of the examples, a line number counts from the first code line below the marker comments (`# compiles`, `# error:`, `#   help:`).

Every `ofan` code block in Parts 1-7 is also a test in `tests/conformance/`. When the reference changes, regenerate the suite so the two stay in sync.
