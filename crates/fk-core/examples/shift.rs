//! Для сверки с другими программами: добавляет плагину мастер в начало списка.
//! `cargo run --example shift -- <Мод.esp> <папка вывода>` → before.esp (копия), after.esp.
use fk_core::plugin::*;
use fk_core::session::*;
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let (src, out) = (std::path::Path::new(&a[1]), std::path::Path::new(&a[2]));
    let b = std::fs::read(src)?;
    let (h, _) = Header::read(&b)?;
    let stub = |name: &str, masters: &[String]| -> anyhow::Result<()> {
        let mut x = Header::new(false, 1.7);
        x.h.flags = F_ESM;
        x.masters = masters.to_vec();
        let mut v = vec![];
        x.write(&mut v);
        if name == "AAA.esm" {
            let k = Rec { h: RecHeader { sig: *b"KYWD", flags: 0, form_id: 0x800, vcs: 0, version: 44, unk: 0 }, payload: encode_subs(&[Sub::new(b"EDID", *b"FkExtra\0"), Sub::new(b"CNAM", vec![0; 4])]).into() };
            let mut r = vec![];
            k.write(&mut r);
            v.extend(b"GRUP");
            v.extend((r.len() as u32 + 24).to_le_bytes());
            v.extend(b"KYWD");
            v.extend([0; 12]);
            v.extend(r);
        }
        Ok(std::fs::write(out.join(name), v)?)
    };
    std::fs::create_dir_all(out)?;
    stub("AAA.esm", &[])?;
    let mut order = vec!["AAA.esm".to_string()];
    for m in &h.masters {
        stub(m, &[])?;
        order.push(m.clone());
    }
    order.push("Mod.esp".into());
    std::fs::write(out.join("Mod.esp"), &b)?;
    std::fs::create_dir_all(out.join("before"))?;
    std::fs::write(out.join("before/Mod.esp"), &b)?;
    let mut s = Session::load(out, &order, ActiveSpec::Existing("Mod.esp".into()), "english")?;
    let k = s.create(*b"MISC", "FkProbe")?;
    s.bulk_list(&[k], "Keywords", s.resolve("FkExtra")?, true)?;
    s.save(&out.join("bak"), false)?;
    Ok(())
}
