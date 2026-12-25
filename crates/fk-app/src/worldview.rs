//! Поток окна мира: собирает сцену ячейки, подгружает модели частями и отдаёт готовые кадры.
//!
//! Окно никогда не ждёт: пока модели читаются, оно уже показывает то, что готово.
use eframe::egui::Context;
use fk_core::place::{angles, matrix};
use fk_core::session::{Key, Snapshot};
use fk_core::sky::{Air, Climate, Weather};
use fk_core::stage::{Area, CellLight, Class, Look, Looks, Stage};
use fk_core::world::Spot;
use fk_model::nif::Transform;
use fk_model::solid::Solids;
use fk_physics::pick::Shape;
use fk_physics::yard::Yard;
use fk_render::camera::Camera;
use fk_render::lighting::{Fog, Light};
use fk_render::strokes::{Sheet, Strokes};
use rustc_hash::{FxHashMap, FxHashSet};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, RwLock};

/// Формы прочитанных моделей по номеру картинки: по ним окно ищет, что под указателем.
pub type Shapes = Arc<RwLock<FxHashMap<u64, Arc<Shape>>>>;

/// Что показать в кадре.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub cam: Camera,
    pub size: (u32, u32),
    /// Время движения огня, воды и дыма; `None` — всё стоит.
    pub time: Option<f32>,
    /// Объекты, которые сейчас тащат: в плагин их место ещё не записано.
    pub moved: Vec<(Key, Spot)>,
    pub hidden: Arc<FxHashSet<Key>>,
    pub ghosts: Arc<FxHashSet<Key>>,
    /// Роды объектов, которые показываются: бит — номер в [`Class`].
    pub classes: u32,
    /// Ровный яркий свет вместо света ячейки.
    /// Ровный свет вместо света ячейки или погоды.
    pub even: bool,
    pub wire: bool,
    /// Изнанка поверхностей.
    pub backs: bool,
    pub collisions: bool,
    pub water: bool,
    pub land: bool,
    pub strokes: Arc<Strokes>,
    /// Навмеш или сетка земли.
    pub sheet: Option<Sheet>,
    /// Земля под кистью: вместо той, что в сцене.
    pub fresh: Option<Fresh>,
    pub sight: Sight,
}
/// Что показывать вокруг объектов и какая сейчас погода.
#[derive(Clone, Debug, PartialEq)]
pub struct Sight {
    pub sky: bool,
    pub fog: bool,
    pub grass: bool,
    pub far: bool,
    pub decals: bool,
    /// Цветокоррекция ячейки или погоды.
    pub film: bool,
    pub weather: Option<Arc<(Weather, Climate)>>,
    pub hour: f32,
}
impl Default for Sight {
    fn default() -> Sight {
        Sight { sky: true, fog: true, grass: true, far: true, decals: true, film: false, weather: None, hour: 13.0 }
    }
}
/// Ячейки земли, которых коснулась кисть.
#[derive(Clone, Debug)]
pub struct Fresh(pub Arc<Vec<Arc<fk_core::land::Land>>>);
impl PartialEq for Fresh {
    fn eq(&self, o: &Fresh) -> bool {
        Arc::ptr_eq(&self.0, &o.0)
    }
}

/// Кто рисует. Настоящий работает через Direct3D 11, в тестах его заменяет простой.
pub trait WorldPainter {
    /// Новая сцена. Модели прежней, которые нужны и здесь, остаются.
    fn stage(&mut self, s: &Arc<Stage>);
    /// Загрузить очередную часть моделей, начиная с ближних. Возвращает, сколько ещё осталось.
    fn load(&mut self, eye: [f32; 3]) -> usize;
    fn frame(&mut self, v: &View) -> Result<Vec<u8>, String>;
    /// Сколько ещё не загружено для того, что просил показать последний кадр.
    fn pending(&self) -> usize {
        0
    }
    /// Чего не хватает и что показано не так, как в игре.
    fn notes(&self) -> Vec<String>;
    /// Тела столкновений этих моделей; у чего их нет, того нет и в ответе.
    fn solids(&mut self, looks: &[Arc<Look>]) -> FxHashMap<u64, Arc<Solids>>;
}
pub type WorldStart = Box<dyn FnOnce(Shapes) -> Result<Box<dyn WorldPainter>, String> + Send>;

