//! По одному плагину на каждый тип записи — чтобы чужая программа могла проверить их независимо.
use fk_core::session::*;
fn main() -> anyhow::Result<()> {
    let d = std::path::PathBuf::from(std::env::args().nth(1).expect("укажите папку"));
    for r in fk_core::schema::schema().records.iter().filter(|r| r.sig != *b"????" && no_create(r.sig).is_none()) {
        let n = fk_core::sig_str(r.sig);
        let mut s = Session::load(&d, &[], ActiveSpec::New { name: format!("Fk{n}.esp"), light: false, version: 1.7 }, "english")?;
        s.create(r.sig, &if n == "GMST" { "fFk".into() } else { format!("Fk{n}") })?;
        s.save(&d.join("bak"), false)?;
    }
    Ok(())
}
