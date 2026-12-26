//! Прогон интерфейса без экрана: щелчки и ввод идут через настоящую обработку событий egui.
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use fk_app::{Editor, Screen};
use fk_core::session::*;
use fk_core::tree::Val;

fn harness() -> (tempfile::TempDir, Harness<'static, fk_app::App>) {
    isolate();
    let t = tempfile::tempdir().unwrap();
    let mut s = Session::load(t.path(), &[], ActiveSpec::New { name: "Ui.esp".into(), light: true, version: 1.7 }, "russian").unwrap();
    for (i, n) in ["AlphaSword", "BetaSword", "GammaAxe"].iter().enumerate() {
        let k = s.create(*b"WEAP", n).unwrap();
        s.edit(k, &[EOp::Set("Game.Damage".into(), EVal::Val(Val::Int(10 + i as i64)))]).unwrap();
    }
    s.create(*b"KYWD", "UiKeyword").unwrap();
    s.create(*b"PERK", "UiPerk").unwrap();
    // Папка указана явно: иначе на компьютере с игрой программа нашла бы настоящую.
    let mut app = fk_app::App::new(Some(t.path().display().to_string()), None, None);
    app.screen = Screen::Edit(Box::new(editor(s)));
    let h = Harness::builder().with_size([1500.0, 900.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
    (t, h)
}
fn click(h: &mut Harness<'static, fk_app::App>, label: &str) {
    // Вкладки идут раньше содержимого, где та же подпись может повториться.
    h.query_all_by_label(label).next().unwrap_or_else(|| panic!("нет «{label}»")).click();
    steps(h, 3);
}
/// Кадры и проверка, что у каждого элемента управления есть имя. Проверка та же, что встроена в egui_kittest,
/// кроме разделителей панелей: egui_dock 0.23 имени им не даёт, и задать его снаружи нельзя.
fn steps(h: &mut Harness<'static, fk_app::App>, n: usize) {
    h.run_steps(n);
    let v: Vec<String> = h.unnamed_widgets().into_iter().filter(|w| !w.starts_with("Splitter at")).collect();
    assert!(v.is_empty(), "без имени: {v:#?}");
}
/// Редактор с обычным расположением панелей: тесты идут одновременно и не должны менять его друг другу.
fn editor(s: Session) -> Editor {
    let mut e = Editor::new(s);
    e.dock = fk_app::Dock::in_memory();
    e.preview.start = Some(Box::new(|| Err("в этом тесте не нужен".into())));
    e
}
/// Дождаться, пока закончится работа в фоне.
fn settle(h: &mut Harness<'static, fk_app::App>) {
    let t = std::time::Instant::now();
    steps(h, 1);
    while ed(h).busy() {
        assert!(t.elapsed().as_secs() < 20, "работа в фоне не закончилась");
        std::thread::sleep(std::time::Duration::from_millis(5));
        steps(h, 1);
    }
    steps(h, 2);
}
fn failed(h: &mut Harness<'static, fk_app::App>) -> bool {
    ed(h).msg.as_ref().is_some_and(|m| m.1)
}
fn ed<'a>(h: &'a mut Harness<'static, fk_app::App>) -> &'a mut Editor {
    match &mut h.state_mut().screen {
        Screen::Edit(e) => e,
        _ => panic!("не редактор"),
    }
}
fn damage(e: &Editor, n: &str) -> Val {
    let k = e.s.resolve(n).unwrap();
    let (_, d) = e.s.decode_winner(k).unwrap();
    fk_core::tree::find(&d.nodes, "Game.Damage").unwrap().val().unwrap().clone()
}

#[test]
fn search_select_duplicate_undo() {
    let (_t, mut h) = harness();
    steps(&mut h, 3);
    ed(&mut h).query = "sword damage>10".into();
    settle(&mut h);
    assert_eq!(ed(&mut h).view.len(), 1);
    h.get_by_label("BetaSword").click();
    steps(&mut h, 3);
    let k = ed(&mut h).s.resolve("BetaSword").unwrap();
    assert_eq!(ed(&mut h).current, Some(k));
    // Форма открыта: видны подписи полей из схемы.
    assert!(h.query_all_by_label_contains("Урон").count() >= 1);
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::D);
    steps(&mut h, 3);
    assert!(ed(&mut h).s.resolve("BetaSwordCopy01").is_ok());
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::Z);
    steps(&mut h, 3);
    assert!(ed(&mut h).s.resolve("BetaSwordCopy01").is_err());
}

#[test]
fn every_record_form_and_tab_renders() {
    let (_t, mut h) = harness();
    steps(&mut h, 3);
    let k = ed(&mut h).s.resolve("AlphaSword").unwrap();
    ed(&mut h).open(k);
    steps(&mut h, 2);
    // С пустыми полями видны все кнопки: отсутствующий в шрифте символ уронит тест.
    h.get_by_label("пустые поля").click();
    let kw = ed(&mut h).s.resolve("UiKeyword").unwrap();
    ed(&mut h).s.bulk_list(&[k], "Keywords", kw, true).unwrap();
    steps(&mut h, 2);
    let width = ed(&mut h).form_width;
    let sigs: Vec<_> = fk_core::schema::schema().records.iter().map(|r| r.sig).filter(|s| fk_core::session::no_create(*s).is_none()).collect();
    for s in sigs {
        let k = ed(&mut h).s.create(s, &format!("fForm{}", fk_core::sig_str(s))).unwrap();
        ed(&mut h).open(k);
        steps(&mut h, 4);
        assert_eq!(ed(&mut h).form_width, width, "{} раздвигает панель", fk_core::sig_str(s));
    }
    let t = ed(&mut h).s.resolve("fFormDIAL").unwrap();
    ed(&mut h).open(t);
    steps(&mut h, 2);
    h.get_by_label("Содержимое").click();
    steps(&mut h, 2);
    h.get_by_label("+ Реплика").click();
    steps(&mut h, 3);
    assert_eq!(ed(&mut h).s.children(t).len(), 1);
    for t in ["Сравнение (1)", "Где используется", "Поля"] {
        h.get_by_label(t).click();
        steps(&mut h, 3);
    }
}

#[test]
fn bulk_dialog_applies_to_selection() {
    let (_t, mut h) = harness();
    steps(&mut h, 2);
    let e = ed(&mut h);
    e.scope = fk_app::scope_of(*b"WEAP");
    settle(&mut h);
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::A);
    steps(&mut h, 2);
    assert_eq!(ed(&mut h).sel.len(), 3);
    let keys: Vec<Key> = ed(&mut h).sel.iter().copied().collect();
    ed(&mut h).s.bulk(&keys, "Game.Damage", &fk_core::edit::Bulk::Mul(2.0)).unwrap();
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::B);
    steps(&mut h, 3);
    h.get_by_label("Массовая правка · записей: 3");
    assert_eq!(damage(ed(&mut h), "GammaAxe"), Val::Int(24));
}

#[test]
fn script_is_added_through_dialogs() {
    let (t, mut h) = harness();
    std::fs::create_dir(t.path().join("Scripts")).unwrap();
    steps(&mut h, 3);
    let k = ed(&mut h).s.resolve("AlphaSword").unwrap();
    ed(&mut h).open(k);
    // Папка скриптов читается в фоне.
    for _ in 0..50 {
        steps(&mut h, 1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.get_by_label("+ Скрипт").click();
    steps(&mut h, 3);
    h.event(eframe::egui::Event::Text("FkScript".into()));
    steps(&mut h, 2);
    h.get_by_label("Добавить").click();
    steps(&mut h, 3);
    h.get_by_label("+ Свойство").click();
    steps(&mut h, 3);
    h.event(eframe::egui::Event::Text("Target".into()));
    steps(&mut h, 2);
    h.get_by_label("Добавить").click();
    steps(&mut h, 3);
    let e = ed(&mut h);
    let (_, d) = e.s.decode_winner(k).unwrap();
    assert!(fk_core::tree::find(&d.nodes, "Scripts.Script[0].Property[0].Form").is_some(), "{:?}", e.msg.as_ref().map(|m| &m.0));
}

#[test]
fn object_id_is_changed_from_the_form() {
    let (_t, mut h) = harness();
    steps(&mut h, 3);
    let k = ed(&mut h).s.resolve("AlphaSword").unwrap();
    ed(&mut h).open(k);
    steps(&mut h, 2);
    let id = ed(&mut h).s.form_id(k);
    h.get_by_role_and_label(eframe::egui::accesskit::Role::Button, &id).click();
    steps(&mut h, 3);
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::A);
    steps(&mut h, 1);
    h.event(eframe::egui::Event::Text("ABC".into()));
    steps(&mut h, 1);
    h.key_press(eframe::egui::Key::Enter);
    steps(&mut h, 3);
    let e = ed(&mut h);
    let n = e.s.resolve("AlphaSword").unwrap();
    assert_eq!((key_id(n), e.current), (0xABC, Some(n)));
}

/// Каталог настроек в тестах — временный, чтобы копии не попадали в папку пользователя.
fn isolate() {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let t = tempfile::tempdir().unwrap();
        unsafe { std::env::set_var("APPDATA", t.path()) };
        t
    });
}

