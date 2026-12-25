//! Из чего складывается внешность NPC: скелет, тело, одежда, голова, тон кожи и цвет волос.
//!
//! Здесь только записи: файлы моделей читает тот, кто рисует.
use crate::Sig;
use crate::session::{key_id, Key, Session};
use crate::tree::{find, Decoded, Node, Val};

/// Замена текстур из записи: форма в модели → её восемь текстур в порядке `TXST`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Swap {
    pub shape: String,
    pub index: i32,
    pub textures: [String; 8],
}

/// Модель, надетая на скелет.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    /// Запись, из которой взята модель.
    pub from: String,
    pub path: String,
    /// Модель для веса 0, если тело меняется ползунком; `path` тогда для веса 100.
    pub thin: Option<String>,
    pub swaps: Vec<Swap>,
    /// Текстуры кожи: они заменяют кожу во всей модели.
    pub skin: Option<[String; 8]>,
    /// Слоты, занятые другими моделями: такие куски этой не видны.
    pub hidden: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Actor {
    pub skeleton: String,
    pub female: bool,
    /// От 0 до 1.
    pub weight: f32,
    pub parts: Vec<Part>,
    /// Готовая голова из FaceGen; её может не быть.
    pub face: String,
    /// Части головы без FaceGen: общие для всех, без черт лица.
    pub head: Vec<Part>,
    /// Лицо по записи: по нему голова собирается без готового файла.
    pub sheet: Option<crate::face::Face>,
    /// NPC правится в активном плагине: готовый файл мог устареть.
    pub mine: bool,
    /// Слоты, закрытые одеждой: по ним скрываются голова и волосы.
    pub covered: u32,
    pub skin: Option<[f32; 3]>,
    pub hair: Option<[f32; 3]>,
    pub notes: Vec<String>,
}

pub(crate) const TRAITS: i64 = 1;
const INVENTORY: i64 = 1 << 8;
/// Длиннее бывают только цепочки, замкнутые сами на себя.
const DEEP: usize = 16;

/// Запись вместе с номером плагина: ссылки в ней даны в его нумерации.
pub(crate) struct Got {
    pub k: Key,
    pub plugin: u16,
    pub d: Decoded,
}
impl Got {
    pub(crate) fn new(s: &Session, k: Key) -> Option<Got> {
        let (plugin, d) = s.decode_winner(k).ok()?;
        Some(Got { k, plugin, d })
    }
    pub(crate) fn val(&self, path: &str) -> Option<&Val> {
        find(&self.d.nodes, path)?.val()
    }
    pub(crate) fn int(&self, path: &str) -> i64 {
        if let Some(Val::Int(i)) = self.val(path) { *i } else { 0 }
    }
    pub(crate) fn f(&self, path: &str) -> Option<f32> {
        if let Some(Val::F32(x)) = self.val(path) { Some(*x) } else { None }
    }
    pub(crate) fn text(&self, path: &str) -> String {
        if let Some(Val::Str(t)) = self.val(path) { t.trim_end_matches('\0').to_string() } else { String::new() }
    }
    pub(crate) fn form(&self, s: &Session, path: &str) -> Option<Key> {
        form(s, self.plugin, self.val(path))
    }
    /// Ссылки списка; `inner` — путь к ссылке внутри его элемента.
    pub(crate) fn forms(&self, s: &Session, list: &str, inner: &str) -> Vec<Key> {
        let Some(n) = find(&self.d.nodes, list) else { return vec![] };
        n.children.iter().filter_map(|c| form(s, self.plugin, if inner.is_empty() { c.val() } else { find(&c.children, inner)?.val() })).collect()
    }
}
fn form(s: &Session, plugin: u16, v: Option<&Val>) -> Option<Key> {
    let Some(Val::Form(f)) = v else { return None };
    s.global(plugin, *f)
}
fn child<'a>(n: &'a Node, key: &str) -> Option<&'a Val> {
    n.children.iter().find(|c| c.key == key)?.val()
}

/// Замены текстур, где бы в записи они ни лежали.
pub fn swaps(s: &Session, plugin: u16, nodes: &[Node]) -> Vec<Swap> {
    nodes.iter().flat_map(|n| match (child(n, "Name"), child(n, "Index"), child(n, "Texture")) {
        (Some(Val::Str(shape)), Some(Val::Int(i)), Some(t)) => form(s, plugin, Some(t)).and_then(|t| textures(s, t)).map(|textures| Swap { shape: shape.clone(), index: *i as i32, textures }).into_iter().collect(),
        _ => swaps(s, plugin, &n.children),
    }).collect()
}

/// Восемь путей из набора текстур.
pub fn textures(s: &Session, k: Key) -> Option<[String; 8]> {
    let g = Got::new(s, k)?;
    (s.sig_of(k) == Some(*b"TXST")).then(|| ["Diffuse", "NormalGloss", "EnvironmentMaskSubsurfaceTint", "GlowDetailMap", "Height", "Environment", "Multilayer", "BacklightMaskSpecular"].map(|f| g.text(f)))
}

