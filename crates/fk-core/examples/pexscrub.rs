//! Убрать из .pex имена пользователя, компьютера и путь к исходнику: `pexscrub <файл>…`.
fn main() -> anyhow::Result<()> {
    for p in std::env::args().skip(1) {
        let mut x = fk_core::pexfile::read(&std::fs::read(&p)?)?;
        x.source = x.source.rsplit(['\\', '/']).next().unwrap_or("").to_string();
        (x.user, x.machine) = (String::new(), String::new());
        std::fs::write(&p, fk_core::pexfile::write(&x)?)?;
    }
    Ok(())
}