#[test]
fn quest_window_builds_a_quest_with_dialog_code_and_scene() {
    use fk_core::fragments::Slot;
    let (t, mut h) = harness();
    isolate();
    let src = t.path().join("Source/Scripts");
    std::fs::create_dir_all(&src).unwrap();
    for (n, x) in [("Form", "ScriptName Form Hidden\n"), ("Quest", "ScriptName Quest extends Form Hidden\nBool Function SetStage(Int aiStage) native\n"), ("ReferenceAlias", "ScriptName ReferenceAlias Hidden\n"), ("TopicInfo", "ScriptName TopicInfo extends Form Hidden\nQuest Function GetOwningQuest() native\n"), ("ObjectReference", "ScriptName ObjectReference extends Form Hidden\n"), ("Actor", "ScriptName Actor extends ObjectReference Hidden\n")] {
        std::fs::write(src.join(format!("{n}.psc")), x).unwrap();
    }
    steps(&mut h, 3);
    // Исходники появились после запуска: список нужно перечитать.
    click(&mut h, "Скрипты");
    click(&mut h, "Обновить");
    settle(&mut h);
    click(&mut h, "Квест");
    click(&mut h, "+ Квест");
    h.event(eframe::egui::Event::Text("UiQuest".into()));
    steps(&mut h, 1);
    h.key_press(eframe::egui::Key::Enter);
    steps(&mut h, 3);
    let q = ed(&mut h).s.resolve("UiQuest").unwrap();
    assert_eq!(ed(&mut h).qw.key, Some(q));
    click(&mut h, "+ Стадия");
    click(&mut h, "+ Код");
    let e = ed(&mut h);
    assert_eq!(e.s.fragments(q).unwrap()[0].slot, Slot::Stage(10, 0));
    let name = e.s.fragments(q).unwrap()[0].script.clone();
    let d = &mut e.code.docs[0];
    d.text = fk_core::fragments::set_code(&d.text, "Fragment_0", "SetStage(\"x\")").unwrap().replace("\r\n", "\n");
    std::thread::sleep(std::time::Duration::from_millis(450));
    steps(&mut h, 3);
    // Ошибка видна прямо под кодом стадии.
    assert!(h.query_all_by_label_contains("нужен тип Int").count() >= 1);
    ed(&mut h).save(false);
    settle(&mut h);
    assert!(failed(&mut h) && !t.path().join(format!("Scripts/{name}.pex")).exists());
    let e = ed(&mut h);
    let d = &mut e.code.docs[0];
    d.text = d.text.replace("\"x\"", "20");
    ed(&mut h).save(false);
    settle(&mut h);
    assert!(!failed(&mut h), "{:?}", ed(&mut h).msg.as_ref().map(|m| &m.0));
    assert!(t.path().join(format!("Scripts/{name}.pex")).is_file() && src.join(format!("{name}.psc")).is_file());

    click(&mut h, "Цели");
    click(&mut h, "+ Цель");
    click(&mut h, "Алиасы");
    click(&mut h, "+ Ссылка");
    click(&mut h, "+ Скрипты алиаса");
    click(&mut h, "Диалоги (0)");
    click(&mut h, "+ Ветка");
    click(&mut h, "Создать");
    assert_eq!(ed(&mut h).s.quest_parts(q, None).topics.len(), 1);
    h.query_all_by_label_contains("Тема: ").next().unwrap().click();
    steps(&mut h, 3);
    click(&mut h, "+ Реплика в тему");
    let topic = ed(&mut h).s.quest_parts(q, None).topics[0];
    let v = ed(&mut h).s.ordered_infos(topic);
    assert_eq!((v.len(), ed(&mut h).current), (2, Some(v[1])));
    click(&mut h, "▲");
    assert_eq!(ed(&mut h).s.ordered_infos(topic), [v[1], v[0]]);

    click(&mut h, "Сцены (0)");
    click(&mut h, "+ Сцена");
    click(&mut h, "Создать");
    click(&mut h, "+ Актёр");
    click(&mut h, "Alias01");
    click(&mut h, "+ Фаза");
    click(&mut h, "+ Таймер");
    click(&mut h, "+ Диалог");
    let e = ed(&mut h);
    let sc = e.s.quest_parts(q, None).scenes[0];
    assert_eq!((e.s.int_at(sc, "Actions[0].Type"), e.s.int_at(sc, "Actions[1].Type")), (Some(2), Some(0)));
    // Тема без имени не то же самое, что тема не заданная.
    steps(&mut h, 2);
    assert!(h.query_all_by_label_contains("тема не задана").count() > 0);
    let e = ed(&mut h);
    let mute = e.s.new_topic(q, "UiMute", None).unwrap();
    e.s.edit(mute, &[EOp::Remove("EditorID".into())]).unwrap();
    e.s.edit(sc, &[EOp::Set("Actions[1].Topic".into(), EVal::Form(Some(mute)))]).unwrap();
    steps(&mut h, 3);
    assert_eq!(h.query_all_by_label_contains("тема не задана").count(), 0);
    assert!(h.query_all_by_label_contains("Диалог: [DIAL:").count() > 0);
    for t in ["Пакеты (0)", "Скрипты квеста", "Данные", "Стадии"] {
        click(&mut h, t);
    }
    for t in ["Менеджер сюжетов", "Скрипты", "Таблица"] {
        click(&mut h, t);
    }
    assert!(ed(&mut h).s.validate().iter().all(|i| i.sev != Severity::Error));
}

#[test]
fn script_editor_shows_errors_and_builds() {
    let (t, mut h) = harness();
    isolate();
    steps(&mut h, 3);
    click(&mut h, "Скрипты");
    click(&mut h, "+ Скрипт");
    h.event(eframe::egui::Event::Text("UiScript".into()));
    steps(&mut h, 1);
    click(&mut h, "Создать");
    assert!(h.query_all_by_label_contains("не найден родительский скрипт").count() == 1);
    let d = &mut ed(&mut h).code.docs[0];
    d.text = "ScriptName UiScript\nInt Function Twice(Int a) global\n  Return a * 2 ; удвоить «ёж»\nEndFunction\n".into();
    h.key_press(eframe::egui::Key::F7);
    steps(&mut h, 3);
    let e = ed(&mut h);
    assert!(e.code.docs[0].diags.is_empty() && !e.code.dirty(), "{:?}", e.code.docs[0].diags);
    assert!(t.path().join("Scripts/UiScript.pex").is_file());
}

#[test]
fn alias_group_panel_renders_and_renumbers() {
    let (_t, mut h) = harness();
    steps(&mut h, 3);
    let q = ed(&mut h).s.create(*b"QUST", "AliasQuest").unwrap();
    ed(&mut h).s.new_alias_group(q, "group".into(), false, &["Slot01".into(), "Slot02".into()]).unwrap();
    ed(&mut h).open_quest(q);
    steps(&mut h, 3);
    click(&mut h, "Алиасы");
    click(&mut h, "Slot (2)");
    assert!(h.query_all_by_label_contains("Базовое имя").count() >= 1);
    click(&mut h, "Упорядочить");
    let names: Vec<String> = ed(&mut h).s.aliases(q).into_iter().map(|a| a.1).collect();
    assert_eq!(names, ["Slot00", "Slot01"]);
    // Участники группы видны в списке, когда она развёрнута.
    assert!(h.query_all_by_label_contains("Slot00").count() >= 1);
}

fn set_damage(e: &mut Editor, n: &str, v: i64) {
    let k = e.s.resolve(n).unwrap();
    e.s.edit(k, &[EOp::Set("Game.Damage".into(), EVal::Val(Val::Int(v)))]).unwrap();
}

#[test]
fn saving_does_not_stop_editing() {
    let (t, mut h) = harness();
    isolate();
    steps(&mut h, 3);
    set_damage(ed(&mut h), "AlphaSword", 50);
    ed(&mut h).save(false);
    // Правка сразу после начала сохранения: в файл она не попадает и остаётся несохранённой.
    set_damage(ed(&mut h), "AlphaSword", 60);
    ed(&mut h).save(false);
    settle(&mut h);
    let e = ed(&mut h);
    assert!(e.s.dirty() && damage(e, "AlphaSword") == Val::Int(60));
    let on_disk = |t: &tempfile::TempDir| {
        let s = Session::load(t.path(), &["Ui.esp".into()], ActiveSpec::Existing("Ui.esp".into()), "russian").unwrap();
        damage(&Editor::new(s), "AlphaSword")
    };
    assert_eq!(on_disk(&t), Val::Int(50));
    ed(&mut h).save(false);
    settle(&mut h);
    assert!(!ed(&mut h).s.dirty());
    assert_eq!(on_disk(&t), Val::Int(60));
}

#[test]
fn large_edit_runs_in_background_and_is_one_undo_step() {
    let (_t, mut h) = harness();
    isolate();
    steps(&mut h, 3);
    let e = ed(&mut h);
    let rev = e.s.revision;
    let k = e.s.resolve("BetaSword").unwrap();
    e.run("Проверка в фоне", 1_000_000, move |s| {
        std::thread::sleep(std::time::Duration::from_millis(300));
        s.bulk(&[k], "Game.Damage", &fk_core::edit::Bulk::Mul(3.0))
    }, |e, r| {
        assert_eq!(r.unwrap().changed, 1);
        e.query = "готово".into();
    });
    // Пока правка идёт, клавиши не действуют: данные менять нельзя.
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::Z);
    steps(&mut h, 2);
    h.get_by_label("Проверка в фоне…");
    assert_eq!(ed(&mut h).s.revision, rev);
    settle(&mut h);
    let e = ed(&mut h);
    assert_eq!((damage(e, "BetaSword"), e.query.as_str(), e.s.revision > rev), (Val::Int(33), "готово", true));
    e.s.undo().unwrap();
    assert_eq!(damage(ed(&mut h), "BetaSword"), Val::Int(11));
    // Неудача в фоне данных не меняет.
    let rev = ed(&mut h).s.revision;
    ed(&mut h).run("Неудача", 1_000_000, |s| s.create(*b"KYWD", "UiKeyword"), |e, r| e.query = format!("{:#}", r.unwrap_err()));
    settle(&mut h);
    assert!(ed(&mut h).query.contains("занят") && ed(&mut h).s.revision == rev);
}

#[test]
fn unsaved_work_survives_a_crash() {
    isolate();
    let t = tempfile::tempdir().unwrap();
    let new = || {
        let mut s = Session::load(t.path(), &[], ActiveSpec::New { name: "Crash.esp".into(), light: true, version: 1.7 }, "russian").unwrap();
        s.create(*b"WEAP", "CrashSword").unwrap();
        s
    };
    // Соседний плагин виден в списке на стартовом экране.
    Session::load(t.path(), &[], ActiveSpec::New { name: "Other.esp".into(), light: false, version: 1.7 }, "russian").unwrap().save(&t.path().join("bak"), false).unwrap();
    let start = |screen| {
        let mut app = fk_app::App::new(Some(t.path().display().to_string()), None, None);
        if let Some(s) = screen {
            app.screen = s;
        }
        let mut h = Harness::builder().with_size([1500.0, 900.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
        steps(&mut h, 3);
        h
    };
    let mut h = start(Some(Screen::Edit(Box::new(editor(new())))));
    ed(&mut h).work.copy_every = std::time::Duration::ZERO;
    set_damage(ed(&mut h), "CrashSword", 77);
    click(&mut h, "Скрипты");
    click(&mut h, "+ Скрипт");
    h.event(eframe::egui::Event::Text("CrashScript".into()));
    steps(&mut h, 1);
    click(&mut h, "Создать");
    ed(&mut h).code.docs[0].text = "ScriptName CrashScript\n; не сохранено «ёж»\n".into();
    // Скрипт изменён в обход поля ввода, поэтому даём ещё одну правку плагина, чтобы копия обновилась.
    set_damage(ed(&mut h), "CrashSword", 78);
    settle(&mut h);
    // Окно исчезает без закрытия — как при вылете. На диске нет ни плагина, ни скрипта.
    drop(h);
    assert!(!t.path().join("Crash.esp").exists());

    let mut h = start(None);
    h.get_by_label("Crash.esp");
    h.get_by_label("Загружать Other.esp");
    h.get_by_label("Править Other.esp");
    click(&mut h, "Восстановить");
    let w = std::time::Instant::now();
    while !matches!(h.state().screen, Screen::Edit(_)) {
        assert!(w.elapsed().as_secs() < 20);
        std::thread::sleep(std::time::Duration::from_millis(10));
        steps(&mut h, 1);
    }
    steps(&mut h, 2);
    let e = ed(&mut h);
    assert_eq!((damage(e, "CrashSword"), e.s.dirty()), (Val::Int(78), true));
    assert!(e.code.docs[0].text.contains("«ёж»") && e.code.dirty());
    e.save(false);
    settle(&mut h);
    assert!(t.path().join("Crash.esp").is_file() && t.path().join("Source/Scripts/CrashScript.psc").is_file());
    // Всё сохранено: предлагать больше нечего.
    drop(h);
    let h = start(None);
    assert!(h.query_by_label("Восстановить").is_none());
}

#[test]
fn undo_covers_the_record_and_its_code_together() {
    use fk_core::fragments::{get_code, Slot};
    let (_t, mut h) = harness();
    isolate();
    let e = ed(&mut h);
    let q = e.s.create(*b"QUST", "UndoQuest").unwrap();
    e.add_fragment(q, Slot::Stage(10, 0)).unwrap();
    let write = |e: &mut Editor, f: &str, c: &str| {
        let d = &mut e.code.docs[0];
        d.text = fk_core::fragments::set_code(&d.text, f, c).unwrap().replace("\r\n", "\n");
    };
    write(e, "Fragment_0", "SetStage(20)");
    e.add_fragment(q, Slot::Stage(20, 0)).unwrap();
    write(e, "Fragment_1", "SetStage(30)");
    let undo = |h: &mut Harness<'static, fk_app::App>, k| {
        h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, k);
        steps(h, 2);
    };
    undo(&mut h, eframe::egui::Key::Z);
    let e = ed(&mut h);
    assert_eq!((e.s.fragments(q).unwrap().len(), get_code(&e.code.docs[0].text, "Fragment_1")), (1, None));
    assert_eq!(get_code(&e.code.docs[0].text, "Fragment_0").unwrap(), "SetStage(20)");
    // Повтор возвращает и запись, и набранный код.
    undo(&mut h, eframe::egui::Key::Y);
    let e = ed(&mut h);
    assert_eq!((e.s.fragments(q).unwrap().len(), get_code(&e.code.docs[0].text, "Fragment_1").as_deref()), (2, Some("SetStage(30)")));
    // Отмена обоих убирает и скрипт, который появился только ради них.
    undo(&mut h, eframe::egui::Key::Z);
    undo(&mut h, eframe::egui::Key::Z);
    let e = ed(&mut h);
    assert!(e.s.fragments(q).unwrap().is_empty() && e.code.docs.is_empty());
    undo(&mut h, eframe::egui::Key::Y);
    assert_eq!(get_code(&ed(&mut h).code.docs[0].text, "Fragment_0").unwrap(), "SetStage(20)");
}

