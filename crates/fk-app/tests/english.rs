//! Английское окно: открывается всё, что можно открыть без игры, и нигде не должно остаться русского слова.
//! Отдельный файл — отдельный процесс: язык у программы один на всех.
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use fk_app::{Editor, Mode, Pane, Screen};
use fk_core::session::*;
use fk_core::tree::Val;
use std::collections::BTreeSet;

type H = Harness<'static, fk_app::App>;

fn ed(h: &mut H) -> &mut Editor {
    match &mut h.state_mut().screen {
        Screen::Edit(e) => e,
        _ => panic!("не редактор"),
    }
}
/// Всё, что видно или читается программой чтения с экрана.
fn words(h: &H) -> BTreeSet<String> {
    let mut v = BTreeSet::new();
    for n in h.root().children_recursive() {
        let n = n.accesskit_node();
        v.extend([n.label(), n.value(), n.placeholder().map(|s| s.to_string()), n.description()].into_iter().flatten().filter(|t| fk_lang::russian(t)));
    }
    v
}
/// «Русский» в выборе языка — единственное слово, которое должно остаться.
fn clean(h: &mut H, place: &str) {
    h.run_steps(3);
    let mut v = words(h);
    v.retain(|t| t != "Русский" && t != "Language / Язык");
    assert!(v.is_empty(), "{place}: {v:#?}");
}
fn click(h: &mut H, label: &str) {
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("нет «{label}»")).click();
    h.run_steps(3);
}

