//! Exhaustiveness of `match` (5.8).
//!
//! The arms form a table with one row for each arm. The check asks, column by column, for a
//! value that no row matches, and names it in the error.

use crate::diag::{Diagnostic, Span};
use crate::program::{Form, Program, Res, Stop, Ty};
use crate::tree::{Arm, Pat};

const LIMIT: usize = 1_000_000;

/// Checks that the arms cover every value of `ty`. An arm with a guard covers nothing.
pub fn check(p: &Program, ty: &Ty, arms: &[Arm], span: Span) -> Res<()> {
    let rows: Vec<Vec<&Pat>> = arms
        .iter()
        .filter(|a| a.guard.is_none())
        .map(|a| vec![&a.pat])
        .collect();
    let mut steps = 0;
    let missing = missing(p, &rows, std::slice::from_ref(ty), &mut steps);
    if steps > LIMIT {
        let msg = "checking this `match` needs more than 1,000,000 steps";
        let help = "split it into nested `match` expressions, or move part of the patterns into a function";
        return Err(Stop::Error(Diagnostic::error(span, msg).with_help(help)));
    }
    let Some(found) = missing else {
        return Ok(());
    };
    let value = &found[0];
    let shown = p.show(ty.peeled());
    let (msg, help) = if value == "_" {
        (
            format!("this `match` does not cover every `{shown}`"),
            "add an arm `_ => ...`".to_string(),
        )
    } else {
        (
            format!("this `match` does not cover `{value}`"),
            format!("add an arm `{value} => ...`, or `_ => ...`"),
        )
    };
    Err(Stop::Error(Diagnostic::error(span, msg).with_help(help)))
}

const ANY: Pat = Pat::Any;

/// A value that no row matches, written as a pattern for each column.
fn missing(p: &Program, rows: &[Vec<&Pat>], tys: &[Ty], steps: &mut usize) -> Option<Vec<String>> {
    *steps += 1 + rows.len();
    if *steps > LIMIT {
        return None;
    }
    let Some(ty) = tys.first() else {
        return rows.is_empty().then(Vec::new);
    };
    // Each row starts with one simple pattern.
    let mut table: Vec<Vec<&Pat>> = Vec::new();
    for row in rows {
        spread(row[0], &row[1..], &mut table);
    }
    let ty = ty.peeled();
    let rest = &tys[1..];
    let all_any = table.iter().all(|r| matches!(r[0], Pat::Any));
    let default = |steps: &mut usize| {
        let rows: Vec<Vec<&Pat>> = table
            .iter()
            .filter(|r| matches!(r[0], Pat::Any))
            .map(|r| r[1..].to_vec())
            .collect();
        let mut found = missing(p, &rows, rest, steps)?;
        found.insert(0, "_".to_string());
        Some(found)
    };
    let parts = |variant: Option<u32>, fields: &[Ty], steps: &mut usize| {
        let mut rows = Vec::new();
        for r in &table {
            let mut row: Vec<&Pat> = vec![&ANY; fields.len()];
            match r[0] {
                Pat::Parts(v, ps) if *v == variant => {
                    for (i, p) in ps {
                        row[*i as usize] = p;
                    }
                }
                Pat::Parts(..) => continue,
                _ => {}
            }
            row.extend(&r[1..]);
            rows.push(row);
        }
        let mut tys = fields.to_vec();
        tys.extend_from_slice(rest);
        let found = missing(p, &rows, &tys, steps)?;
        let (own, others) = found.split_at(fields.len());
        Some((own.to_vec(), others.to_vec()))
    };
    match ty {
        Ty::Never => None,
        Ty::Adt(id, args) => {
            let adt = &p.adts[*id];
            for (i, v) in adt.variants.iter().enumerate() {
                let fields: Vec<Ty> = v.fields.iter().map(|(_, t)| t.subst(args)).collect();
                if fields.contains(&Ty::Never) {
                    continue;
                }
                let variant = adt.is_enum.then_some(i as u32);
                // Without a pattern that looks inside, one variant stands for all.
                if all_any && i > 0 {
                    break;
                }
                let Some((own, mut others)) = parts(variant, &fields, steps) else {
                    continue;
                };
                let name = match adt.is_enum {
                    _ if all_any => "_".to_string(),
                    true if matches!(adt.name.as_str(), "Option" | "Checked") => v.name.clone(),
                    true => format!("{}::{}", adt.name, v.name),
                    false => adt.name.clone(),
                };
                let shown = match v.form {
                    _ if all_any => name,
                    Form::Unit => name,
                    Form::Tuple => format!("{name}({})", own.join(", ")),
                    Form::Named if own.iter().all(|w| w == "_") => format!("{name} {{ .. }}"),
                    Form::Named => {
                        let fs = v.fields.iter().zip(&own).filter(|(_, w)| *w != "_");
                        let fs: Vec<String> = fs.map(|((n, _), w)| format!("{n} = {w}")).collect();
                        format!("{name} {{ {}, .. }}", fs.join(", "))
                    }
                };
                others.insert(0, shown);
                return Some(others);
            }
            None
        }
        Ty::Tuple(ts) => {
            let (own, mut others) = parts(None, ts, steps)?;
            others.insert(0, format!("({})", own.join(", ")));
            Some(others)
        }
        _ if all_any => default(steps),
        Ty::Bool | Ty::Int(_) | Ty::Char | Ty::Void => {
            for (lo, hi, shown) in intervals(ty, &table) {
                let rows: Vec<Vec<&Pat>> = table
                    .iter()
                    .filter(|r| range(r[0]).is_none_or(|(a, b)| a <= lo && hi <= b))
                    .map(|r| r[1..].to_vec())
                    .collect();
                if let Some(mut found) = missing(p, &rows, rest, steps) {
                    found.insert(0, shown);
                    return Some(found);
                }
            }
            None
        }
        _ => default(steps),
    }
}