pub enum Msg {
    /// Окно мира невозможно совсем: нет видеокарты или не та система.
    Off(String),
    Stage(u64, Arc<Stage>),
    /// Сколько моделей ещё не прочитано и замечания о прочитанных.
    Left(usize, Vec<String>),
    Frame((u32, u32), Result<Vec<u8>, String>),
    /// Где сейчас падающие предметы и закончилось ли падение.
    Fell(Vec<(Key, Spot)>, bool),
    /// Падать нечему.
    Heavy,
    /// Столкновения сцены по запросу с этим номером.
    Ground(u64, Arc<Survey>),
}
/// Что вернул запрос столкновений: всё вместе или только указанные предметы.
#[derive(Default)]
pub struct Survey {
    pub terrain: fk_core::grow::Terrain,
    pub bodies: Vec<(Vec<[f32; 3]>, Vec<[u32; 3]>)>,
    /// В начале игры у входа нет пола, поэтому взяты и зависимые объекты, которые появятся позже.
    pub bare: bool,
}
/// Запрос столкновений. Пустой `only` — вся сцена.
#[derive(Clone, Default)]
pub struct Ask {
    pub id: u64,
    pub square: Option<(i32, i32)>,
    pub layers: FxHashSet<u32>,
    pub seeds: Vec<[f32; 3]>,
    pub only: Vec<Key>,
    /// Брать зависимые объекты такими, какие они в начале игры.
    pub start: bool,
}
#[derive(Default)]
struct Inbox {
    /// Что уронить; пусто — остановить.
    drop: Option<(Vec<(Key, Spot)>, Vec<Key>)>,
    area: Option<(u64, Area, Snapshot)>,
    ask: Option<Ask>,
    view: Option<View>,
    quit: bool,
}
pub struct Crew {
    inbox: Arc<(Mutex<Inbox>, Condvar)>,
    pub out: Receiver<Msg>,
    pub shapes: Shapes,
}
impl Drop for Crew {
    fn drop(&mut self) {
        self.put(|i| i.quit = true);
    }
}
impl Crew {
    pub fn new(ctx: Context, start: WorldStart) -> Crew {
        let inbox: Arc<(Mutex<Inbox>, Condvar)> = Default::default();
        let shapes: Shapes = Default::default();
        let (tx, out) = channel();
        let (mine, forms) = (inbox.clone(), shapes.clone());
        std::thread::spawn(move || run(&mine, &tx, &ctx, start, forms));
        Crew { inbox, out, shapes }
    }
    fn put(&self, f: impl FnOnce(&mut Inbox)) {
        f(&mut self.inbox.0.lock().unwrap_or_else(|e| e.into_inner()));
        self.inbox.1.notify_one();
    }
    /// Собрать сцену заново: другая ячейка или правка.
    pub fn open(&self, id: u64, a: Area, s: Snapshot) {
        self.put(|i| i.area = Some((id, a, s)));
    }
    /// Уронить эти предметы по физике; пустой список останавливает падение. `asleep` ждут, пока их не заденут.
    pub fn drop(&self, v: Vec<(Key, Spot)>, asleep: Vec<Key>) {
        self.put(|i| i.drop = Some((v, asleep)));
    }
    /// Прочитать столкновения; ответ придёт сообщением `Ground`.
    pub fn ask(&self, a: Ask) {
        self.put(|i| i.ask = Some(a));
    }
    pub fn view(&self, v: View) {
        self.put(|i| i.view = Some(v));
    }
}

fn run(inbox: &(Mutex<Inbox>, Condvar), tx: &Sender<Msg>, ctx: &Context, start: WorldStart, shapes: Shapes) {
    let send = |m: Msg| {
        let ok = tx.send(m).is_ok();
        ctx.request_repaint();
        ok
    };
    let mut p = match start(shapes) {
        Ok(p) => p,
        Err(e) => {
            send(Msg::Off(e));
            return;
        }
    };
    let mut looks = Looks::default();
    let mut last: Option<View> = None;
    let mut left = 0;
    let mut now: Option<Arc<Stage>> = None;
    let mut sim: Option<Sim> = None;
    loop {
        let (area, view, fall, ask) = {
            let mut i = inbox.0.lock().unwrap_or_else(|e| e.into_inner());
            // Падение идёт само: кадров оно не ждёт.
            if sim.is_some() && i.view.is_none() && i.area.is_none() {
                i = inbox.1.wait_timeout(i, std::time::Duration::from_millis(8)).unwrap_or_else(|e| e.into_inner()).0;
            }
            while !i.quit && i.area.is_none() && i.view.is_none() && i.drop.is_none() && i.ask.is_none() && left == 0 && sim.is_none() {
                i = inbox.1.wait(i).unwrap_or_else(|e| e.into_inner());
            }
            if i.quit {
                return;
            }
            (i.area.take(), i.view.take(), i.drop.take(), i.ask.take())
        };
        // Сбой на одной модели не должен отключать окно мира совсем.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> bool {
            if let Some((id, a, s)) = area {
                let st = Arc::new(s.stage(a, &mut looks));
                drop(s);
                p.stage(&st);
                now = Some(st.clone());
                left = 1;
                if !send(Msg::Stage(id, st)) {
                    return false;
                }
            }
            if let (Some(a), Some(s)) = (ask, &now) {
                let g = survey(s, &a, &mut *p);
                if !send(Msg::Ground(a.id, Arc::new(g))) {
                    return false;
                }
            }
            if let Some((v, asleep)) = fall {
                sim = None;
                if let (Some(s), false) = (&now, v.is_empty()) {
                    sim = Sim::new(s, &v, &asleep, &mut *p);
                    if sim.is_none() && !send(Msg::Heavy) {
                        return false;
                    }
                }
            }
            if let Some(s) = &mut sim {
                let (v, done) = s.go();
                if done {
                    sim = None;
                }
                if !send(Msg::Fell(v, done)) {
                    return false;
                }
            }
            if let Some(v) = view {
                let r = p.frame(&v);
                // Включили траву или небо: им нужно загрузиться.
                left = left.max(p.pending());
                let size = v.size;
                last = Some(v);
                return send(Msg::Frame(size, r));
            }
            if left > 0 {
                left = p.load(last.as_ref().map_or([0.0; 3], |v| v.cam.eye()));
                if !send(Msg::Left(left, p.notes())) {
                    return false;
                }
                if let Some(v) = &last {
                    return send(Msg::Frame(v.size, p.frame(v)));
                }
            }
            true
        }));
        match r {
            Ok(true) => {}
            Ok(false) => return,
            Err(_) => {
                left = 0;
                if !send(Msg::Frame((0, 0), Err(t!("Внутренняя ошибка окна мира. Подробности в crash.log").into()))) {
                    return;
                }
            }
        }
    }
}