#[test]
fn panes_can_be_closed_opened_and_reset() {
    use fk_app::{Mode, Pane};
    let (_t, mut h) = harness();
    steps(&mut h, 3);
    let k = ed(&mut h).s.resolve("AlphaSword").unwrap();
    ed(&mut h).open(k);
    steps(&mut h, 2);
    // Запись закрыта и открыта снова через меню «Вид».
    click(&mut h, "Вид");
    h.get_by_role_and_label(eframe::egui::accesskit::Role::CheckBox, "Запись").click();
    steps(&mut h, 3);
    assert_eq!(h.query_all_by_label_contains("Урон").count(), 0);
    ed(&mut h).show_pane(Pane::Record);
    steps(&mut h, 3);
    assert!(h.query_all_by_label_contains("Урон").count() >= 1);
    // Переход к рабочему месту открывает его панель, даже если её закрыли.
    click(&mut h, "Вид");
    h.get_by_role_and_label(eframe::egui::accesskit::Role::CheckBox, "Скрипты").click();
    steps(&mut h, 3);
    ed(&mut h).go(Mode::Scripts);
    steps(&mut h, 3);
    h.get_by_label("Обновить");
    // Проверка плагина сама показывает свою панель.
    h.key_press(eframe::egui::Key::F5);
    settle(&mut h);
    h.get_by_label("Проверить снова");
    click(&mut h, "Вид");
    click(&mut h, "Вернуть обычное расположение");
    assert!(h.query_by_label("Проверить снова").is_none() && ed(&mut h).mode == Mode::Scripts);
}

/// Вместо видеокарты: цвет кадра зависит от поворота камеры, все просьбы записываются.
struct Fake(std::sync::Arc<std::sync::Mutex<Vec<String>>>);
impl fk_app::preview::Painter for Fake {
    fn load(&mut self, w: &fk_app::preview::Want) -> Result<fk_app::preview::Info, String> {
        self.0.lock().unwrap().push(format!("{} {:?}{}", w.path, w.swaps.iter().map(|s| format!("{}={}", s.shape, s.textures[0])).collect::<Vec<_>>(), w.actor.as_ref().map_or("", |a| if a.female { " NPC ж" } else { " NPC м" }).to_string() + if w.wires { " каркас" } else { "" } + if w.fall { " падение" } else { "" }));
        match w.path.as_str() {
            "плохая.nif" => Err("Модель повреждена".into()),
            "упала.nif" => panic!("проверка: сбой при разборе модели"),
            _ => Ok(fk_app::preview::Info { home: fk_render::camera::Camera { target: [0.0; 3], distance: 10.0, yaw: 0.0, pitch: 0.0, fov: 0.8, radius: 3.0 }, source: "Skyrim - Meshes0.bsa".into(), shapes: 3, triangles: 120, notes: vec!["Текстура a.dds: файла нет".into()], motions: if w.actor.is_some() { vec!["mt_idle.hkx".into(), "mt_run.hkx".into(), "sit.hkx".into()] } else { vec![] }.into(), playing: w.actor.as_ref().map(|_| (w.motion.clone().unwrap_or("mt_idle.hkx".into()), 2.0)).filter(|p| !p.0.is_empty()), live: w.fall || w.path == "огонь.nif", solid: if w.path == "щит.nif" { "тел 1, масса 9".into() } else { String::new() }, falls: w.path == "щит.nif" }),
        }
    }
    fn frame(&mut self, l: &fk_app::preview::Look) -> Result<Vec<u8>, String> {
        // Спереди модель не видна, сбоку появляется точка.
        let mut px = [0, 0, 0, 255].repeat((l.size.0 * l.size.1) as usize);
        px[4] = (l.cam.yaw * 100.0) as u8;
        Ok(px)
    }
}

#[test]
fn preview_shows_the_model_of_the_record() {
    use eframe::egui::{self, vec2, PointerButton};
    let (_t, mut h) = harness();
    let calls: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let c = calls.clone();
    ed(&mut h).preview.start = Some(Box::new(move || Ok(Box::new(Fake(c)))));
    let wait = |h: &mut Harness<'static, fk_app::App>, f: &dyn Fn(&mut Editor) -> bool| {
        let t = std::time::Instant::now();
        loop {
            steps(h, 1);
            if f(ed(h)) {
                return;
            }
            assert!(t.elapsed().as_secs() < 20, "просмотр не ответил");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    steps(&mut h, 3);
    h.get_by_label("Выберите запись, чтобы увидеть её модель");
    let k = ed(&mut h).s.resolve("AlphaSword").unwrap();
    ed(&mut h).open(k);
    steps(&mut h, 2);
    h.get_by_label("У этой записи нет модели");
    assert!(calls.lock().unwrap().is_empty(), "без модели видеокарта не нужна");
    // Путь вписан в запись — модель появилась сама.
    let set = |h: &mut Harness<'static, fk_app::App>, p: &str| {
        let e = ed(h);
        let ops = [EOp::Add("Model".into()), EOp::Set("Model".into(), EVal::Val(Val::Str(p.into())))];
        let has = fk_core::tree::find(&e.s.decode_winner(k).unwrap().1.nodes, "Model").is_some_and(|n| n.val().is_some());
        e.s.edit(k, &ops[has as usize..]).unwrap();
    };
    set(&mut h, "меч.nif");
    wait(&mut h, &|e| e.preview.image.is_some());
    steps(&mut h, 2);
    h.get_by_label("Skyrim - Meshes0.bsa · форм 3 · треугольников 120");
    h.get_by_label("замечаний: 1");
    h.get_by_label("модель не видна");
    let r = h.get_by_role_and_label(egui::accesskit::Role::Image, "Просмотр модели").rect();
    let (l, _) = ed(&mut h).preview.image.clone().unwrap();
    assert_eq!((l.size.0 as f32, l.size.1 as f32), (r.width().trunc(), r.height().trunc()));
    // Мышь: левой — вращение, правой — сдвиг, колесо — ближе, двойной щелчок — всё сначала.
    let drag = |h: &mut Harness<'static, fk_app::App>, b: PointerButton| {
        let at = r.center();
        h.event(egui::Event::PointerMoved(at));
        for (p, on) in [(at, true), (at + vec2(30.0, 10.0), false)] {
            h.event(egui::Event::PointerMoved(p));
            steps(h, 1);
            h.event(egui::Event::PointerButton { pos: p, button: b, pressed: on, modifiers: Default::default() });
            steps(h, 1);
        }
        ed(h).preview.cam.unwrap()
    };
    let a = drag(&mut h, PointerButton::Primary);
    assert!(a.yaw > 0.2 && a.pitch > 0.05 && a.target == [0.0; 3], "{a:?}");
    let b = drag(&mut h, PointerButton::Secondary);
    assert!(b.yaw == a.yaw && b.target != a.target, "{b:?}");
    h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, 120.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() });
    steps(&mut h, 10);
    assert!(ed(&mut h).preview.cam.unwrap().distance < 10.0);
    wait(&mut h, &|e| e.preview.image.as_ref().is_some_and(|i| Some(i.0.cam) == e.preview.cam));
    steps(&mut h, 1);
    assert!(h.query_by_label("модель не видна").is_none(), "сбоку она уже видна");
    h.get_by_label("⟲").click();
    steps(&mut h, 2);
    assert_eq!(ed(&mut h).preview.cam.unwrap().yaw, 0.0);
    // Ошибка и даже сбой в одной модели не мешают показать следующую.
    for (p, text) in [("плохая.nif", "Модель повреждена"), ("упала.nif", "Внутренняя ошибка просмотра")] {
        set(&mut h, p);
        wait(&mut h, &|e| matches!(&e.preview.info, Some(Err(x)) if x.starts_with(text)));
    }
    set(&mut h, "щит.nif");
    wait(&mut h, &|e| matches!(&e.preview.info, Some(Ok(_))) && e.preview.image.is_some());
    // Огонь горит сам: время идёт, пока его не остановят, и прокручивать нечего.
    set(&mut h, "огонь.nif");
    wait(&mut h, &|e| e.preview.play && e.preview.time > 0.0);
    assert!(h.query_by_label("Время движения").is_none());
    h.get_by_label("Стоп").click();
    steps(&mut h, 2);
    let at = ed(&mut h).preview.time;
    steps(&mut h, 3);
    assert_eq!(ed(&mut h).preview.time, at);
    set(&mut h, "щит.nif");
    wait(&mut h, &|e| matches!(&e.preview.info, Some(Ok(i)) if !i.live) && e.preview.image.is_some());
    assert!(!ed(&mut h).preview.play && h.query_by_label("Пуск").is_none());
    // Столкновения и падение: переключатели видны только у модели с телами, вид при этом не сбивается.
    let cam = ed(&mut h).preview.cam;
    let n = calls.lock().unwrap().len();
    h.get_by_label("Столкновения").click();
    wait(&mut h, &|_| calls.lock().unwrap().len() == n + 1);
    h.get_by_label("Падение").click();
    wait(&mut h, &|e| calls.lock().unwrap().len() == n + 2 && e.preview.play && e.preview.time > 0.0);
    assert!(calls.lock().unwrap()[n].ends_with(" каркас") && calls.lock().unwrap()[n + 1].ends_with(" каркас падение"));
    assert_eq!(ed(&mut h).preview.cam, cam);
    h.get_by_label("Падение").click();
    wait(&mut h, &|e| calls.lock().unwrap().len() == n + 3 && !e.preview.play && matches!(&e.preview.info, Some(Ok(_))));
    // У другой модели падение выключено, а каркас остаётся: его смотрят подряд у многих.
    set(&mut h, "меч.nif");
    wait(&mut h, &|e| matches!(&e.preview.info, Some(Ok(i)) if i.solid.is_empty()));
    assert!(h.query_by_label("Столкновения").is_none() && ed(&mut h).preview.wires && !ed(&mut h).preview.fall);
    set(&mut h, "щит.nif");
    wait(&mut h, &|e| matches!(&e.preview.info, Some(Ok(i)) if i.falls));
    // Перечитать с диска.
    let n = calls.lock().unwrap().len();
    h.get_all_by_label("Обновить").next().unwrap().click();
    wait(&mut h, &|_| calls.lock().unwrap().len() == n + 1);
    assert_eq!(calls.lock().unwrap().iter().map(|c| c.split(' ').next().unwrap().to_string()).collect::<Vec<_>>(), ["меч.nif", "плохая.nif", "упала.nif", "щит.nif", "огонь.nif", "щит.nif", "щит.nif", "щит.nif", "щит.nif", "меч.nif", "щит.nif", "щит.nif"]);
}

