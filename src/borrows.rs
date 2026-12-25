//! Borrows and the regions they live in (6.2, 6.4, 6.7 and 6.8 of the reference).
//!
//! A region is a set of points of the body. The types of the locals get a region for each
//! reference in them. A region holds every point where a local whose type mentions it may
//! still be used, and the statements relate the regions: when a value flows from one place
//! to another, the region it came from contains the region it goes to. A relation that a
//! program needs holds at every point (6.7), so the relations carry no point.
//!
//! A borrow is then in force from where it is made for as long as its region lasts, and
//! each use of a place is checked against the borrows in force there.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

use crate::body::{
    Access, Body, LocalId, LocalKind, Operand, Place, Point, Proj, RESULT, Rvalue, Stmt, StmtKind,
    next_item, operands, project,
};
use crate::diag::{Diagnostic, Span, line_col};
use crate::types::{Items, Region, SelfMode, Sig, Ty, Written};

/// What the bodies of a file share.
pub struct Rules<'a> {
    items: &'a Items,
    /// For each type, which of its parameters are invariant (6.8).
    invariant: HashMap<String, Vec<bool>>,
    /// The methods with an inferred receiver that need `mut self` (6.3).
    writers: HashSet<(String, String)>,
}

impl<'a> Rules<'a> {
    pub fn new(items: &'a Items, bodies: &[Body]) -> Rules<'a> {
        Rules {
            items,
            invariant: invariant_params(items),
            writers: writers(items, bodies),
        }
    }

    /// Checks the borrows of one body. `ended_moved` holds the points where a local ends
    /// without a value to drop.
    pub fn check(&self, body: &Body, ended_moved: &HashSet<Point>, text: &str) -> Vec<Diagnostic> {
        let mut s = Solver {
            rules: self,
            body: body.clone(),
            text,
            ended_moved,
            at: Span { lo: 0, hi: 0 },
            first_point: Vec::new(),
            points: 0,
            free: vec![Region::Static],
            regions: 0,
            edges: Vec::new(),
            equalities: Vec::new(),
            values: Vec::new(),
            loans: Vec::new(),
            live: Vec::new(),
            diags: Vec::new(),
        };
        s.number();
        s.relate();
        s.liveness();
        s.solve();
        s.conflicts();
        s.sources();
        s.diags.sort_by_key(|d| d.span.lo);
        s.diags
    }

    fn needs_mut(&self, access: &Access) -> bool {
        match access {
            Access::Shared => false,
            Access::Mut => true,
            Access::Receiver(owner, name) => self.writers.contains(&(owner.clone(), name.clone())),
        }
    }

    /// Whether dropping a value may use a borrow that it holds (6.8): only a type with its
    /// own `Drop` does.
    fn drop_uses(&self, ty: &Ty, open: &mut Vec<String>) -> bool {
        match ty {
            Ty::Tuple(ts) | Ty::Closure(ts) => ts.iter().any(|t| self.drop_uses(t, open)),
            Ty::Array(t) => self.drop_uses(t, open),
            Ty::Adt {
                name,
                regions,
                args,
            } => {
                let Some(adt) = self.items.adts.get(name) else {
                    return false;
                };
                if adt.has_drop {
                    return !regions.is_empty() || args.iter().any(has_region);
                }
                if open.contains(name) {
                    return false;
                }
                open.push(name.clone());
                let (types, tags) = (adt.type_args(args), adt.region_args(regions));
                let uses = adt
                    .fields
                    .iter()
                    .any(|(_, t)| self.drop_uses(&t.subst(&types, &tags), open));
                open.pop();
                uses
            }
            _ => false,
        }
    }
}

/// Whether region `from` must contain region `to`.
fn reaches(edges: &[(usize, usize)], from: usize, to: usize) -> bool {
    let mut seen = HashSet::from([from]);
    let mut work = vec![from];
    while let Some(r) = work.pop() {
        for &(a, b) in edges {
            if a == r && seen.insert(b) {
                work.push(b);
            }
        }
    }
    seen.contains(&to)
}

fn has_region(ty: &Ty) -> bool {
    !regions_of(ty).is_empty()
}

fn regions_of(ty: &Ty) -> Vec<Region> {
    let mut out = Vec::new();
    ty.map_regions(&mut |r| {
        out.push(r.clone());
        r.clone()
    });
    out
}

/// The regions of a type outside the function types in it, with the quantified ones.
fn all_regions(ty: &Ty) -> Vec<Region> {
    let mut out = Vec::new();
    ty.visit_regions(&mut |r| out.push(r.clone()));
    out
}

/// Infers the parameters that a type is invariant in: the ones behind a `&mut`, directly
/// or through another type.
fn invariant_params(items: &Items) -> HashMap<String, Vec<bool>> {
    let mut out: HashMap<String, Vec<bool>> = items
        .adts
        .iter()
        .map(|(n, a)| (n.clone(), vec![false; a.params.len()]))
        .collect();
    loop {
        let mut changed = false;
        for (name, adt) in &items.adts {
            let mut found = HashSet::new();
            for (_, t) in &adt.fields {
                invariant_uses(t, false, items, &out, &mut found);
            }
            let new: Vec<bool> = adt.params.iter().map(|(n, _)| found.contains(n)).collect();
            if out[name] != new {
                out.insert(name.clone(), new);
                changed = true;
            }
        }
        if !changed {
            return out;
        }
    }
}

fn invariant_uses(
    ty: &Ty,
    inside: bool,
    items: &Items,
    known: &HashMap<String, Vec<bool>>,
    out: &mut HashSet<String>,
) {
    let region = |r: &Region, inside: bool, out: &mut HashSet<String>| {
        if let (Region::Named(n), true) = (r, inside) {
            out.insert(n.clone());
        }
    };
    match ty {
        Ty::Param { name, .. } if inside => {
            out.insert(name.clone());
        }
        Ty::Ref {
            region: r,
            mutable,
            to,
        } => {
            region(r, inside, out);
            invariant_uses(to, inside || *mutable, items, known, out);
        }
        Ty::Tuple(ts) => ts
            .iter()
            .for_each(|t| invariant_uses(t, inside, items, known, out)),
        Ty::Array(t) | Ty::Slice(t) => invariant_uses(t, inside, items, known, out),
        Ty::Adt {
            name,
            regions,
            args,
        } => {
            let (Some(adt), Some(inv)) = (items.adts.get(name), known.get(name)) else {
                return;
            };
            let (mut regions, mut args) = (regions.iter(), args.iter());
            for ((_, is_region), inv) in adt.params.iter().zip(inv) {
                if *is_region {
                    if let Some(r) = regions.next() {
                        region(r, inside || *inv, out);
                    }
                } else if let Some(t) = args.next() {
                    invariant_uses(t, inside || *inv, items, known, out);
                }
            }
        }
        _ => {}
    }
}

/// Finds the inferred receivers that something in their body forces to be `mut self`.
fn writers(items: &Items, bodies: &[Body]) -> HashSet<(String, String)> {
    let mut out: HashSet<(String, String)> = HashSet::new();
    let mut calls: Vec<((String, String), (String, String))> = Vec::new();
    for body in bodies {
        let Some((owner, SelfMode::Inferred)) = &body.owner else {
            continue;
        };
        let me = (owner.clone(), body.name.clone());
        let through_self = |p: &Place| {
            body.locals[p.local].name.as_deref() == Some("self")
                && !crosses(items, body, p, p.proj.len(), false)
                && !p.proj.is_empty()
        };
        for stmt in body.blocks.iter().flat_map(|b| &b.stmts) {
            let StmtKind::Assign(to, rv) = &stmt.kind else {
                continue;
            };
            if through_self(to) {
                out.insert(me.clone());
            }
            match rv {
                Rvalue::Borrow(Access::Mut, p) if through_self(p) => {
                    out.insert(me.clone());
                }
                Rvalue::Borrow(Access::Receiver(o, n), p) if through_self(p) => {
                    calls.push((me.clone(), (o.clone(), n.clone())));
                }
                _ => {}
            }
        }
    }
    loop {
        let before = out.len();
        for (caller, callee) in &calls {
            if out.contains(callee) {
                out.insert(caller.clone());
            }
        }
        if out.len() == before {
            return out;
        }
    }
}

/// Whether the steps of a place after the first `from` go through a reference. With
/// `any` false, only a shared one counts.
fn crosses(items: &Items, body: &Body, place: &Place, upto: usize, any: bool) -> bool {
    crosses_after(items, body, place, 0, upto, any)
}

fn crosses_after(
    items: &Items,
    body: &Body,
    place: &Place,
    from: usize,
    upto: usize,
    any: bool,
) -> bool {
    let mut ty = body.locals[place.local].ty.clone();
    for (i, step) in place.proj[..upto].iter().enumerate() {
        if i >= from
            && *step == Proj::Deref
            && let Ty::Ref { mutable, .. } = ty
            && (any || !mutable)
        {
            return true;
        }
        ty = project(items, ty, std::slice::from_ref(step));
    }
    false
}

/// A borrow that the body makes.
#[derive(Clone)]
struct Loan {
    place: Place,
    /// The place without what follows an index: an index borrows the whole value.
    whole: Place,
    mutable: bool,
    region: usize,
    at: Point,
    span: Span,
}

/// How a statement uses a place.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    Read,
    Move,
    /// `&mut x`, written.
    BorrowMut,
    /// The receiver of a method that writes.
    Receiver,
    Assign,
    End,
}