fn survey(s: &Stage, a: &Ask, p: &mut dyn WorldPainter) -> Survey {
    use crate::survey as sv;
    if a.only.is_empty() {
        let mut take = |start: bool| {
            let things = sv::solid_things(s, a.square, start);
            let solids = p.solids(&sv::looks(&things));
            sv::terrain(s, a.square, &things, &solids, &a.layers, a.seeds.clone(), start)
        };
        let mut terrain = take(a.start);
        // Дом, который игрок ещё не построил: в начале игры у входа нет даже пола. Тогда берём всё, что не выключено само.
        let bare = a.start && !sv::floored(&terrain, &a.seeds);
        if bare { terrain = take(false) }
        return Survey { terrain, bodies: vec![], bare };
    }
    let picked: Vec<_> = s.things.iter().filter(|t| a.only.contains(&t.at.key)).collect();
    let things: Vec<_> = picked.iter().filter(|t| !t.look.path.is_empty() && t.look.actor.is_none()).map(|t| (t.look.clone(), stand(&t.at.spot, t.look.class), None)).collect();
    let solids = p.solids(&sv::looks(&things));
    let mut bodies: Vec<_> = things.iter().filter_map(|(l, at, _)| Some(sv::body(solids.get(&l.id)?, at, &a.layers, true))).filter(|b| !b.1.is_empty()).collect();
    bodies.extend(picked.iter().filter(|t| t.look.path.is_empty()).filter_map(|t| Some(sv::block(&stand(&t.at.spot, t.look.class), volume_half(t.at.volume.as_ref()?)))));
    Survey { bodies, ..Default::default() }
}

/// Идущее падение.
struct Sim {
    yard: Yard,
    keys: Vec<(Key, Spot)>,
    start: std::time::Instant,
    steps: u64,
}
impl Sim {
    /// Дальше предмета на столько соседи не нужны: до них он не докатится.
    const REACH: f32 = 700.0;
    /// Дольше этого падение не идёт: иначе шар катился бы вечно.
    const LONG: u64 = 60 * 15;

    fn new(s: &Stage, falling: &[(Key, Spot)], asleep: &[Key], p: &mut dyn WorldPainter) -> Option<Sim> {
        let size = |l: &Look, at: &Transform| {
            let r = l.bounds.iter().map(|b| b.iter().map(|x| x * x).sum::<f32>().sqrt()).fold(0.0, f32::max);
            r.max(64.0) * at.s
        };
        let fall: Vec<(Arc<Look>, Transform, (Key, Spot))> = falling.iter().filter_map(|(k, spot)| {
            let t = s.thing(*k)?;
            (t.look.actor.is_none()).then(|| (t.look.clone(), stand(spot, t.look.class), (*k, *spot)))
        }).collect();
        let near = |c: [f32; 3], r: f32| fall.iter().any(|(l, at, _)| (0..3).map(|i| (at.t[i] - c[i]).powi(2)).sum::<f32>().sqrt() < r + size(l, at) + Sim::REACH);
        let rest: Vec<(Arc<Look>, Transform)> = s.things.iter().filter(|t| t.look.actor.is_none() && !t.look.sign && !t.look.path.is_empty() && !t.at.deleted() && !t.at.disabled() && !falling.iter().any(|f| f.0 == t.at.key)).map(|t| (t.look.clone(), stand(&t.at.spot, t.look.class))).filter(|(l, at)| near(at.t, size(l, at))).collect();
        let mut looks: Vec<Arc<Look>> = fall.iter().map(|f| f.0.clone()).chain(rest.iter().map(|r| r.0.clone())).collect();
        looks.sort_by_key(|l| l.id);
        looks.dedup_by_key(|l| l.id);
        let solids = p.solids(&looks);
        let free: Vec<_> = fall.iter().filter_map(|(l, at, k)| Some(((&**solids.get(&l.id)?, *at), *k))).collect();
        let fixed: Vec<_> = rest.iter().filter_map(|(l, at)| Some((&**solids.get(&l.id)?, *at))).collect();
        let ground: Vec<_> = s.land.iter().filter(|l| near([l.point(16, 0)[0], l.point(0, 16)[1], fall[0].1.t[2]], 2900.0)).map(|l| {
            use fk_core::land::SIDE;
            ((0..SIDE * SIDE).map(|i| l.point(i % SIDE, i / SIDE)).collect(), l.triangles(false))
        }).collect();
        let mut yard = Yard::new(&free.iter().map(|f| f.0).collect::<Vec<_>>(), &fixed, &ground);
        yard.lull(&free.iter().enumerate().filter(|f| asleep.contains(&f.1 .1 .0)).map(|f| f.0).collect::<Vec<_>>());
        yard.any().then(|| Sim { yard, keys: free.iter().map(|f| f.1).collect(), start: std::time::Instant::now(), steps: 0 })
    }
    /// Догнать настоящее время. Возвращает места предметов и закончено ли падение.
    fn go(&mut self) -> (Vec<(Key, Spot)>, bool) {
        let want = ((self.start.elapsed().as_secs_f64() * 60.0) as u64).min(Sim::LONG);
        // Тяжёлая сцена может отставать: лучше медленное падение, чем замерший экран.
        for _ in 0..(want - self.steps).min(8) {
            self.yard.step();
            self.steps += 1;
        }
        if want - self.steps > 30 {
            self.start = std::time::Instant::now() - std::time::Duration::from_secs_f64(self.steps as f64 / 60.0);
        }
        let v = self.keys.iter().zip(self.yard.places()).filter_map(|((k, was), t)| t.map(|t| (*k, Spot { pos: t.t, rot: angles(t.r), scale: was.scale }))).collect();
        (v, self.steps >= Sim::LONG || self.steps > 20 && self.yard.still())
    }
}

