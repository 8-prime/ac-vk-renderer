//! Guesses what a surface is made of. AC's files have constants for an older way of lighting, and say
//! nothing about roughness or metal. `docs/materials.md` describes the mapping.

use acvk_renderer::scene::{Material, Surface};
use glam::Vec3;

use crate::kn5;

/// What the renderer can tell apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Whatever the constants say.
    Other,
    /// A car's paint under clear lacquer.
    Paint,
    /// Zinc-coated or bare steel that has been outside for years.
    Steel,
    /// Smooth or brushed metal.
    Metal,
    Chrome,
    Mirror,
    /// Painted or cast parts such as rims, that have a metallic look but no sharp reflections.
    Alloy,
    Glass,
    /// Printed foil on a window.
    Foil,
    Rubber,
    Asphalt,
    /// Lines, words and numbers painted on the road.
    Marking,
    /// Also that of kerbs, with paint on it.
    Concrete,
    /// Grass seen from above, earth, sand, concrete.
    Ground,
    Foliage,
    Cloth,
}

/// Parts of materials' names, in lower case, in English and in the Italian of AC's own cars. The first
/// match counts. Only names that hardly ever mean something else belong here.
const NAMES: [(&str, Kind); 37] = [
    ("guardrail", Kind::Steel),
    ("guard_rail", Kind::Steel),
    ("armco", Kind::Steel),
    ("specchi", Kind::Mirror),
    ("mirror", Kind::Mirror),
    ("chrome", Kind::Chrome),
    ("cromat", Kind::Chrome),
    ("scarico", Kind::Metal),
    ("exhaust", Kind::Metal),
    ("metallo_nero", Kind::Other),
    ("metallo", Kind::Metal),
    ("alumin", Kind::Metal),
    ("cerchi", Kind::Alloy),
    ("rim_", Kind::Alloy),
    ("wheel_rim", Kind::Alloy),
    ("dischi", Kind::Metal),
    ("disco", Kind::Metal),
    ("gomma", Kind::Rubber),
    ("rubber", Kind::Rubber),
    ("tyre", Kind::Rubber),
    ("tire", Kind::Rubber),
    ("tessuto", Kind::Cloth),
    ("cintura", Kind::Cloth),
    ("tappeto", Kind::Cloth),
    ("carpet", Kind::Cloth),
    ("whiteline", Kind::Marking),
    ("yellowline", Kind::Marking),
    ("graffiti", Kind::Marking),
    ("scritt", Kind::Marking),
    ("curb", Kind::Concrete),
    ("kerb", Kind::Concrete),
    ("concrete", Kind::Concrete),
    ("karussell", Kind::Concrete),
    ("asphalt", Kind::Asphalt),
    ("tarmac", Kind::Asphalt),
    ("tree", Kind::Foliage),
    ("grass", Kind::Foliage),
];

/// Parts of the names of what AC draws like glass, but is printed on something else.
const PRINTS: [(&str, Kind); 6] = [
    ("banner", Kind::Foil),
    ("sticker", Kind::Foil),
    ("decal", Kind::Other),
    ("logo", Kind::Other),
    ("label", Kind::Other),
    ("badge", Kind::Other),
];

fn kind(material: &kn5::Material, surface: Surface, mean: Option<Mean>) -> Kind {
    let shader = &*material.shader;
    let name = material.name.to_lowercase();
    let by_name = || {
        // As a word of its own, as there are lines of trees too.
        if surface == Surface::Blend && name.split([' ', '_', '-']).any(|word| word == "line") {
            return Kind::Marking;
        }
        let mut rules = NAMES.iter();
        rules
            .find(|(part, _)| name.contains(part))
            .map_or(Kind::Other, |(_, kind)| *kind)
    };
    match shader {
        "ksTyres" => Kind::Rubber,
        "ksTree" | "ksGrass" => Kind::Foliage,
        "ksFlags" => Kind::Cloth,
        "ksBrakeDisc" => Kind::Metal,
        // Made for asphalt, but some tracks use it for all of the ground. Grass and soil have little blue. Painted
        // asphalt may have, too, but is red then.
        "ksMultilayer_fresnel_nm" => match mean.map(|mean| mean.color) {
            _ if by_name() == Kind::Concrete => Kind::Concrete,
            Some(c) if c.z < 0.7 * c.y && c.y > 0.7 * c.x => Kind::Ground,
            _ => Kind::Asphalt,
        },
        _ if shader.starts_with("ksMultilayer") => Kind::Ground,
        // Dust and scratches on the inside. The glass itself is another mesh.
        "ksWindscreen" => Kind::Other,
        _ if shader.contains("_damage_dirt") => Kind::Paint,
        "ksPerPixelReflection" | "ksBrokenGlass" if surface == Surface::Blend => PRINTS
            .iter()
            .find(|(part, _)| name.contains(part))
            .map_or(Kind::Glass, |(_, kind)| *kind),
        _ => match by_name() {
            // The ground below the grass is no leaf, and tyre marks are dirt on the road.
            Kind::Foliage if surface != Surface::AlphaTest => Kind::Other,
            Kind::Rubber if surface == Surface::Blend => Kind::Other,
            kind => kind,
        },
    }
}

