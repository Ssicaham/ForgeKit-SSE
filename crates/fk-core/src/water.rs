//! Вид воды из записи `WATR`.
use crate::session::{Key, Session};
use crate::tree::{find, Val};

#[derive(Clone, Debug, PartialEq)]
pub struct Water {
    /// Непрозрачность от 0 до 1: ноль — дно видно полностью, но отражение и блик остаются.
    pub opacity: f32,
    pub shallow: [f32; 3],
    pub deep: [f32; 3],
    pub reflection: [f32; 3],
    /// Сколько отражается вообще и сколько — при взгляде сверху.
    pub reflectivity: f32,
    pub fresnel: f32,
    /// Резкость и сила солнечного блика, резкость бликов от ламп.
    pub sun_power: f32,
    pub sun_strength: f32,
    pub specular_power: f32,
    /// Искры солнца на ряби: резкость и сила.
    pub sparkle: [f32; 2],
    pub noise_falloff: f32,
    /// Насколько рябь искажает дно.
    pub refraction: f32,
    /// Три слоя ряби: текстура, направление в градусах, скорость, размер, сила.
    pub textures: [String; 3],
    pub direction: [f32; 3],
    pub speed: [f32; 3],
    pub scale: [f32; 3],
    pub amplitude: [f32; 3],
}
impl Default for Water {
    /// Спокойная вода для модели, у которой запись неизвестна.
    fn default() -> Self {
        Water { opacity: 0.75, shallow: [0.10, 0.17, 0.17], deep: [0.03, 0.07, 0.09], reflection: [0.35, 0.42, 0.45], reflectivity: 0.5, fresnel: 0.02, sun_power: 50.0, sun_strength: 1.0, specular_power: 100.0, sparkle: [1.0, 0.0], noise_falloff: 300.0, refraction: 50.0, textures: Default::default(), direction: [0.0, 120.0, 240.0], speed: [0.02; 3], scale: [100.0; 3], amplitude: [0.3; 3] }
    }
}

/// Прочитать запись; `None` — это не вода.
pub fn water(s: &Session, k: Key) -> Option<Water> {
    if s.sig_of(k) != Some(*b"WATR") {
        return None;
    }
    let (_, d) = s.decode_winner(k).ok()?;
    let val = |p: &str| find(&d.nodes, p).and_then(|n| n.val());
    let base = Water::default();
    let f = |p: &str, or: f32| match val(&format!("Data.{p}")) {
        Some(Val::F32(x)) if x.is_finite() => *x,
        _ => or,
    };
    let three = |p: &str, or: [f32; 3]| -> [f32; 3] { std::array::from_fn(|i| f(&format!("{p}.{}", ["LayerOne", "LayerTwo", "LayerThree"][i]), or[i])) };
    let rgb = |p: &str, or: [f32; 3]| match val(&format!("Data.ColorProperties.{p}")) {
        Some(Val::Bytes(b)) if b.len() >= 3 => [b[0], b[1], b[2]].map(|x| x as f32 / 255.0),
        _ => or,
    };
    Some(Water {
        opacity: if let Some(Val::Int(x)) = val("Opacity") { (*x as f32 / 100.0).clamp(0.0, 1.0) } else { base.opacity },
        shallow: rgb("ShallowColor", base.shallow),
        deep: rgb("DeepColor", base.deep),
        reflection: rgb("ReflectionColor", base.reflection),
        reflectivity: f("WaterPropertiesReflectivityAmount", base.reflectivity),
        fresnel: f("WaterPropertiesFresnelAmount", base.fresnel),
        sun_power: f("SpecularPropertiesSunSpecularPower", base.sun_power),
        sun_strength: f("SpecularPropertiesSunSpecularMagnitude", base.sun_strength),
        specular_power: f("SpecularPropertiesSpecularPower", base.specular_power),
        sparkle: [f("SpecularPropertiesSunSparklePower", base.sparkle[0]), f("SpecularPropertiesSunSparkleMagnitude", base.sparkle[1])],
        noise_falloff: f("NoisePropertiesNoiseFalloff", base.noise_falloff),
        refraction: f("WaterPropertiesRefractionMagnitude", base.refraction),
        textures: ["LayerOne", "LayerTwo", "LayerThree"].map(|p| if let Some(Val::Str(t)) = val(p) { t.trim_end_matches('\0').to_string() } else { String::new() }),
        direction: three("NoisePropertiesWindDirection", base.direction),
        speed: three("NoisePropertiesWindSpeed", base.speed),
        scale: three("NoisePropertiesUVScale", base.scale),
        amplitude: three("NoisePropertiesAmplitudeScale", base.amplitude),
    })
}
