## Part 6. Ownership and regions

This part describes who owns a value, when a value is copied or moved, how references borrow it, and how the compiler checks that a borrow never outlives what it borrows. Sections 6.1 to 6.6 are Level 1: they need no annotation beyond `&`, `&mut`, `copy`, `move`, `mut self` and `move self`. Sections 6.7 and 6.8 are Level 2 and describe region tags. Section 6.9 describes what a package must state about the items it exports. Section 6.10 describes arenas and handles, the Level 1 way to write values that refer to each other.

In safe code, while a reference may still be used, the value it points to stays alive, in the same place and with the same type. Behind & nobody changes it, except inside a cell. Behind &mut it changes only through that reference. This is a summary: the rules of this part decide what is accepted.

In the messages shown here, a line number counts from the first code line below the marker comments of the example.

---

## 6.1 Ownership: Copy and Move

Every value has one owner. A use of a value either copies it, when its type is Copy, or moves it.

### Copy and Move types

- A type is Copy when all its parts are Copy and it has no `Drop` implementation.
- These are Copy: numbers, `bool`, `char`, `void`, `never`, shared references (`&T`), raw pointers, function pointers and function items.
- Tuples, arrays, structs, enums and closures made only of Copy parts are Copy.
- `&mut T` is not Copy, and neither are `String`, `Vec` and `Box`.
- `Marker<T>` and `Handle<T>` are Copy for every `T`, also when `T` is Move (see 6.8 and 6.10).
- There is no size limit on Copy. Size only gives a warning (see Large copies below).
- A struct or enum is Copy or Move by inference. The programmer writes nothing.
- A type that is not Copy is Move.
- A type with `Drop` is always Move. `copy` on such a type is an error. Full rules for `Drop` are in Part 7.
- Regions never decide whether a type is Copy.

```ofan
# compiles
struct Vec3 { x: f32, y: f32, z: f32 }

fn main() {
    let v = Vec3 { x = 1.0, y = 2.0, z = 3.0 };
    let a = v;                  # Vec3 is Copy: both stay usable
    let b = v;
    print(f"{v.x} {a.y} {b.z}");
}
```

### Moves

- A use by value of a Move place moves it.
- After a move the old place holds no value. Using it is an error until it is assigned again.
- A move copies the bytes of the value to the new place and runs no code. There are no move constructors.
- Every type can be moved while no borrow of it is live. A value that borrows from itself stays borrowed, so it cannot be moved while that borrow lives.
- In unsafe code, a raw pointer to a value does not follow it when it moves (see Part 9).
- A value moved on some paths of the program counts as moved afterwards.
- A value declared outside a loop and moved inside it, with no new assignment, is an error: it was moved in the previous iteration.
- A value that is moved on only some paths is still dropped on the others. The compiler tracks this.

```ofan
# compiles
fn consume(s: String) { print(s); }

fn main() {
    let a = String::from("ana");
    let b = a;                  # a moves into b
    consume(b);                 # b moves into consume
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
# error: `name` was moved in the previous iteration
#   help: `consume(name.clone())` to give each iteration its own copy
fn consume(s: String) { print(s); }

fn main() {
    let name = String::from("ana");
    for i in 0..3 {
        consume(name);
    }
}
```

```ofan
# error: `names` is moved while `first` still borrows it
#   help: use `first` before the move, or clone what you need
fn main() {
    let a = String::from("ana");
    let mut names = Vec::new();
    names.push(a);
    let first = &names[0];
    let other = names;
    let n = first.len();
}
```

A move does not need a mark: `let b = a;` moves when the type is Move. The mark for an explicit copy is `copy` (below). Moving part of a value is described in 6.5.

### Marking a type

A programmer may override the inference on a struct or enum declaration (see Part 3).

- `move struct` and `move enum` make the type never Copy.
- `copy struct` and `copy enum` say that the type is Copy exactly when all its type parameters are Copy.
- The compiler checks, in the package that declares a `copy` type, that every field is Copy whenever the parameters are. The error names the field that is not. A field of type `String` or `Vec<T>` is never Copy, so a `copy` type cannot have one.
- An exported struct or enum must carry `copy` or `move` (see 6.9).
- `copy` can narrow a type. With only a field of type `fn() -> T`, a type is Copy for every `T`; marked `copy`, it is Copy only when `T` is. That is not an error.

```ofan
# compiles
move struct Socket { fd: i32 }          # would be Copy by its fields; the author says it is not

fn main() {
    let s = Socket { fd = 3 };
    let t = s;                          # moves
    print(f"{t.fd}");
}
```

```ofan
# error: `Pair` is marked `copy`, but its field `name` is a `String`, which is never Copy
#   help: remove `copy`, or change the type of `name`
copy struct Pair<T> { value: T, name: String }
```

Two checks keep a stateful type from being copied by accident.

- An `impl Iterator` on a type of the package that is unmarked and would be Copy is an error that asks for `move struct` or `move enum`, because a copied iterator repeats its position.
- For a generic type, that check assumes that each type parameter is Copy. A type marked `copy struct` may be an iterator; its author chose it.
- An `impl Iterator` on a tuple, an array, a shared reference, a raw pointer or a function pointer is an error that suggests a struct.
- An unmarked struct or enum that would be Copy and has a raw pointer among its parts is an error that asks for `move` or `copy`, `move` first, because a raw pointer often owns what it points to.

```ofan
# error: `Countdown` would be Copy, and a copied iterator repeats its position
#   help: `move struct Countdown { n: u32 }`
struct Countdown { n: u32 }
impl Iterator on Countdown with Item = u32 { ... }
```

### Generic code

- Inside a generic item, a type parameter is Copy only under a bound that implies Copy.
- `T needs Copy` is a valid requirement. Only the compiler grants it.

```ofan
# compiles
fn twice<T needs Copy>(x: T) -> (T, T) { (x, x) }

fn main() {
    let (a, b) = twice(7);
    print(f"{a} {b}");
}
```

### Explicit copies

- `copy x` is a prefix operator. It copies a Copy value where the programmer wants the copy to be seen.
- It works on any place: a variable, a field, an index, an immutable static, or inside `unsafe` a `static mut`.
- With `x: &T`, `copy x` copies the reference. `copy *r` copies the `T`.
- `copy x` is never a deep copy. A deep copy is `clone` (see Part 10).
- A Copy type is Clone automatically, and its `clone` is the copy.
- A type that is not Copy may implement Clone with `derive Clone on T;`.

```ofan
# compiles
struct Name { text: String }
derive Clone on Name;

fn main() {
    let n = Name { text = String::from("ana") };
    let m = n.clone();                  # a deep copy: two independent Names
    let k = 5;
    let r = &k;
    let j = copy *r;                    # copies the i32
    print(f"{m.text} {n.text} {j}");
}
```

### Large copies

- A use by value of a place of more than 16 scalars, made without a mark, gets a warning when the place is used again afterwards.
- The warning names the size. Its help suggests `copy x` or `&x`, and `move struct` on the struct that holds it.
- A last use is a move and gives no warning. A use through a reference, an index or a static always counts as used again.
- `copy x` and the captures of `copy fn` are marks and give no warning.
- The bindings of a destructuring pattern (in `match`, `if let`, `while let`, and the parts of a tuple or struct pattern) give no warning. A `let` that binds a whole place does.
- A `const` of more than 16 scalars warns once, at its declaration, and suggests a `static` or a reference. Its uses do not warn.
- A reference, a pointer and a function pointer count as one scalar. An enum counts its largest variant.
- Generic code copies without a warning.
- The warning and its counting may change between compiler versions. They never change which programs compile.

```ofan
# compiles
# warning: this copies 1024 scalars without a mark
#   help: `copy grid` to keep the copy, `&grid` to borrow, or `move struct` on the type that holds it
fn main() {
    let grid: [1024 of u8] = [1024 of 0];
    let g2 = grid;
    print(f"{grid.len()} {g2.len()}");
}
```

```ofan
# compiles
fn main() {
    let grid: [1024 of u8] = [1024 of 0];
    let g3 = copy grid;                 # explicit: no warning
    print(f"{grid.len()} {g3.len()}");
}
```

### A changed copy

A binding made by copying a Copy value out of a mutable place (an index, a field path or a matched part) is a copy. If the binding is then changed, a warning names the source. `copy` at the source silences it.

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

---

## 6.2 Borrowing: `&` and `&mut`

A borrow gives temporary access to a value without taking it. `&x` reads, `&mut x` reads and writes.

### The two kinds

- `&x` is a shared borrow, of type `&T`. Many shared borrows of one place may exist together. `&T` is Copy.
- `&mut x` is a mutable borrow, of type `&mut T`. While it is live, nothing else may use the place.
- The binding of `x` must be `let mut` to write `&mut x`.
- A parameter that the function modifies is declared `&mut T`. The call site writes `&mut x`. A parameter is never inferred to be `&mut`.
- A borrow lasts until its last use, not until the end of the block.

```ofan
# compiles
fn add_one(n: &mut i32) { *n += 1; }
fn show(n: &i32) { print(f"{*n}"); }

fn main() {
    let mut count = 0;
    add_one(&mut count);
    show(&count);
}
```

### Dereference

