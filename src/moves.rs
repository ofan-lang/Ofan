//! Moves (6.1, 6.3 and 6.5 of the reference).
//!
//! A use by value of a place whose type is not Copy moves it. After that the place, what
//! contains it and what is inside it cannot be used until it is assigned again. A place
//! that some path of the program moved counts as moved.
//!
//! Only an owned path can move: not one that goes through a reference or an index, and not
//! a field of a type with `Drop`.

use std::collections::{BTreeSet, HashSet};

use crate::body::{
    Body, LocalKind, Operand, Place, Point, Proj, Rvalue, Stmt, StmtKind, operands, project,
};
use crate::diag::{Diagnostic, Span, line_col};
use crate::types::{Items, Ty};

/// The errors of a body, and the points where a local ends after some path moved it.
pub struct Moves {
    pub diags: Vec<Diagnostic>,
    pub ended_moved: HashSet<Point>,
}

/// Checks the moves of one body.
pub fn check_moves(body: &Body, items: &Items, text: &str) -> Moves {
    let mut c = Checker {
        body,
        items,
        text,
        moves: Vec::new(),
        diags: Vec::new(),
        reported: HashSet::new(),
        ended_moved: HashSet::new(),
    };
    c.collect();
    c.solve();
    Moves {
        diags: c.diags,
        ended_moved: c.ended_moved,
    }
}

/// A use that moves a place.
struct Move {
    place: Place,
    span: Span,
    at: Point,
}

/// How a statement uses a place.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    Value,
    Borrow,
    /// Only what is around the place matters: the use may not touch all of it.
    Around,
}

struct Checker<'a> {
    body: &'a Body,
    items: &'a Items,
    text: &'a str,
    moves: Vec<Move>,
    diags: Vec<Diagnostic>,
    /// Moves that an error has already named: one error for each is enough.
    reported: HashSet<usize>,
    ended_moved: HashSet<Point>,
}

