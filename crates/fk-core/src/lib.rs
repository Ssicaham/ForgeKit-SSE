//! Ядро ForgeKit: формат плагинов Skyrim SE, схема записей, сессия редактирования.
#[macro_use]
extern crate fk_lang;
pub mod actor;
pub mod backups;
pub mod bigref;
pub mod batch;
pub mod calc;
pub mod cover;
pub mod bsa;
pub mod edit;
pub mod env;
pub mod export;
pub mod face;
pub mod fragments;
pub mod ground;
pub mod grow;
pub mod hunt;
pub mod land;
pub mod loot;
pub mod log;
pub mod mold;
pub mod nav;
pub mod navcheck;
pub mod navmass;
pub mod navmap;
pub mod navpath;
pub mod navtest;
pub mod papyrus;
pub mod papyrus_ast;
pub mod pex;
pub mod pexfile;
pub mod pile;
pub mod place;
pub mod plugin;
pub mod query;
pub mod race;
pub mod procs;
pub mod quest;
pub mod recovery;
pub mod relief;
pub mod reports;
pub mod rivals;
pub mod schema;
pub mod scripts;
pub mod session;
pub mod shift;
pub mod seams;
pub mod sight;
pub mod sky;
pub mod sow;
pub mod stage;
pub mod strew;
pub mod strings;
pub mod text;
pub mod tone;
pub mod tops;
pub mod tree;
pub mod trim;
pub mod voice;
pub mod water;
pub mod world;

pub type Sig = [u8; 4];

pub fn sig_str(s: Sig) -> String {
    s.iter().map(|&b| if b.is_ascii_graphic() { b as char } else { '?' }).collect()
}