- `*r` reads the value `r` refers to. `*r = value` writes through it.
- `*` is a prefix operator at the level of the other prefix operators (see Part 5).
- Assignment without `*` rebinds the reference variable. It never writes through it.
- `.` (fields and methods) and indexing go through references automatically, so `(*a).b` is never needed.
- Arithmetic and bitwise operators do not dereference. `n + 1` with `n: &i32` is a type error that suggests `*n`. Comparisons read through references.
- Taking a value that is not Copy out of a reference, such as `let s = *r;` with a `String`, is an error that suggests cloning.

```ofan
# compiles
struct Point { x: i32, y: i32 }

fn main() {
    let mut p = Point { x = 1, y = 2 };
    let r = &mut p;
    r.x = 10;                    # `.` goes through the reference
    (*r).y = 20;                 # allowed, never needed
    let q = &p;
    print(f"{q.x} {q.y}");
}
```

```ofan
# error: `n` is a `&i32`; `+` needs the value
#   help: `*n + 1`
fn bump(n: &i32) -> i32 {
    n + 1
}
```

```ofan
# error: cannot move a `String` out of `*r`
#   help: `r.clone()`
fn copy_text(r: &String) -> String {
    let s = *r;
    s
}
```

### Reborrowing

- A place of type `&mut T` used where a `&mut U` reference type is expected is reborrowed, not moved. The place is usable again after the last use of the result.
- This holds for the receiver of a method call and at every site where the expected type is known (see Part 4): a `let` with a type, an argument of a call, a field initializer, a returned value, the right side of `=` to a place of known type, and the others listed there.
- Anywhere else, such as a `let` without a type or an argument for a bare generic parameter `T`, the place is moved.

```ofan
# compiles
fn bump(c: &mut i32) { *c += 1; }

fn twice(c: &mut i32) {
    bump(c);                    # reborrowed: `c` is usable again
    bump(c);
}

fn fill(buf: &mut Vec<u8>) {
    let s: &mut [u8] = buf;     # reborrowed
    s[0] = 1;
    buf.push(2);                # `buf` is usable after the last use of `s`
}

fn main() {
    let mut n = 0;
    twice(&mut n);
    let mut v: Vec<u8> = Vec::new();
    v.push(0);
    fill(&mut v);
}
```

```ofan
# error: `buf` was moved on line 2
fn fill(buf: &mut Vec<u8>) {
    let t = buf;                # no expected type: moved
    buf.push(2);
}
```

### What conflicts

The compiler checks every borrow against every other use of the same place. These rules are all it needs.

- A borrow starts where `&` or `&mut` is evaluated. It lives until the last use of the reference, or of any value whose type holds it.
- A borrow is of a place: a variable, a path of fields such as `a.b.c`, or a dereference `*r`. The content of a `Box` is part of the path, like a field.
- Different field paths of one variable are disjoint. An index `a[i]` and a method call borrow the whole value.
- While a shared borrow of `p` is live, `p` can be read and borrowed again with `&`. It cannot be written, moved, borrowed with `&mut` or destroyed.
- While a `&mut` borrow of `p` is live, `p` cannot be used except through that borrow.
- Assigning to a variable of reference type does not conflict with the borrows made through its old value. Those borrowed what it pointed to, not the variable.
- The error names the borrow, the access that conflicts, and the later use that keeps the borrow alive.

```ofan
# compiles
fn main() {
    let mut v = Vec::new();
    v.push(1);
    let first = &v[0];
    print(f"{first}");          # last use of `first`
    v.push(2);                  # fine: the borrow is over
}
```

```ofan
# error: `v` is changed while `first` still borrows it
#   note: `first` is used again on line 6
fn main() {
    let mut v = Vec::new();
    v.push(1);
    let first = &v[0];
    v.push(2);
    print(f"{first}");
}
```

```ofan
# compiles
struct Body { pos: i32, vel: i32 }

fn main() {
    let mut b = Body { pos = 0, vel = 1 };
    let p = &mut b.pos;         # different field paths: disjoint
    let v = &mut b.vel;
    *p += *v;
}
```

```ofan
# error: `v` is borrowed with `&mut` twice, and `a` is used again on line 7
fn main() {
    let mut v = Vec::new();
    v.push(1);
    v.push(2);
    let a = &mut v[0];
    let b = &mut v[1];          # an index borrows the whole value
    *a += *b;
}
```

### Temporaries

- A temporary lives as long as the rules of Part 7 say. A borrow of it cannot be used after that.
- `let s = &String::from("ana");` is an error that suggests binding the value first.
- `&e` is a constant borrow that lives for the whole program when `e` is a constant expression, its type needs no drop, and it holds no interior cell. So `&5` and `let t: &[i32] = &[1, 2, 3];` are valid.
- `&None::<String>` and `&Mutex::new(0)` are not promoted, because their types run code when dropped or hold a cell.

```ofan
# compiles
fn main() {
    let t: &[i32] = &[1, 2, 3];
    let n = &5;
    print(f"{t.len()} {*n}");
}
```

```ofan
# error: the String is a temporary destroyed at the end of the statement, and `s` still borrows it
#   help: `let tmp = String::from("ana"); let s = &tmp;`
fn main() {
    let s = &String::from("ana");
    print(s);
}
```

### Order of evaluation and the receiver

- In a method call, the receiver place is evaluated first and reserved while the arguments run.
- The reserved place, and every place that overlaps it, may be read and borrowed with `&` during that time.
- Writing it, moving it, borrowing it with `&mut`, or assigning a reference variable on its path is an error.
- After the last argument the reservation becomes the borrow of the receiver. So `v.push(v.len())` is valid.
- The same holds for operators and compound assignments that call a trait method on a type that is not a primitive scalar. On a primitive scalar the operands are copies, so `x *= x` is valid.
- While the right side of an assignment or compound assignment runs, the place on the left reserves each value it indexes (the `v` of `v[i]`) and each `Box` it dereferences. These may be read and borrowed with `&`, but neither they nor any overlapping place may be written, moved or borrowed with `&mut`. No reference variable that the place dereferences may be assigned or moved.
- A field, or a dereference of `self` or of a `&mut` reference, reserves nothing. A compound assignment reads the old value of the place after the right side.
- So `self.state = self.next_state()` and `self.pos += self.skip_ws()` are valid, and `v[i] = { v.clear(); 1 }` is not.
- Explicit `&mut` arguments are borrowed from left to right.
- A method taken by `move self` moves its receiver when the receiver is evaluated.
- Each error names the place, says that it was evaluated before the argument or right side, and names the use that could move or free it. The help computes that part into a `let` before the line.

```ofan
# compiles
fn main() {
    let mut v = Vec::new();
    v.push(1);
    v.push(v.len());            # the argument only reads `v`
    let mut x = 3;
    x *= x;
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

```ofan
# error: `v[0]` is reserved while the right side runs, and `clear` borrows `v` with `&mut`
#   help: `let n = { v.clear(); 1 }; v[0] = n;`
fn main() {
    let mut v: Vec<i32> = Vec::new();
    v[0] = { v.clear(); 1 };
}
```

```ofan
# error: `v` is borrowed with `&mut` before `v.len()` is evaluated
#   help: `let n = v.len(); f(&mut v, n);`
fn f(v: &mut Vec<i32>, n: usize) { }

fn main() {
    let mut v: Vec<i32> = Vec::new();
    f(&mut v, v.len());
}
```

### Closures and what they capture

A closure is written `fn(params) body`. Its captures are inferred from its body, for each variable or path of a variable (see Part 5 for the syntax).

- A place that is only read is borrowed shared.
- A place that is assigned, passed as `&mut`, or used with a `mut self` method is borrowed mutably.
- A variable with a part that is not Copy, used by value (passed, returned, stored, or used with a `move self` method), is moved into the closure whole.
- A path such as `self.min_qty` or `p.pos.x` is captured on its own. Two disjoint paths are two captures.
- A capture stops at an index, at a method call, before a field of a packed struct, and before the dereference of a raw pointer. There the closure borrows the place before it.
- `move fn(...)` moves every captured variable. The original cannot be used afterwards, even when its type is Copy.
- `copy fn(...)` copies each path it uses. Each must be Copy. The originals stay usable. A path that is not Copy is an error that names it and suggests a local copy first (`let name = p.name.clone();`) or `move fn`.
- In a method whose receiver is `self` or `mut self`, a `move fn` that uses `self` is the error of 6.3. The help is a local copy before the closure (`let offset = self.offset;`) or `copy fn`.
- The kind of a closure follows its body: it moves a capture out, `FnOnce`; it mutates a capture, `FnMut`; otherwise `Fn`. They match the receivers `move self`, `mut self` and `self`.
- A closure is Copy when all its captures are, except that a closure that mutates a capture it holds by value is not Copy.
- A closure that borrows a variable and outlives it is an error that names the variable and suggests `move fn` or `copy fn`.

```ofan
# compiles
fn main() {
    let base = 10;
    let a = copy fn(x: i32) { x + base };    # `base` stays usable
    let b = copy fn(x: i32) { x * base };
    print(f"{a(1)} {b(2)} {base}");
}
```

```ofan
# error: the closure borrows `n`, and the box outlives `n`
#   help: `move fn` or `copy fn`
fn make_adder(n: i32) -> Box<dyn Fn<fn(i32) -> i32>> {
    Box::new(fn(x) { x + n })
}
```

```ofan
# error: `p` was moved into the closure, which moves `p.name` (a move takes the whole variable)
#   help: `let name = p.name;` before the closure, and `send(name)` inside
struct Person { name: String, age: u32 }
fn send(s: String) { print(s); }