impl Checker<'_> {
    /// Finds every move, and reports the ones that no place allows.
    fn collect(&mut self) {
        let body = self.body;
        for (b, block) in body.blocks.iter().enumerate() {
            for (i, stmt) in block.stmts.iter().enumerate() {
                for op in operands(&stmt.kind) {
                    let Operand::Value(place) = op else { continue };
                    let ty = body.place_ty(self.items, place);
                    if self.items.is_copy(&ty) != Some(false) {
                        continue;
                    }
                    if !self.may_move(place, &ty, stmt) {
                        continue;
                    }
                    self.moves.push(Move {
                        place: place.clone(),
                        span: stmt.span,
                        at: (b, i),
                    });
                }
            }
        }
    }

    /// Whether a path is owned, so that it can move (6.5). Reports it when it is not.
    fn may_move(&mut self, place: &Place, ty: &Ty, stmt: &Stmt) -> bool {
        let (body, span) = (self.body, stmt.span);
        let local = &body.locals[place.local];
        let mut at = local.ty.clone();
        let mut behind = None;
        let mut drops = None;
        for step in &place.proj {
            match (step, &at) {
                (Proj::Deref, Ty::Ref { mutable, .. }) => {
                    behind = Some(if *mutable { "&mut" } else { "&" });
                }
                (Proj::Index | Proj::View, _) => behind = Some("an index"),
                (Proj::Field(_), Ty::Adt { name, .. })
                    if drops.is_none() && self.items.adts.get(name).is_some_and(|a| a.has_drop) =>
                {
                    drops = Some(name.clone());
                }
                _ => {}
            }
            at = project(self.items, at, std::slice::from_ref(step));
        }
        let written = body.written(place);
        let diag = match (behind, drops) {
            (None, None) => return true,
            (None, Some(owner)) => Diagnostic::error(
                span,
                format!("cannot move the field `{written}` out of `{owner}`, which implements `Drop`"),
            )
            .with_help(format!("`{written}.clone()`, or `&{written}` to borrow it")),
            (Some(_), _) if local.kind == LocalKind::Binding => Diagnostic::error(
                span,
                format!("`{written}` is part of a borrowed value and cannot be moved out of it"),
            )
            .with_help(format!(
                "`&{written}` to pass a borrow, or `{written}.clone()` for an owned copy"
            )),
            (Some(_), _) if local.name.as_deref() == Some("self") => Diagnostic::error(
                span,
                format!("this moves `{written}`, but `{}` only borrows `self`", body.name),
            )
            .with_help(format!(
                "`&{written}` to borrow it, or `{written}.clone()`, or `move self` if `{}` consumes the value",
                body.name
            )),
            (Some("an index"), _) => {
                let source = &self.text[span.lo..span.hi];
                Diagnostic::error(span, format!("cannot move `{source}` out of an index"))
                    .with_help(format!("`{source}.clone()`, `&{source}`, or `take` or `replace`"))
            }
            (Some(_), _) if place.proj == [Proj::Deref] => {
                let what = match ty.written() {
                    Some(t) => format!("a `{t}`"),
                    None => "a value".to_string(),
                };
                let name = &written[1..];
                Diagnostic::error(span, format!("cannot move {what} out of `{written}`"))
                    .with_help(format!("`{name}.clone()`"))
            }
            (Some(by), _) => {
                let help = match by {
                    "&mut" => format!("`{written}.clone()`, or `replace(&mut {written}, new_value)`"),
                    _ => format!("`{written}.clone()`, or `&{written}` to borrow it"),
                };
                Diagnostic::error(
                    span,
                    format!("cannot move `{written}` out from behind `{by}`"),
                )
                .with_help(help)
            }
        };
        self.diags.push(match self.lend(stmt) {
            Some(help) => diag.with_help(help),
            None => diag,
        });
        false
    }

    /// The calls that keep the value, when the one that takes it only reads it. Neither
    /// is a copy: these functions accept a borrow of anything they accept.
    fn lend(&self, stmt: &Stmt) -> Option<String> {
        let call = stmt.lends.as_deref()?;
        let name = &call.name;
        let args: Vec<&str> = call.args.iter().map(|a| &self.text[a.lo..a.hi]).collect();
        let borrowed: Vec<String> = args.iter().map(|a| format!("&{a}")).collect();
        let borrow = format!("`{name}({})`", borrowed.join(", "));
        match args.as_slice() {
            [x] if fits_a_hole(x) => {
                // A hole follows references by itself.
                let x = x.trim_start_matches('*');
                Some(format!("`{name}(f\"{{{x}}}\")` or {borrow}"))
            }
            _ => Some(borrow),
        }
    }

    fn lend_at(&self, at: Point) -> Option<String> {
        self.lend(&self.body.blocks[at.0].stmts[at.1])
    }

    /// Finds the moves that reach each block, then checks every use against them.
    fn solve(&mut self) {
        let n = self.body.blocks.len();
        let mut entry: Vec<Option<BTreeSet<usize>>> = vec![None; n];
        entry[0] = Some(BTreeSet::new());
        let mut work = vec![0];
        while let Some(b) = work.pop() {
            let mut state = entry[b].clone().expect("a block in the list was reached");
            self.run(b, &mut state, false);
            for &next in &self.body.blocks[b].next {
                let old = entry[next].get_or_insert_with(|| {
                    work.push(next);
                    BTreeSet::new()
                });
                let before = old.len();
                old.extend(&state);
                if old.len() != before && !work.contains(&next) {
                    work.push(next);
                }
            }
        }
        for (b, state) in entry.into_iter().enumerate() {
            if let Some(mut state) = state {
                self.run(b, &mut state, true);
            }
        }
        self.diags.sort_by_key(|d| d.span.lo);
    }

    fn run(&mut self, b: usize, state: &mut BTreeSet<usize>, report: bool) {
        let body = self.body;
        for (i, stmt) in body.blocks[b].stmts.iter().enumerate() {
            let at = (b, i);
            if report {
                let span = stmt.span;
                for op in operands(&stmt.kind) {
                    match op {
                        Operand::Value(p) => self.check(state, p, Use::Value, span, at),
                        Operand::Copy(p) => self.check(state, p, Use::Borrow, span, at),
                        Operand::Peek(l) => {
                            self.check(state, &Place::local(*l), Use::Around, span, at);
                        }
                        Operand::Const => {}
                    }
                }
                match &stmt.kind {
                    StmtKind::Assign(_, Rvalue::Borrow(_, p)) | StmtKind::Read(p) => {
                        self.check(state, p, Use::Borrow, span, at);
                    }
                    StmtKind::Test(p) => self.check(state, p, Use::Around, span, at),
                    StmtKind::Peek(l) | StmtKind::Assign(_, Rvalue::Next(l)) => {
                        self.check(state, &Place::local(*l), Use::Around, span, at);
                    }
                    _ => {}
                }
            }
            // The moves of one statement count together: two uses of a place in one call
            // are caught because its arguments are separate moves.
            let made = self.moves.iter().enumerate().filter(|(_, m)| m.at == at);
            let made: Vec<usize> = made.map(|(i, _)| i).collect();
            if report {
                self.twice(&made);
            }
            state.extend(made);
            match &stmt.kind {
                StmtKind::Assign(to, _) => {
                    // Assigning to a part of a moved path is an error (6.5).
                    if report && let Some((_, around)) = to.proj.split_last() {
                        let around = Place {
                            local: to.local,
                            proj: around.to_vec(),
                        };
                        self.check(state, &around, Use::Around, stmt.span, at);
                    }
                    state.retain(|m| !to.is_prefix_of(&self.moves[*m].place));
                }
                StmtKind::End(l) => {
                    let before = state.len();
                    state.retain(|m| self.moves[*m].place.local != *l);
                    if state.len() != before {
                        self.ended_moved.insert(at);
                    }
                }
                _ => {}
            }
        }
    }

    /// Reports a place that one statement moves twice: `f(a, a)`.
    fn twice(&mut self, made: &[usize]) {
        for (n, &second) in made.iter().enumerate() {
            for &first in &made[..n] {
                let (a, b) = (&self.moves[first].place, &self.moves[second].place);
                if a.is_prefix_of(b) || b.is_prefix_of(a) {
                    let name = self.body.written(b);
                    let span = self.moves[second].span;
                    self.diags.push(
                        Diagnostic::error(span, format!("`{name}` is moved twice here")).with_help(
                            match self.lend_at(self.moves[second].at) {
                                Some(help) => format!("{help} to borrow it"),
                                None => format!("`{name}.clone()` for one of them"),
                            },
                        ),
                    );
                    return;
                }
            }
        }
    }

    fn check(&mut self, state: &BTreeSet<usize>, place: &Place, how: Use, span: Span, at: Point) {
        for &m in state {
            let moved = &self.moves[m];
            let inside = moved.place.is_prefix_of(place);
            let around = place.is_prefix_of(&moved.place);
            if !(inside || around && how != Use::Around) {
                continue;
            }
            if !self.reported.insert(m) {
                continue;
            }
            let diag = self.describe(m, place, inside, how, span, at);
            self.diags.push(diag);
        }
    }

    /// The path that a closure moves, when the move at this point is a capture.
    fn closure_path(&self, at: Point) -> Option<&str> {
        let StmtKind::Assign(to, _) = &self.body.blocks[at.0].stmts[at.1].kind else {
            return None;
        };
        let local = &self.body.locals[to.local];
        (local.kind == LocalKind::Capture).then(|| local.name.as_deref().unwrap_or(""))
    }

    fn describe(
        &self,
        m: usize,
        place: &Place,
        inside: bool,
        how: Use,
        span: Span,
        at: Point,
    ) -> Diagnostic {
        let moved = &self.moves[m];
        let name = self.body.written(&moved.place);
        let used = self.body.written(place);
        let line = line_col(self.text, moved.span.lo).0;
        let closure = self.closure_path(moved.at);
        let lend = self.lend_at(moved.at).map(|help| match closure {
            Some(_) => format!("{help} inside the closure, to borrow it"),
            None if help.contains(", ") => format!("{help} on line {line} to keep both"),
            None => format!("{help} on line {line} to keep it"),
        });
        if !inside && name != used {
            let verb = match how {
                Use::Borrow => "borrowed",
                _ => "used",
            };
            return Diagnostic::error(
                span,
                format!("`{used}` is partially moved (`{name}`); it cannot be {verb} as a whole"),
            )
            .with_help(lend.unwrap_or_else(|| {
                format!("`{name}.clone()` where it moved, or use the other fields one by one")
            }));
        }
        if let Some(path) = closure {
            if path.is_empty() || path == name {
                return Diagnostic::error(
                    span,
                    format!("`{name}` was moved into the closure on line {line}"),
                )
                .with_help(lend.unwrap_or_else(|| {
                    format!("`let own = {name}.clone();` before the closure, and `own` inside")
                }));
            }
            let field = path.rsplit('.').next().unwrap_or(path);
            return Diagnostic::error(
                span,
                format!("`{name}` was moved into the closure, which moves `{path}` (a move takes the whole variable)"),
            )
            .with_help(lend.unwrap_or_else(|| {
                format!("`let {field} = {path};` before the closure, and `{field}` inside")
            }));
        }
        if moved.at == at {
            return Diagnostic::error(
                span,
                format!("`{name}` was moved in the previous iteration"),
            )
            .with_help(
                lend.unwrap_or_else(|| {
                    format!("`{name}.clone()` to give each iteration its own copy")
                }),
            );
        }
        let message = if moved.span.lo > span.lo {
            format!("`{name}` was moved on line {line}, in the previous iteration")
        } else {
            format!("`{name}` was moved on line {line}")
        };
        let ty = self.body.place_ty(self.items, &moved.place);
        let help = match (lend, &ty) {
            (Some(help), _) => help,
            (_, Ty::Ref { .. }) => match ty.written() {
                Some(t) => format!(
                    "a `&mut` moves unless its type is expected: write it, as in `let r: {t} = {name};`"
                ),
                None => "a `&mut` moves unless its type is expected: write it at the `let`".into(),
            },
            // A binding of a `match` or an `if let` took the payload of a variant.
            _ if matches!(moved.place.proj.last(), Some(Proj::Field(f)) if f.contains('.')) => {
                format!("`&{name}` in the `match` or `if let` on line {line} to borrow the parts")
            }
            _ if moved.place.proj.is_empty() => {
                format!("`{name}.clone()` if you need two independent values")
            }
            _ => format!("`{name}.clone()` for two values; `{name} = ...;` to initialize it again"),
        };
        Diagnostic::error(span, message).with_help(help)
    }
}