struct Solver<'a> {
    rules: &'a Rules<'a>,
    body: Body,
    text: &'a str,
    ended_moved: &'a HashSet<Point>,
    first_point: Vec<usize>,
    points: usize,
    /// The regions of the signature. The first ones numbered, `static` before all.
    free: Vec<Region>,
    regions: usize,
    /// `(a, b)`: region `a` contains region `b`.
    edges: Vec<(usize, usize)>,
    /// The edges that come from making a function meet a signature, with the error to give
    /// when a borrow must last for `static` only because of them (6.8).
    equalities: Vec<(Range<usize>, Diagnostic)>,
    /// The points of each region, and after them one mark for each region of the
    /// signature that it must outlive.
    values: Vec<Bits>,
    loans: Vec<Loan>,
    /// The locals in use on entry to each point.
    live: Vec<Bits>,
    diags: Vec<Diagnostic>,
    /// The span of the statement being related, for a requirement error.
    at: Span,
}

impl Solver<'_> {
    fn point(&self, at: Point) -> usize {
        self.first_point[at.0] + at.1
    }

    // ---- regions of the types ----

    /// Gives every reference in the types of the locals its own region.
    fn number(&mut self) {
        for b in &self.body.blocks {
            self.first_point.push(self.points);
            // The end of a block is a point of its own.
            self.points += b.stmts.len() + 1;
        }
        let mut free = std::mem::take(&mut self.free);
        for l in &self.body.locals {
            for r in regions_of(&l.ty) {
                if matches!(r, Region::Named(_)) && !free.contains(&r) {
                    free.push(r);
                }
            }
        }
        self.regions = free.len();
        self.free = free;
        for i in 0..self.body.locals.len() {
            let ty = self.body.locals[i].ty.clone();
            self.body.locals[i].ty = self.fresh(&ty);
        }
    }

    fn fresh(&mut self, ty: &Ty) -> Ty {
        let free = &self.free;
        let next = &mut self.regions;
        ty.map_regions(&mut |r| match r {
            Region::Var(_) => r.clone(),
            Region::Erased => {
                *next += 1;
                Region::Var(*next - 1)
            }
            named => match free.iter().position(|f| f == named) {
                Some(i) => Region::Var(i),
                None => {
                    *next += 1;
                    Region::Var(*next - 1)
                }
            },
        })
    }

    fn ty(&self, place: &Place) -> Ty {
        self.body.place_ty(self.rules.items, place)
    }

    // ---- relations ----

    fn outlives(&mut self, a: &Region, b: &Region) {
        // The type of a field may name `static`, which is the first region of every body.
        let number = |r: &Region| match r {
            Region::Var(v) => Some(*v),
            Region::Static => Some(0),
            _ => None,
        };
        if let (Some(a), Some(b)) = (number(a), number(b))
            && a != b
        {
            self.edges.push((a, b));
        }
    }

    /// A value of type `from` goes to a place of type `to`.
    fn flow(&mut self, from: &Ty, to: &Ty, exact: bool) {
        match (from, to) {
            (
                Ty::Ref {
                    region: a, to: x, ..
                },
                Ty::Ref {
                    region: b,
                    mutable,
                    to: y,
                },
            ) => {
                self.outlives(a, b);
                if exact {
                    self.outlives(b, a);
                }
                self.flow(x, y, exact || *mutable);
            }
            (_, Ty::Dyn(region)) => {
                // What stands behind a `dyn` lives at least as long as its region says.
                for r in regions_of(from) {
                    self.outlives(&r, region);
                    if exact && matches!(from, Ty::Dyn(_)) {
                        self.outlives(region, &r);
                    }
                }
            }
            (Ty::Tuple(xs), Ty::Tuple(ys)) | (Ty::Closure(xs), Ty::Closure(ys)) => {
                for (x, y) in xs.iter().zip(ys) {
                    self.flow(x, y, exact);
                }
            }
            (Ty::Array(x), Ty::Array(y)) | (Ty::Slice(x), Ty::Slice(y)) => self.flow(x, y, exact),
            (
                Ty::Adt {
                    name,
                    regions: ra,
                    args: xs,
                },
                Ty::Adt {
                    name: other,
                    regions: rb,
                    args: ys,
                },
            ) if name == other => {
                let rules = self.rules;
                let adt = &rules.items.adts[name];
                let (mut r, mut t) = (ra.iter().zip(rb), xs.iter().zip(ys));
                for ((_, is_region), inv) in adt.params.iter().zip(&rules.invariant[name]) {
                    let exact = exact || *inv;
                    if *is_region {
                        if let Some((a, b)) = r.next() {
                            self.outlives(a, b);
                            if exact {
                                self.outlives(b, a);
                            }
                        }
                    } else if let Some((x, y)) = t.next() {
                        self.flow(x, y, exact);
                    }
                }
            }
            (Ty::Fn { .. }, Ty::Fn { .. }) => {
                self.meets(from, to);
            }
            _ => {}
        }
    }

    /// Whether a function of type `given` stands where `asked` is needed: the signatures
    /// are equal for some choice of the regions that `given` quantifies (6.8).
    fn meets(&mut self, given: &Ty, asked: &Ty) -> bool {
        let (
            Ty::Fn {
                params: a, ret: x, ..
            },
            Ty::Fn {
                params: b, ret: y, ..
            },
        ) = (given, asked)
        else {
            return true;
        };
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let mut inputs = 0;
        for (a, b) in a.iter().zip(b).chain([(&**x, &**y)]) {
            let (l, r) = (all_regions(a), all_regions(b));
            if l.len() != r.len() {
                return true;
            }
            inputs = left.len();
            left.extend(l);
            right.extend(r);
        }
        let first = self.edges.len();
        let mut chosen: HashMap<usize, Region> = HashMap::new();
        let mut ok = true;
        // Whether the function gives a longer result than asked and is equal in the rest. A
        // closure around it then has the signature asked for.
        let mut wraps = true;
        for (i, (l, r)) in left.into_iter().zip(right).enumerate() {
            let l = match l {
                Region::Bound(i) => chosen.entry(i).or_insert_with(|| r.clone()).clone(),
                l => l,
            };
            let longer = i >= inputs
                && match l {
                    Region::Static => true,
                    Region::Var(v) => reaches(&self.edges, v, 0),
                    _ => false,
                };
            wraps &= l == r || longer;
            match (&l, &r) {
                (Region::Bound(_), _) | (_, Region::Bound(_)) => ok &= l == r,
                _ => {
                    self.outlives(&l, &r);
                    self.outlives(&r, &l);
                }
            }
        }
        // The same signature on both sides is a value that moves, not a conversion.
        let text = |t: &Ty| match t {
            Ty::Fn { info, .. } => info.text.clone(),
            _ => None,
        };
        let converts = text(given).is_none() || text(given) != text(asked);
        let error = self.requirement_error(given, asked, wraps);
        if !ok {
            // One error per conversion, even if the value flows more than once.
            if self.diags.iter().all(|d| d.span != self.at) {
                self.diags.push(error);
            }
        } else if converts && self.edges.len() > first {
            self.equalities.push((first..self.edges.len(), error));
        }
        ok
    }

    /// The error when a function does not meet a function pointer type or an `Fn`
    /// requirement: it names both signatures as the program writes them (6.8).
    fn requirement_error(&self, given: &Ty, asked: &Ty, wraps: bool) -> Diagnostic {
        let info = |t: &Ty| match t {
            Ty::Fn { info, params, .. } => (info.clone(), params.len()),
            _ => (Written::default(), 0),
        };
        let ((g, count), (a, _)) = (info(given), info(asked));
        let who = g.name.as_ref().map(|n| format!("`{n}`"));
        let who = who.unwrap_or_else(|| "this function".to_string());
        // A type that the text cannot show changes the words, never the verdict.
        let message = match (g.text, a.text) {
            (Some(g), Some(a)) => format!("{who} is `{g}`, but `{a}` is needed here"),
            _ => format!("{who} does not have the signature that is needed here"),
        };
        let help = match g.name {
            Some(f) if wraps && count <= 26 => {
                let names: Vec<String> = ('a'..='z').take(count).map(String::from).collect();
                let names = names.join(", ");
                format!("wrap it: `fn({names}) {{ {f}({names}) }}`")
            }
            _ => "pass a function with that signature".to_string(),
        };
        Diagnostic::error(self.at, message).with_help(help)
    }

    /// The error for a region that must last for `static` only because a function had to
    /// meet a signature. `None` when something else asks for it too.
    fn forced_static(&self, region: usize) -> Option<Diagnostic> {
        if self.equalities.is_empty() || !self.values[region].has(self.points) {
            return None;
        }
        let without = |skip: &dyn Fn(usize) -> bool| {
            let edges = self.edges.iter().enumerate();
            let edges = edges.filter(|(i, _)| !skip(*i)).map(|(_, e)| *e);
            reaches(&edges.collect::<Vec<_>>(), region, 0)
        };
        if without(&|i| self.equalities.iter().any(|(r, _)| r.contains(&i))) {
            return None;
        }
        // The last one whose edges it needs is the closest to the error.
        let mut found = self.equalities.iter().rev();
        let one = found.find(|(r, _)| !without(&|i| r.contains(&i)));
        one.or(self.equalities.first()).map(|(_, d)| d.clone())
    }

    /// Relates a call through a value. The regions that its type quantifies are new.
    fn call_value(&mut self, sig: Option<&Ty>, args: &[Operand], to: &Ty) {
        let held = match (sig, args.first()) {
            (Some(s), _) => self.fresh(s),
            (None, Some(Operand::Copy(p))) => self.ty(p),
            _ => return,
        };
        let Ty::Fn { params, ret, .. } = held else {
            return;
        };
        let mut chosen: HashMap<usize, Region> = HashMap::new();
        let next = &mut self.regions;
        let mut open = |t: &Ty| {
            t.open(&mut |i| {
                chosen
                    .entry(i)
                    .or_insert_with(|| {
                        *next += 1;
                        Region::Var(*next - 1)
                    })
                    .clone()
            })
        };
        let params: Vec<Ty> = params.iter().map(&mut open).collect();
        let ret = open(&ret);
        for (op, param) in args[1..].iter().zip(&params) {
            self.operand_flow(op, param);
        }
        self.flow(&ret, to, false);
    }

    fn operand_flow(&mut self, op: &Operand, to: &Ty) {
        if let Operand::Value(p) | Operand::Copy(p) = op {
            let from = self.ty(p);
            self.flow(&from, to, false);
        }
    }

    fn relate(&mut self) {
        let blocks = self.body.blocks.clone();
        for (b, block) in blocks.iter().enumerate() {
            for (i, stmt) in block.stmts.iter().enumerate() {
                let StmtKind::Assign(to, rv) = &stmt.kind else {
                    continue;
                };
                self.at = stmt.span;
                let to_ty = self.ty(to);
                match rv {
                    Rvalue::Use(op) => self.operand_flow(op, &to_ty),
                    Rvalue::Borrow(access, place) => {
                        self.borrow(access, place, &to_ty, (b, i), stmt.span);
                    }
                    Rvalue::Make(parts) => {
                        for (step, op) in parts {
                            let part = project(
                                self.rules.items,
                                to_ty.clone(),
                                std::slice::from_ref(step),
                            );
                            self.operand_flow(op, &part);
                        }
                    }
                    Rvalue::Next(iter) => {
                        let item = next_item(&self.body.locals[*iter].ty);
                        self.flow(&item, &to_ty, false);
                    }
                    Rvalue::Call { sig, types, args } => self.call(sig, types, args, &to_ty),
                    Rvalue::CallValue { sig, args } => {
                        self.call_value(sig.as_ref(), args, &to_ty);
                    }
                    Rvalue::Function(ty) => {
                        let ty = self.instantiate(ty, &HashMap::new(), &mut HashMap::new());
                        self.flow(&ty, &to_ty, false);
                    }
                    Rvalue::Other(_) => {}
                }
            }
        }
    }

    fn borrow(&mut self, access: &Access, place: &Place, to: &Ty, at: Point, span: Span) {
        let Ty::Ref {
            region: Region::Var(region),
            to: target,
            ..
        } = to
        else {
            return;
        };
        let mutable = self.rules.needs_mut(access);
        let from = self.ty(place);
        self.flow(&from, target, mutable);
        // The result lasts no longer than the references on its path (6.8), up to the
        // first shared one from the inside out.
        for i in (0..place.proj.len()).rev() {
            if place.proj[i] != Proj::Deref {
                continue;
            }
            let base = Place {
                local: place.local,
                proj: place.proj[..i].to_vec(),
            };
            if let Ty::Ref {
                region: outer,
                mutable,
                ..
            } = self.ty(&base)
            {
                self.outlives(&outer, &Region::Var(*region));
                if !mutable {
                    // What a shared reference refers to cannot change, so the borrow needs
                    // no check of its own.
                    return;
                }
            }
        }
        self.loans.push(Loan {
            place: place.clone(),
            whole: whole(place),
            mutable,
            region: *region,
            at,
            span,
        });
    }

    /// Relates the arguments and the result of a call through its signature, with new
    /// regions for the ones it declares.
    fn call(&mut self, sig: &Sig, types: &[Ty], args: &[Operand], to: &Ty) {
        let mut tags = HashMap::new();
        let types: HashMap<String, Ty> = sig
            .type_params
            .iter()
            .cloned()
            .zip(types.iter().map(|t| self.fresh(t)))
            .collect();
        let mut params = Vec::new();
        if let Some((mode, self_ty)) = &sig.receiver {
            let writes = self.writes(sig);
            params.push(match mode {
                SelfMode::Take => self_ty.clone(),
                _ => Ty::reference(Region::Named("self".to_string()), writes, self_ty.clone()),
            });
        }
        params.extend(sig.params.iter().cloned());
        for (op, param) in args.iter().zip(&params) {
            let param = self.instantiate(param, &types, &mut tags);
            self.operand_flow(op, &param);
        }
        for (p, asked) in &sig.fn_reqs {
            let asked = self.instantiate(asked, &types, &mut tags);
            if let Some(given) = types.get(p) {
                self.meets(&given.clone(), &asked);
            }
        }
        let ret = self.instantiate(&sig.ret, &types, &mut tags);
        self.flow(&ret, to, false);
    }

    fn instantiate(
        &mut self,
        ty: &Ty,
        types: &HashMap<String, Ty>,
        tags: &mut HashMap<String, Region>,
    ) -> Ty {
        let next = &mut self.regions;
        let tagged = ty.map_regions(&mut |r| match r {
            Region::Static => Region::Var(0),
            Region::Named(n) => tags
                .entry(n.clone())
                .or_insert_with(|| {
                    *next += 1;
                    Region::Var(*next - 1)
                })
                .clone(),
            _ => {
                *next += 1;
                Region::Var(*next - 1)
            }
        });
        tagged.subst(types, &HashMap::new())
    }

    // ---- where each region lasts ----

    /// Finds the locals that a later statement may use, walking backwards.
    fn liveness(&mut self) {
        let n = self.body.locals.len();
        self.live = vec![Bits::new(n); self.points];
        let drops: Vec<bool> = self
            .body
            .locals
            .iter()
            .map(|l| self.rules.drop_uses(&l.ty, &mut Vec::new()))
            .collect();
        let mut changed = true;
        while changed {
            changed = false;
            for b in (0..self.body.blocks.len()).rev() {
                let block = &self.body.blocks[b];
                let mut now = Bits::new(n);
                for &next in &block.next {
                    now.add_all(&self.live[self.first_point[next]]);
                }
                let last = self.first_point[b] + block.stmts.len();
                changed |= self.live[last].add_all(&now);
                for (i, stmt) in block.stmts.iter().enumerate().rev() {
                    if let StmtKind::Assign(to, _) = &stmt.kind
                        && to.proj.is_empty()
                    {
                        now.remove(to.local);
                    }
                    if let StmtKind::End(l) = stmt.kind {
                        now.remove(l);
                        if drops[l] && !self.ended_moved.contains(&(b, i)) {
                            now.add(l);
                        }
                    }
                    for l in used_locals(stmt) {
                        now.add(l);
                    }
                    let p = self.first_point[b] + i;
                    changed |= self.live[p].add_all(&now);
                }
            }
        }
    }

    fn solve(&mut self) {
        let size = self.points + self.free.len();
        self.values = vec![Bits::new(size); self.regions];
        for f in 0..self.free.len() {
            for p in 0..self.points {
                self.values[f].add(p);
            }
            self.values[f].add(self.points + f);
        }
        for (id, local) in self.body.locals.iter().enumerate() {
            for r in regions_of(&local.ty) {
                let Region::Var(r) = r else { continue };
                for p in 0..self.points {
                    if self.live[p].has(id) {
                        self.values[r].add(p);
                    }
                }
            }
        }
        // Every region takes in the regions it contains.
        let mut into: Vec<Vec<usize>> = vec![Vec::new(); self.regions];
        for &(a, b) in &self.edges {
            into[b].push(a);
        }
        let mut work: VecDeque<usize> = (0..self.regions).collect();
        while let Some(b) = work.pop_front() {
            let value = self.values[b].clone();
            for &a in &into[b] {
                if self.values[a].add_all(&value) && !work.contains(&a) {
                    work.push_back(a);
                }
            }
        }
    }

    // ---- conflicts ----

    /// Walks the body with the borrows in force, and checks each use against them.
    fn conflicts(&mut self) {
        let n = self.loans.len();
        if n == 0 {
            return;
        }
        let blocks = self.body.blocks.clone();
        let mut entry: Vec<Option<Bits>> = vec![None; blocks.len()];
        entry[0] = Some(Bits::new(n));
        let mut work = vec![0];
        while let Some(b) = work.pop() {
            let mut state = entry[b].clone().expect("a block in the list was reached");
            self.run(b, &blocks[b].stmts, &mut state, None);
            for &next in &blocks[b].next {
                let new = entry[next].is_none();
                let old = entry[next].get_or_insert_with(|| Bits::new(n));
                if (old.add_all(&state) || new) && !work.contains(&next) {
                    work.push(next);
                }
            }
        }
        let mut reported = HashSet::new();
        for (b, state) in entry.into_iter().enumerate() {
            if let Some(mut state) = state {
                self.run(b, &blocks[b].stmts, &mut state, Some(&mut reported));
            }
        }
    }

    fn run(
        &mut self,
        b: usize,
        stmts: &[Stmt],
        state: &mut Bits,
        mut report: Option<&mut HashSet<usize>>,
    ) {
        for i in 0..=stmts.len() {
            let p = self.first_point[b] + i;
            // A borrow ends where its region does.
            for l in 0..self.loans.len() {
                if state.has(l) && !self.values[self.loans[l].region].has(p) {
                    state.remove(l);
                }
            }
            let Some(stmt) = stmts.get(i) else { return };
            if let Some(reported) = report.as_deref_mut() {
                for (place, how) in self.uses(stmt) {
                    for l in 0..self.loans.len() {
                        // The operands are read before the assignment, so a borrow that
                        // they use last is already over.
                        let over =
                            how == Use::Assign && !self.values[self.loans[l].region].has(p + 1);
                        if state.has(l)
                            && !over
                            && !reported.contains(&l)
                            && self.conflict(&self.loans[l], &place, how)
                        {
                            reported.insert(l);
                            let d = self.describe(l, &place, how, (b, i), stmt);
                            self.diags.push(d);
                        }
                    }
                }
            }
            if let StmtKind::Assign(to, _) = &stmt.kind {
                // A reference that gets a new value no longer leads to what was borrowed
                // through the old one (6.2).
                for l in 0..self.loans.len() {
                    if state.has(l) && self.through_reference(to, &self.loans[l].place) {
                        state.remove(l);
                    }
                }
            }
            for (l, loan) in self.loans.iter().enumerate() {
                if loan.at == (b, i) {
                    state.add(l);
                }
            }
        }
    }

    /// Whether `inner` is reached from `outer` through a reference.
    fn through_reference(&self, outer: &Place, inner: &Place) -> bool {
        outer.is_prefix_of(inner)
            && crosses_after(
                self.rules.items,
                &self.body,
                inner,
                outer.proj.len(),
                inner.proj.len(),
                true,
            )
    }

    /// The places that a statement uses, in order.
    fn uses(&self, stmt: &Stmt) -> Vec<(Place, Use)> {
        let mut out = Vec::new();
        for op in operands(&stmt.kind) {
            match op {
                Operand::Value(p) => {
                    let moves = self.rules.items.is_copy(&self.ty(p)) == Some(false);
                    out.push((p.clone(), if moves { Use::Move } else { Use::Read }));
                }
                Operand::Copy(p) => out.push((p.clone(), Use::Read)),
                Operand::Const | Operand::Peek(_) => {}
            }
        }
        match &stmt.kind {
            StmtKind::Assign(to, rv) => {
                if let Rvalue::Borrow(access, p) = rv {
                    let how = match access {
                        a if !self.rules.needs_mut(a) => Use::Read,
                        Access::Mut if self.text[stmt.span.lo..].starts_with('&') => Use::BorrowMut,
                        _ => Use::Receiver,
                    };
                    out.push((p.clone(), how));
                }
                out.push((to.clone(), Use::Assign));
            }
            StmtKind::Read(p) | StmtKind::Test(p) => out.push((p.clone(), Use::Read)),
            StmtKind::End(l) => out.push((Place::local(*l), Use::End)),
            StmtKind::Peek(_) | StmtKind::Nop => {}
        }
        out
    }

    fn conflict(&self, loan: &Loan, place: &Place, how: Use) -> bool {
        if how == Use::Read && !loan.mutable {
            return false;
        }
        let used = whole(place);
        if !used.is_prefix_of(&loan.whole) && !loan.whole.is_prefix_of(&used) {
            return false;
        }
        // Changing or ending a reference leaves what it refers to alone.
        !(matches!(how, Use::Assign | Use::End) && self.through_reference(place, &loan.place))
    }

    // ---- messages ----

    fn describe(&self, l: usize, place: &Place, how: Use, at: Point, stmt: &Stmt) -> Diagnostic {
        let loan = &self.loans[l];
        let span = stmt.span;
        if let Some(d) = self.forced_static(loan.region) {
            return d;
        }
        // The receiver of a method that writes is only held until its arguments have run.
        let how = match self.call_from(at) {
            Some((sig, _)) if how == Use::Read && self.writes(sig) => Use::Receiver,
            _ => how,
        };
        let mut name = self.body.written(&whole(place));
        if !self.text[span.lo..]
            .trim_start_matches('&')
            .starts_with('*')
        {
            // The dereference was automatic.
            name = name.trim_start_matches('*').to_string();
        }
        let holder = self.holder(l, at);
        let held = holder.map(|h| &self.body.locals[h]);
        let line = |s: Span| line_col(self.text, s.lo).0;

        if how == Use::End {
            return self.ended(loan, place.local, holder, at, span);
        }
        if let Some(h) = held
            && h.kind == LocalKind::Held
        {
            return self.reserved(loan, h.span, h.name.as_deref(), &name, how, at, span);
        }
        if holder.is_none() {
            return Diagnostic::error(
                span,
                format!("`{name}` is {} while the result still borrows it", verb(how)),
            )
            .with_help(format!(
                "the borrow on line {} is returned on some path, so it lasts until the end; look for the value again where it is returned",
                line(loan.span)
            ));
        }
        let holder_name = held
            .filter(|h| h.kind != LocalKind::Temp)
            .and_then(|h| h.name.clone());
        let later = holder.and_then(|h| self.next_use(h, at));
        let Some(who) = holder_name else {
            // The borrow is held by a value without a name: the list of a `for`, or an
            // argument that was evaluated before.
            let in_loop = holder.is_some_and(|h| self.is_loop_source(h));
            if in_loop {
                return Diagnostic::error(
                    span,
                    format!(
                        "`{name}` is {} while the `for` on line {} still borrows it",
                        verb(how),
                        line(loan.span)
                    ),
                )
                .with_help("collect the changes in another list, and make them after the loop");
            }
            let call = self.call_from(at);
            let whole_use = call.map_or(span, |(_, s)| s);
            // Taking the value out first helps only when it holds no borrow itself.
            let still_borrows = match call {
                Some((sig, _)) => has_region(&sig.ret),
                None => matches!(stmt.kind, StmtKind::Assign(_, Rvalue::Borrow(..))),
            };
            let what = &self.text[whole_use.lo..whole_use.hi];
            let kind = if loan.mutable { " with `&mut`" } else { "" };
            return Diagnostic::error(
                span,
                format!(
                    "`{}` is borrowed{kind} before `{what}` is evaluated",
                    self.body.written(&loan.whole)
                ),
            )
            .with_help(if still_borrows {
                format!("copy or clone what you need from `{what}` first, or change one at a time")
            } else {
                format!("`let value = {what};` on the line before")
            });
        };
        let again = match later {
            Some(s) => format!("`{who}` is used again on line {}", line(s)),
            None => format!("`{who}` is still in use"),
        };
        match how {
            Use::BorrowMut if loan.mutable => Diagnostic::error(
                span,
                format!("`{name}` is borrowed with `&mut` twice, and {again}"),
            )
            .with_help(format!("finish with `{who}` before this line")),
            Use::Read => Diagnostic::error(
                span,
                format!("`{name}` is used while `{who}` still borrows it with `&mut`"),
            )
            .with_help(format!("{again}; use `{name}` before `{who}` or after it")),
            Use::Move => Diagnostic::error(
                span,
                format!("`{name}` is moved while `{who}` still borrows it"),
            )
            .with_help(format!(
                "{again}; use `{who}` before the move, or clone what you need"
            )),
            _ => Diagnostic::error(
                span,
                format!("`{name}` is {} while `{who}` still borrows it", verb(how)),
            )
            .with_help(format!(
                "{again}; finish with `{who}` before this line, or clone what you need"
            )),
        }
    }

    /// A use that a reservation forbids (6.2, order of evaluation).
    #[allow(clippy::too_many_arguments)]
    fn reserved(
        &self,
        _loan: &Loan,
        held: Span,
        method: Option<&str>,
        name: &str,
        how: Use,
        at: Point,
        span: Span,
    ) -> Diagnostic {
        let place = &self.text[held.lo..held.hi];
        let actor = match (how, self.receiver_of(at)) {
            (Use::Receiver, Some(m)) => format!("`{m}`"),
            _ if method.is_some() => "the argument".to_string(),
            _ => "it".to_string(),
        };
        let does = match how {
            Use::BorrowMut | Use::Receiver => format!("borrows `{name}` with `&mut`"),
            Use::Move => format!("moves `{name}`"),
            _ => format!("changes `{name}`"),
        };
        let message = match method {
            Some(m) => {
                format!("`{place}` is reserved as the receiver of `{m}`, and {actor} {does}")
            }
            None => format!("`{place}` is reserved while the right side runs, and {actor} {does}"),
        };
        Diagnostic::error(span, message)
            .with_help("compute that part into a `let` on the line before")
    }

    /// A value that is destroyed while a borrow of it is still in use.
    fn ended(
        &self,
        loan: &Loan,
        local: LocalId,
        holder: Option<LocalId>,
        at: Point,
        span: Span,
    ) -> Diagnostic {
        let ended = &self.body.locals[local];
        let who = holder.and_then(|h| {
            let l = &self.body.locals[h];
            (l.kind != LocalKind::Temp)
                .then(|| l.name.clone())
                .flatten()
        });
        if let Some(d) = self.escaping_closure(loan, ended.name.as_deref()) {
            return d;
        }
        if self.values[loan.region].has(self.points)
            && let Some(d) = self.promised_static(loan, ended.name.as_deref())
        {
            return d;
        }
        let returned = holder.is_none() || holder == Some(RESULT);
        let subject = match (&who, returned) {
            (_, true) => "the result".to_string(),
            (Some(n), _) => format!("`{n}`"),
            (None, _) => "a later use".to_string(),
        };
        if ended.kind == LocalKind::Temp {
            let what = ended.ty.written().unwrap_or_else(|| "value".to_string());
            let source = &self.text[ended.span.lo..ended.span.hi];
            return Diagnostic::error(
                loan.span,
                format!(
                    "the {what} is a temporary destroyed at the end of the statement, and {subject} still borrows it"
                ),
            )
            .with_help(format!("`let tmp = {source};` first, and borrow `tmp`"));
        }
        let name = ended.name.clone().unwrap_or_else(|| "a value".to_string());
        if returned {
            return Diagnostic::error(
                loan.span,
                format!(
                    "`{name}` is destroyed when `{}` returns, and the result still borrows it",
                    self.body.name
                ),
            )
            .with_help("return an owned value");
        }
        // The later use may be the drop of the holder itself.
        if let (Some(h), Some(n)) = (holder, &who)
            && self.next_use(h, at).is_none()
        {
            let field = self.dropped_borrow(&self.body.locals[h].ty);
            let uses = field.map_or("it".to_string(), |f| format!("`{f}`"));
            return Diagnostic::error(
                loan.span,
                format!("`{name}` is destroyed before `{n}`, and the drop of `{n}` uses {uses}"),
            )
            .with_help(format!("declare `{name}` before `{n}`"));
        }
        Diagnostic::error(
            loan.span,
            format!(
                "`{name}` is destroyed at the end of its block on line {}, and {subject} still borrows it",
                line_col(self.text, span.lo).0
            ),
        )
        .with_help(format!("declare `{name}` outside the block, or clone what you need"))
    }

    /// The first field that asks for `static` and gets this borrow.
    fn static_field(&self, loan: &Loan) -> Option<&str> {
        let reached = self.reached(loan.region);
        let gets_it = |op: &Operand| {
            let (Operand::Copy(p) | Operand::Value(p)) = op else {
                return false;
            };
            regions_of(&self.ty(p))
                .iter()
                .any(|r| matches!(r, Region::Var(v) if reached.contains(v)))
        };
        let mut stmts = self.body.blocks.iter().flat_map(|b| &b.stmts);
        stmts.find_map(|s| {
            let StmtKind::Assign(to, Rvalue::Make(parts)) = &s.kind else {
                return None;
            };
            parts.iter().find_map(|(step, op)| {
                let part = project(self.rules.items, self.ty(to), std::slice::from_ref(step));
                match step {
                    Proj::Field(f)
                        if gets_it(op) && regions_of(&part).contains(&Region::Static) =>
                    {
                        Some(f.as_str())
                    }
                    _ => None,
                }
            })
        })
    }

    /// A closure that borrows a variable and outlives it (6.2).
    fn escaping_closure(&self, loan: &Loan, source: Option<&str>) -> Option<Diagnostic> {
        let StmtKind::Assign(to, _) = &self.body.blocks[loan.at.0].stmts[loan.at.1].kind else {
            return None;
        };
        if self.body.locals[to.local].kind != LocalKind::Capture {
            return None;
        }
        let source = source?;
        let field = self.static_field(loan);
        let is_static = self.values[loan.region].has(self.points);
        let message = match field {
            Some(f) if is_static => {
                format!("the closure borrows `{source}` and `{f}` is `static`")
            }
            _ if is_static => {
                format!("the closure borrows `{source}`, and the box outlives `{source}`")
            }
            _ => format!("the closure borrows `{source}` and outlives it"),
        };
        Some(Diagnostic::error(loan.span, message).with_help("`move fn` or `copy fn`"))
    }

    /// A borrow that goes into a variable whose written type asks for `static`.
    fn promised_static(&self, loan: &Loan, source: Option<&str>) -> Option<Diagnostic> {
        let source = source?;
        if let Some(field) = self.static_field(loan) {
            return Some(
                Diagnostic::error(
                    loan.span,
                    format!(
                        "`{field}` promises `static` references, but a reference to `{source}` goes into it"
                    ),
                )
                .with_help("give the field an owned type"),
            );
        }
        let holder =
            self.body.locals.iter().find(|l| {
                l.kind == LocalKind::Let && regions_of(&l.ty).contains(&Region::Var(0))
            })?;
        let holder = holder.name.as_deref()?;
        let stmts = &self.body.blocks[loan.at.0].stmts[loan.at.1..];
        let call = stmts.iter().find_map(|s| match &s.kind {
            StmtKind::Assign(_, Rvalue::Call { sig, args, .. }) if args.len() > 1 => Some(format!(
                "`{}` could store a reference to `{source}` in it",
                sig.name
            )),
            _ => None,
        });
        let how = call.unwrap_or_else(|| format!("a reference to `{source}` goes into it"));
        Some(
            Diagnostic::error(
                loan.span,
                format!("`{holder}` promises `static` references, but {how}"),
            )
            .with_help(format!(
                "write the type of `{holder}` without `static` and the region is inferred"
            )),
        )
    }

    /// The field with a borrow in a type that has `Drop`.
    fn dropped_borrow(&self, ty: &Ty) -> Option<String> {
        let Ty::Adt { name, .. } = ty else {
            return None;
        };
        let adt = self.rules.items.adts.get(name)?;
        let (field, _) = adt.fields.iter().find(|(_, t)| has_region(t))?;
        adt.has_drop.then(|| field.clone())
    }

    /// The regions that a borrow flowed into.
    fn reached(&self, start: usize) -> HashSet<usize> {
        let mut reached = HashSet::from([start]);
        let mut work = vec![start];
        while let Some(a) = work.pop() {
            // A region of the signature is where the borrow leaves the body.
            if a < self.free.len() {
                continue;
            }
            for &(from, to) in &self.edges {
                if from == a && reached.insert(to) {
                    work.push(to);
                }
            }
        }
        reached
    }

    /// The local in use after a point that keeps a borrow alive: one with a name first.
    fn holder(&self, l: usize, at: Point) -> Option<LocalId> {
        let reached = self.reached(self.loans[l].region);
        let p = self.point(at);
        let holds = |id: &usize| {
            regions_of(&self.body.locals[*id].ty)
                .iter()
                .any(|r| matches!(r, Region::Var(v) if reached.contains(v)))
        };
        // Live after the statement, or used by it.
        let after = if at.1 < self.body.blocks[at.0].stmts.len() {
            p + 1
        } else {
            p
        };
        let source = self.loans[l].place.local;
        let live: Vec<usize> = (0..self.body.locals.len())
            .filter(|id| *id != source)
            .filter(|id| self.live[after].has(*id) || self.live[p].has(*id))
            .filter(holds)
            .collect();
        let named = |id: &&usize| {
            !matches!(
                self.body.locals[**id].kind,
                LocalKind::Temp | LocalKind::Capture
            )
        };
        live.iter().find(named).or(live.first()).copied()
    }

    /// Where a local is used next, its drop left out.
    fn next_use(&self, local: LocalId, at: Point) -> Option<Span> {
        let mut seen = HashSet::new();
        let mut work = VecDeque::from([(at.0, at.1 + 1)]);
        while let Some((b, from)) = work.pop_front() {
            let block = &self.body.blocks[b];
            let stmts = block.stmts.iter().skip(from);
            if let Some(s) = stmts.into_iter().find(|s| used_locals(s).contains(&local)) {
                return Some(s.span);
            }
            work.extend(
                block
                    .next
                    .iter()
                    .filter(|n| seen.insert(**n))
                    .map(|n| (*n, 0)),
            );
        }
        None
    }

    fn is_loop_source(&self, local: LocalId) -> bool {
        let mut stmts = self.body.blocks.iter().flat_map(|b| &b.stmts);
        stmts.any(|s| matches!(&s.kind, StmtKind::Assign(_, Rvalue::Next(l)) if *l == local))
    }

    /// The call whose receiver is borrowed at a point.
    fn call_from(&self, at: Point) -> Option<(&Sig, Span)> {
        let stmts = &self.body.blocks[at.0].stmts;
        let StmtKind::Assign(to, Rvalue::Borrow(..)) = &stmts[at.1].kind else {
            return None;
        };
        // A place held for a method has the name of the method, and its call starts where
        // the place does.
        let held = &self.body.locals[to.local];
        let start = stmts[at.1].span.lo;
        stmts[at.1..].iter().find_map(|s| match &s.kind {
            StmtKind::Assign(_, Rvalue::Call { sig, args, .. })
                if args.first() == Some(&Operand::Value(to.clone()))
                    || held.name.as_ref() == Some(&sig.name) && s.span.lo == start =>
            {
                Some((&**sig, s.span))
            }
            _ => None,
        })
    }

    fn writes(&self, sig: &Sig) -> bool {
        match (&sig.receiver, &sig.owner) {
            (Some((SelfMode::Write, _)), _) => true,
            (Some((SelfMode::Inferred, _)), Some(owner)) => {
                let key = (owner.clone(), sig.name.clone());
                self.rules.writers.contains(&key)
            }
            _ => false,
        }
    }

    fn receiver_of(&self, at: Point) -> Option<String> {
        self.call_from(at).map(|(sig, _)| sig.name.clone())
    }

    // ---- regions of the signature ----

    /// Checks that the body asks no relation between the regions of the signature that the
    /// signature does not give (6.4 and 6.8).
    fn sources(&mut self) {
        let known = self.implied();
        let mut asked = Vec::new();
        for long in 0..self.free.len() {
            for short in 0..self.free.len() {
                if long != short
                    && self.values[long].has(self.points + short)
                    && !known.contains(&(long, short))
                {
                    asked.push((long, short));
                }
            }
        }
        // One error for each input that goes where it should not.
        let mut told = HashSet::new();
        for (long, short) in asked {
            if !told.insert(long) {
                continue;
            }
            let forced = (short == 0).then(|| self.forced_static(long)).flatten();
            let Some(d) = forced.or_else(|| self.wrong_source(long, short)) else {
                continue;
            };
            self.diags.push(d);
        }
    }

    /// The parameter whose own type has a region of the signature.
    fn param_with(&self, region: usize) -> Option<&str> {
        let params = &self.body.locals[1..=self.body.params];
        let found = params
            .iter()
            .find(|l| regions_of(&l.ty).contains(&Region::Var(region)));
        found.and_then(|l| l.name.as_deref())
    }

    fn wrong_source(&self, long: usize, short: usize) -> Option<Diagnostic> {
        let from = self.param_with(long)?;
        let result = &self.body.locals[RESULT];
        let in_result = regions_of(&result.ty).contains(&Region::Var(short));
        let f = &self.body.name;
        if in_result && self.free[short] == Region::Named("self".to_string()) {
            let fix = match self.tagged(from) {
                Some(t) => format!("tag both: `fn {t}`"),
                None => "give both the same tag".to_string(),
            };
            return Some(Diagnostic::error(
                result.span,
                format!(
                    "the result of `{f}` comes from `self` by default; to return `{from}`, {fix}"
                ),
            ));
        }
        if in_result {
            let expected = match &self.free[short] {
                Region::Static => "`static`".to_string(),
                _ => match self.param_with(short) {
                    Some(p) => format!("`{p}`"),
                    None => "another input".to_string(),
                },
            };
            return Some(
                Diagnostic::error(
                    result.span,
                    format!("the signature of `{f}` says that the result comes from {expected}, and the body returns `{from}`"),
                )
                .with_help(format!("give `{from}` and the result the same tag")),
            );
        }
        let into = self.param_with(short)?;
        if into == from {
            return None;
        }
        let span = self.body.locals[1..=self.body.params]
            .iter()
            .find(|l| l.name.as_deref() == Some(from))?
            .span;
        Some(
            Diagnostic::error(
                span,
                format!("`{f}` stores `{from}` in `{into}`, and the signature does not say that `{from}` lives as long"),
            )
            .with_help("give both borrows the same tag (Level 2, see 6.7), or store an owned value"),
        )
    }

    /// The signature of the body with one tag on a parameter and on the result.
    fn tagged(&self, param: &str) -> Option<String> {
        let span = self.body.signature;
        let sig = &self.text[span.lo..span.hi];
        let sig = match sig.strip_prefix(&format!("{}(", self.body.name)) {
            Some(rest) => format!("{}<r1>({rest}", self.body.name),
            None => sig.replacen('<', "<r1, ", 1),
        };
        let (from, result) = (format!("{param}: &"), "-> &");
        if !sig.contains(&from) || !sig.contains(result) {
            return None;
        }
        let sig = sig.replacen(&from, &format!("{from}r1 "), 1);
        Some(sig.replacen(result, &format!("{result}r1 "), 1))
    }

    /// The relations that the types of the signature imply (6.8), as `(longer, shorter)`.
    fn implied(&self) -> HashSet<(usize, usize)> {
        let mut out = HashSet::new();
        for i in 0..self.free.len() {
            out.insert((0, i));
        }
        for l in &self.body.locals[..=self.body.params] {
            self.imply(&l.ty, &mut out, 0);
        }
        loop {
            let more: Vec<(usize, usize)> = out
                .iter()
                .flat_map(|&(a, b)| {
                    out.iter()
                        .filter(move |&&(c, _)| b == c)
                        .map(move |&(_, d)| (a, d))
                })
                .filter(|p| !out.contains(p))
                .collect();
            if more.is_empty() {
                return out;
            }
            out.extend(more);
        }
    }

    fn imply(&self, ty: &Ty, out: &mut HashSet<(usize, usize)>, depth: usize) {
        match ty {
            Ty::Ref { region, to, .. } => {
                for r in regions_of(to) {
                    if let (Region::Var(long), Region::Var(short)) = (r, region) {
                        out.insert((long, *short));
                    }
                }
                self.imply(to, out, depth);
            }
            Ty::Tuple(ts) => ts.iter().for_each(|t| self.imply(t, out, depth)),
            Ty::Array(t) | Ty::Slice(t) => self.imply(t, out, depth),
            Ty::Adt {
                name,
                regions,
                args,
            } => {
                args.iter().for_each(|t| self.imply(t, out, depth));
                // The fields of a type that holds itself repeat after a few steps.
                if depth < 4
                    && let Some(adt) = self.rules.items.adts.get(name)
                {
                    let (types, tags) = (adt.type_args(args), adt.region_args(regions));
                    for (_, t) in &adt.fields {
                        self.imply(&t.subst(&types, &tags), out, depth + 1);
                    }
                }
            }
            _ => {}
        }
    }
}

