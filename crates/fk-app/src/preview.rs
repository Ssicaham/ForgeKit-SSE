//! Поток просмотра моделей: держит видеокарту и файлы игры, окну отдаёт готовые кадры.
//!
//! Окно никогда не ждёт: оно оставляет последнее пожелание (модель, камера, размер), а поток берёт самое свежее.
use eframe::egui::Context;
use fk_core::actor::Part;
use fk_core::water::Water;
use fk_model::assets::Assets;
use fk_model::body::{self, Skeleton};
use fk_model::facegen::{self, Shop};
use fk_model::hkx;
use fk_model::nif::{Nif, Transform};
use fk_model::scene::At;
use fk_model::solid::Solids;
#[cfg(windows)]
use fk_physics::Fall;
#[cfg(windows)]
use fk_model::play::Player;
use fk_model::scene::{Material, Scene};
use fk_render::camera::Camera;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

pub use fk_core::actor::{Actor, Swap};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Want {
    /// Путь, как он записан в поле.
    pub path: String,
    pub swaps: Vec<Swap>,
    /// NPC целиком; `path` тогда — его скелет.
    pub actor: Option<Arc<Actor>>,
    /// Движение: у NPC — файл (`None` — обычная стойка), у предмета — последовательность из модели; пустая строка — без движения.
    pub motion: Option<String>,
    /// Показать каркас столкновений; уронить модель на пол.
    pub wires: bool,
    pub fall: bool,
    /// Какая вода в модели, если она есть.
    pub water: Option<Arc<Water>>,
    /// Модель из записи травы.
    pub grass: bool,
    /// Растёт, когда файл просят перечитать.
    pub again: u32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub home: Camera,
    pub source: String,
    pub shapes: usize,
    pub triangles: usize,
    /// Чего не хватает и что показано не так, как в игре.
    pub notes: Vec<String>,
    /// Движения, которые есть у этого скелета или предмета.
    pub motions: Arc<Vec<String>>,
    /// Выбранное движение и сколько секунд оно длится.
    pub playing: Option<(String, f32)>,
    /// Модель меняется и сама по себе: огонь, дым, текущая вода, падение.
    pub live: bool,
    /// Тела модели словами; пусто — столкновений нет.
    pub solid: String,
    /// Есть ли чему падать.
    pub falls: bool,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub cam: Camera,
    /// Время от начала движения, в секундах.
    pub time: f32,
    pub size: (u32, u32),
}

/// Кто рисует. Настоящий работает через Direct3D 11, в тестах окна его заменяет простой.
pub trait Painter {
    fn load(&mut self, w: &Want) -> Result<Info, String>;
    fn frame(&mut self, l: &Look) -> Result<Vec<u8>, String>;
}
pub type Start = Box<dyn FnOnce() -> Result<Box<dyn Painter>, String> + Send>;

pub enum Out {
    /// Просмотр невозможен совсем: нет видеокарты или не та система.
    Off(String),
    Model(u64, Result<Info, String>),
    Frame(u64, Look, Result<Vec<u8>, String>),
}
#[derive(Default)]
struct Inbox {
    model: Option<(u64, Want)>,
    look: Option<(u64, Look)>,
    quit: bool,
}
pub struct Worker {
    inbox: Arc<(Mutex<Inbox>, Condvar)>,
    pub out: Receiver<Out>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.put(|i| i.quit = true);
    }
}
impl Worker {
    pub fn new(ctx: Context, start: Start) -> Worker {
        let inbox: Arc<(Mutex<Inbox>, Condvar)> = Default::default();
        let (tx, out) = channel();
        let mine = inbox.clone();
        std::thread::spawn(move || run(&mine, &tx, &ctx, start));
        Worker { inbox, out }
    }
    fn put(&self, f: impl FnOnce(&mut Inbox)) {
        // Упавший поток оставляет замок «отравленным», но данные под ним целы.
        f(&mut self.inbox.0.lock().unwrap_or_else(|e| e.into_inner()));
        self.inbox.1.notify_one();
    }
    pub fn model(&self, id: u64, w: Want) {
        self.put(|i| i.model = Some((id, w)));
    }
    pub fn look(&self, id: u64, l: Look) {
        self.put(|i| i.look = Some((id, l)));
    }
}