/// Whether a place can stand in a hole as it is written (5.11): no text, no brace, no
/// path with `::` and no operator that a hole leaves out.
fn fits_a_hole(place: &str) -> bool {
    let allowed = |c: char| c.is_alphanumeric() || "_.,()[]+-*/% ".contains(c);
    place.chars().all(allowed) && !place.contains(" as ")
}

#[cfg(test)]
mod tests {
    use crate::{CheckOutcome, check};

    fn errors(src: &str) -> Vec<String> {
        match check(src) {
            CheckOutcome::Rejected(d) => d.into_iter().map(|d| d.message).collect(),
            _ => Vec::new(),
        }
    }

    fn fine(src: &str) {
        let e = errors(src);
        assert!(e.is_empty(), "{e:?}");
    }

    /// Puts statements after some declarations that the tests share.
    fn with(body: &str) -> String {
        format!(
            "struct P {{ name: String, n: i32 }}\nenum M {{ Text(String), Quit }}\nfn eat(s: String) {{}}\n{body}\n"
        )
    }

    #[test]
    fn a_use_after_a_move_is_an_error() {
        let e = errors(&with("fn f(a: String) {\n    let b = a;\n    eat(a);\n}"));
        assert_eq!(e, ["`a` was moved on line 5"]);
    }

