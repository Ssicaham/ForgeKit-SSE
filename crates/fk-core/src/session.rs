//! Сессия: загруженный порядок плагинов, активный плагин, правки с отменой, сохранение.
use crate::edit::{self, Bulk, Op};
use crate::plugin::*;
use crate::schema::{schema, RecordDef, Ty};
use crate::strings::{table_of, Strings, Table};
use crate::tree::{self, Cx, Decoded, Kind, Node, Val};
use crate::{sig_str, Sig};
use anyhow::{bail, ensure, Context, Result};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// Глобальный идентификатор записи: номер плагина-владельца << 32 | 24-битный id.
pub type Key = u64;

pub fn key(plugin: u16, id: u32) -> Key {
    (plugin as u64) << 32 | (id & 0xFF_FFFF) as u64
}
pub fn key_plugin(k: Key) -> u16 {
    (k >> 32) as u16
}
pub fn key_id(k: Key) -> u32 {
    k as u32
}

/// Записи, которых слишком много для списка объектов: они индексируются, но не показываются.
const HIDDEN: &[&[u8; 4]] = &[
    b"REFR", b"ACHR", b"PGRE", b"PMIS", b"PARW", b"PBEA", b"PFLA", b"PCON", b"PBAR", b"PHZD", b"LAND", b"NAVM", b"NAVI",
    b"INFO", b"PGRD",
];

pub struct PluginInfo {
    pub name: String,
    pub path: PathBuf,
    pub header: Header,
    pub masters: Vec<u16>,
    pub strings: Strings,
    pub bytes: Bytes,
    pub body: usize,
    /// Начало FormID в игре: «05» или «FE001».
    pub prefix: String,
}
impl PluginInfo {
    pub fn localized(&self) -> bool {
        self.header.h.flags & F_LOCALIZED != 0
    }
    pub fn light(&self) -> bool {
        is_light(&self.name, self.header.h.flags)
    }
}
pub fn is_light(name: &str, flags: u32) -> bool {
    flags & F_LIGHT != 0 || name.to_lowercase().ends_with(".esl")
}

#[derive(Clone, Copy)]
pub struct Entry {
    pub key: Key,
    /// Запись, внутри группы которой лежит эта (мир, ячейка, тема), или NO_PARENT.
    pub parent: Key,
    pub kind: u8,
    pub plugin: u16,
    pub sig: Sig,
    pub off: u32,
}

pub const NO_PARENT: Key = u64::MAX;

/// Записи, которые мастер-файл обязан перечислять в ONAM, если переопределяет их.
const ONAM_SIGS: &[&[u8; 4]] = &[b"NAVM", b"LAND", b"REFR", b"PGRE", b"PMIS", b"ACHR", b"PARW", b"PBEA", b"PFLA", b"PCON", b"PBAR", b"PHZD"];
/// Размещённые объекты и миры: создание и копирование появятся вместе с окном мира.
pub(crate) const WORLD_SIGS: &[&[u8; 4]] = &[b"REFR", b"ACHR", b"PGRE", b"PMIS", b"PARW", b"PBEA", b"PFLA", b"PCON", b"PBAR", b"PHZD", b"WRLD"];

/// Почему записи этого типа нельзя создать с нуля. `None` — можно.
pub fn no_create(sig: Sig) -> Option<&'static str> {
    if sig == *b"INFO" {
        Some(t!("реплики создаются внутри темы диалога"))
    } else if WORLD_SIGS.contains(&&sig) {
        Some(if sig == *b"WRLD" { t!("новый мир создаётся в панели «Ячейки»") } else { t!("объекты размещаются в окне мира: перетащите туда запись") })
    } else if matches!(&sig, b"CLDC" | b"HAIR" | b"PWAT" | b"RGDL" | b"SCOL" | b"SCPT") {
        Some(t!("остаток прежних игр: Skyrim записи этого типа не использует"))
    } else if !schema().editable(sig) {
        Some(t!("этот тип доступен только для просмотра"))
    } else {
        None
    }
}

/// Неизменяемая часть сессии: всё, кроме активного плагина. Доступна фоновым потокам.
pub struct Base {
    pub plugins: Vec<PluginInfo>,
    pub entries: Vec<Entry>,
    /// Пары (родитель, вложенная запись) по возрастанию.
    nested: Vec<(Key, Key)>,
    /// Внешние ячейки по миру и координатам; заполняется при первом обращении.
    pub(crate) grid: std::sync::OnceLock<FxHashMap<(Key, i32, i32), Key>>,
    /// Главные навмеши ячеек по картам плагинов.
    pub(crate) mains: std::sync::OnceLock<FxHashMap<Key, bool>>,
}
impl Base {
    pub fn children(&self, k: Key) -> impl Iterator<Item = Key> + '_ {
        let a = self.nested.partition_point(|x| x.0 < k);
        self.nested[a..].iter().take_while(move |x| x.0 == k).map(|x| x.1)
    }
    pub fn versions(&self, k: Key) -> &[Entry] {
        let a = self.entries.partition_point(|e| e.key < k);
        let n = self.entries[a..].iter().take_while(|e| e.key == k).count();
        &self.entries[a..a + n]
    }
    pub fn rec(&self, e: &Entry) -> Rec {
        let b = &self.plugins[e.plugin as usize].bytes;
        let o = e.off as usize;
        Rec { h: RecHeader::read(&b[o..]), payload: b[o + 24..o + 24 + u32at(b, o + 4) as usize].into() }
    }
    pub fn payload(&self, e: &Entry) -> (RecHeader, &[u8]) {
        let b = &self.plugins[e.plugin as usize].bytes;
        let o = e.off as usize;
        (RecHeader::read(&b[o..]), &b[o + 24..o + 24 + u32at(b, o + 4) as usize])
    }
    pub fn global(&self, plugin: u16, form: u32) -> Option<Key> {
        (form != 0).then(|| {
            let m = &self.plugins[plugin as usize].masters;
            key(m.get((form >> 24) as usize).copied().unwrap_or(plugin), form)
        })
    }
    fn sig_of(&self, k: Key) -> Option<Sig> {
        self.versions(k).last().map(|e| e.sig)
    }
}

#[derive(Clone)]
pub struct Row {
    pub key: Key,
    pub sig: Sig,
    pub edid: Arc<str>,
    pub name: Arc<str>,
    /// «editorid\nимя» в нижнем регистре — для поиска.
    pub lower: Arc<str>,
    pub plugin: u16,
    pub versions: u16,
    pub alive: bool,
    /// Есть в активном плагине.
    pub active: bool,
}

#[derive(Clone)]
pub enum Slot {
    Group(GroupHeader, Option<Key>, Vec<Slot>),
    Rec(Key),
}

/// Где искать своё: кто лежал внутри записи и какие свои ячейки стояли в клетке. Сюда только дописывают, поэтому
/// отмене здесь делать нечего; найденное проверяется по самим записям.
#[derive(Clone, Default)]
struct Nests {
    kids: Arc<FxHashMap<Key, Arc<FxHashSet<Key>>>>,
    grid: Arc<FxHashMap<(i32, i32), Vec<Key>>>,
}
impl Nests {
    fn kid(&mut self, up: Key, k: Key) {
        if !self.kids.get(&up).is_some_and(|v| v.contains(&k)) {
            Arc::make_mut(Arc::make_mut(&mut self.kids).entry(up).or_default()).insert(k);
        }
    }
    fn cell(&mut self, k: Key, r: &Rec) {
        let mut at = None;
        r.subs().iter().flatten().filter(|s| s.sig == *b"XCLC" && s.data.len() >= 8).for_each(|s| at = Some((u32at(&s.data, 0) as i32, u32at(&s.data, 4) as i32)));
        if let Some(g) = at.filter(|g| !self.grid.get(g).is_some_and(|v| v.contains(&k))) {
            Arc::make_mut(&mut self.grid).entry(g).or_default().push(k);
        }
    }
}

/// Большие таблицы лежат за `Arc`: снимок сессии для фоновой работы ничего не копирует,
/// а копия появляется при первой правке, если снимок ещё жив.
#[derive(Clone)]
pub struct Active {
    pub idx: u16,
    pub header: Header,
    /// Номера плагинов-мастеров в порядке заголовка.
    pub masters: Vec<u16>,
    pub records: Arc<FxHashMap<Key, Arc<Rec>>>,
    nests: Nests,
    slots: Arc<Vec<Slot>>,
    /// Вложенность: запись → (родитель, вид группы).
    parents: Arc<FxHashMap<Key, (Key, u8)>>,
    /// Реплики, какими они были в файле: место по порядку и ссылка на предыдущую.
    pub(crate) infos: Arc<FxHashMap<Key, (u32, PrevInfo)>>,
    /// Изменённые и новые тексты локализованного плагина поверх `langs`.
    pub text: Arc<Texts>,
    /// Сменившие номер записи: каким был ключ при загрузке → каков сейчас.
    renamed: Arc<FxHashMap<Key, Key>>,
    /// Все найденные языки; первый — тот, что виден и правится.
    langs: Arc<Vec<(String, Strings)>>,
    /// Состояние файла на момент загрузки/сохранения: защита от чужих правок.
    stamp: Stamp,
}

/// Ссылка реплики на предыдущую (PNAM): поля нет, стоит ноль («первая») или указана запись.
/// В `Skyrim.esm` поля нет ни у одной реплики: там порядок задаёт сам файл.
pub type PrevInfo = Option<Option<Key>>;

/// Время изменения и размер файла.
pub type Stamp = Option<(SystemTime, u64)>;
pub type Texts = FxHashMap<u32, (Table, String)>;

/// То, что меняется вместе с записями и откатывается одной отменой.
#[derive(Clone, PartialEq)]
struct State {
    header: Header,
    masters: Vec<u16>,
    text: Arc<Texts>,
    renamed: Arc<FxHashMap<Key, Key>>,
}

struct Change {
    key: Key,
    before: Option<Arc<Rec>>,
    after: Option<Arc<Rec>>,
}
pub struct Step {
    /// Не повторяется за сеанс: по нему узнаём, сохранено ли текущее состояние.
    id: u64,
    pub label: String,
    changes: Vec<Change>,
    /// Записи, сменившие владельца: ячейку или группу постоянных. Было и стало.
    moves: Vec<(Key, Up, Up)>,
    before: State,
    after: State,
    /// Момент создания: для склейки последовательных правок одного поля.
    merge: Option<String>,
}

/// Владелец записи и вид группы.
type Up = Option<(Key, u8)>;

#[derive(Default)]
struct Tx {
    before: FxHashMap<Key, Option<Arc<Rec>>>,
    ups: FxHashMap<Key, Up>,
    /// Записи, у которых изменился только текст.
    touched: FxHashSet<Key>,
}

pub struct Session {
    pub base: Arc<Base>,
    pub active: Active,
    pub rows: Arc<Vec<Row>>,
    row_of: Arc<FxHashMap<Key, u32>>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    /// Шаг, на котором плагин записан на диск; 0 — состояние при загрузке, `None` — такого больше нет.
    saved_at: Option<u64>,
    last_step: u64,
    tx: Option<Tx>,
    /// Растёт при каждом изменении данных: ключ для кэшей интерфейса.
    pub revision: u64,
    /// Навмеши, сведения о которых запишутся в карту в конце большой правки.
    pub(crate) nav_later: Option<FxHashSet<Key>>,
    pub warnings: Vec<String>,
    /// Чем правка мира отличается от CK.
    pub rules: crate::place::Rules,
}

/// Неизменяемая копия сессии на момент создания.
pub struct Snapshot {
    s: Session,
    at: u64,
}
impl std::ops::Deref for Snapshot {
    type Target = Session;
    fn deref(&self) -> &Session {
        &self.s
    }
}
impl Snapshot {
    /// Записать файлы. Итог нужно передать в `Session::saved`.
    pub fn save(&self, backups: &Path, force: bool) -> Result<Saved> {
        let (backup, stamp, notes) = self.s.write_files(backups, force)?;
        Ok(Saved { backup, notes, stamp, at: self.at })
    }
}
/// Копия, в которой долгая правка выполняется в фоне. Результат принимает `Session::adopt`.
pub struct Fork {
    pub s: Session,
    revision: u64,
}
/// Несохранённое состояние активного плагина из файла восстановления.
pub struct Recovered {
    pub plugin: Vec<u8>,
    pub text: Texts,
    /// Каким был файл плагина, когда его правили.
    pub stamp: Stamp,
}
pub struct Saved {
    pub backup: Option<PathBuf>,
    /// О чём стоит знать пользователю.
    pub notes: Vec<String>,
    stamp: Stamp,
    at: u64,
}

pub enum ActiveSpec {
    Existing(String),
    New { name: String, light: bool, version: f32 },
}

/// Значение правки: ссылки задаются глобальным ключом.
#[derive(Clone, Debug, PartialEq)]
pub enum EVal {
    Val(Val),
    Form(Option<Key>),
}
#[derive(Clone, Debug, PartialEq)]
pub enum EOp {
    Set(String, EVal),
    Add(String),
    Remove(String),
    AddScript(String, String),
    AddProp(String, String, u8),
}