fn run(inbox: &(Mutex<Inbox>, Condvar), tx: &Sender<Out>, ctx: &Context, start: Start) {
    let send = |o: Out| {
        let ok = tx.send(o).is_ok();
        ctx.request_repaint();
        ok
    };
    // Сбой при разборе одной модели не должен отключать просмотр остальных.
    let guard = |f: &mut dyn FnMut() -> Result<(), String>| std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err(t!("Внутренняя ошибка просмотра. Подробности в crash.log").into()));
    let mut p = match start() {
        Ok(p) => p,
        Err(e) => {
            send(Out::Off(e));
            return;
        }
    };
    let mut ready = 0;
    loop {
        let (model, look) = {
            let mut i = inbox.0.lock().unwrap_or_else(|e| e.into_inner());
            while !i.quit && i.model.is_none() && i.look.is_none() {
                i = inbox.1.wait(i).unwrap_or_else(|e| e.into_inner());
            }
            if i.quit {
                return;
            }
            // Сначала модель: кадр прежней уже никому не нужен.
            let m = i.model.take();
            (m.clone(), if m.is_none() { i.look.take() } else { None })
        };
        if let Some((id, w)) = model {
            let mut r = Err(String::new());
            if let Err(e) = guard(&mut || {
                r = p.load(&w);
                Ok(())
            }) {
                r = Err(e);
            }
            ready = if r.is_ok() { id } else { 0 };
            if !send(Out::Model(id, r)) {
                return;
            }
        }
        if let Some((id, l)) = look.filter(|x| x.0 == ready) {
            let mut r = Err(String::new());
            if let Err(e) = guard(&mut || {
                r = p.frame(&l);
                Ok(())
            }) {
                r = Err(e);
            }
            if !send(Out::Frame(id, l, r)) {
                return;
            }
        }
    }
}

/// Рисование через Direct3D 11 по файлам игры из папки `data`.
pub fn real(data: PathBuf, plugins: Vec<String>) -> Start {
    Box::new(move || start(&data, &plugins))
}

#[cfg(not(windows))]
fn start(_: &Path, _: &[String]) -> Result<Box<dyn Painter>, String> {
    Err(t!("Просмотр моделей работает только в Windows").into())
}

/// Файлы игры и видеокарта. Последнее — замечание, если шейдеров игры нет.
#[cfg(windows)]
pub fn device(data: &Path, plugins: &[String]) -> Result<(Assets, fk_render::Renderer, Option<String>), String> {
    use fk_core::log;
    let assets = fk_model::assets::Assets::open(data, plugins);
    assets.warnings.iter().for_each(|w| log::warn(w));
    // Шейдеры игры лежат в её же папке. Без них просмотр работает, но картинка проще.
    let bsa = data.join("Skyrim - Shaders.bsa");
    let pack = fk_core::bsa::Bsa::open(&bsa).and_then(|b| b.read("shadersfx\\shaders011.fxp")).and_then(|f| f.ok_or_else(|| anyhow::anyhow!(t!("в архиве нет shaders011.fxp")))).and_then(fk_render::fxp::Pack::read);
    let (pack, note) = match pack {
        Ok(p) => (Some(Arc::new(p)), None),
        Err(e) => {
            log::warn(tf!("шейдеры игры: {e:#}"));
            (None, Some(t!("Шейдеры игры не прочитаны: картинка упрощённая").to_string()))
        }
    };
    let r = fk_render::Renderer::new(false, pack.clone()).or_else(|e| {
        log::warn(tf!("видеокарта: {e:#}; рисую без неё"));
        fk_render::Renderer::new(true, pack)
    }).map_err(|e| tf!("Просмотр недоступен: {e:#}"))?;
    log::info(tf!("просмотр моделей: {}, файлов в архивах {}", r.adapter, assets.len()));
    Ok((assets, r, note))
}

#[cfg(windows)]
fn start(data: &Path, plugins: &[String]) -> Result<Box<dyn Painter>, String> {
    let (assets, r, note) = device(data, plugins)?;
    Ok(Box::new(Direct { assets, r, model: None, light: Default::default(), note, last: None, motion: None, player: None, fall: None, bones: None }))
}

