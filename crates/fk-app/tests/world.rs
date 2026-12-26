//! Окна «Ячейки» и «Окно мира» без экрана и видеокарты: щелчки, протягивание и клавиши CK.
use eframe::egui::{self, vec2, Key as K, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use fk_app::worldview::{Shapes, View, WorldPainter};
use fk_app::{Editor, Screen};
use fk_core::place::Site;
use fk_core::session::*;
use fk_core::stage::Stage;
use fk_core::world::Spot;
use fk_physics::pick::Shape;
use std::sync::{Arc, Mutex};

type H = Harness<'static, fk_app::App>;

/// Вместо видеокарты: у каждой модели форма ящика, кадр одного цвета.
#[path = "../../fk-model/tests/common/mod.rs"]
#[allow(dead_code)]
mod head;

struct Fake {
    shapes: Shapes,
    stage: Option<Arc<Stage>>,
    seen: Arc<Mutex<Vec<View>>>,
}
impl WorldPainter for Fake {
    fn stage(&mut self, s: &Arc<Stage>) {
        self.stage = Some(s.clone());
    }
    fn load(&mut self, _: [f32; 3]) -> usize {
        for t in &self.stage.as_ref().unwrap().things {
            let half = if t.look.name == "Floor" { [500.0, 500.0, 5.0] } else { [16.0; 3] };
            self.shapes.write().unwrap().entry(t.look.id).or_insert_with(|| Arc::new(Shape::block(half.map(|x| -x), half)));
        }
        0
    }
    fn frame(&mut self, v: &View) -> Result<Vec<u8>, String> {
        self.seen.lock().unwrap().push(v.clone());
        Ok(vec![90; (v.size.0 * v.size.1 * 4) as usize])
    }
    /// Ящики могут падать, пол стоит.
    fn solids(&mut self, looks: &[Arc<fk_core::stage::Look>]) -> rustc_hash::FxHashMap<u64, Arc<fk_model::solid::Solids>> {
        use fk_model::nif::havok::{Form, Rigid};
        looks.iter().filter(|l| l.name != "Gate").map(|l| {
            let floor = l.name == "Floor";
            let rigid = Rigid { shape: -1, layer: 4, place: Default::default(), mass: if floor { 0.0 } else { 5.0 }, damping: [0.1, 0.05], friction: 0.5, restitution: 0.0, gravity: 1.0, motion: if floor { 7 } else { 4 }, joints: vec![] };
            let half = if floor { [500.0, 500.0, 5.0] } else { [16.0; 3] };
            (l.id, Arc::new(fk_model::solid::Solids { all: vec![fk_model::solid::Solid { node: 0, name: "т".into(), home: Default::default(), rigid, forms: vec![(Default::default(), Form::Box(half))] }], joints: vec![] }))
        }).collect()
    }
    fn notes(&self) -> Vec<String> {
        vec!["замечание".into()]
    }
}

struct T {
    h: H,
    seen: Arc<Mutex<Vec<View>>>,
    room: Key,
    crate_: Key,
    _dir: tempfile::TempDir,
}
impl T {
    /// Комната с полом и двумя ящиками; ячейка открыта.
    fn new() -> T {
        // Настройки и журнал — в отдельной папке, а не в настоящей.
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let d = std::env::temp_dir().join(format!("forgekit-world-{}", std::process::id()));
            for v in ["XDG_CONFIG_HOME", "APPDATA", "LOCALAPPDATA", "HOME"] {
                std::env::set_var(v, &d);
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let mut s = Session::load(dir.path(), &[], ActiveSpec::New { name: "Ui.esp".into(), light: false, version: 1.7 }, "russian").unwrap();
        let model = |s: &mut Session, sig, n: &str| {
            let k = s.create(sig, n).unwrap();
            s.edit(k, &[EOp::Add("Model".into()), EOp::Set("Model".into(), EVal::Val(fk_core::tree::Val::Str(format!("{n}.nif"))))]).unwrap();
            k
        };
        let floor = model(&mut s, *b"STAT", "Floor");
        let crate_ = model(&mut s, *b"STAT", "WoodenCrate");
        model(&mut s, *b"DOOR", "Gate");
        s.create(*b"ACTI", "BareTrigger").unwrap();
        s.create(*b"LIGH", "Lantern").unwrap();
        let room = s.create_cell("MyRoom").unwrap();
        s.create_cell("OtherRoom").unwrap();
        s.place(floor, Site::Cell(room), Spot { pos: [0.0, 0.0, -5.0], ..Default::default() }).unwrap();
        for x in [-60.0, 60.0] {
            s.place(crate_, Site::Cell(room), Spot { pos: [x, 0.0, 16.0], ..Default::default() }).unwrap();
        }
        let mut e = Editor::new(s);
        e.dock = fk_app::Dock::in_memory();
        e.preview.start = Some(Box::new(|| Err("не нужен".into())));
        let seen: Arc<Mutex<Vec<View>>> = Default::default();
        let v = seen.clone();
        e.world.set_prefs(&Default::default());
        e.s.rules = Default::default();
        e.keymap = Default::default();
        e.general = Default::default();
        // Папка настроек у проверок общая: слои соседней сюда попасть не должны.
        e.world.layers_of = Some("Ui.esp".into());
        // Прежние проверки — про управление как в CK; у современного свои.
        e.world.handling = fk_app::drive::Handling { style: fk_app::drive::Style::Ck, keys: fk_app::drive::Style::Ck, asked: true, ..Default::default() };
        e.world.start = Some(Box::new(move |shapes| Ok(Box::new(Fake { shapes, stage: None, seen: v }))));
        let mut app = fk_app::App::new(Some(dir.path().display().to_string()), None, None);
        app.screen = Screen::Edit(Box::new(e));
        let h = Harness::builder().with_step_dt(0.02).with_size([1700.0, 1000.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
        let mut t = T { h, seen, room, crate_, _dir: dir };
        t.ed().scope = fk_app::scope_of(*b"STAT");
        t.steps(2);
        t.h.get_by_label("Мир").click();
        t.steps(2);
        t.h.get_by_label_contains("Открыть окно мира").click();
        // Таблица и список ячеек готовятся в фоне, каждый в своём потоке.
        t.wait("список ячеек и таблица", |t| t.h.query_by_label("MyRoom").is_some() && !t.ed().busy());
        t.steps(1);
        t
    }
    /// То же, и ячейка уже открыта двойным щелчком.
    fn opened() -> T {
        let mut t = T::new();
        let p = t.h.get_by_label("MyRoom").rect().center();
        t.click(p, PointerButton::Primary, 2);
        t.wait("сцена", |t| t.ed().world.image.is_some() && t.ed().world.stage.as_ref().is_some_and(|s| s.things.len() == 3));
        t.steps(3);
        // Смотрим сверху и сбоку: так места на экране легко посчитать.
        let c = t.ed().world.cam.as_mut().unwrap();
        (c.target, c.distance, c.yaw, c.pitch) = ([0.0; 3], 500.0, 0.0, 0.9);
        t.steps(3);
        t
    }
    fn ed(&mut self) -> &mut Editor {
        match &mut self.h.state_mut().screen {
            Screen::Edit(e) => e,
            _ => panic!("не редактор"),
        }
    }
    fn steps(&mut self, n: usize) {
        self.h.run_steps(n);
        let v: Vec<String> = self.h.unnamed_widgets().into_iter().filter(|w| !w.starts_with("Splitter at")).collect();
        assert!(v.is_empty(), "без имени: {v:#?}");
    }
    fn wait(&mut self, what: &str, f: impl Fn(&mut T) -> bool) {
        let t = std::time::Instant::now();
        loop {
            self.steps(1);
            if f(self) {
                return;
            }
            if t.elapsed().as_secs() >= 5 {
                let e = self.ed();
                panic!("не дождались: {what}; ячейка {:?}, открыто {:?}, картинка {}, сцена {:?}, сообщение {:?}", e.cells_view.cell, e.world.area, e.world.image.is_some(), e.world.stage.as_ref().map(|s| (s.revision, s.things.len())), e.msg.as_ref().map(|m| &m.0));
            }
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
    }
    /// Дождаться, пока до картинки дойдёт такой вид: её рисует другой поток, и число кадров окна об этом ничего не говорит.
    fn drawn(&mut self, what: &str, f: impl Fn(&View) -> bool) {
        self.wait(what, |t| t.seen.lock().unwrap().last().is_some_and(&f));
    }
    /// Сцена догнала последнюю правку.
    fn sync(&mut self) {
        self.wait("сцена после правки", |t| { let r = t.ed().s.revision; t.ed().world.stage.as_ref().unwrap().revision == r && t.ed().world.moved.is_empty() });
        self.steps(2);
    }
    fn canvas(&self) -> Rect {
        self.h.get_by_role_and_label(egui::Role::Image, "Окно мира").rect()
    }
    /// Где на экране точка мира.
    fn on(&mut self, p: [f32; 3]) -> Pos2 {
        let r = self.canvas();
        let q = self.ed().world.cam.unwrap().project(p, r.width() / r.height()).unwrap().0;
        r.min + vec2(q[0] * r.width(), q[1] * r.height())
    }
    fn button(&mut self, pos: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers) {
        self.h.event_modifiers(egui::Event::PointerButton { pos, button, pressed, modifiers }, modifiers);
    }
    fn click(&mut self, p: Pos2, b: PointerButton, times: usize) {
        self.click_with(p, b, times, Modifiers::NONE);
    }
    fn click_with(&mut self, p: Pos2, b: PointerButton, times: usize, m: Modifiers) {
        self.h.event(egui::Event::PointerMoved(p));
        // Пауза после прошлого щелчка: иначе egui сочтёт их двойным или тройным.
        self.steps(18);
        for _ in 0..times {
            self.button(p, b, true, m);
            self.button(p, b, false, m);
        }
        self.steps(2);
    }
    fn drag(&mut self, from: Pos2, to: Pos2, b: PointerButton, hold: Option<K>) {
        self.h.event(egui::Event::PointerMoved(from));
        self.steps(1);
        if let Some(k) = hold {
            self.h.key_down(k);
        }
        self.button(from, b, true, Modifiers::NONE);
        self.steps(1);
        for i in 1..=5 {
            self.h.event(egui::Event::PointerMoved(from + (to - from) * (i as f32 / 5.0)));
            self.steps(1);
        }
        self.button(to, b, false, Modifiers::NONE);
        self.steps(1);
        if let Some(k) = hold {
            self.h.key_up(k);
        }
        self.steps(1);
    }
    fn key(&mut self, m: Modifiers, k: K) {
        self.h.key_press_modifiers(m, k);
        self.steps(2);
    }
    fn pos(&mut self, k: Key) -> [f32; 3] {
        self.ed().s.placed(k).unwrap().spot.pos
    }
    fn crates(&mut self) -> Vec<Key> {
        let (room, c) = (self.room, self.crate_);
        let mut v = self.ed().s.uses_in(&[room], c);
        v.sort_by(|a, b| a.spot.pos[0].total_cmp(&b.spot.pos[0]));
        v.into_iter().map(|p| p.key).collect()
    }
    fn count(&mut self) -> usize {
        let room = self.room;
        self.ed().s.placed_in(room).len()
    }
}

#[test]
fn cells_are_listed_found_and_opened() {
    let mut t = T::new();
    t.h.get_by_label("OtherRoom");
    t.ed().cells_view.find = "myr".into();
    t.steps(2);
    assert!(t.h.query_by_label("OtherRoom").is_none(), "поиск оставил лишнее");
    let (p, room) = (t.h.get_by_label("MyRoom").rect().center(), t.room);
    t.click(p, PointerButton::Primary, 1);
    assert_eq!(t.ed().cells_view.cell, Some(room));
    assert!(t.ed().world.area.is_none(), "один щелчок только выбирает");
    // Справа — объекты ячейки.
    assert_eq!(t.h.query_all_by_label("WoodenCrate").count(), 2 + 1, "два в ячейке и запись в таблице");
    t.ed().cells_view.find_ref = "floor".into();
    t.steps(2);
    assert_eq!(t.h.query_all_by_label("WoodenCrate").count(), 1);
    t.ed().cells_view.find_ref.clear();
    let v = t.crates();
    t.ed().world.picked = vec![v[0]];
    t.steps(1);
    t.h.get_by_label("выбранные").click();
    t.steps(2);
    assert_eq!(t.h.query_all_by_label("WoodenCrate").count(), 2, "один в ячейке и запись в таблице");
    t.h.get_by_label("выбранные").click();
    t.steps(1);
    t.click(p, PointerButton::Primary, 2);
    t.wait("кадр", |t| t.ed().world.image.is_some());
    assert!(!t.seen.lock().unwrap().is_empty());
}

#[test]
fn objects_are_picked_and_dragged_like_in_ck() {
    let mut t = T::opened();
    let v = t.crates();
    let (a, b) = (v[0], v[1]);
    let on_a = t.on([-60.0, 0.0, 32.0]);
    t.click(on_a, PointerButton::Primary, 1);
    assert_eq!(t.ed().world.picked, [a]);
    let on_b = t.on([60.0, 0.0, 32.0]);
    t.click_with(on_b, PointerButton::Primary, 1, Modifiers::COMMAND);
    assert_eq!(t.ed().world.picked, [a, b]);
    t.click(on_a, PointerButton::Primary, 1);
    assert_eq!(t.ed().world.picked, [a]);
    // Тащим: предмет едет по полу за указателем, высота не меняется, правка одна.
    let to = t.on([-60.0, 100.0, 32.0]);
    let steps = t.ed().s.history().count();
    t.drag(on_a, to, PointerButton::Primary, None);
    let p = t.pos(a);
    assert!((p[1] - 100.0).abs() < 8.0 && (p[0] + 60.0).abs() < 8.0 && p[2] == 16.0, "{p:?}");
    assert_eq!(t.ed().s.history().count(), steps + 1);
    t.sync();
    t.key(Modifiers::COMMAND, K::Z);
    assert_eq!(t.pos(a), [-60.0, 0.0, 16.0]);
    t.sync();
    // Z держит вертикаль.
    let up = on_a - vec2(0.0, 60.0);
    t.drag(on_a, up, PointerButton::Primary, Some(K::Z));
    let p = t.pos(a);
    assert!(p[2] > 40.0 && p[0] == -60.0 && p[1] == 0.0, "{p:?}");
    t.sync();
    // F возвращает на пол.
    t.key(Modifiers::NONE, K::F);
    assert!((t.pos(a)[2] - 16.0).abs() < 0.01, "{:?}", t.pos(a));
    t.sync();
    // Сетка.
    t.key(Modifiers::NONE, K::Q);
    assert!(t.ed().world.grid_on);
    let (from, to) = (t.on([-60.0, 0.0, 32.0]), t.on([-10.0, 45.0, 32.0]));
    t.drag(from, to, PointerButton::Primary, None);
    let p = t.pos(a);
    assert!(p[0] % 64.0 == 0.0 && p[1] == 64.0, "{p:?}");
    t.sync();
    // Правая кнопка поворачивает вокруг вертикали, угол — по шагу.
    t.key(Modifiers::COMMAND, K::Q);
    let from = t.on([p[0], p[1], 32.0]);
    t.drag(from, from + vec2(190.0, 0.0), PointerButton::Secondary, None);
    let r = t.ed().s.placed(a).unwrap().spot.rot;
    assert!((r[2].to_degrees() - 90.0).abs() < 0.01 && r[0] == 0.0, "{r:?}");
    t.sync();
    // Пустое место — рамка; второй ящик в неё не попал.
    t.click(on_b, PointerButton::Primary, 1);
    assert_eq!(t.ed().world.picked, [b]);
    let (lo, hi) = (t.on([20.0, 40.0, 0.0]), t.on([110.0, -50.0, 0.0]));
    t.key(Modifiers::NONE, K::D);
    assert!(t.ed().world.picked.is_empty());
    t.drag(lo, hi, PointerButton::Primary, None);
    assert_eq!(t.ed().world.picked, [b]);
}

#[test]
fn copies_deletes_and_switches_follow_the_keys() {
    let mut t = T::opened();
    let a = t.crates()[0];
    let on_a = t.on([-60.0, 0.0, 32.0]);
    t.click(on_a, PointerButton::Primary, 1);
    t.key(Modifiers::COMMAND, K::D);
    assert_eq!(t.count(), 4);
    let new = t.ed().world.picked.clone();
    assert!(new.len() == 1 && new[0] != a && t.pos(new[0]) == [-60.0, 0.0, 16.0]);
    t.sync();
    assert_eq!(t.ed().world.picked, new, "выбор остаётся на копии");
    // Вставка — под указатель, на поверхность пола.
    t.h.event(egui::Event::Copy);
    t.steps(2);
    let spot = t.on([150.0, 120.0, 0.0]);
    t.h.event(egui::Event::PointerMoved(spot));
    t.steps(1);
    t.h.event(egui::Event::Paste("x".into()));
    t.steps(2);
    assert_eq!(t.count(), 5);
    let k = t.ed().world.picked[0];
    let p = t.pos(k);
    assert!((p[0] - 150.0).abs() < 2.0 && (p[1] - 120.0).abs() < 2.0 && p[2].abs() < 0.5, "{p:?}");
    t.sync();
    t.key(Modifiers::NONE, K::Delete);
    assert_eq!(t.count(), 4);
    assert!(t.ed().world.picked.is_empty());
    t.key(Modifiers::COMMAND, K::Z);
    assert_eq!(t.count(), 5);
    t.sync();
    // Прозрачно → скрыто → всё видно.
    t.click(on_a, PointerButton::Primary, 1);
    let k = t.ed().world.picked[0];
    t.key(Modifiers::NONE, K::Num1);
    assert!(t.ed().world.ghosts.contains(&k));
    t.key(Modifiers::NONE, K::Num1);
    assert!(t.ed().world.hidden.contains(&k) && t.ed().world.picked.is_empty());
    t.click(on_a, PointerButton::Primary, 1);
    assert_ne!(t.ed().world.picked, [k], "скрытое не выбирается: под ним второй ящик");
    t.key(Modifiers::ALT, K::Num1);
    assert!(t.ed().world.hidden.is_empty());
    // Сначала свет ровный, как в CK: он показывает собственные цвета текстур. Свет ячейки включает A.
    assert!(!t.ed().world.lit && t.seen.lock().unwrap().last().is_some_and(|v| v.even));
    // Переключатели доходят до того, кто рисует.
    for k in [K::A, K::M, K::F4, K::Num7] {
        t.key(Modifiers::NONE, k);
    }
    t.key(Modifiers::SHIFT, K::W);
    t.wait("кадр с переключателями", |t| t.seen.lock().unwrap().last().is_some_and(|v| !v.even && v.collisions && v.wire && !v.water && v.classes >> fk_core::stage::Class::Marker as u32 & 1 == 0));
    t.h.get_by_label("Показать").click();
    t.steps(3);
    t.h.get_by_label("Изнанка стен").click();
    t.wait("изнанка", |t| t.seen.lock().unwrap().last().is_some_and(|v| v.backs));
    t.key(Modifiers::NONE, K::Escape);
    // Стрелка — на единицу вправо, как видно с экрана.
    t.key(Modifiers::NONE, K::Num0);
    assert_eq!(t.ed().world.cam.unwrap().fov, 0.0);
    let a = t.crates()[0];
    t.ed().world.picked = vec![a];
    let was = t.pos(a);
    t.key(Modifiers::NONE, K::ArrowRight);
    assert_eq!(t.pos(a), [was[0] + 1.0, was[1], was[2]]);
}

#[test]
fn records_are_dropped_from_the_table_and_replaced() {
    let mut t = T::opened();
    let row = t.h.query_all_by_label("WoodenCrate").next().unwrap().rect().center();
    let at = t.on([0.0, -120.0, 0.0]);
    t.drag(row, at, PointerButton::Primary, None);
    assert_eq!(t.count(), 4, "запись из таблицы не встала в мир");
    let k = t.ed().world.picked[0];
    let p = t.pos(k);
    // Низ ящика на полу, а не его середина.
    assert!((p[1] + 120.0).abs() < 2.0 && (p[2] - 16.0).abs() < 0.5, "{p:?}");
    t.sync();
    // Двойной щелчок — свойства.
    let on = t.on([p[0], p[1], 32.0]);
    t.click(on, PointerButton::Primary, 2);
    assert_eq!(t.ed().current, Some(k));
    // Числа внизу: те же, что в записи; правка — один шаг.
    let was = t.ed().s.history().count();
    t.h.get_by_label("Масштаб").focus();
    t.steps(1);
    t.h.get_by_label("Масштаб").type_text("2");
    t.steps(1);
    t.h.key_press(K::Enter);
    t.steps(3);
    let s = t.ed().s.placed(k).unwrap().spot.scale;
    assert!(s != 1.0 && t.ed().s.history().count() == was + 1, "размер {s}");
    t.sync();
    // Найти и заменить.
    let c = t.canvas().center();
    t.click(c, PointerButton::Primary, 1);
    t.key(Modifiers::COMMAND, K::F);
    t.h.get_by_label("Найти объект").type_text("crate");
    t.steps(2);
    t.h.get_by_label("Найдено: 3");
    t.h.get_by_label("Следующий").click();
    t.steps(2);
    assert_eq!(t.ed().world.picked.len(), 1);
    t.h.get_by_label("Заменить на").focus();
    t.steps(1);
    t.h.get_by_label("Заменить на").type_text("Gate");
    t.steps(2);
    t.h.get_by_label("Заменить все").click();
    t.steps(2);
    let gate = t.ed().s.resolve("Gate").unwrap();
    let room = t.room;
    assert_eq!(t.ed().s.uses_in(&[room], gate).len(), 3);
}

#[test]
fn physics_drops_the_chosen_and_is_one_step() {
    let mut t = T::opened();
    let a = t.crates()[0];
    t.ed().s.move_to(&[(a, Spot { pos: [-60.0, 0.0, 60.0], ..Default::default() })]).unwrap();
    t.sync();
    let on = t.on([-60.0, 0.0, 76.0]);
    t.click(on, PointerButton::Primary, 1);
    assert_eq!(t.ed().world.picked, [a]);
    let steps = t.ed().s.history().count();
    // Esc возвращает на место.
    t.h.get_by_label("Физика").click();
    t.wait("начало падения", |t| t.ed().world.moved.first().is_some_and(|m| m.1.pos[2] < 55.0));
    let c = t.canvas().center();
    t.h.event(egui::Event::PointerMoved(c));
    t.key(Modifiers::NONE, K::Escape);
    assert!(t.ed().world.falling.is_none() && t.ed().world.moved.is_empty() && t.pos(a)[2] == 60.0);
    // Само кончилось — место записано одним шагом.
    t.h.get_by_label("Физика").click();
    t.wait("конец падения", |t| t.ed().world.falling.is_none());
    t.steps(2);
    let p = t.pos(a);
    assert!((p[2] - 16.0).abs() < 1.0, "{p:?}");
    assert_eq!(t.ed().s.history().count(), steps + 1);
    // Дверь подвижных тел не имеет.
    t.sync();
    let gate = t.ed().s.resolve("Gate").unwrap();
    t.ed().s.swap_base(&[a], gate).unwrap();
    t.sync();
    t.ed().world.picked = vec![a];
    t.steps(1);
    t.h.get_by_label("Физика").click();
    t.wait("отказ", |t| t.ed().msg.as_ref().is_some_and(|m| m.1 && m.0.contains("нет подвижных тел")));
}

#[test]
fn volumes_and_lights_are_sized_by_the_mouse() {
    let mut t = T::opened();
    t.h.get_by_label("Объёмы").click();
    t.steps(3);
    t.h.get_by_label("Триггер…").click();
    t.steps(3);
    // Триггеру нужен активатор: список уже отобран по типу.
    let p = t.h.query_all_by_label("BareTrigger").last().unwrap().rect().center();
    t.click(p, PointerButton::Primary, 2);
    assert_eq!(t.count(), 4);
    let k = t.ed().world.picked[0];
    let half = |t: &mut T| t.ed().s.placed(k).unwrap().volume.unwrap().half;
    assert_eq!(half(&mut t), [128.0; 3]);
    t.sync();
    // Стрелка X ручки «Размер» тянет одну сторону.
    t.ed().s.move_to(&[(k, Spot { pos: [0.0, 0.0, 0.0], ..Default::default() })]).unwrap();
    t.sync();
    let r = t.canvas();
    let size = { let c = t.ed().world.cam.unwrap(); c.span() * 125.0 / r.height() };
    let (from, to) = (t.on([size * 0.7, 0.0, 0.0]), t.on([size * 0.7 + 40.0, 0.0, 0.0]));
    t.drag(from, to, PointerButton::Primary, None);
    let h = half(&mut t);
    assert!((h[0] - 168.0).abs() < 4.0 && h[1] == 128.0 && h[2] == 128.0, "{h:?}");
    t.sync();
    // Заливка есть у обычного объёма, а у огромного остаются одни рёбра.
    let filled = |t: &mut T| { t.steps(4); t.seen.lock().unwrap().last().map(|v| (v.strokes.faces.len(), !v.strokes.lines.is_empty())).unwrap() };
    t.ed().world.picked.clear();
    assert_eq!(filled(&mut t), (12, true));
    t.ed().s.resize(k, [5000.0, 5000.0, 300.0]).unwrap();
    t.sync();
    t.wait("рёбра без заливки", |t| t.seen.lock().unwrap().last().is_some_and(|v| v.strokes.faces.is_empty() && !v.strokes.lines.is_empty()));
    t.ed().s.undo();
    t.sync();
    t.ed().world.picked = vec![k];
    t.steps(2);
    // Числом: сторона целиком, а в записи — половина.
    t.h.get_by_label("Глубина").focus();
    t.steps(1);
    t.h.get_by_label("Глубина").type_text("50");
    t.steps(1);
    t.h.key_press(K::Enter);
    t.steps(3);
    assert!(half(&mut t)[1] != 128.0, "{:?}", half(&mut t));
    t.sync();
    // Лампа: S и мышь меняют радиус, а не масштаб.
    let lamp = t.ed().s.resolve("Lantern").unwrap();
    let room = t.room;
    let l = t.ed().s.place(lamp, Site::Cell(room), Spot { pos: [200.0, 150.0, 40.0], ..Default::default() }).unwrap();
    t.sync();
    t.ed().world.picked = vec![l];
    t.ed().world.gizmo = Default::default();
    t.steps(2);
    let from = t.on([200.0, 150.0, 40.0]);
    t.drag(from, from + vec2(60.0, 0.0), PointerButton::Primary, Some(K::S));
    let q = t.ed().s.placed(l).unwrap();
    assert!(q.radius.is_some_and(|r| r > 20.0) && q.spot.scale == 1.0, "{:?}", q.radius);
}

#[test]
fn reference_fields_are_filled_from_the_world() {
    let mut t = T::opened();
    let v = t.crates();
    t.ed().open(v[0]);
    t.ed().show_pane(fk_app::Pane::Record);
    t.steps(3);
    // «+ Часть» → «Включается вместе с» → указать щелчком.
    t.h.get_by_label("+ Часть").click();
    t.steps(3);
    t.h.get_by_label("Поиск части").focus();
    t.steps(1);
    t.h.get_by_label("Поиск части").type_text("включ");
    t.steps(2);
    t.h.get_by_label("Включается вместе с").click();
    t.steps(3);
    let e = t.ed().s.decode_winner(v[0]).unwrap().1;
    assert!(fk_core::tree::find(&e.nodes, "EnableParent.Reference").is_some(), "часть добавлена");
    t.h.query_all_by_label("— не задано —").next().unwrap().click();
    t.steps(3);
    t.h.get_by_label("Указать в окне мира").click();
    t.steps(3);
    t.sync();
    let on = t.on([60.0, 0.0, 32.0]);
    t.click(on, PointerButton::Primary, 1);
    let p = t.ed().s.placed(v[0]).unwrap();
    assert_eq!(p.enable, Some((v[1], 0)));
    assert!(t.ed().s.placed(v[1]).unwrap().persistent(), "на него ссылаются — значит, постоянный");
    t.sync();
    // Две двери соединяются из окна выбора: в списке только двери.
    let (gate, room) = (t.ed().s.resolve("Gate").unwrap(), t.room);
    let a = t.ed().s.place(gate, Site::Cell(room), Spot { pos: [0.0, 200.0, 0.0], ..Default::default() }).unwrap();
    let b = t.ed().s.place(gate, Site::Cell(room), Spot { pos: [0.0, -200.0, 0.0], ..Default::default() }).unwrap();
    t.sync();
    t.ed().open(a);
    t.steps(3);
    t.h.get_by_label("Соединить с дверью…").click();
    t.steps(4);
    assert!(t.h.query_all_by_label_contains("WoodenCrate ·").next().is_none());
    let id = t.ed().s.form_id(b);
    let p = t.h.query_all_by_label_contains(&format!("Gate · {id}")).next().unwrap().rect().center();
    t.click(p, PointerButton::Primary, 1);
    assert_eq!(t.ed().s.placed(a).unwrap().door.map(|d| d.0), Some(b));
    assert_eq!(t.ed().s.placed(b).unwrap().door.map(|d| d.0), Some(a));
}

#[test]
fn palette_paints_where_the_mouse_clicks() {
    let mut t = T::opened();
    t.ed().palette.open = true;
    t.ed().palette.list = vec![Default::default()];
    t.ed().palette.list[0].edid = "WoodenCrate".into();
    t.steps(2);
    t.h.get_by_label("ставить щелчком").click();
    t.steps(2);
    for (i, p) in [[-150.0, -150.0, 0.0], [150.0, -150.0, 0.0]].into_iter().enumerate() {
        let on = t.on(p);
        t.click(on, PointerButton::Primary, 1);
        assert_eq!(t.count(), 4 + i);
        let k = t.ed().world.picked[0];
        let q = t.pos(k);
        // Низ ящика — на полу.
        assert!((q[0] - p[0]).abs() < 2.0 && (q[1] - p[1]).abs() < 2.0 && (q[2] - 16.0).abs() < 0.5, "{q:?}");
        t.sync();
    }
    // Каждый — отдельный шаг отмены.
    t.key(Modifiers::COMMAND, K::Z);
    assert_eq!(t.count(), 4);
}

#[test]
fn a_new_cell_and_a_new_world_open_at_once() {
    let mut t = T::new();
    t.h.get_by_label("Новая…").click();
    t.steps(3);
    t.h.get_by_label("EditorID").type_text("MyCave");
    t.steps(1);
    t.h.get_by_label("Создать").click();
    t.wait("новая ячейка", |t| t.ed().world.stage.as_ref().is_some_and(|s| s.things.is_empty()));
    let k = t.ed().s.resolve("MyCave").unwrap();
    assert_eq!(t.ed().world.area, Some(fk_core::stage::Area::Inside(k)));
    let w = t.ed().s.create_world("MyIsland").unwrap();
    t.ed().cells_view.world = Some(w);
    t.wait("список миров", |t| t.h.query_by_label("Новый мир…").is_some());
    // Перейти можно и туда, где записи ячейки ещё нет.
    for (n, v) in [("Ячейка X", "3"), ("Ячейка Y", "-2")] {
        t.h.get_by_label(n).focus();
        t.steps(1);
        t.h.get_by_label(n).type_text(v);
        t.steps(1);
    }
    t.h.get_by_label("Перейти").click();
    t.wait("пустое место мира", |t| t.ed().world.stage.as_ref().is_some_and(|s| s.area == fk_core::stage::Area::Outside(w, (3, -2))));
    let c = t.crate_;
    t.ed().sel = [c].into();
    t.ed().palette.open = false;
    let n = t.ed().s.map().world(w).unwrap().grid.len();
    t.ed().s.place(c, Site::World(w), Spot { pos: [3.5 * 4096.0, -1.5 * 4096.0, 0.0], ..Default::default() }).unwrap();
    assert_eq!((n, t.ed().s.map().world(w).unwrap().grid.len()), (0, 1));
    t.sync();
}

#[test]
fn rules_are_switched_one_by_one_and_remembered() {
    use fk_core::place::Rules;
    let mut t = T::new();
    t.ed().s.rules = Rules::default();
    let open = |t: &mut T| {
        t.h.get_by_label("Правка").click();
        t.steps(2);
        t.h.get_by_label_contains("Настройки…").click();
        t.steps(2);
        t.h.get_by_label("Правка мира").click();
        t.steps(2);
    };
    open(&mut t);
    t.h.get_by_label("Чужой объект при удалении отключать и убирать под землю").click();
    t.steps(2);
    assert_eq!(t.ed().s.rules, Rules { bury: false, ..Rules::default() });
    t.h.get_by_label("Копия двери никуда не ведёт").click();
    t.steps(2);
    let now = Rules { bury: false, cut_doors: false, ..Rules::default() };
    assert_eq!(t.ed().s.rules, now);
    // Следующий запуск помнит выбор, а в снимке для вставки правила те же.
    let d = tempfile::tempdir().unwrap();
    let e = Editor::new(Session::load(d.path(), &[], ActiveSpec::New { name: "Next.esp".into(), light: false, version: 1.7 }, "russian").unwrap());
    assert_eq!(e.s.rules, now);
    assert_eq!(t.ed().s.share().rules, now);
    t.h.get_by_label("Вернуть как было").click();
    t.steps(2);
    assert_eq!(t.ed().s.rules, Rules::default());
}

#[test]
fn navmesh_is_built_and_edited_with_the_mouse() {
    use fk_app::nav::{Dot, Part};
    let mut t = T::opened();
    let room = t.room;
    t.key(Modifiers::COMMAND, K::E);
    t.steps(2);
    assert!(t.h.query_by_label("Связать границы и двери").is_some());
    // Четыре новые точки на полу и четырёхугольник из них: первый навмеш ячейки.
    let floor = 0.0;
    for p in [[-30.0, -30.0, floor], [30.0, -30.0, floor], [30.0, 30.0, floor], [-30.0, 30.0, floor]] {
        let at = t.on(p);
        t.click(at, PointerButton::Secondary, 1);
    }
    assert_eq!((t.ed().world.nav.loose.len(), t.ed().world.nav.dots.len()), (4, 4));
    t.key(Modifiers::NONE, K::A);
    t.sync();
    let v = t.ed().s.navs_in(room);
    assert_eq!(v.len(), 1);
    let k = v[0];
    let n = t.ed().s.nav(k).unwrap();
    assert_eq!((n.tris.len(), n.verts.len(), t.ed().world.nav.loose.len()), (2, 4, 0));
    assert!(n.verts.iter().all(|p| (p[2] - floor).abs() < 0.6), "{:?}", n.verts);
    // Сторона: щелчок выбирает, правая кнопка тянет от неё треугольник.
    t.key(Modifiers::NONE, K::G);
    let mid = t.on([30.0, 0.0, floor]);
    t.click(mid, PointerButton::Primary, 1);
    assert_eq!(t.ed().world.nav.edges.len(), 1);
    let far = t.on([75.0, -35.0, floor]);
    t.click(far, PointerButton::Secondary, 1);
    t.sync();
    assert_eq!(t.ed().s.nav(k).unwrap().tris.len(), 3);
    assert_eq!(t.ed().world.nav.edges.len(), 1, "следующая сторона уже выбрана");
    // Точка: выбрать и перетащить.
    t.key(Modifiers::NONE, K::V);
    let i = t.ed().s.nav(k).unwrap().verts.iter().position(|p| p[0] > 60.0).unwrap() as u16;
    let p = t.ed().s.nav(k).unwrap().verts[i as usize];
    let at = t.on(p);
    t.click(at, PointerButton::Primary, 1);
    assert_eq!(t.ed().world.nav.dots, [Dot::Of(k, i)]);
    let to = t.on([p[0] + 20.0, p[1] + 25.0, p[2]]);
    t.drag(at, to, PointerButton::Primary, None);
    t.sync();
    let q = t.ed().s.nav(k).unwrap().verts[i as usize];
    assert!((q[0] - p[0] - 20.0).abs() < 2.0 && (q[1] - p[1] - 25.0).abs() < 2.0 && q[2] == p[2], "{p:?} {q:?}");
    // Треугольник: вода, потом удалить; отмена возвращает.
    t.key(Modifiers::NONE, K::T);
    assert_eq!(t.ed().world.nav.part, Part::Face);
    let m = t.on([(30.0 + 30.0 + q[0]) / 3.0, q[1] / 3.0, floor]);
    t.click(m, PointerButton::Primary, 1);
    assert_eq!(t.ed().world.nav.faces.len(), 1);
    t.key(Modifiers::NONE, K::O);
    t.sync();
    assert_eq!(t.ed().s.nav(k).unwrap().tris.iter().filter(|t| t.flags & 0x200 != 0).count(), 1);
    t.key(Modifiers::NONE, K::R);
    t.sync();
    assert_eq!(t.ed().s.nav(k).unwrap().tris.len(), 2);
    t.ed().s.undo();
    t.sync();
    assert_eq!(t.ed().s.nav(k).unwrap().tris.len(), 3);
    // Проверка и выход из режима: клавиши снова относятся к объектам. Проверка идёт в фоне.
    t.key(Modifiers::COMMAND, K::F);
    t.wait("проверка навмеша", |t| t.ed().nav_is_checked());
    t.steps(2);
    assert!(t.h.query_by_label("Ошибок нет").is_some());
    t.drawn("навмеш на картинке", |v| v.sheet.as_ref().is_some_and(|s| !s.0.lines.is_empty()));
    t.key(Modifiers::COMMAND, K::E);
    t.drawn("без навмеша", |v| v.sheet.is_none());
}

#[test]
fn land_is_shaped_and_painted_with_the_mouse() {
    use fk_app::soil::Job;
    let mut t = T::new();
    let w = t.ed().s.create_world("MyIsland").unwrap();
    let a = t.ed().s.create_land(w, (0, 0)).unwrap();
    let b = t.ed().s.create_land(w, (1, 0)).unwrap();
    let grass = t.ed().s.create(*b"LTEX", "MyGrass").unwrap();
    t.ed().s.seal();
    t.ed().world.open(fk_core::stage::Area::Outside(w, (0, 0)), None);
    t.wait("земля", |t| t.ed().world.stage.as_ref().is_some_and(|s| s.land.len() == 2) && t.ed().world.image.is_some());
    // Сверху и сбоку, на границу двух ячеек.
    let h = |t: &mut T, k: Key, x: usize, y: usize| t.ed().s.soil(k).unwrap().heights[y * 33 + x];
    // Новый мир лежит на высоте земли по умолчанию.
    let z = h(&mut t, a, 0, 0);
    let spot = [4096.0, 2048.0, z];
    if let Some(c) = &mut t.ed().world.cam {
        (c.target, c.distance, c.yaw, c.pitch) = (spot, 3000.0, 0.0, 0.7);
    }
    t.steps(3);
    t.key(Modifiers::NONE, K::H);
    t.steps(2);
    assert_eq!((t.ed().world.tool, t.h.query_by_label("Сгладить").is_some()), (fk_app::Tool::Land, true));
    let at = t.on(spot);
    let up = t.on([4096.0, 2048.0, z + 400.0]);
    t.drag(at, up, PointerButton::Primary, None);
    t.wait("холм", |t| t.ed().world.soil.fresh.is_none());
    let top = h(&mut t, a, 32, 16);
    assert!((top - z - 400.0).abs() < 40.0 && h(&mut t, b, 0, 16) == top && h(&mut t, a, 20, 16) == z, "{top}");
    assert!(t.seen.lock().unwrap().iter().any(|v| v.fresh.as_ref().is_some_and(|f| f.0.len() == 2)), "во время мазка видно новую землю");
    // Правая кнопка красит текстурой, хотя выбрана высота.
    t.ed().world.soil.texture = Some(grass);
    t.ed().world.soil.power = 1.0;
    let p = t.on([3500.0, 1000.0, z]);
    let q = t.on([3700.0, 1000.0, z]);
    t.drag(p, q, PointerButton::Secondary, None);
    t.wait("краска", |t| t.ed().world.soil.fresh.is_none());
    let l = t.ed().s.soil(a).unwrap();
    assert!(l.quads[1].coats.len() == 1 && l.quads[1].coats[0].texture == Some(grass) && l.quads[1].coats[0].weight.iter().any(|w| *w > 0.4), "{:?}", l.quads[1].coats.len());
    // Один мазок — одна отмена.
    t.ed().s.undo();
    assert!(t.ed().s.soil(a).unwrap().quads.iter().all(|q| q.coats.is_empty()) && h(&mut t, a, 32, 16) == top);
    t.sync();
    // Четверти прячутся щелчком.
    t.ed().world.soil.job = Job::Hide;
    let p = t.on([3000.0, 3000.0, z]);
    t.click(p, PointerButton::Primary, 1);
    t.sync();
    let cell = t.ed().s.grid_cell(w, (0, 0)).unwrap();
    assert_eq!(t.ed().s.hidden_quads(cell), 8, "северо-восточная");
    t.key(Modifiers::NONE, K::H);
    t.steps(2);
    assert_eq!(t.ed().world.tool, fk_app::Tool::Objects);
}

#[test]
fn weather_and_hour_reach_the_picture() {
    let mut t = T::new();
    let w = t.ed().s.create_world("MyIsland").unwrap();
    let rain = t.ed().s.create(*b"WTHR", "MyRain").unwrap();
    let clear = t.ed().s.create(*b"WTHR", "MyClear").unwrap();
    let cl = t.ed().s.create(*b"CLMT", "MyClimate").unwrap();
    use fk_core::tree::Val;
    t.ed().s.edit(cl, &[EOp::Add("WeatherTypes".into()), EOp::Set("WeatherTypes[0].Weather".into(), EVal::Form(Some(clear))), EOp::Set("WeatherTypes[0].Chance".into(), EVal::Val(Val::Int(80)))]).unwrap();
    t.ed().s.edit(w, &[EOp::Set("Climate".into(), EVal::Form(Some(cl)))]).unwrap();
    t.ed().s.seal();
    t.ed().world.open(fk_core::stage::Area::Outside(w, (0, 0)), None);
    t.wait("обычная погода места", |t| t.ed().world.sight.weather.as_ref().is_some_and(|x| x.0.key == clear));
    let last = |t: &mut T| t.seen.lock().unwrap().last().unwrap().sight.clone();
    t.drawn("погода места на картинке", |v| v.sight.weather.is_some());
    assert_eq!(last(&mut t).weather.unwrap().0.name, "MyClear");
    t.ed().world.weather = Some(rain);
    t.ed().world.sight.hour = 22.5;
    t.drawn("другая погода и час", |v| v.sight.hour == 22.5 && v.sight.weather.as_ref().is_some_and(|w| w.0.key != clear));
    let s = last(&mut t);
    assert_eq!((s.weather.as_ref().unwrap().0.key, s.hour), (rain, 22.5));
    assert!(t.h.query_by_label("Погода 22:30").is_some());
    // Правка объектов небо не трогает: погода остаётся той же ссылкой.
    let c = t.crate_;
    t.ed().s.place(c, Site::World(w), Spot::default()).unwrap();
    t.sync();
    assert!(Arc::ptr_eq(last(&mut t).weather.as_ref().unwrap(), s.weather.as_ref().unwrap()));
    t.key(Modifiers::NONE, K::Y);
    t.key(Modifiers::NONE, K::Num8);
    t.drawn("без неба и травы", |v| !v.sight.sky && !v.sight.grass);
    let s = last(&mut t);
    assert!(!s.sky && !s.grass && s.fog);
}

#[test]
fn a_region_is_drawn_on_the_ground() {
    let mut t = T::new();
    let w = t.ed().s.create_world("MyIsland").unwrap();
    t.ed().s.create_land(w, (0, 0)).unwrap();
    t.ed().s.seal();
    t.ed().world.open(fk_core::stage::Area::Outside(w, (0, 0)), None);
    t.wait("земля", |t| t.ed().world.stage.as_ref().is_some_and(|s| !s.land.is_empty()) && t.ed().world.image.is_some());
    let z = t.ed().world.stage.as_ref().unwrap().land[0].heights[0];
    if let Some(c) = &mut t.ed().world.cam {
        (c.target, c.distance, c.yaw, c.pitch) = ([2048.0, 2048.0, z], 5000.0, 0.0, 1.5);
    }
    t.steps(2);
    t.h.get_by_label("Регионы").click();
    t.steps(2);
    t.h.get_by_label("Обвести область").click();
    t.steps(2);
    for p in [[1000.0, 1000.0, z], [3000.0, 1000.0, z], [3000.0, 3000.0, z]] {
        let at = t.on(p);
        t.click(at, PointerButton::Secondary, 1);
    }
    t.h.get_by_label("Готово: новый регион…").click();
    t.steps(3);
    t.h.get_by_label("EditorID").type_text("MyRegion");
    t.steps(1);
    t.h.get_by_label("Создать").click();
    t.steps(3);
    let k = t.ed().s.resolve("MyRegion").unwrap();
    let r = t.ed().s.region(k).unwrap();
    assert_eq!((r.world, r.areas.len(), r.areas[0].0), (Some(w), 1, 1024));
    assert!(r.holds([2500.0, 1500.0]) && !r.holds([1200.0, 2800.0]));
    // Правая кнопка добавляет точку на ближнюю сторону, мышь двигает её.
    t.sync();
    let at = t.on([1500.0, 2500.0, z + 24.0]);
    t.click(at, PointerButton::Secondary, 1);
    t.sync();
    let v = t.ed().s.region(k).unwrap().areas[0].1.clone();
    assert_eq!(v.len(), 4);
    assert!((v[3][0] - 1500.0).abs() < 60.0 && t.ed().s.region(k).unwrap().holds([1700.0, 2300.0]), "{v:?}");
    let from = t.on([v[3][0], v[3][1], z + 24.0]);
    let to = t.on([v[3][0] - 300.0, v[3][1] + 200.0, z + 24.0]);
    t.drag(from, to, PointerButton::Primary, None);
    t.sync();
    let q = t.ed().s.region(k).unwrap().areas[0].1[3];
    assert!((q[0] - v[3][0] + 300.0).abs() < 25.0 && (q[1] - v[3][1] - 200.0).abs() < 25.0, "{q:?} {v:?}");
    t.key(Modifiers::NONE, K::Delete);
    t.sync();
    assert_eq!(t.ed().s.region(k).unwrap().areas[0].1.len(), 3);
    assert!(t.ed().s.validate().iter().all(|i| i.sev != Severity::Error));
}

/// Рваный навмеш: ошибки находятся сами при загрузке, видны ярко-красным и попадают в журнал с местом и номерами.
#[test]
fn broken_navmesh_is_reported_and_painted_red() {
    use fk_core::nav::Draft;
    use fk_core::place::Site;
    let dir = tempfile::tempdir().unwrap();
    let log = fk_core::log::init(dir.path());
    let mut t = T::opened();
    let room = t.room;
    // Две половины пола, которые лежат вплотную, но не соединены.
    let mut d: Draft = t.ed().s.blank_nav(room);
    for x in [-200.0f32, 0.0] {
        let v: Vec<u16> = [[0.0, -100.0], [200.0, -100.0], [200.0, 100.0], [0.0, 100.0]].iter().map(|p| d.add_vertex([x + p[0], p[1], 0.0]).unwrap()).collect();
        d.add_face([v[0], v[1], v[2]]).unwrap();
        d.add_face([v[0], v[2], v[3]]).unwrap();
    }
    let k = t.ed().s.create_nav(Site::Cell(room), &d).unwrap();
    let c = t.canvas().center();
    t.h.event(egui::Event::PointerMoved(c));
    t.key(Modifiers::COMMAND, K::E);
    t.wait("проверка", |t| t.ed().world.nav.nets.len() == 1 && t.ed().nav_is_checked());
    let red = |t: &mut T| {
        let w = &t.ed().world;
        let mut s = fk_render::strokes::Strokes::default();
        w.nav.overlay(w.cam.as_ref().unwrap(), 600.0, &mut s);
        s.top_faces.iter().filter(|f| f.1 == [1.0, 0.0, 0.0, 1.0]).map(|f| f.0).collect::<Vec<_>>()
    };
    let bad = t.ed().world.nav.bad.clone();
    let gap = bad.iter().find(|b| b.1.kind == fk_core::navcheck::Kind::Gap).expect("щель");
    assert!(gap.0 == k && gap.1.at[0].abs() < 0.1 && (gap.1.tri, gap.1.other) != (None, None));
    // Красным обведена именно общая сторона: x = 0, от −100 до 100.
    let v = red(&mut t);
    assert!(!v.is_empty() && v.iter().flatten().all(|p| p[0].abs() < 30.0) && v.iter().flatten().any(|p| p[1] < -90.0) && v.iter().flatten().any(|p| p[1] > 90.0), "{v:?}");
    let text = std::fs::read_to_string(&log).unwrap();
    let id = t.ed().s.form_id(k);
    assert!(text.lines().any(|l| l.contains(&id) && l.contains("[щель] №") && l.contains("(0, 0, 0)")), "{text}");
    // Список открывается с панели.
    t.h.get_by_label_contains("ошибок: ").click();
    t.wait("список", |t| t.ed().world.nav.list && t.ed().nav_is_checked());
    t.steps(2);
    assert!(t.h.query_all_by_label_contains("[щель] №").count() > 0);
    // Слили точки — краснота ушла.
    t.ed().s.edit_navs(&[k], "слить", |_, d| { d.weld(&[2, 7])?; d.weld(&[1, 4]) }).unwrap();
    t.wait("чисто", |t| t.ed().nav_is_checked() && t.ed().world.nav.bad.is_empty());
    assert!(red(&mut t).is_empty(), "{:?}", t.ed().world.nav.bad);
}

#[test]
fn navmesh_is_grown_cut_and_walked() {
    use fk_core::nav::height;
    let mut t = T::opened();
    let room = t.room;
    let floor = t.ed().world.stage.as_ref().unwrap().things.iter().find(|x| x.look.name == "Floor").unwrap().at.key;
    let crates = t.crates();
    assert!(!crates.contains(&floor));
    let c = t.canvas().center();
    t.h.event(egui::Event::PointerMoved(c));
    t.key(Modifiers::COMMAND, K::E);
    t.steps(2);
    // Окно построения и кнопка в нём.
    t.h.get_by_label("Построить").click();
    t.steps(2);
    t.h.get_by_label_contains("Навмеш ячейки…").click();
    t.steps(3);
    assert!(t.h.query_all_by_label("Рост").count() > 0);
    t.h.query_all_by_label("Построить").last().unwrap().click();
    t.wait("навмеш", |t| !t.ed().s.navs_in(room).is_empty() && !t.ed().world.nav.calc.busy());
    let said = t.ed().msg.clone().unwrap();
    assert!(!said.1 && said.0.starts_with("Навмеш построен"), "{said:?}");
    let k = t.ed().s.navs_in(room)[0];
    let d = t.ed().s.draft(k).unwrap();
    assert!(d.verts.iter().all(|v| v[2].abs() < 0.01 && v[0].abs() < 490.0));
    assert!(d.under([300.0, 300.0, 0.0]).is_some());
    // Ящики лежат свободно, и их можно сдвинуть: навмеш идёт и под ними.
    assert!(d.under([60.0, 0.0, 0.0]).is_some());
    t.wait("показан", |t| t.ed().world.nav.nets.len() == 1);
    // Вырезаем место под одним ящиком.
    t.ed().world.picked = vec![crates[1]];
    let at = t.pos(crates[1]);
    t.ed().nav_cut().unwrap();
    t.wait("вырез", |t| !t.ed().world.nav.calc.busy());
    let d = t.ed().s.draft(k).unwrap();
    assert!(d.under([at[0], at[1], 0.0]).is_none(), "{:?}", t.ed().msg);
    assert!(d.under([at[0], at[1] + 60.0, 0.0]).is_some());
    // Путь в обход ящика.
    let near = |d: &fk_core::nav::Draft, p: [f32; 3]| (0..d.faces.len()).find(|f| height(d.corners(*f), p).is_some()).unwrap();
    t.wait("сцена", |t| t.ed().world.nav.nets[0].d.faces.len() == d.faces.len());
    let (a, b) = (near(&d, [-400.0, -300.0, 0.0]), near(&d, [400.0, 300.0, 0.0]));
    t.ed().world.nav.set_part(fk_app::nav::Part::Face);
    t.ed().world.nav.faces = [(k, a)].into();
    t.ed().nav_end(true).unwrap();
    t.ed().world.nav.faces = [(k, b)].into();
    t.ed().nav_end(false).unwrap();
    t.wait("путь", |t| t.ed().world.nav.calc.path.is_some());
    t.steps(2);
    assert!(t.ed().world.nav.calc.path.as_ref().unwrap().whole);
    t.h.get_by_label_contains("Дойдёт:");
    // Правка отрезала цель: путь пересчитывается сам.
    let cut: Vec<usize> = (0..d.faces.len()).filter(|f| *f != a && *f != b).collect();
    t.ed().s.edit_navs(&[k], "проверка", |_, d| { d.remove_faces(&cut); Ok(()) }).unwrap();
    t.wait("пересчёт", |t| t.ed().world.nav.calc.path.as_ref().is_some_and(|p| !p.whole));
    t.ed().s.undo();
    // Стен нет, а пол висит в пустоте: укрытий ноль, каждая длинная сторона края — обрыв. Упрощение не портит навмеш.
    t.wait("снова весь", |t| t.ed().world.nav.nets[0].d.faces.len() == d.faces.len() && !t.ed().world.nav.calc.busy());
    t.ed().nav_covers().unwrap();
    t.wait("укрытия", |t| !t.ed().world.nav.calc.busy());
    let open = d.rim().iter().filter(|(f, e)| { let c = d.corners(*f); let (a, b) = (c[*e], c[(e + 1) % 3]); (b[0] - a[0]).hypot(b[1] - a[1]) >= 48.0 }).count();
    assert!(open > 2);
    assert_eq!(t.ed().msg.as_ref().unwrap().0, format!("Сторон с укрытием: 0, обрывов: {open}"));
    t.ed().world.nav.faces.clear();
    t.ed().nav_simplify().unwrap();
    t.wait("упрощение", |t| !t.ed().world.nav.calc.busy() && t.ed().msg.as_ref().is_some_and(|m| m.0.starts_with("Убрано треугольников")));
    let e = t.ed().s.draft(k).unwrap();
    assert!(e.faces.len() <= d.faces.len() && e.under([at[0], at[1], 0.0]).is_none());
    // Каждый шаг отменяется отдельно.
    while !t.ed().s.navs_in(room).is_empty() { assert!(t.ed().s.undo().is_some() || t.ed().s.navs_in(room).is_empty()); }
}

#[test]
fn region_objects_are_listed_previewed_and_planted() {
    use fk_core::strew::flag;
    let mut t = T::new();
    let w = t.ed().s.create_world("WoodLand").unwrap();
    t.ed().s.create_land(w, (0, 0)).unwrap();
    let region = t.ed().s.create_region(w, "Wood", vec![[0.0, 0.0], [4096.0, 0.0], [4096.0, 4096.0], [0.0, 4096.0]]).unwrap();
    let pine = t.ed().s.create(*b"TREE", "Pine").unwrap();
    let (rock, sword) = (t.crate_, t.ed().s.create(*b"WEAP", "Sword").unwrap());
    t.ed().s.seal();
    t.ed().world.open(fk_core::stage::Area::Outside(w, (0, 0)), None);
    t.wait("земля", |t| t.ed().world.stage.as_ref().is_some_and(|s| !s.land.is_empty()) && t.ed().world.image.is_some());
    t.h.get_by_label("Регионы").click();
    t.steps(2);
    t.ed().world.region.current = Some(region);
    t.steps(2);
    t.h.get_by_label("Объекты…").click();
    t.steps(2);
    // Дерево — через выбор записи, камень рядом с ним.
    t.h.get_by_label("Добавить…").click();
    t.steps(3);
    let all: Vec<Key> = t.ed().picker.as_ref().unwrap().sigs.iter().map(|s| u32::from_le_bytes(*s) as Key).collect();
    assert_eq!(all.len(), 5);
    t.key(Modifiers::NONE, K::Escape);
    t.steps(2);
    for (up, b) in [(None, pine), (Some(0), rock)] { t.ed().region_add(region, up, &[b]).unwrap() }
    assert!(t.ed().region_add(region, None, &[sword]).is_err(), "меч в регионе не растёт");
    t.steps(3);
    let p = t.ed().s.plan(region).unwrap();
    assert!(p.crops.len() == 2 && p.crops[0].has(flag::TREE) && p.crops[1].parent == Some(0));
    let ready = |t: &mut T| { let c = &t.ed().world.region.crops; !c.busy() && c.seeds.as_ref().is_some_and(|s| !s.is_empty()) };
    t.wait("предпросмотр", ready);
    // Радиус меньше — деревьев больше; предпросмотр пересчитывается сам.
    let few = t.ed().world.region.crops.seeds.as_ref().unwrap().len();
    let mut p = t.ed().s.plan(region).unwrap();
    (p.crops[0].radius, p.crops[0].density) = (200, 100.0);
    t.ed().s.set_plan(region, &p).unwrap();
    t.wait("пересчёт", move |t| { let c = &t.ed().world.region.crops; !c.busy() && c.seeds.as_ref().is_some_and(|s| s.len() > few) });
    let refs = |t: &mut T| { let c = t.ed().s.grid_cell(w, (0, 0)).unwrap(); let s = &t.ed().s; s.placed_in(c).into_iter().filter(|p| [Some(pine), Some(rock)].contains(&p.base)).collect::<Vec<_>>() };
    assert!(refs(&mut t).is_empty(), "предпросмотр ничего не ставит");
    t.steps(2);
    t.h.get_by_label("Расставить").click();
    t.wait("расстановка", |t| !refs(t).is_empty());
    let first = refs(&mut t);
    // Одно дерево подвинули руками, второй вариант его не трогает.
    let moved = first[0].key;
    let mut spot = first[0].spot;
    spot.pos[0] += 33.0;
    t.ed().s.move_to(&[(moved, spot)]).unwrap();
    t.steps(3);
    t.h.get_by_label("Другой").click();
    t.steps(2);
    t.wait("другой вариант", |t| t.ed().world.region.crops.grain == 1 && !t.ed().world.region.crops.busy());
    t.steps(2);
    let n = t.ed().world.region.crops.seeds.as_ref().unwrap().len();
    t.h.get_by_label("Расставить").click();
    t.wait("замена", |t| t.ed().msg.as_ref().is_some_and(|m| m.0.contains("Прежних убрано")));
    let second = refs(&mut t);
    assert_eq!(second.len(), n + 1);
    assert!(second.iter().any(|p| p.key == moved) && first.iter().skip(1).all(|p| !second.iter().any(|q| q.key == p.key && q.spot == p.spot)));
    t.ed().s.undo();
    assert_eq!(refs(&mut t).len(), first.len(), "замена — один шаг");
}

/// Современное управление: камера, у которой известны место и направление.
fn modern() -> (T, Pos2) {
    let mut t = T::opened();
    t.ed().world.handling = fk_app::drive::Handling { asked: true, smooth: false, ..Default::default() };
    let c = t.ed().world.cam.as_mut().unwrap();
    (c.target, c.distance, c.yaw, c.pitch) = ([0.0, 0.0, 60.0], 400.0, 0.0, 0.0);
    t.steps(3);
    let p = t.canvas().center() + vec2(0.0, -120.0);
    (t, p)
}
fn eye(t: &mut T) -> [f32; 3] {
    t.ed().world.cam.unwrap().eye()
}

#[test]
fn right_button_flies_and_keys_belong_to_the_camera() {
    let (mut t, p) = modern();
    let lit = t.ed().world.lit;
    let gizmo = t.ed().world.gizmo;
    let from = eye(&mut t);
    t.h.event(egui::Event::PointerMoved(p));
    t.steps(1);
    t.button(p, PointerButton::Secondary, true, Modifiers::NONE);
    t.h.key_down(K::W);
    t.steps(20);
    // Камера смотрит вдоль Y и летит туда же; скорость в комнате 450 единиц в секунду, шаг теста 0,02 с.
    let at = eye(&mut t);
    assert!((at[0] - from[0]).abs() < 0.1 && (at[2] - from[2]).abs() < 0.1 && (100.0..260.0).contains(&(at[1] - from[1])), "{from:?} → {at:?}");
    assert!(t.h.query_by_label_contains("WASD").is_some());
    t.h.key_up(K::W);
    // A — влево, E — вверх. Свет, ручки и вид от этих клавиш не меняются, Ctrl+S не сохраняет.
    for k in [K::A, K::E] { t.h.key_down(k); }
    t.steps(10);
    for k in [K::A, K::E] { t.h.key_up(k); }
    t.h.key_press_modifiers(Modifiers::COMMAND, K::S);
    t.steps(2);
    let b = eye(&mut t);
    assert!(b[0] < at[0] - 30.0 && b[2] > at[2] + 30.0, "{at:?} → {b:?}");
    assert_eq!((t.ed().world.lit, t.ed().world.gizmo), (lit, gizmo));
    assert!(t.ed().s.dirty(), "Ctrl+S в полёте не должен сохранять");
    // Мышь поворачивает взгляд вокруг глаза, а не вокруг точки впереди.
    let still = eye(&mut t);
    for i in 1..=5 { t.h.event(egui::Event::PointerMoved(p + vec2(i as f32 * 20.0, 0.0))); t.steps(1); }
    let c = t.ed().world.cam.unwrap();
    assert!(c.yaw > 0.2, "{}", c.yaw);
    let e = c.eye();
    assert!((0..3).all(|i| (e[i] - still[i]).abs() < 0.5), "{still:?} → {e:?}");
    t.button(p + vec2(100.0, 0.0), PointerButton::Secondary, false, Modifiers::NONE);
    t.steps(3);
    assert!(t.h.query_by_label("Показать всё скрытое").is_none(), "конец полёта — не щелчок");
    // На земле клавиши снова обычные.
    t.key(Modifiers::NONE, K::A);
    assert_ne!(t.ed().world.lit, lit);
    let stop = eye(&mut t);
    t.h.key_down(K::W);
    t.steps(5);
    t.h.key_up(K::W);
    t.steps(1);
    assert_eq!(eye(&mut t), stop, "без правой кнопки WASD не летает");
}

#[test]
fn wheel_sets_the_speed_in_flight() {
    let (mut t, p) = modern();
    let mut go = |wheel: f32| {
        t.ed().world.drive = Default::default();
        t.h.event(egui::Event::PointerMoved(p));
        t.steps(1);
        t.button(p, PointerButton::Secondary, true, Modifiers::NONE);
        t.h.key_down(K::W);
        t.steps(2);
        if wheel != 0.0 {
            t.h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, wheel), source: egui::MouseWheelSource::Wheel, modifiers: Modifiers::NONE, phase: egui::TouchPhase::Move });
            t.steps(20);
        }
        let from = eye(&mut t);
        t.steps(10);
        let to = eye(&mut t);
        t.h.key_up(K::W);
        t.button(p, PointerButton::Secondary, false, Modifiers::NONE);
        t.steps(2);
        to[1] - from[1]
    };
    let (usual, fast, slow) = (go(0.0), go(200.0), go(-200.0));
    assert!(fast > usual * 2.0 && slow < usual * 0.5 && slow > 0.0, "{slow} {usual} {fast}");
}

#[test]
fn right_click_still_opens_the_menu_and_alt_orbits() {
    let (mut t, p) = modern();
    t.click(p, PointerButton::Secondary, 1);
    assert!(t.h.query_by_label_contains("Показать всё скрытое").is_some());
    t.key(Modifiers::NONE, K::Escape);
    t.steps(3);
    // Облёт выбранного: расстояние до него не меняется.
    let c = t.crates()[0];
    t.ed().world.picked = vec![c];
    let at = t.pos(c);
    let far = |e: [f32; 3]| (0..3).map(|i| (e[i] - at[i]).powi(2)).sum::<f32>().sqrt();
    let was = eye(&mut t);
    t.h.event(egui::Event::PointerMoved(p));
    t.h.event(egui::Event::ModifiersChanged(Modifiers::ALT));
    t.steps(1);
    t.button(p, PointerButton::Primary, true, Modifiers::ALT);
    for i in 1..=6 { t.h.event(egui::Event::PointerMoved(p + vec2(i as f32 * 25.0, i as f32 * 6.0))); t.steps(1); }
    t.button(p + vec2(150.0, 36.0), PointerButton::Primary, false, Modifiers::ALT);
    t.h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    t.steps(2);
    let now = eye(&mut t);
    assert!((far(now) - far(was)).abs() < 1.0 && (now[0] - was[0]).abs() > 50.0, "{was:?} → {now:?}");
    assert_eq!((t.ed().world.picked.clone(), t.pos(c)), (vec![c], at), "облёт ничего не выбирает и не двигает");
}

#[test]
fn modern_keys_choose_gizmos_and_find_the_selection() {
    let (mut t, p) = modern();
    t.h.event(egui::Event::PointerMoved(p));
    for (k, g) in [(K::W, fk_app::Gizmo::Move), (K::E, fk_app::Gizmo::Turn), (K::R, fk_app::Gizmo::Scale)] {
        t.key(Modifiers::NONE, k);
        assert_eq!(t.ed().world.gizmo, g);
    }
    let c = t.crates()[1];
    t.ed().world.picked = vec![c];
    let at = t.pos(c);
    t.key(Modifiers::NONE, K::F);
    let to = t.ed().world.cam.unwrap().target;
    assert!((0..3).all(|i| (to[i] - at[i]).abs() < 2.0), "{to:?} вместо {at:?}");
    assert_eq!(t.pos(c), at, "F ничего не роняет");
}

#[test]
fn the_first_question_is_asked_once_and_kept() {
    let mut t = T::opened();
    t.ed().world.handling = Default::default();
    t.steps(3);
    t.h.get_by_label("Как в Creation Kit").click();
    t.steps(3);
    let h = t.ed().world.handling.clone();
    assert!(h.asked && !h.modern() && t.h.query_by_label("Как управлять камерой?").is_none());
    // В настройках то же самое и остальные числа.
    t.h.get_by_label("Правка").click();
    t.steps(2);
    t.h.get_by_label_contains("Настройки").click();
    t.steps(3);
    t.h.get_by_label("Современная").click();
    t.steps(3);
    assert!(t.ed().world.handling.modern());
    assert!(t.h.query_all_by_label("Скорость полёта").count() > 0 && t.h.query_by_label("Вертикаль наоборот").is_some());
}

#[test]
fn hiding_the_window_in_flight_gives_the_keys_back() {
    let (mut t, p) = modern();
    t.h.event(egui::Event::PointerMoved(p));
    t.steps(1);
    t.button(p, PointerButton::Secondary, true, Modifiers::NONE);
    t.h.key_down(K::W);
    t.steps(3);
    t.h.key_up(K::W);
    // Пока камера летит, справка по F1 не открывается; без картинки мира клавиши снова у программы.
    t.key(Modifiers::NONE, K::F1);
    assert_eq!(t.h.query_all_by_label("Как это работает").count(), 0);
    t.ed().world.area = None;
    t.steps(4);
    t.key(Modifiers::NONE, K::F1);
    assert!(t.h.query_all_by_label("Как это работает").count() > 0, "клавиши остались у камеры");
}

/// «Действия над выбранными»: клавиша, выбор действия, цель щелчком в окне, одна отмена на всех.
#[test]
fn a_batch_action_reaches_all_selected() {
    use fk_app::deeds::Deed;
    use fk_core::batch::{Mark, Slot};
    let mut t = T::opened();
    let v = t.crates();
    let (trigger, room) = (t.ed().s.resolve("BareTrigger").unwrap(), t.room);
    let post = t.ed().s.place(trigger, Site::Cell(room), Spot { pos: [0.0, 150.0, 0.0], ..Default::default() }).unwrap();
    t.sync();
    let c = t.canvas().center();
    t.h.event(egui::Event::PointerMoved(c));
    t.ed().world.picked = vec![v[0], v[1], post];
    t.steps(2);
    t.key(Modifiers::NONE, K::Minus);
    assert!(t.h.query_by_label("Выбрано объектов: 3").is_some());
    // Пока цели нет, выполнять нечего.
    assert_eq!(t.ed().deeds.as_ref().unwrap().batch(false), None);
    t.h.get_by_label("Последний выбранный").click();
    t.steps(2);
    let was = t.ed().s.revision;
    t.h.get_by_label("Выполнить").click();
    t.wait("действие", |t| t.ed().s.revision != was && !t.ed().busy());
    t.steps(2);
    let on = |t: &mut T, k| t.ed().s.placed(k).unwrap().enable.map(|e| e.0);
    assert_eq!((on(&mut t, v[0]), on(&mut t, v[1]), on(&mut t, post)), (Some(post), Some(post), None));
    assert!(t.ed().msg.as_ref().unwrap().0.contains("пропущено: 1"), "{:?}", t.ed().msg.as_ref().map(|m| &m.0));
    t.ed().s.undo();
    assert_eq!((on(&mut t, v[0]), on(&mut t, v[1])), (None, None));

    // Цель указывается щелчком в окне мира.
    t.sync();
    t.ed().deeds.as_mut().unwrap().to = None;
    t.steps(2);
    t.h.get_by_label("не выбран").click();
    t.steps(3);
    t.h.get_by_label("Указать в окне мира").click();
    t.steps(3);
    t.sync();
    let p = t.on([60.0, 0.0, 32.0]);
    t.click(p, PointerButton::Primary, 1);
    assert_eq!(t.ed().deeds.as_ref().unwrap().to, Some(v[1]));
    assert_eq!(t.ed().world.picked.len(), 3, "выбор не сбился");

    // У каждого действия окно рисуется, и у всех полей есть имена.
    for d in Deed::ALL {
        t.ed().deeds.as_mut().unwrap().what = d;
        t.steps(2);
    }
    t.ed().deeds.as_mut().unwrap().what = Deed::Mark(Mark::Off);
    t.steps(2);
    let was = t.ed().s.revision;
    t.h.get_by_label("Выполнить").click();
    t.wait("флаг", |t| t.ed().s.revision != was && !t.ed().busy());
    assert!([v[0], v[1], post].iter().all(|k| t.ed().s.placed(*k).unwrap().flags >> 11 & 1 == 1));
    // Запись вместо объекта берётся из списка подходящих.
    t.ed().deeds.as_mut().unwrap().what = Deed::Field(Slot::Owner);
    t.ed().deeds.as_mut().unwrap().to = None;
    t.steps(2);
    t.h.get_by_label("не выбран").click();
    t.steps(2);
    assert_eq!(t.ed().picker.as_ref().unwrap().sigs, vec![*b"NPC_", *b"FACT"]);
}

/// Поиск и замена во всей игре: список догоняет строку, щелчок открывает чужую ячейку, замена — одной отменой.
#[test]
fn objects_are_found_and_replaced_everywhere() {
    use fk_app::hunt::Scope;
    // «Найдено» есть и у таблицы записей, поэтому считаются строки списка.
    use egui_kittest::kittest::NodeT;
    let rows = |t: &T, q: &str| t.h.query_all_by_label_contains(q).filter(|n| n.accesskit_node().role() == egui::accesskit::Role::Button).count();
    let mut t = T::opened();
    let (other, c, gate) = (t.ed().s.resolve("OtherRoom").unwrap(), t.crate_, t.ed().s.resolve("Gate").unwrap());
    let far = t.ed().s.place(c, Site::Cell(other), Spot { pos: [5.0, 6.0, 7.0], ..Default::default() }).unwrap();
    let floor = t.ed().s.resolve("Floor").unwrap();
    t.sync();
    let p = t.canvas().center();
    t.click(p, PointerButton::Primary, 1);
    t.key(Modifiers::COMMAND, K::F);
    t.h.get_by_label("Найти объект").type_text("wood stat");
    t.steps(2);
    assert!(rows(&t, "WoodenCrate · ") == 2, "в открытой ячейке два ящика");
    t.ed().world.find.as_mut().unwrap().scope = Scope::Game;
    t.wait("поиск во всей игре", |t| rows(t, "WoodenCrate · ") == 3);
    let id = t.ed().s.form_id(far);
    t.h.get_by_label_contains(&format!("WoodenCrate · {id}")).click();
    t.wait("чужая ячейка", |t| t.ed().world.area == Some(fk_core::stage::Area::Inside(other)) && t.ed().world.stage.as_ref().is_some_and(|s| s.thing(far).is_some()));
    t.steps(3);
    t.ed().world.find.as_mut().unwrap().with = "Gate".into();
    t.steps(2);
    t.h.get_by_label("Заменить все").click();
    t.wait("замена", |t| t.ed().s.placed(far).unwrap().base == Some(gate) && !t.ed().busy());
    assert_eq!(t.crates().len(), 0);
    t.wait("список обновился", |t| rows(t, "WoodenCrate · ") == 0);
    t.ed().s.undo();
    assert_eq!((t.crates().len(), t.ed().s.placed(far).unwrap().base), (2, Some(c)));
    // Повторное открытие спрашивает уже новую строку; по FormID находится одно место.
    t.ed().world.find.as_mut().unwrap().what = id.clone();
    t.wait("поиск по номеру", |t| rows(t, "WoodenCrate · ") == 1 && rows(t, "OtherRoom") == 1);
    assert!(t.ed().s.hunt("floor", None).iter().all(|f| f.base == Some(floor)));
}

/// Мышь выбирает только разрешённые виды объектов.
#[test]
fn the_mouse_skips_what_is_switched_off() {
    let mut t = T::opened();
    let v = t.crates();
    let p = t.on([60.0, 0.0, 32.0]);
    t.click(p, PointerButton::Primary, 1);
    assert_eq!(t.ed().world.picked, [v[1]]);
    t.h.get_by_label("Выбирать").click();
    t.steps(3);
    t.h.get_by_label("Только: Двери").click();
    t.steps(2);
    t.key(Modifiers::NONE, K::Escape);
    t.steps(2);
    t.ed().world.picked.clear();
    t.click(p, PointerButton::Primary, 1);
    assert!(t.ed().world.picked.is_empty(), "статика не выбирается");
    let prefs = t.ed().world.prefs();
    assert_eq!(prefs.passed, !(1 << fk_core::stage::Class::Door as u32), "настройка запоминается");
    t.ed().world.passed = 0;
    t.click(p, PointerButton::Primary, 1);
    assert_eq!(t.ed().world.picked, [v[1]]);
}

/// Клавиша меняется нажатием, старая перестаёт работать, занятая отбирается с предупреждением.
#[test]
fn keys_are_changed_by_pressing_them() {
    use fk_app::keys::Cmd;
    let mut t = T::opened();
    let p = t.canvas().center();
    t.h.event(egui::Event::PointerMoved(p));
    t.key(Modifiers::NONE, K::Q);
    assert!(t.ed().world.grid_on);
    t.ed().keymap.open = true;
    t.steps(3);
    t.h.get_by_label("Найти команду").focus();
    t.steps(1);
    t.h.get_by_label("Найти команду").type_text("шаг по сетке");
    t.steps(2);
    t.h.get_by_label("Клавиша: Шаг по сетке").click();
    t.steps(2);
    assert_eq!(t.ed().keymap.wait, Some(Cmd::Grid));
    t.key(Modifiers::NONE, K::Enter);
    assert_eq!(t.ed().keymap.wait, Some(Cmd::Grid), "Enter занят программой");
    t.key(Modifiers::NONE, K::G);
    assert_eq!(t.ed().keymap.wait, None);
    assert!(t.h.query_by_label_contains("Осталось без клавиши: Свои оси объекта").is_some());
    t.ed().keymap.open = false;
    t.steps(2);
    t.h.event(egui::Event::PointerMoved(p));
    let local = t.ed().world.local;
    t.key(Modifiers::NONE, K::Q);
    assert!(t.ed().world.grid_on, "старая клавиша больше не действует");
    t.key(Modifiers::NONE, K::G);
    assert!(!t.ed().world.grid_on && t.ed().world.local == local);
    let file = std::fs::read_to_string(fk_core::env::config_dir().join("keys.ron")).unwrap();
    assert!(file.contains("\"Grid\": \"G\"") && file.contains("\"LocalAxes\": \"\""), "{file}");
    // В навмеше Ctrl+1 связывает края, а не открывает таблицу.
    t.key(Modifiers::COMMAND, K::E);
    let was = t.ed().msg.as_ref().map(|m| m.0.clone());
    t.key(Modifiers::COMMAND, K::Num1);
    assert!(t.h.query_by_role_and_label(egui::Role::Image, "Окно мира").is_some(), "окно мира осталось на экране");
    assert_ne!(t.ed().msg.as_ref().map(|m| m.0.clone()), was, "навмеш ответил");
}

/// Слой прячет и запирает сразу все свои объекты, помнится между запусками и собирает новое.
#[test]
fn layers_hide_lock_and_are_remembered() {
    let mut t = T::opened();
    let v = t.crates();
    let p = t.on([60.0, 0.0, 32.0]);
    t.h.get_by_label("Слои").click();
    t.steps(2);
    t.h.get_by_label("Новый слой").click();
    t.steps(2);
    t.ed().world.picked = vec![v[1]];
    t.steps(2);
    t.h.get_by_label("Выбранное — в слой «Слой 1»").click();
    t.steps(2);
    assert_eq!((t.ed().world.layers.of(v[1]), t.ed().world.layers.of(v[0])), (Some(0), None));
    let thing = |t: &mut T, k| t.ed().world.stage.as_ref().unwrap().thing(k).unwrap().clone();
    t.h.get_by_label("Виден: Слой 1").click();
    t.steps(2);
    let (a, b) = (thing(&mut t, v[0]), thing(&mut t, v[1]));
    assert!(t.ed().world.shown(&a) && !t.ed().world.shown(&b) && t.ed().world.picked.is_empty(), "спрятанное не остаётся выбранным");
    t.drawn("слой спрятан на картинке", |x| x.hidden.contains(&v[1]) && !x.hidden.contains(&v[0]));
    t.h.get_by_label("Виден: Слой 1").click();
    t.h.get_by_label("Заперт: Слой 1").click();
    t.steps(2);
    t.click(p, PointerButton::Primary, 1);
    assert!(!t.ed().world.picked.contains(&v[1]), "запертое мышь не выбирает, а то, что за ним, — да");
    // Рамка тоже проходит мимо запертого.
    let c = t.canvas();
    t.drag(c.left_top() + vec2(5.0, 5.0), c.right_bottom() - vec2(5.0, 5.0), PointerButton::Primary, None);
    assert!(t.ed().world.picked.contains(&v[0]) && !t.ed().world.picked.contains(&v[1]));
    // Новое — в отмеченный слой.
    t.h.get_by_label("Новое — в слой «Слой 1»").click();
    t.steps(2);
    t.ed().world.picked = vec![v[0]];
    t.h.event(egui::Event::PointerMoved(c.center()));
    t.key(Modifiers::COMMAND, K::D);
    let new = t.ed().world.picked[0];
    assert!(new != v[0] && t.ed().world.layers.of(new) == Some(0));
    let back = fk_app::layers::Layers::load(&fk_core::env::config_dir(), &t.ed().s);
    assert_eq!((back.list.clone(), back.members(0), back.current), (t.ed().world.layers.list.clone(), t.ed().world.layers.members(0), Some(0)));
    t.h.get_by_label("Убрать слой «Слой 1»").click();
    t.steps(2);
    assert!(t.ed().world.layers.list.is_empty() && t.ed().world.layers.of(v[1]).is_none() && t.count() == 4, "объекты остались");
}

/// Два ящика становятся одной моделью и одним объектом, а потом снова двумя на тех же местах.
#[test]
fn statics_are_merged_and_taken_apart() {
    use fk_core::tree::{find, Val};
    let mut t = T::opened();
    let meshes = t._dir.path().join("meshes");
    std::fs::create_dir_all(&meshes).unwrap();
    std::fs::write(meshes.join("WoodenCrate.nif"), head::slab()).unwrap();
    let v = t.crates();
    t.ed().s.move_to(&[(v[1], Spot { pos: [60.0, 40.0, 26.0], rot: [0.0, 0.0, 0.5], scale: 1.0 })]).unwrap();
    let floor = t.ed().world.stage.as_ref().unwrap().things.iter().find(|x| x.look.name == "Floor").unwrap().at.key;
    let spots = |t: &mut T| { let v = t.crates(); v.iter().map(|k| t.ed().s.placed(*k).unwrap().spot).collect::<Vec<_>>() };
    let was = spots(&mut t);
    t.sync();
    // У пола модели нет: он останется на месте, и об этом сказано.
    t.ed().world.picked = vec![v[0], v[1], floor];
    let c = t.canvas().center();
    t.click(c + vec2(0.0, 200.0), PointerButton::Secondary, 1);
    t.ed().world.picked = vec![v[0], v[1], floor];
    t.steps(2);
    t.h.get_by_label_contains("Собрать в одну статику…").click();
    t.wait("модели прочитаны", |t| t.ed().pile.as_ref().is_some_and(|p| p.got.is_some()));
    t.steps(1);
    assert!(t.h.query_by_label("Подходит объектов: 2").is_some() && t.h.query_by_label_contains("Не подходит: 1").is_some());
    t.ed().pile.as_mut().unwrap().name = "TwoCrates".into();
    t.steps(1);
    t.h.get_by_label("Собрать модель").click();
    t.wait("собрано", |t| t.ed().s.resolve("TwoCrates").is_ok() && !t.ed().busy());
    let base = t.ed().s.resolve("TwoCrates").unwrap();
    assert_eq!((t.crates().len(), t.count()), (0, 2), "пол и сборка");
    let one = t.ed().world.picked[0];
    let p = t.ed().s.placed(one).unwrap();
    assert_eq!((p.base, p.spot.pos), (Some(base), [0.0, 20.0, 16.0]));
    let d = t.ed().s.decode_winner(base).unwrap().1;
    let int = |n: &str| match find(&d.nodes, n).unwrap().val() { Some(Val::Int(i)) => *i, x => panic!("{x:?}") };
    let Some(Val::Str(model)) = find(&d.nodes, "Model").unwrap().val() else { panic!() };
    assert_eq!(model, "scol\\Ui.esp\\TwoCrates.nif");
    // Квадрат 100 на 100 на высоте 10: у первого ящика от −60, у второго он повёрнут.
    assert!(int("Bounds.X1") <= -60 && int("Bounds.X2") >= 60 && int("Bounds.Z1") == 10 && int("Bounds.Z2") == 20, "{:?}", ["X1", "X2", "Z1", "Z2"].map(|n| int(&format!("Bounds.{n}"))));
    assert!(meshes.join("scol").join("Ui.esp").join("TwoCrates.nif").is_file());
    // Отмена возвращает ящики, повтор — сборку.
    t.ed().s.undo();
    assert_eq!(spots(&mut t), was);
    t.ed().s.redo();
    assert_eq!(t.crates().len(), 0);
    // Сборку повернули и сдвинули: части встают с учётом этого.
    t.ed().s.move_to(&[(one, Spot { pos: [100.0, 20.0, 16.0], ..Default::default() })]).unwrap();
    t.sync();
    t.click(c + vec2(0.0, 200.0), PointerButton::Secondary, 1);
    t.ed().world.picked = vec![one];
    t.steps(2);
    t.h.get_by_label_contains("Разобрать на части").click();
    t.wait("разобрано", |t| t.crates().len() == 2 && !t.ed().busy());
    for (a, b) in spots(&mut t).iter().zip(&was) {
        assert!((0..3).all(|i| (a.pos[i] - b.pos[i] - [100.0, 0.0, 0.0][i]).abs() < 0.01 && (a.rot[i] - b.rot[i]).abs() < 1e-4), "{a:?} вместо {b:?}");
    }
    assert!(t.ed().s.placed(one).is_none() && t.ed().s.exists(base), "статика осталась для других мест");
}

/// Проверка запускается из меню, таблица сортируется и ищет, строка ведёт к объекту.
#[test]
fn checks_run_from_the_menu_and_lead_to_the_place() {
    use fk_app::checks::Check;
    let mut t = T::opened();
    t.ed().start_check(Check::Missing);
    t.wait("отчёт", |t| t.ed().checks.got.is_some());
    t.steps(2);
    let r = t.ed().checks.got.clone().unwrap();
    assert!(r.lines.len() == 3 && r.lines.iter().any(|l| l.cells[0] == "meshes\\woodencrate.nif"), "{r:?}");
    assert!(t.h.query_by_label("Строк: 3").is_some());
    // Двойник: копия на том же месте.
    let (v, room, c) = (t.crates(), t.room, t.crate_);
    let at = t.ed().s.placed(v[0]).unwrap().spot;
    let twin = t.ed().s.place(c, Site::Cell(room), at).unwrap();
    for c in Check::ALL {
        t.ed().start_check(c);
        t.wait("отчёт", |t| !t.ed().checks.busy());
        t.steps(2);
        assert!(t.ed().checks.got.is_some(), "{c:?}: {:?}", t.ed().msg.as_ref().map(|m| &m.0));
    }
    t.ed().start_check(Check::Cells);
    t.wait("двойник найден", |t| t.ed().checks.got.is_some());
    t.steps(2);
    assert_eq!(t.ed().checks.got.as_ref().unwrap().lines.iter().map(|l| l.key).collect::<Vec<_>>(), [Some(twin)]);
    let p = t.h.query_all_by_label_contains("двойник объекта").next().unwrap().rect().center();
    t.click(p, PointerButton::Primary, 1);
    t.steps(3);
    t.wait("объект выбран", |t| t.ed().world.picked == [twin]);
}

/// Две плиты сходятся под углом: у каждой появляется своя модель без шва, а прежняя запись и файл не меняются.
#[test]
fn a_seam_between_statics_is_smoothed() {
    let mut t = T::opened();
    let meshes = t._dir.path().join("meshes");
    std::fs::create_dir_all(&meshes).unwrap();
    std::fs::write(meshes.join("WoodenCrate.nif"), head::slab()).unwrap();
    let v = t.crates();
    let old = t.crate_;
    let a = 0.6f32;
    // Верх плиты на высоте 10; вторая повёрнута вокруг общего края.
    let turned = Spot { pos: [40.0 - a.sin() * 10.0, 0.0, 26.0 - a.cos() * 10.0], rot: [0.0, a, 0.0], scale: 1.0 };
    let m = fk_core::place::matrix(turned.rot);
    let edge: [f32; 3] = std::array::from_fn(|i| turned.pos[i] + m[i][2] * 10.0);
    let turned = if (edge[0] - 40.0).abs() < 0.01 { turned } else { Spot { pos: [40.0 + a.sin() * 10.0, 0.0, 26.0 - a.cos() * 10.0], ..turned } };
    t.ed().s.move_to(&[(v[1], turned)]).unwrap();
    t.sync();
    let menu = |t: &mut T, v: &[Key]| {
        let c = t.canvas().center() + vec2(0.0, 200.0);
        t.ed().world.picked = v.to_vec();
        t.click(c, PointerButton::Secondary, 1);
        t.ed().world.picked = v.to_vec();
        t.steps(2);
        t.h.get_by_label_contains("Сгладить стык моделей").click();
        t.steps(2);
        t.wait("сглажено", |t| !t.ed().busy());
    };
    menu(&mut t, &v);
    let path = |t: &mut T, k: Key| { let b = t.ed().s.placed(k).unwrap().base.unwrap(); (b, t.ed().s.look(b).path) };
    let (x, y) = (path(&mut t, v[0]), path(&mut t, v[1]));
    let said = t.ed().msg.as_ref().map(|m| m.0.clone()).unwrap_or_default();
    assert_eq!((x.1.as_str(), y.1.as_str()), ("seams\\Ui.esp\\woodencrate.nif", "seams\\Ui.esp\\woodencrate_2.nif"), "{said}");
    assert!(said.contains("общих точек 2, новых моделей 2") && x.0 != y.0 && x.0 != old, "{said}");
    let file = |n: &str| std::fs::read(meshes.join("seams").join("Ui.esp").join(n)).unwrap();
    assert!(file("woodencrate.nif") != file("woodencrate_2.nif") && std::fs::read(meshes.join("WoodenCrate.nif")).unwrap() == head::slab());
    // Второй раз делать нечего, и об этом сказано; новых файлов нет.
    t.sync();
    menu(&mut t, &v);
    assert!(t.ed().msg.as_ref().is_some_and(|m| m.0.contains("и так ровный")), "{:?}", t.ed().msg.as_ref().map(|m| &m.0));
    assert_eq!(std::fs::read_dir(meshes.join("seams").join("Ui.esp")).unwrap().count(), 2);
    t.ed().s.undo();
    assert_eq!(path(&mut t, v[0]).0, old);
}

/// Снаружи можно оставить одну ячейку, число соседних задаётся, а обновление сцены по желанию не открывает спрятанное.
#[test]
fn one_cell_and_the_new_settings_work() {
    use fk_core::stage::Area;
    let mut t = T::new();
    let w = t.ed().s.create_world("MyIsland").unwrap();
    for x in -3..=3 { t.ed().s.create_land(w, (x, 0)).unwrap(); }
    let c = t.crate_;
    let far = t.ed().s.place(c, Site::World(w), Spot { pos: [5000.0, 100.0, 0.0], ..Default::default() }).unwrap();
    t.ed().s.seal();
    t.ed().world.open(Area::Outside(w, (0, 0)), None);
    let cells = |t: &mut T, n: usize| t.wait("столько ячеек", |t| t.ed().world.stage.as_ref().is_some_and(|s| s.cells.len() == n) && t.ed().world.image.is_some());
    cells(&mut t, 5);
    t.ed().world.alone = true;
    cells(&mut t, 1);
    assert!(t.ed().world.stage.as_ref().unwrap().thing(far).is_none());
    t.ed().world.alone = false;
    t.ed().world.handling.near = 3;
    cells(&mut t, 7);

    t.ed().world.hidden = Arc::new([far].into_iter().collect());
    let p = t.canvas().center();
    t.h.event(egui::Event::PointerMoved(p));
    t.ed().general.unhide = false;
    t.key(Modifiers::NONE, K::F5);
    assert!(t.ed().world.hidden.contains(&far));
    t.ed().general.unhide = true;
    t.key(Modifiers::NONE, K::F5);
    assert!(t.ed().world.hidden.is_empty());

    // Виды помнятся между запусками.
    t.ed().world.alone = true;
    let p = t.ed().world.prefs();
    t.ed().world.alone = false;
    t.ed().world.set_prefs(&p);
    assert!(t.ed().world.alone);
    t.ed().world.alone = false;

    // Список ячеек идёт за камерой, если об этом просили.
    let next = t.ed().s.grid_cell(w, (1, 0));
    t.ed().general.follow = true;
    t.ed().world.cam.as_mut().unwrap().target = [6000.0, 100.0, 0.0];
    t.wait("ячейка в списке", |t| t.ed().cells_view.cell == next && t.ed().cells_view.world == Some(w));

    t.ed().options = true;
    t.steps(3);
    for (page, names) in [("Окно мира", &["Размер ручек", "Ячеек вокруг камеры", "Список ячеек идёт за камерой"][..]), ("Программа", &["Цвет букв", "Цвет фона", "Копия на случай сбоя: раз в"]), ("Камера", &["Скорость приближения", "Скорость сдвига"])] {
        let tab = t.h.query_all_by_label(page).last().unwrap().rect().center();
        t.click(tab, PointerButton::Primary, 1);
        t.steps(2);
        for name in names { assert!(t.h.query_all_by_label(name).count() > 0, "{page}: {name}"); }
    }
}

/// Карта высот: шум, кисть, файл туда и обратно, запись одной отменой.
#[test]
fn a_heightmap_is_drawn_and_written() {
    use fk_app::relief::Hand;
    use fk_core::relief::DOTS;
    let mut t = T::new();
    let w = t.ed().s.create_world("MyIsland").unwrap();
    t.ed().s.seal();
    // «Мир» есть и в панели ячеек: меню стоит выше.
    let menu = t.h.query_all_by_label("Мир").map(|n| n.rect().center()).min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    t.click(menu, PointerButton::Primary, 1);
    t.steps(2);
    t.h.get_by_label_contains("Карта высот…").click();
    t.steps(2);
    t.ed().relief_world(w);
    t.wait("карта прочитана", |t| t.ed().maps.map.is_some() && !t.ed().maps.busy());
    // У пустого мира — 16 на 16 ячеек вокруг начала.
    assert_eq!(t.ed().maps.edge, [-8, -8, 7, 7]);
    t.ed().maps.edge = [0, 0, 3, 2];
    t.steps(2);
    t.h.get_by_label("Прочитать").click();
    t.wait("другой прямоугольник", |t| !t.ed().maps.busy() && t.ed().maps.map.as_ref().is_some_and(|m| m.wide == 129));
    t.steps(2);
    let bare = t.ed().s.bare_height(w);
    // Мазок в середине карты поднимает землю под кистью, и только там.
    t.ed().maps.radius = 1500.0;
    let c = t.h.get_by_role_and_label(egui::Role::Image, "Карта мира").rect().center();
    t.drag(c, c + vec2(4.0, 0.0), PointerButton::Primary, None);
    t.steps(2);
    let at = |t: &mut T, x: usize, y: usize| t.ed().maps.map.as_ref().unwrap().at(x, y);
    let top = at(&mut t, 64, 48);
    assert!(top > bare + 20.0 && at(&mut t, 20, 20) == bare, "{top}");
    let n = t.ed().maps.changed();
    assert!((1..=4).contains(&n), "{n}");
    // Отмена и повтор на самой карте.
    t.h.get_by_label("↶").click();
    t.steps(2);
    assert_eq!((at(&mut t, 64, 48), t.ed().maps.changed()), (bare, 0));
    t.h.get_by_label("↷").click();
    t.steps(2);
    assert_eq!(at(&mut t, 64, 48), top);
    // Ctrl+Z над картой отменяет мазок, а не правку плагина.
    t.h.event(egui::Event::PointerMoved(c));
    t.steps(2);
    let steps = t.ed().s.history().count();
    t.key(Modifiers::COMMAND, K::Z);
    assert_eq!((at(&mut t, 64, 48), t.ed().s.history().count()), (bare, steps));
    t.key(Modifiers::COMMAND, K::Y);
    assert_eq!(at(&mut t, 64, 48), top);
    // Выделенный участок ограничивает команды.
    t.ed().maps.hand = Hand::Select;
    t.steps(2);
    t.drag(c - vec2(60.0, 40.0), c + vec2(60.0, 40.0), PointerButton::Primary, None);
    let a = t.ed().maps.picked.unwrap();
    assert!(a.x.0 > 0 && a.x.1 < 129 && a.y.0 > 0 && a.y.1 < 97, "{a:?}");
    t.ed().maps.noise.size = 6000.0;
    t.ed().relief_noise(true);
    t.wait("шум", |t| !t.ed().maps.busy());
    assert!(at(&mut t, 2, 2) == bare && at(&mut t, a.x.0 + 3, a.y.0 + 3) != bare);
    t.ed().relief_erode();
    t.wait("размыв", |t| !t.ed().maps.busy());
    // Файл туда и обратно.
    let p = t._dir.path().join("island.png");
    t.ed().save_chart(&p);
    assert!(p.with_file_name("island.png.txt").is_file() && t.ed().maps.said.as_ref().is_some_and(|s| !s.1));
    let was = t.ed().maps.map.clone().unwrap();
    t.ed().maps.picked = None;
    t.ed().relief_noise(false);
    t.wait("шум поверх", |t| !t.ed().maps.busy());
    t.ed().load_chart(&p);
    t.steps(3);
    t.h.get_by_label("Взять эти высоты").click();
    t.steps(1);
    t.wait("высоты из файла", |t| !t.ed().maps.busy());
    let now = t.ed().maps.map.clone().unwrap();
    assert!(now.h.iter().zip(&was.h).all(|(a, b)| (a - b).abs() < 0.5));
    // Запись в плагин — одна отмена; чего карта не меняла, то тоже создаётся: файл пришёл целиком.
    let steps = t.ed().s.history().count();
    t.h.get_by_label("Записать в плагин").click();
    t.wait("записано", |t| !t.ed().busy() && t.ed().s.world_block(w).is_some());
    t.wait("перечитано", |t| !t.ed().maps.busy());
    assert_eq!((t.ed().s.history().count(), t.ed().s.map().world(w).unwrap().grid.len()), (steps + 1, 12));
    assert_eq!(t.ed().maps.changed(), 0);
    let b = t.ed().maps.block();
    let read = t.ed().s.relief(w, &b).unwrap();
    let k = (a.y.0 + 3) * (4 * DOTS as usize + 1) + a.x.0 + 3;
    assert!((read.h[k] - now.h[k]).abs() <= 4.0);
    t.ed().s.undo();
    assert!(t.ed().s.world_block(w).is_none());
}

/// Навмеш всего мира из окна «Большой мир», проверка связей, пробы поведения и перенос ячеек.
#[test]
fn a_whole_world_is_navmeshed_probed_and_moved() {
    use fk_app::wide::{Page, Span};
    use fk_core::navtest::Trial;
    use fk_core::relief::{Lay, Relief};
    use fk_core::shift::Block;
    use fk_core::stage::Area;
    let mut t = T::new();
    let w = t.ed().s.create_world("MyIsland").unwrap();
    let mut m = Relief::flat(Block::new((0, 0), (1, 1)), 800.0);
    m.h[0] = 808.0;
    t.ed().s.lay_relief(w, &m, None, Lay { all: true, ..Default::default() }).unwrap();
    t.ed().s.seal();
    t.ed().open_wide(Page::Navs);
    t.ed().wide_world(w);
    t.steps(3);
    assert_eq!((t.ed().wide.edge, t.ed().wide_cells().len()), ([0, 0, 1, 1], 4));
    t.ed().wide.span = Span::World;
    t.steps(2);
    t.h.get_by_label("Построить навмеш").click();
    t.steps(1);
    let done = |t: &mut T, what: &str| t.wait(what, |t| t.ed().wide.said.is_some() && !t.ed().busy());
    done(&mut t, "навмеш мира");
    let said = t.ed().wide.said.clone().unwrap();
    assert!(!said.1 && said.0.contains("в ячейках: 4"), "{said:?}");
    let cells: Vec<Key> = t.ed().wide_cells().iter().map(|c| c.1).collect();
    assert!(cells.iter().all(|c| !t.ed().s.navs_in(*c).is_empty() && !t.ed().s.loose(*c).any()));
    // Второй раз строить нечего: заново строится только автоматическое, а «навмеша нет» — нигде.
    t.ed().wide.over = fk_app::wide::Over::Empty;
    t.ed().wide_grow();
    done(&mut t, "строить нечего");
    assert!(t.ed().wide.said.as_ref().unwrap().1);
    // Таблица несвязанного открывается в окне проверок.
    t.ed().wide_loose();
    t.wait("таблица", |t| !t.ed().checks.busy());
    t.steps(2);
    assert!(t.ed().checks.got.as_ref().unwrap().lines.is_empty() && t.h.query_by_label("Замечаний нет.").is_some());
    t.ed().checks.open = false;

    // Пробы: точки ставятся на выбранные треугольники.
    t.ed().wide.open = false;
    t.ed().world.open(Area::Outside(w, (0, 0)), None);
    t.wait("сцена", |t| t.ed().world.stage.as_ref().is_some_and(|s| s.cells.len() == 4) && t.ed().world.image.is_some());
    let p = t.canvas().center();
    t.h.event(egui::Event::PointerMoved(p));
    t.key(Modifiers::COMMAND, K::E);
    t.wait("навмеш в окне", |t| !t.ed().world.nav.nets.is_empty());
    let far = |t: &mut T, x: f32, y: f32| { let s = t.ed().s.stop_at(cells[0], [x, y, 800.0]).unwrap(); (s.nav, s.tri) };
    for (p, start) in [([300.0, 300.0], true), ([3000.0, 3000.0], false)] {
        let f = far(&mut t, p[0], p[1]);
        t.ed().world.nav.faces = [f].into_iter().collect();
        t.ed().nav_end(start).unwrap();
        t.wait("путь", |t| !t.ed().world.nav.calc.busy());
    }
    assert!(t.ed().world.nav.calc.path.as_ref().is_some_and(|p| p.whole && !p.looked.is_empty()));
    t.ed().nav_test(Trial::Straight).unwrap();
    t.wait("по прямой", |t| t.ed().world.nav.calc.found.is_some());
    t.steps(2);
    assert!(t.ed().world.nav.calc.found.as_ref().unwrap().good && t.h.query_by_label_contains("Пройдёт по прямой").is_some());
    t.ed().nav_test(Trial::Flee).unwrap();
    t.wait("бегство", |t| t.ed().world.nav.calc.found.as_ref().is_some_and(|f| f.path.is_some()));
    // Что видно, решают столкновения сцены: их читает поток окна мира.
    t.ed().nav_test(Trial::Sight).unwrap();
    t.wait("видимость", |t| t.ed().world.nav.calc.found.as_ref().is_some_and(|f| !f.faces.is_empty()));
    assert!(t.ed().world.nav.calc.found.as_ref().unwrap().faces.iter().all(|f| f.1), "на ровной земле видно всё");

    // Перенос всего мира на две ячейки к северу и наибольшие высоты.
    t.ed().open_wide(Page::Cells);
    t.ed().wide.by = [0, 2];
    t.steps(3);
    t.h.get_by_label("Перенести ячейки").click();
    t.steps(1);
    done(&mut t, "перенос");
    assert!(t.ed().wide.said.as_ref().unwrap().0.contains("Перенесено ячеек: 4"), "{:?}", t.ed().wide.said);
    assert_eq!(t.ed().s.world_block(w), Some(Block::new((0, 2), (1, 3))));
    t.ed().wide.span = Span::Mine;
    t.ed().wide_tops(false);
    done(&mut t, "высоты");
    let c = t.ed().s.grid_cell(w, (0, 2)).unwrap();
    assert!(t.ed().s.tops_field(c).is_some() && t.ed().s.tops_sheet(w).is_some());
    // Видимость: на ровной земле закрытых плиток нет.
    t.ed().open_wide(Page::Far);
    t.steps(3);
    t.h.get_by_label("Посчитать видимость").click();
    t.steps(1);
    done(&mut t, "видимость");
    let said = t.ed().wide.said.clone().unwrap();
    assert!(!said.1 && said.0.contains("у ячеек: 4") && t.ed().s.sight(c).is_some(), "{said:?}");
    // Карты ячеек: по картинке на каждую, камера прямо над ячейкой, служебных объектов нет.
    let seen: Arc<Mutex<Vec<View>>> = Default::default();
    let v = seen.clone();
    t.ed().wide.painter = Some(Box::new(move |shapes| Ok(Box::new(Fake { shapes, stage: None, seen: v }))));
    let dir = t.ed().data().join("maps");
    (t.ed().wide.page, t.ed().wide.side) = (Page::Plates, 64);
    t.ed().wide_shoot(dir.clone());
    t.wait("карты", |t| t.ed().wide.shots.is_none() && t.ed().wide.said.is_some());
    assert!(t.ed().wide.said.as_ref().unwrap().0.contains("картинок 4"), "{:?}", t.ed().wide.said);
    let mut files: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().file_name().to_string_lossy().to_string()).collect();
    files.sort();
    assert_eq!(files, ["MyIsland.0.2.png", "MyIsland.0.3.png", "MyIsland.1.2.png", "MyIsland.1.3.png"]);
    let v = seen.lock().unwrap();
    assert!(v.iter().all(|v| v.size == (64, 64) && v.even && !v.sight.sky && v.classes >> fk_core::stage::Class::Trigger as u32 & 1 == 0) && v[0].cam.target[..2] == [2048.0, 2.5 * 4096.0], "{:?}", v[0].cam);
}

/// Навмеш вокруг одного предмета запоминается и встаёт под другой такой же.
#[test]
fn a_navmesh_sample_goes_under_every_such_object() {
    use fk_core::nav::{flag, Draft, Home};
    use fk_core::place::Site;
    use fk_core::stage::Area;
    use fk_core::world::Spot;
    let mut t = T::new();
    let (cell, nav, one, two) = {
        let s = &mut t.ed().s;
        let stat = s.create(*b"STAT", "MyRamp").unwrap();
        let cell = s.create_cell("RampRoom").unwrap();
        let mut d = Draft::new(Home::Cell(None));
        for y in 0..=8 { for x in 0..=8 { d.add_vertex([x as f32 * 128.0, y as f32 * 128.0, 0.0]).unwrap(); } }
        for y in 0..8u16 { for x in 0..8u16 { let v = |x: u16, y: u16| y * 9 + x; d.add_face([v(x, y), v(x + 1, y), v(x + 1, y + 1)]).unwrap(); d.add_face([v(x, y), v(x + 1, y + 1), v(x, y + 1)]).unwrap(); } }
        let at = |x: f32, y: f32| Spot { pos: [x, y, 0.0], ..Default::default() };
        let one = s.place(stat, Site::Cell(cell), at(256.0, 256.0)).unwrap();
        let two = s.place(stat, Site::Cell(cell), at(768.0, 700.0)).unwrap();
        // Образец — квадрат 128×128 к северо-востоку от предмета.
        let nav = s.create_nav(Site::Cell(cell), &d).unwrap();
        (cell, nav, one, two)
    };
    t.ed().world.open(Area::Inside(cell), None);
    t.wait("сцена", |t| t.ed().world.stage.is_some());
    let p = t.canvas().center();
    t.h.event(egui::Event::PointerMoved(p));
    t.key(Modifiers::COMMAND, K::E);
    t.wait("навмеш в окне", |t| !t.ed().world.nav.nets.is_empty());
    assert!(t.ed().nav_mold().is_err(), "предмет не выбран");
    let faces: Vec<usize> = { let d = t.ed().s.draft(nav).unwrap(); (0..d.faces.len()).filter(|f| { let m = d.middle(*f); (256.0..384.0).contains(&m[0]) && (256.0..384.0).contains(&m[1]) }).collect() };
    assert_eq!(faces.len(), 2);
    t.ed().s.edit_navs(&[nav], "флаг", |_, d| { d.set_flag(&faces, flag::PREFERRED, true); Ok(()) }).unwrap();
    t.ed().world.picked = vec![one];
    t.steps(2);
    t.ed().world.nav.faces = faces.iter().map(|f| (nav, *f)).collect();
    t.ed().nav_mold().unwrap();
    let liked = |t: &mut T| -> f32 { let d = t.ed().s.draft(nav).unwrap(); (0..d.faces.len()).filter(|f| d.faces[*f].flags & flag::PREFERRED != 0).map(|f| { let c = d.corners(f); fk_core::nav::turn(c[0], c[1], c[2]) / 2.0 }).sum() };
    let was = liked(&mut t);
    t.ed().world.picked = vec![two];
    t.ed().nav_press(true).unwrap();
    t.wait("образец поставлен", |t| !t.ed().world.nav.calc.busy());
    assert!((liked(&mut t) - was * 2.0).abs() < 4.0, "{} и {was}", liked(&mut t));
    let c = t.ed().s.draft(nav).unwrap().under([800.0, 740.0, 0.0]).unwrap();
    assert!(t.ed().s.draft(nav).unwrap().faces[c].flags & flag::PREFERRED != 0);
    // Без выбора — под всеми такими предметами; вырезание убирает навмеш у обоих.
    t.ed().world.picked.clear();
    t.ed().nav_press(false).unwrap();
    t.wait("вырезано", |t| !t.ed().world.nav.calc.busy());
    let d = t.ed().s.draft(nav).unwrap();
    assert!(d.under([800.0, 740.0, 0.0]).is_none() && d.under([300.0, 340.0, 0.0]).is_none() && d.under([600.0, 200.0, 0.0]).is_some());
    t.ed().s.undo().unwrap();
    assert!(t.ed().s.draft(nav).unwrap().under([800.0, 740.0, 0.0]).is_some(), "одна отмена возвращает оба места");
}

/// Кисть течения: мазок по воде поворачивает её, отмена возвращает, Ctrl+S записывает картинку, а прежняя уходит в копии.
#[test]
fn water_flow_is_painted_undone_and_saved() {
    use fk_app::Tool;
    use fk_core::relief::{Lay, Relief};
    use fk_core::shift::Block;
    use fk_core::stage::Area;
    use fk_model::flow::{path, Flow};
    let mut t = T::new();
    let w = t.ed().s.create_world("RiverLand").unwrap();
    let m = Relief::flat(Block::new((0, 0), (1, 0)), -200.0);
    t.ed().s.lay_relief(w, &m, None, Lay { create: true, all: true, ..Default::default() }).unwrap();
    // Готовая картинка соседней ячейки: течёт на север.
    let data = t.ed().data();
    let owner = t.ed().s.active_name().to_string();
    let file = |g: (i32, i32)| path(&owner, g).split('\\').fold(data.clone(), |p, x| p.join(x));
    std::fs::create_dir_all(file((1, 0)).parent().unwrap()).unwrap();
    std::fs::write(file((1, 0)), Flow(vec![[128, 255, 100, 200]; 64 * 64]).write()).unwrap();
    t.ed().world.open(Area::Outside(w, (0, 0)), None);
    t.wait("сцена", |t| t.ed().world.stage.as_ref().is_some_and(|s| s.cells.len() == 2) && t.ed().world.image.is_some());
    t.ed().world.tool = Tool::Land;
    t.steps(2);
    t.h.get_by_label("Течение").click();
    t.steps(3);
    t.wait("картинки", |t| !t.ed().world.flow.busy() && t.ed().world.flow.all.len() == 1);
    assert!(t.h.query_all_by_label("Скорость течения").count() == 2);
    assert_eq!(t.ed().world.flow.all[&(1, 0)].at(100.0, 100.0).0[1].round(), 1.0);
    // Мазок на восток через границу ячеек.
    for x in [3000.0, 3400.0, 3800.0, 4200.0, 4600.0] { t.ed().flow_drag(Some([x, 2000.0, 0.0])); }
    t.ed().flow_drag(None);
    let d = |t: &mut T, g: (i32, i32), x: f32| t.ed().world.flow.all.get(&g).map(|f| f.at(x, 2000.0));
    let (a, b) = (d(&mut t, (0, 0), 3500.0).unwrap(), d(&mut t, (1, 0), 200.0).unwrap());
    assert!(a.0[0] > 0.95 && a.1 > 0.2, "{a:?}");
    assert!(b.0[0] > 0.5 && b.0[1] < 0.9, "повернула прежнее течение: {b:?}");
    assert_eq!(t.ed().world.flow.dirty.len(), 2);
    t.steps(2);
    // Одна отмена на весь мазок, потом повтор.
    t.key(Modifiers::COMMAND, K::Z);
    assert!(d(&mut t, (0, 0), 3500.0).is_none() && d(&mut t, (1, 0), 200.0).unwrap().0[1] > 0.95);
    t.key(Modifiers::COMMAND, K::Y);
    assert!(d(&mut t, (0, 0), 3500.0).unwrap().1 > 0.2);
    // Другой мир с той же ячейкой: незаписанное первого мира ждёт сохранения и во второй не попадает.
    let other = t.ed().s.create_world("OtherLand").unwrap();
    t.ed().s.lay_relief(other, &m, None, Lay { create: true, all: true, ..Default::default() }).unwrap();
    t.ed().world.open(Area::Outside(other, (0, 0)), None);
    t.wait("другой мир", |t| t.ed().world.stage.as_ref().is_some_and(|s| s.area == Area::Outside(other, (0, 0))));
    t.steps(3);
    assert!(d(&mut t, (0, 0), 3500.0).is_none_or(|f| f.1 == 0.0) && t.ed().world.flow.dirty.is_empty() && t.ed().world.flow.unsaved() == 2);
    t.ed().world.open(Area::Outside(w, (0, 0)), None);
    t.steps(3);
    assert!(t.ed().world.flow.dirty.len() == 2 && d(&mut t, (0, 0), 3500.0).unwrap().1 > 0.2);
    t.ed().save(false);
    t.wait("записано", |t| t.ed().world.flow.unsaved() == 0);
    let back = Flow::read(&std::fs::read(file((0, 0))).unwrap()).unwrap();
    assert!(back.at(3500.0, 2000.0).0[0] > 0.95);
    let spare = fk_core::env::config_dir().join("backups").join("Flow");
    fn count(d: &std::path::Path) -> usize { std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| if e.path().is_dir() { count(&e.path()) } else { 1 }).sum() }
    assert_eq!(count(&spare), 1, "прежняя картинка соседа — в копиях");
}