/// Opens or-patterns, and drops what does not decide a match.
fn spread<'a>(p: &'a Pat, rest: &[&'a Pat], out: &mut Vec<Vec<&'a Pat>>) {
    match p {
        Pat::Or(ps) => ps.iter().for_each(|p| spread(p, rest, out)),
        Pat::Behind(p) => spread(p, rest, out),
        p => {
            let mut row = vec![if let Pat::Bind(_) = p { &ANY } else { p }];
            row.extend_from_slice(rest);
            out.push(row);
        }
    }
}

const FAR: i128 = 1 << 100;

/// The values a pattern covers, as numbers. `None` covers everything.
fn range(p: &Pat) -> Option<(i128, i128)> {
    match p {
        Pat::Int(n) => Some((*n, *n)),
        Pat::Char(c) => Some((i128::from(u32::from(*c)), i128::from(u32::from(*c)))),
        Pat::Bool(b) => Some((i128::from(*b), i128::from(*b))),
        Pat::Range(lo, hi, inclusive) => {
            let hi = hi.map_or(FAR, |h| if *inclusive { h } else { h - 1 });
            Some((lo.unwrap_or(-FAR), hi))
        }
        _ => None,
    }
}

/// Splits the values of a type where the patterns of the first column begin and end.
fn intervals(ty: &Ty, table: &[Vec<&Pat>]) -> Vec<(i128, i128, String)> {
    let spans = match ty {
        Ty::Bool => vec![(0, 1)],
        Ty::Char => vec![(0, 0xD7FF), (0xE000, 0x10_FFFF)],
        // Ranges never cover `usize` and `isize`: their width depends on the target.
        Ty::Int(i) if i.name().ends_with("size") => vec![(i.min() - 1, i.max() + 1)],
        Ty::Int(i) => vec![(i.min(), i.max())],
        _ => vec![(0, 0)],
    };
    let mut out = Vec::new();
    for (lo, hi) in spans {
        let mut cuts = vec![lo];
        for (a, b) in table.iter().filter_map(|r| range(r[0])) {
            cuts.extend([a, b + 1].into_iter().filter(|c| (lo..=hi).contains(c)));
        }
        cuts.sort_unstable();
        cuts.dedup();
        for (i, a) in cuts.iter().enumerate() {
            let b = cuts.get(i + 1).map_or(hi, |n| n - 1);
            let shown = match ty {
                Ty::Bool => (*a == 1).to_string(),
                _ => "_".to_string(),
            };
            out.push((*a, b, shown));
        }
    }
    out
}