#[cfg(windows)]
struct Direct {
    assets: fk_model::assets::Assets,
    r: fk_render::Renderer,
    model: Option<fk_render::Model>,
    light: fk_render::lighting::Light,
    note: Option<String>,
    /// Что показано сейчас: смена движения не требует загружать модель заново.
    last: Option<(Want, Info)>,
    motion: Option<Motion>,
    player: Option<Player>,
    fall: Option<Fall>,
    /// Скелет NPC: по нему кости следуют за телами.
    bones: Option<Skeleton>,
}
#[cfg(windows)]
impl Painter for Direct {
    fn load(&mut self, w: &Want) -> Result<Info, String> {
        use fk_model::assets::{Assets, Source};
        if let (Some((old, info)), true) = (&self.last, self.model.is_some()) {
            if (Want { motion: None, ..old.clone() }) == (Want { motion: None, ..w.clone() }) {
                let mut i = info.clone();
                self.begin(w, &mut i);
                return Ok(i);
            }
        }
        self.last = None;
        self.model = None;
        self.motion = None;
        self.player = None;
        self.fall = None;
        self.bones = None;
        let path = Assets::normal(&w.path, "meshes");
        let source = match self.assets.find(&path) {
            Some(Source::Loose(_)) => t!("отдельный файл").to_string(),
            Some(Source::Archive(a)) => a,
            None => return Err(tf!("Модели нет ни в папке Data, ни в подключённых архивах: {path}")),
        };
        let mut notes: Vec<String> = self.note.iter().cloned().collect();
        let mut made = HashMap::new();
        let mut s = match &w.actor {
            Some(a) => {
                let (s, n, m) = figure(&self.assets, a)?;
                notes.extend(n);
                made = m;
                s
            }
            None => {
                let n = open(&self.assets, &path)?;
                let mut s = Scene::new(&n);
                if let Some(w) = &w.water {
                    s.pour(w);
                }
                self.player = if w.wires || w.fall { Some(Player::any(n, &mut s)) } else { Player::new(n, &mut s) };
                s
            }
        };
        s.grass = w.grass;
        notes.extend(swap(&mut s, &w.swaps).into_iter().map(|x| tf!("Замена текстур: в модели нет формы «{x}»")));
        // Тела: у NPC — из скелета, у предмета — из самой модели.
        let solids = self.solids(w, &path);
        let home = Camera::around(&s);
        let (solid, falls) = (describe(&solids), solids.free());
        if w.wires {
            net(&mut s, &solids, w.actor.is_some());
        }
        if w.fall && falls {
            let floor = fk_render::camera::bounds(&s).map_or(0.0, |b| b.0[2]);
            // Предмет приподнят и падает; NPC просто перестаёт стоять.
            let lift = if w.actor.is_some() { 0.0 } else { home.radius * 0.6 };
            self.fall = Fall::new(solids, floor, lift);
            let k = home.radius * 1.5;
            let [x, y, _] = home.target;
            s.sketch(t!("Пол"), Transform::default(), vec![[x - k, y - k, floor], [x + k, y - k, floor], [x + k, y + k, floor], [x - k, y + k, floor]], vec![[0, 1, 2], [0, 2, 3]], [0.16, 0.17, 0.19, 1.0], Default::default());
        }
        let a = &self.assets;
        let m = self.r.load(&s, |p| { let p = Assets::normal(p, "textures"); made.get(&p).cloned().or_else(|| a.read(&p).ok().flatten()) }).map_err(|e| format!("{path}: {e:#}"))?;
        notes.extend(m.missing.iter().map(|x| tf!("Текстура {x}")));
        // Без шейдеров игры запасной используется всегда: повторять это для каждой формы незачем.
        if self.note.is_none() {
            notes.extend(m.plain.iter().map(|x| tf!("Упрощённая поверхность {x}")));
        }
        notes.extend(s.notes.iter().cloned());
        let motions = match (&w.actor, &self.player) {
            (Some(a), _) => motions(&self.assets, a),
            (_, Some(p)) => p.sequences().iter().map(|x| x.1.to_string()).collect(),
            _ => vec![],
        };
        let i = Info { motions: motions.into(), playing: None, live: self.fall.is_some() || self.player.as_ref().is_some_and(|p| p.free()), solid, falls, home, source, shapes: s.meshes.len(), triangles: s.meshes.iter().map(|m| m.tris.len()).sum(), notes };
        self.light = fk_render::lighting::Light::behind(&i.home);
        self.model = Some(m);
        self.last = Some((w.clone(), i.clone()));
        let mut i = i;
        self.begin(w, &mut i);
        Ok(i)
    }
    fn frame(&mut self, l: &Look) -> Result<Vec<u8>, String> {
        let m = self.model.as_mut().ok_or(t!("модель не загружена"))?;
        if let Some(x) = &self.motion {
            m.pose(&x.at(l.time));
        }
        if let Some(f) = &mut self.fall {
            let at = f.at(l.time);
            if let Some(b) = &self.bones {
                m.pose(&b.fallen(&at.iter().map(|x| (x.1.to_string(), x.2)).collect()));
            } else if let Some(p) = &mut self.player {
                p.hold(at.iter().map(|x| (x.0, x.2)).collect());
            }
        }
        if let Some(p) = &mut self.player {
            self.r.play(m, &p.at(l.time, l.cam.axes()), &l.cam).map_err(|e| tf!("Кадр не нарисован: {e:#}"))?;
        }
        self.r.frame(m, &l.cam, &self.light, l.size.0, l.size.1, BACK).map_err(|e| tf!("Кадр не нарисован: {e:#}"))
    }
}
/// Тела словами.
pub fn describe(s: &Solids) -> String {
    if s.all.is_empty() {
        return String::new();
    }
    let mut t = tf!("тел {}", s.all.len());
    if !s.joints.is_empty() {
        t += &tf!(", сочленений {}", s.joints.len());
    }
    t + &if s.free() { tf!(", масса {:.1}", s.mass()).replace('.', ",") } else { t!(", неподвижно").into() }
}

