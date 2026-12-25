//! Сверка с компилятором Creation Kit: `papyrus/FkOracle.pex` и `FkScope.pex` собраны им из одноимённых `.psc`.
use fk_core::papyrus::{compile, Env};
use fk_core::pexfile::*;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// Команды без оглядки на номера временных переменных: каждая запись во временную даёт новый номер.
fn norm(f: &Func) -> Vec<String> {
    let mut map: HashMap<&str, usize> = HashMap::new();
    let mut n = 0;
    f.code
        .iter()
        .map(|i| {
            let name = OPS[i.op as usize].0;
            let dst = match name {
                "callmethod" | "callstatic" | "propget" => Some(2),
                "callparent" | "array_find" | "array_rfind" => Some(1),
                "nop" | "jmp" | "jmpt" | "jmpf" | "return" | "propset" | "array_set" => None,
                _ => Some(0),
            };
            let old = map.clone();
            let mut out = vec![name.to_string()];
            for (k, a) in i.args.iter().chain(&i.extra).enumerate() {
                out.push(match a {
                    V::Id(s) if s.starts_with("::temp") && Some(k) == dst => {
                        n += 1;
                        map.insert(s, n);
                        format!("t{n}")
                    }
                    V::Id(s) if s.starts_with("::temp") => old.get(s.as_str()).map_or("t?".into(), |x| format!("t{x}")),
                    V::Id(s) if s.starts_with("::mangled_") => s.trim_start_matches("::mangled_").rsplit_once('_').unwrap().0.to_lowercase(),
                    V::Id(s) => s.to_lowercase(),
                    // CK заменяет строку прежней, если они различаются только регистром. Мы пишем как в исходнике.
                    V::Str(s) => format!("{:?}", s.to_lowercase()),
                    x => format!("{x:?}"),
                });
            }
            out.join(" ")
        })
        .collect()
}
fn functions(o: &Object) -> BTreeMap<String, Vec<String>> {
    let mut m = BTreeMap::new();
    for (s, f) in &o.states {
        for (n, f) in f {
            let head = format!("{:?} {} {}", f.params, f.ret, f.flags).to_lowercase();
            m.insert(format!("{s}.{n}").to_lowercase(), [vec![head], norm(f)].concat());
        }
    }
    m
}

#[test]
fn hard_cases_match_the_creation_kit_compiler() {
    same_as_creation_kit("FkOracle");
}

/// Имя переменной совпадает со свойством; переменная используется выше объявления.
#[test]
fn names_mean_the_same_as_in_the_creation_kit() {
    same_as_creation_kit("FkScope");
}

