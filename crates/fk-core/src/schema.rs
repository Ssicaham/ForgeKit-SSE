//! Декларативная схема записей. Читается из `schema/skyrimse.txt` один раз при старте.
use crate::Sig;
use rustc_hash::FxHashMap;
use std::sync::OnceLock;

#[derive(Debug)]
pub struct EnumDef {
    pub items: Vec<(i64, String)>,
}
impl EnumDef {
    pub fn name(&self, v: i64) -> Option<&str> {
        self.items.iter().find(|(k, _)| *k == v).map(|(_, n)| n.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Int {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
}
impl Int {
    pub fn size(self) -> usize {
        match self {
            Int::U8 | Int::I8 => 1,
            Int::U16 | Int::I16 => 2,
            Int::U32 | Int::I32 => 4,
        }
    }
    pub fn range(self) -> (i64, i64) {
        match self {
            Int::U8 => (0, 255),
            Int::I8 => (-128, 127),
            Int::U16 => (0, 65535),
            Int::I16 => (-32768, 32767),
            Int::U32 => (0, u32::MAX as i64),
            Int::I32 => (i32::MIN as i64, i32::MAX as i64),
        }
    }
    pub fn read(self, b: &[u8]) -> i64 {
        match self {
            Int::U8 => b[0] as i64,
            Int::I8 => b[0] as i8 as i64,
            Int::U16 => u16::from_le_bytes([b[0], b[1]]) as i64,
            Int::I16 => i16::from_le_bytes([b[0], b[1]]) as i64,
            Int::U32 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64,
            Int::I32 => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decider {
    CondValue,
    CondRef,
    CoedOwner,
    BookTeaches,
    NpcLevel,
    MgefAssoc,
    PerkData,
    Epfd,
    Gmst,
    LocValue,
    NavParent,
    Byte0,
    PackValue,
    /// Подзапись из одного байта: старый вид поля, которое позже стало длиннее.
    /// Размер данных: у старых версий формы раскладка другая.
    Size,
}

#[derive(Debug)]
pub enum Ty {
    Int(Int),
    F32,
    /// Целое, хранящее дробное значение, умноженное на делитель.
    Div(Int, f64),
    ZStr,
    /// Локализуемая строка: в локализованном плагине это номер в таблице строк.
    LStr,
    LenStr4,
    LenStr2,
    /// Ссылка на запись; пустой список — любой тип.
    Form(Vec<Sig>),
    Enum(Int, &'static EnumDef),
    Flags(Int, &'static EnumDef),
    Struct(Vec<Field>),
    Array(Box<Ty>),
    CArray(Box<Ty>),
    /// Массив со счётчиком u16.
    CArray2(Box<Ty>),
    /// Массив постоянной длины.
    NArray(usize, Box<Ty>),
    /// Поле, не занимающее места.
    Nothing,
    /// Раскладка зависит от версии формы: до N — первая, начиная с N — вторая.
    VUnion(u16, Box<[Ty; 2]>),
    Bytes(Option<usize>),
    Rgba,
    Union(Decider, Vec<(Option<i64>, Ty)>),
    CondOp,
    CondFn,
    CondParam(u8),
    Vmad,
    Marker,
}

#[derive(Debug)]
pub struct Field {
    /// Пустой ключ — служебные байты.
    pub key: &'static str,
    pub label: &'static str,
    pub ty: Ty,
    pub default: f64,
    /// Версии формы, в которых поле существует: [от, до).
    pub since: u16,
    pub until: u16,
}

#[derive(Debug)]
pub enum Item {
    Sub { sig: Sig, required: bool, field: Field, count: Option<(Sig, Int)> },
    Repeat { key: &'static str, label: &'static str, items: Vec<Item>, count: Option<(Sig, Int)>, single: bool, any: bool },
    /// Необязательная группа, которая встречается один раз.
    Section { key: &'static str, label: &'static str, items: Vec<Item>, any: bool },
}
impl Item {
    pub fn first_sig(&self) -> Sig {
        match self {
            Item::Sub { sig, .. } => *sig,
            Item::Repeat { items, .. } | Item::Section { items, .. } => items[0].first_sig(),
        }
    }
    pub fn key(&self) -> &'static str {
        match self {
            Item::Sub { field, .. } => field.key,
            Item::Repeat { key, .. } | Item::Section { key, .. } => key,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Item::Sub { field, .. } => field.label,
            Item::Repeat { label, .. } | Item::Section { label, .. } => label,
        }
    }
    /// Может ли подзапись `sig` начать этот элемент.
    pub fn starts(&self, sig: Sig) -> bool {
        match self {
            Item::Repeat { items, any: true, .. } | Item::Section { items, any: true, .. } => items.iter().any(|i| i.starts(sig)),
            Item::Sub { sig: s, .. } => *s == sig,
            Item::Repeat { items, .. } | Item::Section { items, .. } => items[0].starts(sig),
        }
    }
    pub fn count(&self) -> Option<(Sig, Int)> {
        match self {
            Item::Sub { count, .. } | Item::Repeat { count, .. } => *count,
            Item::Section { .. } => None,
        }
    }
}

#[derive(Debug)]
pub struct RecordDef {
    pub sig: Sig,
    pub label: &'static str,
    pub category: &'static str,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamKind {
    None,
    Unknown,
    Float,
    Int,
    ActorValue,
    FormType,
    Sex,
    Axis,
    CastSource,
    Form,
}

#[derive(Debug)]
pub struct CondFunc {
    pub id: u16,
    pub name: &'static str,
    pub params: [ParamKind; 2],
    /// Параметр — ссылка/актёр/пакет: при флагах «алиас»/«данные пакета» это уже не FormID.
    pub aliasable: [bool; 2],
    pub tys: [Ty; 2],
}

pub struct Schema {
    pub records: Vec<RecordDef>,
    by_sig: FxHashMap<Sig, usize>,
    pub enums: FxHashMap<String, &'static EnumDef>,
    pub cond_funcs: Vec<CondFunc>,
    pub cond_fn_enum: EnumDef,
    header_flags: FxHashMap<Sig, EnumDef>,
    /// Флаги REFR по виду базового объекта.
    ref_flags: FxHashMap<Sig, &'static EnumDef>,
}

/// Геометрия: читается и перенумеровывается, но полями не правится.
pub const VIEW_ONLY: &[&[u8; 4]] = &[b"NAVM", b"NAVI", b"LAND"];

impl Schema {
    pub fn get(&'static self, sig: Sig) -> Option<&'static RecordDef> {
        self.by_sig.get(&sig).map(|&i| &self.records[i])
    }
    /// Определение или запасная схема для неподдержанных типов.
    pub fn get_or_common(&'static self, sig: Sig) -> &'static RecordDef {
        self.get(sig).unwrap_or_else(|| self.get(*b"????").unwrap())
    }
    pub fn supported(&self, sig: Sig) -> bool {
        sig != *b"????" && self.by_sig.contains_key(&sig)
    }
    pub fn editable(&self, sig: Sig) -> bool {
        self.supported(sig) && !VIEW_ONLY.contains(&&sig)
    }
    pub fn header_flags(&self, sig: Sig) -> Option<&EnumDef> {
        self.header_flags.get(&sig)
    }
    /// Флаги записи; у размещённого объекта они зависят от вида базового.
    pub fn flags_of(&self, sig: Sig, base: Option<Sig>) -> Option<&EnumDef> {
        base.filter(|_| sig == *b"REFR").and_then(|b| self.ref_flags.get(&b).copied()).or_else(|| self.header_flags(sig))
    }
    pub fn func(&'static self, id: u16) -> Option<&'static CondFunc> {
        self.cond_funcs.binary_search_by_key(&id, |f| f.id).ok().map(|i| &self.cond_funcs[i])
    }
}

pub fn schema() -> &'static Schema {
    // На каждом языке — своя: подписи в ней уже переведены, и при показе искать перевод не нужно.
    static S: [OnceLock<Schema>; 2] = [OnceLock::new(), OnceLock::new()];
    S[fk_lang::english() as usize].get_or_init(|| {
        parse(
            concat!(include_str!("../schema/enums_gen.txt"), "\n", include_str!("../schema/skyrimse.txt"), "\n", include_str!("../schema/generated.txt")),
            include_str!("../schema/conditions.txt"),
        )
        .expect(t!("встроенная схема повреждена"))
    })
}

fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

struct P {
    toks: Vec<(String, bool, usize)>,
    pos: usize,
}
type R<T> = Result<T, String>;

impl P {
    fn new(src: &str) -> P {
        let mut toks = vec![];
        for (ln, line) in src.lines().enumerate() {
            if line.trim_start().starts_with('#') {
                continue;
            }
            let c: Vec<char> = line.chars().collect();
            let mut i = 0;
            while i < c.len() {
                if c[i].is_whitespace() {
                    i += 1;
                } else if c[i] == '"' {
                    let s = i + 1;
                    i = s;
                    while c[i] != '"' {
                        i += 1;
                    }
                    toks.push((c[s..i].iter().collect(), true, ln + 1));
                    i += 1;
                } else if "{}():,=!".contains(c[i]) {
                    toks.push((c[i].to_string(), false, ln + 1));
                    i += 1;
                } else {
                    let s = i;
                    while i < c.len() && !c[i].is_whitespace() && !"{}():,=!\"".contains(c[i]) {
                        i += 1;
                    }
                    toks.push((c[s..i].iter().collect(), false, ln + 1));
                }
            }
        }
        P { toks, pos: 0 }
    }
    fn peek(&self) -> &str {
        self.toks.get(self.pos).map(|t| t.0.as_str()).unwrap_or("")
    }
    fn err<T>(&self, m: &str) -> R<T> {
        Err(tf!("строка {}: {m}, встречено «{}»", self.toks.get(self.pos).map_or(0, |t| t.2), self.peek()))
    }
    fn next(&mut self) -> String {
        let t = self.toks.get(self.pos).map(|t| t.0.clone()).unwrap_or_default();
        self.pos += 1;
        t
    }
    fn eat(&mut self, s: &str) -> bool {
        let ok = self.toks.get(self.pos).is_some_and(|t| t.0 == s && !t.1);
        self.pos += ok as usize;
        ok
    }
    fn need(&mut self, s: &str) -> R<()> {
        if self.eat(s) { Ok(()) } else { self.err(&tf!("ожидалось «{s}»")) }
    }
    fn string(&mut self) -> R<&'static str> {
        match self.toks.get(self.pos) {
            Some((_, true, _)) => {
                let t = self.next();
                Ok(match fk_lang::english().then(|| fk_lang::label(&t)).flatten() { Some(e) => e, None => leak(t) })
            }
            _ => self.err(t!("ожидалась строка")),
        }
    }
    /// Строка как в файле: раздел, по которому записи группируются, от языка не зависит.
    fn raw(&mut self) -> R<&'static str> {
        match self.toks.get(self.pos) {
            Some((_, true, _)) => Ok(leak(self.next())),
            _ => self.err(t!("ожидалась строка")),
        }
    }
    fn sig(&mut self) -> R<Sig> {
        // Непечатные сигнатуры записаны как в xEdit: _00_IAD — это байт 0x00 и «IAD».
        let t = self.peek().as_bytes();
        if t.len() == 7 && t[0] == b'_' && t[3] == b'_' {
            if let Ok(b) = u8::from_str_radix(&self.peek()[1..3], 16) {
                let r = [b, t[4], t[5], t[6]];
                self.pos += 1;
                return Ok(r);
            }
        }
        match <[u8; 4]>::try_from(self.peek().as_bytes()) {
            Ok(s) => {
                self.pos += 1;
                Ok(s)
            }
            _ => self.err(t!("ожидалась сигнатура")),
        }
    }
    fn int(&mut self) -> R<Int> {
        Ok(match self.next().as_str() {
            "u8" => Int::U8,
            "i8" => Int::I8,
            "u16" => Int::U16,
            "i16" => Int::I16,
            "u32" => Int::U32,
            "i32" => Int::I32,
            _ => {
                self.pos -= 1;
                return self.err(t!("ожидался целый тип"));
            }
        })
    }
    fn num(&mut self) -> R<f64> {
        let v = self.peek().parse().or_else(|_| self.err(t!("ожидалось число")));
        self.pos += 1;
        v
    }
}

/// Примеси хранятся позицией в потоке токенов и разбираются заново при каждом `use`.
struct Ctx {
    enums: FxHashMap<String, &'static EnumDef>,
    mixins: FxHashMap<String, usize>,
}

fn parse_ty(p: &mut P, c: &Ctx) -> R<Ty> {
    let t = p.next();
    let enum_args = |p: &mut P| -> R<(Int, &'static EnumDef)> {
        p.need("(")?;
        let i = p.int()?;
        p.need(",")?;
        let Some(e) = c.enums.get(p.peek()).copied() else { return p.err(t!("нет такого перечисления")) };
        p.pos += 1;
        p.need(")")?;
        Ok((i, e))
    };
    let inner = |p: &mut P| -> R<Box<Ty>> {
        p.need("(")?;
        let t = parse_ty(p, c)?;
        p.need(")")?;
        Ok(Box::new(t))
    };
    Ok(match t.as_str() {
        "f32" => Ty::F32,
        "zstr" => Ty::ZStr,
        "lstr" => Ty::LStr,
        "lenstr4" => Ty::LenStr4,
        "rgba" => Ty::Rgba,
        "vmad" => Ty::Vmad,
        "marker" => Ty::Marker,
        "nothing" => Ty::Nothing,
        "lenstr2" => Ty::LenStr2,
        "carray2" => Ty::CArray2(inner(p)?),
        "narray" => {
            p.need("(")?;
            let n = p.num()? as usize;
            p.need(",")?;
            let t = parse_ty(p, c)?;
            p.need(")")?;
            Ty::NArray(n, Box::new(t))
        }
        "vunion" => {
            p.need("(")?;
            let n = p.num()? as u16;
            p.need(")")?;
            p.need("{")?;
            let mut v = vec![];
            while !p.eat("}") {
                p.num()?;
                p.need(":")?;
                v.push(parse_ty(p, c)?);
            }
            let Ok(v) = <[Ty; 2]>::try_from(v) else { return p.err(t!("vunion требует двух вариантов")) };
            Ty::VUnion(n, Box::new(v))
        }
        "condop" => Ty::CondOp,
        "condfn" => Ty::CondFn,
        "condparam" => {
            p.need("(")?;
            let n = p.num()? as u8;
            p.need(")")?;
            Ty::CondParam(n)
        }
        "enum" => {
            let (i, e) = enum_args(p)?;
            Ty::Enum(i, e)
        }
        "flags" => {
            let (i, e) = enum_args(p)?;
            Ty::Flags(i, e)
        }
        "div" => {
            p.need("(")?;
            let i = p.int()?;
            p.need(",")?;
            let n = p.num()?;
            p.need(")")?;
            Ty::Div(i, n)
        }
        "form" => {
            p.need("(")?;
            let mut v = vec![];
            while !p.eat(")") {
                v.push(p.sig()?);
                p.eat(",");
            }
            Ty::Form(v)
        }
        "array" => Ty::Array(inner(p)?),
        "carray" => Ty::CArray(inner(p)?),
        "bytes" => {
            if p.eat("(") {
                let n = p.num()? as usize;
                p.need(")")?;
                Ty::Bytes(Some(n))
            } else {
                Ty::Bytes(None)
            }
        }
        "struct" => {
            p.need("{")?;
            let mut f = vec![];
            while !p.eat("}") {
                f.push(parse_field(p, c)?);
            }
            Ty::Struct(f)
        }
        "union" => {
            p.need("(")?;
            let d = match p.next().as_str() {
                "CondValue" => Decider::CondValue,
                "CondRef" => Decider::CondRef,
                "CoedOwner" => Decider::CoedOwner,
                "BookTeaches" => Decider::BookTeaches,
                "NpcLevel" => Decider::NpcLevel,
                "MgefAssoc" => Decider::MgefAssoc,
                "PerkData" => Decider::PerkData,
                "Epfd" => Decider::Epfd,
                "Gmst" => Decider::Gmst,
                "LocValue" => Decider::LocValue,
                "NavParent" => Decider::NavParent,
                "Byte0" => Decider::Byte0,
                "PackValue" => Decider::PackValue,
                "Size" => Decider::Size,
                _ => return p.err(t!("неизвестный выбор union")),
            };
            p.need(")")?;
            p.need("{")?;
            let mut v = vec![];
            while !p.eat("}") {
                let k = if p.eat("else") { None } else { Some(p.num()? as i64) };
                p.need(":")?;
                let t = parse_ty(p, c)?;
                if p.eat("=") {
                    p.num()?;
                }
                v.push((k, t));
            }
            Ty::Union(d, v)
        }
        _ => {
            p.pos -= 1;
            Ty::Int(p.int()?)
        }
    })
}

fn parse_field(p: &mut P, c: &Ctx) -> R<Field> {
    let key = p.next();
    let hidden = key == "_";
    let label = if hidden { "" } else { p.string()? };
    let mut f = Field { key: if hidden { "" } else { leak(key) }, label, ty: parse_ty(p, c)?, default: 0.0, since: 0, until: u16::MAX };
    loop {
        if p.eat("=") {
            f.default = p.num()?;
        } else if p.eat("since") {
            p.need("(")?;
            f.since = p.num()? as u16;
            p.need(")")?;
        } else if p.eat("until") {
            p.need("(")?;
            f.until = p.num()? as u16;
            p.need(")")?;
        } else {
            return Ok(f);
        }
    }
}

fn parse_count(p: &mut P) -> R<Option<(Sig, Int)>> {
    if !p.eat("count") {
        return Ok(None);
    }
    let s = p.sig()?;
    p.need(":")?;
    Ok(Some((s, p.int()?)))
}

fn parse_items(p: &mut P, c: &Ctx) -> R<Vec<Item>> {
    p.need("{")?;
    let mut out = vec![];
    while !p.eat("}") {
        if p.eat("use") {
            let Some(&at) = c.mixins.get(p.peek()) else { return p.err(t!("нет такой примеси")) };
            p.pos += 1;
            let back = std::mem::replace(&mut p.pos, at);
            out.extend(parse_items(p, c)?);
            p.pos = back;
        } else if p.eat("repeat") {
            let key = leak(p.next());
            let label = p.string()?;
            let any = p.eat("any");
            let count = parse_count(p)?;
            out.push(Item::Repeat { key, label, items: parse_items(p, c)?, count, single: false, any });
        } else if p.eat("section") {
            let key = leak(p.next());
            let label = p.string()?;
            let any = p.eat("any");
            out.push(Item::Section { key, label, items: parse_items(p, c)?, any });
        } else if p.eat("each") {
            let sig = p.sig()?;
            let field = parse_field(p, c)?;
            let count = parse_count(p)?;
            let (key, label) = (field.key, field.label);
            out.push(Item::Repeat {
                key,
                label,
                items: vec![Item::Sub { sig, required: true, field, count: None }],
                count,
                single: true,
                any: false,
            });
        } else {
            let sig = p.sig()?;
            let required = p.eat("!");
            let field = parse_field(p, c)?;
            let count = parse_count(p)?;
            out.push(Item::Sub { sig, required, field, count });
        }
    }
    Ok(out)
}

fn param_kind(n: &str) -> (ParamKind, Vec<Sig>) {
    use ParamKind::*;
    let sigs = |s: &str| s.split(',').map(|x| x.as_bytes().try_into().unwrap()).collect::<Vec<Sig>>();
    match n {
        "-" => (None, vec![]),
        "Float" => (Float, vec![]),
        "ActorValue" => (ActorValue, vec![]),
        "FormType" => (FormType, vec![]),
        "Sex" => (Sex, vec![]),
        "Axis" => (Axis, vec![]),
        "CastingSource" => (CastSource, vec![]),
        "Integer" | "String" | "Alias" | "Event" | "Packdata" | "QuestStage" | "Alignment" | "CrimeType"
        | "CriticalStage" | "FurnitureAnim" | "FurnitureEntry" | "MiscStat" | "PlayerAction" | "VATSValueFunction"
        | "WardState" => (Int, vec![]),
        // Смысл зависит от первого параметра; может быть и ссылкой.
        "VATSValueParam" => (Unknown, vec![]),
        "Actor" | "Reference" => (Form, sigs("REFR,ACHR")),
        "ActorBase" => (Form, sigs("NPC_")),
        "AssociationType" => (Form, sigs("ASTP")),
        "Cell" => (Form, sigs("CELL")),
        "Class" => (Form, sigs("CLAS")),
        "EffectItem" => (Form, sigs("ALCH,ENCH,INGR,SCRL,SPEL")),
        "EncounterZone" => (Form, sigs("ECZN")),
        "EquipType" => (Form, sigs("EQUP")),
        "Faction" | "FactionNull" => (Form, sigs("FACT")),
        "FormList" => (Form, sigs("FLST")),
        "Furniture" => (Form, sigs("FLST,FURN")),
        "Global" => (Form, sigs("GLOB")),
        "IdleForm" => (Form, sigs("IDLE")),
        "InventoryObject" => (Form, sigs("ALCH,AMMO,ARMO,BOOK,COBJ,FLST,INGR,KEYM,LIGH,LVLI,MISC,SCRL,SLGM,WEAP")),
        "Keyword" => (Form, sigs("KYWD")),
        "Knowable" => (Form, sigs("ENCH,MGEF,WOOP")),
        "Location" => (Form, sigs("LCTN")),
        "LocationRefType" => (Form, sigs("LCRT")),
        "MagicEffect" => (Form, sigs("MGEF")),
        "Owner" => (Form, sigs("FACT,NPC_")),
        "Package" => (Form, sigs("PACK")),
        "Perk" => (Form, sigs("PERK")),
        "Quest" => (Form, sigs("QUST")),
        "Race" => (Form, sigs("RACE")),
        "Region" => (Form, sigs("REGN")),
        "Scene" => (Form, sigs("SCEN")),
        "Shout" => (Form, sigs("SHOU")),
        "VoiceType" => (Form, sigs("FLST,VTYP")),
        "Weather" => (Form, sigs("WTHR")),
        "Worldspace" | "WorldSpace" => (Form, sigs("FLST,WRLD")),
        "BaseObject" | "EventData" => (Form, vec![]),
        _ => panic!("{}", tf!("неизвестный тип параметра условия {n}")),
    }
}

fn parse(src: &str, conds: &str) -> R<Schema> {
    let mut p = P::new(src);
    let mut c = Ctx { enums: FxHashMap::default(), mixins: FxHashMap::default() };
    let mut records = vec![];
    let (mut header_flags, mut ref_flags) = (FxHashMap::default(), FxHashMap::default());
    while p.pos < p.toks.len() {
        match p.next().as_str() {
            "enum" | "flags" => {
                let name = p.next();
                p.need("{")?;
                let mut items = vec![];
                while !p.eat("}") {
                    let k = p.num()? as i64;
                    items.push((k, p.string()?.to_string()));
                }
                c.enums.insert(name, Box::leak(Box::new(EnumDef { items })));
            }
            "headerflags" => {
                let sig = p.sig()?;
                p.need("{")?;
                let mut items = vec![];
                while !p.eat("}") {
                    let k = p.num()? as i64;
                    items.push((k, p.string()?.to_string()));
                }
                header_flags.insert(sig, EnumDef { items });
            }
            "refflags" => {
                let mut sigs = vec![];
                while !p.eat("{") {
                    sigs.push(p.sig()?);
                }
                let mut items = vec![];
                while !p.eat("}") {
                    let k = p.num()? as i64;
                    items.push((k, p.string()?.to_string()));
                }
                let e: &'static EnumDef = Box::leak(Box::new(EnumDef { items }));
                ref_flags.extend(sigs.into_iter().map(|s| (s, e)));
            }
            "mixin" => {
                let name = p.next();
                c.mixins.insert(name, p.pos);
                parse_items(&mut p, &c)?;
            }
            "record" => {
                let sig = p.sig()?;
                let label = p.string()?;
                let category = p.raw()?;
                records.push(RecordDef { sig, label, category, items: parse_items(&mut p, &c)? });
            }
            _ => {
                p.pos -= 1;
                return p.err(t!("ожидалось enum/flags/mixin/record"));
            }
        }
    }
    let mut cond_funcs: Vec<CondFunc> = conds
        .lines()
        .map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            let (a, fa) = param_kind(w[2]);
            let (b, fb) = param_kind(w[3]);
            let al = |s: &str| matches!(s, "Reference" | "Actor" | "Package");
            let e = |n: &str| c.enums.get(n).copied().expect(t!("перечисление параметров"));
            let ty = |k: ParamKind, f: Vec<Sig>| match k {
                ParamKind::Float => Ty::F32,
                ParamKind::ActorValue => Ty::Enum(Int::I32, e("ActorValue")),
                ParamKind::FormType => Ty::Enum(Int::U32, e("FormType")),
                ParamKind::Sex => Ty::Enum(Int::U32, e("Sex")),
                ParamKind::Axis => Ty::Enum(Int::U32, e("Axis")),
                ParamKind::CastSource => Ty::Enum(Int::U32, e("CastSource")),
                ParamKind::Form => Ty::Form(f),
                ParamKind::Int | ParamKind::None | ParamKind::Unknown => Ty::Int(Int::I32),
            };
            CondFunc {
                id: w[0].parse().unwrap(),
                name: leak(w[1].to_string()),
                params: [a, b],
                aliasable: [al(w[2]), al(w[3])],
                tys: [ty(a, fa), ty(b, fb)],
            }
        })
        .collect();
    cond_funcs.sort_by_key(|f| f.id);
    let mut fe: Vec<(i64, String)> = cond_funcs.iter().map(|f| (f.id as i64, f.name.to_string())).collect();
    fe.sort_by(|a, b| a.1.cmp(&b.1));
    let by_sig = records.iter().enumerate().map(|(i, r)| (r.sig, i)).collect();
    Ok(Schema { records, by_sig, enums: c.enums, cond_funcs, cond_fn_enum: EnumDef { items: fe }, header_flags, ref_flags })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(t: &Ty) -> Option<usize> {
        Some(match t {
            Ty::Int(i) | Ty::Div(i, _) | Ty::Enum(i, _) | Ty::Flags(i, _) => i.size(),
            Ty::F32 | Ty::Form(_) | Ty::Rgba | Ty::CondParam(_) => 4,
            Ty::CondOp => 1,
            Ty::CondFn => 2,
            Ty::Bytes(n) => (*n)?,
            Ty::Struct(f) => f.iter().map(|f| size(&f.ty)).sum::<Option<usize>>()?,
            Ty::Union(_, v) => size(&v[0].1)?,
            _ => return None,
        })
    }

    /// Путь поля обязан быть однозначным: по нему идут правки.
    #[test]
    fn keys_are_unique() {
        fn fields(at: &str, t: &Ty, bad: &mut Vec<String>) {
            match t {
                Ty::Struct(f) => {
                    for (i, x) in f.iter().enumerate() {
                        if !x.key.is_empty() && f[..i].iter().any(|y| y.key == x.key) {
                            bad.push(format!("{at}.{}", x.key));
                        }
                        fields(&format!("{at}.{}", x.key), &x.ty, bad);
                    }
                }
                Ty::Array(t) | Ty::CArray(t) | Ty::CArray2(t) | Ty::NArray(_, t) => fields(at, t, bad),
                Ty::Union(_, v) => v.iter().for_each(|x| fields(at, &x.1, bad)),
                _ => {}
            }
        }
        fn level(at: &str, items: &[Item], bad: &mut Vec<String>) {
            for (i, it) in items.iter().enumerate() {
                let p = format!("{at}/{}", it.key());
                if items[..i].iter().any(|x| x.key() == it.key()) {
                    bad.push(p.clone());
                }
                match it {
                    Item::Sub { field, .. } => fields(&p, &field.ty, bad),
                    Item::Repeat { items, .. } | Item::Section { items, .. } => level(&p, items, bad),
                }
            }
        }
        let mut bad = vec![];
        for r in &schema().records {
            level(&crate::sig_str(r.sig), &r.items, &mut bad);
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// Размеры подзаписей известны из документации формата; ошибка раскладки сразу меняет сумму.
    #[test]
    fn struct_sizes() {
        let want: &[(&[u8; 4], &[u8; 4], usize)] = &[
            (b"WEAP", b"DATA", 10), (b"WEAP", b"DNAM", 100), (b"WEAP", b"CRDT", 24), (b"WEAP", b"OBND", 12),
            (b"ARMO", b"DATA", 8), (b"ARMO", b"BOD2", 8), (b"ARMA", b"DNAM", 12), (b"AMMO", b"DATA", 20),
            (b"ALCH", b"ENIT", 20), (b"BOOK", b"DATA", 16), (b"SPEL", b"SPIT", 36), (b"ENCH", b"ENIT", 36),
            (b"MGEF", b"DATA", 152), (b"NPC_", b"ACBS", 24), (b"NPC_", b"AIDT", 20), (b"NPC_", b"DNAM", 52),
            (b"NPC_", b"NAM9", 76), (b"NPC_", b"NAMA", 16), (b"FACT", b"CRVA", 20), (b"FACT", b"VENV", 12),
            (b"CLAS", b"DATA", 36), (b"LIGH", b"DATA", 48), (b"PROJ", b"DATA", 92), (b"HAZD", b"DATA", 40),
            (b"EXPL", b"DATA", 52), (b"PERK", b"DATA", 5),
        ];
        for (r, s, n) in want {
            let def = schema().get(**r).unwrap();
            let f = def.items.iter().find_map(|i| match i {
                Item::Sub { sig, field, .. } if sig == *s => Some(field),
                _ => None,
            });
            assert_eq!(size(&f.unwrap().ty), Some(*n), "{}/{}", String::from_utf8_lossy(*r), String::from_utf8_lossy(*s));
        }
        assert_eq!(schema().cond_funcs.len(), 402);
    }
}
