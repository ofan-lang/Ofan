//! What a returned borrow borrows from (Part 6.4 of the reference).
//!
//! The rule reads the written signature and nothing else. The candidate sources are the
//! borrow of `self` and every region position in the types of the other inputs. A method
//! that borrows `self` always chooses `self`. Otherwise exactly one candidate may be left
//! after the closed table drops the number, `bool` and `char` inputs.
//!
//! A `&static` input is not decided here: the reference does not say whether it counts as
//! a candidate, so a signature that has one is left alone.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::diag::Diagnostic;

/// Checks the source of every returned borrow in a file.
pub fn check_sources(file: &File) -> Vec<Diagnostic> {
    let mut c = Checker {
        regions: region_params(file),
        diags: Vec::new(),
    };
    c.items(&file.items);
    c.diags
}

/// For each struct and enum of the file, which of its parameters are regions (6.7: the
/// role of a parameter is inferred from its use).
pub fn region_params(file: &File) -> HashMap<String, Vec<bool>> {
    let mut decls: Vec<(&str, Vec<String>, Vec<&Type>)> = Vec::new();
    collect_decls(&file.items, &mut decls);
    let mut known: HashMap<String, Vec<bool>> = decls
        .iter()
        .map(|(name, params, _)| (name.to_string(), vec![false; params.len()]))
        .collect();
    // A parameter handed to a region parameter of another type is a region too, so this
    // repeats until nothing changes.
    loop {
        let mut changed = false;
        for (name, params, types) in &decls {
            let mut used = HashSet::new();
            for ty in types {
                region_names(ty, &known, &mut used);
            }
            let roles: Vec<bool> = params.iter().map(|p| used.contains(p)).collect();
            if known[*name] != roles {
                known.insert(name.to_string(), roles);
                changed = true;
            }
        }
        if !changed {
            return known;
        }
    }
}

fn collect_decls<'a>(items: &'a [Item], out: &mut Vec<(&'a str, Vec<String>, Vec<&'a Type>)>) {
    for item in items {
        match &item.kind {
            ItemKind::Struct(s) => out.push((
                &s.name.name,
                param_names(&s.generics),
                s.fields.iter().map(|f| &f.ty).collect(),
            )),
            ItemKind::Enum(e) => {
                let mut types = Vec::new();
                for v in &e.variants {
                    match &v.data {
                        VariantData::Tuple(ts) => types.extend(ts),
                        VariantData::Struct(fs) => types.extend(fs.iter().map(|f| &f.ty)),
                        VariantData::Unit | VariantData::Discriminant(_) => {}
                    }
                }
                out.push((&e.name.name, param_names(&e.generics), types));
            }
            ItemKind::Mod(m) => collect_decls(&m.items, out),
            _ => {}
        }
    }
}

/// The parameters a `<...>` list declares, in order.
pub fn param_names(generics: &[GenericEntry]) -> Vec<String> {
    let mut out = Vec::new();
    for g in generics {
        match g {
            GenericEntry::Param { name, .. } => out.push(name.name.clone()),
            GenericEntry::Group { names, .. } => {
                out.extend(names.iter().map(|n| n.name.clone()));
            }
            GenericEntry::Requirement { .. } => {}
        }
    }
    out
}

/// The names a type uses as regions.
pub(crate) fn region_names(
    ty: &Type,
    known: &HashMap<String, Vec<bool>>,
    out: &mut HashSet<String>,
) {
    let mut positions = Vec::new();
    collect_positions(ty, known, true, &mut positions);
    for p in positions {
        if let Position::Named(n) = p {
            out.insert(n);
        }
    }
}

/// A place in a type where a region stands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Position {
    /// `&T`, `_` or `..`: the signature rule decides it.
    Untagged,
    /// A declared tag, or `self`.
    Named(String),
    Static,
}

fn position(region: &Option<Ident>) -> Position {
    match region {
        None => Position::Untagged,
        Some(r) if r.name == "static" => Position::Static,
        Some(r) => Position::Named(r.name.clone()),
    }
}