fn same_as_creation_kit(name: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/papyrus");
    let want = read(&std::fs::read(dir.join(format!("{name}.pex"))).unwrap()).unwrap();
    let mut env = Env::new(&[dir.clone()], None);
    env.ck_exact = true;
    let r = compile(&std::fs::read_to_string(dir.join(format!("{name}.psc"))).unwrap(), &format!("{name}.psc"), &env);
    let got = r.pex.unwrap_or_else(|| panic!("{:#?}", r.diags));
    let (w, g) = (functions(&want.object), functions(&got.object));
    let mut bad = vec![];
    for (k, a) in &w {
        let b = g.get(k).cloned().unwrap_or_default();
        if *a != b {
            let i = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
            bad.push(format!("{k}, команда {i}\n   CK: {}\n   мы: {}", a[i.saturating_sub(1)..(i + 5).min(a.len())].join(" | "), b[i.saturating_sub(1).min(b.len())..(i + 5).min(b.len())].join(" | ")));
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
    assert_eq!(w.len(), g.len());
    let vars = |o: &Object| {
        let mut v: Vec<String> = o.vars.iter().map(|v| format!("{} {} {} {:?}", v.name, v.ty, v.uflags, v.init).to_lowercase()).collect();
        v.sort();
        v
    };
    let props = |o: &Object| {
        let mut v: Vec<String> = o.props.iter().map(|v| format!("{} {} {} {} {:?}", v.name, v.ty, v.uflags, v.flags, v.auto_var).to_lowercase()).collect();
        v.sort();
        v
    };
    assert_eq!((vars(&want.object), props(&want.object)), (vars(&got.object), props(&got.object)));
    let states = |o: &Object| {
        let mut v: Vec<String> = o.states.iter().map(|s| s.0.to_lowercase()).collect();
        v.sort();
        (v, o.auto_state.to_lowercase(), o.uflags, o.parent.to_lowercase(), o.doc.clone())
    };
    assert_eq!(states(&want.object), states(&got.object));
}

/// Отличия от CK, сделанные намеренно: там, где он ошибается.
#[test]
fn creation_kit_mistakes_are_not_repeated() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/papyrus");
    let env = Env::new(&[dir], None);
    let build = |body: &str| {
        let r = compile(&format!("ScriptName T extends FkBase\nFkBase Function Give()\n  Return self\nEndFunction\nBool Function F(FkBase k, Int[] a, FkBase[] b)\n  {body}\n  Return False\nEndFunction\n"), "T.psc", &env);
        let p = r.pex.unwrap_or_else(|| panic!("{body}: {:?}", r.diags));
        assert_eq!(read(&write(&p).unwrap()).unwrap(), p);
        functions(&p.object)[".f"].clone()
    };
    // CK сравнивает None с None, и условие никогда не выполняется.
    let c = build("If None != k\n    Work()\n  EndIf");
    assert!(c.iter().any(|x| x.starts_with("cmp_eq") && x.ends_with(" k")), "{c:#?}");
    // CK вызывает Give() дважды.
    let c = build("Give().Full += 1");
    assert_eq!(c.iter().filter(|x| x.contains(" give ")).count(), 1, "{c:#?}");
    // CK такого не принимает, а на втором примере падает.
    let c = build("a[1] += 3");
    assert!(c.iter().any(|x| x.starts_with("array_get")) && c.iter().any(|x| x.starts_with("array_set")), "{c:#?}");
    let c = build("b[a[0]].Count += 1");
    assert_eq!(c.iter().filter(|x| x.starts_with("array_get")).count(), 2, "{c:#?}");
    // Текст остаётся таким, каким его написали.
    let r = compile("ScriptName T extends FkBase\nFunction F()\n  Notify(\"NONE\")\n  Notify()\nEndFunction\n", "T.psc", &env).pex.unwrap();
    let s: Vec<&V> = r.object.states[0].1.iter().find(|f| f.0 == "F").unwrap().1.code.iter().filter_map(|i| i.extra.first()).collect();
    assert_eq!(s, [&V::Str("NONE".into()), &V::Str("none".into())]);
}

/// Где CK молчит, мы предупреждаем; где он отказывает, отказываем и мы.
#[test]
fn confusing_names_are_reported() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/papyrus");
    let env = Env::new(&[dir], None);
    let run = |body: &str| {
        let r = compile(&format!("ScriptName T extends FkScopeBase\n{body}\n"), "T.psc", &env);
        (r.pex.is_some(), r.diags.iter().map(|d| (d.line, d.warn, d.msg.clone())).collect::<Vec<_>>())
    };
    let clash = |body: &str, line: u32| {
        let (ok, d) = run(body);
        assert!(ok && d.len() == 1 && d[0].0 == line && d[0].1 && d[0].2.contains("совпадает со свойством"), "{body}: {d:?}");
    };
    clash("Int Function F(Int a)\n  Int auto1 = a\n  Return auto1\nEndFunction", 3);
    clash("Int Function F(Int auto1)\n  Return auto1\nEndFunction", 2);
    clash("Int full", 2);
    // В глобальной функции свойств нет, и путать нечего.
    assert_eq!(run("Int Function F(Int auto1) Global\n  Int full = auto1\n  Return full\nEndFunction"), (true, vec![]));
    let (ok, d) = run("Int Function F(Int a)\n  Int r = b\n  Int b = a\n  Return r + b\nEndFunction");
    assert!(ok && d.len() == 1 && d[0].0 == 4 && d[0].2.contains("выше своего объявления"), "{d:?}");
    for bad in [
        "Int count\nInt Function F(Int count)\n  Return count\nEndFunction",
        "Int count\nInt Function F(Int count) Global\n  Return count\nEndFunction",
        "Int Property Mine Auto\nInt Function F()\n  Int mine = 1\n  Return mine\nEndFunction",
        "Int Function F(Int a)\n  If a > 0\n    Int b = a\n  EndIf\n  Return b\nEndFunction",
        "Int Function F(Int a)\n  Int b = 1\n  If a > 0\n    Int b = a\n  EndIf\n  Return b\nEndFunction",
        "Int Function F(Int a)\n  Int b = 1\n  Int b = 2\n  Return b\nEndFunction",
    ] {
        assert!(!run(bad).0, "{bad}");
    }
}

/// Скрипту без родителя CK добавляет пустые события смены состояния, остальным — нет.
/// Проверено на 1932 чужих собранных скриптах: 4 без родителя, 1928 с родителем.
#[test]
fn parentless_scripts_get_state_events() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/papyrus");
    let env = Env::new(&[dir], None);
    let names = |src: &str| {
        let p = compile(src, "T.psc", &env).pex.unwrap();
        let mut v: Vec<String> = p.object.states[0].1.iter().map(|f| f.0.to_lowercase()).collect();
        v.sort();
        v
    };
    let all = ["getstate", "gotostate", "onbeginstate", "onendstate"];
    assert_eq!(names("ScriptName T\n"), all);
    assert_eq!(names("ScriptName T\nEvent OnBeginState()\n  GotoState(\"\")\nEndEvent\n"), all);
    assert_eq!(names("ScriptName T extends FkScopeBase\n"), all[..2]);
}
