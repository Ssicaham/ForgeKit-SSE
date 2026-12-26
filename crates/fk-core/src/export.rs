//! Выгрузки меню File → Export и Character из CK: таблицы с табуляцией.
//!
//! Столбцы диалогов, сцен и расстановки — как в CK. У остальных таблиц они свои.
use crate::plugin::*;
use crate::quest::text as plain;
use crate::session::*;
use crate::text::Table;
use crate::tree::{self, find, Kind, Node, Val};
use crate::voice::{Cast, Line, Voices, EMOTIONS};
use crate::Sig;
use anyhow::Result;
use rayon::prelude::*;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum What {
    Cells,
    Forms,
    Dialogue,
    Stages,
    Objectives,
    Names,
    Topics,
    Settings,
    Books,
    Descriptions,
    Ranks,
    Messages,
    ActorValues,
    Ammo,
    BodyParts,
    Placed,
    Markers,
    NonMenu,
    Voices,
    Relations,
    Scenes,
    VoiceTotals,
}
/// Выгрузка, её название здесь и в CK.
pub const ALL: [(What, &str, &str); 22] = [
    (What::Dialogue, "Диалоги", "Export ▸ Dialogue"),
    (What::Scenes, "Реплики сцен", "Export Scene Scripts"),
    (What::Topics, "Темы диалогов", "Export ▸ Topics"),
    (What::NonMenu, "Озвучка вне меню диалога", "Export ▸ Non-Menu Dialogue Voice List"),
    (What::VoiceTotals, "Озвучка по квестам", "Quest Voice Asset Totals"),
    (What::Voices, "NPC и их голоса", "Export ▸ Actors/Voice Types"),
    (What::Relations, "Отношения NPC", "Export Relationship Data"),
    (What::Stages, "Стадии квестов", "Export ▸ Quest Stages"),
    (What::Objectives, "Цели квестов", "Export ▸ Quest Objectives"),
    (What::Names, "Имена", "Export ▸ Names"),
    (What::Descriptions, "Описания", "Export ▸ Descriptions"),
    (What::Books, "Книги", "Export ▸ Books"),
    (What::Messages, "Сообщения", "Export ▸ Messages"),
    (What::Ranks, "Ранги фракций", "Export ▸ Faction Rank Names"),
    (What::Settings, "Игровые настройки", "Export ▸ Game Settings"),
    (What::ActorValues, "Навыки и параметры", "Export ▸ Actor Values"),
    (What::Ammo, "Боеприпасы", "Export ▸ Ammo"),
    (What::BodyParts, "Части тела", "Export ▸ Body Part Data"),
    (What::Cells, "Внешние ячейки и команды перехода", "Export ▸ Exterior Cell COC Data"),
    (What::Markers, "Маркеры карты", "Output MapMarker Data"),
    (What::Placed, "Объекты открытой ячейки", "Export ▸ Ref Placements"),
    (What::Forms, "Все поля всех записей", "Export ▸ Form Component Data"),
];

/// Маркеры карты: что написано на карте, какой значок, видно ли сразу и где стоит.
pub fn markers(s: &Session, mine: bool) -> String {
    let mut t = Table::new(&["FORM ID", "EDITOR ID", "NAME", "TYPE", "FLAGS", "WORLD", "CELL X", "CELL Y", "X", "Y", "Z"]);
    let scope = if mine { crate::reports::Scope::Mine } else { crate::reports::Scope::All };
    let mut v: Vec<_> = s.all_placed(scope).into_iter().filter(|p| p.base == Some(crate::place::builtin::MAP_MARKER)).collect();
    v.sort_by_key(|p| p.key);
    for p in v {
        let Ok((n, d)) = s.decode_winner(p.key) else { continue };
        let r = R { s, k: p.key, p: n, n: d.nodes.clone() };
        let g = p.spot.grid();
        let world = s.world_of(p.cell);
        // Внутри клеток нет: там стоят маркеры-заготовки без места на карте.
        let grid = |x: i32| if world.is_some() { x.to_string() } else { String::new() };
        t.row(&[s.form_id(p.key), p.edid.clone(), r.at("Name"), r.at("TNAM.Type"), r.at("MapFlags"), edid(s, world.or(Some(p.cell))), grid(g.0), grid(g.1), format!("{:.0}", p.spot.pos[0]), format!("{:.0}", p.spot.pos[1]), format!("{:.0}", p.spot.pos[2])]);
    }
    t.0
}

