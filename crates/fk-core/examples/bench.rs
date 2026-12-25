//! Замер скорости: `cargo run --release --example bench -- <папка Data>`.
use fk_core::edit::Bulk;
use fk_core::query::{cells, columns, Query};
use fk_core::session::*;
use std::time::Instant;
fn t<T>(n: &str, f: impl FnOnce() -> T) -> T {
    let s = Instant::now();
    let r = f();
    println!("{n:<44} {:>7.1} мс", s.elapsed().as_secs_f64() * 1e3);
    r
}
fn main() -> anyhow::Result<()> {
    let d = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let mut s = t("загрузка", || Session::load(&d, &["Skyrim.esm".into()], ActiveSpec::New { name: "FkBench.esp".into(), light: false, version: 1.7 }, "russian"))?;
    println!("записей {}, строк списка {}", s.base.entries.len(), s.rows.len());
    t("индекс ссылок", || Refs::build(&s.base));
    t("поиск по слову", || Query::parse("sword0123").run(&s, &|_| true));
    let v = t("поиск damage>90 по всем", || Query::parse("damage>90").run(&s, &|_| true));
    println!("найдено {}", v.len());
    t("столбцы 40 000 единиц оружия", || s.rows.iter().filter(|r| &r.sig == b"WEAP").map(|r| cells(&s, r.key, &columns(*b"WEAP")[..1]).len()).sum::<usize>());
    let k: Vec<Key> = s.rows.iter().filter(|r| &r.sig == b"WEAP").take(5000).map(|r| r.key).collect();
    t("массовая правка 5000 записей", || s.bulk(&k, "Game.Damage", &Bulk::Mul(2.0)))?;
    t("отмена", || s.undo());
    t("повтор", || s.redo());
    t("одна правка", || s.edit(k[0], &[EOp::Set("Game.Damage".into(), EVal::Val(fk_core::tree::Val::Int(5)))]))?;
    t("сборка файла с самопроверкой", || s.build())?;
    t("проверка", || s.validate().len());
    Ok(())
}