/// Lists the region positions of a type. A position inside a function type belongs to that
/// function type (6.7), so it is entered only to find the names it uses.
fn collect_positions(
    ty: &Type,
    known: &HashMap<String, Vec<bool>>,
    in_fn_types: bool,
    out: &mut Vec<Position>,
) {
    let mut go = |t: &Type| collect_positions(t, known, in_fn_types, out);
    match &ty.kind {
        TypeKind::Ref { region, ty, .. } => {
            out.push(position(region));
            collect_positions(ty, known, in_fn_types, out);
        }
        TypeKind::RawPtr { ty, .. } | TypeKind::Array { elem: ty, .. } | TypeKind::Slice(ty) => {
            go(ty)
        }
        TypeKind::Tuple(ts) => ts.iter().for_each(go),
        TypeKind::Path(p) => {
            for seg in &p.segments {
                let roles = known.get(&seg.name.name);
                for (i, arg) in seg.args.iter().flatten().enumerate() {
                    match arg {
                        GenericArg::Rest(_) => out.push(Position::Untagged),
                        GenericArg::Type(t) => {
                            let is_region = roles.and_then(|r| r.get(i)) == Some(&true);
                            match (&t.kind, single_name(t)) {
                                // `_` stands for a region only.
                                (TypeKind::Infer, _) => out.push(Position::Untagged),
                                (_, Some("static")) => out.push(Position::Static),
                                (_, Some(n)) if is_region => {
                                    out.push(Position::Named(n.to_string()))
                                }
                                _ => collect_positions(t, known, in_fn_types, out),
                            }
                        }
                        GenericArg::Const(_) => {}
                    }
                }
            }
        }
        TypeKind::Fn { params, ret } => {
            if in_fn_types {
                params.iter().for_each(&mut go);
                ret.iter().for_each(|t| go(t));
            }
        }
        // The default region of a `dyn` is not a candidate.
        TypeKind::Dyn { region, bounds } => {
            if region.is_some() {
                out.push(position(region));
            }
            bound_positions(bounds, known, in_fn_types, out);
        }
        TypeKind::Opaque(bounds) => bound_positions(bounds, known, in_fn_types, out),
        TypeKind::Void | TypeKind::Infer => {}
    }
}

fn bound_positions(
    bounds: &[Bound],
    known: &HashMap<String, Vec<bool>>,
    in_fn_types: bool,
    out: &mut Vec<Position>,
) {
    for b in bounds {
        let bindings = match b {
            Bound::Trait { path, bindings } => {
                for arg in path.segments.iter().flat_map(|s| s.args.iter().flatten()) {
                    if let GenericArg::Type(t) = arg {
                        collect_positions(t, known, in_fn_types, out);
                    }
                }
                bindings
            }
            Bound::Group { bounds, bindings } => {
                bound_positions(bounds, known, in_fn_types, out);
                bindings
            }
        };
        for binding in bindings {
            match binding {
                Binding::Eq(_, t) => collect_positions(t, known, in_fn_types, out),
                Binding::Needs(_, bs) => bound_positions(bs, known, in_fn_types, out),
            }
        }
    }
}

/// The name of a type that is one bare identifier.
fn single_name(ty: &Type) -> Option<&str> {
    match &ty.kind {
        TypeKind::Path(p) => match p.segments.as_slice() {
            [seg] if seg.args.is_none() => Some(&seg.name.name),
            _ => None,
        },
        _ => None,
    }
}

struct Checker {
    regions: HashMap<String, Vec<bool>>,
    diags: Vec<Diagnostic>,
}

impl Checker {
    fn items(&mut self, items: &[Item]) {
        for item in items {
            match &item.kind {
                ItemKind::Fn(f) => self.signature(f),
                ItemKind::Trait(t) => self.items(&t.items),
                ItemKind::Impl(i) => self.items(&i.items),
                ItemKind::Mod(m) => self.items(&m.items),
                _ => {}
            }
        }
    }