/// Записать таблицу: UTF-8 с меткой, иначе табличные программы путают кириллицу.
pub fn write(to: &Path, t: &str) -> Result<()> {
    write_atomic(to, &[b"\xEF\xBB\xBF", t.as_bytes()].concat())
}

struct R<'a> {
    s: &'a Session,
    k: Key,
    p: u16,
    n: Vec<Node>,
}
impl<'a> R<'a> {
    fn new(s: &'a Session, k: Key) -> Option<R<'a>> {
        let (p, d) = s.decode_winner(k).ok()?;
        Some(R { s, k, p, n: d.nodes })
    }
    /// Значение поля так, как его показывает программа; ссылка — именем записи.
    fn show(&self, n: Option<&Node>) -> String {
        match n.map(|n| &n.kind) {
            Some(Kind::Leaf(_, v @ (Val::Str(_) | Val::LStr(..)))) => plain(v).unwrap_or_default(),
            Some(Kind::Leaf(_, Val::Form(f))) => self.s.global(self.p, *f).map_or(String::new(), |k| name(self.s, k)),
            Some(Kind::Leaf(_, Val::Bytes(b))) => tf!("{} байт", b.len()),
            Some(Kind::Leaf(t, v)) => self.s.fmt_val(self.p, t, v),
            _ => String::new(),
        }
    }
    fn at(&self, path: &str) -> String {
        self.show(find(&self.n, path))
    }
    fn list(&self, path: &str) -> &[Node] {
        find(&self.n, path).map_or(&[], |n| &n.children)
    }
    fn of(&self, n: &Node, path: &str) -> String {
        self.show(find(&n.children, path))
    }
    fn id(&self) -> [String; 2] {
        [self.s.form_id(self.k), edid(self.s, Some(self.k))]
    }
}
fn edid(s: &Session, k: Option<Key>) -> String {
    k.and_then(|k| s.row(k)).map_or(String::new(), |r| r.edid.to_string())
}
/// EditorID, а если его нет — номер.
fn name(s: &Session, k: Key) -> String {
    let e = edid(s, Some(k));
    if e.is_empty() { s.form_id(k) } else { e }
}

/// Реплики: по строке на каждый голос, как в CK.
pub fn lines(s: &Session, list: &[(&Line, &Voices)], have: &(dyn Fn(&Line, Key) -> bool + Sync)) -> String {
    let mut t = Table::new(&["SPEAKER", "NPCID", "RACE", "VOICE TYPE", "QUEST", "BRANCH", "CATEGORY", "SUBTYPE", "TOPIC", "TOPICINFO", "RESPONSE INDEX", "FILENAME", "FULL PATH", "FILE FOUND", "TOPIC TEXT", "PROMPT", "RESPONSE TEXT", "EMOTION", "SCRIPT NOTES"]);
    let mut topic: Option<(Key, [String; 6])> = None;
    for (l, v) in list {
        if topic.as_ref().is_none_or(|x| x.0 != l.topic) {
            let r = R::new(s, l.topic);
            let g = |p: &str| r.as_ref().map_or(String::new(), |r| r.at(p));
            topic = Some((l.topic, [edid(s, l.quest), g("Branch"), g("Data.Category"), g("Data.Subtype"), name(s, l.topic), g("Name")]));
        }
        let [quest, branch, category, subtype, tid, ttext] = &topic.as_ref().unwrap().1;
        let one = (v.people.len() == 1).then(|| v.people[0]);
        let race = one.map_or(String::new(), |k| s.form_of(k, "Race").map_or(String::new(), |r| edid(s, Some(r))));
        let row = |voice: Option<Key>| -> Vec<String> {
            let dir = voice.map_or(String::new(), |v| s.voice_dir(l.info, v));
            vec![
                one.map_or(String::new(), |k| s.row(k).map_or(String::new(), |r| if r.name.is_empty() { r.edid.to_string() } else { r.name.to_string() })), one.map_or(String::new(), |k| name(s, k)), race.clone(), edid(s, voice), quest.clone(), branch.clone(), category.clone(), subtype.clone(), tid.clone(), s.form_id(l.info), l.number.to_string(),
                format!("{}.fuz", l.stem), if dir.is_empty() { dir } else { format!("Data\\{dir}\\{}.fuz", l.stem) }, voice.map_or(String::new(), |v| if have(l, v) { "Y".into() } else { "N".into() }), ttext.clone(), if l.prompt == *ttext { String::new() } else { l.prompt.clone() }, l.text.clone(),
                format!("{} {}", EMOTIONS.get(l.emotion as usize).copied().unwrap_or("?"), l.force), l.notes.clone(),
            ]
        };
        if v.list.is_empty() { t.row(&row(None)) }
        for x in &v.list { t.row(&row(Some(*x))) }
    }
    t.0
}
/// Расстановка: столбцы CK.
pub fn placed(s: &Session, list: &[Key]) -> String {
    let mut t = Table::new(&["Object", "Pos X", "Pos Y", "Pos Z", "Rot X", "Rot Y", "Rot Z", "Scale", "REFERENCE ID", "REFERENCE NAME"]);
    for p in list.iter().filter_map(|k| s.placed(*k)) {
        let mut v = vec![p.base.map_or(String::new(), |b| name(s, b))];
        v.extend(p.spot.pos.iter().map(|x| format!("{x:.4}")));
        v.extend(p.spot.rot.iter().map(|x| format!("{:.4}", x.to_degrees())));
        v.extend([format!("{:.4}", p.spot.scale), s.form_id(p.key), p.edid]);
        t.row(&v);
    }
    t.0
}

/// Собрать таблицу. `mine` — только записи активного плагина, `here` — объекты для расстановки.
pub fn table(s: &Session, what: What, mine: bool, here: &[Key], have: &(dyn Fn(&Line, Key) -> bool + Sync)) -> String {
    let keys = |sig: &Sig| -> Vec<Key> {
        let mut v: Vec<&Row> = s.rows.iter().filter(|r| r.alive && r.sig == *sig && (!mine || s.active.records.contains_key(&r.key))).collect();
        v.sort_by(|a, b| a.edid.to_lowercase().cmp(&b.edid.to_lowercase()));
        v.into_iter().map(|r| r.key).collect()
    };
    // Разбор идёт на всех ядрах, порядок строк при этом сохраняется.
    let each = |head: &[&str], sig: &Sig, f: &(dyn Fn(&R) -> Vec<Vec<String>> + Sync)| -> String {
        let mut t = Table::new(head);
        let rows: Vec<Vec<Vec<String>>> = keys(sig).par_iter().map(|k| R::new(s, *k).map_or(vec![], |r| f(&r))).collect();
        rows.iter().flatten().for_each(|r| t.row(r));
        t.0
    };
    let fields = |sig: &Sig, head: &[&str], paths: &[&str]| {
        let h: Vec<&str> = ["FORM ID", "EDITOR ID"].into_iter().chain(head.iter().copied()).collect();
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        each(&h, sig, &move |r| vec![r.id().into_iter().chain(paths.iter().map(|p| r.at(p))).collect()])
    };
    let texts = |path: &str, head: &str| {
        let mut t = Table::new(&["FORM ID", "EDITOR ID", "TYPE", head]);
        for x in s.texts(mine).into_iter().filter(|x| x.path == path) {
            let sig = s.sig_of(x.key).map_or(String::new(), crate::sig_str);
            t.row(&[s.form_id(x.key), edid(s, Some(x.key)), sig, x.text]);
        }
        t.0
    };
    let spoken = || -> (Cast, Vec<(Line, Voices)>) {
        let c = Cast::new(s);
        let infos: Vec<Key> = s.infos(None).into_iter().filter(|k| !mine || s.active.records.contains_key(k)).collect();
        let v = infos.par_iter().flat_map_iter(|k| { let l = s.lines(*k); let v = if l.is_empty() { Voices::default() } else { c.voices(s, *k) }; l.into_iter().map(move |l| (l, v.clone())) }).collect();
        (c, v)
    };
    match what {
        What::Dialogue => { let (_, v) = spoken(); lines(s, &v.iter().map(|x| (&x.0, &x.1)).collect::<Vec<_>>(), have) }
        What::NonMenu => {
            // Меню диалога — вкладки Player Dialogue и Favor Dialogue.
            let (_, v) = spoken();
            let mut t = Table::new(&["VOICE TYPE", "FILENAME", "FULL PATH", "FILE FOUND", "RESPONSE TEXT"]);
            for (l, v) in v.iter().filter(|x| s.int_at(x.0.topic, "Data.Category").is_some_and(|c| c > 1)) {
                for k in &v.list { t.row(&[edid(s, Some(*k)), format!("{}.fuz", l.stem), format!("Data\\{}\\{}.fuz", s.voice_dir(l.info, *k), l.stem), if have(l, *k) { "Y".into() } else { "N".into() }, l.text.clone()]) }
            }
            t.0
        }
        What::VoiceTotals => {
            let (_, v) = spoken();
            let mut by: std::collections::BTreeMap<String, [usize; 5]> = Default::default();
            for (l, v) in &v {
                let e = by.entry(l.quest.map_or(t!("(без квеста)").into(), |q| name(s, q))).or_default();
                let ready = v.list.iter().filter(|k| have(l, **k)).count();
                [1, l.text.split_whitespace().count(), v.list.len(), ready, !v.known as usize].iter().enumerate().for_each(|(i, x)| e[i] += x);
            }
            let mut t = Table::new(&["QUEST", "LINES", "WORDS", "VOICE FILES", "FOUND", "MISSING", "UNKNOWN SPEAKER"]);
            for (q, e) in by { t.row(&[q, e[0].to_string(), e[1].to_string(), e[2].to_string(), e[3].to_string(), (e[2] - e[3]).to_string(), e[4].to_string()]) }
            t.0
        }
        What::Scenes => scenes(s, &keys(b"SCEN"), have),
        What::Topics => each(&["FORM ID", "EDITOR ID", "QUEST", "BRANCH", "CATEGORY", "SUBTYPE", "PRIORITY", "TOPIC TEXT"], b"DIAL", &|r| vec![r.id().into_iter().chain(["Quest", "Branch", "Data.Category", "Data.Subtype", "Priority", "Name"].iter().map(|p| r.at(p))).collect()]),
        What::Voices => {
            let c = Cast::new(s);
            each(&["FORM ID", "EDITOR ID", "NAME", "RACE", "SEX", "VOICE TYPE"], b"NPC_", &|r| {
                let sex = if s.int_at(r.k, "Config.Flags").unwrap_or(0) & 1 != 0 { "Female" } else { "Male" };
                let v = c.of(r.k).iter().map(|v| edid(s, Some(*v))).collect::<Vec<_>>().join(", ");
                let [a, b] = r.id();
                vec![vec![a, b, r.at("Name"), r.at("Race"), sex.into(), v]]
            })
        }
        What::Relations => fields(b"RELA", &["PARENT", "CHILD", "RANK", "FLAGS", "ASSOCIATION"], &["Data.Parent", "Data.Child", "Data.Rank", "Data.Flags", "Data.AssociationType"]),
        What::Stages => each(&["QUEST", "QUEST NAME", "STAGE", "FLAGS", "ENTRY", "ENTRY FLAGS", "CONDITIONS", "LOG ENTRY"], b"QUST", &|r| r.list("Stages").iter().flat_map(|x| {
            let head = [edid(s, Some(r.k)), r.at("Name"), r.of(x, "StageIndex.StageIndex"), r.of(x, "StageIndex.Flags")];
            let l = find(&x.children, "LogEntries").map_or(&[][..], |n| &n.children);
            let mut v: Vec<Vec<String>> = l.iter().enumerate().map(|(i, e)| head.iter().cloned().chain([(i + 1).to_string(), r.of(e, "StageFlags"), find(&e.children, "Conditions").map_or(0, |n| n.children.len()).to_string(), r.of(e, "LogEntry")]).collect()).collect();
            if v.is_empty() { v.push(head.iter().cloned().chain(std::iter::repeat_n(String::new(), 4)).collect()) }
            v
        }).collect()),
        What::Objectives => each(&["QUEST", "QUEST NAME", "INDEX", "DISPLAY TEXT", "TARGETS"], b"QUST", &|r| {
            let names: std::collections::HashMap<i64, String> = s.aliases(r.k).into_iter().map(|a| (a.0, a.1)).collect();
            r.list("Objectives").iter().map(|x| {
                let to = find(&x.children, "Targets").map_or(&[][..], |n| &n.children).iter().filter_map(|t| if let Some(Val::Int(i)) = find(&t.children, "Target.Alias").and_then(|n| n.val()) { Some(names.get(i).cloned().unwrap_or_else(|| i.to_string())) } else { None }).collect::<Vec<_>>().join(", ");
                vec![edid(s, Some(r.k)), r.at("Name"), r.of(x, "ObjectiveIndex"), r.of(x, "DisplayText"), to]
            }).collect()
        }),
        What::Names => texts("Name", "NAME"),
        What::Descriptions => texts("Description", "DESCRIPTION"),
        What::Settings => fields(b"GMST", &["VALUE"], &["Value"]),
        What::Books => fields(b"BOOK", &["NAME", "DESCRIPTION", "TEXT"], &["Name", "Description", "Text"]),
        What::Messages => each(&["FORM ID", "EDITOR ID", "TITLE", "FLAGS", "TEXT", "BUTTONS"], b"MESG", &|r| {
            let b = r.list("MenuButtons").iter().map(|b| r.of(b, "ButtonText")).collect::<Vec<_>>().join(" | ");
            vec![r.id().into_iter().chain([r.at("Name"), r.at("Flags"), r.at("Description"), b]).collect()]
        }),
        What::Ranks => each(&["FORM ID", "EDITOR ID", "RANK", "MALE TITLE", "FEMALE TITLE"], b"FACT", &|r| r.list("Ranks").iter().map(|x| r.id().into_iter().chain([r.of(x, "Rank"), r.of(x, "MaleTitle"), r.of(x, "FemaleTitle")]).collect()).collect()),
        What::ActorValues => fields(b"AVIF", &["NAME", "ABBREVIATION", "CATEGORY", "USE MULT", "USE OFFSET", "IMPROVE MULT", "IMPROVE OFFSET", "DESCRIPTION"], &["Name", "Abbreviation", "SkillCategory", "Skill.SkillUseMult", "Skill.SkillOffsetMult", "Skill.SkillImproveMult", "Skill.SkillImproveOffset", "Description"]),
        What::Ammo => fields(b"AMMO", &["NAME", "DAMAGE", "VALUE", "WEIGHT", "PROJECTILE", "FLAGS"], &["Name", "Data.Damage", "Data.Value", "Data.Weight", "Data.Projectile", "Data.Flags"]),
        What::BodyParts => each(&["FORM ID", "EDITOR ID", "PART", "FIELD", "VALUE"], b"BPTD", &|r| r.list("BodyParts").iter().flat_map(|x| {
            let part = [r.of(x, "PartName"), r.of(x, "PartNode")].into_iter().find(|t| !t.is_empty()).unwrap_or_default();
            let mut v = vec![];
            tree::leaves(&x.children, &mut |p, n| { let t = r.show(Some(n)); if !t.is_empty() { v.push(r.id().into_iter().chain([part.clone(), p.to_string(), t]).collect::<Vec<_>>()) } });
            v
        }).collect()),
        What::Cells => {
            let mut t = Table::new(&["WORLD", "X", "Y", "FORM ID", "EDITOR ID", "NAME", "COMMAND"]);
            for w in &s.map().worlds {
                let world = name(s, w.key);
                for (g, c) in w.grid.iter().filter(|x| !mine || s.active.records.contains_key(x.1)) {
                    let e = edid(s, Some(*c));
                    t.row(&[world.clone(), g.0.to_string(), g.1.to_string(), s.form_id(*c), e.clone(), s.row(*c).map_or(String::new(), |r| r.name.to_string()), if e.is_empty() { format!("cow {world} {} {}", g.0, g.1) } else { format!("coc {e}") }]);
                }
            }
            t.0
        }
        What::Placed => placed(s, here),
        What::Markers => markers(s, mine),
        What::Forms => {
            let mut t = Table::new(&["TYPE", "FORM ID", "EDITOR ID", "FIELD", "VALUE"]);
            let list: Vec<&Row> = s.rows.iter().filter(|r| r.alive && !matches!(&r.sig, b"CELL" | b"WRLD") && (!mine || s.active.records.contains_key(&r.key))).collect();
            let v: Vec<Vec<Vec<String>>> = list.par_iter().map(|x| {
                let Some(r) = R::new(s, x.key) else { return vec![] };
                let mut v = vec![];
                let [a, b] = r.id();
                tree::leaves(&r.n, &mut |p, n| { let val = r.show(Some(n)); if !val.is_empty() { v.push(vec![crate::sig_str(x.sig), a.clone(), b.clone(), p.to_string(), val]) } });
                v
            }).collect();
            v.iter().flatten().for_each(|r| t.row(r));
            t.0
        }
    }
}
/// Реплики сцен по фазам: столбцы CK.
fn scenes(s: &Session, list: &[Key], have: &(dyn Fn(&Line, Key) -> bool + Sync)) -> String {
    let cast = Cast::new(s);
    let mut t = Table::new(&["LINE ID", "QUEST", "SCENE", "ALIAS", "VOICE TYPE", "FILENAME", "RESPONSE TEXT", "SUPPORTING DIALOGUE", "EMOTION", "SCRIPT NOTES", "HEADTRACK TARGET", "SCENE PHASE", "FILE FOUND"]);
    let rows: Vec<Vec<Vec<String>>> = list.par_iter().map(|&k| {
        let Some(r) = R::new(s, k) else { return vec![] };
        let q = s.form_of(k, "ParentQuest");
        let names: std::collections::HashMap<i64, String> = q.map_or(vec![], |q| s.aliases(q)).into_iter().map(|a| (a.0, a.1)).collect();
        let who = |i: i64| names.get(&i).cloned().unwrap_or_default();
        let int = |n: &Node, p: &str| if let Some(Val::Int(i)) = find(&n.children, p).and_then(|n| n.val()) { *i } else { -1 };
        let phases: Vec<String> = r.list("Phases").iter().map(|p| r.of(p, "Name")).collect();
        let mut v: Vec<(i64, Vec<String>)> = vec![];
        for a in r.list("Actions").iter().filter(|a| int(a, "Type") == 0) {
            let Some(topic) = (if let Some(Val::Form(f)) = find(&a.children, "Topic").and_then(|n| n.val()) { s.global(r.p, *f) } else { None }) else { continue };
            let start = int(a, "StartPhase");
            let phase = phases.get(start as usize).filter(|p| !p.is_empty()).cloned().unwrap_or_else(|| (start + 1).to_string());
            for i in s.ordered_infos(topic) {
                let voices = cast.voices(s, i);
                for l in s.lines(i) {
                    for x in voices.list.iter().map(|x| Some(*x)).chain(voices.list.is_empty().then_some(None)) {
                        v.push((start, vec![format!("{}_{}", s.form_id(i), l.number), q.map_or(String::new(), |q| name(s, q)), name(s, k), who(int(a, "ActorID")), edid(s, x), format!("{}.fuz", l.stem), l.text.clone(), String::new(), format!("{} {}", EMOTIONS.get(l.emotion as usize).copied().unwrap_or("?"), l.force), l.notes.clone(), who(int(a, "HeadtrackActorID")), phase.clone(), x.map_or(String::new(), |x| if have(&l, x) { "Y".into() } else { "N".into() })]));
                    }
                }
            }
        }
        // Реплика перед этой в сцене помогает актёру понять интонацию.
        v.sort_by_key(|x| x.0);
        for i in 1..v.len() { if v[i].1[0] != v[i - 1].1[0] { v[i].1[7] = v[i - 1].1[6].clone() } else { v[i].1[7] = v[i - 1].1[7].clone() } }
        v.into_iter().map(|x| x.1).collect()
    }).collect();
    rows.iter().flatten().for_each(|r| t.row(r));
    t.0
}