    #[test]
    fn printing_a_value_moves_it() {
        let src =
            "fn main() {\n    let s = String::from(\"ana\");\n    print(s);\n    print(s);\n}\n";
        let CheckOutcome::Rejected(d) = check(src) else {
            panic!("`s` was moved")
        };
        assert_eq!(d[0].message, "`s` was moved on line 3");
        assert_eq!(
            d[0].help.as_deref(),
            Some("`print(f\"{s}\")` or `print(&s)` on line 3 to keep it")
        );
    }

    #[test]
    fn a_new_value_ends_the_move() {
        fine(&with(
            "fn f(x: bool) { let mut s = String::new(); if x { eat(s); s = String::new(); } eat(s); }",
        ));
    }

    #[test]
    fn a_move_on_one_path_counts_afterwards() {
        let e = errors(&with(
            "fn f(x: bool) {\n    let s = String::new();\n    if x { eat(s); }\n    eat(s);\n}",
        ));
        assert_eq!(e, ["`s` was moved on line 6"]);
        fine(&with(
            "fn f(x: bool) { let s = String::new(); if x { eat(s); return; } eat(s); }",
        ));
    }

    #[test]
    fn a_loop_moves_its_own_values_only() {
        fine(&with(
            "fn f() { for i in 0..3 { let s = String::new(); eat(s); } }",
        ));
        let e = errors(&with(
            "fn f(v: Vec<String>) { let mut n = 0; while n < 3 { let w = v; n += 1; } }",
        ));
        assert_eq!(e, ["`v` was moved in the previous iteration"]);
    }

