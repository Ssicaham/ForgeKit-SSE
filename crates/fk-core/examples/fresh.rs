//! Новые виды записей 0.6.0-alpha.2 и что в них должно быть: `fresh <пустая папка>`. Список сверяется с независимой
//! программой: объекты региона, раса с основой, перк с кодом, дерево процедур, построенный навмеш с укрытиями.
use fk_core::cover;
use fk_core::fragments::Slot;
use fk_core::grow::{grow, Recipe, Terrain};
use fk_core::nav::Home;
use fk_core::plugin::*;
use fk_core::procs::Tweak;
use fk_core::race::RaceWith;
use fk_core::session::*;
use fk_core::strew::{flag, Crop, Plan};

fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), b"\0"].concat()
}
fn u(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}
fn group(sig: &fk_core::Sig, recs: &[(u32, Vec<Sub>)]) -> Vec<u8> {
    let mut b = vec![];
    for (id, subs) in recs {
        Rec { h: RecHeader { sig: *sig, flags: 0, form_id: *id, vcs: 0, version: 44, unk: 0 }, payload: encode_subs(subs).into() }.write(&mut b);
    }
    [b"GRUP".to_vec(), (b.len() as u32 + 24).to_le_bytes().to_vec(), sig.to_vec(), vec![0; 12], b].concat()
}
fn main() -> anyhow::Result<()> {
    let d = std::path::PathBuf::from(std::env::args().nth(1).expect("папка"));
    let name = |n: &str| Sub::new(b"EDID", z(n));
    let mut h = Header::new(false, 1.7);
    h.h.flags = F_ESM;
    let mut o = vec![];
    h.write(&mut o);
    o.extend(group(b"FLST", &[(0x810, vec![name("HeadRaces"), Sub::new(b"LNAM", u(0x800))])]));
    o.extend(group(b"HDPT", &[(0x811, vec![name("Hair"), Sub::new(b"DATA", vec![0]), Sub::new(b"RNAM", u(0x810))])]));
    let mut data = vec![0u8; 164];
    data[16..20].copy_from_slice(&1.03f32.to_le_bytes());
    data[20..24].copy_from_slice(&1f32.to_le_bytes());
    let mark = |m: &[u8; 4], p: &str| vec![Sub::new(m, vec![]), Sub::new(b"ANAM", z(p))];
    let race = [vec![name("NordLike"), Sub::new(b"FULL", z("Nord")), Sub::new(b"DESC", z("Text")), Sub::new(b"BOD2", vec![0; 8]), Sub::new(b"DATA", data)], mark(b"MNAM", "male.nif"), mark(b"FNAM", "female.nif"), vec![Sub::new(b"NAM2", vec![]), Sub::new(b"PNAM", 5f32.to_le_bytes().to_vec()), Sub::new(b"UNAM", 3f32.to_le_bytes().to_vec()), Sub::new(b"VNAM", u(0x1FF))]].concat();
    o.extend(group(b"RACE", &[(0x800, race)]));
    o.extend(group(b"STAT", &[(0x820, vec![name("Rock")])]));
    o.extend(group(b"TREE", &[(0x821, vec![name("Pine")])]));
    // Шаблон с двумя процедурами: образец для новых.
    let step = |k: &str, kids: Option<u32>, p: Option<&str>, i: &[u8]| -> Vec<Sub> { let mut v = vec![Sub::new(b"ANAM", z(k)), Sub::new(b"CITC", u(0))]; v.extend(kids.map(|n| Sub::new(b"PRCB", [u(n), u(0)].concat()))); v.extend(p.iter().flat_map(|p| [Sub::new(b"PNAM", z(p)), Sub::new(b"FNAM", u(0))])); v.extend(i.iter().map(|i| Sub::new(b"PKC2", vec![*i]))); v };
    let end = |m: &[u8; 4]| vec![Sub::new(m, vec![]), Sub::new(b"INAM", u(0)), Sub::new(b"PDTO", vec![0; 8])];
    let mut pkdt = vec![0u8; 12];
    pkdt[4] = 19;
    let pack = [vec![name("Walk"), Sub::new(b"PKDT", pkdt), Sub::new(b"PSDT", vec![0; 12]), Sub::new(b"PKCU", [u(1), u(0), u(1)].concat()), Sub::new(b"ANAM", z("Float")), Sub::new(b"CNAM", 5f32.to_le_bytes().to_vec()), Sub::new(b"UNAM", vec![0]), Sub::new(b"XNAM", vec![1])], step("Sequence", Some(1), None, &[]), step("Procedure", None, Some("Wait"), &[0]), vec![Sub::new(b"UNAM", vec![0]), Sub::new(b"BNAM", z("Time")), Sub::new(b"PNAM", u(1))], end(b"POBA"), end(b"POEA"), end(b"POCA")].concat();
    o.extend(group(b"PACK", &[(0x830, pack)]));
    std::fs::write(d.join("Skyrim.esm"), o)?;
    let mut s = Session::load(&d, &["Skyrim.esm".into()], ActiveSpec::New { name: "Fresh.esp".into(), light: false, version: 1.7 }, "english")?;
    let id = |s: &Session, n: &str| s.resolve(n).unwrap();
    let (rock, pine, nord, walk) = (id(&s, "Rock"), id(&s, "Pine"), id(&s, "NordLike"), id(&s, "Walk"));
    let land = s.create_world("Wild")?;
    s.create_land(land, (0, 0))?;
    let r = s.create_region(land, "Wood", vec![[0.0, 0.0], [4096.0, 0.0], [4096.0, 4096.0], [0.0, 4096.0]])?;
    s.set_plan(r, &Plan { crops: vec![Crop { radius: 400, density: 55.0, cluster: 7, slope: [0, 41], high: [-9000.0, 9000.0], sink: 12.5, sink_var: 2.0, size_var: 0.25, turn: [5, 6, 270], ..Crop::new(rock, None) }, Crop { band: 640, flags: flag::TREE | flag::SLOPE, ..Crop::new(pine, Some(0)) }], priority: 61, alone: true })?;
    let v = s.seeds(r, &[(0, 0)], 5).unwrap_or_default();
    s.plant(r, &v, &[])?;
    s.create_race("FreshRace", nord, RaceWith { heads: true })?;
    let p = s.create(*b"PERK", "FreshPerk")?;
    s.edit(p, &[EOp::Set("Name".into(), EVal::Val(fk_core::tree::Val::Str("Fresh".into())))])?;
    let n = s.add_choice(p, "Look closer")?;
    let script = s.fragment_script(p)?;
    s.set_fragment(p, Slot::Perk(n), &script, Some("Fragment_0"))?;
    let b = s.tweak(walk, &Tweak::Branch(Some(0), "Random".into()))?;
    let w = s.tweak(walk, &Tweak::Proc(Some(b), "Wait".into()))?;
    s.tweak(walk, &Tweak::Ends(w, true))?;
    s.tweak(walk, &Tweak::Repeat(b, true))?;
    // Комната со стеной посередине.
    let room = s.create_cell("FreshRoom")?;
    let mut t = Terrain { seeds: vec![[100.0, 100.0, 0.0]], ..Default::default() };
    let mut block = |lo: [f32; 3], hi: [f32; 3]| t.add(&(0..8).map(|i| std::array::from_fn(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] })).collect::<Vec<[f32; 3]>>(), &[[0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5]]);
    block([0.0, 0.0, -20.0], [1200.0, 900.0, 0.0]);
    block([500.0, 200.0, 0.0], [560.0, 700.0, 85.0]);
    let mut g = grow(&t, &Recipe::default(), None, Home::Cell(None))?;
    let hit = |o: [f32; 3], v: [f32; 3], far: f32| { let mut best: Option<f32> = None; if o[2] < 85.0 { for i in 0..400 { let k = far * i as f32 / 400.0; let q = [o[0] + v[0] * k, o[1] + v[1] * k]; if q[0] > 500.0 && q[0] < 560.0 && q[1] > 200.0 && q[1] < 700.0 { best = Some(k); break } } } best };
    let (covers, _) = cover::find(&mut g.draft, &hit, &Default::default());
    s.replace_navs(room, &g.draft)?;
    s.save(&d.join("bak"), false)?;

    let s = Session::load(&d, &["Skyrim.esm".into(), "Fresh.esp".into()], ActiveSpec::Existing("Fresh.esp".into()), "english")?;
    let form = |k: Option<Key>| k.map_or("-".into(), |k| format!("{:06X}:{}", key_id(k), s.plugin(key_plugin(k)).name));
    let n = |v: &[f32]| v.iter().map(|x| format!("{:.3}", *x as f64 + 0.0)).collect::<Vec<_>>().join(" ").replace("-0.000", "0.000");
    let mut out = vec![];
    assert!(covers > 0 && !v.is_empty());
    for (k, r) in s.active.records.iter() {
        let me = form(Some(*k));
        match &r.h.sig {
            b"REGN" => { let p = s.plan(*k).unwrap(); out.push(format!("REGN {me} приоритет {} вытесняет {}", p.priority, p.alone)); for (i, c) in p.crops.iter().enumerate() { out.push(format!("REGN {me} {i} {} родитель {} плотность {} кучность {} склон {}-{} флаги {} полоса {} радиус {} высота {} утопить {} размер {} поворот {} {} {}", form(c.base), c.parent.map_or(65535, |p| p), n(&[c.density]), c.cluster, c.slope[0], c.slope[1], c.flags, c.band, c.radius, n(&c.high), n(&[c.sink, c.sink_var]), n(&[c.size_var]), c.turn[0], c.turn[1], c.turn[2])) } }
            b"REFR" => { let p = s.placed(*k).unwrap(); out.push(format!("REFR {me} {} {} {}", form(p.base), n(&p.spot.pos), n(&[p.spot.scale]))) }
            b"RACE" => { let v = r.subs()?; let get = |g: &[u8; 4]| v.iter().find(|x| x.sig == *g); let d = &get(b"DATA").unwrap().data; let f = |o: usize| f32::from_bits(u32at(d, o)); out.push(format!("RACE {me} {} рост {} морфы {} броня {} способностей {}", s.row(*k).unwrap().edid, n(&[f(16), f(20)]), form(s.form_of(*k, "MorphRace")), form(s.form_of(*k, "ArmorRace")), v.iter().filter(|x| x.sig == *b"SPLO").count())) }
            b"FLST" => out.push(format!("FLST {me} {}", s.active.records[k].subs()?.iter().filter(|x| x.sig == *b"LNAM").map(|x| form(s.global(s.active.idx, u32at(&x.data, 0)))).collect::<Vec<_>>().join(" "))),
            b"PERK" => for c in s.choices(*k) { let e = s.fragments(*k)?; out.push(format!("PERK {me} вкладок {} надпись {} сразу {} вместо {} код {} {} {}", 2, c.label, c.now, c.replace, c.fragment, e[0].script, e[0].func)) },
            b"PACK" => { for (i, x) in s.steps(*k)?.iter().enumerate() { out.push(format!("PACK {me} {i} {} {} ветвей {} повтор {} завершает {} входы {}", x.branch.clone().unwrap_or("Procedure".into()), x.proc, x.kids.len(), x.repeat, x.ends, x.inputs.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","))) } for x in s.pack_inputs(*k) { out.push(format!("PACK {me} вход {} {} открыт {}", x.index, x.name, x.public)) } }
            b"NAVM" => { let x = s.nav(*k)?; out.push(format!("NAVM {me} точек {} треугольников {} укрытий {}", x.verts.len(), x.tris.len(), x.cover.len())); out.extend(x.tris.iter().enumerate().map(|(i, t)| format!("NAVM {me} △{i} {:?} {:?} {} {}", t.v, t.edge, t.flags, t.cover))) }
            _ => {}
        }
    }
    out.sort();
    out.iter().for_each(|l| println!("{l}"));
    Ok(())
}