/// The roughness that gives a highlight as wide as the exponent of the older formula.
fn roughness(exponent: f32) -> f32 {
    (2.0 / (exponent.max(1.0) + 2.0)).powf(0.25)
}

/// A factor for the colour of ground that reflects less than any real one. The makers of AC's tracks chose the brightness
/// of each by eye, in AC's light: the asphalt of one reflects seven times as much as that of another. In ours, the
/// dark ones would be black in the shade. What was darker than the rest stays a bit darker.
fn lift(reflected: Vec3) -> f32 {
    /// Asphalt reflects from 5 %, when it is new, to 15 % of the light, and grass about 8 %.
    const LEAST: f32 = 0.05;
    let reflected = reflected.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    (LEAST / reflected.max(1e-3)).max(1.0).powf(0.75)
}

/// A factor for paint on the road, of which this part of the light is reflected by its strongest colour. New white paint
/// reflects about 80 % of the light, and old one half of it. AC's files say 14 % on the Nordschleife.
fn lift_paint(reflected: Vec3) -> f32 {
    const USUAL: f32 = 0.55;
    (USUAL / reflected.max_element().max(1e-3))
        .clamp(1.0, 6.0)
        .powf(0.75)
}

/// What the textures of a material are like on average, where they are not black.
#[derive(Clone, Copy)]
pub(crate) struct Mean {
    pub color: Vec3,
    pub alpha: f32,
}

