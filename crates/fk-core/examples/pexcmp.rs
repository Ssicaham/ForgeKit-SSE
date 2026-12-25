//! Сверка с официальным компилятором: `pexcmp <папка мода> <папки импорта…>`.
//! Компилирует каждый .psc, у которого есть .pex, и сравнивает команды (имена временных переменных приводятся к общему виду).
use fk_core::papyrus::*;
use fk_core::pexfile::*;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
fn walk(d: &Path, v: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { walk(&p, v) } else { v.push(p) }
    }
}
/// Каждая запись во временную переменную получает новый номер.
fn norm(f: &Func) -> Vec<String> {
    let mut map: HashMap<String, usize> = HashMap::new();
    let mut n = 0;
    f.code.iter().map(|i| {
        let name = OPS[i.op as usize].0;
        let dst = match name { "callmethod" | "callstatic" | "propget" => Some(2), "callparent" | "array_find" | "array_rfind" => Some(1), "nop" | "jmp" | "jmpt" | "jmpf" | "return" | "propset" | "array_set" => None, _ => Some(0) };
        let old = map.clone();
        let mut out = vec![name.to_string()];
        for (k, a) in i.args.iter().chain(&i.extra).enumerate() {
            out.push(match a {
                V::Id(s) if s.starts_with("::temp") => {
                    if Some(k) == dst { n += 1; map.insert(s.clone(), n); format!("t{n}") } else { old.get(s).map_or("t?".into(), |x| format!("t{x}")) }
                }
                V::Id(s) if s.starts_with("::mangled_") => format!("{}", s.trim_start_matches("::mangled_").rsplit_once('_').unwrap().0.to_lowercase()),
                V::Id(s) => s.to_lowercase(),
                V::Float(x) => format!("{x:?}f"),
                V::Str(s) => format!("{:?}", s.trim_start_matches('$')),
                x => format!("{x:?}"),
            });
        }
        out.join(" ")
    }).collect()
}
fn main() {
    let a: Vec<PathBuf> = std::env::args().skip(1).map(Into::into).collect();
    let mut all = vec![];
    walk(&a[0], &mut all);
    let ext = |p: &Path, e: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
    let mut dirs: Vec<PathBuf> = vec![];
    for p in &all { if ext(p, "psc") { let d = p.parent().unwrap().to_path_buf(); if !dirs.contains(&d) { dirs.push(d) } } }
    dirs.extend(a[1..].iter().cloned());
    let pex: HashMap<String, &PathBuf> = all.iter().filter(|p| ext(p, "pex")).map(|p| (p.file_stem().unwrap().to_string_lossy().to_lowercase(), p)).collect();
    let (mut same, mut diff, mut fail, mut funcs, mut fsame, mut stale) = (0, 0, 0, 0, 0, 0);
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    let verbose = std::env::var("V").is_ok();
    for p in all.iter().filter(|p| ext(p, "psc")) {
        let Some(x) = pex.get(&p.file_stem().unwrap().to_string_lossy().to_lowercase()) else { continue };
        let want = read(&std::fs::read(x).unwrap()).unwrap();
        let mut d = vec![p.parent().unwrap().to_path_buf()];
        d.extend(dirs.iter().cloned());
        let env = Env::new(&d, None);
        let r = compile(&decode_source(&std::fs::read(p).unwrap()), &p.file_name().unwrap().to_string_lossy(), &env);
        let Some(got) = r.pex else {
            fail += 1;
            let e = r.diags.iter().find(|d| !d.warn).unwrap();
            let k: String = e.msg.split('«').next().unwrap().chars().take(60).collect();
            *why.entry(k).or_default() += 1;
            if verbose { println!("ОШ {}:{}:{} {}", p.display(), e.line, e.col, e.msg); }
            continue;
        };
        let list = |o: &Object| -> BTreeMap<String, Vec<String>> {
            let mut m = BTreeMap::new();
            for (s, f) in &o.states { for (n, f) in f { m.insert(format!("{s}.{n}").to_lowercase(), [vec![format!("{:?} {} {}", f.params, f.ret, f.flags).to_lowercase()], norm(f)].concat()); } }
            for q in &o.props { for (k, f) in [("get", &q.get), ("set", &q.set)] { if let Some(f) = f { m.insert(format!("prop {}.{k}", q.name).to_lowercase(), norm(f)); } } }
            let mut vars: Vec<String> = o.vars.iter().map(|v| format!("{} {} {} {:?}", v.name, v.ty, v.uflags, v.init).to_lowercase()).collect();
            vars.sort();
            m.insert("vars".into(), vars);
            let mut props: Vec<String> = o.props.iter().map(|v| format!("{} {} {} {} {:?}", v.name, v.ty, v.uflags, v.flags, v.auto_var).to_lowercase()).collect();
            props.sort();
            m.insert("props".into(), props);
            m.insert("head".into(), vec![format!("{} {} {} {}", o.name, o.parent, o.uflags, o.auto_state).to_lowercase()]);
            m
        };
        // Строки исходника, на которых есть код: если они другие, исходник менялся после сборки .pex.
        let lines = |p: &Pex| -> HashMap<String, Vec<u16>> {
            p.debug.iter().flat_map(|d| &d.1).map(|d| {
                let mut l = d.lines.clone(); l.sort(); l.dedup();
                (if d.kind == 0 { format!("{}.{}", d.state, d.name) } else { format!("prop {}.{}", d.name, if d.kind == 1 { "get" } else { "set" }) }.to_lowercase(), l)
            }).collect()
        };
        let (lw, lg) = (lines(&want), lines(&got));
        let (w, g) = (list(&want.object), list(&got.object));
        let mut bad = 0;
        for (k, a) in &w {
            funcs += 1;
            if g.get(k) == Some(a) { fsame += 1; continue }
            if lw.get(k) != lg.get(k) || !lw.contains_key(k) { stale += 1; bad += 1; continue }
            bad += 1;
            if verbose {
                let e = vec![];
                let b = g.get(k).unwrap_or(&e);
                let i = a.iter().zip(b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
                println!("РАЗН {} {k} #{i}\n   CK: {}\n   FK: {}", p.display(), a[i.saturating_sub(1)..(i + 3).min(a.len())].join(" | "), b[i.saturating_sub(1).min(b.len())..(i + 3).min(b.len())].join(" | "));
            }
        }
        if bad == 0 && w.len() == g.len() { same += 1 } else { diff += 1 }
    }
    println!("{}: одинаковых {same}, отличий {diff}, не собралось {fail}; функций {fsame} из {funcs}, исходник изменён {stale}", a[0].display());
    for (k, n) in why { println!("   {n} × {k}"); }
}
