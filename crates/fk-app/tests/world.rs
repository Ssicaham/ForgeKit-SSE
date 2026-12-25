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
        e.world.start = Some(Box::new(move |shapes| Ok(Box::new(Fake { shapes, stage: None, seen: v }))));
        let mut app = fk_app::App::new(Some(dir.path().display().to_string()), None, None);
        app.screen = Screen::Edit(Box::new(e));
        let h = Harness::builder().with_step_dt(0.02).with_size([1700.0, 1000.0]).with_accessibility_check(false).build_ui_state(|ui, a: &mut fk_app::App| a.draw(ui), app);
        let mut t = T { h, seen, room, crate_, _dir: dir };
        t.ed().scope = fk_app::scope_of(*b"STAT");
        t.steps(2);
        t.h.get_by_label("Мир").click();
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
    // Переключатели доходят до того, кто рисует.
    for k in [K::A, K::M, K::F4, K::Num7] {
        t.key(Modifiers::NONE, k);
    }
    t.key(Modifiers::SHIFT, K::W);
    t.wait("кадр с переключателями", |t| t.seen.lock().unwrap().last().is_some_and(|v| v.bright && v.collisions && v.wire && !v.water && v.classes >> fk_core::stage::Class::Marker as u32 & 1 == 0));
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