fn main() {
    let p = Person { name = String::from("ana"), age = 30 };
    let send_name = fn() { send(p.name) };
    print(f"{p.age}");
}
```

`return` and `?` inside a closure leave the closure, not the function around it. The library functions that run a closure while a lock or a cell is held (`lock`, `read`, `write` and their `try_` forms, `access`, `without_interrupts`, and the two closures of `Condvar::wait_until`) add help to the two mistakes that this causes. The rules below apply to a closure written directly as an argument of one of these functions, and to a `return` or `?` directly in it, not inside a closure nested in it.

- A type error that involves such a `return` or `?` gets the note "`return` leaves the closure given to `write`, not `visit`", and the help "return a value from `write` and act on it after the call".
- A `return` with no value in such a closure whose result is `void` compiles, and gets a warning. `@allow` with the warning's code silences it where leaving the closure is meant.
- A `return` with a value that type-checks in both readings gets nothing.
- Cells have no guard object. `borrow()` and `borrow_mut()` on a `RefCell` are an error that shows `read(fn(v) ...)` and `write(fn(v) ...)`.

```ofan
# compiles
# warning: `return` leaves the closure given to `write`, not `mark`
#   help: to leave `mark`, return a `bool` from `write` and test it after the call
#   help: to leave only the closure, write `if !nd.visited { nd.visited = true; }`
use std::rc::Rc;
use std::cell::RefCell;

struct Node { visited: bool }
alias Link = Rc<RefCell<Node>>;

fn mark(n: &Link) {
    n.write(fn(nd) {
        if nd.visited { return; }
        nd.visited = true;
    });
    print("marked");
}
```

```ofan
# error: Ofan cells have no guard object; the cell is borrowed while the closure runs
#   help: `graph.write(fn(g) { ... })`
use std::rc::Rc;
use std::cell::RefCell;

struct Node { visited: bool }
alias Link = Rc<RefCell<Node>>;

fn touch(graph: &Link) {
    let mut g = graph.borrow_mut();
}
```

### A field that holds a reference

A `&` written in a struct or enum field without a region is an error. The help lists the fixes in this order.

```ofan
# error: a field that holds a reference must say how long the reference lives
#   help: `name: String` if `User` owns its text
#   help: `name: &static str` if every name is a literal
#   help: `struct User<r1> { name: &r1 str, age: u32 }` if `User` borrows text that lives elsewhere (Level 2, see 6.7)
struct User { name: &str, age: u32 }
```

When the type of the field contains a `&` to the struct being declared, as in `struct Unit { target: &Unit }`, the help also suggests `Handle<Unit>`, for elements that live in an `Arena` (see 6.10).

`static` is a region word: `&static T` is a reference that lives for the whole program, as a string literal does.

---

## 6.3 Receivers: `self`, `mut self`, `move self`

A method names its receiver `self`, `mut self` or `move self`. There is no `&self` and no `&mut self`.

### The three receivers

- `self` is the receiver place, of type `Self`. `self.f` is a field path, and `&self.f` borrows it.
- `self` reads the receiver. The caller keeps the value.
- `mut self` writes the receiver. The caller keeps the value, and needs mutable access to it.
- `move self` consumes the receiver. It is always written. It is the only receiver that takes the value.
- In a `move self` method, `self` is like a parameter passed by value and written without `mut`: it can be moved, not changed. To change it, bind it first: `let mut s = self;`. What sits behind a `&mut` that `self` holds can be changed.
- In a method that is not exported and not in a trait or trait impl, a written `self` lets the compiler choose between `self` and `mut self`. It is `mut self` when anything in the body, closures included, needs mutable access to `self` or a place based on it.
- That covers an assignment or compound assignment, a `&mut` of it, a call whose receiver needs mutable access (a `mut self` method, an in-place operator such as `+=`, or an index assignment), a mutable closure capture, and a `match &mut` over it.
- Otherwise the method reads.
- A written `mut self` or `move self` is checked as written.

```ofan
# compiles
struct Counter { n: i32 }

impl Counter {
    fn get(self) -> i32 { self.n }            # reads: `self`
    fn bump(self) { self.n += 1; }            # writes: inferred as `mut self`
    fn reset(mut self) { self.n = 0; }        # written `mut self`
    fn finish(move self) -> i32 { self.n }    # consumes the counter
}

fn main() {
    let mut c = Counter { n = 0 };
    c.bump();
    c.reset();
    let n = c.get();
    let m = c.finish();
    print(f"{n} {m}");
}
```

```ofan
# error: a receiver is written `self`, not `&self`
#   help: `self`
struct Counter { n: i32 }
impl Counter {
    fn get(&self) -> i32 { self.n }
}
```

A Rust-style `&mut self` gets the same error with the help `mut self`. A Rust method that takes `self` by value is written `move self`.

```ofan
# compiles
struct Request { url: String, retries: i32 }
impl Request {
    fn retry(move self) -> Request {
        let mut r = self;
        r.retries += 1;
        r
    }
    fn with_retries(move self, n: i32) -> Request { Request { retries = n, ..self } }
}
```

```ofan
# error: `self` is not `mut`, so `self.retries` cannot be changed
#   help: `let mut r = self;` first, and change `r`
struct Request { url: String, retries: i32 }
impl Request {
    fn retry(move self) -> Request { self.retries += 1; self }
}
```

### Inference over several methods

- Methods that call each other are inferred together. A method becomes `mut self` only when something in its body forces it.
- Inference runs after type checking. It never changes which method a call reaches.
- A method whose receiver is inferred is not a value. Naming it without a call is an error.
- A method whose receiver is fixed by a signature (a trait method, an exported method, or a written `mut self` or `move self`) is a value as usual. Its type takes `&Self` for `self`, `&mut Self` for `mut self`, and `Self` for `move self`, as the first parameter.

```ofan
# error: the receiver of `Item::label` is inferred, so it cannot be used as a value
#   help: pass the closure `fn(it) { it.label() }`
struct Item { name: String }
impl Item {
    fn label(self) -> String { self.name.clone() }
}

fn main() {
    let f = Item::label;
}
```

### Moving out of `self`

- In a method whose receiver is `self` or `mut self`, a body that uses `self`, or a path of it, by value when its type is not Copy is an error at that line.
- Inside such a method, `self` and every place based on it never provide ownership. A place of a Copy type is copied.
- The help depends on the use, and `move self` comes last.
- When the path is the result, the helps are a borrowed result (`-> &str` with `&self.name`, which comes from `self`), then `self.name.clone()`, then `move self`.
- When the path is replaced in place (`self.state = match self.state { ... }`), the help is `take` or `replace`.
- When the path is the argument of `print`, `print_inline` or `eprint`, the help is the one of 5.11, which does not suggest `.clone()`.
- Any other use gets `&self.items` to read it, then `.clone()`, then `move self`.

```ofan
# error: this moves `self.text`, but `into_text` only borrows `self`
#   help: `-> &str` with `&self.text`, or `self.text.clone()`, or `move self` if `into_text` consumes the note
struct Note { text: String }
impl Note {
    fn into_text(self) -> String { self.text }
}
```

### Receivers in traits and exported methods

- In a trait, and in an exported method, the written receiver is the contract: `self` reads and `mut self` writes. The body is checked against it.
- In a trait impl, each method writes exactly the receiver the trait declares. Any other receiver is an error that shows the trait's receiver.
- Exporting a method never changes what its body means. If the method would be `mut self` and is marked `pub`, that is an error that shows `mut self`. See 6.9.

```ofan
# compiles
trait Shape {
    fn area(self) -> f64;
    fn grow(mut self, by: f64);
}

struct Square { side: f64 }

impl Shape on Square {
    fn area(self) -> f64 { self.side * self.side }
    fn grow(mut self, by: f64) { self.side += by; }
}

fn main() {
    let mut s = Square { side = 2.0 };
    s.grow(1.0);
    print(f"{s.area()}");
}
```

### Method call resolution

`x.m(args)` finds `m` by these rules.

1. Every `&` and `&mut` is removed from the type of `x`. That gives `P`. The lookup list is `P`, then what `P` dereferences to: `Box<T>` to `T`, `Vec<T>` to `[T]`, `String` to `str`, `[N of T]` to `[T]`, and `Rc<T>` and `Arc<T>` to `T` with shared access only. Field access `x.f` uses the same list.
2. At each type of the list, the type's own methods come first, then the methods of the traits in scope (the prelude and the imported ones). The first type that has a candidate wins and hides later types. Two traits that give the same name at one type are an error.
3. Only functions with a receiver are candidates. An associated function such as `Parse::parse` or `Default::default` is reached only by its path.
4. The name chooses the method. Whether the place is `mut`, owned or borrowed never changes which method a call means. After the choice, the place must provide the receiver, written or inferred. `mut self` needs mutable access. `move self` needs ownership, so it does not work through a reference unless the type is Copy, in which case it copies. When the place cannot provide the receiver, the call is an error, with one exception: if the chosen method belongs to a trait, the same method of the same trait at a reference type of rule 5 is used when the place provides its receiver there.
   Inside a method whose receiver is `self` or `mut self`, `self` and every place based on it never provide ownership; a place of a Copy type provides `move self` by copying. They provide mutable access when the receiver is inferred or written `mut self`, and shared access when it is a contract `self`. Such a place is tried as `&P` first, then as `&mut P` when it has mutable access.
5. If no type of the list has a candidate, the reference types of the receiver are tried, from the innermost out: `Self` is `&P`, then `&&P`, and so on. This finds `Iterable on &C` and `Iterator on &mut I`. The automatic `clone` of a Copy type is never chosen with a reference as `Self`.
6. The requirements of a method take no part in the lookup. An unmet requirement is an error at the call.
7. At a `dyn T`, a method of `T` that cannot be called through `dyn` is not a candidate, but it still hides the methods of the same name at later types, except the same method of `T` through an impl on a later type. When the lookup ends in an error, it is listed with its reason.

- `x.f(args)` is always a method call. A callable field is called as `(x.f)(args)`.
- An error lists the candidates and the rule applied. When the method exists only in a trait that is not in scope, it suggests the `use`.
- When the place cannot provide the receiver, the error names the method and what is missing. The help gives the fix and, when a trait in scope has a method of the same name for the type, the full form `Trait::m(x)`.
- When a call reaches a method whose inferred receiver the place cannot provide, the error names the line of the body that forces `mut self` and suggests `&mut` at the caller.
- `Trait::m(x)` and `Type::m(x)` do no lookup. `x` must be a place of the type that is `Self`. The compiler passes `&x`, `&mut x` or `x` as the receiver of `m` needs.
- Operators never use this lookup.
- A call `x.m(args)` that resolves to one method while a method `m` of an imported trait exists at the same type or a later one gets a warning that names both methods and shows the full form `Trait::m(x)`. Writing a full form silences it. Prelude traits do not count.

```ofan
# compiles
struct Point { x: i32, y: i32 }