/// Sets how `result` reflects light. `gain` is a factor that the shader applies to the colour. `mean` is needed for
/// materials that lie on the ground.
pub(crate) fn describe(
    material: &kn5::Material,
    gain: f32,
    mean: Option<Mean>,
    result: &mut Material,
) {
    let value = |name| material.property(name).map_or(0.0, |p| p.scalar);
    let kind = kind(material, result.surface, mean);

    // The constants were tuned by eye, for colours that are not linear. 0.4 for both is what most
    // materials have, and stands for the colour as it is in the texture.
    let brightness = (value("ksAmbient") + value("ksDiffuse")) / 0.8 * gain;
    // Textures are brighter than things really are.
    const REAL: f32 = 0.7;
    result.color = REAL * brightness.powf(2.2);
    if let Some(mean) = mean.map(|mean| mean.color * result.color) {
        result.color *= match kind {
            Kind::Marking => lift_paint(mean),
            _ if result.layers.is_some() => lift(mean),
            _ => 1.0,
        };
    }

    let exponent = value("ksSpecularEXP");
    let shiny = value("ksSpecular") >= 0.15 || value("fresnelMaxLevel") >= 0.05;
    result.roughness = roughness(exponent);
    if !shiny {
        // The exponent has no meaning here, as nothing showed it.
        result.roughness = result.roughness.max(0.85);
    }
    result.reflectance = 0.04;

    match kind {
        Kind::Other => {
            // Mirrors more than any glass or lacquer: it was meant to look like metal.
            let from_front = value("fresnelC");
            if result.surface == Surface::Opaque && from_front >= 0.15 {
                result.metallic = 0.7;
                result.metal_gain = 2.0;
            }
        }
        Kind::Paint => {
            // White paint reflects about 80 % of the light.
            result.color = 0.85 * brightness.powf(2.2).min(1.1);
            result.roughness = 0.5;
            result.coat = 1.0;
            result.coat_roughness = roughness(value("sunSpecularEXP").max(400.0)) * 0.5;
        }
        Kind::Steel => {
            result.metallic = 0.6;
            result.color *= 0.75;
            result.metal_gain = 2.0;
            result.roughness = 0.5;
        }
        Kind::Metal => {
            result.metallic = 1.0;
            result.color = 1.0;
            result.metal_gain = 2.0;
            result.roughness = result.roughness.clamp(0.25, 0.5);
        }
        Kind::Chrome => {
            result.metallic = 1.0;
            result.color = 1.0;
            result.roughness = 0.08;
        }
        Kind::Mirror => {
            result.metallic = 1.0;
            result.color = 1.0;
            result.metal_gain = 3.0;
            result.roughness = 0.0;
            result.mirror = true;
        }
        Kind::Alloy => {
            result.metallic = 0.6;
            result.metal_gain = 1.8;
            result.roughness = 0.35;
            result.coat = 0.5;
            result.coat_roughness = 0.2;
        }
        Kind::Foil => {
            // From inside, it is bright against the sky.
            result.translucency = 0.5;
        }
        Kind::Glass => {
            result.glass = true;
            result.roughness = 0.03;
        }
        Kind::Rubber => {
            result.roughness = 0.75;
        }
        Kind::Asphalt => {
            // In the glare of a low sun, this is like the usual worn asphalt of the CIE's class R3. Where it is polished,
            // it is like the smooth class R4, and where it is coarse, like R1. See `docs/materials.md`.
            result.roughness = 0.8;
            result.reflectance = 0.03;
            if let (Surface::Opaque, Some(mean)) = (result.surface, mean) {
                const USUAL: f32 = 0.5;
                result.gloss = (USUAL / mean.alpha.max(0.01)).min(20.0);
                result.roughness *= USUAL.powf(0.25);
                result.reflectance = 0.043;
            }
        }
        Kind::Marking => {
            result.roughness = 0.75;
        }
        Kind::Concrete => {
            // The CIE's class R1.
            result.roughness = 1.0;
            result.reflectance = 0.03;
        }
        Kind::Ground => {
            result.roughness = 1.0;
            // Hardly mirrors at flat angles either, as its bumps are in the way.
            result.reflectance = 0.003;
        }
        Kind::Foliage => {
            result.roughness = 0.6;
            result.reflectance = 0.0;
            result.leaves = if &*material.shader == "ksGrass" {
                0.3
            } else {
                4.0
            };
        }
        Kind::Cloth => {
            result.roughness = 1.0;
            result.reflectance = 0.02;
            if &*material.shader == "ksFlags" {
                result.translucency = 0.3;
            }
        }
    }
    // Files::car takes this away again.
    let level = result.surface != Surface::AlphaTest;
    result.porosity = match kind {
        Kind::Asphalt | Kind::Marking | Kind::Concrete => 0.85,
        Kind::Ground => 1.0,
        Kind::Rubber => 0.4,
        Kind::Foliage => 0.35,
        Kind::Cloth => 0.6,
        Kind::Other if level && result.metallic == 0.0 => 0.7,
        _ => 0.0,
    };
    // Lamps and displays.
    result.emissive = value("ksEmissive");
}

#[cfg(test)]
mod tests {
    use acvk_renderer::scene::{Layers, Projection};
    use glam::Vec2;

    use super::*;

    const LAYERS: Layers = Layers {
        mask: 0,
        maps: [None; 4],
        scales: [Vec2::ONE; 4],
        projection: Projection::Top,
    };
    use crate::kn5::{Blend, Property};

    fn material(name: &str, shader: &str, constants: &[(&str, f32)]) -> kn5::Material {
        kn5::Material {
            name: name.into(),
            shader: shader.into(),
            blend: Blend::Opaque,
            alpha_test: false,
            depth_mode: 0,
            properties: constants
                .iter()
                .map(|(name, scalar)| Property {
                    name: (*name).into(),
                    scalar: *scalar,
                    vec2: Default::default(),
                    vec3: Default::default(),
                    vec4: Default::default(),
                })
                .collect(),
            samplers: Vec::new(),
        }
    }

