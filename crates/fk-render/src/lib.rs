//! Рисование через Direct3D 11. Только этот модуль знает про видеокарту.
//!
//! Кадр рисуется без окна и возвращается точками в памяти: так он попадает в окно программы и в тесты.
#[macro_use]
extern crate fk_lang;
pub mod air;
pub mod camera;
pub mod effect;
pub mod fxp;
pub mod lighting;
pub mod strokes;
pub mod water;
#[cfg(windows)]
mod d3d;
#[cfg(windows)]
pub use d3d::{Flora, Heaven, Item, Model, Renderer, Shelf, Smooth};