fn main() {
    let p = Point { x = 1, y = 2 };
    let r: &Point = &p;
    let q = r.clone();          # the reference is removed: Point::clone, a copy of the Point
    print(f"{q.x} {q.y}");
}
```

```ofan
# error: `str` does not implement Clone
#   rule: the reference is removed, and `clone` is looked up on `str`
#   help: `copy s` copies the reference; `s.to_string()` makes a String
fn main() {
    let s: &str = "hi";
    let t = s.clone();
}
```

```ofan
# compiles
fn total(v: &Vec<i32>) -> i32 {
    let mut sum = 0;
    for x in v.iterate() { sum += *x; }     # `Iterable` on `&Vec`: `v` is only borrowed
    sum
}
```

```ofan
# error: `tick` of `Clock` needs `mut self`, and `c` is not `mut`
#   help: `let mut c = Clock { n = 0 };`
#   help: `Loud::tick(c)` for the method of the trait `Loud`
trait Loud { fn tick(self) -> i32; }
struct Clock { n: i32 }
impl Clock { pub fn tick(mut self) -> i32 { self.n += 1; self.n } }
impl Loud on Clock { fn tick(self) -> i32 { 100 } }
fn main() {
    let c = Clock { n = 0 };
    print(c.tick());
}
```

```ofan
# error: `bump` is written with `self`, but `Bump` declares `mut self`
#   help: `fn bump(mut self) -> i32`
trait Bump { fn bump(mut self) -> i32; }
struct Clicks { n: i32 }
impl Bump on Clicks {
    fn bump(self) -> i32 { self.n += 1; self.n }
}
```

---

## 6.4 Returned borrows and the borrow of `self`

A function that returns a reference borrows from one of its inputs. Ofan decides which input from the signature alone.

### Which input the result borrows from

- A candidate source is the borrow of `self`, and each reference input: a `&` or `&mut` in the written types of the parameters.
- Exactly one candidate: the result borrows from it.
- In a method with the receiver `self` or `mut self`, a result reference without a tag borrows from `self`. The other inputs are never its source.
- A candidate is dropped by a closed table that reads only written types, never fields. An input `&A` or `&mut A` is dropped for a result `&B` or `&mut B` when `A` is a number type, `bool` or `char`, and `B` is not `A`. Nothing else is dropped.
- A result that is not a reference drops nothing.
- Two or more candidates left: an error that names the inputs, and notes the inputs the table rules out.
- No candidate left: an error that suggests an owned result or `&static`.
- The table is a rule about signatures, not a proof about bodies. The body is checked against the source the signature chose. A body that returns a borrow of something else is an error.
- A body is never read to decide the source, so editing a body never changes a signature.

```ofan
# compiles
struct User { name: String }

impl User {
    fn name(self) -> &str { &self.name }       # the result borrows from `self`
}

fn first_letter(s: &str) -> &str { &s[0..1] }  # one input: the result borrows from `s`

fn pick(v: &Vec<String>, i: &usize) -> &String { &v[*i] }   # `&usize` cannot give a `&String`: dropped

fn app_name() -> &static str { "ofan" }

fn main() {
    let u = User { name = String::from("ana") };
    print(u.name());
    print(first_letter("hello"));
    print(app_name());
}
```

```ofan
# error: `app_name` returns a borrow, but it has no input to borrow from
#   help: return an owned `String`
#   help: or `&static str` if it is always a literal
fn app_name() -> &str { "ofan" }
```

### Two sources

When two inputs could be the source, the error says so in terms of the code and offers fixes in a fixed order, each only when it applies.

- The message names the inputs that the result may borrow from.
- A `why:` line says that Ofan decides from the signature alone, and names the type that keeps an input in.
- A `note:` line names each input that the table rules out.
- The first help returns a position instead, when an input is `&[T]`, `&mut [T]`, `&Vec<T>` or `&[N of T]` and the result is `&T`, `&mut T` or an `Option` of one with the same `T`.
- The second help makes the function a method. A method's result borrows from `self`. When an input is a struct or enum of the package, it writes the method on that type.
- The third help returns a copy. When the referent is not Copy, it names the cost and the need for `Clone`.
- The last help says which input the result borrows from, with the signature written with region tags. That form is Level 2 (see 6.7).

```ofan
# error: `find` returns a borrow, and it may come from `users` or from `name`
#   why: Ofan decides from the signature alone, and a `&str` input could be the source of a `&User`
#   help: return the position instead: `-> Option<usize>`
#   help: or make `find` a method of a struct that holds the users: a method's result borrows from `self`
#   help: or return a copy: `-> Option<User>` with `.map(fn(u) u.clone())` (copies the user; `User` needs `Clone`)
#   help: or say which input it borrows from (Level 2, see 6.7)
struct User { name: String, age: u32 }

fn find(users: &[User], name: &str) -> Option<&User> {
    for u in users {
        if u.name.as_str() == name { return Some(u); }
    }
    None
}
```

These three forms stay at Level 1.

```ofan
# compiles
struct User { name: String, age: u32 }
derive Clone on User;

fn find_position(users: &[User], name: &str) -> Option<usize> {      # a position
    let mut i = 0;
    while i < users.len() {
        if users[i].name.as_str() == name { return Some(i); }
        i += 1;
    }
    None
}

struct Directory { users: Vec<User> }

impl Directory {
    fn find(self, name: &str) -> Option<&User> {                      # a method: borrows from `self`
        for u in &self.users {
            if u.name.as_str() == name { return Some(u); }
        }
        None
    }
}

fn find_copy(users: &[User], name: &str) -> Option<User> {            # a copy
    for u in users {
        if u.name.as_str() == name { return Some(u.clone()); }
    }
    None
}

fn main() {
    let d = Directory { users = Vec::new() };
    let a = d.find("ana");
    let all: Vec<User> = Vec::new();
    let b = find_position(&all, "ana");
    let c = find_copy(&all, "ana");
}
```

Another example of two sources, with a table that rules out nothing.

```ofan
# error: `longest` returns a borrow, and it may come from `a` or from `b`
#   why: Ofan decides from the signature alone, and either `&str` could be the source
#   help: return a copy: `-> String`
#   help: or say which input it borrows from (Level 2, see 6.7)
fn longest(a: &str, b: &str) -> &str {
    if a.len() > b.len() { a } else { b }
}
```

A method that must return one of its other inputs, a result that borrows from a function type, and the other rules that name sources are in 6.7.

---

## 6.5 Partial moves

A field of a value can be moved out. The rest of the value stays usable, field by field.

- A path of a type that is not Copy, used by value, is moved.
- A path starts at a local variable or a by-value parameter (the `self` of a `move self` method included). It continues through fields, tuple elements and the dereference of a `Box`.
- Only owned paths move. A path that goes through `&`, `&mut`, a raw pointer, an index or a `static` cannot be moved. The error names that step and suggests cloning, borrowing, or the library functions `replace` and `take`.
- A field cannot be moved out of a type with `Drop`. A Copy field can be read.
- After a move, using the path, a path that contains it (`p` as a whole), or a path inside it is an error until it is assigned again. The other paths stay usable.
- Assigning to the moved path, or to a prefix of it, initializes it again. Assigning to a part of a moved path is an error.
- A path moved on some control-flow paths counts as moved.
- A move conflicts with live borrows of overlapping paths.
- A closure that moves a part captures the whole variable (see 6.2).
- A pattern that binds a part by value, when the part is not Copy, moves that part (see Part 5).
- At the end of the scope the parts that were not moved are dropped in declaration order. The moved content of a `Box` is not dropped and its memory is freed.
- There is no mark for a move. Errors name the line and the path.
- In a method whose receiver is `self` or `mut self`, a move out of `self` is the error of 6.3.

```ofan
# compiles
struct Person { name: String, tags: Vec<String>, age: i32 }

fn main() {
    let p = Person { name = String::from("ana"), tags = Vec::new(), age = 30 };
    let n = p.name;              # moves the path p.name
    print(f"{p.age}");           # another path: fine
    print(n);
}
```

```ofan
# error: `p.name` was moved on line 5
#   help: `p.name.clone()` for two values; `p.name = String::new();` to initialize it again
struct Person { name: String, age: i32 }