/// Каркасы всех тел: жёлтые могут падать, синие закреплены. `named` — тела следуют за костями скелета.
pub fn net(s: &mut Scene, solids: &Solids, named: bool) {
    for x in &solids.all {
        // Каркас рисуется без света, это треть яркости.
        let color = if x.rigid.free() { [2.8, 2.4, 0.3, 1.0] } else { [0.8, 2.2, 2.8, 1.0] };
        let (v, tris) = fk_physics::wire(x);
        // Номера вершин при рисовании двухбайтовые: большая сетка делится.
        for part in tris.chunks(20_000) {
            let mut new = std::collections::HashMap::new();
            let mut pos = vec![];
            let t = part.iter().map(|t| t.map(|i| *new.entry(i).or_insert_with(|| { pos.push(v[i as usize]); pos.len() as u16 - 1 }))).collect();
            s.sketch(&x.name, x.home, pos, t, color, At { block: x.node, wire: true, ..Default::default() });
            if named {
                s.meshes.last_mut().unwrap().hang = Some((x.name.clone(), Transform::default()));
            }
        }
    }
}

#[cfg(windows)]
impl Direct {
    fn solids(&mut self, w: &Want, path: &str) -> Solids {
        let none = Default::default();
        let Some(a) = &w.actor else {
            let own;
            let nif = match &self.player {
                Some(p) => p.nif(),
                None => match open(&self.assets, path) {
                    Ok(n) => { own = n; &own }
                    Err(_) => return none,
                },
            };
            let (at, _) = fk_model::scene::walk(nif, &Default::default(), &Default::default(), &Default::default());
            return Solids::new(nif, &at);
        };
        let Ok(nif) = open(&self.assets, &Assets::normal(&a.skeleton, "meshes")) else { return none };
        let bones = Skeleton::new(&nif);
        // Падение начинается из обычной стойки.
        let all = motions(&self.assets, a);
        let pose = stand(&all, a.female).and_then(|n| motion(&self.assets, a, n).ok()).map_or(bones.rest.clone(), |m| m.at(0.0));
        let at: Vec<Option<Transform>> = nif.blocks.iter().map(|b| if let fk_model::nif::Block::Node { av, .. } = b { pose.get(&av.o.name.to_lowercase()).copied() } else { None }).collect();
        self.bones = Some(bones);
        Solids::new(&nif, &at)
    }
    /// Включить движение, о котором просит окно.
    fn begin(&mut self, w: &Want, i: &mut Info) {
        if let Some(f) = &mut self.fall {
            // Сколько падать: пока всё не ляжет, но не дольше десяти секунд, и ещё секунда посмотреть.
            let long = (1..=20).map(|k| k as f32 / 2.0).find(|t| {
                f.at(*t);
                f.still()
            }).unwrap_or(10.0);
            i.playing = Some((String::new(), long + 1.0));
            return;
        }
        if let Some(a) = &w.actor {
            self.motion = self.start(a, w.motion.as_deref(), i);
        } else if let Some(p) = &mut self.player {
            let name = w.motion.as_deref().filter(|n| !n.is_empty());
            // У вспышки имени нет, есть только длительность.
            i.playing = p.choose(name).zip(name).map(|(long, n)| (n.to_string(), long)).or(p.once().map(|t| (String::new(), t)));
        }
    }
    /// Включить движение; о неудаче — замечание, модель при этом остаётся в обычной позе.
    fn start(&mut self, a: &Actor, want: Option<&str>, i: &mut Info) -> Option<Motion> {
        let m = self.model.as_mut()?;
        let name = match want {
            Some(n) => n.to_string(),
            None => stand(&i.motions, a.female)?.clone(),
        };
        let got = if name.is_empty() { None } else { Some(motion(&self.assets, a, &name)) };
        match got {
            Some(Ok(x)) => {
                m.pose(&x.at(0.0));
                i.playing = Some((name, x.clip.duration));
                Some(x)
            }
            other => {
                if let Some(Err(e)) = other {
                    i.notes.push(e);
                }
                if let Ok(n) = open(&self.assets, &Assets::normal(&a.skeleton, "meshes")) {
                    m.pose(&Skeleton::new(&n).rest);
                }
                None
            }
        }
    }
}
#[cfg(windows)]
const BACK: [f32; 4] = [0.16, 0.17, 0.19, 1.0];