    /// Checks that the signature names one source for a result without a tag (6.4).
    fn signature(&mut self, f: &FnDecl) {
        let Some(ret) = &f.ret else { return };
        let mut result = Vec::new();
        collect_positions(ret, &self.regions, false, &mut result);
        if !result.contains(&Position::Untagged) {
            return;
        }
        // With any receiver this is not the free-function rule: a borrowed `self` is the
        // source, and a `move self` may carry regions that its `impl` header declares.
        if f.params.iter().any(|p| matches!(p, Param::Receiver(..))) {
            return;
        }

        let mut inputs: Vec<(String, usize)> = Vec::new();
        for (i, p) in f.params.iter().enumerate() {
            let Param::Typed { pat, ty } = p else {
                continue;
            };
            if ruled_out(ty, ret) {
                continue;
            }
            let mut found = Vec::new();
            collect_positions(ty, &self.regions, false, &mut found);
            if found.contains(&Position::Static) {
                return;
            }
            if !found.is_empty() {
                let name = match &pat.kind {
                    PatKind::Name { name, .. } => name.name.clone(),
                    _ => format!("parameter {}", i + 1),
                };
                inputs.push((name, found.len()));
            }
        }

        let name = &f.name.name;
        let diag = match inputs.as_slice() {
            [] => Diagnostic::error(
                ret.span,
                format!("`{name}` returns a borrow, but it has no input to borrow from"),
            )
            .with_help(match owned(ret) {
                Some(t) => format!("return an owned `{t}`"),
                None => "return an owned value".to_string(),
            }),
            [(_, 1)] => return,
            [(only, _)] => Diagnostic::error(
                ret.span,
                format!(
                    "`{name}` returns a borrow, and it may come from more than one borrow in `{only}`"
                ),
            )
            .with_help("return a copy, or say which one it borrows from with a region tag"),
            _ => {
                let names: Vec<String> =
                    inputs.iter().map(|(n, _)| format!("from `{n}`")).collect();
                let (last, first) = names.split_last().expect("two or more inputs");
                let list = first.join(", ");
                Diagnostic::error(
                    ret.span,
                    format!("`{name}` returns a borrow, and it may come {list} or {last}"),
                )
                .with_help(two_source_help(f, ret))
            }
        };
        self.diags.push(diag);
    }
}

/// The closed table of 6.4: an input `&A` is dropped for a result `&B` when `A` is a
/// number type, `bool` or `char`, and `B` is not `A`.
fn ruled_out(input: &Type, ret: &Type) -> bool {
    let (TypeKind::Ref { ty: a, .. }, TypeKind::Ref { ty: b, .. }) = (&input.kind, &ret.kind)
    else {
        return false;
    };
    single_name(a).is_some_and(|a| is_scalar(a) && single_name(b) != Some(a))
}

fn is_scalar(name: &str) -> bool {
    matches!(
        name,
        "i8" | "i16"
            | "i32"
            | "i64"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "usize"
            | "f32"
            | "f64"
            | "bool"
            | "char"
    )
}

