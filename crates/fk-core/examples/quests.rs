//! Прогон операций 0.3 на копии настоящего мода: `quests <плагин> <папка результата>`.
use fk_core::fragments::{get_code, set_code, Slot};
use fk_core::session::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
fn walk(d: &Path, v: &mut HashMap<String, PathBuf>) {
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { walk(&p, v) } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("psc")) { v.insert(p.file_stem().unwrap().to_string_lossy().to_lowercase(), p); }
    }
}
fn main() -> anyhow::Result<()> {
    let a: Vec<PathBuf> = std::env::args().skip(1).map(Into::into).collect();
    let _ = std::fs::remove_dir_all(&a[1]);
    std::fs::create_dir_all(&a[1])?;
    let b = std::fs::read(&a[0])?;
    let (h, _) = fk_core::plugin::Header::read(&b)?;
    let mut ord = vec![];
    for m in &h.masters {
        let mut o = vec![];
        let mut x = fk_core::plugin::Header::new(false, 1.7);
        x.h.flags = 1;
        x.write(&mut o);
        std::fs::write(a[1].join(m), o)?;
        ord.push(m.clone());
    }
    let n = a[0].file_name().unwrap().to_string_lossy().to_string();
    std::fs::write(a[1].join(&n), &b)?;
    ord.push(n.clone());
    let mut s = Session::load(&a[1], &ord, ActiveSpec::Existing(n.clone()), "english")?;
    let refs = Refs::build(&s.base);
    let own = |s: &Session, sig: &[u8; 4]| { let mut v: Vec<Key> = s.active.records.iter().filter(|r| r.1.h.sig == *sig && key_plugin(*r.0) == s.active.idx).map(|r| *r.0).collect(); v.sort(); v };
    let quests = own(&s, b"QUST");
    let (mut topics, mut infos, mut links, mut moved) = (0, 0, 0, 0);
    for &q in &quests {
        let p = s.quest_parts(q, Some(&refs));
        assert_eq!(p, s.quest_parts(q, None));
        for t in s.dialog_graph(&p) {
            topics += 1;
            infos += t.infos.len();
            links += t.infos.iter().map(|i| i.links.len()).sum::<usize>();
            let v: Vec<Key> = t.infos.iter().map(|i| i.key).collect();
            // Свои реплики переставляем: последнюю вперёд и обратно.
            if v.len() > 2 && v.iter().all(|k| key_plugin(*k) == s.active.idx) && moved < 40 {
                s.move_info(t.key, v[v.len() - 1], 0)?;
                let new = s.ordered_infos(t.key);
                assert_eq!((new[0], new.len()), (v[v.len() - 1], v.len()));
                moved += 1;
            }
        }
    }
    let mut src = HashMap::new();
    let mut root = a[0].clone();
    while root.parent().is_some_and(|p| p != Path::new("/opt/corpus")) { root.pop(); }
    walk(&root, &mut src);
    let (mut frags, mut found, mut nosrc) = (0, 0, 0);
    for sig in [b"QUST", b"INFO", b"SCEN", b"PACK"] {
        for k in own(&s, sig) {
            for e in s.fragments(k).unwrap_or_default() {
                frags += 1;
                match src.get(&e.script.to_lowercase()) {
                    None => nosrc += 1,
                    Some(p) => {
                        let t = fk_core::papyrus::decode_source(&std::fs::read(p)?);
                        match get_code(&t, &e.func) {
                            Some(c) => { found += 1; assert_eq!(get_code(&set_code(&t, &e.func, &c)?, &e.func).unwrap().trim_end(), c.trim_end()); }
                            None => if std::env::var("V").is_ok() { println!("нет пометок {} {}", e.script, e.func) },
                        }
                    }
                }
            }
        }
    }
    let q = s.create(*b"QUST", "FkQuest")?;
    let tpl: Vec<Key> = own(&s, b"PACK").into_iter().filter(|k| s.int_at(*k, "PackData.Type") == Some(19)).collect();
    for (i, t) in tpl.iter().enumerate() {
        let p = s.new_package(q, &format!("FkPack{i}"))?;
        s.apply_template(p, *t)?;
    }
    let (_, t) = s.new_branch(q, "FkBranch")?;
    let i = s.create_info(t)?;
    s.set_fragment(i, Slot::Begin, "TIF_Fk_1", Some("Fragment_0"))?;
    s.edit(q, &[EOp::Add("ReferenceAlias".into())])?;
    s.set_fragment(q, Slot::Stage(10, 0), "QF_Fk", Some("Fragment_0"))?;
    s.add_alias_scripts(q, 0)?;
    let sc = s.new_scene(q, "FkScene")?;
    s.add_action(sc, 2, 0, 0)?;
    s.set_fragment(sc, Slot::PhaseEnd(0), "SF_Fk", Some("Fragment_0"))?;
    s.save(&a[1].join("bak"), false)?;
    println!("{n}: квестов {}, тем {topics}, реплик {infos}, связей {links}, перестановок {moved}; фрагментов {frags}, найдено в исходниках {found}, без исходника {nosrc}; шаблонов пакетов {}", quests.len(), tpl.len());
    Ok(())
}