pub fn open(assets: &Assets, path: &str) -> Result<Nif, String> {
    let b = assets.read(path).map_err(|e| format!("{path}: {e:#}"))?.ok_or_else(|| tf!("{path}: файла нет"))?;
    Nif::read(&b).map_err(|e| format!("{path}: {e:#}"))
}

/// Движение, готовое к показу.
pub struct Motion {
    places: Skeleton,
    bones: hkx::Skeleton,
    pub clip: hkx::Clip,
}
impl Motion {
    pub fn at(&self, time: f32) -> body::Places {
        self.places.pose(&self.bones, &self.clip, time)
    }
}

/// Папка существа: в ней лежат и скелет, и движения.
fn home(skeleton: &str) -> Option<String> {
    let p = Assets::normal(skeleton, "meshes");
    Some(p.rsplitn(3, '\\').nth(2)?.to_string())
}

/// Все движения существа, пути от его папки `animations`.
pub fn motions(assets: &Assets, a: &Actor) -> Vec<String> {
    let Some(dir) = home(&a.skeleton).map(|d| format!("{d}\\animations\\")) else { return vec![] };
    assets.list(&dir, ".hkx").into_iter().map(|p| p[dir.len()..].to_string()).collect()
}

/// Стойка, в которой NPC показывается сразу.
pub fn stand(all: &[String], female: bool) -> Option<&String> {
    let find = |n: &str| all.iter().find(|x| x.as_str() == n);
    // У людей общей стойки нет: она своя у каждого пола.
    find(if female { "female\\mt_idle.hkx" } else { "male\\mt_idle.hkx" }).or_else(|| ["mt_idle.hkx", "idle.hkx", "mtidle.hkx", "mainidle.hkx"].into_iter().find_map(find)).or_else(|| all.iter().filter(|x| x.contains("idle")).min_by_key(|x| (x.len(), x.as_str())))
}