fn main() {
    let p = Person { name = String::from("ana"), age = 30 };
    let n = p.name;
    print(p.name);
}
```

```ofan
# error: `p` is partially moved (`p.name`); it cannot be borrowed as a whole
struct Person { name: String, age: i32 }
fn describe(p: &Person) { print(f"{p.age}"); }

fn main() {
    let p = Person { name = String::from("ana"), age = 30 };
    let n = p.name;
    describe(&p);
}
```

```ofan
# error: cannot move `r.name` out from behind `&mut`
#   help: `r.name.clone()`, or `replace(&mut r.name, new_value)`
struct Person { name: String, age: i32 }

fn into_name(r: &mut Person) -> String { r.name }
```

```ofan
# error: cannot move `names[0]` out of an index
#   help: `names[0].clone()`, `&names[0]`, or `take` or `replace`
fn main() {
    let mut names: Vec<String> = Vec::new();
    names.push(String::from("ana"));
    let n = names[0];
}
```

Moving the fields of `self` out of a consuming method, and moving along a `Box`, are partial moves too.

```ofan
# compiles
struct Builder { a: String, b: String }
struct Config { a: String, b: String }

impl Builder {
    fn build(move self) -> Config { Config { a = self.a, b = self.b } }
}

struct Node { value: i32, next: Option<Box<Node>> }

fn tail(node: Box<Node>) -> Option<Box<Node>> { node.next }     # through the Box, like a field

fn main() {
    let b = Builder { a = String::from("x"), b = String::from("y") };
    let c = b.build();
    let n = Box::new(Node { value = 1, next = None });
    let t = tail(n);
}
```

---

## 6.6 The inference policy: what Ofan infers and when it asks

Ofan infers what is common and can be decided from what is written in the code. Where it cannot decide, the compiler stops and asks the programmer to write it. It never guesses from a heuristic or from the spelling of a name.

### What is inferred

| Property | Decided from |
| --- | --- |
| A type is Copy or Move (6.1) | The parts of the type, unless `copy` or `move` is written. |
| A use is a copy or a move (6.1) | The type of the place. |
| What a closure captures, and how (6.2) | The paths its body uses. |
| The kind of a closure: `Fn`, `FnMut`, `FnOnce` (6.2) | What its body does with its captures. |
| Whether a `self` method that is not exported reads or writes (6.3) | The body of the method, and the methods it calls. |
| Which method `x.m()` calls (6.3) | The type of `x` and the lookup rules. |
| What a result borrows from (6.4) | The written types of the signature. |
| How long each borrow lasts (6.2) | The last use of the reference. |
| Which parts of a value moved (6.5) | The paths the code uses by value. |
| The role of a compile-time parameter, a region or a type (6.7) | How it is used in the item. |
| The variance of a type, and the regions a drop uses (6.8) | The fields of the type. |

### What the programmer writes

| Written form | When |
| --- | --- |
| `&mut x` and a `&mut T` parameter | A parameter that the function modifies. |
| `mut self` | Optional on a method that is not exported (inferred). Required in a trait and on an exported method that writes. |
| `move self` | A method that consumes its receiver. Always written. |
| `copy x`, `copy fn` | A copy that the programmer wants to be seen. |
| `move fn` | Moves every capture of a closure. |
| `copy struct`, `move struct` | Overrides the inference. Required on an exported type. |
| A region tag | Level 2: when the result could come from two inputs, and in a field that borrows. See 6.7. |

### Rules of the policy

- A rule that Ofan infers fits in a short paragraph and does not depend on the spelling of an identifier.
- Every error from a failed or ambiguous inference states the rule that was applied and the annotation that fixes it.
- What a result borrows from is decided from the signature alone. No body is read for it, so editing a body never changes it.
- What is inferred in a package can be seen by other packages only where 6.9 says so.
- What a body may leave out of a type is in Part 5.

---

## 6.7 Level 2: region tags

Level 2: a region tag names how long a borrow lives, so that two borrows in a signature or a type can be tied together.

Most programs never write one. Three changes often keep code at Level 1: an owned type in a field, a position instead of a reference in a result, and a method instead of a free function (6.4).

### What a region is

- A region is the set of program points where a reference, or any value whose type mentions the region, may still be used.
- A region follows the control flow of the program. A borrow starts where its `&` or `&mut` is evaluated and lasts until its last use.
- A compiler accepts exactly the programs that are valid under the rules of this part, where each relation "`r1` outlives `r2`" that a program needs holds at every point of the program. Accepting more programs is a change of the language, made in a later version; it is never left to a compiler.
- Region `r2` outlives region `r1` when `r2` contains every point of `r1`.
- `static` is the region of the whole program. It outlives every region.
- `static` and `self` are region words. They are not declared names.

### Writing a tag

A region tag is an identifier written after `&`, and the tag stays attached to the `&`.

```ebnf
reference-type = "&" , [ region ] , [ "mut" ] , type ;
region         = identifier | "static" | "self" ;
dyn-type       = "dyn" , [ region ] , trait-type ;
```

A tag may be written in these places.

- After `&`: `&r1 T` and `&r1 mut T`.
- After `dyn`: `dyn r1 T`.
- After `needs` in an opaque result: `needs r1 T`.
- After `needs` on a type parameter, as the region requirement of a concurrency bound (see Part 9).
- As an argument of a type that declares it: `Parser<r1>`.

### Declaring a tag

- Every tag is declared in the `<...>` list of an item that encloses it: a function, method, `impl`, trait, `struct`, `enum`, alias or `derive`. A tag is declared like a type parameter.
- The tags of an `impl` or trait header are in scope in its methods.
- An undeclared tag is an error that shows the declaration to write.
- The role of each parameter, region or type, is inferred from its use. A parameter used nowhere is an error.
- A call never writes regions. They are inferred. `::<...>` lists only type and length parameters.

```ofan
# compiles
fn longest<r1>(a: &r1 str, b: &r1 str) -> &r1 str {
    if a.len() > b.len() { a } else { b }
}

fn head(s: &str) -> &str { &s[0..1] }       # no tags: inferred, no `<...>`

fn main() {
    let name = String::from("ana");
    print(longest("hola", name.as_str()));
    print(head("abc"));
}
```

```ofan
# error: `ri` is not declared
#   help: `fn bad<ri>(a: &ri str)`
fn bad(a: &ri str) { }
```

```ofan
# error: `::<...>` takes type parameters only; regions are always inferred
fn longest<r1>(a: &r1 str, b: &r1 str) -> &r1 str { a }

fn main() {
    let x = "a";
    longest::<r1>(x, x);
}
```

### The borrow of `self` as a tag

- The region of the borrow of `self` is written `self` in `&` position: `other: &self Entity`. It is parallel to `&static`.
- It is valid only in a method with the receiver `self` or `mut self`. It is an error in an associated function and in a `move self` method.
- In a method with a borrowed receiver, a result reference without a tag borrows from `self`. That covers `&`, `_`, `..` and the region of an opaque result.
- A result that carries a declared tag is tied to the inputs that carry the same tag. The other inputs are never the source of a result without a tag.
- A body that returns another input than the one the signature chose is an error that shows how to tag both.

```ofan
# compiles
struct Entity { id: u32 }

impl Entity {
    fn same_borrow(self, other: &self Entity) -> &self Entity { other }
}
```

```ofan
# error: the result of `get` comes from `self` by default; to return `key`, tag both: `fn get<r1>(self, key: &r1 str) -> &r1 str`
struct Table { name: String }

impl Table {
    fn get(self, key: &str) -> &str { key }
}
```

```ofan
# compiles
struct Table { name: String }

impl Table {
    fn get<r1>(self, key: &r1 str) -> &r1 str { key }
}
```

### Candidate sources in full

The sources named in 6.4 include every region position in the types of the inputs.

- A region position is a `&`, or a name, `_` or `..` as an argument of a type (see Regions of a type below).
- A region position inside a function type, or inside the `S` of `Fn<S>`, `FnMut<S>` and `FnOnce<S>`, is not a candidate. The default region of a `dyn` is not a candidate either.
- A result position with a declared tag is tied to the inputs with the same tag.
- Two tags on two inputs, one of them in the result, say which input the result borrows from.

```ofan
# compiles
fn pick_first<r1, r2>(a: &r1 str, b: &r2 str) -> &r1 str { a }
```

```ofan
# compiles
struct User { name: String, age: u32 }

fn find<r1>(users: &r1 [User], name: &str) -> Option<&r1 User> {
    for u in users {
        if u.name.as_str() == name { return Some(u); }
    }
    None
}
```

### Regions of a type

A type that declares regions carries them where it is written.

- Wherever a type that declares regions is written, each region argument is written, in the order of the declaration, mixed with the type arguments. It is a declared name, `_`, or all of them at once with `..`.
- Leaving them out is an error that suggests `<..>`, `<_>` or a name. The error reads "`Chars` reads a string it borrows; write `Chars<_>`".
- `_` is a new inferred region, like a `&` without a tag. It stands for a region only. In place of a type it is an error.
- `..` as the first argument stands for all the region arguments, each a new inferred region like `_`. The type arguments follow it (`Table<.., K, V>`). On a type that declares no region it is an error.
- `_` and `..` are valid in a signature and in a body. They are not valid in a field, an `alias`, a `trait` header, a `derive` or a bound. There the name is written.
- Inside a function type, `_` means every region, like an untagged `&`.
- In expressions (`Parser::new(src)`, literals, patterns) nothing is written. Regions are inferred.
- In the type of a `const` or a `static`, an untagged `&` or `dyn`, and `_`, mean `static`. A region argument may also be written `static` there.
- In a return type, each region a `_` or `..` stands for follows the rule of 6.4.
- Documentation, editor hints and errors show `Parser<_>` and name the region.

```ofan
# compiles
struct Parser<r1> { src: &r1 str, pos: usize }