    fn described(name: &str, shader: &str, surface: Surface) -> Material {
        let mut result = Material {
            surface,
            ..Default::default()
        };
        let constants = [("ksAmbient", 0.4), ("ksDiffuse", 0.4)];
        describe(&material(name, shader, &constants), 1.0, None, &mut result);
        result
    }

    #[test]
    fn materials_are_told_apart() {
        let steel = described("guardrails", "ksPerPixelMultiMap", Surface::Opaque);
        assert!(steel.metallic > 0.5 && steel.roughness < 0.6);
        let paint = described(
            "CAR_Livrea",
            "ksPerPixelMultiMap_damage_dirt",
            Surface::Opaque,
        );
        assert!(paint.coat == 1.0 && paint.metallic == 0.0);
        let glass = described("CAR_Vetro", "ksPerPixelReflection", Surface::Blend);
        assert!(glass.glass && glass.roughness < 0.1);
        let banner = described("INT_BANNER", "ksPerPixelReflection", Surface::Blend);
        assert!(!banner.glass && banner.translucency > 0.0);
        let logo = described("RIM_LOGO", "ksPerPixelReflection", Surface::Blend);
        assert!(!logo.glass && logo.translucency == 0.0);
        let plastic = described("INT_Plastica", "ksPerPixelReflection", Surface::Opaque);
        assert!(!plastic.glass && plastic.metallic == 0.0);
        let leaves = described("Trees_ext", "ksPerPixelAT", Surface::AlphaTest);
        assert!(leaves.leaves > 0.0);
        let ground = described("grass-shad", "ksMultilayer", Surface::Opaque);
        assert!(ground.leaves == 0.0 && ground.roughness > 0.8);
        let marks = described("tyre_marks", "ksPerPixelAlpha", Surface::Blend);
        assert!(marks.roughness > 0.8);
    }

    #[test]
    fn ground_is_told_by_its_colour_and_never_too_dark() {
        let described = |mean: Vec3| {
            let constants = [("ksAmbient", 0.4), ("ksDiffuse", 0.4)];
            let material = material("08 - Default", "ksMultilayer_fresnel_nm", &constants);
            let mut result = Material::default();
            let mean = Mean {
                color: mean,
                alpha: 0.2,
            };
            result.layers = Some(LAYERS);
            describe(&material, 1.0, Some(mean), &mut result);
            result
        };
        let grass = described(Vec3::new(0.10, 0.115, 0.035));
        let asphalt = described(Vec3::new(0.10, 0.10, 0.10));
        assert!(grass.reflectance < asphalt.reflectance);
        // These are bright enough.
        assert_eq!(grass.color, asphalt.color);
        // The usual gloss is the same on all tracks, whatever their files say.
        assert!((asphalt.gloss * 0.2 - 0.5).abs() < 1e-3);
        let dark = described(Vec3::splat(0.01));
        assert!(dark.color * 0.01 > 0.02 && dark.color * 0.01 < 0.05);
        let darker = described(Vec3::splat(0.005));
        assert!(darker.color * 0.005 < dark.color * 0.01);
    }

    #[test]
    fn paint_on_the_road_is_bright() {
        let described = |name: &str, constant: f32| {
            let constants = [("ksAmbient", constant), ("ksDiffuse", constant)];
            let mut result = Material {
                surface: Surface::Blend,
                ..Default::default()
            };
            let mean = Mean {
                color: Vec3::splat(0.9),
                alpha: 0.5,
            };
            describe(
                &material(name, "ksPerPixel", &constants),
                1.0,
                Some(mean),
                &mut result,
            );
            0.9 * result.color
        };
        for name in ["whiteline_B", "line end", "graffiti1"] {
            assert!((0.35..0.55).contains(&described(name, 0.2)), "{name}");
            assert!((0.5..0.65).contains(&described(name, 0.4)), "{name}");
        }
        assert!(described("treesline", 0.2) < 0.2);
    }

    #[test]
    fn higher_exponents_are_smoother() {
        assert!(roughness(5.0) > 0.7 && roughness(1500.0) < 0.2);
        assert!(roughness(0.0) <= 1.0);
    }
}
