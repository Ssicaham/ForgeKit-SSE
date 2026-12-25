//! Плагин со всеми видами расстановки и список того, что в нём должно быть: `placed <пустая папка>`.
//! Список сверяется с чтением того же файла независимой программой.
use fk_core::place::{builtin, Site, Solid};
use fk_core::plugin::*;
use fk_core::session::*;
use fk_core::world::Spot;

fn group(sig: &fk_core::Sig, recs: &[(u32, &str)]) -> Vec<u8> {
    let mut b = vec![];
    for (id, n) in recs {
        let subs = [Sub::new(b"EDID", [n.as_bytes(), b"\0"].concat())];
        Rec { h: RecHeader { sig: *sig, flags: 0, form_id: *id, vcs: 0, version: 44, unk: 0 }, payload: encode_subs(&subs).into() }.write(&mut b);
    }
    [b"GRUP".to_vec(), (b.len() as u32 + 24).to_le_bytes().to_vec(), sig.to_vec(), vec![0; 12], b].concat()
}

fn main() -> anyhow::Result<()> {
    let d = std::path::PathBuf::from(std::env::args().nth(1).expect("папка"));
    let mut h = Header::new(false, 1.7);
    h.h.flags = F_ESM;
    let mut o = vec![];
    h.write(&mut o);
    o.extend(group(b"STAT", &[(0x10, "MapMarker"), (0x17, "PlaneMarker"), (0x1F, "RoomMarker"), (0x20, "PortalMarker"), (0x21, "CollisionMarker"), (0x801, "Rock")]));
    o.extend(group(b"DOOR", &[(0x802, "Gate")]));
    o.extend(group(b"NPC_", &[(0x803, "Guard")]));
    o.extend(group(b"KYWD", &[(0x804, "Link")]));
    std::fs::write(d.join("Skyrim.esm"), o)?;
    let mut s = Session::load(&d, &["Skyrim.esm".into()], ActiveSpec::New { name: "Placed.esp".into(), light: false, version: 1.7 }, "english")?;
    let id = |s: &Session, n: &str| s.resolve(n).unwrap();
    let (rock, gate, guard, word) = (id(&s, "Rock"), id(&s, "Gate"), id(&s, "Guard"), id(&s, "Link"));
    let at = |x: f32, y: f32, z: f32, rz: f32, scale: f32| Spot { pos: [x, y, z], rot: [0.0, 0.0, rz], scale };
    let room = Site::Cell(s.create_cell("MyRoom")?);
    let world = s.create_world("MyIsland")?;
    let land = Site::World(world);
    let a = s.place(rock, room, at(1.5, -2.5, 3.0, 0.5, 1.25))?;
    let b = s.place(guard, room, at(10.0, 0.0, 0.0, 3.0, 1.0))?;
    let c = s.place(rock, land, at(5000.0, -300.0, 12.0, 0.0, 1.0))?;
    s.place(rock, land, at(-9000.0, 140_000.0, 12.0, 0.0, 2.0))?;
    let (inner, outer) = (s.place(gate, room, at(0.0, 100.0, 0.0, 0.0, 1.0))?, s.place(gate, land, at(100.0, 100.0, 0.0, 1.0, 1.0))?);
    s.join_doors(inner, outer)?;
    s.link(&[a, b], Some(word))?;
    s.set_enable_parent(&[c], outer, true)?;
    s.move_to(&[(c, at(9000.0, -300.0, 12.0, 0.0, 1.0))])?;
    for x in Solid::ALL {
        if let Some(base) = x.base() {
            s.place_solid(x, base, room, at(0.0, 0.0, 500.0, 0.0, 1.0))?;
        }
    }
    s.place(builtin::MAP_MARKER, land, at(0.0, 0.0, 0.0, 0.0, 1.0))?;
    let held = s.share();
    s.paste(&held, &[(a, at(50.0, 0.0, 0.0, 0.0, 1.0)), (b, at(60.0, 0.0, 0.0, 0.0, 1.0))], land)?;
    s.save(&d.join("bak"), false)?;
    let s = Session::load(&d, &["Skyrim.esm".into(), "Placed.esp".into()], ActiveSpec::Existing("Placed.esp".into()), "english")?;
    let form = |k: Key| format!("{:06X}:{}", key_id(k), s.plugin(key_plugin(k)).name);
    let m = s.map();
    let mut out = vec![];
    for cell in m.inside.iter().copied().chain(m.worlds.iter().flat_map(|w| w.home.into_iter().chain(w.grid.values().copied()))) {
        for p in s.placed_in(cell) {
            let n = |v: [f32; 3]| v.map(|x| format!("{x:.3}")).join(" ");
            let kind = if p.persistent() { "постоянный" } else { "временный" };
            let mut l = format!("{} в {} {kind} база {} место {} угол {} масштаб {:.2}", form(p.key), form(cell), p.base.map_or("-".into(), form), n(p.spot.pos), n(p.spot.rot), p.spot.scale);
            p.links.iter().for_each(|x| l += &format!(" связь {}>{}", x.0.map_or("-".into(), form), form(x.1)));
            if let Some((e, f)) = p.enable { l += &format!(" вместе {} {}", form(e), f & 1) }
            if let Some((e, t)) = p.door { l += &format!(" дверь {} {} {}", form(e), n(t.pos), n(t.rot)) }
            if let Some(v) = p.volume { l += &format!(" объём {} вид {}", n(v.half.map(|x| x * 2.0)), v.kind) }
            if let Some(b) = p.bound { l += &format!(" граница {}", n(b)) }
            if let Some(b) = p.layer { l += &format!(" слой {b}") }
            if let Some(b) = p.map { l += &format!(" карта {b}") }
            out.push(l);
        }
    }
    out.sort();
    out.iter().for_each(|l| println!("{l}"));
    Ok(())
}
