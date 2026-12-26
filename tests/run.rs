//! Runs the valid examples of *The Ofan Reference*.
//!
//! An example that `ofan run` supports ends as its header says: `# compiles` ends without
//! a failure, and `# panics` ends with one. When comments after the code show the output,
//! the output is the same.

use std::fs;
use std::path::{Path, PathBuf};

use ofan::run::{Ended, run};

fn cases() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/conformance");
    let parts = fs::read_dir(&root).expect("the suite exists");
    let mut out: Vec<PathBuf> = parts
        .map(|p| p.unwrap().path())
        .filter(|p| p.is_dir())
        .flat_map(|p| fs::read_dir(p).unwrap().map(|f| f.unwrap().path()))
        .filter(|f| !f.to_string_lossy().contains("_fragment"))
        .collect();
    out.sort();
    out
}

/// The comments after the last line of code, which show what the program prints.
fn shown(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text
        .lines()
        .rev()
        .take_while(|l| l.starts_with("# "))
        // A note after the output is in parentheses.
        .map(|l| l[2..].split("  (").next().unwrap_or(l).trim_end())
        .collect();
    lines.reverse();
    lines
}

fn execute(source: &str) -> (Ended, String, String) {
    execute_with(source, "")
}

fn execute_with(source: &str, input: &str) -> (Ended, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let ended = run(source, &mut input.as_bytes(), &mut out, &mut err);
    let text = |v| String::from_utf8(v).expect("the output is text");
    (ended, text(out), text(err))
}