#[derive(Default, Debug)]
pub struct BulkReport {
    pub changed: usize,
    pub skipped: usize,
    pub errors: Vec<(Key, String)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warn,
    Info,
}
#[derive(Debug, Clone)]
pub struct Issue {
    pub sev: Severity,
    pub key: Option<Key>,
    pub text: String,
}

fn scan(bytes: &[u8], body: usize, plugin: u16, masters: &[u16]) -> Result<Vec<Entry>> {
    ensure!(bytes.len() <= u32::MAX as usize, t!("файл больше 4 ГБ"));
    let mut v = vec![];
    let global = |f: u32| key(masters.get((f >> 24) as usize).copied().unwrap_or(plugin), f);
    let mut stack = vec![(NO_PARENT, 0u8)];
    walk(bytes, body, |e| {
        match e {
            // Блоки ячеек (виды 2–5) родителя не меняют.
            Ev::Group(g) if g.label_is_form() => stack.push((global(u32::from_le_bytes(g.label)), g.kind as u8)),
            Ev::Group(_) => stack.push(*stack.last().unwrap()),
            Ev::End => {
                stack.pop();
            }
            Ev::Rec { h, off, .. } => {
                let (parent, kind) = *stack.last().unwrap();
                v.push(Entry { key: global(h.form_id), parent, kind, plugin, sig: h.sig, off: off as u32 });
            }
        }
        Ok(())
    })?;
    Ok(v)
}

fn make_row(k: Key, h: &RecHeader, payload: &[u8], plugin: u16, versions: u16, active: bool, text: Option<&dyn Fn(u32) -> Option<String>>) -> Row {
    let mut edid = String::new();
    let mut name = String::new();
    let inflated;
    let data = if h.flags & F_COMPRESSED != 0 {
        inflated = inflate(payload).unwrap_or_default();
        &inflated[..]
    } else {
        payload
    };
    let _ = walk_subs(data, |s, d| {
        match &s {
            b"EDID" => edid = crate::strings::decode(cut(d)),
            b"FULL" => {
                name = match text {
                    Some(t) if d.len() == 4 => t(u32at(d, 0)).unwrap_or_default(),
                    Some(_) => String::new(),
                    None => crate::strings::decode(cut(d)),
                };
                return false;
            }
            _ => {}
        }
        true
    });
    let lower = format!("{edid}\n{name}").to_lowercase();
    Row {
        key: k, sig: h.sig, edid: edid.into(), name: name.into(), lower: lower.into(), plugin, versions, alive: true, active,
    }
}

/// PNAM реплики как записан в файле.
pub(crate) fn prev_info(h: &RecHeader, payload: &[u8]) -> Option<u32> {
    let inflated;
    let data = if h.flags & F_COMPRESSED != 0 {
        inflated = inflate(payload).unwrap_or_default();
        &inflated[..]
    } else {
        payload
    };
    let mut out = None;
    let _ = walk_subs(data, |s, d| {
        if s == *b"PNAM" && d.len() >= 4 {
            out = Some(u32at(d, 0));
        }
        out.is_none()
    });
    out
}