/// Список предметов или NPC → то, что из него выпадает. Случайного выбора нет: берётся первая подходящая запись.
fn pick(s: &Session, k: Key, list: Sig, out: &mut Vec<Key>, notes: &mut Vec<String>, deep: usize) {
    if s.sig_of(k) != Some(list) {
        out.push(k);
        return;
    }
    let Some(g) = Got::new(s, k).filter(|_| deep < DEEP) else { return };
    let inner = if &list == b"LVLN" { "Entry.Npc" } else { "Entry.Item" };
    let all = g.forms(s, "Entries", inner);
    // Флаг «использовать все» выдаёт список целиком.
    let whole = &list == b"LVLI" && g.int("Flags") & 4 != 0;
    if !whole && all.len() > 1 {
        notes.push(tf!("{}: из {} вариантов показан первый", s.describe(k), all.len()));
    }
    for x in all.into_iter().take(if whole { usize::MAX } else { 1 }) {
        pick(s, x, list, out, notes, deep + 1);
    }
}

/// Тот, у кого NPC берёт часть данных: сам он или шаблон.
pub(crate) fn source(s: &Session, k: Key, flag: i64, notes: &mut Vec<String>) -> Option<Got> {
    let mut g = Got::new(s, k)?;
    for _ in 0..DEEP {
        if g.int("Config.TemplateFlags") & flag == 0 {
            return Some(g);
        }
        let Some(t) = g.form(s, "Template") else { return Some(g) };
        let mut npc = vec![];
        pick(s, t, *b"LVLN", &mut npc, notes, 0);
        let Some(next) = npc.first().and_then(|k| Got::new(s, *k)) else {
            notes.push(tf!("{}: шаблон пуст", s.describe(t)));
            return Some(g);
        };
        g = next;
    }
    notes.push(t!("Шаблоны ссылаются друг на друга по кругу").into());
    None
}

/// Модель брони, выбранная для этой расы и пола.
struct Worn {
    part: Part,
    slots: u32,
    /// Чем больше, тем важнее при споре за слот; кожа проигрывает любой одежде.
    rank: (bool, i64),
}

fn slots(g: &Got) -> u32 {
    (g.int("Body.Slots") | g.int("BodyOld.Slots")) as u32
}

struct Who<'a> {
    race: &'a Got,
    /// Раса, по которой подбирается броня, если своей модели нет.
    kin: Option<Key>,
    female: bool,
}

fn wear(s: &Session, armor: Key, clothes: bool, w: &Who, notes: &mut Vec<String>) -> Vec<Worn> {
    let Some(a) = Got::new(s, armor) else { return vec![] };
    let addons: Vec<Got> = a.forms(s, "Armature", "").into_iter().filter_map(|k| Got::new(s, k)).collect();
    let fits = |r: Key| -> Vec<&Got> { addons.iter().filter(|x| x.form(s, "Race") == Some(r) || x.forms(s, "Races", "").contains(&r)).collect() };
    let mut mine = fits(w.race.k);
    if let (true, Some(k)) = (mine.is_empty(), w.kin) {
        mine = fits(k);
    }
    if mine.is_empty() {
        notes.push(tf!("{}: нет модели для расы {}", s.describe(armor), s.describe(w.race.k)));
    }
    mine.into_iter().filter_map(|x| {
        let (mut sex, other) = if w.female { (("Female", "Male"), "Male") } else { (("Male", "Female"), "Female") };
        // Модели для этого пола нет — берётся модель другого.
        if x.text(&format!("{}Model", sex.0)).is_empty() {
            sex = (other, sex.0);
        }
        let sex = sex.0;
        let path = x.text(&format!("{sex}Model"));
        if path.is_empty() {
            return None;
        }
        let slider = x.int(&format!("Data.{sex}Slider")) & 2 != 0;
        let low = path.to_lowercase();
        let thin = (slider && low.ends_with("_1.nif")).then(|| format!("{}_0.nif", &path[..path.len() - 6]));
        let swaps = find(&x.d.nodes, &format!("{sex}Textures")).map_or(vec![], |n| swaps(s, x.plugin, std::slice::from_ref(n)));
        let skin = x.form(s, &format!("{sex}Skin")).and_then(|k| textures(s, k));
        Some(Worn { slots: slots(x), rank: (clothes, x.int(&format!("Data.{sex}Priority"))), part: Part { from: s.describe(x.k), path, thin, swaps, skin, hidden: 0 } })
    }).collect()
}