/// У NPC в просмотре он сам целиком: внешность собрана из записей и меняется вместе с ними.
#[test]
fn preview_shows_the_whole_npc() {
    use fk_core::plugin::{encode_subs, Header, Rec, RecHeader, Sub};
    isolate();
    let t = tempfile::tempdir().unwrap();
    // Расу в программе создать нельзя, поэтому она лежит в готовом мастере.
    let z = |s: &str| [s.as_bytes(), b"\0"].concat();
    let subs = [Sub::new(b"EDID", z("TestRace")), Sub::new(b"DESC", z("")), Sub::new(b"DATA", vec![0; 128]), Sub::new(b"MNAM", vec![]), Sub::new(b"ANAM", z("скелет.nif")), Sub::new(b"FNAM", vec![]), Sub::new(b"ANAM", z("скелет_ж.nif"))];
    let race = Rec { h: RecHeader { sig: *b"RACE", flags: 0, form_id: 0x800, vcs: 0, version: 44, unk: 0 }, payload: encode_subs(&subs).into() };
    let (mut head, mut body) = (vec![], vec![]);
    let mut h = Header::new(false, 1.7);
    h.h.flags = 1;
    h.write(&mut head);
    race.write(&mut body);
    head.extend(b"GRUP");
    head.extend((body.len() as u32 + 24).to_le_bytes());
    head.extend(b"RACE");
    head.extend([0; 12]);
    head.extend(body);
    std::fs::write(t.path().join("Skyrim.esm"), head).unwrap();
    let mut s = Session::load(t.path(), &["Skyrim.esm".into()], ActiveSpec::New { name: "Ui.esp".into(), light: true, version: 1.7 }, "russian").unwrap();
    let npc = s.create(*b"NPC_", "Bjorn").unwrap();
    let race = s.resolve("TestRace").unwrap();
    s.edit(npc, &[EOp::Set("Race".into(), EVal::Form(Some(race)))]).unwrap();
    let mut app = fk_app::App::new(Some(t.path().display().to_string()), None, None);
    app.screen = Screen::Edit(Box::new(editor(s)));
    let mut h = Harness::builder().with_size([1500.0, 900.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
    let calls: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let c = calls.clone();
    ed(&mut h).preview.start = Some(Box::new(move || Ok(Box::new(Fake(c)))));
    ed(&mut h).open(npc);
    let wait = |h: &mut Harness<'static, fk_app::App>, n: usize| {
        let t = std::time::Instant::now();
        while calls.lock().unwrap().len() < n {
            steps(h, 1);
            assert!(t.elapsed().as_secs() < 20, "просмотр не ответил");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    wait(&mut h, 1);
    ed(&mut h).s.edit(npc, &[EOp::Set("Config.Flags".into(), EVal::Val(Val::Int(1)))]).unwrap();
    wait(&mut h, 2);
    // Движение: сначала стойка без хода времени, затем выбранное из списка пошло само.
    let info = |h: &mut Harness<'static, fk_app::App>, f: &dyn Fn(&mut Editor) -> bool| {
        let t = std::time::Instant::now();
        while !f(ed(h)) {
            steps(h, 1);
            assert!(t.elapsed().as_secs() < 20, "просмотр не ответил");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let name = |e: &mut Editor| if let Some(Ok(i)) = &e.preview.info { i.playing.as_ref().map(|p| p.0.clone()) } else { None };
    info(&mut h, &|e| name(e).as_deref() == Some("mt_idle.hkx") && e.preview.image.is_some());
    assert_eq!((ed(&mut h).preview.play, ed(&mut h).preview.time), (false, 0.0));
    h.get_by_label("Движение").click();
    steps(&mut h, 2);
    h.get_by_label("Поиск движения").click();
    steps(&mut h, 1);
    h.get_by_label("Поиск движения").type_text("run");
    steps(&mut h, 2);
    assert!(h.query_by_label("sit.hkx").is_none(), "поиск сузил список");
    h.get_by_label("mt_run.hkx").click();
    info(&mut h, &|e| name(e).as_deref() == Some("mt_run.hkx") && e.preview.time > 0.0);
    h.get_by_label("Стоп").click();
    steps(&mut h, 2);
    let at = ed(&mut h).preview.time;
    steps(&mut h, 3);
    assert_eq!((ed(&mut h).preview.time, ed(&mut h).preview.play), (at, false));
    let c = calls.lock().unwrap();
    assert!(c[0].starts_with("скелет.nif") && c[0].ends_with("NPC м") && c[1].starts_with("скелет_ж.nif") && c[1].ends_with("NPC ж"), "{c:?}");
}

#[test]
fn an_older_file_is_brought_back_from_its_copy() {
    isolate();
    let t = tempfile::tempdir().unwrap();
    let mut s = Session::load(t.path(), &[], ActiveSpec::New { name: "Copied.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    s.create(*b"WEAP", "FirstSword").unwrap();
    let mut app = fk_app::App::new(Some(t.path().display().to_string()), None, None);
    app.screen = Screen::Edit(Box::new(editor(s)));
    let mut h = Harness::builder().with_size([1500.0, 900.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
    let file = t.path().join("Copied.esp");
    ed(&mut h).save(false);
    settle(&mut h);
    let first = std::fs::read(&file).unwrap();
    ed(&mut h).s.create(*b"WEAP", "SecondSword").unwrap();
    ed(&mut h).save(false);
    settle(&mut h);
    assert_ne!(std::fs::read(&file).unwrap(), first);
    // Чужая копия новее нашей: её поиск должен спрятать, а кнопка — не тронуть.
    let dir = fk_core::env::config_dir().join("backups");
    let other = t.path().join("Other.esp");
    std::fs::write(&other, "нетронутый").unwrap();
    std::fs::write(dir.join("Other.esp.20990101-000000.bak"), "чужая копия").unwrap();
    click(&mut h, "Файл");
    h.get_by_label_contains("Резервные копии…").click();
    steps(&mut h, 3);
    ed(&mut h).copies.policy = Some(Default::default());
    // Поле само не выделено: сначала щелчок, иначе набранное никуда не попадёт.
    h.get_by_label("Поиск копии").click();
    steps(&mut h, 2);
    h.get_by_label("Поиск копии").type_text("Copied.esp");
    steps(&mut h, 3);
    assert_eq!(ed(&mut h).copies.find, "Copied.esp");
    assert_eq!(h.query_all_by_label("Вернуть").count(), 1, "в списке только найденное");
    // Пока есть несохранённые правки, свой файл не возвращается.
    ed(&mut h).s.create(*b"WEAP", "ThirdSword").unwrap();
    steps(&mut h, 2);
    click(&mut h, "Вернуть");
    assert_ne!(std::fs::read(&file).unwrap(), first);
    ed(&mut h).s.undo();
    steps(&mut h, 2);
    h.query_all_by_label("Вернуть").next().unwrap().click();
    h.run_steps(3);
    let said = match &h.state().screen { Screen::Edit(e) => format!("{:?}", e.msg.as_ref().map(|m| (&m.0, m.1))), _ => "закрыт".into() };
    println!("возврат копии: {said}, повторов записи {}", fk_core::plugin::RETRIES.load(std::sync::atomic::Ordering::Relaxed));
    assert!(std::fs::read(&file).unwrap() == first, "файл не вернулся: {said}");
    assert_eq!(std::fs::read_to_string(&other).unwrap(), "нетронутый");
    std::fs::remove_file(dir.join("Other.esp.20990101-000000.bak")).unwrap();
    assert!(!matches!(h.state().screen, Screen::Edit(_)), "плагин открывают заново");
}

#[test]
fn a_mod_is_packed_from_the_menu() {
    use fk_core::bsa::{self, Bsa, From};
    use fk_core::session::{EOp, EVal};
    isolate();
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let mut s = Session::load(d, &[], ActiveSpec::New { name: "Packed.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let k = s.create(*b"WEAP", "MySword").unwrap();
    let _ = s.edit(k, &[EOp::Add("Model".into())]);
    s.edit(k, &[EOp::Set("Model".into(), EVal::Val(Val::Str("My\\Sword.nif".into())))]).unwrap();
    let lost = s.create(*b"WEAP", "MyLost").unwrap();
    let _ = s.edit(lost, &[EOp::Add("Model".into())]);
    s.edit(lost, &[EOp::Set("Model".into(), EVal::Val(Val::Str("My\\Lost.nif".into())))]).unwrap();
    let put = |p: &str, b: &[u8]| {
        std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
        std::fs::write(d.join(p), b).unwrap();
    };
    put("meshes/my/sword.nif", &[1; 5000]);
    put("meshes/actors/character/facegendata/facegeom/packed.esp/00000800.nif", b"nif");
    put("textures/actors/character/facegendata/facetint/packed.esp/00000800.dds", b"dds");
    // В прежнем архиве есть файл, которого отдельно уже нет.
    bsa::write(&d.join("Packed.bsa"), &[("meshes\\my\\old.nif".into(), From::Bytes(vec![2; 90]))], true, &|_| true).unwrap();
    let mut app = fk_app::App::new(Some(d.display().to_string()), None, None);
    app.screen = Screen::Edit(Box::new(editor(s)));
    let mut h = Harness::builder().with_size([1500.0, 900.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
    let done = |h: &mut Harness<'static, fk_app::App>| {
        let t = std::time::Instant::now();
        while ed(h).pack.busy() || ed(h).pack.found.is_none() {
            steps(h, 1);
            assert!(t.elapsed().as_secs() < 20, "упаковка не ответила");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        steps(h, 2);
    };
    click(&mut h, "Файл");
    h.get_by_label_contains("Упаковать мод в архив…").click();
    steps(&mut h, 2);
    ed(&mut h).pack.choice = Some(Default::default());
    done(&mut h);
    assert!(h.query_by_label("Не найдено файлов: 1").is_some());
    assert_eq!(ed(&mut h).pack.on, [true; 4]);
    // Старый файл из архива больше не нужен: галочку снимают.
    h.get_by_label("Взять meshes\\my\\old.nif").click();
    steps(&mut h, 2);
    let read = |n: &str| Bsa::open(&d.join(n)).unwrap().names().map(String::from).collect::<Vec<_>>();
    // Прежний архив держит открытым кто-то ещё, как окно просмотра моделей.
    let held = Bsa::open(&d.join("Packed.bsa")).unwrap();
    h.get_by_label("Упаковать").click();
    steps(&mut h, 1);
    done(&mut h);
    let said = ed(&mut h).pack.said.clone().unwrap();
    assert!(!said.1 && said.0.contains("Packed.bsa: файлов 2") && said.0.contains("Packed - Textures.bsa: файлов 1"), "{said:?}");
    let mut v = read("Packed.bsa");
    v.sort();
    assert_eq!(v, ["meshes\\actors\\character\\facegendata\\facegeom\\packed.esp\\00000800.nif", "meshes\\my\\sword.nif"]);
    assert_eq!(read("Packed - Textures.bsa").len(), 1);
    assert_eq!(held.read("meshes\\my\\old.nif").unwrap().unwrap(), [2; 90], "кто держал архив, дочитывает прежний");
    drop(held);
    let spare = fk_core::backups::list(&fk_core::env::config_dir().join("backups")).into_iter().find(|s| s.file == "Packed.bsa").unwrap();
    assert_eq!(Bsa::open(&spare.path).unwrap().read("meshes\\my\\old.nif").unwrap().unwrap(), [2; 90], "прежний архив — в копиях");
    // Всё в одном архиве: отдельный архив текстур больше не нужен и не остаётся.
    h.get_by_label("Текстуры отдельным архивом").click();
    steps(&mut h, 2);
    h.get_by_label("Упаковать").click();
    steps(&mut h, 1);
    done(&mut h);
    assert!(read("Packed.bsa").len() == 3 && !d.join("Packed - Textures.bsa").exists(), "{:?}", ed(&mut h).pack.said);
    let left: Vec<String> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.contains("new") || n.contains("fk")).collect();
    assert!(left.is_empty(), "остались рабочие файлы: {left:?}");
}

#[path = "../../fk-model/tests/common/mod.rs"]
mod head;

#[test]
fn faces_are_made_for_the_npcs_that_need_them() {
    use fk_core::face;
    use fk_core::session::{EOp, EVal};
    isolate();
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let put = |p: &str, b: &[u8]| {
        std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
        std::fs::write(d.join(p), b).unwrap();
    };
    put("meshes/my/head.nif", &head::part(4, &[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]));
    put("meshes/my/chargen.tri", &head::tri(3, &[("NoseUp", [0, 0, 100]), ("NoseDown", [0, 0, -100])]));
    let mut s = Session::load(d, &[], ActiveSpec::New { name: "Faces.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let text = |v: &str| EVal::Val(Val::Str(v.into()));
    let race = s.create(*b"RACE", "MyRace").unwrap();
    s.edit(race, &[EOp::Set("DATA.Flags".into(), EVal::Val(Val::Int(3)))]).unwrap();
    let part = s.create(*b"HDPT", "MyHead").unwrap();
    let _ = s.edit(part, &[EOp::Add("Model".into())]);
    s.edit(part, &[EOp::Set("Model".into(), text("my\\head.nif")), EOp::Set("Type".into(), EVal::Val(Val::Int(1))), EOp::Add("Parts".into())]).unwrap();
    s.edit(part, &[EOp::Set("Parts[0].PartType".into(), EVal::Val(Val::Int(2))), EOp::Set("Parts[0].Filename".into(), text("my\\chargen.tri"))]).unwrap();
    let npc = |s: &mut Session, id: &str| {
        let k = s.create(*b"NPC_", id).unwrap();
        s.edit(k, &[EOp::Set("Race".into(), EVal::Form(Some(race))), EOp::Add("HeadParts".into())]).unwrap();
        let _ = s.edit(k, &[EOp::Add("FaceMorph".into())]);
        s.edit(k, &[EOp::Set("HeadParts[0]".into(), EVal::Form(Some(part)))]).unwrap();
        k
    };
    let bjorn = npc(&mut s, "Bjorn");
    // Второй берёт внешность у первого: своё лицо ему не нужно.
    let twin = npc(&mut s, "Twin");
    s.edit(twin, &[EOp::Add("Template".into())]).unwrap();
    s.edit(twin, &[EOp::Set("Template".into(), EVal::Form(Some(bjorn))), EOp::Set("Config.TemplateFlags".into(), EVal::Val(Val::Int(1)))]).unwrap();
    assert_eq!(face::needed(&s).iter().map(|x| x.0).collect::<Vec<_>>(), [bjorn]);
    let mut app = fk_app::App::new(Some(d.display().to_string()), None, None);
    app.screen = Screen::Edit(Box::new(editor(s)));
    let mut h = Harness::builder().with_size([1500.0, 900.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
    let done = |h: &mut Harness<'static, fk_app::App>| {
        let t = std::time::Instant::now();
        while ed(h).faces.busy() || ed(h).faces.rows.is_none() {
            steps(h, 1);
            assert!(t.elapsed().as_secs() < 20, "лица не готовы");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        steps(h, 2);
    };
    let state = |h: &mut Harness<'static, fk_app::App>| ed(h).faces.rows.as_ref().unwrap().iter().map(|r| format!("{:?}", r.state)).collect::<Vec<_>>();
    click(&mut h, "Запись");
    h.get_by_label_contains("Лица NPC (FaceGen)…").click();
    steps(&mut h, 2);
    done(&mut h);
    assert_eq!(state(&mut h), ["Lost"]);
    assert!(h.query_by_label("нет файлов").is_some());
    h.get_by_label("Создать отмеченные: 1").click();
    steps(&mut h, 1);
    done(&mut h);
    assert!(ed(&mut h).faces.said.as_ref().is_some_and(|s| !s.1 && s.0.contains("Создано лиц: 1")), "{:?}", ed(&mut h).faces.said);
    assert_eq!(state(&mut h), ["Ready"]);
    let id = fk_core::session::key_id(bjorn);
    let file = d.join(format!("meshes/actors/character/facegendata/facegeom/faces.esp/{id:08x}.nif"));
    let first = std::fs::read(&file).unwrap();
    assert!(d.join(format!("textures/actors/character/facegendata/facetint/faces.esp/{id:08x}.dds")).is_file());
    // Ползунок сдвинут — готовый файл больше не подходит; Ctrl+F4 делает новый, прежний остаётся в копиях.
    ed(&mut h).s.edit(bjorn, &[EOp::Set("FaceMorph.NoseUp".into(), EVal::Val(Val::F32(1.0)))]).unwrap();
    steps(&mut h, 2);
    h.get_by_label("Обновить: записи изменились").click();
    steps(&mut h, 1);
    done(&mut h);
    assert_eq!(state(&mut h), ["Old"]);
    h.get_by_label("Создать отмеченные: 1").click();
    steps(&mut h, 1);
    done(&mut h);
    assert_eq!(state(&mut h), ["Ready"]);
    assert_ne!(std::fs::read(&file).unwrap(), first);
    let spare = fk_core::backups::list(&fk_core::env::config_dir().join("backups")).into_iter().find(|s| s.file.starts_with("facegeom~Faces.esp~")).unwrap();
    assert_eq!(std::fs::read(&spare.path).unwrap(), first);
}

#[test]
fn distant_land_is_made_for_a_new_world() {
    use fk_core::place::Site;
    use fk_core::session::{EOp, EVal};
    use fk_core::world::Spot;
    use fk_model::far::{kinds, trees, write_kinds, write_trees, Kind, Tree};
    use fk_model::nif::{Block, Nif};
    isolate();
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let put = |p: &str, b: &[u8]| {
        std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
        std::fs::write(d.join(p), b).unwrap();
    };
    put("meshes/lod/wall_lod.nif", &head::slab());
    let mut s = Session::load(d, &[], ActiveSpec::New { name: "Island.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let path = |p: &str| { let mut b = p.as_bytes().to_vec(); b.resize(260, 0); EVal::Val(Val::Bytes(b)) };
    let wall = s.create(*b"STAT", "Wall").unwrap();
    let _ = s.edit(wall, &[EOp::Add("DistantLOD".into())]);
    s.edit(wall, &[EOp::Set("DistantLOD.Level0".into(), path("LOD\\Wall_LOD.nif")), EOp::Set("DistantLOD.Level1".into(), path("LOD\\Lost_LOD.nif"))]).unwrap();
    let (pine, palm) = (s.create(*b"TREE", "Pine").unwrap(), s.create(*b"TREE", "Palm").unwrap());
    let at = |x: f32, y: f32, scale: f32| Spot { pos: [x, y, 50.0], rot: [0.0, 0.0, 1.0], scale };
    // Мир с готовыми картинками деревьев: в нём стоит сосна.
    let old = s.create_world("OldWorld").unwrap();
    let seen = s.place(pine, Site::World(old), at(100.0, 100.0, 1.0)).unwrap();
    let w = s.create_world("MyIsland").unwrap();
    for c in [(0, 0), (1, 0), (5, 5)] { s.create_land(w, c).unwrap(); }
    s.place(wall, Site::World(w), at(4096.0 * 1.5, 1000.0, 2.0)).unwrap();
    let hidden = s.place(wall, Site::World(w), at(300.0, 300.0, 1.0)).unwrap();
    s.set_record_flag(hidden, 0x800, true).unwrap();
    let mine = s.place(pine, Site::World(w), at(2000.0, 2000.0, 1.5)).unwrap();
    s.place(palm, Site::World(w), at(2500.0, 2000.0, 1.0)).unwrap();
    // Куст ниже 394 единиц издалека не виден.
    let bush = s.create(*b"TREE", "Bush").unwrap();
    let tall = |s: &mut Session, k, z| { s.edit(k, &[EOp::Set("Bounds.Z2".into(), EVal::Val(Val::Int(z)))]).unwrap(); };
    tall(&mut s, bush, 392);
    tall(&mut s, palm, 396);
    s.place(bush, Site::World(w), at(2700.0, 2000.0, 1.0)).unwrap();
    put("meshes/terrain/oldworld/trees/oldworld.lst", &write_kinds(&[Kind { size: [300.0, 700.0], from: [0.0, 0.0], to: [0.5, 1.0] }]));
    put("meshes/terrain/oldworld/trees/oldworld.4.0.0.btt", &write_trees(&[Tree { kind: 0, pos: [100.0, 100.0, 50.0], yaw: 0.0, scale: 1.0, form: s.file_id(seen) }]));
    put("textures/terrain/oldworld/trees/oldworldtreelod.dds", &fk_model::dds::write(vec![[10, 200, 30, 255]; 64 * 64], 64, 5, true));
    // Готовые плитки мира важнее роста: высокой пальмы в них нет, а куст есть — так и останется.
    s.place(palm, Site::World(old), at(200.0, 200.0, 1.0)).unwrap();
    let low = s.place(bush, Site::World(old), at(300.0, 200.0, 1.0)).unwrap();
    // Пальму за пределами готовых плиток они не судят, но вид у неё тот же.
    s.place(palm, Site::World(old), at(9.0 * 4096.0, 200.0, 1.0)).unwrap();
    let tile = |v: &[Key]| write_trees(&v.iter().map(|k| Tree { kind: 0, pos: [0.0; 3], yaw: 0.0, scale: 1.0, form: s.file_id(*k) }).collect::<Vec<_>>());
    put("meshes/terrain/oldworld/trees/oldworld.4.0.0.btt", &tile(&[seen, low]));
    let plan = fk_model::lodgen::Plan::new(&s, &fk_model::assets::Assets::open(d, &[]), old, &|| true).unwrap();
    let mut want = vec![pine, bush];
    want.sort_unstable();
    assert_eq!(plan.tree_kinds(), want);
    assert!(plan.notes.iter().any(|n| n.contains("Palm")), "{:?}", plan.notes);
    put("meshes/terrain/oldworld/trees/oldworld.4.0.0.btt", &tile(&[seen]));
    // Чужая плитка на месте нашей: она должна уйти в копии, а не пропасть.
    put("meshes/terrain/myisland/myisland.4.0.0.btr", b"other");
    let form = s.file_id(mine);
    let mut app = fk_app::App::new(Some(d.display().to_string()), None, None);
    app.screen = Screen::Edit(Box::new(editor(s)));
    let mut h = Harness::builder().with_size([1500.0, 900.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
    click(&mut h, "Файл");
    h.get_by_label_contains("Дальняя земля (LOD)…").click();
    steps(&mut h, 3);
    ed(&mut h).lod.order.world = Some(w);
    steps(&mut h, 2);
    h.get_by_label("Создать").click();
    let start = std::time::Instant::now();
    steps(&mut h, 1);
    while ed(&mut h).lod.busy() {
        steps(&mut h, 1);
        assert!(start.elapsed().as_secs() < 60, "дальняя земля не готова");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let (said, out) = (ed(&mut h).lod.said.clone().unwrap().0, ed(&mut h).lod.last.clone().unwrap());
    let read = |p: &str| std::fs::read(d.join(p)).unwrap_or_else(|_| panic!("нет {p}: {said}"));
    // Настройки мира: угол, сторона, уровни от 4 до 32.
    assert_eq!(read("lodsettings/myisland.lod"), [0, 0, 0, 0, 32, 0, 0, 0, 4, 0, 0, 0, 32, 0, 0, 0]);
    for n in ["4.0.0", "4.4.4", "8.0.0", "16.0.0", "32.0.0"] {
        let m = Nif::read(&read(&format!("meshes/terrain/myisland/myisland.{n}.btr"))).unwrap();
        assert!(m.unread.is_empty() && m.broken.is_empty(), "{n}");
        for t in ["", "_n"] { fk_model::dds::Texture::read(&read(&format!("textures/terrain/myisland/myisland.{n}{t}.dds"))).unwrap(); }
    }
    // Видимая стена стоит на своём месте; выключенной нет.
    let m = Nif::read(&read("meshes/terrain/myisland/objects/myisland.4.0.0.bto")).unwrap();
    assert!(m.unread.is_empty() && m.broken.is_empty(), "{:?} {:?}", m.unread, m.broken);
    let shapes: Vec<_> = m.blocks.iter().filter_map(|b| if let Block::Shape(s) = b { Some(s) } else { None }).collect();
    assert_eq!((shapes.len(), shapes[0].tris.len(), shapes[0].av.tr.s), (1, 2, 4.0));
    let p = shapes[0].verts.pos[0].map(|x| x * 4.0);
    assert!((p[0] - 6144.0).abs() < 0.1 && (p[1] - 1000.0).abs() < 0.1 && (p[2] - 70.0).abs() < 0.1, "{p:?}");
    assert!(m.blocks.iter().any(|b| matches!(b, Block::Textures(t) if t[0] == "data\\textures\\lod\\wall.dds")));
    // Дерево из готового мира узнано, для второго картинки нет, и об этом сказано.
    let (k, v) = (kinds(&read("meshes/terrain/myisland/trees/myisland.lst")), trees(&read("meshes/terrain/myisland/trees/myisland.4.0.0.btt")));
    assert_eq!((k.len(), k[&0].size, v), (1, [300.0, 700.0], vec![Tree { kind: 0, pos: [2000.0, 2000.0, 50.0], yaw: 1.0, scale: 1.5, form }]));
    assert!(said.contains("Нет картинки для дали у деревьев: Palm") && said.contains("lost_lod.nif"), "{said}");
    assert!(said.contains("Не видны издалека, как в игре (1): Bush"), "{said}");
    let spare = out.spare.unwrap();
    assert_eq!(std::fs::read(spare.join("meshes/terrain/myisland/myisland.4.0.0.btr")).unwrap(), b"other");
    std::fs::remove_dir_all(spare).unwrap();
    // Одна плитка: удалённая создаётся заново, остальные не трогаются.
    fn wait(h: &mut Harness<'static, fk_app::App>) -> (String, bool) {
        let start = std::time::Instant::now();
        steps(h, 1);
        while ed(h).lod.busy() { steps(h, 1); assert!(start.elapsed().as_secs() < 60); std::thread::sleep(std::time::Duration::from_millis(5)); }
        ed(h).lod.said.clone().unwrap()
    }
    let land = "meshes/terrain/myisland/myisland.8.0.0.btr";
    let was = read(land);
    std::fs::remove_file(d.join(land)).unwrap();
    std::fs::remove_file(d.join("meshes/terrain/myisland/myisland.4.4.4.btr")).unwrap();
    (ed(&mut h).lod.level, ed(&mut h).lod.cell) = (8, [5, 3]);
    ed(&mut h).lod.order.trees = false;
    ed(&mut h).lod_one();
    let said = wait(&mut h);
    assert!(read(land) == was && !d.join("meshes/terrain/myisland/myisland.4.4.4.btr").exists(), "{said:?}");
    // Сетка плитки — в файл и обратно: модель та же, что была посчитана.
    let obj = d.join("tile.obj");
    ed(&mut h).lod_mesh(obj.clone(), false);
    wait(&mut h);
    let text = std::fs::read_to_string(&obj).unwrap();
    assert!(text.contains("o land") && text.contains("\nf "));
    ed(&mut h).lod_mesh(obj.clone(), true);
    let said = wait(&mut h);
    let count = |b: &[u8]| Nif::read(b).unwrap().blocks.iter().filter_map(|b| if let Block::Shape(s) = b { Some(s.tris.len()) } else { None }).collect::<Vec<_>>();
    assert_eq!(count(&read(land)), count(&was), "{said:?}");
    assert!(!said.1, "{said:?}");
    // Половина земли: сетка ставится, но о дыре сказано.
    std::fs::write(&obj, "v 0 0 0\nv 32768 0 0\nv 32768 32768 0\nf 1 2 3\n").unwrap();
    ed(&mut h).lod_mesh(obj, true);
    let said = wait(&mut h);
    assert!(said.1 && said.0.contains("50 %") && count(&read(land))[0] == 5, "{said:?} {:?}", count(&read(land)));
    // Что тяжёлого: стена, один раз, два треугольника; второй модели нет.
    ed(&mut h).start_check(fk_app::checks::Check::Far);
    let start = std::time::Instant::now();
    while ed(&mut h).checks.busy() { steps(&mut h, 1); assert!(start.elapsed().as_secs() < 60); }
    let r = ed(&mut h).checks.got.clone().unwrap();
    assert_eq!((r.lines.len(), r.lines[0].cells[1..5].to_vec()), (1, ["1", "2", "0", "—"].map(String::from).to_vec()));
}

fn open_rec(h: &mut Harness<'static, fk_app::App>, sig: &fk_core::Sig, k: Key) {
    ed(h).scope = fk_app::scope_of(*sig);
    ed(h).current = Some(k);
    steps(h, 3);
}

#[test]
fn a_perk_action_is_added_with_its_code() {
    let (_t, mut h) = harness();
    let k = ed(&mut h).s.resolve("UiPerk").unwrap();
    open_rec(&mut h, b"PERK", k);
    click(&mut h, "Действия при активации");
    h.run_steps(20);
    click(&mut h, "+ Действие");
    assert!(!failed(&mut h), "{:?}", ed(&mut h).msg);
    click(&mut h, "+ Действие");
    let c = ed(&mut h).s.choices(k);
    assert_eq!(c.iter().map(|c| c.fragment).collect::<Vec<_>>(), [0, 1]);
    let f = ed(&mut h).s.fragments(k).unwrap();
    assert_eq!(f.iter().map(|e| e.func.as_str()).collect::<Vec<_>>(), ["Fragment_0", "Fragment_1"]);
    let doc = ed(&mut h).code.docs.iter().find(|d| d.name.starts_with("PRKF_UiPerk")).expect("исходник");
    assert!(doc.text.contains("Function Fragment_1(ObjectReference akTargetRef, Actor akActor)"), "{}", doc.text);
}

#[test]
fn the_procedure_tree_is_drawn_and_edited() {
    let (_t, mut h) = harness();
    let k = ed(&mut h).s.create(*b"PACK", "UiTemplate").unwrap();
    ed(&mut h).s.edit(k, &[EOp::Set("PackData.Type".into(), EVal::Val(Val::Int(19)))]).unwrap();
    open_rec(&mut h, b"PACK", k);
    let kinds = |h: &mut Harness<'static, fk_app::App>| ed(h).s.steps(k).unwrap().iter().map(|s| (s.deep, s.branch.clone().unwrap())).collect::<Vec<_>>();
    click(&mut h, "+ Ветвь");
    click(&mut h, "По порядку");
    assert!(!failed(&mut h), "{:?}", ed(&mut h).msg);
    click(&mut h, "+ Ветвь");
    click(&mut h, "Наугад");
    click(&mut h, "Шаг 0: По порядку");
    click(&mut h, "+ Ветвь");
    click(&mut h, "Одновременно");
    let s = |x: &str| x.to_string();
    assert_eq!(kinds(&mut h), [(0, s("Sequence")), (1, s("Random")), (1, s("Simultaneous"))]);
    assert_eq!(ed(&mut h).procs.cur, 2, "новый шаг выбран");
    click(&mut h, "Шаг выше");
    assert_eq!(kinds(&mut h)[1].1, "Simultaneous");
    click(&mut h, "Повторять после завершения");
    assert!(ed(&mut h).s.steps(k).unwrap()[1].repeat);
    // Мышью: случайную ветвь — внутрь одновременной.
    let at = |h: &Harness<'static, fk_app::App>, n: &str| h.get_by_label(n).rect().center();
    let (a, b) = (at(&h, "Шаг 2: Наугад"), at(&h, "Шаг 1: Одновременно"));
    use eframe::egui::{Event, Modifiers, PointerButton};
    h.event(Event::PointerMoved(a));
    h.event(Event::PointerButton { pos: a, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(2);
    for i in 1..=4 { h.event(Event::PointerMoved(a + (b - a) * (i as f32 / 4.0))); h.run_steps(1); }
    h.event(Event::PointerButton { pos: b, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    steps(&mut h, 3);
    assert_eq!(kinds(&mut h), [(0, s("Sequence")), (1, s("Simultaneous")), (2, s("Random"))]);
    ed(&mut h).s.undo();
    assert_eq!(kinds(&mut h)[2].0, 1);
}

#[test]
fn code_is_completed_while_typing() {
    use eframe::egui::{Key as K, Modifiers};
    isolate();
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("Source").join("Scripts");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Actor.psc"), "ScriptName Actor\nFunction Kill(Actor akKiller = None) native\nFunction KnockOut(Int aiHow, Bool abLoud) native\n").unwrap();
    std::fs::write(dir.join("Mine.psc"), "ScriptName Mine extends Actor\n\nFunction Go(Actor who)\n\t\nEndFunction\n").unwrap();
    let s = Session::load(t.path(), &[], ActiveSpec::New { name: "Code.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
    let mut app = fk_app::App::new(Some(t.path().display().to_string()), None, None);
    app.screen = Screen::Edit(Box::new(editor(s)));
    let mut h = Harness::builder().with_size([1500.0, 900.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
    ed(&mut h).open_script("Mine", Some(4));
    steps(&mut h, 4);
    let i = ed(&mut h).code.docs.iter().position(|d| d.name == "Mine").unwrap();
    // Курсор стоит в начале четвёртой строки.
    let field = h.get_by_label("Код Papyrus");
    field.type_text("who.Kn");
    steps(&mut h, 3);
    let a = &ed(&mut h).code.assist;
    assert!(a.open, "{:?}", a.help);
    assert_eq!(a.help.tips.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["KnockOut"]);
    h.key_press_modifiers(Modifiers::NONE, K::Enter);
    steps(&mut h, 3);
    assert!(ed(&mut h).code.docs[i].text.contains("who.KnockOut("), "{}", ed(&mut h).code.docs[i].text);
    // Внутри скобок видны параметры, и нужный выделен.
    h.get_by_label("Код Papyrus").type_text("1, ");
    steps(&mut h, 3);
    let code = &ed(&mut h).code;
    let c = code.assist.help.call.clone().unwrap_or_else(|| panic!("{:?} {:?}", code.docs[i].text, code.assist.help));
    assert_eq!((c.name.as_str(), c.at, c.params[1].as_str()), ("KnockOut", 1, "Bool abLoud"));
    // Слово набрано до конца: Enter — новая строка, а не вставка.
    let lines = ed(&mut h).code.docs[i].text.matches('\n').count();
    h.get_by_label("Код Papyrus").type_text("true)");
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::NONE, K::Enter);
    steps(&mut h, 3);
    assert_eq!(ed(&mut h).code.docs[i].text.matches('\n').count(), lines + 1, "{}", ed(&mut h).code.docs[i].text);
}

/// Плагин с двумя голосами, темой и двумя репликами.
fn talk(e: &mut Editor) -> (Key, Key) {
    let int = |p: &str, v: i64| EOp::Set(p.into(), EVal::Val(Val::Int(v)));
    let txt = |p: &str, v: &str| EOp::Set(p.into(), EVal::Val(Val::Str(v.into())));
    let form = |p: &str, k: Key| EOp::Set(p.into(), EVal::Form(Some(k)));
    let s = &mut e.s;
    let voice = s.create(*b"VTYP", "FemaleNord").unwrap();
    let anna = s.create(*b"NPC_", "Anna").unwrap();
    s.edit(anna, &[form("Voice", voice), txt("Name", "Анна")]).unwrap();
    let q = s.create(*b"QUST", "TalkQuest").unwrap();
    let t = s.new_topic(q, "TalkHello", None).unwrap();
    s.edit(t, &[txt("Name", "Кто ты?")]).unwrap();
    let a = s.ordered_infos(t)[0];
    let b = s.create_info(t).unwrap();
    s.edit(a, &[txt("Responses[0].ResponseText", "Меня зовут Анна"), EOp::Add("Conditions".into()), int("Conditions[0].Condition.Function", 72), form("Conditions[0].Condition.Param1", anna), EOp::Set("Conditions[0].Condition.Value".into(), EVal::Val(Val::F32(1.0)))]).unwrap();
    s.edit(b, &[txt("Responses[0].ResponseText", "Не твоё дело"), int("Responses[0].ResponseData.EmotionType", 1)]).unwrap();
    (a, b)
}
#[test]
fn voice_pane_lists_lines_and_files() {
    let (dir, mut h) = harness();
    steps(&mut h, 3);
    let (a, _) = talk(ed(&mut h));
    let stem = ed(&mut h).s.lines(a)[0].stem.clone();
    let place = dir.path().join("Sound/Voice/Ui.esp/FemaleNord");
    std::fs::create_dir_all(&place).unwrap();
    std::fs::write(place.join(format!("{stem}.wav")), fk_model::sound::Pcm { rate: 8000, channels: 1, data: vec![500; 1600] }.wav()).unwrap();
    ed(&mut h).go(fk_app::Mode::Voice);
    // Первый раз список собирается в фоне.
    let t = std::time::Instant::now();
    while h.query_by_label("Меня зовут Анна").is_none() {
        assert!(t.elapsed().as_secs() < 20, "список реплик не появился");
        std::thread::sleep(std::time::Duration::from_millis(10));
        steps(&mut h, 1);
    }
    assert!(h.query_by_label_contains("Ответов: 2 · файлов нужно 1 · есть 1 · нет 0").is_some());
    assert!(h.query_by_label_contains("голос не определён: 1").is_some());
    click(&mut h, "Меня зовут Анна");
    assert_eq!(ed(&mut h).current, Some(a));
    assert!(h.query_by_label(&stem).is_some());
    h.get_by_label("Прослушать FemaleNord").click();
    let t = std::time::Instant::now();
    let mut heard = false;
    while t.elapsed().as_millis() < 1500 { steps(&mut h, 1); heard |= ed(&mut h).audio().now().len > 0.1; std::thread::sleep(std::time::Duration::from_millis(5)); }
    // На сервере сборки звуковой карты нет: тогда об этом должно быть сказано, а не тишина без объяснений.
    let now = ed(&mut h).audio().now();
    if fk_app::sound::speakers() == 0 { assert!(!heard && now.error.is_some(), "{now:?}") } else { assert!(heard, "{now:?}") }
    // Отборы: без озвучки остаётся только вторая реплика, без эмоции — только первая.
    click(&mut h, "Без озвучки");
    assert!(h.query_by_label("Меня зовут Анна").is_none() || h.query_all_by_label("Меня зовут Анна").count() == 1, "в списке её быть не должно, внизу она выбрана");
    click(&mut h, "Без озвучки");
    click(&mut h, "Без эмоции");
    assert!(h.query_by_label("Не твоё дело").is_none());
    click(&mut h, "Фразы игрока");
    click(&mut h, "Кто ты?");
    let k = ed(&mut h).current.unwrap();
    assert_eq!(ed(&mut h).s.sig_of(k), Some(*b"DIAL"));
}
#[test]
fn texts_are_found_replaced_and_undone() {
    let (_t, mut h) = harness();
    steps(&mut h, 3);
    let (a, _) = talk(ed(&mut h));
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::H);
    steps(&mut h, 3);
    ed(&mut h).texts.ask = fk_app::texts::Ask { q: "анна".into(), to: "Ольга".into(), ..Default::default() };
    ed(&mut h).find_texts();
    let t = std::time::Instant::now();
    while ed(&mut h).texts.busy() { assert!(t.elapsed().as_secs() < 20); std::thread::sleep(std::time::Duration::from_millis(5)); steps(&mut h, 1); }
    steps(&mut h, 3);
    assert_eq!(ed(&mut h).texts.hits.len(), 2);
    click(&mut h, "Заменить отмеченные (2)");
    settle(&mut h);
    assert_eq!(ed(&mut h).s.lines(a)[0].text, "Меня зовут Ольга");
    ed(&mut h).s.undo();
    assert_eq!(ed(&mut h).s.lines(a)[0].text, "Меня зовут Анна");
    for p in ["Выгрузки", "Перевод"] { click(&mut h, p); }
    // Выгрузка пишется в фоне и читается обратно.
    let to = _t.path().join("out.txt");
    ed(&mut h).texts.every = false;
    ed(&mut h).export(fk_core::export::What::Dialogue, to.clone());
    let t = std::time::Instant::now();
    while ed(&mut h).texts.busy() { assert!(t.elapsed().as_secs() < 20); std::thread::sleep(std::time::Duration::from_millis(5)); steps(&mut h, 1); }
    let r = fk_core::text::Table::read(&std::fs::read(&to).unwrap());
    assert_eq!(r.len(), 3);
    assert!(r.iter().any(|r| r.contains(&"Меня зовут Анна".to_string())));
    // Перевод: правится одна строка.
    let b = ed(&mut h).s.texts_out(true).0.replace("\tНе твоё дело\r\n", "\tNone of your business\r\n");
    ed(&mut h).load_texts(b.as_bytes());
    settle(&mut h);
    assert_eq!(ed(&mut h).texts.loaded.as_ref().unwrap().changed, 1);
}

/// Дождаться менеджера скриптов: он работает в своих потоках.
fn managed(h: &mut Harness<'static, fk_app::App>) {
    let t = std::time::Instant::now();
    steps(h, 1);
    while ed(h).manager.busy() || ed(h).busy() { assert!(t.elapsed().as_secs() < 20, "менеджер скриптов не закончил"); std::thread::sleep(std::time::Duration::from_millis(5)); steps(h, 1); }
    steps(h, 2);
}
#[test]
fn many_scripts_are_built_filled_found_and_renamed() {
    use egui_kittest::kittest::NodeT;
    use fk_app::manager::{Page, Which};
    let (t, mut h) = harness();
    isolate();
    let src = t.path().join("Source/Scripts");
    std::fs::create_dir_all(&src).unwrap();
    let put = |n: &str, x: &str| std::fs::write(src.join(format!("{n}.psc")), x).unwrap();
    put("Form", "ScriptName Form Hidden\n");
    put("Keyword", "ScriptName Keyword extends Form Hidden\n");
    put("Quest", "ScriptName Quest extends Form Hidden\n");
    put("Alias", "ScriptName Alias Hidden\n");
    put("ReferenceAlias", "ScriptName ReferenceAlias extends Alias Hidden\n");
    put("MyJob", "ScriptName MyJob extends Quest\nKeyword Property UiWord Auto\nReferenceAlias Property Alias_Hero Auto\nFunction Go() global\nEndFunction\n");
    put("Helper", "ScriptName Helper extends Quest\nFunction Run()\n  MyJob.Go() ; MyJob\nEndFunction\n");
    put("Broken", "ScriptName Broken extends Quest\nInt x = \"a\" +\n");
    steps(&mut h, 3);
    click(&mut h, "Скрипты");
    click(&mut h, "Обновить");
    managed(&mut h);
    click(&mut h, "Собрать много…");
    managed(&mut h);
    let e = ed(&mut h);
    assert_eq!((e.manager.which, e.manager.list.iter().map(|x| (x.name.to_lowercase(), x.on)).collect::<Vec<_>>().len()), (Which::Changed, 8));
    assert!(e.manager.list.iter().all(|x| x.on && x.note.is_none()));
    click(&mut h, "Собрать отмеченные (8)");
    managed(&mut h);
    assert_eq!(ed(&mut h).manager.said.as_ref().unwrap().0, "Собрано: 7, с ошибками: 1");
    let e = ed(&mut h);
    // Остался только несобранный, и видно почему.
    assert_eq!(e.manager.list.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["Broken"]);
    assert!(e.manager.built.iter().any(|b| b.name == "Broken" && !b.diags.is_empty()));
    let pex = |n: &str| t.path().join(format!("Scripts/{n}.pex"));
    assert!(pex("MyJob").is_file() && pex("Helper").is_file() && !pex("Broken").exists());

    // Скрипт из чужого архива сам не отмечается, даже если рядом лежит отдельный файл: это может быть правка SKSE.
    fk_core::bsa::write(&t.path().join("Packed.bsa"), &[("scripts\\helper.pex".into(), fk_core::bsa::From::Bytes(std::fs::read(pex("Helper")).unwrap()))], true, &|_| true).unwrap();
    // В окне менеджера есть кнопка с такой же подписью.
    ed(&mut h).manager.open = false;
    steps(&mut h, 2);
    click(&mut h, "Обновить");
    managed(&mut h);
    ed(&mut h).open_manager(Page::Build);
    ed(&mut h).manager.which = Which::All;
    ed(&mut h).list_scripts();
    managed(&mut h);
    let e = ed(&mut h);
    let item = |e: &Editor, n: &str| e.manager.list.iter().find(|x| x.name == n).map(|x| (x.on, x.note.is_some())).unwrap();
    assert_eq!((item(e, "Helper"), item(e, "MyJob")), ((false, true), (true, false)));

    // Свойства заполняются кнопкой в форме и отменяются одним шагом.
    let q = e.s.create(*b"QUST", "UiJob").unwrap();
    let word = e.s.create(*b"KYWD", "UiWord").unwrap();
    e.s.edit(q, &[EOp::Add("ReferenceAlias".into()), EOp::Set("ReferenceAlias[0].AliasID".into(), EVal::Val(Val::Int(4))), EOp::Set("ReferenceAlias[0].AliasName".into(), EVal::Val(Val::Str("Hero".into())))]).unwrap();
    e.s.edit(q, &[EOp::AddScript("Scripts".into(), "MyJob".into())]).unwrap();
    e.manager.open = false;
    e.go(fk_app::Mode::Table);
    e.open(q);
    steps(&mut h, 3);
    click(&mut h, "Заполнить свойства");
    settle(&mut h);
    let said = ed(&mut h).msg.clone().unwrap();
    assert!(!said.1 && said.0.starts_with("Заполнено свойств: 2") && said.0.contains("Alias_Hero → Hero"), "{said:?}");
    assert_eq!(ed(&mut h).s.form_of(q, "Scripts.Script[0].Property[0].Form"), Some(word));
    // Алиас называют свойство скрипта и ничего больше.
    ed(&mut h).alias_seek(q, 4, "Hero");
    let at = std::time::Instant::now();
    while ed(&mut h).alias_uses.as_ref().unwrap().list.is_none() { assert!(at.elapsed().as_secs() < 20); std::thread::sleep(std::time::Duration::from_millis(5)); steps(&mut h, 1); }
    steps(&mut h, 2);
    let uses = ed(&mut h).alias_uses.as_ref().unwrap().list.clone().unwrap();
    assert!(uses.len() == 1 && uses[0].0 == q && uses[0].1.contains("Alias_Hero"), "{uses:?}");
    ed(&mut h).alias_uses = None;

    // Переименование: сначала видно, что изменится; на диск до сохранения не пишется ничего.
    ed(&mut h).manager.name = "myjob".into();
    ed(&mut h).open_manager(Page::Rename);
    ed(&mut h).manager.name = "MyJob".into();
    steps(&mut h, 2);
    assert!(h.query_all_by_label("Переименовать").last().is_some_and(|n| n.accesskit_node().is_disabled()), "до поиска переименовать нельзя");
    ed(&mut h).find_script();
    managed(&mut h);
    let u = &ed(&mut h).manager.used.as_ref().unwrap().1;
    assert_eq!((u.0.iter().map(|x| x.0).collect::<Vec<_>>(), u.1.clone()), (vec![q], vec!["Helper".to_string()]));
    ed(&mut h).manager.to = "Helper".into();
    ed(&mut h).rename_script();
    assert!(ed(&mut h).manager.said.as_ref().unwrap().1, "занятое имя не берём");
    ed(&mut h).manager.to = "MyNewJob".into();
    ed(&mut h).rename_script();
    managed(&mut h);
    let e = ed(&mut h);
    assert!(!e.manager.said.as_ref().unwrap().1, "{:?}", e.manager.said);
    assert_eq!(e.s.script_users("MyNewJob").len(), 1);
    let text = |e: &Editor, n: &str| e.code.docs.iter().find(|d| d.name == n).unwrap().text.clone();
    assert!(text(e, "MyNewJob").starts_with("ScriptName MyNewJob extends Quest"));
    // Комментарий остаётся как был.
    assert!(text(e, "Helper").contains("MyNewJob.Go() ; MyJob"));
    assert!(!src.join("MyNewJob.psc").exists() && pex("MyJob").is_file());
    e.save(false);
    settle(&mut h);
    managed(&mut h);
    assert!(!failed(&mut h), "{:?}", ed(&mut h).msg);
    assert!(src.join("MyNewJob.psc").is_file() && pex("MyNewJob").is_file());
    ed(&mut h).s.undo();
    assert_eq!(ed(&mut h).s.script_users("MyJob").len(), 1);
}

#[test]
fn dialog_graph_dims_what_will_not_be_said() {
    let (_t, mut h) = harness();
    isolate();
    steps(&mut h, 3);
    let (a, b) = talk(ed(&mut h));
    let e = ed(&mut h);
    let q = e.s.resolve("TalkQuest").unwrap();
    let boris = e.s.create(*b"NPC_", "Boris").unwrap();
    e.s.edit(q, &[EOp::Add("Stages".into()), EOp::Set("Stages[0].StageIndex.StageIndex".into(), EVal::Val(Val::Int(10)))]).unwrap();
    e.s.edit(b, &[EOp::Add("Conditions".into()), EOp::Set("Conditions[0].Condition.Function".into(), EVal::Val(Val::Int(58))), EOp::Set("Conditions[0].Condition.Param1".into(), EVal::Form(Some(q))), EOp::Set("Conditions[0].Condition.Value".into(), EVal::Val(Val::F32(50.0)))]).unwrap();
    e.open_quest(a);
    steps(&mut h, 4);
    assert!(h.query_by_label_contains("прозвучат").is_none(), "без отбора ничего не гаснет");
    ed(&mut h).qw.graph.stage = Some(10);
    steps(&mut h, 3);
    assert!(h.query_by_label("прозвучат 1 из 2").is_some());
    assert_eq!(ed(&mut h).qw.graph.mute.1.keys().copied().collect::<Vec<_>>(), [b]);
    // Борис не скажет реплику Анны; список людей собирается в фоне.
    ed(&mut h).qw.graph.who = Some(boris);
    let t = std::time::Instant::now();
    while ed(&mut h).qw.graph.mute.1.len() < 2 { assert!(t.elapsed().as_secs() < 20, "говорящий не учтён"); std::thread::sleep(std::time::Duration::from_millis(5)); steps(&mut h, 1); }
    steps(&mut h, 1);
    assert!(h.query_by_label("прозвучат 0 из 2").is_some());
    click(&mut h, "Говорит любой");
    ed(&mut h).qw.graph.stage = None;
    steps(&mut h, 2);
    assert!(ed(&mut h).qw.graph.mute.1.is_empty());
}

#[test]
fn an_empty_voice_pane_says_what_to_do() {
    let (_t, mut h) = harness();
    steps(&mut h, 3);
    ed(&mut h).go(fk_app::Mode::Voice);
    let t = std::time::Instant::now();
    while h.query_by_label_contains("В вашем плагине пока нет реплик").is_none() {
        assert!(t.elapsed().as_secs() < 20, "подсказки нет");
        std::thread::sleep(std::time::Duration::from_millis(10));
        steps(&mut h, 1);
    }
    click(&mut h, "Показать все реплики");
    assert!(h.query_by_label("В загруженных плагинах нет реплик.").is_some());
    // Реплики есть, но ничего не выбрано; после выбора подсказка уступает место голосам.
    talk(ed(&mut h));
    let t = std::time::Instant::now();
    while h.query_by_label("Меня зовут Анна").is_none() { assert!(t.elapsed().as_secs() < 20); std::thread::sleep(std::time::Duration::from_millis(10)); steps(&mut h, 1); }
    assert!(h.query_by_label_contains("Щёлкните реплику").is_some());
    click(&mut h, "Меня зовут Анна");
    assert!(h.query_by_label_contains("Щёлкните реплику").is_none() && h.query_by_label("● Записать").is_some());
    assert!(h.query_by_label_contains("новая запись заменит").is_none(), "реплика своя");
    // Отбор, под который ничего не подходит.
    ed(&mut h).voice.q = "такого текста нет".into();
    steps(&mut h, 3);
    assert!(h.query_by_label("Под эти условия отбора не подходит ни одна реплика.").is_some());
}

/// Низкая панель, как у окна под другими окнами: голоса реплики не ложатся поверх списка.
#[test]
fn a_low_voice_pane_keeps_the_list_and_the_line_apart() {
    let (_t, mut h) = harness();
    steps(&mut h, 3);
    talk(ed(&mut h));
    ed(&mut h).go(fk_app::Mode::Voice);
    let t = std::time::Instant::now();
    while h.query_by_label("Меня зовут Анна").is_none() { assert!(t.elapsed().as_secs() < 20); std::thread::sleep(std::time::Duration::from_millis(10)); steps(&mut h, 1); }
    click(&mut h, "Меня зовут Анна");
    for height in [900.0, 380.0, 300.0, 700.0] {
        h.set_size([1050.0, height].into());
        steps(&mut h, 4);
        let head = h.get_by_label("Озвучено").rect();
        let name = h.get_by_label("Копировать имя").rect();
        assert!(name.top() > head.bottom() + 24.0, "высота {height}: заголовок списка до {}, реплика от {}", head.bottom(), name.top());
        // В совсем низкой панели до кнопок можно докрутить.
        h.get_by_label("● Записать").scroll_to_me();
        steps(&mut h, 12);
        let b = h.get_by_label("● Записать").rect();
        assert!(b.top() > head.bottom() + 24.0 && b.bottom() <= height, "высота {height}: кнопка {b:?}");
    }
}

#[test]
fn a_chest_shows_what_drops_from_it() {
    let (_t, mut h) = harness();
    steps(&mut h, 3);
    let int = |p: &str, v: i64| EOp::Set(p.into(), EVal::Val(Val::Int(v)));
    let form = |p: &str, k: Key| EOp::Set(p.into(), EVal::Form(Some(k)));
    let s = &mut ed(&mut h).s;
    let (a, b) = (s.resolve("AlphaSword").unwrap(), s.resolve("BetaSword").unwrap());
    let l = s.create(*b"LVLI", "UiList").unwrap();
    for (i, (k, lv)) in [(a, 1), (b, 30)].into_iter().enumerate() { s.edit(l, &[EOp::Add("Entries".into()), int(&format!("Entries[{i}].Entry.Level"), lv), form(&format!("Entries[{i}].Entry.Item"), k), int(&format!("Entries[{i}].Entry.Count"), 1)]).unwrap(); }
    s.edit(l, &[int("Flags", 1), int("ChanceNone", 40)]).unwrap();
    let c = s.create(*b"CONT", "UiChest").unwrap();
    s.edit(c, &[EOp::Add("Items".into()), form("Items[0].Item.Item", l), int("Items[0].Item.Count", 2)]).unwrap();
    ed(&mut h).open(c);
    steps(&mut h, 3);
    click(&mut h, "Что выпадет");
    steps(&mut h, 10);
    // На двадцатом уровне доступен один меч: два одинаковых с вероятностью 60%.
    assert!(h.query_by_label("60%").is_some() && h.query_by_label("1,20").is_some() && h.query_by_label("Ничего не выпадет: 40%").is_some());
    ed(&mut h).loot.level = 40;
    steps(&mut h, 3);
    assert_eq!(h.query_all_by_label("30%").count(), 2);
    // Меч, другой меч или ничего: за сорок бросков выпадает каждое.
    let mut seen = [false; 3];
    for _ in 0..40 {
        click(&mut h, "Бросить");
        for (n, t) in ["Пример: AlphaSword ×2", "Пример: BetaSword ×2", "Пример: ничего"].iter().enumerate() { seen[n] |= h.query_by_label(t).is_some(); }
    }
    assert_eq!(seen, [true; 3]);
}

#[test]
fn stale_prices_are_shown_and_recalculated() {
    let (_t, mut h) = harness();
    steps(&mut h, 3);
    let int = |p: &str, v: i64| EOp::Set(p.into(), EVal::Val(Val::Int(v)));
    let real = |p: &str, v: f32| EOp::Set(p.into(), EVal::Val(Val::F32(v)));
    let s = &mut ed(&mut h).s;
    let fire = s.create(*b"MGEF", "UiFire").unwrap();
    s.edit(fire, &[real("Data.BaseCost", 1.2)]).unwrap();
    let k = s.create(*b"SPEL", "UiBolt").unwrap();
    s.edit(k, &[EOp::Add("Effects".into()), EOp::Set("Effects[0].Effect".into(), EVal::Form(Some(fire))), real("Effects[0].Data.Magnitude", 15.0), int("Data.Flags", 0), int("Data.CastType", 1), int("Data.Cost", 4)]).unwrap();
    ed(&mut h).open(k);
    steps(&mut h, 3);
    assert!(h.query_by_label_contains("записано 4, по расчёту 23").is_some());
    click(&mut h, "Пересчитать");
    assert!(h.query_by_label("записанные числа верны").is_some());
    ed(&mut h).s.undo();
    steps(&mut h, 3);
    ed(&mut h).sel = [k].into_iter().collect();
    ed(&mut h).recount();
    settle(&mut h);
    assert!(ed(&mut h).s.auto(k).iter().all(|x| x.have == x.want));
    // Добыча зоны считается в фоне.
    let z = ed(&mut h).s.create(*b"ECZN", "UiZone").unwrap();
    ed(&mut h).open(z);
    steps(&mut h, 3);
    click(&mut h, "Посчитать");
    let t = std::time::Instant::now();
    while h.query_by_label("К этой зоне не отнесена ни одна ячейка.").is_none() { assert!(t.elapsed().as_secs() < 20); std::thread::sleep(std::time::Duration::from_millis(5)); steps(&mut h, 1); }
}
