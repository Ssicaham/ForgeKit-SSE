//! Создаёт в указанной папке пример плагина всех типов: `cargo run --example sample -- <папка Data>`.
//! Нужен для сверки с другими программами (xEdit, Mutagen, Creation Kit).
use fk_core::schema::schema;
use fk_core::session::*;
use fk_core::tree::Val;

fn main() -> anyhow::Result<()> {
    let d = std::path::PathBuf::from(std::env::args().nth(1).expect("укажите папку Data"));
    let mut s = Session::load(&d, &[], ActiveSpec::New { name: "FkSample.esp".into(), light: false, version: 1.7 }, "english")?;
    for r in schema().records.iter().filter(|r| r.sig != *b"????" && no_create(r.sig).is_none()) {
        let n = fk_core::sig_str(r.sig);
        s.create(r.sig, &if n == "GMST" { "fFkSample".into() } else { format!("Fk{n}") })?;
    }
    let set = |p: &str, v: Val| EOp::Set(p.into(), EVal::Val(v));
    let link = |s: &Session, p: &str, e: &str| EOp::Set(p.into(), EVal::Form(Some(s.resolve(e).unwrap())));
    let k = |s: &Session, e: &str| s.resolve(e).unwrap();

    let w = k(&s, "FkWEAP");
    s.edit(w, &[
        set("Name", Val::Str("Клинок".into())), set("Game.Damage", Val::Int(42)), set("Game.Value", Val::Int(777)),
        set("Game.Weight", Val::F32(3.5)), set("Data.Speed", Val::F32(1.3)), set("Data.AnimType", Val::Int(5)),
        set("Data.Skill", Val::Int(7)), set("Data.Resist", Val::Int(41)), set("Data.Stagger", Val::F32(0.75)),
        set("Critical.Damage", Val::Int(21)), link(&s, "Template", "FkWEAP"),
    ])?;
    let kw = k(&s, "FkKYWD");
    s.bulk_list(&[w], "Keywords", kw, true)?;
    let a = k(&s, "FkARMO");
    s.edit(a, &[set("ArmorRating", Val::Div(12.5)), set("Data.Value", Val::Int(99)), set("Body.Slots", Val::Int(4)), set("Body.ArmorType", Val::Int(1))])?;
    let n = k(&s, "FkNPC_");
    s.edit(n, &[
        set("Name", Val::Str("Стражник".into())), set("Config.Level", Val::Int(12)), set("Config.Flags", Val::Int(0x22)), set("Height", Val::F32(1.05)),
        set("Stats.Health", Val::Int(150)), set("Stats.Skills.OneHanded", Val::Int(60)), set("AI.Confidence", Val::Int(4)),
        EOp::Add("Items".into()), link(&s, "Items[0].Item.Item", "FkWEAP"), set("Items[0].Item.Count", Val::Int(2)),
    ])?;
    let p = k(&s, "FkPERK");
    s.bulk_list(&[n], "Perks", p, true)?;
    let m = k(&s, "FkMGEF");
    s.edit(m, &[set("Data.ActorValue", Val::Int(24)), set("Data.Skill", Val::Int(20)), set("Data.Resist", Val::Int(41)), set("Data.BaseCost", Val::F32(2.5)), set("Data.Delivery", Val::Int(2)), set("Data.Flags", Val::Int(5)), set("Description", Val::Str("<mag> урона".into()))])?;
    let sp = k(&s, "FkSPEL");
    s.edit(sp, &[set("Data.Cost", Val::Int(33)), EOp::Add("Effects".into()), link(&s, "Effects[0].Effect", "FkMGEF"), set("Effects[0].Data.Magnitude", Val::F32(15.0)), set("Effects[0].Data.Duration", Val::Int(3)),
        EOp::Add("Effects[0].Conditions".into()), set("Effects[0].Conditions[0].Condition.Function", Val::Int(560)), link(&s, "Effects[0].Conditions[0].Condition.Param1", "FkKYWD"), set("Effects[0].Conditions[0].Condition.Op", Val::Int(0x60))])?;
    s.edit(p, &[EOp::Add("Effects".into()), set("Effects[0].Header.Type", Val::Int(2)), set("Effects[0].Effect.EntryPoint", Val::Int(35)), set("Effects[0].Param", Val::F32(1.25))])?;
    let c = k(&s, "FkCOBJ");
    s.edit(c, &[link(&s, "Result", "FkWEAP"), link(&s, "Workbench", "FkKYWD"), EOp::Add("Items".into()), link(&s, "Items[0].Item.Item", "FkMISC"), set("Items[0].Item.Count", Val::Int(3)),
        EOp::Add("Conditions".into()), set("Conditions[0].Condition.Function", Val::Int(448)), link(&s, "Conditions[0].Condition.Param1", "FkPERK"), set("Conditions[0].Condition.Value", Val::F32(1.0))])?;
    let l = k(&s, "FkLVLI");
    s.edit(l, &[EOp::Add("Entries".into()), link(&s, "Entries[0].Entry.Item", "FkARMO"), set("Entries[0].Entry.Level", Val::Int(5))])?;
    s.edit(k(&s, "fFkSample"), &[set("Value", Val::F32(2.5))])?;
    let pr = |p: &str, n: &str, t: u8| EOp::AddProp(p.into(), n.into(), t);
    let sc = "Scripts.Script[0]";
    s.edit(w, &[EOp::AddScript("Scripts".into(), "FkScript".into()), pr(sc, "Key", 1), pr(sc, "Text", 2), pr(sc, "Count", 3), pr(sc, "Mult", 4), pr(sc, "On", 5), pr(sc, "Names", 12),
        link(&s, "Scripts.Script[0].Property[0].Form", "FkKYWD"), set("Scripts.Script[0].Property[1]", Val::Str("abc".into())), set("Scripts.Script[0].Property[2]", Val::Int(-7)), set("Scripts.Script[0].Property[3]", Val::F32(1.5)), set("Scripts.Script[0].Property[4]", Val::Int(1)),
        EOp::Add("Scripts.Script[0].Property[5]".into()), set("Scripts.Script[0].Property[5].Element[0]", Val::Str("x".into()))])?;
    let t = k(&s, "FkDIAL");
    let i = s.create_info(t)?;
    s.edit(i, &[EOp::Add("Responses".into()), EOp::Add("Responses[0].ResponseText".into()), set("Responses[0].ResponseText", Val::Str("Привет".into()))])?;
    let q = k(&s, "FkQUST");
    s.edit(q, &[EOp::Add("Stages".into()), EOp::Add("Stages[0].LogEntries".into()), EOp::Add("Objectives".into()), EOp::Add("ReferenceAlias".into()), EOp::Add("LocationAlias".into())])?;
    let sn = k(&s, "FkSCEN");
    s.edit(sn, &[EOp::Add("Phases".into()), EOp::Add("Actors".into()), EOp::Add("Actions".into())])?;
    s.save(&d.join("bak"), false)?;
    println!("создан FkSample.esp: {} записей", s.active.records.len());
    Ok(())
}