#[test]
fn the_examples_run() {
    let (mut passed, mut unsupported, mut compared) = (0, 0, 0);
    let mut wrong = Vec::new();
    for f in cases() {
        let text = fs::read_to_string(&f).unwrap();
        let fails = text.starts_with("# panics");
        if !(fails || text.starts_with("# compiles")) || !text.contains("fn main(") {
            continue;
        }
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let (ended, out, err) = execute(&text);
        match &ended {
            Ended::Unsupported(..) => {
                unsupported += 1;
                continue;
            }
            Ended::Failed(..) if fails => {}
            Ended::Exit(_) if !fails => {}
            _ => {
                wrong.push(format!("{name}: {ended:?}"));
                continue;
            }
        }
        passed += 1;
        let want = shown(&text);
        if !want.is_empty() {
            compared += 1;
            let found: Vec<&str> = out.lines().chain(err.lines()).collect();
            if found != want {
                wrong.push(format!("{name}: printed {found:#?}, not {want:#?}"));
            }
        }
    }
    println!("run: {passed} examples ran, {compared} compared, {unsupported} not supported yet");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The output of a program that ends well.
#[track_caller]
fn prints(source: &str, want: &str) {
    let (ended, out, err) = execute(source);
    assert_eq!((ended, err.as_str()), (Ended::Exit(0), ""), "{out}");
    assert_eq!(out.trim_end(), want.trim_end());
}

/// The message of the failure that ends the body of a `main`, and its line and column.
#[track_caller]
fn fails(body: &str, want: &str) {
    let source = format!("fn main() {{\n{body}\n}}");
    match execute(&source).0 {
        Ended::Failed(span, message) => {
            let (line, col) = ofan::diag::line_col(&source, span.lo);
            assert_eq!(format!("{message} at {line}:{col}"), want);
        }
        ended => panic!("{ended:?}"),
    }
}

#[test]
fn structs_enums_and_methods() {
    prints(
        r#"
enum Shape { Circle { r: f64 }, Square(f64), Empty }
derive Debug on Shape;

impl Shape {
    fn area(self) -> f64 {
        match self {
            Shape::Circle { r } => 3.0 * r * r,
            Shape::Square(s) if s > 100.0 => 0.0,
            Shape::Square(s) => s * s,
            Shape::Empty => 0.0,
        }
    }
}

struct Total { sum: f64, count: usize }

impl Total {
    fn add(mut self, s: &Shape) { self.sum += s.area(); self.count += 1; }
}

fn main() {
    let shapes = [Shape::Circle { r = 1.0 }, Shape::Square(2.5), Shape::Empty];
    let mut t = Total { sum = 0.0, count = 0 };
    for s in &shapes { t.add(s); }
    print(f"{t.count} shapes, {t.sum:.1}");
    print(f"{shapes:?}");
}
"#,
        "3 shapes, 9.2\n[Shape::Circle { r = 1.0 }, Shape::Square(2.5), Shape::Empty]",
    );
}

#[test]
fn generic_functions_and_traits() {
    prints(
        r#"
trait Named {
    fn name(self) -> String;
    fn greet(self) -> String { f"hello, {self.name()}".to_string() }
}
struct Dog {}
struct Person { name: String }
impl Named on Dog { fn name(self) -> String { "dog".to_string() } }
impl Named on Person {
    fn name(self) -> String { self.name.clone() }
    fn greet(self) -> String { f"dear {self.name}".to_string() }
}
fn show<T needs Named>(x: &T) { print(x.greet()); }
fn largest<T needs Compare + Copy>(v: &[T]) -> T {
    let mut best = v[0];
    for x in v { if x > best { best = *x; } }
    best
}
fn main() {
    show(&Dog {});
    show(&Person { name = String::from("Ana") });
    print(largest(&[3, 9, 2]));
    print(largest(&['a', 'z', 'c']));
}
"#,
        "hello, dog\ndear Ana\n9\nz",
    );
}

#[test]
fn a_value_is_dropped_once_on_every_way_out() {
    prints(
        r#"
struct Noisy { name: String }
impl Drop on Noisy { fn drop(mut self) { print(f"drop {self.name}"); } }
fn make(n: &str) -> Noisy { Noisy { name = String::from(n) } }
fn give(b: bool) -> Option<i32> { if b { Some(1) } else { None } }
fn early() -> Option<i32> {
    let a = make("a");
    let x = give(false)?;
    let b = make("b");
    Some(x)
}
fn two(a: Noisy, n: i32) {}
fn argument() -> Option<i32> { two(make("argument"), give(false)?); Some(1) }
struct Pair { first: Noisy, second: Noisy }
fn main() {
    let _ = early();
    let _ = argument();
    for i in 0..3 { let n = make("loop"); if i == 1 { break; } }
    let p = Pair { first = make("first"), second = make("second") };
    let moved = p.first;
    let mut v = Vec::new();
    v.push(make("v0"));
    v.push(make("v1"));
    v.push(make("v2"));
    let taken = v.remove(1);
    v.truncate(1);
    let o = Some(make("some"));
    if let Some(n) = o { print(n.name.len()); }
    print("end");
}
"#,
        "drop a\ndrop argument\ndrop loop\ndrop loop\ndrop v2\n4\nend\n\
         drop some\ndrop v1\ndrop v0\ndrop first\ndrop second",
    );
}

#[test]
fn the_options_of_a_hole() {
    prints(
        r#"
fn main() {
    let (n, x, s) = (42, 3.14159, "Ana");
    print(f"[{n:>5}] [{n:<5}] [{n:^5}] [{n:05}] [{n:+}] [{n:x}] [{n:b}]");
    print(f"[{x:.2}] [{x:8.1}] [{x:e}] [{s:>5}] [{s:*^7}] [{s:.2}] [{s:?}]");
    print(f"{1.0} {0.1 + 0.2} {1.0 / 0.0} {-7 / 2} {-7 % 2}");
    let small: i8 = -1;
    print(f"{small:x}");
}
"#,
        "[   42] [42   ] [ 42  ] [00042] [+42] [2a] [101010]\n\
         [3.14] [     3.1] [3.14159e0] [  Ana] [**Ana**] [An] [\"Ana\"]\n\
         1.0 0.30000000000000004 inf -3 -1\nff",
    );
}

#[test]
fn failures_say_what_and_where() {
    fails(
        "let v = [1, 2]; let mut i = 1; i += 1;\nv[i];",
        "index 2 is out of range: the length is 2 at 3:1",
    );
    fails(
        "let a: u8 = 200;\nlet b = a + a;",
        "`200 + 200` does not fit `u8` at 3:9",
    );
    fails(
        "let z = 0;\nlet b = 1 / z;",
        "`1 / 0`: the divisor is zero at 3:9",
    );
    // A failure in the library is reported where the program calls it.
    fails(
        "let n: Option<i32> = None;\nn.unwrap();",
        "`unwrap` on `None` at 3:1",
    );
    fails(
        "assert_eq(1 + 1, 3);",
        "assertion failed: left == right\nleft: 2\nright: 3 at 2:1",
    );
    fails("let mut n = 1;\npanic(f\"n is {n}\");", "n is 1 at 3:1");
}

#[test]
fn endless_recursion_is_a_failure() {
    let (ended, out, _) =
        execute("fn f(n: u64) -> u64 { f(n + 1) + 1 }\nfn main() { print(1); f(0); }");
    assert!(matches!(ended, Ended::Failed(_, m) if m == "stack overflow"));
    assert_eq!(out, "1\n");
}

#[test]
fn a_program_ends_with_its_code() {
    let main = |body: &str| {
        let source = format!("fn main() -> Checked<void, String> {{ {body} }}");
        let (ended, _, err) = execute(&source);
        (ended, err)
    };
    assert_eq!(main("Ok(void)"), (Ended::Exit(0), String::new()));
    let bad = main("Err(String::from(\"bad\"))");
    assert_eq!(bad, (Ended::Exit(1), "error: \"bad\"\n".to_string()));
    assert_eq!(main("std::process::exit(7)").0, Ended::Exit(7));
}

#[test]
fn a_requirement_result_type_is_known_at_the_call() {
    prints(
        r#"
fn apply<U, F needs FnOnce<fn(i32) -> U>>(f: F, x: i32) -> U { f(x) }
fn text(n: i32) -> String { f"n{n}".to_string() }
fn main() { let r = apply(text, 4); print(f"{r.len()}"); }  # `U` is `String` here, not at the end
"#,
        "2",
    );
}

#[test]
fn a_requirement_result_type_through_a_parameter() {
    // `U` comes from `G`'s own `Fn` requirement, through the parameter `g`.
    prints(
        r#"
fn a<U, F needs Fn<fn(i32) -> U>>(f: F, x: i32) -> U { f(x) }
fn outer<G needs Fn<fn(i32) -> String>>(g: G) -> usize { let r = a(&g, 4); r.len() }
fn s(x: i32) -> String { x.to_string() }
fn main() { print(outer(s)); }
"#,
        "1",
    );
}

/// A custom `Iterator` whose `Item` comes from a function field's result. Shared by the
/// cases below; each gives its own `main`.
const CUSTOM_ITER: &str = r#"
move struct M<I, F> { it: I, f: F }
impl<I needs Iterator, U, F needs FnMut<fn(I::Item) -> U>> Iterator on M<I, F> with Item = U {
    fn next(mut self) -> Option<U> { match self.it.next() { Some(x) => Some((self.f)(x)), None => None } }
}
fn e(x: i32) -> i32 { x * 2 }
fn d(x: &i32) -> i32 { *x * 2 }
"#;

#[test]
fn a_custom_iterator_deduces_its_item_from_the_function() {
    // `Item = U`, with `U` from `F needs FnMut<fn(I::Item) -> U>`.
    let run = |main: &str| format!("{CUSTOM_ITER}fn main() {{ {main} }}");
    prints(
        &run("let m = M { it = 0..3, f = e }; for x in m { print(x); }"),
        "0\n2\n4",
    );
    prints(
        &run(
            "let v = Vec::from([1, 2, 3]); let mut m = M { it = v.iter(), f = d }; print(m.next().unwrap_or(0));",
        ),
        "2",
    );
    prints(&run("print((M { it = 0..3, f = e }).sum());"), "6");
    prints(
        &run("let w = (M { it = 0..3, f = e }).collect::<Vec<i32>>(); print(f\"{w:?}\");"),
        "[0, 2, 4]",
    );
}

#[test]
fn a_function_whose_parameter_does_not_fit_the_item_is_rejected() {
    let src = format!(
        "{CUSTOM_ITER}fn w(x: String) -> i32 {{ 1 }}\nfn main() {{ let s = (M {{ it = 0..3, f = w }}).sum(); print(s); }}"
    );
    assert!(
        matches!(execute(&src).0, Ended::Rejected(_)),
        "a function whose parameter does not fit `I::Item` must be rejected"
    );
}

/// A trait, its struct and the impl, shared by the trait-call cases.
const TRAIT_MESSAGE: &str = r#"
trait Message { fn get(self) -> &str; fn reset(mut self); }
struct G { text: String }
impl Message on G {
    fn get(self) -> &str { self.text.as_str() }
    fn reset(mut self) { self.text = String::from("otro"); }
}
"#;

#[test]
fn a_borrow_from_a_trait_call_is_checked() {
    // `Trait::m(x)`: the result borrows from the receiver, so it cannot outlive it.
    let bad = format!(
        "{TRAIT_MESSAGE}fn main() {{ let s; {{ let g = G {{ text = String::from(\"hola\") }}; s = Message::get(&g); }} print(s); }}"
    );
    let Ended::Rejected(d) = execute(&bad).0 else {
        panic!("a borrow from `Trait::m` that outlives its source must be rejected")
    };
    assert!(d[0].message.contains("still borrows"), "{}", d[0].message);
    // The same call that does not outlive its source still runs.
    let ok = format!(
        "{TRAIT_MESSAGE}fn main() {{ let g = G {{ text = String::from(\"hola\") }}; let s = Message::get(&g); print(s); }}"
    );
    prints(&ok, "hola");
}

#[test]
fn a_borrow_through_a_trait_bound_receiver_is_checked() {
    let case = |show: &str| {
        format!(
            "{TRAIT_MESSAGE}{show}\nfn main() {{ let mut g = G {{ text = String::from(\"hola\") }}; show(&mut g); }}"
        )
    };
    let by_value = |show: &str| {
        format!(
            "{TRAIT_MESSAGE}{show}\nfn main() {{ show(G {{ text = String::from(\"hola\") }}); }}"
        )
    };

    // 023a: the borrow from `k.get()` cannot outlive the block that owns `k`.
    let bad_a =
        by_value("fn show<M needs Message>(m: M) { let s; { let k = m; s = k.get(); } print(s); }");
    assert!(
        matches!(execute(&bad_a).0, Ended::Rejected(_)),
        "023a must reject"
    );
    let ok_a = by_value("fn show<M needs Message>(m: M) { let k = m; let s = k.get(); print(s); }");
    prints(&ok_a, "hola");

    // 023b: the borrow from `m.get()` is still alive when `m.reset()` changes `m`.
    let bad_b =
        case("fn show<M needs Message>(m: &mut M) { let s = m.get(); m.reset(); print(s); }");
    assert!(
        matches!(execute(&bad_b).0, Ended::Rejected(_)),
        "023b must reject"
    );
    let ok_b =
        case("fn show<M needs Message>(m: &mut M) { let s = m.get(); print(s); m.reset(); }");
    prints(&ok_b, "hola");
}

#[test]
fn a_trait_call_uses_the_trait_signature_everywhere() {
    let rejected = |src: &str| matches!(execute(src).0, Ended::Rejected(_));
    // A library trait called as `Trait::m(x)` runs.
    prints(
        "fn main() { let s = String::from(\"hola\"); let c = Clone::clone(&s); print(c); }",
        "hola",
    );
    // A library-trait call carries the borrows in its result, like the method does.
    assert!(
        rejected(
            "fn main() { let c; { let t = String::from(\"temp\"); let r = Some(t.as_str()); c = Clone::clone(&r); } print(c.unwrap_or(\"x\")); }"
        ),
        "a borrow cloned through `Clone::clone` must be checked"
    );
    prints(
        "fn main() { let t = String::from(\"temp\"); let r = Some(t.as_str()); let c = Clone::clone(&r); print(c.unwrap_or(\"x\")); }",
        "temp",
    );
    // A supertrait method reached through a bound keeps its borrow.
    assert!(
        rejected(
            r#"
trait Base { fn tag(self) -> &str; }
trait Ext needs Base { fn more(self) -> i32; }
struct G { text: String }
impl Base on G { fn tag(self) -> &str { self.text.as_str() } }
impl Ext on G { fn more(self) -> i32 { 1 } }
fn show<T needs Ext>(x: T) { let s; { let k = x; s = k.tag(); } print(s); }
fn main() { show(G { text = String::from("hi") }); }
"#
        ),
        "a supertrait method borrow must be checked"
    );
    // A generic trait method keeps its borrow.
    assert!(
        rejected(
            r#"
trait Show { fn label<T needs Display>(self, x: T) -> &str; }
struct G { text: String }
impl Show on G { fn label<T needs Display>(self, x: T) -> &str { self.text.as_str() } }
fn run<M needs Show>(m: M) { let s; { let k = m; s = k.label(1); } print(s); }
fn main() { run(G { text = String::from("hi") }); }
"#
        ),
        "a generic trait method borrow must be checked"
    );
    // A requirement written on the impl, not the method, still checks the borrow.
    assert!(
        rejected(
            r#"
trait Get { fn get(self) -> &str; }
struct W<T> { text: String, x: T }
impl<T needs Display> Get on W<T> { fn get(self) -> &str { self.text.as_str() } }
fn run<M needs Get>(m: M) { let s; { let k = m; s = k.get(); } print(s); }
fn main() { run(W { text = String::from("hi"), x = 1 }); }
"#
        ),
        "a method whose requirement is on the impl must be checked"
    );
    // Two requirements that declare the same method: not chosen (reported as ambiguous).
    assert!(
        rejected(
            r#"
trait A { fn go(self) -> i32; }
trait B { fn go(self) -> i32; }
struct G {}
impl A on G { fn go(self) -> i32 { 1 } }
impl B on G { fn go(self) -> i32 { 2 } }
fn run<T needs A + B>(x: T) -> i32 { x.go() }
fn main() { print(run(G {})); }
"#
        ),
        "a method named by two requirements must not be chosen"
    );
}

#[test]
fn a_method_named_with_the_type_in_front_is_checked() {
    let rejected = |src: String| matches!(execute(&src).0, Ended::Rejected(_));
    // `G::get(&g)` on a concrete type.
    assert!(
        rejected(format!(
            "{TRAIT_MESSAGE}fn main() {{ let s; {{ let g = G {{ text = String::from(\"hola\") }}; s = G::get(&g); }} print(s); }}"
        )),
        "G::get(&g) that outlives its source must be rejected"
    );
    prints(
        &format!(
            "{TRAIT_MESSAGE}fn main() {{ let g = G {{ text = String::from(\"hola\") }}; let s = G::get(&g); print(s); }}"
        ),
        "hola",
    );
    // `M::get(&k)` on a trait-bound parameter.
    assert!(
        rejected(format!(
            "{TRAIT_MESSAGE}fn show<M needs Message>(m: M) {{ let s; {{ let k = m; s = M::get(&k); }} print(s); }}\nfn main() {{ show(G {{ text = String::from(\"hola\") }}); }}"
        )),
        "M::get(&k) that outlives its source must be rejected"
    );
    // `M::mk(..)`: an associated function with no receiver, through a parameter.
    let mk = r#"
trait Mk { fn mk<r>(s: &r str) -> &r str; }
struct N { n: i32 }
impl Mk on N { fn mk<r>(s: &r str) -> &r str { s } }
"#;
    assert!(
        rejected(format!(
            "{mk}fn f<M needs Mk>(m: M) {{ let s; {{ let t = String::from(\"t\"); s = M::mk(t.as_str()); }} print(s); }}\nfn main() {{ f(N {{ n = 1 }}); }}"
        )),
        "M::mk whose result outlives its argument must be rejected"
    );
    // `T::get(&g)`: a method inherited as a trait default, named with the type in front.
    let raw = "trait Raw { fn raw(self) -> &str; fn get(self) -> &str { self.raw() } }\nstruct T { t: String }\nimpl Raw on T { fn raw(self) -> &str { self.t.as_str() } }\n";
    assert!(
        rejected(format!(
            "{raw}fn main() {{ let s; {{ let g = T {{ t = String::from(\"a\") }}; s = T::get(&g); }} print(s); }}"
        )),
        "T::get(&g) for an inherited default must be rejected"
    );
    prints(
        &format!(
            "{raw}fn main() {{ let g = T {{ t = String::from(\"a\") }}; let s = T::get(&g); print(s); }}"
        ),
        "a",
    );
}

#[test]
fn an_inherited_default_method_is_checked_on_the_concrete_type() {
    let raw = r#"
trait Raw { fn raw(self) -> &str; fn get(self) -> &str { self.raw() } }
struct T { t: String }
"#;
    let impl_plain = "impl Raw on T { fn raw(self) -> &str { self.t.as_str() } }\n";
    // The inherited `get` returns a borrow of `self`, so it cannot outlive it.
    let bad = format!(
        "{raw}{impl_plain}fn main() {{ let s; {{ let g = T {{ t = String::from(\"a\") }}; s = g.get(); }} print(s); }}"
    );
    assert!(
        matches!(execute(&bad).0, Ended::Rejected(_)),
        "an inherited default method borrow must be checked"
    );
    prints(
        &format!(
            "{raw}{impl_plain}fn main() {{ let g = T {{ t = String::from(\"a\") }}; let s = g.get(); print(s); }}"
        ),
        "a",
    );
    // An own method of the type wins over the inherited default.
    prints(
        &format!(
            "{raw}impl Raw on T {{ fn raw(self) -> &str {{ self.t.as_str() }} fn get(self) -> &str {{ \"own\" }} }}\nfn main() {{ let g = T {{ t = String::from(\"a\") }}; print(g.get()); }}"
        ),
        "own",
    );
}

#[test]
fn a_trait_bound_parameter_inside_a_box_is_checked() {
    let case = |show: &str| {
        format!(
            "{TRAIT_MESSAGE}{show}\nfn main() {{ show(Box::new(G {{ text = String::from(\"hola\") }})); }}"
        )
    };
    let bad =
        case("fn show<M needs Message>(mut k: Box<M>) { let s = k.get(); k.reset(); print(s); }");
    let Ended::Rejected(d) = execute(&bad).0 else {
        panic!("a borrow through a parameter in a Box must be checked")
    };
    assert!(d[0].message.contains("still borrows"), "{}", d[0].message);
    prints(
        &case("fn show<M needs Message>(mut k: Box<M>) { let s = k.get(); print(s); k.reset(); }"),
        "hola",
    );
}

#[test]
fn a_trait_default_method_body_is_checked() {
    let me = |go: &str| {
        format!(
            "trait Me {{ fn get(self) -> &str; fn reset(mut self); {go} }}\nstruct H {{ text: String }}\nimpl Me on H {{ fn get(self) -> &str {{ self.text.as_str() }} fn reset(mut self) {{ self.text = String::from(\"otro\"); }} }}\nfn main() {{ let mut h = H {{ text = String::from(\"hola\") }}; h.go(); }}"
        )
    };
    let bad = me("fn go(mut self) { let s = self.get(); self.reset(); print(s); }");
    let Ended::Rejected(d) = execute(&bad).0 else {
        panic!("a default body that changes self while a borrow is alive must be rejected")
    };
    assert!(d[0].message.contains("still borrows"), "{}", d[0].message);
    prints(
        &me("fn go(mut self) { let s = self.get(); print(s); self.reset(); }"),
        "hola",
    );
}

#[test]
fn a_from_conversion_with_no_single_impl_is_a_gap_or_runs() {
    let rejects = |src: &str| assert!(matches!(execute(src).0, Ended::Rejected(_)), "{src}");
    let gap = |src: &str| assert!(matches!(execute(src).0, Ended::Unsupported(..)), "{src}");
    let w = "struct W<r1> { s: &r1 str }\n";
    // A: a chain of aliases resolves to the target, so the borrow is kept.
    rejects(
        "alias A = Vec<&static str>;\nalias B = A;\nfn main() { let c; { let t = String::from(\"temp\"); c = B::from([t.as_str()]); } print(c[0]); }",
    );
    // C: `&T` and `&mut T` are told apart, so one impl fits and the borrow is kept.
    rejects(&format!(
        "{w}impl<r1> From<&r1 String> on W<r1> {{ fn from(value: &r1 String) -> W<r1> {{ W {{ s = value.as_str() }} }} }}\nimpl<r1> From<&r1 mut String> on W<r1> {{ fn from(value: &r1 mut String) -> W<r1> {{ W {{ s = \"m\" }} }} }}\nfn main() {{ let w; {{ let t = String::from(\"temp\"); w = W::from(&t); }} print(w.s); }}"
    ));
    // `From::from(x)` whose target is not known at the call: a hole if the result, once the
    // body is lowered, may hold a reference.
    gap(&format!(
        "{w}impl<r1> From<&r1 str> on W<r1> {{ fn from(value: &r1 str) -> W<r1> {{ W {{ s = value }} }} }}\nfn show(w: W) {{ print(w.s); }}\nfn main() {{ let w; {{ let t = String::from(\"temp\"); w = From::from(t.as_str()); }} show(w); }}"
    ));
    // B: two impls the model cannot tell apart, result may hold a reference -> code 3.
    gap(&format!(
        "struct P<r1, T> {{ s: &r1 str, t: T }}\n{w}impl<r1> From<P<r1, i32>> on W<r1> {{ fn from(value: P<r1, i32>) -> W<r1> {{ W {{ s = value.s }} }} }}\nimpl<r1> From<P<r1, bool>> on W<r1> {{ fn from(value: P<r1, bool>) -> W<r1> {{ W {{ s = value.s }} }} }}\nfn main() {{ let w; {{ let t = String::from(\"temp\"); w = W::from(P {{ s = t.as_str(), t = 1 }}); }} print(w.s); }}"
    ));
    // D: no impl takes the argument, result may hold a reference -> code 3.
    gap(&format!(
        "{w}impl<r1> From<&r1 str> on W<r1> {{ fn from(value: &r1 str) -> W<r1> {{ W {{ s = value }} }} }}\nfn main() {{ let w; {{ let t = String::from(\"temp\"); w = W::from(&t); }} print(w.s); }}"
    ));
    // An error in the same file wins over the gap.
    match execute(&format!("{w}impl<r1> From<&r1 str> on W<r1> {{ fn from(value: &r1 str) -> W<r1> {{ W {{ s = value }} }} }}\nfn main() {{ let t = String::from(\"x\"); let w = W::from(&t); let n = 1; n = 2; print(w.s); }}")).0 {
        Ended::Rejected(d) => assert!(d[0].message.contains("not mutable"), "{}", d[0].message),
        e => panic!("want reject: {e:?}"),
    }
}

#[test]
fn a_from_conversion_resolves_through_refs_the_trait_and_aliases() {
    let rejects = |src: &str| assert!(matches!(execute(src).0, Ended::Rejected(_)), "{src}");
    // Two `From` impls for two reference types are told apart, so the borrow is kept.
    rejects(
        "struct W<r1> { s: &r1 str }\nimpl<r1> From<&r1 str> on W<r1> { fn from(value: &r1 str) -> W<r1> { W { s = value } } }\nimpl<r1> From<&r1 String> on W<r1> { fn from(value: &r1 String) -> W<r1> { W { s = value.as_str() } } }\nfn main() { let w; { let t = String::from(\"temp\"); w = W::from(t.as_str()); } print(w.s); }",
    );
    // `From::from(x)` with the target known from the expected type.
    rejects(
        "struct W<r1> { s: &r1 str }\nimpl<r1> From<&r1 str> on W<r1> { fn from(value: &r1 str) -> W<r1> { W { s = value } } }\nfn main() { let w: W; { let t = String::from(\"temp\"); w = From::from(t.as_str()); } print(w.s); }",
    );
    // An alias of the target type.
    rejects(
        "alias Names = Vec<String>;\nfn main() { let mut v = Names::from([String::from(\"a\")]); let r = &v[0]; v.clear(); print(r.as_str()); }",
    );
    // Two `From` impls for a type without references keep working (the result holds no borrow).
    prints(
        "struct N { v: i32 }\nimpl From<i32> on N { fn from(value: i32) -> N { N { v = value } } }\nimpl From<i64> on N { fn from(value: i64) -> N { N { v = 0 } } }\nfn main() { let n = N::from(5); print(n.v); }",
        "5",
    );
}

#[test]
fn a_from_conversion_keeps_the_element_borrow() {
    let rejects = |src: &str| assert!(matches!(execute(src).0, Ended::Rejected(_)), "{src}");
    // `Vec::from([..])` keeps the borrow of its elements.
    rejects(
        "fn main() { let mut v = Vec::from([String::from(\"a\")]); let r = &v[0]; v.clear(); print(r.as_str()); }",
    );
    rejects(
        "fn main() { let mut v = Vec::from([String::from(\"a\")]); let r = &v[0]; drop(v); print(r.as_str()); }",
    );
    rejects(
        "fn main() { let mut v = Vec::from([String::from(\"a\")]); for s in v.iter() { v.clear(); print(s.as_str()); } }",
    );
    rejects(
        "fn main() { let c; { let t = String::from(\"temp\"); let r: Vec<&str> = Vec::from([t.as_str()]); c = r; } print(c[0]); }",
    );
    // A user type with two `From` impls: the one for `&str` keeps the borrow.
    let w = "struct W<r1> { s: &r1 str }\nimpl<r1> From<&r1 str> on W<r1> { fn from(value: &r1 str) -> W<r1> { W { s = value } } }\nimpl<r1> From<i32> on W<r1> { fn from(value: i32) -> W<r1> { W { s = \"n\" } } }\n";
    rejects(&format!(
        "{w}fn main() {{ let w; {{ let t = String::from(\"temp\"); w = W::from(t.as_str()); }} print(w.s); }}"
    ));
    // The moved element still reports the move.
    match execute("fn main() { let s = String::from(\"a\"); let v = Vec::from([s]); print(s); }").0
    {
        Ended::Rejected(d) => assert!(d[0].message.contains("was moved"), "{}", d[0].message),
        e => panic!("want reject: {e:?}"),
    }
    // Valid conversions keep running, and the right impl is chosen by the argument.
    prints(
        "fn main() { let mut v = Vec::from([String::from(\"a\")]); print(v[0].as_str()); v.clear(); print(v.len()); }",
        "a\n0",
    );
    prints(
        "fn main() { let mut a = [1, 2]; let mut v = Vec::from(a); a[0] = 9; v.push(3); print(v.len()); print(a[0]); let e: Vec<i32> = Vec::from([]); print(e.len()); let s = Vec::from([\"a\", \"b\"]); print(s[1]); }",
        "3\n9\n0\nb",
    );
    prints(
        &format!(
            "{w}fn main() {{ let w = W::from(4); print(w.s); let t = String::from(\"temp\"); let v = W::from(t.as_str()); print(v.s); }}"
        ),
        "n\ntemp",
    );
}

#[test]
fn a_call_through_a_function_value_is_checked() {
    let rejects = |src: &str, msg: &str| match execute(src).0 {
        Ended::Rejected(d) => assert!(
            d.iter().any(|e| e.message.contains(msg)),
            "want `{msg}`, got {:?}",
            d[0].message
        ),
        e => panic!("expected reject, got {e:?}"),
    };
    rejects(
        "fn same(s: &str) -> &str { s }\nfn main() { let f = same; let k; { let t = String::from(\"temp\"); k = f(t.as_str()); } print(k); }",
        "still borrows",
    );
    rejects(
        "fn same(s: &str) -> &str { s }\nstruct Op { run: fn(&str) -> &str }\nfn main() { let k; { let t = String::from(\"temp\"); let o = Op { run = same }; k = (o.run)(t.as_str()); } print(k); }",
        "still borrows",
    );
    rejects(
        "fn same(s: &str) -> &str { s }\nfn main() { let fs: [1 of fn(&str) -> &str] = [same]; let k; { let t = String::from(\"temp\"); k = fs[0](t.as_str()); } print(k); }",
        "still borrows",
    );
    rejects(
        "fn same(s: &str) -> &str { s }\nalias Pick = fn(&str) -> &str;\nfn main() { let p: Pick = same; let g = p; let k; { let t = String::from(\"temp\"); k = g(t.as_str()); } print(k); }",
        "still borrows",
    );
    prints(
        r#"
fn same(s: &str) -> &str { s }
struct Op { run: fn(&str) -> &str }
alias Pick = fn(&str) -> &str;
fn main() {
    let t = String::from("temp");
    let o = Op { run = same };
    print((o.run)(t.as_str()));
    let p: Pick = same;
    print(p(t.as_str()));
    let fs: [1 of fn(&str) -> &str] = [same];
    print(fs[0](t.as_str()));
}
"#,
        "temp\ntemp\ntemp",
    );
    prints(
        r#"
fn keep(s: &static str) -> &static str { s }
fn count(g: fn(&str) -> &str) -> usize { g("ab").len() }
fn apply(f: fn(fn(&str) -> &str) -> usize, g: fn(&str) -> &str) -> usize { f(g) }
fn same(s: &str) -> &str { s }
fn dup(s: &str) -> &str { s }
fn main() {
    let f = keep;
    print(f("hi"));
    print(apply(count, same));
    let g = if true { same } else { dup };
    print(g("xy"));
}
"#,
        "hi\n2\nxy",
    );
}

#[test]
fn the_requirement_error_distinguishes_the_static_case() {
    let msg = |src: &str| match execute(src).0 {
        Ended::Rejected(d) => (d[0].message.clone(), d[0].help.clone()),
        e => panic!("want reject: {e:?}"),
    };
    // 027d: meeting the signature forces the borrow to `static`; the d-message, general help.
    assert_eq!(
        msg(
            "fn same<r1>(s: &r1 str) -> &r1 str { s }\nfn call<r1, F needs Fn<fn(&r1 str) -> &static str>>(f: F, s: &r1 str) -> &static str { f(s) }\nfn main() { let k; { let t = String::from(\"temp\"); k = call(same, t.as_str()); } print(k); }"
        ),
        (
            "`same` is `fn(&r1 str) -> &r1 str`, but `fn(&r1 str) -> &static str` is needed here"
                .to_string(),
            Some("pass a function with that signature".to_string())
        )
    );
    // or_else: the result is longer and the rest is equal, so a closure would work.
    assert_eq!(
        msg(
            "fn hi() -> &static str { \"hi\" }\nfn or_else<r1, F needs FnOnce<fn() -> &r1 str>>(o: Option<&r1 str>, f: F) -> &r1 str { match o { Some(s) => s, None => f() } }\nfn main() { let l = String::from(\"x\"); let o: Option<&str> = if l.len() > 9 { Some(l.as_str()) } else { None }; print(or_else(o, hi)); }"
        ),
        (
            "`hi` is `fn() -> &static str`, but `fn() -> &r1 str` is needed here".to_string(),
            Some("wrap it: `fn() { hi() }`".to_string())
        )
    );
    // The wrap help names the parameters.
    assert_eq!(
        msg("fn tag(n: i32) -> &static str { \"t\" }\nfn pick<r1, F needs FnOnce<fn(i32) -> &r1 str>>(o: Option<&r1 str>, f: F) -> &r1 str { match o { Some(s) => s, None => f(1) } }\nfn main() { let l = String::from(\"x\"); let o: Option<&str> = if l.len() > 9 { Some(l.as_str()) } else { None }; print(pick(o, tag)); }").1,
        Some("wrap it: `fn(a) { tag(a) }`".to_string())
    );
    // The error fires even with no name on one side (two chained conversions) or an array.
    assert_eq!(
        msg("fn keep(s: &static str) -> &static str { s }\nfn main() { let k; { let f: fn(&static str) -> &static str = keep; let g: fn(&str) -> &static str = f; let t = String::from(\"temp\"); k = g(t.as_str()); } print(k); }").0,
        "this function is `fn(&static str) -> &static str`, but `fn(&str) -> &static str` is needed here"
    );
    assert_eq!(
        msg("fn keep(s: [1 of &static str]) -> &static str { s[0] }\nfn main() { let k; { let f: fn([1 of &str]) -> &static str = keep; let t = String::from(\"temp\"); k = f([t.as_str()]); } print(k); }").0,
        "`keep` is `fn([1 of &static str]) -> &static str`, but `fn([1 of &str]) -> &static str` is needed here"
    );
    // 027a asks for `static` by itself: its own message stays.
    assert_eq!(
        msg("fn keep(s: &static str) -> &static str { s }\nfn main() { let k; { let f = keep; let t = String::from(\"temp\"); k = f(t.as_str()); } print(k); }").0,
        "`t` is destroyed when `main` returns, and the result still borrows it"
    );
    // The same signature, but with a region that may be `static`, is valid.
    prints(
        "fn hi() -> &static str { \"hi\" }\nfn or_else<r1, F needs FnOnce<fn() -> &r1 str>>(o: Option<&r1 str>, f: F) -> &r1 str { match o { Some(s) => s, None => f() } }\nfn main() { print(or_else(None, hi)); }",
        "hi",
    );
}

#[test]
fn a_function_that_does_not_meet_a_requirement_names_both_signatures() {
    let src = "fn keep(s: &static str) -> &static str { s }\nfn main() { let k; { let f: fn(&str) -> &static str = keep; let t = String::from(\"temp\"); k = f(t.as_str()); } print(k); }";
    let Ended::Rejected(d) = execute(src).0 else {
        panic!("027e must be rejected")
    };
    assert_eq!(
        d[0].message,
        "`keep` is `fn(&static str) -> &static str`, but `fn(&str) -> &static str` is needed here"
    );
    assert_eq!(
        d[0].help.as_deref(),
        Some("pass a function with that signature")
    );
    let src2 = "fn keep(s: &static str) -> &static str { s }\nfn show<F needs Fn<fn(&str) -> &str>>(f: F) { let t = String::from(\"x\"); print(f(t.as_str())); }\nfn main() { show(keep); }";
    let Ended::Rejected(d) = execute(src2).0 else {
        panic!("show(keep) must be rejected")
    };
    assert_eq!(
        d[0].message,
        "`keep` is `fn(&static str) -> &static str`, but `fn(&str) -> &str` is needed here"
    );
}

#[test]
fn forms_that_do_not_run_stay_unsupported() {
    let code3 = |src: &str| {
        assert!(
            matches!(execute(src).0, Ended::Unsupported(..)),
            "expected code 3 for: {src}"
        )
    };
    // A method used as a value.
    code3(
        "struct W { t: String }\nimpl W { fn keep(s: &static str) -> &static str { s } }\nfn main() { let f: fn(&static str) -> &static str = W::keep; let _ = f; }",
    );
    code3(
        "trait Keep { fn text(self) -> &static str; }\nstruct K {}\nimpl Keep on K { fn text(self) -> &static str { \"x\" } }\nfn main() { let f: fn(K) -> &static str = Keep::text; let _ = f; }",
    );
    // A generic function used as a value.
    code3("fn id<T>(x: T) -> T { x }\nfn main() { let f = id; let _ = f; }");
    // A result written with `needs Fn<...>`.
    code3("fn mk() -> needs Fn<fn(i32) -> i32> { todo() }\nfn main() { }");
    // `Box<dyn Fn<...>>`.
    code3("fn apply(f: Box<dyn Fn<fn(i32) -> i32>>, x: i32) -> i32 { f(x) }\nfn main() { }");
}

#[test]
fn a_generic_result_through_a_function_value_is_checked() {
    let rejects = |src: &str| matches!(execute(src).0, Ended::Rejected(_));
    assert!(
        rejects(
            "fn same(s: &str) -> &str { s }\nfn apply<T, U, F needs Fn<fn(T) -> U>>(f: F, x: T) -> U { f(x) }\nfn main() { let k; { let t = String::from(\"temp\"); k = apply(same, t.as_str()); } print(k); }"
        ),
        "apply must be rejected"
    );
    assert!(
        rejects(
            "fn put<r1>(f: fn(&r1 str) -> &static str, a: &r1 str) -> &static str { let t = String::from(\"temp\"); f(t.as_str()) }\nfn same(s: &str) -> &str { s }\nfn main() { print(put(same, \"a\")); }"
        ),
        "put must be rejected"
    );
    assert!(
        rejects(
            "fn pick(v: &mut Vec<i32>) -> &mut i32 { &mut v[0] }\nfn main() { let mut v = Vec::from([1, 2]); let f = pick; let a = f(&mut v); let b = f(&mut v); *a += 1; *b += 1; }"
        ),
        "two live &mut results must be rejected"
    );
    prints(
        "fn id(s: &str) -> &str { s }\nfn main() { let f = id; let a = String::from(\"long\"); print(f(a.as_str())); { let b = String::from(\"x\"); print(f(b.as_str())); } }",
        "long\nx",
    );
}

#[test]
fn a_call_through_a_requirement_parameter_is_checked() {
    let rejects = |src: &str| matches!(execute(src).0, Ended::Rejected(_));
    // `F needs Fn<fn(&str) -> &str>`: the call uses that signature.
    assert!(
        rejects(
            "fn same(s: &str) -> &str { s }\nfn call<F needs Fn<fn(&str) -> &str>>(f: F) { let k; { let t = String::from(\"temp\"); k = f(t.as_str()); } print(k); }\nfn main() { call(same); }"
        ),
        "a call through `F needs Fn` must be checked"
    );
    // Through `f: &F`.
    assert!(
        rejects(
            "fn same(s: &str) -> &str { s }\nfn h<F needs Fn<fn(&str) -> &str>>(f: &F) { let k; { let t = String::from(\"temp\"); k = f(t.as_str()); } print(k); }\nfn main() { h(&same); }"
        ),
        "a call through `&F` must be checked"
    );
    // Valid: the result lives as long as the argument.
    prints(
        "fn size(s: &str) -> usize { s.len() }\nfn go<F needs Fn<fn(&str) -> usize>>(f: F) -> usize { let t = String::from(\"temp\"); f(t.as_str()) }\nfn main() { print(go(size)); }",
        "4",
    );
}

#[test]
fn function_pointers_are_values_that_run() {
    prints(
        r#"
fn double(x: i32) -> i32 { x * 2 }
fn apply(f: fn(i32) -> i32, x: i32) -> i32 { f(x) }
struct Op { run: fn(i32) -> i32 }
fn main() {
    let g: fn(i32) -> i32 = double;       # a function with a name as a value
    print(apply(double, 3));              # passed as an argument
    print(g(4));                          # called through a local
    let op = Op { run = double };
    print((op.run)(5));                   # called through a field
}
"#,
        "6\n8\n10",
    );
}

#[test]
fn a_function_pointer_is_copy() {
    prints(
        r#"
fn d(x: i32) -> i32 { x }
fn main() {
    let p: fn(i32) -> i32 = d;
    print(p(1));
    print(p(2));              # a second call: `p` is not moved
    let q = p;                # a copy
    print(p(3));              # `p` stays usable
    print(q.clone()(4));      # `clone` of a function pointer
}
"#,
        "1\n2\n3\n4",
    );
}

#[test]
fn a_requirement_calls_a_function_pointer() {
    prints(
        r#"
fn double(x: i32) -> i32 { x * 2 }
fn apply_twice<F needs Fn<fn(i32) -> i32>>(f: F, x: i32) -> i32 { f(f(x)) }
fn by_ref<F needs Fn<fn(i32) -> i32>>(f: F, x: i32) -> i32 { f(x) }
fn by_mut<F needs FnMut<fn(i32) -> i32>>(mut f: F, x: i32) -> i32 { f(x) }
fn main() {
    print(apply_twice(double, 5));   # a function with a name meets `Fn`
    let p: fn(i32) -> i32 = double;
    print(by_ref(&p, 5));            # `&F` meets `Fn`
    print(by_mut(&mut p, 6));        # `&mut F` meets `FnMut`
}
"#,
        "20\n10\n12",
    );
}

#[test]
fn function_pointers_in_structures_and_results() {
    prints(
        r#"
fn hi() { print("hi"); }
fn inc(x: i32) -> i32 { x + 1 }
fn dec(x: i32) -> i32 { x - 1 }
fn chooser(up: bool) -> fn(i32) -> i32 { if up { inc } else { dec } }
fn main() {
    let h: fn() = hi;                 # no arguments, no result
    h();
    let ops: Vec<fn(i32) -> i32> = Vec::from([inc, dec]);
    for op in &ops { print(op(10)); } # a `Vec` of pointers, called through `&`
    let f = chooser(true);            # a function that returns a pointer
    print(f(41));
}
"#,
        "hi\n11\n9\n42",
    );
}

#[test]
fn a_requirement_signature_fixes_the_result_type() {
    prints(
        r#"
fn double(x: i32) -> i32 { x * 2 }
fn a<T, U, F needs Fn<fn(T) -> U>>(f: F, x: T) -> U { f(x) }
fn main() { print(a(double, 4)); }   # the parameter in the result is fixed by `double`
"#,
        "8",
    );
}

#[test]
fn a_reference_meets_only_the_right_fn_trait() {
    // `&F` is `Fn`, so it is never `FnMut` unless `F` is `Fn`.
    let shared = r#"
fn id(x: i32) -> i32 { x }
fn two<G needs FnMut<fn(i32) -> i32>>(mut g: G) -> i32 { g(1) }
fn bad<F needs FnMut<fn(i32) -> i32>>(f: F) -> i32 { two(&f) }
fn main() { print(bad(id)); }
"#;
    let Ended::Rejected(d) = execute(shared).0 else {
        panic!("`&F` wrongly accepted as `FnMut`")
    };
    assert_eq!(d[0].message, "`&F` does not implement `FnMut`");
    // `&mut F` is `FnMut`, so it is `FnOnce`, but never `Fn`.
    let mutable = r#"
fn id(x: i32) -> i32 { x }
fn one<G needs FnOnce<fn(i32) -> i32>>(g: G) -> i32 { g(1) }
fn bad<F needs FnOnce<fn(i32) -> i32>>(mut f: F) -> i32 { one(&mut f) }
fn main() { print(bad(id)); }
"#;
    let Ended::Rejected(d) = execute(mutable).0 else {
        panic!("`&mut F` wrongly accepted as `FnOnce`")
    };
    assert_eq!(d[0].message, "`&mut F` does not implement `FnOnce`");
}

#[test]
fn nothing_runs_before_everything_is_supported() {
    let (ended, out, _) = execute("fn main() { print(1); let f = fn(x) x + 1; }");
    assert!(matches!(ended, Ended::Unsupported(_, what) if what == "closures"));
    assert_eq!(out, "");
}

#[test]
fn a_wrong_program_does_not_run() {
    let (ended, out, _) = execute("fn main() { print(1); let x: i32 = \"a\"; }");
    assert!(matches!(ended, Ended::Rejected(d) if d.len() == 1));
    assert_eq!(out, "");
}

#[test]
fn a_use_that_the_checker_missed_stops_the_program() {
    // The checker does not follow what a stored format literal borrows yet.
    let source = "fn main() { let s = String::from(\"a\"); let f = f\"{s}\"; drop(s); print(f); }";
    let (ended, out, _) = execute(source);
    assert!(matches!(ended, Ended::Gap(..)), "{ended:?}");
    assert_eq!(out, "");
}

#[test]
fn a_map_finds_its_keys() {
    prints(
        r#"
use std::collections::HashMap;
use std::hash::Hasher;

move struct Word { text: String }
impl Equal on Word {
    fn equal(self, other: &Word) -> bool { self.text.to_lowercase() == other.text.to_lowercase() }
}
impl Hash on Word {
    fn hash<H needs Hasher>(self, state: &mut H) {
        state.write_bytes(self.text.to_lowercase().as_bytes());
    }
}
copy struct Point { x: i32, y: i32 }
derive Hash, Equal on Point;

fn main() {
    let mut times: HashMap<String, u32> = HashMap::new();
    for w in "the cat and the dog and the bird".split(' ') {
        *times.get_or_default(w.to_string()) += 1;
    }
    let mut sorted: Vec<&String> = times.keys().collect();
    sorted.sort();
    for w in sorted { let n = times[w]; print(f"{w} {n}"); }
    let gone = times.remove("cat");
    let again = times.remove("cat");
    print(f"{gone:?} {again:?} {times.len()} {times.values().sum()}");

    let mut words = HashMap::new();
    words.insert(Word { text = "Ana".to_string() }, 1);
    let old = words.insert(Word { text = "ANA".to_string() }, 2);
    print(f"{old:?} {words.len()}");

    let mut points = HashMap::new();
    for i in 0..500 { points.insert(Point { x = i, y = -i }, i); }
    for i in 0..499 { points.remove(&Point { x = i, y = -i }); }
    print(f"{points.len()} {points.values().sum()}");
}
"#,
        "and 2\nbird 1\ncat 1\ndog 1\nthe 3\nSome(1) None 4 7\nSome(1) 1\n1 499\n",
    );
}

#[test]
fn an_entry_of_a_map_is_only_read() {
    for write in ["m[\"a\"] = 2;", "m[\"a\"] += 2;", "let r = &mut m[\"a\"];"] {
        let source =
            format!("fn main() {{ let mut m: HashMap<String, i32> = HashMap::new(); {write} }}");
        let Ended::Rejected(errors) = execute(&source).0 else {
            panic!("{write} is accepted")
        };
        assert_eq!(errors[0].message, "`map[key]` only reads an entry");
    }
    fails(
        "let m: HashMap<&str, i32> = HashMap::new(); print(m[&\"a\"]);",
        "the key is not in the map at 2:51",
    );
}

#[test]
fn text_and_iterators() {
    prints(
        r#"
fn main() {
    let v = Vec::from([3, 1, 2]);
    print(f"{v.iter().sum()} {v.iter().max():?} {v.iter().min():?}");
    let back: String = "hola".chars().rev().collect();
    print(back);
    for (n, c) in v.iter().zip("ab".chars()) { print(f"{n}{c}"); }
    for (i, line) in "one two\n\nthree".lines().enumerate() { print(f"{i} {line:?}"); }
    let parts: Vec<&str> = " a  b c ".split_whitespace().skip(1).collect();
    print(f"{parts:?}");
    let text = "a-b".replace("-", "+").repeat(2);
    print(f"{text} {text.trim_end().len()}");
    let at = text.find('b');
    print(f"{at:?}");
    let c = 'f';
    print(f"{c.to_digit(16):?} {c.to_ascii_uppercase()} {c.is_ascii_digit()}");
    let mut long = Vec::filled(2, 7);
    long.append(&mut Vec::from([8, 9]));
    let first = long.swap_remove(0);
    print(f"{first} {long:?}");
}
"#,
        "6 Some(3) Some(1)\naloh\n3a\n1b\n0 \"one two\"\n1 \"\"\n2 \"three\"\n\
         [\"b\", \"c\"]\na+ba+b 6\nSome(2)\nSome(15) F false\n7 [9, 7, 8]\n",
    );
}

/// The names that a program declares do not reach the library.
#[test]
fn a_program_may_use_the_names_of_the_library() {
    prints(
        r#"
struct Take { some: i32 }
fn total() -> i32 { 1 }
fn replace(a: i32) -> i32 { a }
fn main() {
    let mut o = Some(4);
    let took = o.take();
    print(f"{took:?} {o:?} {total()} {replace(3)}");
    let v = Vec::from([1, 2]);
    print(v.iter().take(1).sum());
}
"#,
        "Some(4) None 1 3\n1\n",
    );
}

#[test]
fn a_program_reads_its_input() {
    let source = r#"
fn number(line: &str) -> Checked<i32, AnyError> {
    let n = line.trim().parse::<i32>().context(f"bad line {line:?}")?;
    Ok(n)
}
fn main() -> Checked<void, AnyError> {
    let mut sum = 0;
    while let Some(line) = std::io::read_line() {
        if line.is_empty() { break; }
        sum += number(&line).context("cannot add")?;
        print(sum);
    }
    print(std::io::read_all());
    Ok(void)
}
"#;
    let (ended, out, _) = execute_with(source, "1\r\n 2\n\nthe\nrest");
    assert!(matches!(ended, Ended::Exit(0)), "{ended:?}");
    assert_eq!(out, "1\n3\nthe\nrest\n");
    let (ended, out, err) = execute_with(source, "1\nx");
    assert!(matches!(ended, Ended::Exit(1)), "{ended:?}");
    assert_eq!(out, "1\n");
    assert_eq!(
        err,
        "error: cannot add\ncaused by: bad line \"x\"\ncaused by: not a valid integer\n"
    );
}