impl<r1> Parser<r1> {
    fn new(src: &r1 str) -> Parser<r1> { Parser { src = src, pos = 0 } }
    fn rest(self) -> &r1 str { &self.src[self.pos..] }
}

fn feed(p: &mut Parser<_>, s: &str) { }                   # `_`: p holds a borrow
fn first<r1>(p: &Parser<r1>) -> &r1 str { p.src }         # relating a region to the result needs a name
fn count(p: &Parser<..>) -> usize { p.pos }               # all regions, still valid if Parser gains one

struct Doc<r1> { p: Parser<r1> }                          # in a field, a name

fn main() {
    let text = String::from("hello");
    let mut p: Parser<_> = Parser::new(text.as_str());
    feed(&mut p, "x");
    print(first(&p));
}
```

```ofan
# error: `Parser` declares a region; write it
#   help: `Parser<_>` if it relates to nothing else, or `Parser<r1>` with `<r1>` declared
struct Parser<r1> { src: &r1 str, pos: usize }

fn bad(p: &mut Parser) { }
```

```ofan
# error: a field names its regions
#   help: `p: Parser<r1>`
struct Parser<r1> { src: &r1 str, pos: usize }
struct Doc<r1> { p: Parser<..> }
```

```ofan
# error: `Token` declares no region; write `Token`
struct Token { kind: u8 }
fn count(t: Token<..>) { }
```

### Regions in fields

- A `&` without a tag in a field of a struct or enum, outside a function type, is an error. A region argument of a type in a field is written by name, never omitted or `_`.
- The help lists three fixes: an owned type (`String` for `&str`, `Vec<T>` for `&[T]`, `T` or `Box<T>` for `&T`); `&static str` if every value is a literal or a static; and the tag with its declaration.
- When the type of the field contains a `&` to the struct being declared, a fourth fix follows: `Handle<T>`, for elements that live in an `Arena` (see 6.10).
- The same order applies to a `&` inside a field type (`Vec<&str>`) and to an untagged `&` in an alias.
- A type has no hidden region parameter: the regions of a type are the ones it declares.

```ofan
# error: a field that holds a reference must say how long the reference lives
#   help: `name: String` if `User` owns its text
#   help: `name: &static str` if every name is a literal
#   help: `struct User<r1> { name: &r1 str, age: u32 }` if `User` borrows text that lives elsewhere (Level 2, see 6.7)
struct User { name: &str, age: u32 }
```

```ofan
# compiles
struct User<r1> { name: &r1 str, age: u32 }

fn main() {
    let text = String::from("ana");
    let u = User { name = text.as_str(), age = 30 };
    print(u.name);
}
```

### Function types in fields and aliases

- Inside a function type (`fn(A) -> R`, `extern "C" fn(A) -> R`, and the `S` of `Fn<S>`, `FnMut<S>`, `FnOnce<S>`), an untagged `&` and a `_` are quantified over all regions. This holds in fields and aliases too.
- A reference in the result follows 6.4 over the function type's own inputs.
- A function type whose result could come from two inputs is the error of 6.4. The help is a trait whose method has its own tag.
- A tag inside a function type names a region that an enclosing item declares, and the type then carries that region. A quantifier written inside the function type does not exist in v1.
- Outside a function type, an untagged `&` in a bound or a requirement entry of a `<...>` list is an error that asks for a tag.
- A value held in a field is called with parentheses: `(r.handler)(app, req)`. `r.handler(app, req)` is a method call. When the type has no such method but has a field with a function type, the error says "`handler` is a field of `Route`, not a method".

```ofan
# compiles
struct App { hits: u32 }
struct Request { path: String }
struct Response { code: u32 }

struct Route { path: &static str, handler: fn(&mut App, &Request) -> Response }   # no region on Route
alias ParseFn = fn(&str) -> Option<i64>;

fn home(app: &mut App, req: &Request) -> Response {
    app.hits += 1;
    Response { code = 200 }
}

fn serve(r: &Route, app: &mut App, req: &Request) -> Response {
    (r.handler)(app, req)                     # a call through a field
}

fn apply<r1>(f: fn(&r1 str) -> &r1 str, s: &r1 str) -> &r1 str { f(s) }   # r1 is fixed from outside
```

```ofan
# error: `handler` is a field of `Route`, not a method
#   help: `(r.handler)(app, req)`
struct App { hits: u32 }
struct Request { path: String }
struct Response { code: u32 }
struct Route { handler: fn(&mut App, &Request) -> Response }

fn serve(r: &Route, app: &mut App, req: &Request) -> Response {
    r.handler(app, req)
}
```

```ofan
# error: the result of this function type may come from either input, and a function type cannot declare a tag of its own
#   help: a trait with the method `fn pick<r1>(self, a: &r1 str, b: &r1 str) -> &r1 str`
struct Pick { choose: fn(&str, &str) -> &str }
```

```ofan
# error: the result of this function type may come from either input, and a function type cannot declare a tag of its own
#   help: define a trait whose method has its own tag: `fn join<r1>(self, a: &r1 str, b: &r1 str) -> &r1 str`
fn run<F needs Fn<fn(&str, &str) -> &str>>(f: F) { }
```

### Regions of `dyn`

- A `dyn` written without a region, in the signature of an item (a function, method, field, alias or `impl` header), takes a default.
- Directly behind `&` or `&mut`, it takes the region of that reference: `&r1 dyn T` is `&r1 dyn r1 T`.
- In every other position it is `static`: `Box<dyn T>`, a field, a returned value.
- In a body, the region of a `dyn` is inferred.
- `dyn r1 T` asks for a borrow. It is how a callback that borrows is stored or returned. `dyn static T` is allowed and means the default.
- A closure converted to a `dyn` of region `static` must not capture a borrow. The error names the variable and suggests `move fn`, `copy fn` or `dyn r1`.
- A callback that borrows and is stored in a field needs `dyn r1` and `<r1>` on the struct and on each struct that contains it.
- Generic code over a function type (`struct Button<F> { on_click: F }`) needs no `dyn` and no tag.

```ofan
# compiles
struct Button { on_click: Box<dyn Fn<fn()>>, label: String }      # static: no region parameters

fn make<r1>(label: &r1 str) -> Box<dyn r1 Fn<fn()>> { Box::new(copy fn() { print(label) }) }   # copies the `&r1 str`

struct Handler<r1> { on_key: Box<dyn r1 FnMut<fn(char)>> }        # stores a callback that borrows

struct Ui { buttons: Vec<Button> }

impl Ui {
    fn each_button(self, f: &mut dyn FnMut<fn(&Button)>) { }       # the dyn takes the region of the &mut
}
```

```ofan
# error: the closure borrows `name` and `on_click` is `static`
#   help: `move fn`, `copy fn`, or declare `Button<r1>` with `dyn r1 Fn<fn()>`
struct Button { on_click: Box<dyn Fn<fn()>>, label: String }

fn main() {
    let name = String::from("ana");
    let b = Button { on_click = Box::new(fn() { print(name.as_str()) }), label = String::new() };
}
```

### Regions in impl headers

- In an `impl` header, every `&` without a tag and every `_` written as a region argument stand for the same region: one anonymous region parameter of the impl.
- The positions are the type after `on` (or the type of an inherent impl), the trait arguments and the `with` bindings. So `impl Lookup on &Grid with Item = &Tile` is valid, and its two references share one region.
- A function type in the header keeps its own rule: an untagged `&` inside it is quantified, not the impl's region.
- The anonymous region is not in scope in the `<...>` bounds. An untagged `&` there is an error.
- A header with two or more untagged positions, one of them in an invariant position, is an error that shows the header with tags. An invariant position is one behind `&mut`, inside a type argument that its type is invariant in, or inside a raw pointer type.
- The type of a `with` binding and a trait argument, at their top level, are not invariant positions.
- The anonymous region cannot be named in the methods. A method that must name it uses `Self` or an associated type (`Self::Item`), or the header writes the tag.
- A header with tags and one without them that mean the same give the same impl, and two such impls overlap.
- A method whose result has no tag follows 6.4, not the impl's region.
- Trait headers and `derive` are unchanged: an untagged `&` or `_` there is an error that suggests a tag.

```ofan
# compiles
struct Tile { alive: bool }
struct Grid { tiles: Vec<Tile>, w: usize }
trait Lookup with Item { fn first(self) -> Option<Self::Item>; }

