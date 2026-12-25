//! Лицо NPC для FaceGen: части головы, морфы и слои окраски, какими их описывают записи.
use crate::actor::{source, textures, Got, TRAITS};
use crate::session::{key_id, key_plugin, Key, Session};
use crate::tree::{find, Val};

/// Часть головы: `HDPT`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bit {
    /// EditorID: так же называется форма в готовой голове.
    pub name: String,
    /// 1 — лицо, 2 — глаза, 3 — волосы, 6 — брови.
    pub kind: i64,
    pub path: String,
    /// Файлы морфов: расы, мимики, ползунков создания персонажа.
    pub morphs: [String; 3],
    pub textures: Option<[String; 8]>,
    pub color: Option<[u8; 3]>,
    /// Дополнительная часть другой: ресницы, линия волос.
    pub extra: bool,
}
/// Слой окраски лица.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub index: i64,
    /// Вид маски из записи расы: 6 — тон кожи.
    pub kind: i64,
    pub mask: String,
    pub color: [u8; 4],
    pub value: f32,
    pub preset: i64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Face {
    /// Плагин, где NPC создан, и номер в нём: так называются готовые файлы.
    pub plugin: String,
    pub id: u32,
    pub female: bool,
    /// От 0 до 100.
    pub weight: f32,
    pub race: String,
    /// Раса, под именем которой морф лежит в файле; у вампиров — обычная раса.
    pub kin: String,
    pub bits: Vec<Bit>,
    /// Девятнадцать ползунков в порядке записи.
    pub sliders: Vec<f32>,
    /// Нос, неизвестное, глаза, рот; −1 — не выбрано.
    pub shapes: [i64; 4],
    pub layers: Vec<Layer>,
    /// Раса вампиров: им нужен морф клыков и впалых щёк.
    pub vampire: bool,
    /// Внешность берётся у шаблона: своего лица такому NPC не нужно.
    pub borrowed: bool,
    pub skin: Option<[f32; 3]>,
    pub hair: Option<[u8; 3]>,
}
/// Имена ползунков `NAM9` в схеме, по порядку.
pub const SLIDERS: [&str; 19] = ["NoseLong", "NoseUp", "JawUp", "JawWide", "JawForward", "CheeksUp", "CheeksForward", "EyesUp", "EyesIn", "BrowsUp", "BrowsIn", "BrowsForward", "LipsUp", "LipsIn", "ChinWide", "ChinUp", "ChinUnderbite", "EyesForward", "Vampire"];

impl Face {
    /// `actors\character\facegendata\facegeom\<плагин>\<номер>.nif`
    pub fn model(&self) -> String {
        format!("meshes\\actors\\character\\facegendata\\facegeom\\{}\\{:08x}.nif", self.plugin.to_lowercase(), self.id)
    }
    pub fn tint(&self) -> String {
        format!("textures\\actors\\character\\facegendata\\facetint\\{}\\{:08x}.dds", self.plugin.to_lowercase(), self.id)
    }
}