fn verb(how: Use) -> &'static str {
    match how {
        Use::Read => "used",
        Use::Move => "moved",
        Use::BorrowMut => "borrowed with `&mut`",
        Use::Receiver | Use::Assign | Use::End => "changed",
    }
}

/// A place up to its first index: an index and a view use the whole value (6.2).
fn whole(place: &Place) -> Place {
    let end = place
        .proj
        .iter()
        .position(|s| matches!(s, Proj::Index | Proj::View));
    Place {
        local: place.local,
        proj: place.proj[..end.unwrap_or(place.proj.len())].to_vec(),
    }
}

/// The locals whose value a statement uses.
fn used_locals(stmt: &Stmt) -> Vec<LocalId> {
    let mut out: Vec<LocalId> = operands(&stmt.kind)
        .into_iter()
        .filter_map(|op| match op {
            Operand::Value(p) | Operand::Copy(p) => Some(p.local),
            Operand::Peek(l) => Some(*l),
            Operand::Const => None,
        })
        .collect();
    match &stmt.kind {
        StmtKind::Assign(to, rv) => {
            match rv {
                Rvalue::Borrow(_, p) => out.push(p.local),
                Rvalue::Next(l) => out.push(*l),
                _ => {}
            }
            // Assigning through a reference uses it.
            if to.proj.contains(&Proj::Deref) {
                out.push(to.local);
            }
        }
        StmtKind::Read(p) | StmtKind::Test(p) => out.push(p.local),
        StmtKind::Peek(l) => out.push(*l),
        StmtKind::End(_) | StmtKind::Nop => {}
    }
    out
}