impl Lookup on &Grid with Item = &Tile {           # one region for both `&`
    fn first(self) -> Option<Self::Item> { self.tiles.get(0) }
}
```

```ofan
# error: the untagged `&` of this header are one region, and `&str` sits behind `&mut`, where regions must be equal
#   help: `impl<r1, r2> Size on &r1 mut Vec<&r2 str>`
trait Size { fn size(self) -> usize; }
impl Size on &mut Vec<&str> { fn size(self) -> usize { 0 } }
```

---

## 6.8 Level 2: which region may stand for another

Level 2: a longer region may stand for a shorter one where a reference is only read, and the compiler infers where that is allowed.

### Shortening

- A reference `&r2 T` may be used where `&r1 T` is expected when `r2` outlives `r1`. `static` outlives every region.
- The same holds for `&r2 mut T` and `&r1 mut T`, but in `&r mut T` the type `T` must be exactly the same.
- Shortening is not a conversion of a value. It generates no code.
- Every region and type parameter of a type is covariant (a longer region may stand for a shorter one) or invariant (the regions must be equal).
- For a `struct` and an `enum`, the variance of each parameter is inferred from the fields. A parameter is covariant when every use is covariant, and invariant when any use is.
- A use as an owned value, or behind `&r`, has the variance of the position inside. The region of `&r` or `&r mut` is covariant. `T` in `&mut T` is invariant. A parameter in a projection such as `I::Item` is invariant.
- The compiler knows as covariant: references, tuples, arrays, slices, `Box`, the owning block `Owned<T>` of the library, and the region of `dyn r T`.
- The trait arguments and `with` bindings of a `dyn` stay invariant. `&mut dyn r T` follows `&mut`.
- Invariant in v1: function pointer types, opaque types and raw pointers.
- A type that must be invariant in a parameter that its fields would leave covariant declares a field `Marker<fn(&r1 void) -> &r1 void>` for a region `r1`, or `Marker<fn(T) -> T>` for a type `T`.
- The error for a failed shortening names the region, the type and the field that forces invariance. It gives the fix: the same tag in both positions, or the value built with the region inferred.

```ofan
# compiles
fn longest<r1>(a: &r1 str, b: &r1 str) -> &r1 str { if a.len() > b.len() { a } else { b } }

struct Name<r1> { text: &r1 str }                   # covariant in r1: it is only read

fn older<r1>(a: Name<r1>, b: Name<r1>) -> Name<r1> { a }

struct Holder<r1, T> { slot: &r1 mut T }            # r1 covariant, T invariant: `T` is behind `&mut`

fn main() {
    let name = String::from("ana");
    print(longest("hola", name.as_str()));          # the &static str shortens to the region of `name`
    let o = older(Name { text = "root" }, Name { text = name.as_str() });
    print(o.text);
}
```

```ofan
# error: `table` promises `static` references, but `add` could store a reference to `name` in it
#   rule: behind `&mut` the type must be exactly the same
#   help: write `let mut table: Vec<&str> = ...` and the region is inferred
fn add<r1>(v: &mut Vec<&r1 str>, s: &r1 str) { v.push(s) }

fn main() {
    let name = String::from("ana");
    let mut table: Vec<&static str> = Vec::new();
    add(&mut table, name.as_str());
}
```

### Borrows through a path of references

A borrow taken through a path of references (`&**x`, `&self.src[..]`) is limited by the references it crosses. Walking from the innermost one outwards and stopping after the first shared reference, the result may last as long as the innermost shared reference crossed, and no longer than the shortest `&mut` crossed before it.

```ofan
# compiles
struct Lexer<r1> { src: &r1 str, pos: usize }

impl<r1> Lexer<r1> {
    fn rest(self) -> &r1 str { &self.src[self.pos..] }    # through `self.src` the result may last as long as r1
}
```

### Relations a type implies

- There are no outlives clauses in v1, except the region requirement on a type parameter (see Part 9).
- The relations a type implies are inferred. `&r1 &r2 T` implies that `r2` outlives `r1`. `&r1 T` implies that the regions in `T` outlive `r1`. A struct or enum implies the relations that its fields imply, with its arguments put in.
- Inside a function body, the relations implied by the types of the parameters and result are assumed. Inside a closure body, also those implied by the closure's parameter types.
- A relation implied by a type in a signature is not checked where the signature is written.
- Every call, and every conversion of a function item or closure to a function pointer or to an `Fn` bound, checks the relations implied by the instantiated signature with the regions chosen there.
- Every other type the checker gives to an expression, a binding, a field access or a pattern is checked the same way. The type of a field or variant payload in a declaration is not checked where it is written.
- A use that does not meet a relation is an error. When a function needs another relation, the error suggests giving both positions the same tag.
- A relation that mentions a region quantified inside a function type or an `Fn` bound is not checked where the type is written. Each call of such a value checks it with the region chosen at the call.

```ofan
# error: with r1 = static and r2 = r, `helper` needs `r` to outlive `static` (implied by its first parameter)
fn helper<r1, r2, T>(_: &r1 &r2 void, v: &r2 T) -> &r1 T { v }

fn extend<r, T>(v: &r T) -> &static T {
    let f: fn(&static &r void, &r T) -> &static T = helper;
    todo()
}
```

### Regions and impls

- Regions are ignored when an impl is selected and when two impls are checked for overlap. Two impls that differ only in regions overlap.
- An impl that names `static` applies as a requirement on the region, not as a way to choose.
- A `const` takes fresh regions at each use.

### Closures and calls

- A closure body is checked together with the body that contains it. The regions of the enclosing function are known inside it.
- When the function type that the closure must meet is quantified over a region (an untagged `&` or `_` in it), a requirement in the body on that region is met by a region of the enclosing scope that outlives it. The requirement is then checked on that region at the call. A requirement that no such region meets is an error at the line of the body that makes it.
- A region quantified in the closure's signature contains every point of the closure body.
- Each region argument of a call contains the whole call: every point from its start to its return, the points of a closure body that the call receives included.
- A closure type is invariant in every region and type of its signature and of its captures, except the regions its own signature quantifies.
- A function, a method or a closure meets a function pointer type or an `Fn` requirement only when its signature equals the one asked for, for some choice of its own regions. Where the type asked for quantifies a region, it must hold for every region.
- A call through a variable, a field or a parameter checks what a direct call checks.

```ofan
# error: `t` is destroyed when `main` returns, and the result still borrows it
#   help: return an owned value
fn keep(s: &static str) -> &static str { s }

fn main() {
    let f = keep;
    let t = String::from("temp");
    let k = f(t.as_str());
    print(k);
}
```

### Pinning variance

- `@variance(r1 = covariant, T = invariant)` on a struct or enum states the variance its author expects for some or all of its parameters.
- The compiler checks it against the inferred variance and never changes the variance because of it. A mismatch is an error that names the parameter and the field that forces the inferred variance.
- A parameter that is not listed is not checked. The pin is optional and valid only on struct and enum declarations.

```ofan
# compiles
@variance(r1 = covariant)
pub move struct Name<r1> { text: &r1 str }          # checked: `r1` is covariant
```

```ofan
# error: `r1` is invariant in `Slot`, not covariant: the field `cell` holds `&r1 mut Vec<&r1 str>`
#   help: remove the pin, or change the field
@variance(r1 = covariant)
pub move struct Slot<r1> { cell: &r1 mut Vec<&r1 str> }
```

### What a drop uses

- Dropping a reference, or a type for which dropping runs no code, uses nothing. A struct, enum, tuple, array or closure without a `Drop` impl uses what dropping its fields uses.
- `Box<T>` has no `Drop` impl. Dropping it uses what dropping `T` uses, and then frees the allocation.
- A type with a `Drop` impl uses every region in its type when it is dropped. For `dyn r T` it uses the region `r`.
- `unsafe @drops_only(P1, P2)` on a `Drop` impl limits this to what dropping the named type parameters uses. It is always written with `unsafe`. It names type parameters only, never a region. It promises that `drop` only destroys values of those parameters, and never reads, copies or calls anything on them.
- So a value that is dropped must not outlive what its `Drop` uses. The error names that point.
- Dropping a `Vec<&str>` uses nothing of the `&str`.

```ofan
# error: `uart` is destroyed before `g`, and the drop of `g` uses `port`
#   help: declare `uart` before `g`
struct Uart { id: u32 }
impl Uart { fn new() -> Uart { Uart { id = 0 } } }

struct Guard<r1> { port: &r1 mut Uart }
impl<r1> Drop on Guard<r1> {
    fn drop(mut self) { self.port.id = 0; }
}

fn main() {
    let g;
    let mut uart = Uart::new();
    g = Guard { port = &mut uart };
}
```

```ofan
# compiles
fn main() {
    let mut names = Vec::new();
    let a = String::from("ana");
    names.push(a.as_str());          # dropping a Vec<&str> uses nothing of the &str
}
```

---

## 6.9 What an exported item must state

An item marked `pub` is part of the contract with other packages. Inside a package everything stays inferred.

- What a body or a private field decides is not part of the contract unless it is written.
- The exceptions are inferred and documented as interface: variance and the regions a drop uses, and whether a type is Send and Share (see Part 9).
- The package tools report a change in them between versions (see Part 11).
- Level 1 programs export nothing and never meet these rules.

### Receivers

- An exported method writes its receiver. `self` reads and `mut self` writes. The body is checked against it.
- If an exported method's inferred receiver would be `mut self` and it writes `self`, marking it `pub` is an error that shows `mut self`.
- `move self` is always written.
- In a trait, the written receiver is the contract (see 6.3).

```ofan
# error: `bump` is exported and its body writes `self`
#   help: `pub fn bump(mut self)`
struct Counter { n: u32 }

impl Counter {
    pub fn bump(self) { self.n += 1; }
}
```

### Copy and Move

- An exported `struct` or `enum` writes `copy` or `move`. A missing marker is an error that says which one is inferred today.
- A `copy` type is Copy exactly when all its type parameters are. The error also says whether the type is Copy for some arguments, and suggests `copy` or `move`.
- Adding or removing `impl Drop` on an exported type is a breaking change. It needs no mark, since the impl is written and a type with `Drop` is always `move`.

```ofan
# compiles
pub copy struct Token { kind: u8, pos: u32 }