fn stamp(p: &Path) -> Stamp {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Официальные файлы: активными быть не могут.
pub fn is_official(name: &str) -> bool {
    let n = name.to_lowercase();
    matches!(n.as_str(), "skyrim.esm" | "update.esm" | "dawnguard.esm" | "hearthfires.esm" | "dragonborn.esm")
        || n == "_resourcepack.esl"
        || (n.starts_with("cc") && n.as_bytes().get(5..8).is_some_and(|c| c == b"sse"))
}

pub fn check_new_name(name: &str) -> Result<()> {
    let l = name.to_lowercase();
    ensure!(l.ends_with(".esp") || l.ends_with(".esl") || l.ends_with(".esm"), t!("имя должно заканчиваться на .esp, .esl или .esm"));
    ensure!(name.len() > 4 && name.trim() == name, t!("неверное имя файла"));
    ensure!(!name.chars().any(|c| "\\/:*?\"<>|".contains(c) || c.is_control()), t!("недопустимые символы в имени файла"));
    ensure!(name.is_ascii(), t!("имя плагина лучше давать латиницей: игра и другие программы не всегда читают кириллицу"));
    ensure!(!is_official(name), t!("это имя официального файла"));
    Ok(())
}

impl Session {
    /// `order` — плагины в порядке загрузки вместе со всеми мастерами.
    pub fn load(data: &Path, order: &[String], active: ActiveSpec, lang: &str) -> Result<Session> {
        Self::load_with(data, order, active, lang, None)
    }
    /// То же, но содержимое активного плагина берётся из файла восстановления, а не с диска.
    pub fn load_with(data: &Path, order: &[String], active: ActiveSpec, lang: &str, mut rec: Option<Recovered>) -> Result<Session> {
        let mut names: Vec<String> = order.to_vec();
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b) || a.to_lowercase() == b.to_lowercase();
        let new = match &active {
            ActiveSpec::Existing(n) => {
                ensure!(!is_official(n), tf!("{n} — официальный файл, менять его нельзя. Создайте новый плагин: правки лягут поверх."));
                ensure!(names.iter().any(|x| same(x, n)), tf!("активный плагин {n} не выбран для загрузки"));
                None
            }
            ActiveSpec::New { name, light, version } => {
                check_new_name(name)?;
                ensure!(!data.join(name).exists(), tf!("файл {name} уже существует — выберите его активным"));
                names.retain(|x| !same(x, name));
                names.push(name.clone());
                let mut h = Header::new(*light, *version);
                if name.to_lowercase().ends_with(".esm") {
                    h.h.flags |= F_ESM;
                }
                Some(h)
            }
        };
        ensure!(names.len() < 0xFFFF, t!("слишком много плагинов"));
        let aname = match &active {
            ActiveSpec::Existing(n) => n.clone(),
            ActiveSpec::New { name, .. } => name.clone(),
        };
        let ai = names.iter().position(|x| same(x, &aname)).unwrap();
        let bsas = crate::env::string_archives(data);
        let unsaved = rec.as_mut().map(|r| std::mem::take(&mut r.plugin));
        let mut plugins: Vec<PluginInfo> = names
            .par_iter()
            .enumerate()
            .map(|(i, name)| -> Result<PluginInfo> {
                let path = data.join(name);
                let (bytes, header, body) = if let Some(b) = unsaved.as_ref().filter(|_| i == ai) {
                    let (h, n) = Header::read(b).with_context(|| name.clone())?;
                    (Bytes::Vec(b.clone()), h, n)
                } else if i == ai && new.is_some() {
                    (Bytes::Vec(vec![]), new.clone().unwrap(), 0)
                } else {
                    // Активный файл читаем в память: отображённый Windows не даст заменить.
                    let b = if i == ai {
                        Bytes::Vec(std::fs::read(&path).with_context(|| tf!("не удалось открыть {}", path.display()))?)
                    } else {
                        Bytes::map(&path)?
                    };
                    let (h, n) = Header::read(&b).with_context(|| name.clone())?;
                    (b, h, n)
                };
                let strings = if header.h.flags & F_LOCALIZED != 0 && i != ai {
                    crate::env::load_strings(data, name, lang, &bsas).1
                } else {
                    Strings::default()
                };
                Ok(PluginInfo { name: name.clone(), path, header, masters: vec![], strings, bytes, body, prefix: String::new() })
            })
            .collect::<Result<_>>()?;

        let idx: FxHashMap<String, u16> = names.iter().enumerate().map(|(i, n)| (n.to_lowercase(), i as u16)).collect();
        let mut warnings = vec![];
        let (mut full, mut light) = (0usize, 0usize);
        for (i, p) in plugins.iter_mut().enumerate() {
            for m in &p.header.masters {
                let Some(&mi) = idx.get(&m.to_lowercase()) else { bail!(tf!("{}: не найден мастер-файл {m}", p.name)) };
                ensure!((mi as usize) < i, tf!("{}: мастер {m} должен загружаться раньше него", p.name));
                p.masters.push(mi);
            }
            p.prefix = if p.light() {
                light += 1;
                format!("FE{:03X}", light - 1)
            } else {
                full += 1;
                format!("{:02X}", full - 1)
            };
            if p.localized() && p.strings.is_empty() && i != ai {
                warnings.push(tf!("{}: не найдены таблицы строк ({lang}), названия будут пустыми", p.name));
            }
        }
        if full > 254 {
            warnings.push(tf!("обычных плагинов {full}, игра поддерживает не более 254"));
        }
        let mut langs = vec![];
        if plugins[ai].localized() {
            let first = crate::env::load_strings(data, &aname, lang, &bsas);
            ensure!(!first.1.is_empty(), tf!("{aname} хранит тексты в файлах строк, но они не найдены (Strings\\…_{lang}.strings). Без них правка испортила бы названия"));
            for l in crate::env::LANGS.iter().filter(|l| **l != first.0) {
                let t = crate::env::read_strings(data, &aname, l, &bsas);
                if !t.is_empty() {
                    langs.push((l.to_string(), t));
                }
            }
            langs.insert(0, first);
        }

        let mut entries: Vec<Entry> = plugins
            .par_iter()
            .enumerate()
            .filter(|(i, _)| *i != ai)
            .map(|(i, p)| scan(&p.bytes, p.body, i as u16, &p.masters).with_context(|| p.name.clone()))
            .collect::<Result<Vec<_>>>()?
            .concat();
        entries.par_sort_by_key(|e| (e.key, e.plugin));
        let mut nested: Vec<(Key, Key)> = entries.par_iter().filter(|e| e.parent != NO_PARENT).map(|e| (e.parent, e.key)).collect();
        nested.par_sort_unstable();
        nested.dedup();
        let base = Base { plugins, entries, nested, grid: Default::default(), mains: Default::default() };
        let mut active = Self::load_active(&base, ai as u16)?;
        active.langs = Arc::new(langs);

        let mut starts = vec![];
        for (i, e) in base.entries.iter().enumerate() {
            if (i == 0 || base.entries[i - 1].key != e.key) && !HIDDEN.contains(&&e.sig) {
                starts.push(i);
            }
        }
        let rows: Vec<Row> = starts
            .par_iter()
            .map(|&i| {
                let v = base.versions(base.entries[i].key);
                let e = v.last().unwrap();
                let (h, p) = base.payload(e);
                {
                    let pl = &base.plugins[e.plugin as usize];
                    let text = |id| pl.strings.get(id);
                    make_row(e.key, &h, p, e.plugin, v.len() as u16, false, if pl.localized() { Some(&text) } else { None })
                }
            })
            .collect();
        let row_of = rows.iter().enumerate().map(|(i, r)| (r.key, i as u32)).collect();
        let mut s = Session {
            base: Arc::new(base), active, rows: Arc::new(rows), row_of: Arc::new(row_of), undo: vec![], redo: vec![], saved_at: Some(0), last_step: 0, tx: None, nav_later: None, revision: 0, warnings,
            rules: Default::default(),
        };
        if let Some(r) = rec {
            s.active.text = Arc::new(r.text);
            s.active.stamp = r.stamp;
            s.saved_at = None;
        }
        for k in s.active.records.keys().copied().collect::<Vec<_>>() {
            s.refresh_row(k);
        }
        Ok(s)
    }

    fn load_active(base: &Base, idx: u16) -> Result<Active> {
        let p = &base.plugins[idx as usize];
        let mut records = FxHashMap::default();
        let mut parents = FxHashMap::default();
        let mut infos = FxHashMap::default();
        let mut stack: Vec<(Option<(GroupHeader, Option<Key>)>, Vec<Slot>)> = vec![(None, vec![])];
        if !p.bytes.is_empty() {
            walk(&p.bytes, p.body, |e| {
                match e {
                    Ev::Group(g) => {
                        let k = if g.label_is_form() { base.global(idx, u32::from_le_bytes(g.label)) } else { None };
                        stack.push((Some((g, k)), vec![]));
                    }
                    Ev::End => {
                        let (g, ch) = stack.pop().unwrap();
                        let (g, k) = g.unwrap();
                        stack.last_mut().unwrap().1.push(Slot::Group(g, k, ch));
                    }
                    Ev::Rec { h, payload, .. } => {
                        let k = base.global(idx, h.form_id).context(t!("запись с нулевым FormID"))?;
                        if h.sig == *b"INFO" {
                            infos.insert(k, (infos.len() as u32, prev_info(&h, payload).map(|f| base.global(idx, f))));
                        }
                        ensure!(
                            records.insert(k, Arc::new(Rec { h, payload: payload.into() })).is_none(),
                            tf!("FormID {:08X} встречается дважды — файл повреждён, исправьте его в xEdit", h.form_id
                        ));
                        let up = stack.iter().rev().find_map(|x| x.0.and_then(|(g, l)| l.map(|l| (l, g.kind as u8))));
                        if let Some(up) = up {
                            parents.insert(k, up);
                        }
                        stack.last_mut().unwrap().1.push(Slot::Rec(k));
                    }
                }
                Ok(())
            })
            .with_context(|| p.name.clone())?;
        }
        let mut nests = Nests::default();
        records.iter().filter(|(k, r): &(&Key, &Arc<Rec>)| r.h.sig == *b"CELL" && key_plugin(**k) == idx).for_each(|(k, r)| nests.cell(*k, r));
        parents.iter().for_each(|(k, up): (&Key, &(Key, u8))| nests.kid(up.0, *k));
        Ok(Active {
            nests,
            idx,
            header: p.header.clone(),
            masters: p.masters.clone(),
            records: Arc::new(records),
            slots: Arc::new(stack.pop().unwrap().1),
            parents: Arc::new(parents),
            infos: Arc::new(infos),
            text: Default::default(),
            renamed: Default::default(),
            langs: Default::default(),
            stamp: stamp(&p.path),
        })
    }

    // ───── чтение ─────

    pub fn plugin(&self, i: u16) -> &PluginInfo {
        &self.base.plugins[i as usize]
    }
    pub fn active_name(&self) -> &str {
        &self.plugin(self.active.idx).name
    }
    pub fn global(&self, plugin: u16, form: u32) -> Option<Key> {
        if plugin != self.active.idx {
            return self.base.global(plugin, form);
        }
        (form != 0).then(|| key(self.active.masters.get((form >> 24) as usize).copied().unwrap_or(plugin), form))
    }
    /// FormID в нумерации активного плагина, если владелец — он сам или его мастер.
    pub(crate) fn local(&self, k: Key) -> Option<u32> {
        let p = key_plugin(k);
        let i = if p == self.active.idx {
            self.active.masters.len()
        } else {
            self.active.masters.iter().position(|&m| m == p)?
        };
        Some((i as u32) << 24 | key_id(k))
    }
    pub fn sig_of(&self, k: Key) -> Option<Sig> {
        self.active.records.get(&k).map(|r| r.h.sig).or_else(|| self.base.sig_of(k))
    }
    pub fn exists(&self, k: Key) -> bool {
        self.sig_of(k).is_some()
    }
    /// FormID, каким его видит игра при текущем порядке загрузки.
    pub fn form_id(&self, k: Key) -> String {
        let p = &self.plugin(key_plugin(k)).prefix;
        let id = key_id(k);
        if p.len() == 5 { format!("{p}{:03X}", id & 0xFFF) } else { format!("{p}{id:06X}") }
    }
    pub fn row(&self, k: Key) -> Option<&Row> {
        self.row_of.get(&k).map(|&i| &self.rows[i as usize]).filter(|r| r.alive)
    }
    pub fn describe(&self, k: Key) -> String {
        match (self.row(k), self.sig_of(k)) {
            (Some(r), _) => format!("{} [{}:{}]", if r.edid.is_empty() { &r.name } else { &r.edid }, sig_str(r.sig), self.form_id(k)),
            (None, Some(s)) => format!("[{}:{}]", sig_str(s), self.form_id(k)),
            (None, None) => tf!("⚠ не найдено [{}]", self.form_id(k)),
        }
    }
    /// Все плагины, где есть запись, от первого к побеждающему.
    pub fn versions(&self, k: Key) -> Vec<u16> {
        let mut v: Vec<u16> = self.base.versions(k).iter().map(|e| e.plugin).collect();
        if self.active.records.contains_key(&k) {
            v.push(self.active.idx);
        }
        v
    }
    pub fn rec(&self, k: Key, plugin: u16) -> Option<Rec> {
        if plugin == self.active.idx {
            return self.active.records.get(&k).map(|r| (**r).clone());
        }
        self.base.versions(k).iter().find(|e| e.plugin == plugin).map(|e| self.base.rec(e))
    }
    pub(crate) fn winner(&self, k: Key) -> Option<u16> {
        self.versions(k).last().copied()
    }
    pub fn with_cx<T>(&self, plugin: u16, version: u16, f: impl FnOnce(&Cx) -> T) -> T {
        let sig_of = |x: u32| self.global(plugin, x).and_then(|k| self.sig_of(k));
        let text = |id: u32| self.text(plugin, id);
        f(&Cx { localized: self.plugin(plugin).localized(), text: &text, version, sig_of: &sig_of })
    }
    /// Строка локализованного плагина по номеру.
    fn text(&self, plugin: u16, id: u32) -> Option<String> {
        if plugin != self.active.idx {
            return self.plugin(plugin).strings.get(id);
        }
        self.active.text.get(&id).map(|t| t.1.clone()).or_else(|| self.active.langs.first()?.1.get(id))
    }
    /// Язык, на котором правятся тексты локализованного плагина.
    pub fn text_lang(&self) -> Option<&str> {
        self.active.langs.first().map(|l| l.0.as_str())
    }
    pub fn decode(&self, k: Key, plugin: u16) -> Result<(&'static RecordDef, RecHeader, Decoded)> {
        let r = self.rec(k, plugin).context(t!("запись не найдена"))?;
        let def = schema().get_or_common(r.h.sig);
        let subs = r.subs()?;
        Ok((def, r.h, self.with_cx(plugin, r.h.version, |cx| tree::decode_rec(def, &subs, cx))))
    }
    pub(crate) fn active_parent(&self, k: Key) -> Option<(Key, u8)> {
        self.active.parents.get(&k).map(|(p, g)| (self.active.renamed.get(p).copied().unwrap_or(*p), *g))
    }
    /// Номер записи так, как он стоял бы в файле активного плагина.
    pub fn file_id(&self, k: Key) -> u32 {
        self.local_or_next(k)
    }
    /// FormID в нумерации активного плагина, даже если запись ещё не перенесена и мастер не добавлен.
    pub(crate) fn local_or_next(&self, k: Key) -> u32 {
        self.local(k).unwrap_or((self.active.masters.len() as u32) << 24 | key_id(k))
    }
    /// Подпись вложенной записи: текст реплики, базовый объект ссылки, имя ячейки.
    pub fn describe_nested(&self, k: Key) -> String {
        let Ok((p, d)) = self.decode_winner(k) else { return self.describe(k) };
        let leaf = |path: &str| match tree::find(&d.nodes, path).map(|n| &n.kind) {
            Some(Kind::Leaf(t, v)) => Some(self.fmt_val(p, t, v)).filter(|t| !t.is_empty()),
            _ => None,
        };
        let t = match self.sig_of(k).as_ref() {
            Some(b"INFO") => leaf("Responses[0].ResponseText").or_else(|| leaf("SharedInfo")),
            Some(b"CELL") => leaf("EditorID").or_else(|| Some(format!("({}, {})", leaf("Grid.X")?, leaf("Grid.Y")?))),
            _ => leaf("Base"),
        };
        match (self.row(k), t) {
            (_, Some(t)) => format!("{} {} · {t}", sig_str(self.sig_of(k).unwrap()), self.form_id(k)),
            _ => self.describe(k),
        }
    }
    /// Мир, ячейка или тема, внутри которой лежит запись.
    pub fn parent(&self, k: Key) -> Option<(Key, u8)> {
        self.active_parent(k).or_else(|| self.base.versions(k).last().filter(|e| e.parent != NO_PARENT).map(|e| (e.parent, e.kind)))
    }
    /// Вложенные записи всех плагинов: реплики темы, объекты ячейки, ячейки мира.
    pub fn children(&self, k: Key) -> Vec<Key> {
        let mut v: Vec<Key> = self.base.children(k).collect();
        v.extend(self.own_children(k));
        v.sort_unstable();
        v.dedup();
        v
    }
    /// Записи активного плагина, лежащие внутри этой.
    pub(crate) fn own_children(&self, k: Key) -> Vec<Key> {
        // Владелец мог сменить номер: внутренние записи помнят прежний.
        let was = self.active.renamed.iter().filter(|x| *x.1 == k).map(|x| *x.0);
        let mut v: Vec<Key> = was.chain([k]).filter_map(|p| self.active.nests.kids.get(&p)).flat_map(|s| s.iter().copied()).filter(|c| self.active.records.contains_key(c) && self.active_parent(*c).is_some_and(|p| p.0 == k)).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
    /// Своя ячейка этого мира в этой клетке.
    pub(crate) fn own_cell(&self, world: Key, at: (i32, i32)) -> Option<Key> {
        self.active.nests.grid.get(&at)?.iter().copied().find(|k| self.active.records.contains_key(k) && self.active_parent(*k).is_some_and(|p| p.0 == world) && self.cell_at(*k).is_some_and(|(g, h)| g == Some(at) && h.flags & crate::plugin::F_PERSISTENT == 0))
    }
    /// Реплики темы по плагинам в порядке загрузки, внутри плагина — в порядке файла.
    pub(crate) fn infos_by_file(&self, topic: Key) -> Vec<Vec<(Key, PrevInfo)>> {
        let mut by: std::collections::BTreeMap<u16, Vec<(u32, Key, PrevInfo)>> = Default::default();
        for k in self.base.children(topic) {
            for e in self.base.versions(k).iter().filter(|e| e.parent == topic && e.sig == *b"INFO") {
                let (h, p) = self.base.payload(e);
                by.entry(e.plugin).or_default().push((e.off, k, prev_info(&h, p).map(|f| self.global(e.plugin, f))));
            }
        }
        let me = self.active.idx;
        for (&k, _) in self.active.parents.iter() {
            let Some(r) = self.active.records.get(&k).filter(|r| r.h.sig == *b"INFO") else { continue };
            if self.active_parent(k).is_some_and(|p| p.0 == topic) {
                // Новые реплики в файле пока не стоят: они идут последними.
                let at = self.active.infos.get(&k).map_or(u32::MAX, |x| x.0);
                by.entry(me).or_default().push((at, k, self.active_prev(r)));
            }
        }
        by.into_values()
            .map(|mut v| {
                v.sort_unstable();
                v.into_iter().map(|x| (x.1, x.2)).collect()
            })
            .collect()
    }
    pub(crate) fn active_prev(&self, r: &Rec) -> PrevInfo {
        prev_info(&r.h, &r.payload).map(|f| self.global(self.active.idx, f))
    }
    /// Реплики активного плагина, место которых изменилось после загрузки: новые и с другой ссылкой на предыдущую.
    fn moved_infos(&self) -> FxHashSet<Key> {
        let now = |k: Key| self.active.renamed.get(&k).copied().unwrap_or(k);
        self.active
            .records
            .iter()
            .filter(|(k, r)| r.h.sig == *b"INFO" && self.active.infos.get(k).is_none_or(|(_, p)| p.map(|p| p.map(now)) != self.active_prev(r)))
            .filter_map(|(k, _)| self.active_parent(*k).map(|p| p.0))
            .collect()
    }
    /// Действующая версия записи.
    pub fn decode_winner(&self, k: Key) -> Result<(u16, Decoded)> {
        let p = self.winner(k).context(t!("запись не найдена"))?;
        Ok((p, self.decode(k, p)?.2))
    }

    pub fn fmt_val(&self, plugin: u16, ty: &Ty, v: &Val) -> String {
        match (ty, v) {
            (Ty::Enum(_, e), Val::Int(i)) => e.name(*i).map(String::from).unwrap_or_else(|| i.to_string()),
            (Ty::Flags(_, e), Val::Int(i)) => {
                let on: Vec<String> = (0..32)
                    .filter(|b| i >> b & 1 != 0)
                    .map(|b| e.name(b).map(String::from).unwrap_or_else(|| tf!("бит {b}")))
                    .collect();
                on.join(", ")
            }
            (Ty::CondFn, Val::Int(i)) => schema().func(*i as u16).map(|f| f.name.to_string()).unwrap_or_else(|| i.to_string()),
            (Ty::CondOp, Val::Int(i)) => {
                let op = ["=", "≠", ">", "≥", "<", "≤", "?", "?"][(i >> 5 & 7) as usize];
                format!("{op}{}", if i & 1 != 0 { t!(" ИЛИ") } else { "" })
            }
            (_, Val::Int(i)) => i.to_string(),
            (_, Val::F32(f)) => f.to_string(),
            (_, Val::Div(f)) => f.to_string(),
            (_, Val::Str(s)) => s.clone(),
            (_, Val::LStr(id, t)) => t.clone().unwrap_or_else(|| tf!("<строка {id:X} не найдена>")),
            (_, Val::Form(f)) => self.global(plugin, *f).map(|k| self.describe(k)).unwrap_or_else(|| "—".into()),
            (_, Val::Bytes(b)) => b.iter().take(24).map(|x| format!("{x:02X} ")).collect::<String>() + if b.len() > 24 { "…" } else { "" },
            (_, Val::None) => String::new(),
        }
    }

    // ───── правки ─────

    fn refresh_row(&mut self, k: Key) {
        let v = self.versions(k);
        let row = v.last().and_then(|&p| {
            let act = p == self.active.idx;
            let r = self.rec(k, p)?;
            let text = |id| self.text(p, id);
            let text = if self.plugin(p).localized() { Some(&text as &dyn Fn(u32) -> Option<String>) } else { None };
            (!HIDDEN.contains(&&r.h.sig)).then(|| make_row(k, &r.h, &r.payload, p, v.len() as u16, act, text))
        });
        match (self.row_of.get(&k), row) {
            (Some(&i), Some(r)) => Arc::make_mut(&mut self.rows)[i as usize] = r,
            (Some(&i), None) => Arc::make_mut(&mut self.rows)[i as usize].alive = false,
            (None, Some(r)) => {
                Arc::make_mut(&mut self.row_of).insert(k, self.rows.len() as u32);
                Arc::make_mut(&mut self.rows).push(r);
            }
            (None, None) => {}
        }
    }

    pub(crate) fn put(&mut self, k: Key, r: Option<Rec>) {
        if let Some(r) = r.as_ref().filter(|r| r.h.sig == *b"CELL" && key_plugin(k) == self.active.idx) {
            self.active.nests.cell(k, r);
        }
        let all = Arc::make_mut(&mut self.active.records);
        let old = match r {
            Some(r) => all.insert(k, Arc::new(r)),
            None => all.remove(&k),
        };
        if let Some(tx) = &mut self.tx {
            tx.before.entry(k).or_insert(old);
        }
    }

    /// Сменить владельца записи активного плагина.
    pub(crate) fn set_parent(&mut self, k: Key, up: Up) {
        let old = self.swap_parent(k, up);
        if let Some(tx) = &mut self.tx {
            tx.ups.entry(k).or_insert(old);
        }
    }
    fn swap_parent(&mut self, k: Key, up: Up) -> Up {
        if self.active.parents.get(&k).copied() == up {
            return up;
        }
        if let Some(u) = up { self.active.nests.kid(u.0, k) }
        let all = Arc::make_mut(&mut self.active.parents);
        match up {
            Some(u) => all.insert(k, u),
            None => all.remove(&k),
        }
    }

    fn state(&self) -> State {
        State { header: self.active.header.clone(), masters: self.active.masters.clone(), text: self.active.text.clone(), renamed: self.active.renamed.clone() }
    }
    fn set_state(&mut self, s: State) {
        (self.active.header, self.active.masters, self.active.text, self.active.renamed) = (s.header, s.masters, s.text, s.renamed);
    }

    /// Выполнить правку целиком или не выполнить совсем.
    pub(crate) fn txn<T>(&mut self, label: String, merge: Option<String>, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        assert!(self.tx.is_none());
        self.tx = Some(Tx::default());
        let before = self.state();
        let r = f(self);
        let tx = self.tx.take().unwrap();
        let keys: Vec<Key> = tx.before.keys().copied().collect();
        let touched = tx.touched;
        match r {
            Err(e) => {
                self.nav_later = None;
                for (k, u) in tx.ups {
                    self.swap_parent(k, u);
                }
                for (k, b) in tx.before {
                    self.restore(k, b);
                }
                self.set_state(before);
                Err(e)
            }
            Ok(v) => {
                let changes: Vec<Change> = tx
                    .before
                    .into_iter()
                    .map(|(key, before)| Change { key, before, after: self.active.records.get(&key).cloned() })
                    .filter(|c| c.before != c.after || touched.contains(&c.key))
                    .collect();
                let after = self.state();
                let moves: Vec<(Key, Up, Up)> = tx.ups.into_iter().map(|(k, u)| (k, u, self.active.parents.get(&k).copied())).filter(|m| m.1 != m.2).collect();
                if changes.is_empty() && moves.is_empty() && before == after {
                    return Ok(v);
                }
                for k in keys {
                    self.refresh_row(k);
                }
                self.revision += 1;
                self.redo.clear();
                let joinable = merge.is_some() && self.dirty();
                match self.undo.last_mut() {
                    Some(last) if joinable && last.merge == merge && last.changes.len() == 1 && changes.len() == 1 && moves.is_empty() && last.after == before => {
                        last.changes[0].after = changes.into_iter().next().unwrap().after;
                        last.after = after;
                    }
                    _ => {
                        self.last_step += 1;
                        self.undo.push(Step { id: self.last_step, label, changes, moves, before, after, merge });
                    }
                }
                Ok(v)
            }
        }
    }

    fn restore(&mut self, k: Key, r: Option<Arc<Rec>>) {
        let all = Arc::make_mut(&mut self.active.records);
        match r {
            Some(r) => all.insert(k, r),
            None => all.remove(&k),
        };
    }

    /// Прекратить склейку правок: следующая станет отдельным шагом отмены.
    pub fn seal(&mut self) {
        if let Some(s) = self.undo.last_mut() {
            s.merge = None;
        }
    }
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().map(|s| s.label.as_str())
    }
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|s| s.label.as_str())
    }
    pub fn history(&self) -> impl Iterator<Item = &str> {
        self.undo.iter().map(|s| s.label.as_str())
    }
    pub fn undo(&mut self) -> Option<String> {
        let s = self.undo.pop()?;
        for c in &s.changes {
            self.restore(c.key, c.before.clone());
        }
        for m in &s.moves {
            self.swap_parent(m.0, m.1);
        }
        self.set_state(s.before.clone());
        Some(self.finish_step(s, false))
    }
    pub fn redo(&mut self) -> Option<String> {
        let s = self.redo.pop()?;
        for c in &s.changes {
            self.restore(c.key, c.after.clone());
        }
        for m in &s.moves {
            self.swap_parent(m.0, m.2);
        }
        self.set_state(s.after.clone());
        Some(self.finish_step(s, true))
    }
    fn finish_step(&mut self, s: Step, redo: bool) -> String {
        for c in &s.changes {
            self.refresh_row(c.key);
        }
        self.revision += 1;
        let l = s.label.clone();
        if redo { self.undo.push(s) } else { self.redo.push(s) }
        l
    }
    pub fn dirty(&self) -> bool {
        self.saved_at != Some(self.position())
    }
    /// Шаг, на котором сейчас находится сессия.
    pub fn position(&self) -> u64 {
        self.undo.last().map_or(0, |s| s.id)
    }
    /// Снимок для сохранения. Правки, сделанные после него, в последний шаг отмены не вливаются.
    pub fn snapshot(&mut self) -> Snapshot {
        self.seal();
        self.share()
    }
    /// Снимок для чтения в фоне: поиск, проверка, сборка. Истории отмены в нём нет.
    pub fn share(&self) -> Snapshot {
        Snapshot { at: self.position(), s: self.copy() }
    }
    fn copy(&self) -> Session {
        Session {
            base: self.base.clone(),
            active: self.active.clone(),
            rows: self.rows.clone(),
            row_of: self.row_of.clone(),
            undo: vec![],
            redo: vec![],
            saved_at: if self.dirty() { None } else { Some(0) },
            last_step: 0,
            tx: None,
            nav_later: None,
            revision: self.revision,
            warnings: vec![],
            rules: self.rules,
        }
    }
    /// Копия для долгой правки. Пока она не принята, исходную сессию менять нельзя.
    pub fn fork(&self) -> Fork {
        Fork { s: self.copy(), revision: self.revision }
    }
    /// Принять результат долгой правки: она становится обычным шагом отмены.
    pub fn adopt(&mut self, f: Fork) -> Result<()> {
        ensure!(f.revision == self.revision, t!("данные изменились, пока выполнялась правка; повторите её"));
        if f.s.undo.is_empty() {
            return Ok(());
        }
        self.seal();
        (self.active, self.rows, self.row_of) = (f.s.active, f.s.rows, f.s.row_of);
        for mut step in f.s.undo {
            self.last_step += 1;
            step.id = self.last_step;
            self.undo.push(step);
        }
        self.redo.clear();
        self.revision += 1;
        Ok(())
    }
    pub fn stamp(&self) -> Stamp {
        self.active.stamp
    }
    /// Данные активного плагина, которых нет в схеме: запись, подзапись, байт.
    pub fn unknown(&self) -> Vec<(Key, Sig, usize)> {
        let me = self.active.idx;
        let mut v: Vec<(Key, Sig, usize)> = self
            .active
            .records
            .par_iter()
            .flat_map_iter(|(&k, _)| {
                let mut out = vec![];
                if let Ok((_, _, d)) = self.decode(k, me) {
                    if d.opaque {
                        tree::leaves(&d.nodes, &mut |_, n| {
                            if let Kind::Opaque(s) = n.kind {
                                out.push((k, s, n.loc.len));
                            }
                        });
                    }
                }
                out
            })
            .collect();
        v.sort_unstable();
        v
    }

    /// Проверить неизвестные данные: нет ли в них ссылок, номер мастера в которых изменится.
    fn opaque_conflict(&self, plugin: u16, nodes: &[Node], subs: &[Sub], moved: &dyn Fn(u32) -> bool) -> Option<Sig> {
        for n in nodes {
            if let Kind::Opaque(sig) = n.kind {
                let d = &subs[n.loc.sub].data[n.loc.off..n.loc.off + n.loc.len];
                for w in d.windows(4) {
                    let f = u32at(w, 0);
                    if f != 0 && moved(f >> 24) && self.global(plugin, f).is_some_and(|k| self.exists(k)) {
                        return Some(sig);
                    }
                }
            }
            if let Some(s) = self.opaque_conflict(plugin, &n.children, subs, moved) {
                return Some(s);
            }
        }
        None
    }

    /// Добавить мастера. Порядок — как в загрузке; все ссылки активного плагина перенумеровываются.
    fn add_masters(&mut self, need: &BTreeSet<u16>) -> Result<()> {
        let me = self.active.idx;
        let old = self.active.masters.clone();
        let add: Vec<u16> = need.iter().copied().filter(|p| *p != me && !old.contains(p)).collect();
        if add.is_empty() {
            return Ok(());
        }
        for &p in &add {
            ensure!(p < me, tf!("{} загружается после {} и не может быть его мастером", self.plugin(p).name, self.active_name()));
        }
        let mut new = old.clone();
        new.extend(add);
        new.sort_unstable();
        ensure!(new.len() <= 253, t!("слишком много мастер-файлов"));
        let map: Vec<u32> = old.iter().map(|p| new.iter().position(|x| x == p).unwrap() as u32).collect();
        let own = new.len() as u32;
        let idx = |i: u32| map.get(i as usize).copied().unwrap_or(own);
        let moved = |i: u32| idx(i) != i;
        let conv = |f: u32| if f == 0 { 0 } else { idx(f >> 24) << 24 | f & 0xFF_FFFF };
        let this = &*self;
        let changed: Vec<(Key, Rec)> = this
            .active
            .records
            .par_iter()
            .map(|(k, r)| -> Result<(Key, Rec)> {
                let mut subs = r.subs()?;
                let def = schema().get_or_common(r.h.sig);
                let dec = this.with_cx(me, r.h.version, |cx| tree::decode_rec(def, &subs, cx));
                if let Some(s) = this.opaque_conflict(me, &dec.nodes, &subs, &moved) {
                    bail!(
                        tf!("нельзя добавить мастер-файл: в записи {} подзапись {} содержит ссылки, которые ForgeKit не умеет перенумеровать. Добавьте мастер в xEdit и откройте плагин снова",
                        this.describe(*k), sig_str(s)
                    ));
                }
                let mut hit = false;
                tree::forms(&dec.nodes, &mut |s, o, f, _| {
                    hit |= conv(f) != f;
                    subs[s].data[o..o + 4].copy_from_slice(&conv(f).to_le_bytes());
                });
                let mut out = if hit { r.with_subs(&subs) } else { (**r).clone() };
                out.h.form_id = conv(r.h.form_id);
                Ok((*k, out))
            })
            .collect::<Result<_>>()?;
        for (k, r) in changed {
            self.put(k, Some(r));
        }
        for s in &mut self.active.header.subs {
            if s.sig == *b"ONAM" {
                for c in s.data.chunks_exact_mut(4) {
                    let f = conv(u32at(c, 0));
                    c.copy_from_slice(&f.to_le_bytes());
                }
            }
        }
        self.active.header.masters = new.iter().map(|&p| self.plugin(p).name.clone()).collect();
        self.active.masters = new;
        Ok(())
    }

    /// Добавить мастера всех этих записей разом. Новый мастер сдвигает номера, поэтому тот, кому нужно несколько номеров,
    /// сначала зовёт это, а номера берёт потом: взятый раньше указывал бы уже на чужую запись.
    pub(crate) fn master_all(&mut self, keys: impl IntoIterator<Item = Key>) -> Result<()> {
        self.add_masters(&keys.into_iter().map(key_plugin).collect())
    }
    /// Номер записи; её мастер добавляется, если его ещё нет. Прежде взятые номера после этого могут быть неверны.
    pub(crate) fn local_or_add(&mut self, k: Key) -> Result<u32> {
        self.add_masters(&BTreeSet::from([key_plugin(k)]))?;
        Ok(self.local(k).unwrap())
    }

    /// Перевести запись плагина `src` в нумерацию и формат строк активного.
    pub(crate) fn import(&mut self, k: Key, src: u16) -> Result<Rec> {
        self.import_from(None, k, src)
    }
    /// То же, но запись берётся из снимка этой же сессии: там она могла ещё не быть удалена.
    pub(crate) fn import_from(&mut self, from: Option<&Session>, k: Key, src: u16) -> Result<Rec> {
        macro_rules! old {
            () => {
                from.unwrap_or(&*self)
            };
        }
        let r = old!().rec(k, src).context(t!("запись не найдена"))?;
        ensure!(schema().supported(r.h.sig), tf!("записи типа {} пока доступны только для просмотра", sig_str(r.h.sig)));
        let mut subs = r.subs()?;
        if r.h.sig == *b"WRLD" {
            // Смещения и размеры ячеек описывают файл-источник, списки крупных объектов у каждого плагина свои. В копиях
            // миров, сделанных CK, ничего из этого нет.
            subs.retain(|s| !matches!(&s.sig, b"OFST" | b"CLSZ" | b"RNAM"));
        }
        let def = schema().get_or_common(r.h.sig);
        let dec = old!().with_cx(src, r.h.version, |cx| tree::decode_rec(def, &subs, cx));
        let mut refs = vec![];
        tree::forms(&dec.nodes, &mut |s, o, f, _| refs.push((s, o, old!().global(src, f))));
        let mut need: BTreeSet<u16> = refs.iter().filter_map(|r| r.2).map(key_plugin).collect();
        need.insert(key_plugin(k));
        self.add_masters(&need)?;

        let moved = |i: u32| {
            let was = old!().global(src, i << 24 | 1).map(key_plugin);
            let to = self.global(self.active.idx, i << 24 | 1).map(key_plugin);
            was != to
        };
        if let Some(s) = old!().opaque_conflict(src, &dec.nodes, &subs, &moved) {
            bail!(tf!("{}: подзапись {} содержит ссылки, которые нельзя безопасно перенести", self.describe(k), sig_str(s)));
        }
        for (s, o, g) in refs {
            let f = g.map(|g| self.local(g).unwrap()).unwrap_or(0);
            subs[s].data[o..o + 4].copy_from_slice(&f.to_le_bytes());
        }
        let (was, to) = (self.plugin(src).localized(), self.plugin(self.active.idx).localized());
        if was || to {
            ensure!(!dec.opaque, tf!("{}: запись с нераспознанными данными нельзя перенести между плагинами с файлами строк", self.describe(k)));
            let mut texts = vec![];
            tree::leaves(&dec.nodes, &mut |_, n| {
                if let Kind::Leaf(Ty::LStr, v) = &n.kind {
                    texts.push((n.loc.sub, n.loc.off, n.loc.len, v.clone()));
                }
            });
            // С конца: замена меняет длину подзаписи.
            for (s, off, len, v) in texts.into_iter().rev() {
                let t = match v {
                    Val::LStr(id, t) => t.with_context(|| tf!("{}: нет текста строки {id:X} — не найдены файлы строк {}", self.describe(k), self.plugin(src).name))?,
                    Val::Str(t) => t,
                    _ => continue,
                };
                let b = if to {
                    let id = if t.is_empty() { 0 } else { self.new_text(table_of(r.h.sig, subs[s].sig), t) };
                    id.to_le_bytes().to_vec()
                } else {
                    [t.as_bytes(), b"\0"].concat()
                };
                subs[s].data.splice(off..off + len, b);
            }
        }
        let mut out = r.with_subs(&subs);
        out.h.form_id = self.local(k).unwrap();
        out.h.vcs = 0;
        Ok(out)
    }

    /// Она же готовыми байтами поля.
    pub(crate) fn new_string(&mut self, rec: Sig, sub: Sig, s: String) -> Vec<u8> {
        self.new_text(table_of(rec, sub), s).to_le_bytes().to_vec()
    }
    /// Новая строка локализованного плагина. Номера не переиспользуются.
    fn new_text(&mut self, t: Table, s: String) -> u32 {
        let top = self.active.langs.iter().map(|l| l.1.max_id()).chain(self.active.text.keys().copied()).max().unwrap_or(0);
        Arc::make_mut(&mut self.active.text).insert(top + 1, (t, s));
        top + 1
    }

    /// Гарантировать, что запись есть в активном плагине.
    pub(crate) fn ensure_active(&mut self, k: Key) -> Result<Arc<Rec>> {
        let r = self.grab(k)?;
        ensure!(schema().editable(r.h.sig), tf!("записи типа {} правятся только в окне мира", sig_str(r.h.sig)));
        Ok(r)
    }
    /// То же для земли и навмеша: их правят не полями, а в окне мира.
    pub(crate) fn grab(&mut self, k: Key) -> Result<Arc<Rec>> {
        if !self.active.records.contains_key(&k) {
            let src = self.winner(k).context(t!("запись не найдена"))?;
            // Вложенная запись без родителя в файле недопустима: сначала переносим ячейку, мир или тему.
            if let Some((p, kind)) = self.parent(k) {
                self.ensure_active(p)?;
                self.set_parent(k, Some((p, kind)));
            }
            let r = self.import(k, src)?;
            self.put(k, Some(r));
        }
        Ok(self.active.records[&k].clone())
    }

    pub(crate) fn apply_ops(&mut self, k: Key, ops: &[EOp]) -> Result<()> {
        self.ensure_active(k)?;
        for op in ops {
            if let EOp::Set(p, EVal::Val(Val::Str(t))) = op {
                if self.set_text(k, p, t)? {
                    continue;
                }
            }
            let low = match op {
                EOp::Set(p, EVal::Form(g)) => {
                    let f = match g {
                        Some(g) => {
                            self.keep_target(k, p, *g)?;
                            self.local_or_add(*g)?
                        }
                        None => 0,
                    };
                    Op::Set(p.clone(), Val::Form(f))
                }
                EOp::Set(p, EVal::Val(v)) => Op::Set(p.clone(), v.clone()),
                EOp::Add(p) => Op::Add(p.clone()),
                EOp::Remove(p) => Op::Remove(p.clone()),
                EOp::AddScript(p, n) => Op::AddScript(p.clone(), n.clone()),
                EOp::AddProp(p, n, t) => Op::AddProp(p.clone(), n.clone(), *t),
            };
            let r = self.active.records[&k].clone();
            let (def, old) = (schema().get_or_common(r.h.sig), r.subs()?);
            let new = self.with_cx(self.active.idx, r.h.version, |cx| edit::apply(def, old.clone(), &low, cx))?;
            if new != old {
                self.put(k, Some(r.with_subs(&new)));
            }
        }
        Ok(())
    }

    /// Текст локализованного плагина: меняется строка таблицы, номер в записи остаётся прежним.
    fn set_text(&mut self, k: Key, path: &str, t: &str) -> Result<bool> {
        if !self.plugin(self.active.idx).localized() {
            return Ok(false);
        }
        let look = |s: &Self| -> Result<Option<(u32, Sig)>> {
            let (_, _, d) = s.decode(k, s.active.idx)?;
            Ok(tree::find(&d.nodes, path).and_then(|n| match &n.kind {
                Kind::Leaf(Ty::LStr, Val::LStr(id, _)) => Some((*id, s.active.records[&k].subs().ok()?[n.loc.sub].sig)),
                Kind::Missing(crate::schema::Item::Sub { field, sig, .. }) if matches!(field.ty, Ty::LStr) => Some((u32::MAX, *sig)),
                _ => None,
            }))
        };
        let Some((id, sub)) = look(self)? else { return Ok(false) };
        let sig = self.active.records[&k].h.sig;
        if id == u32::MAX {
            self.apply_ops(k, &[EOp::Add(path.into())])?;
        }
        if id == 0 || id == u32::MAX {
            let id = self.new_text(table_of(sig, sub), t.to_string());
            self.apply_ops(k, &[EOp::Set(path.into(), EVal::Val(Val::LStr(id, None)))])?;
        } else {
            Arc::make_mut(&mut self.active.text).insert(id, (table_of(sig, sub), t.to_string()));
        }
        let old = self.active.records.get(&k).cloned();
        if let Some(tx) = &mut self.tx {
            tx.before.entry(k).or_insert(old);
            tx.touched.insert(k);
        }
        Ok(true)
    }

    /// Правка полей одной записи. Подряд идущие изменения одного поля становятся одним шагом отмены.
    /// Правки разных записей одной отменой.
    pub fn edit_many(&mut self, label: &str, ops: &[(Key, Vec<EOp>)]) -> Result<()> {
        self.txn(format!("{label} ({})", ops.len()), None, |s| ops.iter().try_for_each(|(k, o)| s.apply_ops(*k, o)))
    }
    pub fn edit(&mut self, k: Key, ops: &[EOp]) -> Result<()> {
        for op in ops {
            if let EOp::Set(p, EVal::Val(Val::Str(t))) = op {
                if p == "EditorID" && !self.row(k).is_some_and(|r| r.edid.eq_ignore_ascii_case(t)) {
                    self.check_edid(t)?;
                }
            }
        }
        let what = match ops {
            [EOp::Set(p, _)] => format!("{}: {p}", self.describe(k)),
            [EOp::Add(p)] => tf!("{}: добавить {p}", self.describe(k)),
            [EOp::Remove(p)] => tf!("{}: удалить {p}", self.describe(k)),
            [EOp::AddScript(_, n)] => tf!("{}: скрипт {n}", self.describe(k)),
            [EOp::AddProp(_, n, _), ..] => tf!("{}: свойство {n}", self.describe(k)),
            _ => tf!("{}: правка", self.describe(k)),
        };
        let merge = match ops {
            [EOp::Set(p, _)] => Some(format!("{k}:{p}")),
            _ => None,
        };
        let stages = self.sig_of(k) == Some(*b"QUST") && ops.iter().any(|o| matches!(o, EOp::Set(p, _) | EOp::Remove(p) if p.starts_with("Stages[")));
        self.txn(what, merge, |s| if stages { s.edit_stages(k, ops) } else { s.apply_ops(k, ops) })
    }

    pub fn make_override(&mut self, keys: &[Key]) -> Result<()> {
        self.txn(tf!("Перенос в активный плагин ({})", keys.len()), None, |s| {
            keys.iter().try_for_each(|&k| s.ensure_active(k).map(|_| ()))
        })
    }

    pub fn set_record_flag(&mut self, k: Key, bit: u32, on: bool) -> Result<()> {
        self.txn(tf!("{}: флаг записи", self.describe(k)), None, |s| {
            let mut r = (*s.ensure_active(k)?).clone();
            if bit == F_PERSISTENT && WORLD_SIGS.contains(&&r.h.sig) {
                return s.persist(k, on);
            }
            ensure!(!(r.h.sig == *b"CELL" && bit == F_PERSISTENT), t!("постоянная ячейка у мира одна, назначить её нельзя"));
            r.h.flags = if on { r.h.flags | bit } else { r.h.flags & !bit };
            s.put(k, Some(r));
            Ok(())
        })
    }

    /// Массовая правка одного поля. Записи без этого поля пропускаются.
    pub fn bulk(&mut self, keys: &[Key], path: &str, op: &Bulk) -> Result<BulkReport> {
        let mut rep = BulkReport::default();
        self.txn(tf!("Массовая правка {path} ({})", keys.len()), None, |s| {
            for &k in keys {
                match s.bulk_one(k, path, op) {
                    Ok(true) => rep.changed += 1,
                    Ok(false) => rep.skipped += 1,
                    Err(e) => rep.errors.push((k, format!("{e:#}"))),
                }
            }
            // Частичный результат хуже отказа: пользователь должен решить, что делать с ошибками.
            if let Some((k, e)) = rep.errors.first() {
                bail!(tf!("правка отменена, ошибок: {}. Первая — {}: {e}", rep.errors.len(), s.describe(*k)));
            }
            Ok(())
        })?;
        Ok(rep)
    }
    fn bulk_one(&mut self, k: Key, path: &str, op: &Bulk) -> Result<bool> {
        let (_, dec) = self.decode_winner(k)?;
        let Some(n) = tree::find(&dec.nodes, path) else { return Ok(false) };
        let Kind::Leaf(ty, old) = &n.kind else { return Ok(false) };
        let old = match old {
            Val::LStr(_, t) => Val::Str(t.clone().context(t!("нет текста строки"))?),
            v => v.clone(),
        };
        let val = if let (Ty::Form(_), Bulk::Assign(t)) = (ty, op) {
            let g = if t.trim().is_empty() { None } else { Some(self.resolve(t)?) };
            EVal::Form(g)
        } else {
            match edit::bulk_value(ty, &old, op)? {
                Some(v) => EVal::Val(v),
                None => return Ok(false),
            }
        };
        let before = (self.active.records.get(&k).cloned(), self.active.text.clone());
        self.apply_ops(k, &[EOp::Set(path.to_string(), val)])?;
        Ok(before.0.as_ref() != self.active.records.get(&k) || before.1 != self.active.text)
    }

    /// Добавить или убрать ссылку в списке (ключевые слова, заклинания, перки…).
    pub fn bulk_list(&mut self, keys: &[Key], list: &str, form: Key, add: bool) -> Result<BulkReport> {
        let mut rep = BulkReport::default();
        let label = format!("{} {} ({})", if add { t!("Добавить") } else { t!("Убрать") }, self.describe(form), keys.len());
        self.txn(label, None, |s| {
            for &k in keys {
                let (p, dec) = s.decode_winner(k)?;
                let Some(n) = tree::find(&dec.nodes, list) else {
                    rep.skipped += 1;
                    continue;
                };
                // Ссылка — сам элемент либо его первое поле-ссылка (Perks[0].Perk).
                let form_leaf = |c: &Node| -> Option<(Option<&'static str>, u32)> {
                    std::iter::once((None, c)).chain(c.children.iter().map(|x| (Some(x.key), x))).find_map(|(key, x)| match x.kind {
                        Kind::Leaf(Ty::Form(_), Val::Form(f)) => Some((key, f)),
                        _ => None,
                    })
                };
                let at = n.children.iter().position(|c| form_leaf(c).and_then(|x| s.global(p, x.1)) == Some(form));
                match (add, at) {
                    (true, None) => {
                        let i = n.children.len();
                        s.apply_ops(k, &[EOp::Add(list.into())])?;
                        let (_, d2) = s.decode_winner(k)?;
                        let new = tree::find(&d2.nodes, &format!("{list}[{i}]")).context(t!("элемент не добавлен"))?;
                        let sub = form_leaf(new).context(t!("в этом списке нет ссылок"))?.0;
                        let path = format!("{list}[{i}]{}", sub.map(|x| format!(".{x}")).unwrap_or_default());
                        s.apply_ops(k, &[EOp::Set(path, EVal::Form(Some(form)))])?;
                        rep.changed += 1;
                    }
                    (false, Some(i)) => {
                        s.apply_ops(k, &[EOp::Remove(format!("{list}[{i}]"))])?;
                        rep.changed += 1;
                    }
                    _ => rep.skipped += 1,
                }
            }
            Ok(())
        })?;
        Ok(rep)
    }

    /// Найти запись по EditorID или FormID (в нумерации игры).
    pub fn resolve(&self, t: &str) -> Result<Key> {
        let t = t.trim();
        if let Some(r) = self.rows.iter().find(|r| r.alive && r.edid.eq_ignore_ascii_case(t)) {
            return Ok(r.key);
        }
        if t.len() == 8 && t.bytes().all(|b| b.is_ascii_hexdigit()) {
            let t = t.to_uppercase();
            for (i, p) in self.base.plugins.iter().enumerate() {
                if let Some(id) = t.strip_prefix(&p.prefix) {
                    let k = key(i as u16, u32::from_str_radix(id, 16)?);
                    if self.exists(k) {
                        return Ok(k);
                    }
                }
            }
        }
        bail!(tf!("запись «{t}» не найдена"))
    }

    pub(crate) fn alloc_id(&mut self) -> Result<u32> {
        let me = self.active.idx;
        let light = is_light(self.active_name(), self.active.header.h.flags);
        let max = if light { 0xFFF } else { 0xFF_FFFF };
        let low = if self.active.header.version > 1.705 { 1 } else { 0x800 };
        let from = self.active.header.next_id.max(0x800);
        let id = (from..=max)
            .chain(0x800..from.min(max))
            .chain(low..0x800)
            .find(|&i| self.id_free(key(me, i)))
            .context(if light { t!("в лёгком плагине (ESL) закончились FormID") } else { t!("закончились FormID") })?;
        self.active.header.next_id = id + 1;
        Ok(id)
    }

    /// Номер свободен: не занят сейчас и не принадлежал при загрузке записи, сменившей его.
    fn id_free(&self, k: Key) -> bool {
        !self.active.records.contains_key(&k) && !self.active.renamed.contains_key(&k)
    }

    /// Сменить ObjectID (младшую часть FormID) собственных записей и обновить все ссылки внутри плагина.
    pub fn renumber(&mut self, pairs: &[(Key, u32)]) -> Result<()> {
        let me = self.active.idx;
        if let Some(p) = self.base.plugins.iter().find(|p| p.masters.contains(&me)) {
            bail!(tf!("{} использует {} как мастер: после смены номеров его ссылки станут битыми. Загрузите плагин без него или меняйте номера в xEdit", p.name, self.active_name()));
        }
        let light = is_light(self.active_name(), self.active.header.h.flags);
        let low = if self.active.header.version > 1.705 { 1 } else { 0x800 };
        let max = if light { 0xFFF } else { 0xFF_FFFF };
        let mut map: FxHashMap<Key, Key> = FxHashMap::default();
        let mut taken = FxHashSet::default();
        for &(k, id) in pairs {
            ensure!(key_plugin(k) == me && self.active.records.contains_key(&k), tf!("{}: номер можно менять только у собственных записей активного плагина", self.describe(k)));
            ensure!((low..=max).contains(&id), tf!("номер {id:X} вне допустимого диапазона {low:X}…{max:X}"));
            let n = key(me, id);
            if n == k {
                continue;
            }
            ensure!(self.id_free(n), tf!("номер {id:06X} занят или освободился в этом сеансе — сохраните и откройте плагин заново либо выберите другой"));
            ensure!(taken.insert(n), tf!("номер {id:06X} указан дважды"));
            map.insert(k, n);
        }
        if map.is_empty() {
            return Ok(());
        }
        let label = if map.len() == 1 { tf!("{}: новый FormID", self.describe(pairs[0].0)) } else { tf!("Смена FormID ({})", map.len()) };
        self.txn(label, None, |s| {
            let this = &*s;
            let changed: Vec<(Key, Rec)> = this
                .active
                .records
                .par_iter()
                .map(|(k, r)| -> Result<Option<(Key, Rec)>> {
                    let mut subs = r.subs()?;
                    let def = schema().get_or_common(r.h.sig);
                    let dec = this.with_cx(me, r.h.version, |cx| tree::decode_rec(def, &subs, cx));
                    this.no_opaque_refs(*k, &dec.nodes, &subs, &map)?;
                    let mut hit = false;
                    let own = (this.active.masters.len() as u32) << 24;
                    tree::forms(&dec.nodes, &mut |i, o, f, _| {
                        if let Some(n) = this.global(me, f).and_then(|g| map.get(&g)) {
                            subs[i].data[o..o + 4].copy_from_slice(&(own | key_id(*n)).to_le_bytes());
                            hit = true;
                        }
                    });
                    let mut out = if hit { r.with_subs(&subs) } else { (**r).clone() };
                    let new = map.get(k);
                    if let Some(n) = new {
                        out.h.form_id = own | key_id(*n);
                    }
                    Ok((hit || new.is_some()).then_some((*k, out)))
                })
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect();
            for (k, r) in changed {
                match map.get(&k) {
                    Some(&n) => {
                        let up = s.active.parents.get(&k).copied();
                        s.set_parent(n, up);
                        if let Some(i) = s.active.infos.get(&k).copied() {
                            Arc::make_mut(&mut s.active.infos).insert(n, i);
                        }
                        s.put(k, None);
                        s.put(n, Some(r));
                    }
                    None => s.put(k, Some(r)),
                }
            }
            let ren = Arc::make_mut(&mut s.active.renamed);
            for v in ren.values_mut() {
                *v = map.get(v).copied().unwrap_or(*v);
            }
            for (a, b) in &map {
                ren.entry(*a).or_insert(*b);
            }
            let top = map.values().map(|k| key_id(*k)).max().unwrap() + 1;
            s.active.header.next_id = s.active.header.next_id.max(top);
            Ok(())
        })
    }

    fn no_opaque_refs(&self, k: Key, nodes: &[Node], subs: &[Sub], map: &FxHashMap<Key, Key>) -> Result<()> {
        for n in nodes {
            if let Kind::Opaque(sig) = n.kind {
                let d = &subs[n.loc.sub].data[n.loc.off..n.loc.off + n.loc.len];
                let bad = d.windows(4).any(|w| self.global(self.active.idx, u32at(w, 0)).is_some_and(|g| map.contains_key(&g)));
                ensure!(!bad, tf!("{}: подзапись {} содержит ссылку, которую нельзя безопасно изменить", self.describe(k), sig_str(sig)));
            }
            self.no_opaque_refs(k, &n.children, subs, map)?;
        }
        Ok(())
    }

    /// Уместить собственные записи в диапазон лёгкого плагина (ESL). Возвращает число сменивших номер.
    pub fn compact(&mut self) -> Result<usize> {
        let me = self.active.idx;
        let low = if self.active.header.version > 1.705 { 1 } else { 0x800 };
        let mut own: Vec<u32> = self.active.records.keys().filter(|k| key_plugin(**k) == me).map(|k| key_id(*k)).collect();
        own.sort_unstable();
        let room = (0x1000 - low) as usize;
        ensure!(own.len() <= room, tf!("в плагине {} новых записей, а в лёгкий помещается {room}", own.len()));
        let mut free = (0x800..=0xFFF).chain(low..0x800).filter(|i| self.id_free(key(me, *i))).collect::<Vec<_>>().into_iter();
        let mut pairs = vec![];
        for id in own.into_iter().filter(|i| !(low..=0xFFF).contains(i)) {
            pairs.push((key(me, id), free.next().context(t!("не хватает свободных номеров: сохраните плагин, откройте заново и повторите"))?));
        }
        self.renumber(&pairs)?;
        Ok(pairs.len())
    }

    /// Номера записей с тех пор не менялись.
    pub(crate) fn same_numbers(&self, now: &Session) -> bool {
        self.active.renamed == now.active.renamed
    }
    pub(crate) fn edid_taken(&self, edid: &str) -> bool {
        self.rows.iter().any(|r| r.alive && r.edid.eq_ignore_ascii_case(edid)) || {
            // Имена размещённых объектов в общем списке не числятся: смотрим свои.
            self.active.records.iter().filter(|(_, r)| WORLD_SIGS.contains(&&r.h.sig)).any(|(k, _)| self.placed(*k).is_some_and(|p| p.edid.eq_ignore_ascii_case(edid)))
        }
    }
    pub(crate) fn check_edid(&self, edid: &str) -> Result<()> {
        ensure!(!edid.is_empty(), t!("нужен EditorID"));
        ensure!(edid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'), t!("EditorID: только латиница, цифры и «_»"));
        ensure!(!self.rows.iter().any(|r| r.alive && r.edid.eq_ignore_ascii_case(edid)), tf!("EditorID «{edid}» уже занят"));
        Ok(())
    }

    /// Годится ли имя для новой записи.
    pub fn check_name(&self, edid: &str) -> Result<()> {
        self.check_edid(edid)
    }
    pub fn create(&mut self, sig: Sig, edid: &str) -> Result<Key> {
        if let Some(e) = no_create(sig) {
            bail!("{e}");
        }
        self.check_edid(edid)?;
        self.txn(tf!("Создать {edid}"), None, |s| s.create_in(sig, edid, None))
    }

    /// Новая реплика в теме диалога.
    pub fn create_info(&mut self, topic: Key) -> Result<Key> {
        ensure!(self.sig_of(topic) == Some(*b"DIAL"), t!("реплику можно создать только в теме диалога"));
        self.txn(tf!("{}: новая реплика", self.describe(topic)), None, |s| {
            let k = s.create_info_in(topic)?;
            Ok(k)
        })
    }

    pub(crate) fn create_in(&mut self, sig: Sig, edid: &str, parent: Option<(Key, u8)>) -> Result<Key> {
        let def = schema().get(sig).context(t!("тип не поддерживается"))?;
        let id = self.alloc_id()?;
        let k = key(self.active.idx, id);
        let h = RecHeader { sig, flags: 0, form_id: self.local(k).unwrap(), vcs: 0, version: 44, unk: 0 };
        let subs = self.with_cx(self.active.idx, 44, |cx| edit::new_record(def, edid, cx))?;
        if parent.is_some() {
            self.set_parent(k, parent);
        }
        self.put(k, Some(Rec { h, payload: encode_subs(&subs).into() }));
        Ok(k)
    }

    pub fn duplicate(&mut self, keys: &[Key]) -> Result<Vec<Key>> {
        self.txn(tf!("Дублировать ({})", keys.len()), None, |s| s.duplicate_in(keys))
    }
    /// То же внутри уже начатой правки.
    pub(crate) fn duplicate_in(&mut self, keys: &[Key]) -> Result<Vec<Key>> {
        let s = self;
        {
            let mut out = vec![];
            for &k in keys {
                let mut taken: FxHashSet<String> = FxHashSet::default();
                for o in &out {
                    let r = &s.active.records[o];
                    taken.insert(r.subs()?.iter().find(|x| x.sig == *b"EDID").map(|x| crate::strings::decode(cut(&x.data))).unwrap_or_default());
                }
                let src = s.winner(k).context(t!("запись не найдена"))?;
                let sig = s.sig_of(k).unwrap();
                if WORLD_SIGS.contains(&&sig) || sig == *b"CELL" {
                    bail!(tf!("{}: ячейки и объекты мира копируются в окне мира", s.describe(k)));
                }
                if let Some((p, _)) = s.parent(k) {
                    s.ensure_active(p)?;
                }
                let mut r = s.import(k, src)?;
                let old = s.row(k).map(|r| r.edid.to_string()).unwrap_or_default();
                let edid = if old.is_empty() {
                    None
                } else {
                    let e = (1..10_000).map(|i| format!("{old}Copy{i:02}")).find(|e| !taken.contains(e) && s.check_edid(e).is_ok());
                    Some(e.context(t!("не удалось подобрать EditorID"))?)
                };
                let id = s.alloc_id()?;
                let nk = key(s.active.idx, id);
                r.h.form_id = s.local(nk).unwrap();
                r.h.flags &= !F_DELETED;
                if let Some(edid) = edid {
                    let mut subs = r.subs()?;
                    subs.iter_mut().filter(|x| x.sig == *b"EDID").take(1).for_each(|x| x.data = [edid.as_bytes(), b"\0"].concat());
                    r = r.with_subs(&subs);
                }
                let up = s.parent(k);
                s.set_parent(nk, up);
                s.put(nk, Some(r));
                out.push(nk);
            }
            Ok(out)
        }
    }

    /// Записи вместе со всем, что лежит внутри них в активном плагине.
    pub fn with_nested(&self, keys: &[Key]) -> Vec<Key> {
        let mut set: FxHashSet<Key> = keys.iter().copied().filter(|k| self.active.records.contains_key(k)).collect();
        // Вложенность не глубже трёх уровней: мир → ячейка → объект.
        for _ in 0..3 {
            let add: Vec<Key> = self.active.parents.keys().copied().filter(|&c| self.active.records.contains_key(&c) && self.active_parent(c).is_some_and(|p| set.contains(&p.0))).collect();
            set.extend(add);
        }
        let mut v: Vec<Key> = set.into_iter().collect();
        v.sort_unstable();
        v
    }

    /// Убрать записи из активного плагина вместе с вложенными: свои удаляются, чужие возвращаются к исходным.
    pub fn remove(&mut self, keys: &[Key]) -> Result<usize> {
        let all = self.with_nested(keys);
        // Реплика, стоявшая после удалённой, теперь идёт после её предыдущей.
        let gone: FxHashSet<Key> = all.iter().copied().filter(|k| key_plugin(*k) == self.active.idx && self.sig_of(*k) == Some(*b"INFO")).collect();
        let topics: FxHashSet<Key> = all.iter().filter(|k| self.sig_of(**k) == Some(*b"INFO")).filter_map(|k| self.parent(*k)).map(|p| p.0).filter(|t| !all.contains(t)).collect();
        let mut relink = vec![];
        for &t in &topics {
            let mut prev = None;
            for k in self.ordered_infos(t) {
                if gone.contains(&k) {
                    continue;
                }
                if self.prev_of(k).flatten().is_some_and(|p| gone.contains(&p)) {
                    relink.push((k, prev));
                }
                prev = Some(k);
            }
        }
        self.txn(tf!("Удалить из плагина ({})", all.len()), None, |s| {
            for &k in &all {
                s.put(k, None);
                // Объект, который переносили в другую ячейку, возвращается в исходную.
                s.set_parent(k, None);
            }
            for (k, prev) in relink {
                s.apply_ops(k, &[EOp::Set("PreviousINFO".into(), EVal::Form(prev))])?;
            }
            for t in topics {
                s.fix_info_count(t)?;
            }
            Ok(all.len())
        })
    }

    pub fn set_meta(&mut self, author: &str, desc: &str, light: bool) -> Result<()> {
        self.txn(t!("Свойства плагина").into(), None, |s| {
            let me = s.active.idx;
            if light {
                let bad = s.active.records.keys().filter(|&&k| key_plugin(k) == me && key_id(k) > 0xFFF).count();
                ensure!(bad == 0, tf!("нельзя сделать плагин лёгким (ESL): у {bad} записей FormID больше FFF. Сначала выполните «Файл → Сжать FormID для ESL»"));
            }
            let h = &mut s.active.header;
            h.set_text(b"CNAM", author);
            h.set_text(b"SNAM", desc);
            h.h.flags = if light { h.h.flags | F_LIGHT } else { h.h.flags & !F_LIGHT };
            Ok(())
        })
    }

    // ───── проверка ─────

    /// Что не так с одной записью в этом плагине.
    pub fn faults(&self, k: Key, plugin: u16) -> Vec<Issue> {
        let mut v = vec![];
        let mut push = |sev, text: String| v.push(Issue { sev, key: Some(k), text });
        match self.decode(k, plugin) {
            Err(e) => push(Severity::Error, tf!("не читается: {e:#}")),
            Ok((_, h, dec)) => {
                tree::leaves(&dec.nodes, &mut |path, n| {
                    if let (Kind::Leaf(_, Val::Str(f)), true) = (&n.kind, path.contains(tree::LOST) && path.ends_with("FragmentName")) {
                        push(Severity::Warn, tf!("фрагмент скрипта {f} записан без флага: игра его не выполнит. Включите его в форме реплики"));
                    }
                    let Kind::Leaf(Ty::Form(allowed), Val::Form(f)) = &n.kind else { return };
                    let Some(g) = self.global(plugin, *f) else { return };
                    match self.sig_of(g) {
                        // Формы до 0x800 в Skyrim.esm зашиты в сам движок.
                        None if key_id(g) < 0x800 && key_plugin(g) == 0 => {}
                        None => push(Severity::Error, tf!("{path}: ссылка на несуществующую запись {}", self.form_id(g))),
                        Some(s) if !allowed.is_empty() && !allowed.contains(&s) => {
                            push(Severity::Warn, tf!("{path}: неподходящий тип {} ({})", sig_str(s), self.describe(g)))
                        }
                        Some(s) if WORLD_SIGS.contains(&&s) && s != *b"WRLD" => {
                            let mut flags = 0;
                            self.peek(g, &mut |_, _| false).inspect(|x| flags = x.1.flags);
                            if flags & F_DELETED != 0 {
                                push(Severity::Warn, tf!("{path}: ссылка на объект, помеченный удалённым: {}", self.describe_nested(g)));
                            } else if flags & crate::plugin::F_PERSISTENT == 0 && !crate::place::may_be_temporary(h.sig) {
                                push(Severity::Warn, tf!("{path}: {} не постоянный, и вдали от него ссылка не сработает", self.describe_nested(g)));
                            }
                        }
                        _ => {}
                    }
                });
                if h.flags & F_DELETED != 0 {
                    push(Severity::Warn, t!("запись помечена удалённой — это может вызвать вылеты у других модов").into());
                }
                if dec.opaque && schema().supported(h.sig) {
                    push(Severity::Info, t!("есть данные, не описанные схемой; они сохранятся как есть").into());
                }
            }
        }
        v
    }
    pub fn validate(&self) -> Vec<Issue> {
        let me = self.active.idx;
        let mut out: Vec<Issue> = self.active.records.par_iter().flat_map_iter(|(&k, _)| self.faults(k, me)).collect();
        let mut seen: FxHashMap<String, Key> = FxHashMap::default();
        for r in self.rows.iter().filter(|r| r.alive && !r.edid.is_empty()) {
            if let Some(o) = seen.insert(r.edid.to_lowercase(), r.key) {
                if r.active || self.row(o).is_some_and(|x| x.active) {
                    out.push(Issue { sev: Severity::Warn, key: Some(r.key), text: tf!("EditorID «{}» совпадает с {}", r.edid, self.form_id(o)) });
                }
            }
        }
        if is_light(self.active_name(), self.active.header.h.flags) {
            for &k in self.active.records.keys().filter(|&&k| key_plugin(k) == me) {
                if key_id(k) > 0xFFF {
                    out.push(Issue { sev: Severity::Error, key: Some(k), text: t!("FormID вне диапазона ESL (больше FFF)").into() });
                } else if key_id(k) < 0x800 && self.active.header.version < 1.705 {
                    out.push(Issue { sev: Severity::Warn, key: Some(k), text: t!("FormID меньше 800 требует версии плагина 1.71").into() });
                }
            }
        }
        out.sort_by(|a, b| (a.sev, a.key).cmp(&(b.sev, b.key)));
        out
    }

    // ───── сохранение ─────

    /// Дерево групп с новыми записями на своих местах. Существующее не переставляется.
    fn layout(&self) -> Result<Vec<Slot>> {
        let mut tree = (*self.active.slots).clone();
        fn rename(s: &mut [Slot], m: &FxHashMap<Key, Key>) {
            for x in s {
                match x {
                    Slot::Rec(k) => *k = m.get(k).copied().unwrap_or(*k),
                    Slot::Group(_, k, c) => {
                        *k = k.map(|k| m.get(&k).copied().unwrap_or(k));
                        rename(c, m);
                    }
                }
            }
        }
        if !self.active.renamed.is_empty() {
            rename(&mut tree, &self.active.renamed);
        }
        let mut seen = FxHashSet::default();
        fn mark(s: &[Slot], seen: &mut FxHashSet<Key>) {
            for x in s {
                match x {
                    Slot::Rec(k) => {
                        seen.insert(*k);
                    }
                    Slot::Group(_, _, c) => mark(c, seen),
                }
            }
        }
        self.settle(&mut tree, None);
        mark(&tree, &mut seen);
        // Родители раньше вложенных: сначала верхний уровень, затем ячейки миров, затем содержимое ячеек и тем.
        let mut fresh: Vec<(u8, Option<(Key, u8)>, Sig, Key)> = self
            .active
            .records
            .iter()
            .filter(|(k, _)| !seen.contains(k))
            .map(|(&k, r)| {
                let p = self.active_parent(k);
                let depth = match p {
                    None => 0,
                    Some((_, 1)) => 1,
                    Some(_) => 2,
                };
                (depth, p, r.h.sig, k)
            })
            .collect();
        fresh.sort_by_key(|x| (x.0, x.1, group_rank(x.2), x.2, x.3));
        let mut i = 0;
        while i < fresh.len() {
            let (_, p, sig, _) = fresh[i];
            let same = |x: &(u8, Option<(Key, u8)>, Sig, Key)| if p.is_none() { x.1.is_none() && x.2 == sig } else { x.1 == p };
            let n = fresh[i..].iter().take_while(|x| same(x)).count();
            let keys: Vec<Key> = fresh[i..i + n].iter().map(|x| x.3).collect();
            i += n;
            let Some((parent, kind)) = p else {
                let top = top_group(&mut tree, sig);
                for k in keys {
                    if sig == *b"CELL" {
                        let id = key_id(k);
                        let b = child_group(top, 2, (id % 10).to_le_bytes(), None);
                        child_group(b, 3, (id / 10 % 10).to_le_bytes(), None).push(Slot::Rec(k));
                    } else {
                        top.push(Slot::Rec(k));
                    }
                }
                continue;
            };
            let list = find_owner(&mut tree, parent).with_context(|| tf!("не найдена запись-владелец {}", self.describe(parent)))?;
            let at = list.iter().position(|x| matches!(x, Slot::Rec(k) if *k == parent)).unwrap();
            // Содержимое ячейки делится на постоянное (8), временное (9) и видимое издалека (10).
            let outer = if matches!(kind, 8..=10) { 6 } else { kind as i32 };
            if !matches!(list.get(at + 1), Some(Slot::Group(g, Some(k), _)) if g.kind == outer && *k == parent) {
                list.insert(at + 1, Slot::Group(GroupHeader { label: [0; 4], kind: outer, stamp: 0, unk: 0 }, Some(parent), vec![]));
            }
            let Some(Slot::Group(_, _, inner)) = list.get_mut(at + 1) else { unreachable!() };
            for k in keys {
                match outer {
                    6 => child_group(inner, kind as i32, [0; 4], Some(parent)).push(Slot::Rec(k)),
                    1 => match self.cell_grid(k)? {
                        Some((x, y)) => {
                            let lab = |d: i32| {
                                let (x, y) = (x.div_euclid(d) as i16, y.div_euclid(d) as i16);
                                [y.to_le_bytes(), x.to_le_bytes()].concat().try_into().unwrap()
                            };
                            let b = child_group(inner, 4, lab(32), None);
                            child_group(b, 5, lab(8), None).push(Slot::Rec(k));
                        }
                        // Постоянная ячейка мира стоит первой, вне блоков.
                        None => inner.insert(0, Slot::Rec(k)),
                    },
                    _ => inner.push(Slot::Rec(k)),
                }
            }
        }
        // Порядок в файле должен совпадать с порядком разговора: у игры есть темы, где другого указания нет.
        let topics = self.moved_infos();
        if !topics.is_empty() {
            self.sort_infos(&mut tree, &topics);
        }
        Ok(tree)
    }
    /// Убрать записи, сменившие владельца, с прежних мест: дальше они встанут как новые.
    fn settle(&self, list: &mut Vec<Slot>, up: Up) {
        list.retain_mut(|x| match x {
            Slot::Rec(k) => !self.active.records.contains_key(k) || self.active_parent(*k) == up,
            Slot::Group(g, k, inner) => {
                let was = inner.len();
                self.settle(inner, k.map(|k| (k, g.kind as u8)).or(up));
                was == 0 || !inner.is_empty()
            }
        });
    }
    fn sort_infos(&self, slots: &mut [Slot], topics: &FxHashSet<Key>) {
        for x in slots {
            match x {
                Slot::Group(g, Some(t), ch) if g.kind == 7 && topics.contains(t) => {
                    let at: FxHashMap<Key, usize> = self.ordered_infos(*t).into_iter().enumerate().map(|(i, k)| (k, i)).collect();
                    ch.sort_by_key(|s| if let Slot::Rec(k) = s { at.get(k).copied().unwrap_or(usize::MAX) } else { usize::MAX });
                }
                Slot::Group(_, _, ch) => self.sort_infos(ch, topics),
                Slot::Rec(_) => {}
            }
        }
    }

    /// Координаты внешней ячейки; `None` — постоянная ячейка мира.
    fn cell_grid(&self, k: Key) -> Result<Option<(i32, i32)>> {
        let r = &self.active.records[&k];
        if r.h.flags & F_PERSISTENT != 0 {
            return Ok(None);
        }
        let subs = r.subs()?;
        let g = subs.iter().find(|s| s.sig == *b"XCLC" && s.data.len() >= 8).with_context(|| tf!("{}: у внешней ячейки нет координат", self.describe(k)))?;
        Ok(Some((u32at(&g.data, 0) as i32, u32at(&g.data, 4) as i32)))
    }

    /// Собрать файл плагина в памяти.
    pub fn build(&self) -> Result<Vec<u8>> {
        let me = self.active.idx;
        let mut body = vec![];
        let mut count = 0u32;
        fn emit(s: &Session, slots: &[Slot], out: &mut Vec<u8>, n: &mut u32) -> Result<()> {
            for x in slots {
                match x {
                    Slot::Rec(k) => {
                        if let Some(r) = s.active.records.get(k) {
                            r.write(out);
                            *n += 1;
                        }
                    }
                    Slot::Group(g, lk, ch) => {
                        let at = out.len();
                        let mut h = *g;
                        if let Some(k) = lk {
                            h.label = s.local(*k).context(t!("метка группы ссылается на отсутствующий мастер"))?.to_le_bytes();
                        }
                        out.extend(b"GRUP\0\0\0\0");
                        out.extend(h.label);
                        out.extend(h.kind.to_le_bytes());
                        out.extend(h.stamp.to_le_bytes());
                        out.extend(h.unk.to_le_bytes());
                        let cnt = *n;
                        *n += 1;
                        emit(s, ch, out, n)?;
                        // Группу, опустевшую после удаления записей, не пишем (изначально пустую — сохраняем).
                        if out.len() == at + 24 && !ch.is_empty() {
                            out.truncate(at);
                            *n = cnt;
                            continue;
                        }
                        let len = (out.len() - at) as u32;
                        out[at + 4..at + 8].copy_from_slice(&len.to_le_bytes());
                    }
                }
            }
            Ok(())
        }
        emit(self, &self.layout()?, &mut body, &mut count)?;
        let mut h = self.active.header.clone();
        h.num_records = count;
        if h.h.flags & F_ESM != 0 {
            self.add_onam(&mut h);
        }
        let mut out = vec![];
        h.write(&mut out);
        out.extend(body);

        // Независимая проверка: разбираем получившийся файл и сверяем каждую запись.
        let (h2, start) = Header::read(&out)?;
        ensure!(h2.masters == h.masters, t!("самопроверка: список мастеров не совпал"));
        let mut n = 0;
        walk(&out, start, |e| {
            if let Ev::Rec { h, payload, .. } = e {
                let k = self.global(me, h.form_id).context(t!("самопроверка: нулевой FormID"))?;
                let r = self.active.records.get(&k).context(t!("самопроверка: лишняя запись"))?;
                ensure!(r.h == h && r.payload[..] == *payload, tf!("самопроверка: запись {} повреждена", self.describe(k)));
                n += 1;
            }
            Ok(())
        })?;
        ensure!(n == self.active.records.len(), tf!("самопроверка: записано {n} записей из {}", self.active.records.len()));
        Ok(out)
    }

    /// Мастер-файл перечисляет в ONAM переопределённые временные объекты, иначе игра их не увидит.
    fn add_onam(&self, h: &mut Header) {
        let me = self.active.idx;
        let at = h.subs.iter().position(|s| s.sig == *b"ONAM");
        let had: FxHashSet<u32> = at.map(|i| h.subs[i].data.chunks_exact(4).map(|c| u32at(c, 0)).collect()).unwrap_or_default();
        let old = &self.base.plugins[me as usize].bytes;
        let mut add: Vec<u32> = self
            .active
            .records
            .iter()
            .filter(|(k, r)| key_plugin(**k) != me && ONAM_SIGS.contains(&&r.h.sig) && r.h.flags & F_PERSISTENT == 0)
            .filter_map(|(k, _)| self.local(*k))
            .filter(|f| !had.contains(f))
            .collect();
        // Файл, где список изначально неполон, без правок не трогаем.
        if add.is_empty() || (!old.is_empty() && !self.dirty()) {
            return;
        }
        add.sort_unstable();
        let i = at.unwrap_or_else(|| {
            let i = h.subs.iter().position(|s| matches!(&s.sig, b"SCRN" | b"INTV" | b"INCC")).unwrap_or(h.subs.len());
            h.subs.insert(i, Sub::new(b"ONAM", vec![]));
            i
        });
        h.subs[i].data.extend(add.iter().flat_map(|f| f.to_le_bytes()));
    }

    /// Файлы строк, которые изменились: путь и содержимое.
    fn build_strings(&self) -> Vec<(PathBuf, Vec<u8>)> {
        if self.active.text.is_empty() {
            return vec![];
        }
        let path = &self.plugin(self.active.idx).path;
        let data = path.parent().unwrap();
        let dir = crate::env::strings_dir(data).unwrap_or_else(|| data.join("Strings"));
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let mut out = vec![];
        for (li, (lang, base)) in self.active.langs.iter().enumerate() {
            let mut t = base.clone();
            for (&id, (table, s)) in self.active.text.iter() {
                // Правка существующей строки касается одного языка; новая нужна во всех.
                if li == 0 || !base.contains(id) {
                    t.set(id, *table, s);
                }
            }
            for (table, ext) in crate::strings::TABLES {
                let (a, b) = (t.write(table), base.write(table));
                if a != b {
                    out.push((dir.join(format!("{stem}_{lang}.{ext}")), a));
                }
            }
        }
        out
    }

    /// Сохранить активный плагин. Возвращает путь резервной копии прежней версии.
    pub fn save(&mut self, backups: &Path, force: bool) -> Result<Option<PathBuf>> {
        let done = self.snapshot().save(backups, force)?;
        self.saved(&done);
        Ok(done.backup)
    }
    /// Принять итог сохранения снимка. Правки, сделанные за это время, остаются несохранёнными.
    pub fn saved(&mut self, d: &Saved) {
        self.active.stamp = d.stamp;
        self.saved_at = Some(d.at);
        self.seal();
    }

    fn write_files(&self, backups: &Path, force: bool) -> Result<(Option<PathBuf>, Stamp, Vec<String>)> {
        if let Some(i) = self.validate().into_iter().find(|i| i.sev == Severity::Error && i.text.contains("ESL")) {
            bail!(tf!("сохранение остановлено: {}: {}", i.key.map(|k| self.describe(k)).unwrap_or_default(), i.text));
        }
        let path = self.plugin(self.active.idx).path.clone();
        let now = stamp(&path);
        if !force && now != self.active.stamp {
            bail!(tf!("CHANGED: файл {} изменён другой программой после открытия", path.display()));
        }
        let data = self.build()?;
        let mut files = self.build_strings();
        let seq = self.build_seq();
        let seq_path = crate::env::subdir(path.parent().unwrap(), "Seq").join(format!("{}.seq", path.file_stem().unwrap_or_default().to_string_lossy()));
        // Creation Kit забывает обновлять SEQ; мы делаем это при каждом сохранении.
        let had = std::fs::read(&seq_path).ok();
        let mut notes = vec![];
        if let Some(old) = &had {
            // В списке, который составили не мы, могут быть квесты без флага: молча их не убираем.
            let now: FxHashSet<u32> = seq.chunks_exact(4).map(|c| u32at(c, 0)).collect();
            let gone: Vec<String> = old.chunks_exact(4).map(|c| u32at(c, 0)).filter(|f| !now.contains(f)).map(|f| self.global(self.active.idx, f).map_or(format!("{f:08X}"), |k| self.describe(k))).collect();
            if !gone.is_empty() {
                notes.push(tf!("из файла Seq убраны квесты без Start Game Enabled ({}): {}", gone.len(), gone.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
            }
        }
        if had.as_deref() != Some(&seq[..]) && (had.is_some() || !seq.is_empty()) {
            files.push((seq_path, seq));
        }
        files.push((path.clone(), data));
        // Сначала копии всех прежних версий, и только потом первая запись.
        let secs = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let time = crate::env::utc_stamp(secs);
        let mut saved: Vec<Option<PathBuf>> = vec![];
        for (p, _) in &files {
            if !p.exists() {
                saved.push(None);
                continue;
            }
            std::fs::create_dir_all(backups).with_context(|| tf!("не удалось создать папку копий {}", backups.display()))?;
            let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let b = (0..).map(|i| backups.join(if i == 0 { format!("{name}.{time}.bak") } else { format!("{name}.{time}-{i}.bak") })).find(|b| !b.exists()).unwrap();
            std::fs::copy(p, &b).context(t!("не удалось сделать резервную копию, файлы не тронуты"))?;
            saved.push(Some(b));
        }
        for (p, _) in &files {
            std::fs::create_dir_all(p.parent().unwrap())?;
        }
        for i in 0..files.len() {
            if let Err(e) = write_atomic(&files[i].0, &files[i].1) {
                // Плагин и строки должны соответствовать друг другу: возвращаем уже записанное.
                for j in 0..i {
                    match &saved[j] {
                        Some(b) => drop(std::fs::copy(b, &files[j].0)),
                        None => drop(std::fs::remove_file(&files[j].0)),
                    }
                }
                return Err(e.context(t!("сохранение не выполнено, прежние файлы возвращены")));
            }
        }
        Ok((saved.pop().unwrap(), stamp(&path), notes))
    }

    /// Кто в активном плагине ссылается на запись.
    /// То же для многих сразу: записи читаются один раз.
    pub(crate) fn active_refs_any(&self, targets: &FxHashSet<Key>) -> Vec<Key> {
        let me = self.active.idx;
        self.active.records.par_iter().filter(|(k, r)| !targets.contains(*k) && rec_refs(&r.h, &r.payload, self.plugin(me).localized(), |f| self.global(me, f), |g| self.sig_of(g)).iter().any(|g| targets.contains(g))).map(|x| *x.0).collect()
    }
    pub fn active_refs(&self, target: Key) -> Vec<Key> {
        let me = self.active.idx;
        self.active
            .records
            .par_iter()
            .filter(|(&k, r)| rec_refs(&r.h, &r.payload, self.plugin(me).localized(), |f| self.global(me, f), |g| self.sig_of(g)).contains(&target) && k != target)
            .map(|(&k, _)| k)
            .collect()
    }
}

/// Все ссылки записи.
fn rec_refs(h: &RecHeader, payload: &[u8], localized: bool, global: impl Fn(u32) -> Option<Key> + Sync, sig_of: impl Fn(Key) -> Option<Sig> + Sync) -> Vec<Key> {
    let mut v = vec![];
    let Ok(subs) = decode_subs(h, payload) else { return v };
    let so = |f: u32| global(f).and_then(&sig_of);
    let cx = Cx { localized, text: &|_| None, version: h.version, sig_of: &so };
    let dec = tree::decode_rec(schema().get_or_common(h.sig), &subs, &cx);
    tree::forms(&dec.nodes, &mut |_, _, f, _| v.extend(global(f)));
    v.sort_unstable();
    v.dedup();
    v
}

fn top_group(tree: &mut Vec<Slot>, sig: Sig) -> &mut Vec<Slot> {
    let i = tree.iter().position(|x| matches!(x, Slot::Group(g, ..) if g.kind == 0 && g.label == sig)).unwrap_or_else(|| {
        // Новая группа встаёт по порядку Creation Kit перед первой, которая должна идти позже.
        let i = tree.iter().position(|x| matches!(x, Slot::Group(g, ..) if group_rank(g.label) > group_rank(sig))).unwrap_or(tree.len());
        tree.insert(i, Slot::Group(GroupHeader::top(sig), None, vec![]));
        i
    });
    let Slot::Group(_, _, v) = &mut tree[i] else { unreachable!() };
    v
}
fn child_group(list: &mut Vec<Slot>, kind: i32, label: [u8; 4], key: Option<Key>) -> &mut Vec<Slot> {
    let i = list.iter().position(|x| matches!(x, Slot::Group(g, k, _) if g.kind == kind && (key.is_some() && *k == key || key.is_none() && g.label == label))).unwrap_or_else(|| {
        // Постоянные объекты ячейки идут раньше временных.
        let i = list.iter().position(|x| matches!(x, Slot::Group(g, ..) if g.kind > kind)).unwrap_or(list.len());
        list.insert(i, Slot::Group(GroupHeader { label, kind, stamp: 0, unk: 0 }, key, vec![]));
        i
    });
    let Slot::Group(_, _, v) = &mut list[i] else { unreachable!() };
    v
}
/// Список, в котором лежит запись.
fn find_owner(list: &mut Vec<Slot>, k: Key) -> Option<&mut Vec<Slot>> {
    if list.iter().any(|x| matches!(x, Slot::Rec(r) if *r == k)) {
        return Some(list);
    }
    list.iter_mut().find_map(|x| match x {
        Slot::Group(_, _, c) => find_owner(c, k),
        _ => None,
    })
}

/// Обратный индекс ссылок по всем плагинам, кроме активного. Строится в фоне.
pub struct Refs(Vec<(Key, Key)>);
impl Refs {
    pub fn build(b: &Base) -> Refs {
        let mut v: Vec<(Key, Key)> = b
            .entries
            .par_iter()
            .flat_map_iter(|e| {
                let (h, p) = b.payload(e);
                rec_refs(&h, p, b.plugins[e.plugin as usize].localized(), |f| b.global(e.plugin, f), |k| b.sig_of(k)).into_iter().map(move |t| (t, e.key))
            })
            .collect();
        v.par_sort_unstable();
        v.dedup();
        Refs(v)
    }
    pub fn of(&self, k: Key) -> &[(Key, Key)] {
        let a = self.0.partition_point(|x| x.0 < k);
        let n = self.0[a..].partition_point(|x| x.0 == k);
        &self.0[a..a + n]
    }
}