/// The first fix of 6.4 that applies: a position when an input is a list of the result's
/// type, and a copy otherwise.
fn two_source_help(f: &FnDecl, ret: &Type) -> String {
    let target = referent(ret).and_then(written);
    let from_list = f.params.iter().any(|p| {
        let Param::Typed { ty, .. } = p else {
            return false;
        };
        let TypeKind::Ref { ty, .. } = &ty.kind else {
            return false;
        };
        let elem = match &ty.kind {
            TypeKind::Slice(t) | TypeKind::Array { elem: t, .. } => written(t),
            TypeKind::Path(p) => match p.segments.last() {
                Some(seg) if seg.name.name == "Vec" => match seg.args.as_deref() {
                    Some([GenericArg::Type(t)]) => written(t),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        elem.is_some() && elem == target
    });
    if from_list {
        return "return the position instead: `-> Option<usize>`".to_string();
    }
    match owned(ret) {
        Some(t) => format!("return a copy: `-> {t}`"),
        None => "return a copy".to_string(),
    }
}

/// What a result `&T` or `Option<&T>` refers to.
fn referent(ret: &Type) -> Option<&Type> {
    match &ret.kind {
        TypeKind::Ref { ty, .. } => Some(ty),
        TypeKind::Path(p) => match p.segments.as_slice() {
            [seg] if seg.name.name == "Option" => match seg.args.as_deref() {
                Some([GenericArg::Type(t)]) => match &t.kind {
                    TypeKind::Ref { ty, .. } => Some(ty),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// The owned form of a borrowed result, as the help writes it.
fn owned(ret: &Type) -> Option<String> {
    let t = referent(ret)?;
    let inner = match &t.kind {
        TypeKind::Slice(e) => format!("Vec<{}>", written(e)?),
        _ if single_name(t) == Some("str") => "String".to_string(),
        _ => written(t)?,
    };
    Some(match &ret.kind {
        TypeKind::Ref { .. } => inner,
        _ => format!("Option<{inner}>"),
    })
}

/// A type as text, for the simple forms that a help shows.
pub fn written(ty: &Type) -> Option<String> {
    match &ty.kind {
        TypeKind::Path(p) => {
            let mut out = Vec::new();
            for seg in &p.segments {
                let mut s = seg.name.name.clone();
                if let Some(args) = &seg.args {
                    let mut parts = Vec::new();
                    for a in args {
                        let GenericArg::Type(t) = a else { return None };
                        parts.push(written(t)?);
                    }
                    s = format!("{s}<{}>", parts.join(", "));
                }
                out.push(s);
            }
            Some(out.join("::"))
        }
        TypeKind::Void => Some("void".to_string()),
        TypeKind::Ref {
            region,
            mutable,
            ty,
        } => {
            let tag = match region {
                Some(r) => format!("{} ", r.name),
                None => String::new(),
            };
            let m = if *mutable { "mut " } else { "" };
            Some(format!("&{tag}{m}{}", written(ty)?))
        }
        TypeKind::Tuple(ts) => {
            let parts: Option<Vec<String>> = ts.iter().map(written).collect();
            Some(format!("({})", parts?.join(", ")))
        }
        TypeKind::Slice(t) => Some(format!("[{}]", written(t)?)),
        TypeKind::Array { len, elem } => {
            let ExprKind::Lit(Lit::Int { text, .. }) = &len.kind else {
                return None;
            };
            Some(format!("[{text} of {}]", written(elem)?))
        }
        TypeKind::RawPtr { mutable, ty } => {
            let m = if *mutable { "mut " } else { "" };
            Some(format!("*{m}{}", written(ty)?))
        }
        TypeKind::Dyn { region, bounds } => {
            let tag = match region {
                Some(r) => format!("{} ", r.name),
                None => String::new(),
            };
            let mut names = Vec::new();
            for b in bounds {
                let Bound::Trait { path, bindings } = b else {
                    return None;
                };
                if !bindings.is_empty() {
                    return None;
                }
                names.push(written(&Type {
                    kind: TypeKind::Path(path.clone()),
                    span: ty.span,
                })?);
            }
            Some(format!("dyn {tag}{}", names.join(" + ")))
        }
        TypeKind::Fn { params, ret } => {
            let ps: Option<Vec<String>> = params.iter().map(written).collect();
            let r = match ret {
                Some(r) => format!(" -> {}", written(r)?),
                None => String::new(),
            };
            Some(format!("fn({}){r}", ps?.join(", ")))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errors(src: &str) -> Vec<Diagnostic> {
        let parsed = crate::parse(src).expect("the test source parses");
        check_sources(&parsed.file)
    }

    fn one(src: &str) -> (String, String) {
        let mut e = errors(src);
        assert_eq!(e.len(), 1, "{e:?}");
        let d = e.remove(0);
        (d.message, d.help.unwrap_or_default())
    }

    fn fine(src: &str) {
        let e = errors(src);
        assert!(e.is_empty(), "{e:?}");
    }

    #[test]
    fn a_result_with_no_input_to_borrow_from_is_an_error() {
        let (m, h) = one("fn app_name() -> &str { \"ofan\" }\n");
        assert_eq!(
            m,
            "`app_name` returns a borrow, but it has no input to borrow from"
        );
        assert_eq!(h, "return an owned `String`");
    }

    #[test]
    fn two_inputs_are_an_error_that_suggests_a_copy() {
        let (m, h) = one("fn longest(a: &str, b: &str) -> &str { a }\n");
        assert_eq!(
            m,
            "`longest` returns a borrow, and it may come from `a` or from `b`"
        );
        assert_eq!(h, "return a copy: `-> String`");
    }

    #[test]
    fn a_search_in_a_list_suggests_the_position() {
        let (m, h) = one(
            "struct User { name: String }\nfn find(users: &[User], name: &str) -> Option<&User> { None }\n",
        );
        assert_eq!(
            m,
            "`find` returns a borrow, and it may come from `users` or from `name`"
        );
        assert_eq!(h, "return the position instead: `-> Option<usize>`");
    }

    #[test]
    fn three_inputs_are_all_named() {
        let (m, _) = one("fn pick(a: &str, b: &str, c: &str) -> &str { a }\n");
        assert_eq!(
            m,
            "`pick` returns a borrow, and it may come from `a`, from `b` or from `c`"
        );
    }

    #[test]
    fn one_input_with_two_borrows_is_an_error() {
        let (m, _) = one("fn first(v: &Vec<&str>) -> &str { v[0] }\n");
        assert_eq!(
            m,
            "`first` returns a borrow, and it may come from more than one borrow in `v`"
        );
    }

    #[test]
    fn one_input_is_the_source() {
        fine("fn first_word(s: &str) -> &str { &s[0..1] }\n");
        fine("fn count(n: i32, s: &str) -> Option<&str> { None }\n");
    }

    #[test]
    fn the_table_drops_a_number_input_only_for_a_reference_result() {
        fine("fn pick(v: &Vec<String>, i: &usize) -> &String { &v[*i] }\n");
        // The referent has the type of the number, so the number may be the source.
        one("fn either(v: &Vec<usize>, i: &usize) -> &usize { i }\n");
        // `Option<&T>` is not a reference, so nothing is dropped.
        one("fn pick(v: &Vec<String>, i: &usize) -> Option<&String> { None }\n");
    }

    #[test]
    fn a_method_borrows_from_self() {
        fine(
            "struct T { name: String }\nimpl T {\n    fn get(self, key: &str) -> &str { &self.name }\n}\n",
        );
    }

    #[test]
    fn a_tag_or_static_names_the_source() {
        fine("fn longest<r1>(a: &r1 str, b: &r1 str) -> &r1 str { a }\n");
        fine("fn app_name() -> &static str { \"ofan\" }\n");
    }

    #[test]
    fn a_function_type_has_no_candidate() {
        fine("fn run(f: fn(&str) -> &str, s: &str) -> &str { f(s) }\n");
    }

    #[test]
    fn a_region_argument_is_a_candidate() {
        let decl = "struct Parser<r1> { src: &r1 str }\n";
        fine(&format!(
            "{decl}fn open(src: &str) -> Parser<_> {{ Parser {{ src = src }} }}\n"
        ));
        one(&format!(
            "{decl}fn src(p: &Parser<_>) -> &str {{ p.src }}\n"
        ));
        one(&format!(
            "{decl}fn src<r1>(p: &Parser<r1>) -> &str {{ p.src }}\n"
        ));
    }

    #[test]
    fn a_region_parameter_is_found_through_another_type() {
        let parsed = crate::parse(
            "struct Doc<r1, T> { p: Parser<r1>, t: T }\nstruct Parser<r1> { src: &r1 str }\n",
        )
        .unwrap();
        assert_eq!(region_params(&parsed.file)["Doc"], [true, false]);
    }
}