impl Token {
    pub fn text(self) -> String { String::new() }     # contract: reads only
    fn bump(self) { self.pos += 1; }                  # not exported: `mut self` is inferred
}
```

```ofan
# error: an exported type states whether it is copied
#   help: `pub copy struct Span` (inferred Copy today) or `pub move struct Span`
pub struct Span { a: u32, b: u32 }
```

### What the signature already states

These come from the signature and are unchanged by this section.

- The declared regions of an item and their number (6.7).
- Bounds and requirements, dispatchability through `dyn`, the sizedness of parameters and opaque results (see Part 4).
- Adding a region parameter to a public type breaks every use that writes the type. A use written `Parser<..>` survives an added region.
- The variance of a public type can be pinned with `@variance` (6.8), so that an edit to a field cannot change it unnoticed.

---

## 6.10 Arenas and handles: values that refer to each other

A graph, a tree whose nodes know their parent, and game units that target each other are values that refer to each other. An `Arena<T>` owns all of them, and a `Handle<T>` names one. This section is Level 1: it needs no region tag.

### The two types

- `Arena<T>` is a collection that owns its elements. `Handle<T>` is a small value that names one element. Both are in `std::collections`, and neither is in the prelude.
- `insert` returns the handle of the new element. Only an arena makes handles.
- `Handle<T>` is Copy for every `T`, also when `T` is Move. It holds no `T` and borrows nothing.
- A struct may hold a `Handle` of its own type with no `Box`.
- `Arena<T>` is Move. Destroying it destroys its elements, so elements that refer to each other in a cycle are freed with their arena.
- `Arena::new()` allocates nothing and is a constant expression. `insert` cannot run at compile time.
- For every `T`, `Handle<T>` is Send and Share, and it implements `Equal`, `Hash`, `Compare`, `Ord` and `Debug`. So a handle can be a key of a map or part of an entry in a priority queue. The order of handles is total and has no meaning.
- `Arena<T>` is Send and Share when `T` is. It implements `Default`, and `Debug` when `T` does. It does not implement `Equal`, `Hash` or `FromIterator`.
- Both are covariant in `T` (see 6.8).
- Arenas need `alloc`. On a target with no atomic addition of 32 bits, `insert` turns interrupts off for a moment. Where it cannot, it is a compile error that names the missing support.

| Method | Result |
| --- | --- |
| `new()`, `with_capacity(n)` | An empty arena. |
| `insert(v)` | `Handle<T>` |
| `get(h)`, `get_mut(h)` | `Option<&T>`, `Option<&mut T>` |
| `get_two_mut(a, b)` | `Option<(&mut T, &mut T)>`, in the order of the arguments. |
| `contains(h)` | `bool` |
| `remove(h)` | `Option<T>` |
| `g[h]` | The element, as a place. `g[h] = v` replaces it, and its handles stay valid. |
| `retain(f)` | Keeps the elements for which `f`, given a `&T`, returns `true`. |
| `handles()` | `Vec<Handle<T>>`, an owned list. |
| `iter()`, `iter_mut()` | Iterators of `(Handle<T>, &T)` and `(Handle<T>, &mut T)`. They have no `rev`. |
| `len()`, `is_empty()`, `clear()` | As in the other collections. |

```ofan
# compiles
use std::collections::(Arena, Handle);

struct Folder {
    name: String,
    size: i64,
    parent: Option<Handle<Folder>>,
    children: Vec<Handle<Folder>>,
}

fn total(t: &Arena<Folder>, h: Handle<Folder>) -> i64 {
    let mut sum = t[h].size;
    for c in &t[h].children { sum += total(t, *c); }
    sum
}

fn path(t: &Arena<Folder>, h: Handle<Folder>) -> String {
    match t[h].parent {
        Some(p) => f"{path(t, p)}/{t[h].name}".to_string(),
        None => t[h].name.clone(),
    }
}
```

### A handle that names nothing

- After `remove`, `retain` or `clear`, no handle names the removed element. An element inserted later never takes its handle.
- A handle names nothing in an arena that it does not come from, except in a clone of its arena (see below).
- With such a handle, `get`, `get_mut`, `get_two_mut` and `remove` give `None`, and `contains` gives `false`.
- `g[h]` is then a runtime failure (see Part 7). The message says whether the element was removed or the handle comes from another arena. In a clone, where the arena cannot always tell, it names both cases. It suggests `get`.
- `get_two_mut(a, b)` also gives `None` when both handles name the same element.
- An arena tells its handles from those of 2^32 other arenas of the program. After that many, an old handle may name an element of a newer arena. This is never a memory error.

```ofan
# compiles
use std::collections::(Arena, Handle);

struct Unit { hp: i32, dmg: i32, target: Option<Handle<Unit>> }

fn attack(units: &mut Arena<Unit>, h: Handle<Unit>) -> Option<void> {
    let u = units.get(h)?;
    let dmg = u.dmg;
    let t = u.target?;
    let enemy = units.get_mut(t)?;
    enemy.hp -= dmg;
    if enemy.hp <= 0 { units.remove(t); }
    Some(void)
}
```

```ofan
# panics
use std::collections::Arena;

fn main() {
    let mut names = Arena::new();
    let h = names.insert(String::from("ana"));
    names.remove(h);
    names.insert(String::from("eva"));
    print(&names[h]);           # the element of `h` was removed; `h` does not name "eva"
}
```

### Cloning an arena

- `Arena<T>` is `Clone` when `T` is.
- A handle made before the clone names the element in the original and its counterpart in the clone. So the handles stored inside the elements work in the clone.
- A handle made after the clone names an element only in the arena that made it, and in later clones of that arena.

```ofan
# compiles
use std::collections::(Arena, Handle);

struct Hero { hp: i32 }
derive Clone on Hero;

fn main() {
    let mut heroes = Arena::new();
    let ana = heroes.insert(Hero { hp = 10 });
    let save = heroes.clone();
    heroes[ana].hp = 0;
    heroes = save;
    print(heroes[ana].hp);      # 10
}
```

### Loops over an arena

- `for (h, x) in &g` gives each handle and a `&T`. `for (h, x) in &mut g` gives a `&mut T`, and `for (h, x) in g` consumes the arena.
- The order of a loop, of `handles()` and of destroying the elements is the order of insertion while nothing has been removed. After a removal it is unspecified, but the same operations give the same order on every run with the same version of the library.
- A loop over `&g` or `&mut g` borrows the whole arena, so its body cannot insert or remove. The help shows `for h in g.handles()`. That list may hold a handle whose element the loop has already removed, so its body asks with `get`.
- A loop over a collection inside an element also borrows the whole arena. When the collection holds Copy elements, such as handles, the help shows a loop over a copy of it, `for m in g[n].edges.clone()`. For an array, a slice, a `Vec` or a `Deque` it then shows a loop over positions, which copies nothing.

```ofan
# compiles
use std::collections::(Arena, Handle);

struct Node { visits: i32, edges: Vec<Handle<Node>> }

fn visit_copy(g: &mut Arena<Node>, n: Handle<Node>) {
    for m in g[n].edges.clone() { g[m].visits += 1; }
}

fn visit_positions(g: &mut Arena<Node>, n: Handle<Node>) {
    for i in 0..g[n].edges.len() {
        let m = g[n].edges[i];
        g[m].visits += 1;
    }
}
```

```ofan
# error: `g` is changed while the `for` on line 6 still borrows it
#   help: `for m in g[n].edges.clone()`
#   help: or `for i in 0..g[n].edges.len()` with `let m = g[n].edges[i];`, which copies nothing
use std::collections::(Arena, Handle);

struct Node { visits: i32, edges: Vec<Handle<Node>> }

fn visit(g: &mut Arena<Node>, n: Handle<Node>) {
    for m in &g[n].edges { g[*m].visits += 1; }
}
```

### Two elements at once

An index borrows the whole arena (see 6.2), so two elements cannot be borrowed with `&mut` through `g[a]` and `g[b]`. `get_two_mut` gives both.

```ofan
# compiles
use std::collections::(Arena, Handle);

struct Unit { hp: i32, dmg: i32 }

fn duel(units: &mut Arena<Unit>, x: Handle<Unit>, y: Handle<Unit>) {
    if let Some((a, b)) = units.get_two_mut(x, y) {
        b.hp -= a.dmg;
        a.hp -= b.dmg;
    }
}
```

```ofan
# error: `units` is borrowed with `&mut` twice, and `a` is used again on line 8
#   help: `units.get_two_mut(x, y)`
use std::collections::(Arena, Handle);

struct Unit { hp: i32, dmg: i32 }

fn duel(units: &mut Arena<Unit>, x: Handle<Unit>, y: Handle<Unit>) {
    let a = &mut units[x];
    let b = &mut units[y];
    b.hp -= a.dmg;
}
```

### When the help suggests an arena

An error where two places need to own one value, or where a `&mut` is needed while a `&` is live, suggests these fixes in this order.

1. `clone`, when an independent copy is enough.
2. Restructuring the code.
3. An index into a `Vec`, when nothing is removed from the list.
4. An `Arena`, when elements are removed or refer to each other.
5. `Rc` with `Cell` or `RefCell`, which is Level 2.