/// Прочитать движение вместе со скелетом Havok, к костям которого оно привязано.
pub fn motion(assets: &Assets, a: &Actor, name: &str) -> Result<Motion, String> {
    let read = |p: &str| -> Result<hkx::Hkx, String> {
        let b = assets.read(p).map_err(|e| format!("{p}: {e:#}"))?.ok_or_else(|| tf!("{p}: файла нет"))?;
        hkx::Hkx::read(&b).map_err(|e| format!("{p}: {e:#}"))
    };
    let nif = Assets::normal(&a.skeleton, "meshes");
    let places = Skeleton::new(&open(assets, &nif)?);
    let hk = format!("{}.hkx", nif.strip_suffix(".nif").unwrap_or(&nif));
    // Рядом с основным скелетом в файле лежит упрощённый, для физики. У зверорас своего файла нет: подходит соседний,
    // в котором больше всего знакомых костей.
    let files = if assets.find(&hk).is_some() { vec![hk.clone()] } else { assets.list(&nif[..nif.rfind('\\').map_or(0, |i| i + 1)], ".hkx") };
    let known = |s: &hkx::Skeleton| s.bones.iter().filter(|b| places.rest.contains_key(&b.name.to_lowercase())).count();
    let bones = files.iter().filter_map(|f| read(f).ok()).flat_map(|h| h.skeletons).max_by_key(known).filter(|s| known(s) > 0).ok_or_else(|| tf!("{hk}: скелета Havok нет"))?;
    let path = format!("{}\\animations\\{name}", home(&a.skeleton).unwrap_or_default());
    let clip = read(&path)?.clips.into_iter().next().ok_or_else(|| tf!("{path}: движения нет"))?;
    Ok(Motion { places, bones, clip })
}

/// NPC целиком: тело, одежда и голова на скелете расы. Второе — чего не хватило.
/// Фигура, замечания и сделанные по ходу картинки: путь → содержимое.
pub type Figure = (Scene, Vec<String>, HashMap<String, Vec<u8>>);
pub fn figure(assets: &Assets, a: &Actor) -> Result<Figure, String> {
    let bones = Skeleton::new(&open(assets, &Assets::normal(&a.skeleton, "meshes"))?);
    let mut notes = a.notes.clone();
    let mut all = Scene::default();
    let mut add = |part: &Part, ready: Option<Nif>, hidden: u32, notes: &mut Vec<String>| {
        let mut s = match ready.map_or_else(|| open(assets, &Assets::normal(&part.path, "meshes")), Ok) {
            Ok(n) => Scene::new(&n),
            Err(e) => {
                notes.push(e);
                return;
            }
        };
        if let Some(t) = &part.thin {
            match open(assets, &Assets::normal(t, "meshes")) {
                Ok(n) => notes.extend(body::blend(&mut s, &Scene::new(&n), a.weight).into_iter().map(|x| tf!("{}: «{x}» не меняется с весом", part.path))),
                Err(e) => notes.push(e),
            }
        }
        body::paint(&mut s, a.skin, a.hair, part.skin.as_ref());
        let missed = swap(&mut s, &part.swaps);
        if !missed.is_empty() {
            let have: Vec<&str> = s.meshes.iter().map(|m| m.name.as_str()).collect();
            notes.push(tf!("{}: в модели нет формы «{}», есть «{}»", part.from, missed.join("», «"), have.join("», «")));
        }
        let lost = bones.dress(&mut s);
        if !lost.is_empty() {
            notes.push(tf!("{}: в скелете нет костей {}", part.path, lost.join(", ")));
        }
        s.meshes.iter_mut().for_each(|m| body::hide(m, hidden));
        s.meshes.retain(|m| !m.tris.is_empty());
        all.meshes.append(&mut s.meshes);
        notes.append(&mut s.notes);
    };
    a.parts.iter().for_each(|p| add(p, None, p.hidden, &mut notes));
    let face = Part { path: a.face.clone(), ..Default::default() };
    let file = if a.face.is_empty() { None } else { assets.read(&Assets::normal(&a.face, "meshes")).ok().flatten() };
    let mut made = HashMap::new();
    // Готовый файл чужого NPC верен; у своего запись могла измениться после его создания.
    let shop = Shop::new(assets);
    let fresh = a.sheet.as_ref().filter(|_| file.is_none() || a.mine).and_then(|f| match shop.head(f) {
        Ok(b) => file.as_ref().is_none_or(|x| facegen::apart(x, &b.nif).is_none_or(|d| d > 0.1)).then_some((f, b)),
        Err(e) => {
            notes.push(tf!("Голова по записи не собралась: {e:#}"));
            None
        }
    });
    match (fresh, file) {
        (Some((f, b)), file) => {
            notes.push(if file.is_some() { t!("Файл FaceGen не совпадает с записью: показано лицо по записи. Обновить файл: «Запись → Лица NPC»") } else { t!("Нет файла FaceGen: лицо собрано по записи. Создать файл: «Запись → Лица NPC»") }.into());
            notes.extend(b.notes);
            let (dots, n) = shop.skin(f);
            notes.extend(n);
            made.insert(f.tint(), facegen::pack_plain(&dots));
            match Nif::read(&b.nif) {
                Ok(n) => add(&face, Some(n), a.covered, &mut notes),
                Err(e) => notes.push(tf!("Собранная голова не читается: {e:#}")),
            }
        }
        (None, Some(_)) => add(&face, None, a.covered, &mut notes),
        (None, None) if !a.head.is_empty() => {
            notes.push(t!("Нет файла FaceGen: голова собрана из общих частей, без черт лица этого NPC").into());
            a.head.iter().for_each(|p| add(p, None, a.covered, &mut notes));
        }
        _ => {}
    }
    if all.meshes.is_empty() {
        return Err(tf!("У NPC нет ни одной модели\n{}", notes.join("\n")));
    }
    all.notes = vec![];
    Ok((all, notes, made))
}

