//! Все русские строки программы переведены: в исходниках не осталось голых, в таблице — пустых и лишних.
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

fn sources(d: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(d).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out)
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p)
        }
    }
}
/// Строковые литералы без комментариев и тестовых модулей: строка файла, что стоит перед литералом, и сам литерал.
fn literals(s: &str) -> Vec<(usize, String, String)> {
    let s = &s[..s.find("#[cfg(test)]\nmod tests").unwrap_or(s.len())];
    let b: Vec<char> = s.chars().collect();
    let (mut out, mut i, mut line) = (vec![], 0, 1);
    while i < b.len() {
        match b[i] {
            '\n' => {
                line += 1;
                i += 1;
            }
            '/' if b.get(i + 1) == Some(&'/') => {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
            }
            // Символ в апострофах; у времени жизни второго апострофа нет.
            '\'' if b.get(i + 1) == Some(&'\\') => {
                i += 3;
                while i < b.len() && b[i] != '\'' {
                    i += 1;
                }
                i += 1;
            }
            '\'' if b.get(i + 2) == Some(&'\'') => i += 3,
            '"' => {
                let hashes = b[..i].iter().rev().take_while(|c| **c == '#').count();
                let raw = b[..i - hashes].last() == Some(&'r');
                let (from, at) = (i + 1, line);
                i += 1;
                while i < b.len() {
                    match b[i] {
                        '\\' if !raw => {
                            line += (b.get(i + 1) == Some(&'\n')) as usize;
                            i += 1;
                        }
                        '"' if !raw || b[i + 1..].iter().take(hashes).filter(|c| **c == '#').count() == hashes => break,
                        c => line += (c == '\n') as usize,
                    }
                    i += 1;
                }
                let before: String = b[from.saturating_sub(25)..from - 1].iter().collect();
                out.push((at, before, b[from..i.min(b.len())].iter().collect()));
                i += 1;
            }
            _ => i += 1,
        }
    }
    out
}

#[test]
fn every_russian_string_goes_through_translation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = vec![];
    for c in ["fk-app", "fk-core", "fk-model", "fk-render", "fk-physics", "fk-cli"] {
        sources(&root.join(c).join("src"), &mut files);
    }
    let mut bare: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for f in &files {
        for (line, before, l) in literals(&std::fs::read_to_string(f).unwrap()) {
            // Имена для самого egui на экран не попадают.
            let id = ["id_salt(", "id_salt((", "Id::unique(", "Panel::bottom(", "Grid::new("].iter().any(|x| before.trim_end().ends_with(x));
            if !fk_lang::russian(&l) || before.ends_with("t!(") || before.ends_with("tf!(") || id {
                continue;
            }
            bare.entry(f.strip_prefix(root).unwrap().display().to_string().replace('\\', "/")).or_default().push(format!("{line}: {l}"));
        }
    }
    // Таблицы-константы: их строки переводит `fk_lang::tr` при показе. Новые места сюда добавляются осознанно.
    let known = [("fk-app/src/dialogs.rs", 2), ("fk-app/src/editor.rs", 9), ("fk-app/src/editor/landmode.rs", 14), ("fk-app/src/lib.rs", 2), ("fk-core/src/export.rs", 21), ("fk-core/src/query.rs", 55)];
    for (f, v) in &bare {
        let n = known.iter().find(|k| k.0 == f).map_or(0, |k| k.1);
        assert_eq!(v.len(), n, "{f}: строки без перевода\n{}", v.join("\n"));
        for l in v {
            let t = l.split_once(": ").unwrap().1;
            assert!(fk_lang::in_english(t).is_some() || ["тип", "мод", "кс", "Language / Язык", "Русский"].contains(&t), "{f}: нет перевода «{t}»");
        }
    }
}

#[test]
fn table_is_clean() {
    let mut seen = HashSet::new();
    let marks = |s: &str| {
        let mut v: Vec<String> = s.split('{').skip(1).filter_map(|x| x.split_once('}')).map(|x| x.0.to_string()).collect();
        v.sort();
        v
    };
    for (i, l) in include_str!("../en.txt").lines().enumerate().filter(|(_, l)| !l.starts_with('#')) {
        let (a, b) = l.split_once('\t').unwrap_or_else(|| panic!("строка {}: нет табуляции", i + 1));
        assert!(!b.trim().is_empty() && !fk_lang::russian(b), "строка {}: {b}", i + 1);
        assert!(seen.insert(a), "строка {}: повтор «{a}»", i + 1);
        assert_eq!(marks(a), marks(b), "строка {}: подстановки", i + 1);
        assert_eq!((a.starts_with(' '), a.ends_with(' ')), (b.starts_with(' '), b.ends_with(' ')), "строка {}: пробелы по краям", i + 1);
    }
}

#[test]
fn every_schema_label_is_translated() {
    let d = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().join("fk-core/schema");
    let mut miss = BTreeSet::new();
    for f in ["skyrimse.txt", "generated.txt", "enums_gen.txt"] {
        for l in std::fs::read_to_string(d.join(f)).unwrap().lines().filter(|l| !l.trim_start().starts_with('#')) {
            miss.extend(l.split('"').skip(1).step_by(2).filter(|t| fk_lang::russian(t) && fk_lang::label(t).is_none()).map(String::from));
        }
    }
    assert!(miss.is_empty(), "{miss:#?}");
}

#[test]
fn languages_switch() {
    use fk_lang::{by_system, label, set, t, tf, tr, Lang};
    assert_eq!([by_system("ru-RU"), by_system("uk"), by_system("de-DE")], [Lang::Russian, Lang::Russian, Lang::English]);
    let n = 3;
    assert_eq!((t!("Сохранить"), tf!("Применить к {n}")), ("Сохранить", "Применить к 3".to_string()));
    set(Lang::English);
    assert_eq!((t!("Сохранить"), tf!("Применить к {n}")), ("Save", "Apply to 3".to_string()));
    assert_eq!((tr("Предметы"), label("Поворот"), tr("Поворот")), ("Items", Some("Rotation"), "Rotate"));
    set(Lang::Russian);
}