    #[test]
    fn a_pattern_moves_only_what_it_binds() {
        fine(&with(
            "fn f(p: P) { let P { name, .. } = p; print(p.n); eat(name); }",
        ));
        let e = errors(&with(
            "fn f(p: P) {\n    let P { name, n } = p;\n    eat(p.name);\n}",
        ));
        assert_eq!(e, ["`p.name` was moved on line 5"]);
    }

    #[test]
    fn a_match_takes_a_part_only_when_the_arm_uses_it_by_value() {
        let arm = |body: &str| {
            with(&format!(
                "fn f(m: M) {{\n    match m {{ M::Text(s) => {body}, M::Quit => {{}} }}\n    let z = m;\n}}"
            ))
        };
        fine(&arm("print(s.len())"));
        assert_eq!(errors(&arm("eat(s)")), ["`m` was moved on line 5"]);
    }

    #[test]
    fn a_loop_over_a_borrow_keeps_the_list() {
        fine(&with(
            "fn f(v: Vec<String>) { for s in &v { eat(s.clone()); } let w = v; }",
        ));
        let e = errors(&with(
            "fn f(v: Vec<String>) {\n    for s in v { eat(s); }\n    let w = v;\n}",
        ));
        assert_eq!(e, ["`v` was moved on line 5"]);
    }

    #[test]
    fn a_method_that_takes_self_moves_its_receiver() {
        let e = errors(&with(
            "impl P { fn end(move self) {} fn look(self) {} }\nfn f(p: P) {\n    p.look();\n    p.end();\n    p.look();\n}",
        ));
        assert_eq!(e, ["`p` was moved on line 7"]);
    }

    #[test]
    fn a_borrowed_binding_cannot_move() {
        let e = errors(&with(
            "fn f(m: &M) { match m { M::Text(s) => eat(s), M::Quit => {} } }",
        ));
        assert_eq!(
            e,
            ["`s` is part of a borrowed value and cannot be moved out of it"]
        );
    }

