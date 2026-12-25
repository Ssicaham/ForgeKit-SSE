//! Для сверки: сдвигает ObjectID всех собственных записей на 0x300000.
//! `cargo run --example renum -- <папка из примера shift>`: читает before/Mod.esp, пишет renum/Mod.esp.
use fk_core::plugin::Header;
use fk_core::session::*;
fn main() -> anyhow::Result<()> {
    let d = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let b = std::fs::read(d.join("before/Mod.esp"))?;
    std::fs::write(d.join("Mod2.esp"), &b)?;
    let mut order = Header::read(&b)?.0.masters;
    order.push("Mod2.esp".into());
    let mut s = Session::load(&d, &order, ActiveSpec::Existing("Mod2.esp".into()), "english")?;
    let me = s.active.idx;
    let p: Vec<(Key, u32)> = s.active.records.keys().filter(|k| key_plugin(**k) == me).map(|k| (*k, key_id(*k) + 0x30_0000)).collect();
    s.renumber(&p)?;
    std::fs::create_dir_all(d.join("renum"))?;
    std::fs::write(d.join("renum/Mod.esp"), s.build()?)?;
    Ok(())
}