/// Место объекта для рисования. NPC стоят прямо, как бы их ни наклонили в записи.
pub fn stand(s: &Spot, class: Class) -> Transform {
    let r = if class == Class::Actor { [0.0, 0.0, s.rot[2]] } else { s.rot };
    Transform { t: s.pos, r: matrix(r), s: s.scale }
}
/// Половины сторон объёма: у портала и плоскости записаны ширина и высота.
pub fn volume_half(v: &fk_core::world::Volume) -> [f32; 3] {
    match v.kind {
        3 => [v.half[0], v.half[1].min(1.0), v.half[2]],
        2 => [v.half[0]; 3],
        _ => v.half,
    }
}

/// Освещение ячейки в том виде, в каком его принимает шейдер.
/// Предположения: рассеянный свет с шести сторон — это его середина и наклон по каждой оси; нулевой поворот светит сверху.
fn six(s: &[[f32; 3]; 6]) -> [[f32; 4]; 3] {
    std::array::from_fn(|k| [(s[0][k] - s[1][k]) / 2.0, (s[2][k] - s[3][k]) / 2.0, (s[4][k] - s[5][k]) / 2.0, s.iter().map(|x| x[k]).sum::<f32>() / 6.0])
}
/// Свет под открытым небом в эту погоду и в этот час.
pub fn air_light(a: &Air) -> Light {
    Light { dir: a.to_sun, color: a.sunlight, ambient: six(&a.sides), fog: Fog { near: a.fog[0], far: a.fog[1], range: a.fog_range } }
}
pub fn cell_light(c: &CellLight) -> Light {
    let ambient = six(&c.sides);
    let [xy, z] = c.turn.map(|a| a.to_radians());
    Light { dir: [z.sin() * xy.cos(), z.sin() * xy.sin(), z.cos()], color: c.sun.map(|x| x * c.fade.max(0.0)), ambient, fog: Fog { near: c.fog[0], far: c.fog[1], range: c.fog_range } }
}
/// Ровный свет, как в CK до клавиши A: видны собственные цвета текстур, без света ячейки и тумана.
/// Самая светлая сторона получает ровно единицу: больше нельзя, иначе снег и светлый камень становятся сплошным белым.
pub fn even(cam: &Camera) -> Light {
    Light { color: [0.34; 3], ambient: [[0.0, 0.0, 0.08, 0.58]; 3], ..Light::behind(cam) }
}

/// Рисование через Direct3D 11 по файлам игры из папки `data`.
pub fn real(data: PathBuf, plugins: Vec<String>) -> WorldStart {
    Box::new(move |shapes| begin(data, plugins, shapes))
}
#[cfg(not(windows))]
fn begin(_: PathBuf, _: Vec<String>, _: Shapes) -> Result<Box<dyn WorldPainter>, String> {
    Err(t!("Окно мира работает только в Windows").into())
}
#[cfg(windows)]
fn begin(data: PathBuf, plugins: Vec<String>, shapes: Shapes) -> Result<Box<dyn WorldPainter>, String> {
    let (assets, r, note) = crate::preview::device(&data, &plugins)?;
    Ok(Box::new(direct::Direct::new(assets, r, note, shapes)))
}

#[cfg(windows)]
mod direct {
    use super::*;
    use crate::scenery::Scenery;
    use crate::preview::{self, net, open, swap};
    use fk_model::assets::Assets;
    use fk_model::play::Player;
    use fk_model::scene::{Material, Mesh, Scene};
    use fk_model::nif::Verts;
    use fk_render::air::{Beam, Film, Tones};
    use fk_render::lighting::Lamp;
    use fk_render::{Item, Model, Renderer, Shelf, Smooth};
    use rayon::prelude::*;
    use std::collections::{BTreeSet, HashMap};

    /// Моделей и NPC за один раз: между частями рисуется кадр.
    const PORTION: usize = 32;
    const ACTORS: usize = 3;
    /// Столько текстур остаётся в видеопамяти после смены ячейки.
    const SHELF: usize = 2000;
    const BACK: [f32; 4] = [0.16, 0.17, 0.19, 1.0];