#[test]
fn nothing_russian_is_left_in_the_english_window() {
    let dir = tempfile::tempdir().unwrap();
    for v in ["XDG_CONFIG_HOME", "APPDATA", "LOCALAPPDATA", "HOME"] {
        std::env::set_var(v, dir.path().join("config"));
    }
    // Начинаем с русского и переключаем на ходу: так проверяется и сама смена языка.
    let data = dir.path().join("Data");
    std::fs::create_dir_all(&data).unwrap();
    let app = fk_app::App::new(Some(data.display().to_string()), None, None);
    let mut h: H = Harness::builder().with_size([1700.0, 1000.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
    h.run_steps(3);
    assert!(words(&h).iter().any(|t| t.contains("Папка Data")));
    click(&mut h, "English");
    clean(&mut h, "стартовый экран");
    assert_eq!(fk_core::env::language(), fk_lang::Lang::English, "выбор записан");

    let mut s = Session::load(&data, &[], ActiveSpec::New { name: "English.esp".into(), light: false, version: 1.7 }, "english").unwrap();
    fk_lang::set(fk_lang::Lang::Russian);
    let weapon = s.create(*b"WEAP", "MySword").unwrap();
    let quest = s.create(*b"QUST", "MyQuest").unwrap();
    let topic = s.new_topic(quest, "MyTopic", None).unwrap();
    let scene = s.new_scene(quest, "MyScene").unwrap();
    s.edit(quest, &[EOp::Add("Stages".into()), EOp::Add("Stages[0].LogEntries".into()), EOp::Add("Objectives".into()), EOp::Add("ReferenceAlias".into()), EOp::Set("ReferenceAlias[0].AliasName".into(), EVal::Val(Val::Str("Hero".into())))]).unwrap();
    let mut e = Editor::new(s);
    e.dock = fk_app::Dock::in_memory();
    e.preview.start = Some(Box::new(|| Err("no picture in this test".into())));
    h.state_mut().screen = Screen::Edit(Box::new(e));
    ed(&mut h).scope = fk_app::Scope::All;
    ed(&mut h).open(weapon);
    h.run_steps(5);
    assert!(words(&h).iter().any(|t| t.contains("Урон")), "сначала окно русское");
    ed(&mut h).set_language(fk_lang::Lang::English);
    clean(&mut h, "главное окно сразу после смены языка");
    assert!(h.query_all_by_label_contains("Damage").count() > 0);

    // Подписи уже сделанных правок остаются на том языке, на котором их сделали: в меню видна последняя.
    ed(&mut h).s.edit(weapon, &[EOp::Set("Game.Damage".into(), EVal::Val(Val::Int(7)))]).unwrap();
    // Все меню.
    for m in ["File", "Edit", "Record", "World", "View"] {
        click(&mut h, m);
        clean(&mut h, m);
        h.key_press(eframe::egui::Key::Escape);
        h.run_steps(2);
    }
    // Форма каждого типа записи со всеми пустыми полями.
    click(&mut h, "empty fields");
    let sigs: Vec<_> = fk_core::schema::schema().records.iter().map(|r| r.sig).filter(|s| no_create(*s).is_none()).collect();
    for s in sigs {
        let n = fk_core::sig_str(s);
        let k = ed(&mut h).s.create(s, &format!("fForm{n}")).unwrap();
        ed(&mut h).open(k);
        clean(&mut h, &n);
        for t in ["Compare (1)", "Used by"] {
            if h.query_all_by_label(t).count() > 0 { click(&mut h, t); clean(&mut h, &format!("{n}: {t}")); }
        }
        if h.query_all_by_label("Fields").count() > 0 { click(&mut h, "Fields") }
    }
    // Рабочие места и вкладки квеста.
    ed(&mut h).open_quest(quest);
    for t in ["Data", "Stages", "Objectives", "Aliases", "Dialogue (1)", "Scenes (1)", "Packages (0)", "Quest scripts"] {
        click(&mut h, t);
        clean(&mut h, t);
    }
    for k in [topic, scene] {
        ed(&mut h).open(k);
        clean(&mut h, "запись квеста");
    }
    for p in [Pane::Scripts, Pane::Story, Pane::Issues, Pane::Preview, Pane::Cells, Pane::World, Pane::Voice, Pane::Table] {
        ed(&mut h).show_pane(p);
        clean(&mut h, p.title());
    }
    // Проверка плагина находит что сказать об этих записях.
    ed(&mut h).go(Mode::Table);
    ed(&mut h).s.set_record_flag(weapon, 0x20, true).unwrap();
    ed(&mut h).validate();
    let t = std::time::Instant::now();
    while ed(&mut h).busy() {
        assert!(t.elapsed().as_secs() < 20);
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
    ed(&mut h).show_pane(Pane::Issues);
    clean(&mut h, "итог проверки");
    assert!(ed(&mut h).issues.as_ref().is_some_and(|v| !v.is_empty()));
    // Окна меню «Файл», правка и отмена.
    for (m, i) in [("File", "Plugin properties…"), ("File", "Distant terrain (LOD)…"), ("File", "Text and exports…"), ("Record", "Mod scripts…"), ("File", "Backups…"), ("Edit", "Settings…"), ("Record", "NPC faces (FaceGen)…"), ("Record", "Create…"), ("Edit", "Batch edit…")] {
        click(&mut h, m);
        // Подпись пункта включает его клавишу, поэтому ищем по части.
        h.query_all_by_label_contains(i).next().unwrap_or_else(|| panic!("нет «{m} → {i}»")).click();
        h.run_steps(3);
        clean(&mut h, i);
        // Вкладки внутри окон; той же подписи в других окнах нет.
        for x in ["Exports", "Translation", "Used by", "Rename"] { if i.contains("exports") || i.contains("scripts") { if let Some(b) = h.query_all_by_label(x).last() { b.click(); h.run_steps(3); clean(&mut h, x) } } }
        h.key_press(eframe::egui::Key::Escape);
        h.run_steps(3);
        // Открытое окно закрыло бы собой меню.
        for x in ["Cancel", "Close window"] { for _ in 0..3 { if h.query_all_by_label(x).count() > 0 { click(&mut h, x) } } }
    }
    h.key_press(eframe::egui::Key::F1);
    clean(&mut h, "справка");
    // Ошибки ядра. Причину «файл не найден» называет сама Windows, на своём языке: этот текст не наш, и убираем только его.
    let system = std::io::Error::from_raw_os_error(2).to_string();
    let s = &mut ed(&mut h).s;
    for e in [s.edit(weapon, &[EOp::Add("Нет".into())]).unwrap_err(), s.create(*b"WEAP", "MySword").unwrap_err(), s.resolve("none such").unwrap_err(), Session::load(&data, &["Missing.esm".into()], ActiveSpec::New { name: "A.esp".into(), light: false, version: 1.7 }, "english").err().unwrap()] {
        let t = format!("{e:#}").replace("Нет", "").replace(&system, "");
        assert!(!fk_lang::russian(&t), "{t}");
    }
}