    #[test]
    fn a_type_that_is_not_known_is_never_reported() {
        fine("use other::Thing;\nfn f(t: Thing) { let a = t; let b = t; }\n");
        fine(&with(
            "fn f<T needs Mystery>(t: T) { let a = t; let b = t; }",
        ));
        assert_eq!(
            errors("fn f<T>(t: T) {\n    let a = t;\n    let b = t;\n}\n"),
            ["`t` was moved on line 2"]
        );
    }

    #[test]
    fn a_closure_takes_the_whole_variable() {
        assert_eq!(
            errors(&with(
                "fn f(p: P) {\n    let c = fn() { eat(p.name) };\n    print(p.n);\n}"
            )),
            [
                "`p` was moved into the closure, which moves `p.name` (a move takes the whole variable)"
            ]
        );
        assert_eq!(
            errors(&with(
                "fn f(s: String) {\n    let c = move fn() { print(s.len()) };\n    eat(s);\n}"
            )),
            ["`s` was moved into the closure on line 5"]
        );
        fine(&with(
            "fn f(s: String) { let c = fn() { print(s.len()) }; eat(s); }",
        ));
    }

    #[test]
    fn a_moved_element_is_quoted_without_the_text_around_it() {
        let two = "fn two(a: String, b: String) {}\n";
        let cases = [
            ("fn f(v: Vec<String>) { eat(@); }", "v[0]"),
            ("fn f(v: Vec<P>) { eat(@); }", "v[0].name"),
            (
                "fn f(v: Vec<Vec<String>>, i: usize) { eat(@); }",
                "v[i + 1][0]",
            ),
            ("fn f(v: Vec<String>) { two(v[0].clone(), @); }", "v[1]"),
            (
                "fn f(v: Vec<String>) { let p = P { name = @, n = 1 }; }",
                "v[0]",
            ),
            ("fn f(v: Vec<String>) { let w = [@]; }", "v[0]"),
            ("fn f(v: Vec<String>) { let s = @ + \"!\"; }", "v[0]"),
        ];
        for (body, element) in cases {
            let write = |by: &str| with(&format!("{two}{}", body.replace('@', by)));
            let CheckOutcome::Rejected(d) = check(&write(element)) else {
                panic!("no error in {body}");
            };
            let message = format!("cannot move `{element}` out of an index");
            assert_eq!(d.len(), 1, "{body}");
            assert_eq!(d[0].message, message, "{body}");
            let help = d[0].help.clone().expect("the error has a help");
            // The first help works when it is applied.
            let fix = help.split('`').nth(1).expect("a fix between backticks");
            assert_eq!(fix, format!("{element}.clone()"));
            fine(&write(fix));
        }
        fine("fn f(v: Vec<String>) { print(&v[0]); }\n");
        fine("fn f(v: Vec<i32>) { print(v[0]); print(v[0]); }\n");
    }

    #[test]
    fn a_binding_over_an_element_is_the_name_in_the_error() {
        assert_eq!(
            errors("fn f(v: Vec<String>) { match v[0] { s => print(s) } }\n"),
            ["`s` is part of a borrowed value and cannot be moved out of it"]
        );
        fine("fn f(v: Vec<String>) { match v[0] { s => print(&s) } }\n");
    }

    /// The first error of a program, with its help.
    fn first(src: &str) -> (String, String) {
        let CheckOutcome::Rejected(mut d) = check(src) else {
            panic!("no error in {src}")
        };
        let d = d.remove(0);
        (d.message, d.help.unwrap_or_default())
    }

