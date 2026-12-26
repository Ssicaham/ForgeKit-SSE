//! ForgeKit без окна: проверки, отчёты и сборка мода. Список команд печатает `forgekit-cli` без доводов.
#[macro_use]
extern crate fk_lang;
mod wide;
mod work;
use anyhow::{bail, Result};
use fk_core::plugin::*;
use fk_core::schema::schema;
use fk_core::tree::{decode_rec, Cx, Kind, Node};
use fk_core::{sig_str, Sig};
use rayon::prelude::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct Stat {
    total: usize,
    bad: usize,
    /// Подзаписи, не понятые схемой, → пример FormID.
    opaque: BTreeMap<String, (usize, u32)>,
}

fn opaque(n: &[Node], out: &mut Vec<Sig>) {
    for n in n {
        if let Kind::Opaque(s) = n.kind {
            out.push(s);
        }
        opaque(&n.children, out);
    }
}

fn verify(path: &Path) -> Result<bool> {
    let t = std::time::Instant::now();
    let b = Bytes::map(path)?;
    let (h, body) = Header::read(&b)?;
    let mut recs = vec![];
    walk(&b, body, |e| {
        if let Ev::Rec { h, payload, .. } = e {
            recs.push((h, payload));
        }
        Ok(())
    })?;
    let localized = h.h.flags & F_LOCALIZED != 0;
    let res: Vec<(Sig, u32, Result<Vec<Sig>, String>)> = recs
        .par_iter()
        .map(|(h, p)| {
            let r = (|| {
                let raw = if h.flags & F_COMPRESSED != 0 { inflate(p)? } else { p.to_vec() };
                let subs = split_subs(&raw)?;
                if encode_subs(&subs) != raw {
                    bail!(t!("повторная запись отличается от исходной"));
                }
                let mut v = vec![];
                if schema().supported(h.sig) {
                    let cx = Cx { localized, version: h.version, ..Cx::plain() };
                    opaque(&decode_rec(schema().get(h.sig).unwrap(), &subs, &cx).nodes, &mut v);
                }
                Ok(v)
            })();
            (h.sig, h.form_id, r.map_err(|e: anyhow::Error| format!("{e:#}")))
        })
        .collect();
    let mut st: BTreeMap<Sig, Stat> = BTreeMap::new();
    let mut ok = true;
    for (sig, id, r) in res {
        let s = st.entry(sig).or_default();
        s.total += 1;
        match r {
            Err(e) => {
                ok = false;
                s.bad += 1;
                println!("{}", tf!("  ОШИБКА {} {id:08X}: {e}", sig_str(sig)));
            }
            Ok(v) => {
                for o in v {
                    s.opaque.entry(sig_str(o)).or_insert((0, id)).0 += 1;
                }
            }
        }
    }
    println!(
        "{}", tf!("{}: версия {:.2}, записей {}, {} мс{}",
        path.file_name().unwrap_or_default().to_string_lossy(), h.version, recs.len(), t.elapsed().as_millis(),
        if localized { t!(", локализован") } else { "" }
    ));
    for (sig, s) in &st {
        if schema().supported(*sig) {
            let o: Vec<String> = s.opaque.iter().map(|(k, (n, id))| tf!("{k}×{n} (напр. {id:08X})")).collect();
            println!("  {} {:>6}  {}", sig_str(*sig), s.total, if o.is_empty() { t!("разобрано полностью").into() } else { tf!("не распознано: {}", o.join(", ")) });
        }
    }
    Ok(ok)
}

/// Самопроверка навмешей плагина: номера, связи, щели, границы ячеек.
fn navmesh(data: &Path, plugin: &str) -> Result<usize> {
    use fk_core::session::{ActiveSpec, Session};
    let all = fk_core::env::discover(data, None)?;
    let order = fk_core::env::with_masters(&all, &[plugin.to_string()]).map_err(anyhow::Error::msg)?;
    let name = order.iter().find(|n| n.eq_ignore_ascii_case(plugin)).cloned().unwrap_or(plugin.into());
    // Сам плагин не меняется: рядом с ним открывается пустой, поэтому проверить можно и файлы игры.
    let s = Session::load(data, &order, ActiveSpec::New { name: "ForgeKitCheck.esp".into(), light: false, version: 1.7 }, "english")?;
    // Удалённые и пустые проверять незачем.
    let keys: Vec<_> = s.navs_from(&name).into_iter().filter(|k| s.nav(*k).is_ok_and(|n| !n.tris.is_empty())).collect();
    let all: Vec<_> = keys.par_iter().map(|k| (*k, s.nav_flaws(*k).into_iter().filter(|f| f.kind != fk_core::navcheck::Kind::Parts).collect::<Vec<_>>())).filter(|x| !x.1.is_empty()).collect();
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for (k, v) in &all {
        println!("{}", s.describe_nested(*k));
        for f in v { println!("  {}", f.line()); *count.entry(f.kind.title()).or_default() += 1; }
    }
    println!("{}", tf!("{name}: навмешей {}, с ошибками {}; {}", keys.len(), all.len(), count.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", ")));
    Ok(all.len())
}