/// Подставить текстуры из записи. Возвращает формы, которых в модели нет.
pub fn swap(s: &mut Scene, swaps: &[Swap]) -> Vec<String> {
    let mut missed = vec![];
    for w in swaps {
        // Имена в модели могут повторяться: тогда форму выбирает номер.
        let name = w.shape.to_lowercase();
        let same: Vec<usize> = s.meshes.iter().enumerate().filter(|(_, m)| m.name.to_lowercase() == name).map(|x| x.0).collect();
        // В старых записях имя формы бывает прежним, а номер верным («horse:0» вместо «HorseBody:0»).
        let by_index = usize::try_from(w.index).ok().filter(|i| *i < s.meshes.len());
        let hit = same.iter().find(|i| **i as i32 == w.index).or(same.first()).copied().or(by_index);
        let Some(m) = hit.map(|i| &mut s.meshes[i]) else {
            missed.push(w.shape.clone());
            continue;
        };
        if let Material::Lighting { textures, .. } = &mut m.material {
            body::put(textures, &w.textures);
        }
    }
    missed
}

#[cfg(test)]
mod tests {
    use super::*;
    use fk_model::nif::{Lighting, Transform, Verts};
    use fk_model::scene::{Material, Mesh, Scene};
    #[test]
    fn a_calm_stand_is_chosen() {
        let v = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let man = v(&["female\\mt_idle.hkx", "idlehoe.hkx", "male\\mt_idle.hkx", "mt_run.hkx"]);
        assert_eq!((stand(&man, true), stand(&man, false)), (Some(&man[0]), Some(&man[2])));
        let falmer = v(&["attack.hkx", "idle_a.hkx", "mtidle.hkx"]);
        assert_eq!(stand(&falmer, true), Some(&falmer[2]));
        assert_eq!((stand(&v(&["run.hkx"]), false), stand(&v(&["sit_idle_long.hkx", "h2hidle.hkx"]), false).cloned()), (None, Some("h2hidle.hkx".into())));
    }
    #[test]
    fn textures_from_the_record_replace_those_of_the_model() {
        let mesh = |n: &str| Mesh { name: n.into(), world: Transform::default(), verts: Verts::default(), tris: vec![], material: Material::Lighting { p: Lighting::default(), textures: vec!["старая".into(), "старая_n".into()] }, alpha: None, bones: vec![], parts: vec![], billboard: None, hang: None, at: Default::default() };
        let mut s = Scene { meshes: vec![mesh("Лезвие"), mesh("Лезвие"), mesh("Рукоять")], notes: vec![], hangs_on: None, grass: false };
        let set = |c: &str, mask: &str| { let mut t: [String; 8] = Default::default(); t[0] = c.into(); t[2] = mask.into(); t };
        let missed = swap(&mut s, &[Swap { shape: "лезвие".into(), index: 1, textures: set("новая", "маска") }, Swap { shape: "Нет".into(), index: 7, textures: set("x", "") }, Swap { shape: "ручка:2".into(), index: 2, textures: set("обмотка", "") }]);
        let tex = |i: usize| if let Material::Lighting { textures, .. } = &s.meshes[i].material { textures.clone() } else { vec![] };
        assert_eq!((missed, tex(0), &tex(1)[..2], tex(1)[5].as_str()), (vec!["Нет".to_string()], vec!["старая".to_string(), "старая_n".into()], &["новая".to_string(), "старая_n".into()][..], "маска"));
        assert_eq!(tex(2)[0], "обмотка", "имя прежнее, а номер верный");
    }
}
