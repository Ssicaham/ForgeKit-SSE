//! Озвучка, выгрузки и тексты: на плагине, который собирает сам тест.
use fk_core::export::{self, What};
use fk_core::session::*;
use fk_core::text::Table;
use fk_core::tree::Val;
use fk_core::voice::{stem, Cast};

fn int(p: &str, v: i64) -> EOp { EOp::Set(p.into(), EVal::Val(Val::Int(v))) }
fn txt(p: &str, v: &str) -> EOp { EOp::Set(p.into(), EVal::Val(Val::Str(v.into()))) }
fn form(p: &str, k: Key) -> EOp { EOp::Set(p.into(), EVal::Form(Some(k))) }

struct Set { _t: tempfile::TempDir, s: Session, quest: Key, topic: Key, anna: Key, boris: Key, nord: Key, elf: Key }
fn set() -> Set {
    let t = tempfile::tempdir().unwrap();
    let mut s = Session::load(t.path(), &[], ActiveSpec::New { name: "Talk.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let nord = s.create(*b"VTYP", "FemaleNord").unwrap();
    let elf = s.create(*b"VTYP", "MaleElf").unwrap();
    s.edit(elf, &[int("Flags", 1)]).unwrap();
    let anna = s.create(*b"NPC_", "Anna").unwrap();
    s.edit(anna, &[form("Voice", nord), txt("Name", "Анна"), int("Config.Flags", 1)]).unwrap();
    let boris = s.create(*b"NPC_", "Boris").unwrap();
    s.edit(boris, &[form("Voice", elf)]).unwrap();
    let quest = s.create(*b"QUST", "TalkQuest").unwrap();
    let topic = s.new_topic(quest, "TalkQuestHello", None).unwrap();
    Set { _t: t, s, quest, topic, anna, boris, nord, elf }
}
fn info(s: &mut Session, topic: Key, text: &str) -> Key {
    // Первая реплика появляется вместе с темой.
    let k = s.ordered_infos(topic).into_iter().find(|k| s.lines(*k)[0].text.is_empty()).unwrap_or_else(|| s.create_info(topic).unwrap());
    s.edit(k, &[txt("Responses[0].ResponseText", text), int("Responses[0].ResponseData.ResponseNumber", 1)]).unwrap();
    k
}
fn condition(s: &mut Session, k: Key, i: usize, func: i64, target: Key, value: f32, or: bool) {
    let c = format!("Conditions[{i}].Condition");
    s.edit(k, &[EOp::Add("Conditions".into()), int(&format!("{c}.Function"), func), form(&format!("{c}.Param1"), target), EOp::Set(format!("{c}.Value"), EVal::Val(Val::F32(value))), int(&format!("{c}.Op"), or as i64)]).unwrap();
}

#[test]
fn file_names_are_cut_like_the_game_does() {
    assert_eq!(stem("DialogueWinterholdCollege", "", 0x02087996, 1), "DialogueWinterholdCollege__00087996_1");
    assert_eq!(stem("CWMission04", "CWPrisonerWait", 0x12, 3), "CWMission04_CWPrisonerWait_00000012_3");
    assert_eq!(stem("DialogueFollower", "DialogueFollowerDismiss", 0xFE000801, 2), "DialogueFo_DialogueFollowe_00000801_2");
    assert_eq!(stem("TG08A", "TG08ABrynjolfPostOathTopicLong", 1, 1), "TG08A_TG08ABrynjolfPostOat_00000001_1");
}

#[test]
fn conditions_choose_voices() {
    let mut x = set();
    let (a, b, both, not, any) = (info(&mut x.s, x.topic, "Привет"), info(&mut x.s, x.topic, "Эй"), info(&mut x.s, x.topic, "Да"), info(&mut x.s, x.topic, "Нет"), info(&mut x.s, x.topic, "…"));
    condition(&mut x.s, a, 0, 72, x.anna, 1.0, false);
    condition(&mut x.s, b, 0, 426, x.elf, 1.0, false);
    condition(&mut x.s, both, 0, 72, x.anna, 1.0, true);
    condition(&mut x.s, both, 1, 72, x.boris, 1.0, false);
    condition(&mut x.s, not, 0, 72, x.anna, 0.0, false);
    // Стадия квеста о говорящем ничего не говорит.
    condition(&mut x.s, any, 0, 58, x.quest, 1.0, false);
    let c = Cast::new(&x.s);
    assert_eq!(c.voices(&x.s, a).list, [x.nord]);
    assert_eq!(c.voices(&x.s, a).people, [x.anna]);
    assert_eq!(c.voices(&x.s, b).list, [x.elf]);
    assert_eq!(c.voices(&x.s, both).list, [x.nord, x.elf]);
    // «Кто угодно, кроме Анны» — только голоса, которым разрешены общие реплики.
    assert_eq!(c.voices(&x.s, not).list, [x.elf]);
    let v = c.voices(&x.s, any);
    assert!(!v.known && v.list.is_empty());
    let l = &x.s.lines(a)[0];
    assert_eq!((l.text.as_str(), l.number), ("Привет", 1));
    assert_eq!(l.stem, format!("TalkQuest_TalkQuestHello_{:08X}_1", key_id(a)));
    assert_eq!(x.s.voice_dir(a, x.nord), "Sound\\Voice\\Talk.esp\\FemaleNord");
}

#[test]
fn every_export_has_its_rows() {
    let mut x = set();
    let i = info(&mut x.s, x.topic, "Привет,\r\nпутник");
    condition(&mut x.s, i, 0, 72, x.anna, 1.0, false);
    x.s.edit(x.topic, &[txt("Name", "Здравствуй")]).unwrap();
    x.s.edit(x.quest, &[txt("Name", "Разговор"), EOp::Add("Stages".into()), EOp::Add("Stages[0].LogEntries".into()), txt("Stages[0].LogEntries[0].LogEntry", "Началось"), EOp::Add("Objectives".into()), txt("Objectives[0].DisplayText", "Поговорить")]).unwrap();
    let book = x.s.create(*b"BOOK", "TalkBook").unwrap();
    x.s.edit(book, &[txt("Text", "Страница")]).unwrap();
    for (sig, n) in [(b"GMST", "sTalk"), (b"MESG", "TalkMessage"), (b"AVIF", "TalkValue"), (b"AMMO", "TalkArrow"), (b"FACT", "TalkFaction"), (b"RELA", "TalkRelation"), (b"BPTD", "TalkParts")] {
        let k = x.s.create(*sig, n).unwrap();
        match sig {
            b"GMST" => x.s.edit(k, &[txt("Value", "Да")]).unwrap(),
            b"FACT" => x.s.edit(k, &[EOp::Add("Ranks".into()), EOp::Add("Ranks[0].MaleTitle".into()), txt("Ranks[0].MaleTitle", "Новичок")]).unwrap(),
            b"RELA" => x.s.edit(k, &[EOp::Add("Data".into()), form("Data.Parent", x.anna), form("Data.Child", x.boris)]).unwrap(),
            b"BPTD" => x.s.edit(k, &[EOp::Add("BodyParts".into()), txt("BodyParts[0].PartNode", "NPC Head")]).unwrap(),
            _ => {}
        }
    }
    let scene = x.s.new_scene(x.quest, "TalkScene").unwrap();
    let have = |_: &fk_core::voice::Line, k: Key| k == x.nord;
    let _ = scene;
    let get = |w: What| Table::read(export::table(&x.s, w, true, &[], &have).as_bytes());
    let cell = |t: &[Vec<String>], col: &str, row: usize| t[row][t[0].iter().position(|c| c == col).unwrap_or_else(|| panic!("нет {col}"))].clone();
    let d = get(What::Dialogue);
    assert_eq!(d.len(), 2);
    for (c, v) in [("SPEAKER", "Анна"), ("VOICE TYPE", "FemaleNord"), ("QUEST", "TalkQuest"), ("TOPIC TEXT", "Здравствуй"), ("RESPONSE TEXT", "Привет,\nпутник"), ("FILE FOUND", "Y"), ("EMOTION", "Neutral 50")] {
        assert_eq!(cell(&d, c, 1), v, "{c}");
    }
    assert_eq!(cell(&get(What::VoiceTotals), "FOUND", 1), "1");
    assert_eq!(cell(&get(What::Stages), "LOG ENTRY", 1), "Началось");
    assert_eq!(cell(&get(What::Objectives), "DISPLAY TEXT", 1), "Поговорить");
    assert_eq!(cell(&get(What::Topics), "TOPIC TEXT", 1), "Здравствуй");
    assert_eq!(cell(&get(What::Settings), "VALUE", 1), "Да");
    assert_eq!(cell(&get(What::Ranks), "MALE TITLE", 1), "Новичок");
    let r = get(What::Relations);
    assert_eq!((cell(&r, "PARENT", 1), cell(&r, "CHILD", 1)), ("Anna".into(), "Boris".into()));
    assert_eq!(cell(&get(What::BodyParts), "PART", 1), "NPC Head");
    let v = get(What::Voices);
    assert_eq!((cell(&v, "VOICE TYPE", 1), cell(&v, "SEX", 1), cell(&v, "SEX", 2)), ("FemaleNord".into(), "Female".into(), "Male".into()));
    // У каждой таблицы ровные строки, а у заполненных выше — и данные.
    for (w, n, _) in export::ALL {
        let t = get(w);
        assert!(t.iter().all(|r| r.len() == t[0].len()), "{n}: строки разной длины");
        // Маркеры карты с данными проверяет `one_cell_markers_and_own_models` в world.rs: здесь нет мира.
        assert!(t.len() > 1 || matches!(w, What::Markers | What::Cells | What::Placed | What::Scenes | What::Descriptions | What::NonMenu), "{n}: пусто");
    }
}

#[test]
fn texts_are_replaced_and_translated_in_one_step() {
    let mut x = set();
    let i = info(&mut x.s, x.topic, "Путник, стой!\r\nКто идёт?");
    let before = x.s.texts(true);
    assert!(before.iter().any(|t| t.key == i && t.path == "Responses[0].ResponseText"));
    let b = x.s.texts_out(true);
    assert_eq!(b.rows(), before.len());
    // Переводчик изменил одну строку, а другую запись успели поправить.
    let t = b.0.replace("\tПутник, стой!\\nКто идёт?\r\n", "\tTraveller, halt!\\nWho goes?\r\n").replace("\tАнна\r\n", "\tAnna\r\n");
    x.s.edit(x.anna, &[txt("Name", "Аня")]).unwrap();
    let (list, l) = x.s.texts_in(t.as_bytes()).unwrap();
    assert_eq!((l.changed, l.odd.len()), (1, 1), "{l:?}");
    assert_eq!(list, [(i, "Responses[0].ResponseText".to_string(), "Traveller, halt!\r\nWho goes?".to_string())]);
    x.s.retext(&list).unwrap();
    assert_eq!(x.s.lines(i)[0].text, "Traveller, halt!\r\nWho goes?");
    x.s.undo();
    assert_eq!(x.s.texts(true).iter().filter(|t| t.key == i).cloned().collect::<Vec<_>>(), before.into_iter().filter(|t| t.key == i).collect::<Vec<_>>());
    // Чужой файл не принимается молча.
    assert!(x.s.texts_in("a\tb\r\n1\t2\r\n".as_bytes()).is_err());
    let (_, l) = x.s.texts_in("PLUGIN\tFORM ID\tFIELD\tORIGINAL\tTEXT\r\nДругой.esp\t800\tName\ta\tb\r\nTalk.esp\tzz\tName\ta\tb\r\nTalk.esp\tFFFFFF\tName\ta\tb\r\n".as_bytes()).unwrap();
    assert_eq!((l.changed, l.odd.len()), (0, 3));
}

#[test]
fn a_quest_stage_silences_lines() {
    let mut x = set();
    let (early, late, done, either, other) = (info(&mut x.s, x.topic, "Начало"), info(&mut x.s, x.topic, "Конец"), info(&mut x.s, x.topic, "Готово"), info(&mut x.s, x.topic, "Или"), info(&mut x.s, x.topic, "Чужой"));
    let op = |s: &mut Session, k: Key, i: usize, v: i64| s.edit(k, &[int(&format!("Conditions[{i}].Condition.Op"), v)]).unwrap();
    // GetStage < 20, GetStage ≥ 50, GetStageDone 30.
    condition(&mut x.s, early, 0, 58, x.quest, 20.0, false);
    op(&mut x.s, early, 0, 4 << 5);
    condition(&mut x.s, late, 0, 58, x.quest, 50.0, false);
    op(&mut x.s, late, 0, 3 << 5);
    condition(&mut x.s, done, 0, 59, x.quest, 1.0, false);
    x.s.edit(done, &[int("Conditions[0].Condition.Param2", 30)]).unwrap();
    // «Стадия 10 или это Анна»: про Анну по стадии сказать нечего.
    condition(&mut x.s, either, 0, 58, x.quest, 10.0, true);
    condition(&mut x.s, either, 1, 72, x.anna, 1.0, false);
    let q2 = x.s.create(*b"QUST", "Another").unwrap();
    condition(&mut x.s, other, 0, 58, q2, 10.0, false);
    let at = |k: Key, n: i64| x.s.blocked_at(k, x.quest, n);
    assert_eq!((at(early, 10), at(early, 20).as_deref()), (None, Some("GetStage < 20")));
    assert_eq!((at(late, 50), at(late, 49).as_deref()), (None, Some("GetStage ≥ 50")));
    // Пройдена ли стадия 30 на сороковой, неизвестно: её могли пропустить.
    assert_eq!((at(done, 20).as_deref(), at(done, 30), at(done, 40)), (Some("GetStageDone 30 = 1"), None, None));
    assert_eq!((at(either, 99), at(other, 99)), (None, None));
}