/// Собрать внешность NPC. `None` — это не NPC или запись не читается.
pub fn look(s: &Session, npc: Key) -> Option<Actor> {
    if s.sig_of(npc) != Some(*b"NPC_") {
        return None;
    }
    let mut out = Actor::default();
    let n = &mut out.notes;
    let me = source(s, npc, TRAITS, n)?;
    out.female = me.int("Config.Flags") & 1 != 0;
    out.weight = (me.f("Weight").unwrap_or(50.0) / 100.0).clamp(0.0, 1.0);
    let Some(race) = me.form(s, "Race").and_then(|k| Got::new(s, k)) else {
        n.push(t!("У NPC не указана раса").into());
        return Some(out);
    };
    let sex = if out.female { "Female" } else { "Male" };
    out.skeleton = race.text(&format!("{sex}SkeletalModel"));
    if out.skeleton.is_empty() {
        out.skeleton = race.text("MaleSkeletalModel");
    }
    let who = Who { race: &race, kin: race.form(s, "ArmorRace"), female: out.female };

    // Тело — тоже броня: своя у NPC либо общая у расы.
    let mut worn: Vec<Worn> = me.form(s, "Skin").or_else(|| race.form(s, "Skin")).map_or(vec![], |k| wear(s, k, false, &who, n));
    let outfit = source(s, npc, INVENTORY, n).and_then(|g| Got::new(s, g.form(s, "DefaultOutfit")?));
    let mut busy: Vec<(u32, Key)> = vec![];
    if let Some(o) = &outfit {
        let mut items = vec![];
        o.forms(s, "Items", "").into_iter().for_each(|k| pick(s, k, *b"LVLI", &mut items, n, 0));
        for k in items {
            // Одна вещь в комплекте бывает записана дважды.
            let Some(a) = Got::new(s, k).filter(|_| s.sig_of(k) == Some(*b"ARMO") && busy.iter().all(|b| b.1 != k)) else { continue };
            // Два предмета на один слот надеть нельзя.
            if let Some((_, by)) = busy.iter().find(|b| b.0 & slots(&a) != 0) {
                n.push(tf!("{}: слот уже занят, предмет не надет (надет {})", s.describe(k), s.describe(*by)));
                continue;
            }
            busy.push((slots(&a), k));
            worn.extend(wear(s, k, true, &who, n));
        }
    }
    // У каждого слота один хозяин; модель, которой не досталось ни одного, не видна вовсе.
    let owner = |slot: u32| (0..worn.len()).filter(|i| worn[*i].slots >> slot & 1 != 0).max_by_key(|i| (worn[*i].rank, std::cmp::Reverse(*i)));
    let own: Vec<Option<usize>> = (0..32).map(owner).collect();
    let mask = |f: &dyn Fn(usize) -> bool| own.iter().enumerate().filter(|(_, o)| o.is_some_and(f)).fold(0u32, |m, (i, _)| m | 1 << i);
    out.covered = mask(&|i| worn[i].rank.0);
    let hidden: Vec<u32> = (0..worn.len()).map(|i| mask(&|o| o != i)).collect();
    out.parts = worn.into_iter().zip(hidden).filter(|(w, h)| w.slots == 0 || w.slots & !h != 0).map(|(w, hidden)| Part { hidden, ..w.part }).collect();

    let rgb = |k: Option<Key>| {
        let g = Got::new(s, k?)?;
let Some(Val::Bytes(b)) = g.val("CNAM") else { return None };
        Some([b[0], b[1], b[2]].map(|x| x as f32 / 255.0))
    };
    out.hair = rgb(me.form(s, "HairColor"));
    out.skin = (|| Some([me.f("TextureLighting.R")?, me.f("TextureLighting.G")?, me.f("TextureLighting.B")?]))();

    // Голова FaceGen есть только у рас с этим флагом. Файл назван по плагину, где NPC создан.
    if race.int("DATA.Flags") & 2 != 0 {
        out.sheet = crate::face::face(s, me.k);
        out.mine = s.active.records.contains_key(&me.k);
        let p = s.plugin(crate::session::key_plugin(me.k));
        let id = key_id(me.k) & if p.light() { 0xFFF } else { 0xFF_FFFF };
        out.face = format!("actors\\character\\facegendata\\facegeom\\{}\\{id:08X}.nif", p.name);
        // Части головы: свои, а каких нет — от расы.
        let own = me.forms(s, "HeadParts", "");
        let kind = |k: &Key| Got::new(s, *k).map_or(0, |g| g.int("Type"));
        let have: Vec<i64> = own.iter().map(kind).collect();
        let base = race.forms(s, &format!("HeadData.{sex}HeadData.HeadParts"), "Head");
        let mut todo: Vec<Key> = own.into_iter().chain(base.into_iter().filter(|k| !have.contains(&kind(k)))).rev().collect();
        while let Some(g) = todo.pop().and_then(|k| Got::new(s, k)) {
            // Дополнительные части (ресницы, затылок) рисуются вместе с основной.
            if out.head.len() < 64 {
                todo.extend(g.forms(s, "ExtraParts", ""));
            }
            let path = g.text("Model");
            if !path.is_empty() {
                let skin = if g.int("Type") == 1 { me.form(s, "HeadTexture") } else { None }.or_else(|| g.form(s, "TextureSet")).and_then(|k| textures(s, k));
                out.head.push(Part { from: s.describe(g.k), path, skin, ..Default::default() });
            }
        }
    }
    Some(out)
}