/// Прочитать лицо. `None` — у этой расы голова не из FaceGen или запись не NPC.
pub fn face(s: &Session, npc: Key) -> Option<Face> {
    if s.sig_of(npc) != Some(*b"NPC_") {
        return None;
    }
    sheet(s, npc, source(s, npc, TRAITS, &mut vec![])?)
}
/// NPC активного плагина, которым нужен свой файл лица: новые и те, чья внешность отличается от прежней.
pub fn needed(s: &Session) -> Vec<(Key, Face)> {
    let mut v: Vec<(Key, Face)> = s.active.records.iter().filter(|r| r.1.h.sig == *b"NPC_").filter_map(|(k, _)| {
        let f = face(s, *k).filter(|f| !f.borrowed)?;
        // Прежняя запись — последняя перед активным плагином.
        let old = s.versions(*k).into_iter().rev().nth(1);
        let same = old.and_then(|p| sheet(s, *k, Got { k: *k, plugin: p, d: s.decode(*k, p).ok()?.2 })).is_some_and(|o| Face { borrowed: false, ..o } == f);
        (!same).then_some((*k, f))
    }).collect();
    v.sort_by_key(|x| x.0);
    v
}
fn sheet(s: &Session, npc: Key, me: Got) -> Option<Face> {
    let race = Got::new(s, me.form(s, "Race")?)?;
    if race.int("DATA.Flags") & 2 == 0 {
        return None;
    }
    let p = s.plugin(key_plugin(npc));
    let female = me.int("Config.Flags") & 1 != 0;
    let sex = if female { "Female" } else { "Male" };
    let color = |k: Option<Key>| match Got::new(s, k?)?.val("CNAM") {
        Some(Val::Bytes(b)) if b.len() >= 3 => Some([b[0], b[1], b[2]]),
        _ => None,
    };
    let mut out = Face { plugin: p.name.clone(), id: key_id(npc), female, weight: me.f("Weight").unwrap_or(50.0), race: race.text("EditorID"), ..Default::default() };
    out.vampire = race.forms(s, "Keywords", "").into_iter().any(|k| Got::new(s, k).is_some_and(|g| g.text("EditorID").eq_ignore_ascii_case("Vampire")));
    out.borrowed = Got::new(s, npc).is_some_and(|g| g.int("Config.TemplateFlags") & TRAITS != 0 && g.form(s, "Template").is_some());
    out.kin = race.form(s, "MorphRace").and_then(|k| Got::new(s, k)).map_or_else(|| out.race.clone(), |g| g.text("EditorID"));
    out.skin = (|| Some([me.f("TextureLighting.R")?, me.f("TextureLighting.G")?, me.f("TextureLighting.B")?]))();
    out.hair = color(me.form(s, "HairColor").or_else(|| race.form(s, &format!("DefaultHairColors.{sex}"))));
    out.sliders = SLIDERS.iter().map(|n| me.f(&format!("FaceMorph.{n}")).unwrap_or(0.0)).collect();
    out.shapes = ["Nose", "Unknown", "Eyes", "Mouth"].map(|n| if me.val(&format!("FaceParts.{n}")).is_some() { me.int(&format!("FaceParts.{n}")) as i32 as i64 } else { -1 });

    let own = me.forms(s, "HeadParts", "");
    let kind = |k: &Key| Got::new(s, *k).map_or(0, |g| g.int("Type"));
    let have: Vec<i64> = own.iter().map(kind).collect();
    let base = race.forms(s, &format!("HeadData.{sex}HeadData.HeadParts"), "Head");
    let mut todo: Vec<(Key, bool)> = own.into_iter().chain(base.into_iter().filter(|k| !have.contains(&kind(k)))).map(|k| (k, false)).rev().collect();
    while let Some((k, extra)) = todo.pop() {
        let Some(g) = Got::new(s, k).filter(|_| out.bits.len() < 64) else { continue };
        todo.extend(g.forms(s, "ExtraParts", "").into_iter().rev().map(|k| (k, true)));
        let mut b = Bit { name: g.text("EditorID"), kind: g.int("Type"), path: g.text("Model"), extra, color: color(g.form(s, "Color")), ..Default::default() };
        for n in find(&g.d.nodes, "Parts").map_or(&[][..], |n| &n.children) {
            let get = |key: &str| n.children.iter().find(|c| c.key == key).and_then(|c| c.val());
            if let (Some(Val::Int(t @ 0..=2)), Some(Val::Str(f))) = (get("PartType"), get("Filename")) {
                b.morphs[*t as usize] = f.trim_end_matches('\0').to_string();
            }
        }
        b.textures = if b.kind == 1 { me.form(s, "HeadTexture") } else { None }.or_else(|| g.form(s, "TextureSet")).and_then(|k| textures(s, k));
        out.bits.push(b);
    }
    // CK складывает части в обратном порядке: сначала рот и лицо, потом волосы, брови, глаза.
    out.bits.reverse();
    // Маски расы, на которые ссылаются слои NPC.
    let masks: Vec<(i64, i64, String)> = find(&race.d.nodes, &format!("HeadData.{sex}HeadData.TintMasks")).map_or(&[][..], |n| &n.children).iter().map(|n| {
        let get = |key: &str| n.children.iter().find(|c| c.key == key).and_then(|c| c.val());
        let int = |key: &str| if let Some(Val::Int(i)) = get(key) { *i } else { -1 };
        (int("Index"), int("MaskType"), if let Some(Val::Str(t)) = get("FileName") { t.trim_end_matches('\0').into() } else { String::new() })
    }).collect();
    for n in find(&me.d.nodes, "Tints").map_or(&[][..], |n| &n.children) {
        let get = |key: &str| n.children.iter().find(|c| c.key == key).and_then(|c| c.val());
        let int = |key: &str| if let Some(Val::Int(i)) = get(key) { *i } else { -1 };
        let index = int("Index");
        let (kind, mask) = masks.iter().find(|m| m.0 == index).map_or((-1, String::new()), |m| (m.1, m.2.clone()));
        let color = if let Some(Val::Bytes(b)) = get("Color") { std::array::from_fn(|i| b.get(i).copied().unwrap_or(0)) } else { [0; 4] };
        let value = match get("Value") { Some(Val::Div(v)) => *v as f32, Some(Val::Int(v)) => *v as f32 / 100.0, _ => 0.0 };
        out.layers.push(Layer { index, kind, mask, color, value, preset: int("Preset") });
    }
    Some(out)
}