fn main() -> Result<()> {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    fk_lang::set(fk_core::env::language());
    if let Some(i) = a.iter().position(|x| x == "--lang").filter(|i| i + 1 < a.len()) {
        fk_lang::set(if a[i + 1] == "ru" { fk_lang::Lang::Russian } else { fk_lang::Lang::English });
        a.drain(i..i + 2);
    }
    if a.len() > 2 && a[0] == "navmesh" {
        let mut bad = 0;
        for p in &a[2..] { bad += navmesh(Path::new(&a[1]), p)? }
        std::process::exit((bad > 0) as i32);
    }
    if let Some(name) = a.first().cloned() {
        match work::Args::new(&a[1..]).map(|x| work::run(&name, &x)) {
            Ok(Some(Ok(good))) => std::process::exit(!good as i32),
            // Код 2 — команда не выполнена, 1 — выполнена и нашла ошибки.
            Ok(Some(Err(e))) => { eprintln!("{e:#}"); std::process::exit(2) }
            Ok(None) => {}
            Err(e) if name != "verify" => { eprintln!("{e:#}"); std::process::exit(2) }
            Err(_) => {}
        }
    }
    if a.len() < 2 || a[0] != "verify" {
        println!("{}", tf!("ForgeKit без окна.\n\nПроверки, файлы не меняются:\n  verify Data | Мод.esp        читаются ли плагины\n  check Data Мод.esp           ошибки плагина\n  navmesh Data Мод.esp         ошибки навмешей\n  report Data Мод.esp ОТЧЁТ    {} [--all] [--interiors] [--level N] [--out файл]\n\nСборка мода, прежние файлы копируются в backups:\n  faces Data Мод.esp           лица NPC, которых нет или которые устарели [--all]\n  lod Data Мод.esp МИР         дальняя земля [--whole] [--levels 4,8,16,32] [--no-trees]\n  seq Data Мод.esp             квесты, которые стартуют вместе с игрой\n  pack Data Мод.esp            архив BSA [--sources] [--one] [--plain]\n  texts Data Мод.esp ПАПКА     выгрузки в таблицы [имена] [--all]\n  esl Data Мод.esp             сделать плагин лёгким\n\nБольшой мир: world Data Мод.esp МИР ДЕЙСТВИЕ, вместо мира можно rooms — помещения\n  {}\n  Ячейки: правленные плагином, --cells запад,юг,восток,север или --whole\n  navmesh [--over empty|auto|all] [--covers]; join [--force]; no-… [--auto]\n  move --by восток,север[,вверх] [--what refs,navs,land,cell]; map-in ФАЙЛ [--black N --white N]\n  mesh-out, mesh-in ФАЙЛ.obj --cell x,y [--level 4]\n\nЯзык: --lang ru или --lang en. Код выхода: 0 — всё в порядке, 1 — найдены ошибки, 2 — не вышло.", work::REPORTS.join(", "), wide::ACTIONS.join(", ")));
        std::process::exit(if a.is_empty() { 0 } else { 2 });
    }
    let mut files: Vec<PathBuf> = vec![];
    for p in &a[1..] {
        let p = PathBuf::from(p);
        if p.is_dir() {
            files.extend(std::fs::read_dir(&p)?.flatten().map(|e| e.path()).filter(|p| {
                p.extension().is_some_and(|e| ["esp", "esm", "esl"].contains(&e.to_string_lossy().to_lowercase().as_str()))
            }));
        } else {
            files.push(p);
        }
    }
    files.sort();
    let mut bad = 0;
    for f in &files {
        match verify(f) {
            Ok(true) => {}
            Ok(false) => bad += 1,
            Err(e) => {
                bad += 1;
                println!("{}: {e:#}", f.display());
            }
        }
    }
    println!("{}", tf!("\nФайлов: {}, с ошибками: {bad}", files.len()));
    std::process::exit((bad > 0) as i32);
}