    #[test]
    fn a_printed_place_is_lent_and_never_cloned() {
        // The program, the argument in it, and whether a hole can hold it.
        let cases = [
            ("fn f(v: Vec<String>) { print(@); }", "v[0]", true),
            (
                "fn f(v: Vec<P>, i: usize) { print(@); }",
                "v[i + 1].name",
                true,
            ),
            (
                "fn f(v: Vec<String>) { print(@); }",
                "v[N::A as usize]",
                false,
            ),
            ("fn f(p: &P) { print_inline(@); }", "p.name", true),
            ("fn f(p: &mut P) { eprint(@); }", "p.name", true),
            ("impl P { fn show(self) { print(@); } }", "self.name", true),
            ("fn f(s: String) { for i in 0..3 { print(@); } }", "s", true),
            ("fn f(s: String) { print(@); eat(s); }", "s", true),
            ("fn f(m: &mut String) { print(@); eat2(m); }", "m", true),
            ("fn f(p: P) { print(@); whole(p); }", "p.name", true),
            (
                "fn f(s: String) { let g = fn() print(@); eat(s); }",
                "s",
                true,
            ),
            (
                "fn f(p: P) { let g = fn() print(@); whole(p); }",
                "p.name",
                true,
            ),
            (
                "fn f(b: &M) { match b { M::Text(t) => print(@), M::Quit => {} } }",
                "t",
                true,
            ),
        ];
        for (body, arg, hole) in cases {
            let write = |by: &str| {
                with(&format!(
                    "fn whole(p: P) {{}}\nfn eat2(m: &mut String) {{}}\n{}",
                    body.replace('@', by)
                ))
            };
            let (_, help) = first(&write(arg));
            assert!(!help.contains("clone"), "{body}: {help}");
            let fixes: Vec<&str> = help.split('`').skip(1).step_by(2).collect();
            let name = fixes[0].split('(').next().expect("a call");
            let borrow = format!("{name}(&{arg})");
            if hole {
                assert_eq!(fixes, [format!("{name}(f\"{{{arg}}}\")"), borrow], "{body}");
            } else {
                assert_eq!(fixes, [borrow], "{body}");
            }
            // Each form works when it is applied.
            for fix in fixes {
                fine(&write(&fix[name.len() + 1..fix.len() - 1]));
            }
        }
    }

    #[test]
    fn a_print_does_not_change_the_help_of_the_move_before_it() {
        let (message, help) = first("fn f(v: Vec<String>) { let one = v[0]; print(one); }\n");
        assert_eq!(message, "cannot move `v[0]` out of an index");
        assert!(help.starts_with("`v[0].clone()`"), "{help}");
    }

    #[test]
    fn a_printed_reference_is_followed_in_the_hole() {
        let (_, help) = first("fn f(r: &String) { print(*r); }\n");
        assert_eq!(help, "`print(f\"{r}\")` or `print(&*r)`");
    }

    #[test]
    fn a_move_closure_that_prints_still_needs_its_own_copy() {
        let (_, help) = first("fn f(s: String) { let g = move fn() print(s); print(s); }\n");
        assert_eq!(
            help,
            "`let own = s.clone();` before the closure, and `own` inside"
        );
    }

    #[test]
    fn a_function_of_the_program_named_print_keeps_the_common_help() {
        let (_, help) = first("fn print(s: String) {}\nfn f(s: String) { print(s); print(s); }\n");
        assert_eq!(help, "`s.clone()` if you need two independent values");
    }

    #[test]
    fn an_assertion_moves_what_it_takes_by_value() {
        let (message, help) =
            first("fn f(a: String, b: String) {\n    assert_eq(a, b);\n    print(a);\n}\n");
        assert_eq!(message, "`a` was moved on line 2");
        assert_eq!(help, "`assert_eq(&a, &b)` on line 2 to keep both");
        fine("fn f(a: String, b: String) { assert_eq(&a, &b); assert_ne(a, b); }\n");
        fine("fn f(s: String) { assert_eq(s.as_str(), \"ana\"); print(s); }\n");
        fine("fn f(v: Vec<i32>, n: i32) { assert_eq(v.len(), 2); assert_eq(n, 5); print(n); }\n");
        fine("fn f(o: Option<i32>) { assert_eq(o, Some(1)); assert_eq(o, None); }\n");
    }
}