    struct Loaded {
        model: Model,
        player: Option<Player>,
        /// Каркас столкновений; строится, когда его впервые просят показать.
        cage: Option<Option<Model>>,
    }
    /// Прочитанное с диска: видеокарта этого ещё не видела.
    struct Raw {
        /// Окраска лица, собранная по записи: путь → картинка.
        made: HashMap<String, Vec<u8>>,
        scene: Scene,
        player: Option<fk_model::nif::Nif>,
        pose: Option<fk_model::body::Places>,
        notes: Vec<String>,
    }
    pub struct Direct {
        assets: Assets,
        r: Renderer,
        shelf: Shelf,
        note: Option<String>,
        shapes: Shapes,
        stage: Option<Arc<Stage>>,
        area: Option<Area>,
        /// `None` — показывать нечего.
        models: HashMap<u64, Option<Loaded>>,
        water: Vec<Model>,
        /// Тела моделей: читаются, когда что-то роняют.
        bodies: FxHashMap<u64, Arc<Solids>>,
        /// Земля по номеру записи; указатель показывает, что она не изменилась.
        land: HashMap<Key, (usize, Option<Model>)>,
        notes: BTreeSet<String>,
        cages: bool,
        around: Scenery,
        sight: Sight,
        /// Сколько длился прошлый кадр: по нему выбирается сглаживание.
        spent: std::time::Duration,
    }

    fn read(assets: &Assets, l: &Look) -> Result<Raw, String> {
        if let Some(a) = &l.actor {
            let (scene, _, made) = preview::figure(assets, a)?;
            let all = preview::motions(assets, a);
            let pose = preview::stand(&all, a.female).and_then(|n| preview::motion(assets, a, n).ok()).map(|m| m.at(0.0));
            return Ok(Raw { made, scene, player: None, pose, notes: vec![] });
        }
        let n = open(assets, &Assets::normal(&l.path, "meshes"))?;
        let mut scene = Scene::new(&n);
        if let Some(w) = &l.water {
            scene.pour(w);
        }
        let notes = swap(&mut scene, &l.swaps).into_iter().map(|x| tf!("{}: в модели нет формы «{x}»", l.label())).collect();
        Ok(Raw { made: Default::default(), scene, player: Some(n), pose: None, notes })
    }