/// A set of small numbers.
#[derive(Clone, PartialEq)]
struct Bits(Vec<u64>);

impl Bits {
    fn new(size: usize) -> Bits {
        Bits(vec![0; size.div_ceil(64)])
    }

    fn add(&mut self, i: usize) {
        self.0[i / 64] |= 1 << (i % 64);
    }

    fn remove(&mut self, i: usize) {
        self.0[i / 64] &= !(1 << (i % 64));
    }

    fn has(&self, i: usize) -> bool {
        self.0[i / 64] & (1 << (i % 64)) != 0
    }

    /// Adds every member of `other`. Returns whether that changed the set.
    fn add_all(&mut self, other: &Bits) -> bool {
        let mut changed = false;
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            changed |= *b & !*a != 0;
            *a |= b;
        }
        changed
    }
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

    const DECLS: &str = "struct Mob { hp: i32, name: String }\nstruct Game { mobs: Vec<Mob>, log: Vec<String>, score: i32 }\nfn hit(a: &mut Mob, b: &Mob) {}\n";

    fn fine(body: &str) {
        let e = errors(&format!("{DECLS}{body}\n"));
        assert!(e.is_empty(), "{e:?}");
    }

    fn one(body: &str) -> String {
        let mut e = errors(&format!("{DECLS}{body}\n"));
        assert_eq!(e.len(), 1, "{e:?}");
        e.remove(0)
    }

    #[test]
    fn a_borrow_lasts_until_its_last_use() {
        fine("fn f(v: &mut Vec<Mob>) { let a = &v[0]; print(a.hp); v.clear(); }");
        assert_eq!(
            one("fn f(v: &mut Vec<Mob>) { let a = &v[0]; v.clear(); print(a.hp); }"),
            "`v` is changed while `a` still borrows it"
        );
    }

    #[test]
    fn a_borrow_passes_through_a_call() {
        assert_eq!(
            one(
                "impl Game { fn best(self) -> Option<&Mob> { self.mobs.first() } }\nfn f(g: &mut Game) { let b = g.best(); g.score = 1; if let Some(m) = b { print(m.hp); } }"
            ),
            "`g.score` is changed while `b` still borrows it"
        );
        // The copy of `hp` is read before the assignment, and `m` is not used after it.
        fine(
            "impl Game {\n    fn best(self) -> Option<&Mob> { self.mobs.first() }\n    fn add(self) { if let Some(m) = self.best() { self.score += m.hp; } }\n}",
        );
    }

    #[test]
    fn different_fields_do_not_conflict() {
        fine("impl Game { fn f(self) { for m in &self.mobs { self.score += m.hp; } } }");
        fine(
            "impl Game { fn f(self) { for m in &mut self.mobs { m.hp -= 1; self.log.push(String::from(\"hit\")); } } }",
        );
        fine("fn f(m: &mut Mob) { let n = &m.name; m.hp = 0; print(n); }");
    }

    #[test]
    fn a_method_that_writes_borrows_all_of_self() {
        let game = |note: &str| {
            format!(
                "impl Game {{\n    fn note(self) {{ {note} }}\n    fn f(self) {{\n        for m in &self.mobs {{ self.note(); }}\n    }}\n}}"
            )
        };
        // The receiver of `note` is inferred from its body.
        fine(&game("print(self.score);"));
        assert_eq!(
            one(&game("self.score += 1;")),
            "`self` is changed while the `for` on line 7 still borrows it"
        );
    }

    #[test]
    fn an_index_borrows_the_whole_list() {
        assert_eq!(
            one("fn f(g: &mut Game) { hit(&mut g.mobs[0], &g.mobs[1]); }"),
            "`g.mobs` is borrowed with `&mut` before `&g.mobs[1]` is evaluated"
        );
        fine("fn f(v: &mut Vec<Mob>, i: usize) { v[i].hp -= 1; if v[i].hp == 0 { v.remove(i); } }");
    }

    #[test]
    fn the_help_for_an_earlier_borrow_works_when_it_is_applied() {
        let help = |body: &str| match check(&format!("{DECLS}{body}\n")) {
            CheckOutcome::Rejected(d) => d[0].help.clone().expect("the error has a help"),
            _ => panic!("the program has an error"),
        };
        let grow = "fn grow(v: &mut Vec<i32>, n: usize) {}\n";
        assert_eq!(
            help(&format!(
                "{grow}fn f(v: &mut Vec<i32>) {{ grow(v, v.len()); }}"
            )),
            "`let value = v.len();` on the line before"
        );
        fine(&format!(
            "{grow}fn f(v: &mut Vec<i32>) {{ let value = v.len(); grow(v, value); }}"
        ));
        // A `let` would keep the borrow of the second element alive.
        assert_eq!(
            help("fn f(v: &mut Vec<Mob>) { hit(&mut v[0], &v[1]); }"),
            "copy or clone what you need from `&v[1]` first, or change one at a time"
        );
        fine(
            "fn f(v: &mut Vec<Mob>) { let other = Mob { hp = v[1].hp, name = v[1].name.clone() }; hit(&mut v[0], &other); }",
        );
    }

    #[test]
    fn a_closure_borrows_what_it_uses() {
        fine("fn run<F>(f: F) {}\nfn f() { let mut n = 0; run(fn() { n += 1; }); print(n); }");
        assert_eq!(
            one(
                "fn run<F>(f: F) {}\nfn f(v: &mut Vec<Mob>) { let c = fn() { print(v.len()); }; v.clear(); run(c); }"
            ),
            "`v` is changed while `c` still borrows it"
        );
        // Each path is a capture of its own.
        fine(
            "fn run<F>(f: F) {}\nfn f(g: &mut Game) { let c = fn() { print(g.score); }; g.log.clear(); run(c); }",
        );
    }

    #[test]
    fn a_closure_that_outlives_what_it_borrows_is_an_error() {
        let push = |kind: &str| {
            format!(
                "fn f(v: &mut Vec<Box<dyn Fn<fn()>>>) {{ let n = 3; v.push(Box::new({kind}fn() {{ print(n); }})); }}"
            )
        };
        assert_eq!(
            one(&push("")),
            "the closure borrows `n`, and the box outlives `n`"
        );
        fine(&push("copy "));
        // In a body the region of a `dyn` is inferred.
        fine("fn f() { let n = 3; let b: Box<dyn Fn<fn()>> = Box::new(fn() { print(n); }); b(); }");
    }

    #[test]
    fn a_static_field_takes_no_borrow() {
        let decl = "struct Page { title: &static str }\n";
        fine(&format!(
            "{decl}fn f() {{ let p = Page {{ title = \"a\" }}; }}"
        ));
        let e = errors(&format!(
            "{decl}fn f() {{ let s = String::new(); let p = Page {{ title = s.as_str() }}; }}\n"
        ));
        assert_eq!(
            e,
            ["`title` promises `static` references, but a reference to `s` goes into it"]
        );
    }

    #[test]
    fn a_borrow_cannot_leave_the_block_of_its_value() {
        assert_eq!(
            one(
                "fn f() {\n    let r;\n    {\n        let s = String::new();\n        r = s.as_str();\n    }\n    print(r);\n}"
            ),
            "`s` is destroyed at the end of its block on line 9, and `r` still borrows it"
        );
    }

    #[test]
    fn a_borrow_returned_on_one_path_lasts_on_the_others() {
        assert_eq!(
            one(
                "fn f(v: &mut Vec<Mob>) -> &mut Mob {\n    match v.get_mut(0) {\n        Some(m) => m,\n        None => { v.clear(); &mut v[0] }\n    }\n}"
            ),
            "`v` is changed while the result still borrows it"
        );
    }

    #[test]
    fn a_new_value_for_a_reference_ends_the_old_borrow() {
        fine(
            "struct Node { next: Option<Box<Node>>, n: i32 }\nfn last(start: &mut Node) {\n    let mut cur = start;\n    while let Some(next) = &mut cur.next { next.n = 1; cur = &mut *next; }\n}",
        );
    }

    #[test]
    fn storing_an_input_in_another_needs_a_tag() {
        assert_eq!(
            one("fn keep(v: &mut Vec<&str>, s: &str) { v.push(s); }"),
            "`keep` stores `s` in `v`, and the signature does not say that `s` lives as long"
        );
        fine("fn keep<r1>(v: &mut Vec<&r1 str>, s: &r1 str) { v.push(s); }");
    }

    #[test]
    fn a_body_returns_what_the_signature_says() {
        assert_eq!(
            one("fn f<r1, r2>(a: &r1 str, b: &r2 str) -> &r1 str { b }"),
            "the signature of `f` says that the result comes from `a`, and the body returns `b`"
        );
    }

    #[test]
    fn a_type_argument_behind_mut_is_exact() {
        fine(
            "fn f() { let s = String::new(); let mut v = Vec::new(); v.push(\"a\"); v.push(s.as_str()); print(v.len()); }",
        );
        assert_eq!(
            one(
                "fn f() { let s = String::new(); let mut v: Vec<&static str> = Vec::new(); v.push(s.as_str()); }"
            ),
            "`v` promises `static` references, but `push` could store a reference to `s` in it"
        );
    }

    #[test]
    fn a_value_that_is_not_followed_is_never_reported() {
        fine("fn f(v: &mut Vec<Mob>) { let a = mystery(&v[0]); v.clear(); mystery(a); }");
    }
}
