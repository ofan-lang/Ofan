# The idea of Ofan

Ofan is a memory-safe systems language that is easy to read, learn and review, with errors that teach. The compiler infers the ownership of data, so a programmer starts without knowing about memory and learns each concept when the program needs it.

Writing code is no longer the hard part of building software. Reading it, understanding it and checking that it is correct is. Ofan is designed for that: few annotations to read, one form for each construct, three levels to learn in order, and errors that explain the rule instead of only rejecting the program.

The design is general: no garbage collector, no required runtime, and layout under the programmer's control when it matters. The first release focuses on three areas: embedded systems, competitive programming and games.

## The six pillars

Every design decision is checked against these pillars.

### 1. Safe

Outside `unsafe` there are no memory errors. Every failure at run time is explicit: integer overflow, an index out of range or a failed unwrap stops the program with a message. Nothing is left to undefined behavior.

### 2. Inferred

The compiler infers whether a value is copied or moved, how long each borrow lives, and whether a method reads or changes its receiver. You write an annotation only where inference cannot decide, or where a public interface makes a promise to its users.

### 3. Progressive

There are three levels.

- **Level 1, values:** owned data, `&` and `&mut` parameters, methods that return borrows of their inputs. No region annotation ever appears.
- **Level 2, stored borrows:** references inside structs, results that may come from two inputs, callbacks that borrow. Here regions get names.
- **Level 3, full control:** `unsafe`, raw pointers and memory layout.

A level 1 program never requires a level 2 annotation. Each error that moves you up a level states the rule and the exact fix.

### 4. Every valid form is defined

The specification defines every valid form of every construct. The compiler accepts all of them and nothing else. There are no dialects and no user-defined syntax. The formatter changes spacing and line breaks only.

### 5. One binary

Ofan installs as one binary with no dependencies. It builds Ofan and C code, and cross-compiles, on a clean machine.

### 6. Errors that teach

Every error shows the context, the rule that applies and the fix. Code written in another language's style, such as Rust or C++ syntax, gets an error that shows the Ofan form.