    impl Direct {
        pub fn new(assets: Assets, r: Renderer, note: Option<String>, shapes: Shapes) -> Direct {
            Direct { assets, r, shelf: Shelf::default(), note, shapes, stage: None, area: None, models: HashMap::new(), water: vec![], bodies: Default::default(), land: HashMap::new(), notes: BTreeSet::new(), cages: false, around: Default::default(), sight: Default::default(), spent: Default::default() }
        }
        fn upload(&mut self, scene: &Scene, bytes: &HashMap<String, Option<Vec<u8>>>) -> Result<Model, String> {
            let assets = &self.assets;
            let r = self.r.load_with(scene, &mut self.shelf, |p| {
                let p = Assets::normal(p, "textures");
                bytes.get(&p).cloned().unwrap_or_else(|| assets.read(&p).ok().flatten())
            });
            r.map_err(|e| format!("{e:#}"))
        }
        /// Отдать видеокарте землю ячейки, если такой у неё ещё нет.
        fn lay(&mut self, l: &Arc<fk_core::land::Land>, bytes: &HashMap<String, Option<Vec<u8>>>) {
            let at = Arc::as_ptr(l) as usize;
            if self.land.get(&l.key).is_some_and(|x| x.0 == at) {
                return;
            }
            let assets = &self.assets;
            let m = self.r.land(l, &mut self.shelf, |p| {
                let p = Assets::normal(p, "textures");
                bytes.get(&p).cloned().unwrap_or_else(|| assets.read(&p).ok().flatten())
            });
            match &m {
                Ok(m) => self.notes.extend(m.missing.iter().chain(&m.plain).map(|x| tf!("Земля {}, {}: {x}", l.grid.0, l.grid.1))),
                Err(e) => drop(self.notes.insert(tf!("Земля {}, {}: {e:#}", l.grid.0, l.grid.1))),
            }
            self.land.insert(l.key, (at, m.ok()));
        }
        /// Модели, которых ещё нет, от ближних к дальним.
        fn waiting(&self, eye: [f32; 3]) -> Vec<Arc<Look>> {
            let Some(s) = &self.stage else { return vec![] };
            let mut near: HashMap<u64, (f32, &Arc<Look>)> = HashMap::new();
            for t in s.things.iter().filter(|t| !t.look.path.is_empty() && !self.models.contains_key(&t.look.id)) {
                let d = (0..3).map(|i| (t.at.spot.pos[i] - eye[i]).powi(2)).sum::<f32>();
                let e = near.entry(t.look.id).or_insert((f32::MAX, &t.look));
                e.0 = e.0.min(d);
            }
            let mut v: Vec<_> = near.into_values().collect();
            // NPC собираются долго: сначала всё остальное.
            v.sort_by(|a, b| (a.1.actor.is_some(), a.0).partial_cmp(&(b.1.actor.is_some(), b.0)).unwrap_or(std::cmp::Ordering::Equal));
            v.into_iter().map(|x| x.1.clone()).collect()
        }
        fn waiting_cages(&self) -> Vec<Arc<Look>> {
            let Some(s) = self.stage.as_ref().filter(|_| self.cages) else { return vec![] };
            let mut seen = FxHashSet::default();
            s.things.iter().map(|t| &t.look).filter(|l| l.actor.is_none() && !l.sign && matches!(self.models.get(&l.id), Some(Some(m)) if m.cage.is_none()) && seen.insert(l.id)).cloned().collect()
        }
        fn pour(&mut self) {
            self.water.clear();
            let Some(s) = self.stage.clone() else { return };
            for (grid, h, look) in &s.water {
                // Вода внутренней ячейки покрывает всё, что в ней стоит.
                let (lo, hi) = match grid {
                    Some((x, y)) => ([*x as f32 * fk_core::world::CELL, *y as f32 * fk_core::world::CELL], [(*x + 1) as f32 * fk_core::world::CELL, (*y + 1) as f32 * fk_core::world::CELL]),
                    None => {
                        let e = s.things.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(a, b), t| (std::array::from_fn(|i| a[i].min(t.at.spot.pos[i])), std::array::from_fn(|i| b[i].max(t.at.spot.pos[i]))));
                        if e.0[0] > e.1[0] { ([-2048.0; 2], [2048.0; 2]) } else { (e.0.map(|x| x - 1024.0), e.1.map(|x| x + 1024.0)) }
                    }
                };
                let verts = Verts { pos: vec![[lo[0], lo[1], *h], [hi[0], lo[1], *h], [hi[0], hi[1], *h], [lo[0], hi[1], *h]], ..Default::default() };
                let mesh = Mesh { name: t!("Вода").into(), world: Transform::default(), verts, tris: vec![[0, 1, 2], [0, 2, 3]], material: Material::Water { look: Box::new((**look).clone()), uv: false }, alpha: None, bones: vec![], parts: vec![], billboard: None, hang: None, at: Default::default() };
                match self.upload(&Scene { meshes: vec![mesh], ..Default::default() }, &HashMap::new()) {
                    Ok(m) => self.water.push(m),
                    Err(e) => drop(self.notes.insert(tf!("Вода: {e}"))),
                }
            }
        }
    }

    impl WorldPainter for Direct {
        fn stage(&mut self, s: &Arc<Stage>) {
            let other = self.area != Some(s.area);
            let wet = other || self.stage.as_ref().is_none_or(|o| o.water != s.water);
            (self.stage, self.area) = (Some(s.clone()), Some(s.area));
            if other {
                self.notes = self.note.iter().cloned().collect();
                if self.shelf.len() > SHELF {
                    let used: FxHashSet<u64> = s.things.iter().map(|t| t.look.id).collect();
                    self.models.retain(|k, _| used.contains(k));
                    self.shapes.write().unwrap_or_else(|e| e.into_inner()).retain(|k, _| used.contains(k));
                    self.water.clear();
                    self.land.clear();
                    self.bodies.clear();
                    self.shelf.keep(self.models.values().flatten().map(|m| &m.model));
                }
            }
            if wet {
                self.pour();
            }
            self.around.stage(s, &self.assets);
        }
        fn pending(&self) -> usize {
            self.around.pending(&self.sight)
        }
        fn load(&mut self, eye: [f32; 3]) -> usize {
            // Сначала земля: по ней видно, где что стоит.
            let ground: Vec<_> = self.stage.iter().flat_map(|s| &s.land).filter(|l| self.land.get(&l.key).is_none_or(|x| x.0 != Arc::as_ptr(l) as usize)).cloned().collect();
            if !ground.is_empty() {
                let assets = &self.assets;
                let mut paths: Vec<String> = ground.iter().flat_map(|l| &l.quads).flat_map(|q| &q.layers).flat_map(|l| &l.textures).filter(|t| !self.shelf.has(t)).map(|t| Assets::normal(t, "textures")).collect();
                paths.sort_unstable();
                paths.dedup();
                let bytes: HashMap<String, Option<Vec<u8>>> = paths.into_par_iter().map(|p| { let b = assets.read(&p).ok().flatten(); (p, b) }).collect();
                for l in ground {
                    self.lay(&l, &bytes);
                }
                return self.waiting(eye).len().max(1);
            }
            let all = self.waiting(eye);
            if all.is_empty() && self.around.load(&self.sight, &self.r, &mut self.shelf, &self.assets, &self.shapes, &mut self.notes) {
                return self.around.pending(&self.sight).max(1);
            }
            if all.is_empty() {
                let cages = self.waiting_cages();
                for l in cages.iter().take(PORTION) {
                    let mut s = Scene::default();
                    if let Some(Some(n)) = self.models.get(&l.id).map(|_| open(&self.assets, &Assets::normal(&l.path, "meshes")).ok()) {
                        let (at, _) = fk_model::scene::walk(&n, &Default::default(), &Default::default(), &Default::default());
                        net(&mut s, &Solids::new(&n, &at), false);
                    }
                    let m = if s.meshes.is_empty() { None } else { self.upload(&s, &HashMap::new()).ok() };
                    if let Some(Some(x)) = self.models.get_mut(&l.id) {
                        x.cage = Some(m);
                    }
                }
                return cages.len().saturating_sub(PORTION);
            }
            let n = if all[0].actor.is_some() { ACTORS } else { all.iter().take(PORTION).take_while(|l| l.actor.is_none()).count() };
            let part = &all[..n.min(all.len())];
            let assets = &self.assets;
            let raw: Vec<Result<Raw, String>> = part.par_iter().map(|l| std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| read(assets, l))).unwrap_or_else(|_| Err(t!("ошибка чтения").into()))).collect();
            // Текстуры читаются с диска разом, в видеопамять уходят по очереди.
            let mut paths: Vec<String> = raw.iter().flatten().flat_map(|r| r.scene.textures()).filter(|t| !self.shelf.has(t)).map(|t| Assets::normal(t, "textures")).collect();
            paths.sort_unstable();
            paths.dedup();
            let mut bytes: HashMap<String, Option<Vec<u8>>> = paths.into_par_iter().map(|p| { let b = assets.read(&p).ok().flatten(); (p, b) }).collect();
            for r in raw.iter().flatten() { bytes.extend(r.made.iter().map(|(p, b)| (p.clone(), Some(b.clone())))) }
            for (l, r) in part.iter().zip(raw) {
                let r = r.or_else(|e| {
                    self.notes.insert(format!("{}: {e}", l.label()));
                    read(&self.assets, &Look { path: "marker_error.nif".into(), actor: None, swaps: vec![], ..(**l).clone() })
                });
                let shape;
                let loaded = match r {
                    Ok(mut r) => {
                        let player = r.player.take().and_then(|n| Player::new(n, &mut r.scene));
                        if let Some(p) = &r.pose {
                            settle(&mut r.scene, p);
                        }
                        shape = Shape::new(&r.scene);
                        self.notes.extend(r.notes);
                        match self.upload(&r.scene, &bytes) {
                            Ok(mut m) => {
                                self.notes.extend(m.missing.iter().map(|x| tf!("{}: текстура {x}", l.label())));
                                if let Some(p) = &r.pose {
                                    m.pose(p);
                                }
                                Some(Loaded { model: m, player, cage: None })
                            }
                            Err(e) => {
                                self.notes.insert(format!("{}: {e}", l.label()));
                                None
                            }
                        }
                    }
                    Err(_) => {
                        shape = Shape::block(l.bounds[0], l.bounds[1]);
                        None
                    }
                };
                self.shapes.write().unwrap_or_else(|e| e.into_inner()).insert(l.id, Arc::new(shape));
                self.models.insert(l.id, loaded);
            }
            // Впереди ещё небо, трава и дальняя земля.
            (all.len() - part.len()).max(self.cages as usize).max(self.around.pending(&self.sight))
        }
        fn frame(&mut self, v: &View) -> Result<Vec<u8>, String> {
            let start = std::time::Instant::now();
            let s = self.stage.clone().ok_or(t!("ячейка не открыта"))?;
            self.cages = v.collisions;
            self.sight = v.sight.clone();
            for l in v.fresh.iter().flat_map(|f| f.0.iter()) {
                self.lay(l, &HashMap::new());
            }
            let moved: FxHashMap<Key, &Spot> = v.moved.iter().map(|m| (m.0, &m.1)).collect();
            let mut shown: Vec<(u64, Transform, bool)> = vec![];
            let mut lamps = vec![];
            self.r.beams.clear();
            for t in &s.things {
                let spot = moved.get(&t.at.key).copied().unwrap_or(&t.at.spot);
                if let (Some(b), false) = (t.look.bulb, t.at.disabled()) {
                    // Радиус и сила света из объекта прибавляются к записи.
                    let k = (b.fade + t.at.light.map_or(0.0, |l| l[1])).max(0.0);
                    let (radius, color) = ((b.radius + t.at.radius.unwrap_or(0.0)).max(0.0), b.color.map(|c| c * k));
                    if b.spot() && radius > 0.0 {
                        // Прожекторы игры светят вдоль своей оси X.
                        let m = matrix(spot.rot);
                        self.r.beams.push(Beam { pos: spot.pos, dir: std::array::from_fn(|i| m[i][0]), radius, fov: b.fov, color });
                    } else {
                        lamps.push(Lamp { pos: spot.pos, radius, color });
                    }
                }
                if v.classes >> t.look.class as u32 & 1 == 0 || t.at.deleted() || v.hidden.contains(&t.at.key) {
                    continue;
                }
                shown.push((t.look.id, stand(spot, t.look.class), v.ghosts.contains(&t.at.key)));
            }
            // Одинаковые модели рядом: меньше переключений.
            shown.sort_by_key(|x| x.0);
            if let Some(time) = v.time {
                let axes = v.cam.axes();
                let mut done = 0;
                for (id, at, _) in &shown {
                    if *id == done {
                        continue;
                    }
                    done = *id;
                    if let Some(Some(l)) = self.models.get_mut(id) {
                        if let Some(p) = &mut l.player {
                            // Частицы одной модели смотрят на камеру так, как у первой её копии.
                            let back = fk_model::particles::inverse(&Transform { t: [0.0; 3], s: 1.0, ..*at });
                            let own = (back.rot(axes.0), back.rot(axes.1), back.rot(axes.2));
                            self.r.play(&mut l.model, &p.at(time, own), &v.cam).map_err(|e| format!("{e:#}"))?;
                        }
                    }
                }
            }
            let signs = v.classes >> Class::Marker as u32 & 1 != 0;
            let mut items: Vec<Item> = vec![];
            for (id, at, ghost) in &shown {
                if let Some(Some(l)) = self.models.get(id) {
                    items.push(Item { model: &l.model, at: *at, fade: if *ghost { 0.35 } else { 1.0 }, signs });
                    if let (true, Some(Some(c))) = (v.collisions, &l.cage) {
                        items.push(Item { model: c, at: *at, fade: 1.0, signs });
                    }
                }
            }
            if v.land {
                items.extend(s.land.iter().filter_map(|l| self.land.get(&l.key)?.1.as_ref()).map(|m| Item { model: m, at: Transform::default(), fade: 1.0, signs }));
            }
            if v.water {
                items.extend(self.water.iter().map(|m| Item { model: m, at: Transform::default(), fade: 1.0, signs }));
            }
            // Рисунок декали виден и в игре: со значками, которые прячет клавиша M, он не исчезает.
            let busy: FxHashSet<Key> = moved.keys().copied().collect();
            items.extend(self.around.items(&v.sight, &v.hidden, &busy));
            let air = v.sight.weather.as_ref().filter(|_| self.around.outside()).map(|w| (w.0.at(&w.1, v.sight.hour), w));
            let mut light = match (&s.light, v.even) {
                (_, true) => even(&v.cam),
                (Some(l), _) => cell_light(l),
                _ if air.is_some() => air_light(&air.as_ref().unwrap().0),
                // Наружный свет зависит от погоды и времени суток: здесь ясный день.
                (None, _) => Light { dir: [0.35, -0.45, 0.82], color: [1.0, 0.97, 0.9], ambient: [[0.0, 0.0, 0.06, 0.38]; 3], fog: Fog::default() },
            };
            if v.even {
                lamps.clear();
                self.r.beams.clear();
            }
            if !v.sight.fog || v.even {
                light.fog = Fog::default();
            }
            let time = v.time.unwrap_or(0.0);
            self.r.time = time;
            self.r.sky = self.around.heaven(&v.sight).zip(air.as_ref()).map(|(h, (a, _))| (h, Tones {
                upper: a.upper, lower: a.lower, horizon: a.horizon, sun: a.sun, stars: a.stars, to_sun: a.to_sun, day: a.day,
                clouds: a.clouds.iter().map(|c| (c.layer, c.color, c.alpha, c.speed.map(|s| s * time))).collect(),
            }));
            // Ниже горизонта купола нет: там цвет дымки.
            let back = match &self.r.sky { Some((_, t)) => [t.lower[0], t.lower[1], t.lower[2], 1.0], None => BACK };
            let grade = air.as_ref().map(|a| a.0.grade).or(s.grade).filter(|_| v.sight.film && !v.even);
            self.r.film = grade.map(|g| Film { look: [g.saturation, g.brightness, g.contrast], tint: g.tint });
            let flora = self.around.flora(&v.sight);
            self.r.smooth = if self.spent.as_millis() > 24 { Smooth::Edges } else { Smooth::Full };
            self.r.wire = v.wire;
            self.r.backs = v.backs;
            self.r.sheet = v.sheet.clone();
            let px = self.r.world(&items, &flora, &lamps, &v.strokes, &v.cam, &light, v.size.0, v.size.1, back).map_err(|e| tf!("Кадр не нарисован: {e:#}"));
            let now = start.elapsed();
            // После крупного сглаживания время кадра падает само: возвращаться к нему можно, только когда запас большой.
            self.spent = if self.r.smooth == Smooth::Edges { now * 3 } else { now };
            px
        }
        fn notes(&self) -> Vec<String> {
            self.notes.iter().cloned().collect()
        }
        fn solids(&mut self, looks: &[Arc<Look>]) -> FxHashMap<u64, Arc<Solids>> {
            let need: Vec<&Arc<Look>> = looks.iter().filter(|l| !self.bodies.contains_key(&l.id)).collect();
            let assets = &self.assets;
            let new: Vec<(u64, Arc<Solids>)> = need.par_iter().filter_map(|l| {
                let n = open(assets, &Assets::normal(&l.path, "meshes")).ok()?;
                let (at, _) = fk_model::scene::walk(&n, &Default::default(), &Default::default(), &Default::default());
                Some((l.id, Arc::new(Solids::new(&n, &at))))
            }).collect();
            self.bodies.extend(new);
            looks.iter().filter_map(|l| Some((l.id, self.bodies.get(&l.id).filter(|s| !s.all.is_empty())?.clone()))).collect()
        }
    }

    /// Поставить кости сцены в позу: по ней считаются границы и попадания указателя.
    fn settle(s: &mut Scene, at: &fk_model::body::Places) {
        for m in &mut s.meshes {
            for b in &mut m.bones {
                if let Some(t) = at.get(&b.name.to_lowercase()) {
                    b.rest = Some(*t);
                }
            }
            if let Some(t) = m.hang.as_ref().and_then(|(n, local)| Some(at.get(&n.to_lowercase())?.then(local))) {
                m.world = t;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn even_light_never_burns_a_surface_out() {
        let l = even(&Camera::world([0.0; 3], 500.0));
        let top = l.color[0] + l.ambient[0][2] + l.ambient[0][3];
        assert!(!l.fog.on() && top <= 1.0 && top > 0.95, "{top}");
        assert!(l.color.iter().all(|c| *c == l.color[0]) && l.ambient.iter().all(|a| *a == l.ambient[0]), "свет белый");
    }
}
