//! Finds the plants that AC draws as pictures on crossed cards.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::PathBuf;

use glam::{Vec2, Vec3};

use super::{Species, assets};
use crate::ini;
use crate::kn5::Mesh;

/// The files of tracks that need rules of their own, by the name of the track's directory.
const TRACKS: [(&str, &str); 1] = [("magione", include_str!("../../tracks/magione.ini"))];

/// What the pictures show that AC's tracks share. Mods often use them too.
const PICTURES: &str = include_str!("../../tracks/pictures.ini");
/// The name of its file, which is no track.
const PICTURES_NAME: &str = "pictures";

/// What a part of a texture shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    Plant(Species),
    Grass,
}

/// Which plants the pictures of one material show.
#[derive(Clone, Debug)]
pub(crate) struct TreeRule {
    /// The name of a material, or the hash of its texture.
    material: Option<String>,
    hash: Option<u64>,
    /// So far from the track that single trees do not matter.
    pub far: bool,
    /// Corners of a part of the texture, from 0 to 1.
    areas: Vec<(Vec2, Vec2, Shown)>,
}

/// What we know about a track. The name is in lower case. A file in the directory for them comes before ours, so that
/// tracks can be added without another build.
pub(crate) fn track_file(track: &str) -> Option<Cow<'static, str>> {
    if track == PICTURES_NAME {
        return None;
    }
    let ours = TRACKS.iter().find(|(name, _)| *name == track);
    own_file(track).or(ours.map(|(_, text)| Cow::Borrowed(*text)))
}

fn own_file(name: &str) -> Option<Cow<'static, str>> {
    let text = std::fs::read(directory()?.join(format!("{name}.ini"))).ok()?;
    Some(String::from_utf8_lossy(&text).into_owned().into())
}

/// Where the user may put files for tracks: `$ACVK_TRACKS`, or `tracks` beside the textures.
fn directory() -> Option<PathBuf> {
    let beside = || Some(assets::directory()?.parent()?.join("tracks"));
    let directory = std::env::var_os("ACVK_TRACKS").map(PathBuf::from);
    directory.or_else(beside).filter(|path| path.is_dir())
}

/// Those of the track itself come first, then those for textures that many tracks share.
pub(crate) fn rules(track: &str) -> Vec<TreeRule> {
    let mut rules = track_file(track).map_or(Vec::new(), |text| parse(&text));
    rules.extend(own_file(PICTURES_NAME).map_or(Vec::new(), |text| parse(&text)));
    rules.extend(parse(PICTURES));
    rules
}

/// Tells textures apart by what is in them, as many have the same name. FNV-1a, 64 bits, of 8 bytes at a time.
pub fn texture_hash(data: &[u8]) -> u64 {
    let (words, rest) = data.as_chunks::<8>();
    let words = words.iter().map(|word| u64::from_le_bytes(*word));
    let rest = rest.iter().map(|byte| u64::from(*byte));
    let step = |hash: u64, part: u64| (hash ^ part).wrapping_mul(0x0000_0100_0000_01b3);
    words.chain(rest).fold(0xcbf2_9ce4_8422_2325, step)
}

fn parse(text: &str) -> Vec<TreeRule> {
    let sections = ini::parse(text).into_iter();
    let known = |name: &str| name.starts_with("TREES_") || name.starts_with("PICTURE_");
    let sections = sections.filter(|section| known(section.name));
    let rules = |section: ini::Section| {
        let area = |i| {
            let parts: Vec<_> = section.get(&format!("AREA_{i}"))?.split(',').collect();
            let number = |i: usize| parts.get(i)?.trim().parse::<f32>().ok();
            let low = Vec2::new(number(0)?, number(1)?);
            let high = Vec2::new(number(2)?, number(3)?);
            let shown = match parts.get(4)?.trim() {
                "grass" => Shown::Grass,
                name => Shown::Plant(Species::from_name(name)?),
            };
            Some((low, high, shown))
        };
        let rule = TreeRule {
            material: section.get("MATERIAL").map(Into::into),
            hash: None,
            far: section.get("FAR") == Some("1"),
            areas: (0..).map_while(area).collect(),
        };
        // Some textures are there in several versions.
        let hashes = section.get("HASH").unwrap_or_default().split(',');
        let hashes = hashes.filter_map(|hash| u64::from_str_radix(hash.trim(), 16).ok());
        let mut rules: Vec<_> = hashes
            .map(|hash| TreeRule {
                hash: Some(hash),
                ..rule.clone()
            })
            .collect();
        if rules.is_empty() && rule.material.is_some() {
            rules.push(rule);
        }
        rules
    };
    sections.flat_map(rules).collect()
}

impl TreeRule {
    /// `hash` is that of the material's texture.
    pub fn is_for(&self, material: &str, hash: Option<u64>) -> bool {
        let named = self.material.as_ref().is_none_or(|name| name == material);
        named && (self.hash.is_none() || self.hash == hash)
    }

    pub fn shown(&self, uv: Vec2) -> Option<Shown> {
        let uv = uv - uv.floor();
        let inside =
            |(low, high, _): &&(Vec2, Vec2, Shown)| uv.cmpge(*low).all() && uv.cmplt(*high).all();
        self.areas.iter().find(inside).map(|area| area.2)
    }
}

/// A connected piece of a mesh, in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Card {
    /// The two points that are the farthest apart, seen from above. Their y is the lowest one.
    pub ends: [Vec3; 2],
    pub height: f32,
    /// The middle of its picture.
    pub uv: Vec2,
    /// Where the trunk is, if the piece is several cards around one.
    pub axis: Option<Vec3>,
}

impl Card {
    pub fn middle(&self) -> Vec3 {
        (self.ends[0] + self.ends[1]) / 2.0
    }

    pub fn place(&self) -> Vec3 {
        self.axis.unwrap_or(self.middle())
    }
}

/// The vertices of each part of a mesh whose triangles share vertices.
pub(crate) fn pieces(mesh: &Mesh) -> Vec<Vec<usize>> {
    fn root(parents: &mut [u32], mut i: u32) -> u32 {
        while parents[i as usize] != i {
            parents[i as usize] = parents[parents[i as usize] as usize];
            i = parents[i as usize];
        }
        i
    }
    let mut parents: Vec<u32> = (0..mesh.vertices.len() as u32).collect();
    let mut used = vec![false; mesh.vertices.len()];
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let first = root(&mut parents, triangle[0].into());
        for i in triangle {
            used[usize::from(*i)] = true;
            let other = root(&mut parents, (*i).into());
            parents[other as usize] = first;
        }
    }
    let mut numbers = HashMap::new();
    let mut pieces: Vec<Vec<usize>> = Vec::new();
    for i in (0..mesh.vertices.len()).filter(|i| used[*i]) {
        let number = *numbers
            .entry(root(&mut parents, i as u32))
            .or_insert_with(|| {
                pieces.push(Vec::new());
                pieces.len() - 1
            });
        pieces[number].push(i);
    }
    pieces
}

/// The card that a piece of a mesh is.
pub(crate) fn card(mesh: &Mesh, piece: &[usize], to_world: impl Fn(Vec3) -> Vec3) -> Card {
    let points: Vec<Vec3> = piece
        .iter()
        .map(|i| to_world(mesh.vertices[*i].position))
        .collect();
    let low = points.iter().map(|p| p.y).fold(f32::MAX, f32::min);
    let high = points.iter().map(|p| p.y).fold(f32::MIN, f32::max);
    // Pieces have a few points only. A larger one is no card, and needs no exact answer.
    let some = &points[..points.len().min(48)];
    // Cards may lean, so only those at the ground tell where a plant stands.
    let middle = (low + high) / 2.0;
    let feet: Vec<_> = some.iter().filter(|p| p.y < middle).copied().collect();
    let feet = if feet.len() < 2 { some } else { &feet };
    let ends = farthest(feet);
    let uv: Vec2 = piece.iter().map(|i| mesh.vertices[*i].uv).sum();
    Card {
        ends: ends.map(|end| end.with_y(low)),
        height: high - low,
        uv: uv / piece.len() as f32,
        axis: axis(feet, ends).map(|axis| axis.with_y(low)),
    }
}

/// The two points that are the farthest apart, seen from above.
fn farthest(points: &[Vec3]) -> [Vec3; 2] {
    let far = |[a, b]: [Vec3; 2]| (a - b).with_y(0.0).length_squared();
    let pairs = points.iter().flat_map(|a| points.iter().map(|b| [*a, *b]));
    let longer = |a, b| if far(b) > far(a) { b } else { a };
    pairs.fold([points[0]; 2], longer)
}

/// Where cards that go in more than one direction meet.
fn axis(points: &[Vec3], ends: [Vec3; 2]) -> Option<Vec3> {
    let flat = |p: Vec3| Vec2::new(p.x, p.z);
    let along = flat(ends[1] - ends[0]);
    let width = along.length();
    let aside = |p: &Vec3| (along.perp_dot(flat(*p - ends[0])) / width).abs();
    if width < 0.05 || points.iter().all(|point| aside(point) < 0.06 * width) {
        return None;
    }
    let (low, high) = (points.iter()).fold((Vec3::MAX, Vec3::MIN), |(low, high), p| {
        (low.min(*p), high.max(*p))
    });
    // The point that all others are the closest to, if they have one in the middle. Many are there more than once,
    // and must not count for more.
    let mut places: Vec<Vec2> = Vec::new();
    for place in points.iter().map(|p| flat(*p)) {
        if places.iter().all(|p| p.distance(place) > 0.05 * width) {
            places.push(place);
        }
    }
    let sum = |hub: Vec3| -> f32 { places.iter().map(|p| p.distance(flat(hub))).sum() };
    let hub = points.iter().min_by(|a, b| sum(**a).total_cmp(&sum(**b)));
    let middle = (low + high) / 2.0;
    let hub = hub.filter(|hub| flat(**hub - middle).length() < 0.3 * width);
    Some(hub.copied().unwrap_or(middle))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlacedTree {
    pub place: Vec3,
    pub height: f32,
    pub species: Species,
}

/// Places, to find those that are close to another one.
#[derive(Default)]
struct Places(HashMap<(i32, i32), Vec<Vec3>>);

impl Places {
    /// In metres, which is also the largest distance to ask for.
    const CELL: f32 = 2.0;

    fn cell(place: Vec3) -> (i32, i32) {
        let cell = (place / Self::CELL).floor().as_ivec3();
        (cell.x, cell.z)
    }

    fn add(&mut self, place: Vec3) {
        self.0.entry(Self::cell(place)).or_default().push(place);
    }

    /// Seen from above.
    fn has_near(&self, place: Vec3, distance: f32) -> bool {
        let (x, z) = Self::cell(place);
        let cells = (-1..=1).flat_map(|i| (-1..=1).map(move |j| (x + i, z + j)));
        let near = cells.filter_map(|cell| self.0.get(&cell)).flatten();
        let mut far = near.map(|other| (*other - place).with_y(0.0).length());
        far.any(|far| far < distance)
    }
}

/// The trees that the cards show, all of which the rule knows. Cards that share a vertical axis are one tree, whether
/// they end there or cross there. What is left over is one tree for each card.
pub(crate) fn trees(cards: &[(Card, Species)], far: bool) -> Vec<PlacedTree> {
    // Cards of the same tree share vertices, so this is only for rounding.
    let key = |place: Vec3| (place * 8.0).round().as_ivec3().to_array();
    let mut axes: HashMap<[i32; 3], Vec<(usize, Vec3)>> = HashMap::new();
    if !far {
        for (i, (card, _)) in cards.iter().enumerate() {
            let places = [card.ends[0], card.ends[1], card.middle()];
            // Several cards in one piece have no ends of their own.
            let places = match &card.axis {
                Some(axis) => std::slice::from_ref(axis),
                None => &places,
            };
            for place in places {
                let list = axes.entry(key(place.with_y(0.0))).or_default();
                if list.iter().all(|(other, _)| *other != i) {
                    list.push((i, *place));
                }
            }
        }
    }
    let mut axes: Vec<_> = axes.into_iter().collect();
    // Most cards first, then in an order that is the same in every run.
    axes.sort_by_key(|(key, list)| (std::cmp::Reverse(list.len()), *key));
    let mut used = vec![false; cards.len()];
    let mut trees: Vec<PlacedTree> = Vec::new();
    let mut places = Places::default();
    let mut add = |place: Vec3, members: &[&Card], species: Species, alone: bool| {
        let low = members.iter().map(|c| c.ends[0].y).fold(f32::MAX, f32::min);
        let tops = members.iter().map(|c| c.ends[0].y + c.height);
        let height = tops.fold(f32::MIN, f32::max) - low;
        // Rests of trees that were found already, and hedges of many cards.
        if height < 0.5 || (!far && alone && places.has_near(place, 1.0)) {
            return;
        }
        places.add(place);
        trees.push(PlacedTree {
            place: place.with_y(low),
            height,
            species,
        });
    };
    for (_, list) in axes {
        let members: Vec<_> = list.into_iter().filter(|(i, _)| !used[*i]).collect();
        if members.len() < 2 {
            continue;
        }
        let found: Vec<&Card> = members.iter().map(|(i, _)| &cards[*i].0).collect();
        let species = cards[members[0].0].1;
        add(members[0].1, &found, species, found.len() < 4);
        for (i, _) in members {
            used[i] = true;
        }
    }
    for ((card, species), _) in cards.iter().zip(&used).filter(|(_, used)| !**used) {
        add(card.place(), &[card], *species, true);
    }
    trees
}

/// The plants of the undergrowth, one for each piece.
pub(crate) fn undergrowth(cards: &[(Card, Species)]) -> Vec<PlacedTree> {
    let mut places = Places::default();
    let mut plants = Vec::new();
    for (card, species) in cards {
        let place = card.place();
        // Some cards are there twice, for both of their sides.
        if card.height > 0.05 && !places.has_near(place, 0.15) {
            places.add(place);
            plants.push(PlacedTree {
                place,
                height: card.height,
                species: *species,
            });
        }
    }
    plants
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(a: Vec3, b: Vec3, uv: Vec2) -> Card {
        Card {
            ends: [a, b],
            height: 10.0,
            uv,
            axis: None,
        }
    }

    #[test]
    fn cards_with_one_axis_are_one_tree() {
        let rule =
            &parse("[TREES_0]\nMATERIAL=T\nAREA_0=0,0,0.5,1,round\nAREA_1=0.5,0,1,1,spruce")[0];
        assert!(rule.is_for("T", None) && rule.is_for("T", Some(1)) && !rule.is_for("U", None));
        assert!(!rule.far);
        let mut cards = Vec::new();
        // Three cards that end at the axis, seen from both sides.
        let place = Vec3::new(100.0, 5.0, -20.0);
        for angle in [0.0_f32, 2.1, 4.2] {
            let end = place + Vec3::new(angle.cos(), 0.0, angle.sin()) * 4.0;
            cards.extend([card(place, end, Vec2::new(0.2, -0.3)); 2]);
        }
        // Two that cross, whose picture is another one.
        let other = Vec3::new(50.0, 2.0, 0.0);
        for way in [Vec3::X, Vec3::Z] {
            cards.push(card(other - way, other + way, Vec2::new(1.7, 0.3)));
        }
        let known = |card: Card| match rule.shown(card.uv) {
            Some(Shown::Plant(species)) => (card, species),
            shown => panic!("{shown:?}"),
        };
        let cards: Vec<_> = cards.into_iter().map(known).collect();
        let found = trees(&cards, rule.far);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!((found[0].place, found[0].species), (place, Species::Round));
        assert_eq!((found[1].place, found[1].species), (other, Species::Spruce));
        assert_eq!(found[0].height, 10.0);
    }

    #[test]
    fn leaning_cards_stand_at_their_feet() {
        let vertex = |x: f32, y: f32| crate::kn5::Vertex {
            position: Vec3::new(x, y, 0.0),
            normal: Vec3::Z,
            uv: Vec2::ZERO,
            tangent: Vec3::X,
            sway: Default::default(),
        };
        let mesh = Mesh {
            cast_shadows: true,
            visible: true,
            transparent: false,
            renderable: true,
            vertices: vec![
                vertex(0.0, 1.0),
                vertex(8.0, 0.0),
                vertex(11.0, 30.0),
                vertex(2.0, 31.0),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            material: 0,
            layer: 0,
            lod_in: 0.0,
            lod_out: 0.0,
            bones: Vec::new(),
        };
        let card = super::card(&mesh, &[0, 1, 2, 3], |place| place);
        let mut ends = card.ends.map(|end| end.x);
        ends.sort_by(f32::total_cmp);
        assert_eq!((ends, card.height), ([0.0, 8.0], 31.0));
    }

    #[test]
    fn a_piece_with_several_cards_is_one_tree() {
        let place = Vec3::new(100.0, 5.0, -20.0);
        let around = |angle: f32| place + Vec3::new(angle.cos(), 0.0, angle.sin()) * 4.0;
        // Three halves that meet, and one that only has a middle.
        let star = [place, around(0.0), around(2.1), around(4.2)];
        let hub = axis(&star, [star[1], star[2]]).unwrap();
        assert!(hub.distance(place) < 0.01, "{hub}");
        // Two halves with a point in the middle of each. That of one is there more often than the hub.
        let middle = |angle: f32| (place + around(angle)) / 2.0;
        let mut halves = vec![around(0.0), place, middle(2.1), around(2.1)];
        halves.extend([middle(0.0); 6]);
        assert_eq!(axis(&halves, [halves[0], halves[3]]), Some(place));
        let cross = [0.0, 1.6, 3.1, 4.7].map(around);
        let hub = axis(&cross, [cross[0], cross[2]]).unwrap();
        assert!(hub.distance(place) < 0.3, "{hub}");
        assert_eq!(axis(&[star[0], star[1]], [star[0], star[1]]), None);

        let whole = Card {
            axis: Some(place),
            ..card(star[1], star[2], Vec2::ZERO)
        };
        let found = trees(&[(whole, Species::Pine)], false);
        assert_eq!((found.len(), found[0].place), (1, place));
    }

    #[test]
    fn undergrowth_is_there_once() {
        let at = |x: f32| {
            let place = Vec3::new(x, 0.0, 0.0);
            (
                card(place - Vec3::Z, place + Vec3::Z, Vec2::ZERO),
                Species::Bush,
            )
        };
        assert_eq!(undergrowth(&[at(0.0), at(0.0), at(0.4)]).len(), 2);
    }

    #[test]
    fn rules_are_complete() {
        for (name, text) in TRACKS {
            let own = parse(text);
            assert!(!own.is_empty() && own.iter().all(|rule| rule.areas.len() >= 5));
            assert_eq!(rules(name).len(), own.len() + parse(PICTURES).len());
        }
        let sections = ini::parse(PICTURES);
        for section in &sections {
            let areas = parse(PICTURES);
            let hash = section.get("HASH").unwrap().split(',').next().unwrap();
            let hash = u64::from_str_radix(hash.trim(), 16).unwrap();
            let rule = areas.iter().find(|rule| rule.hash == Some(hash)).unwrap();
            // None is left out because of a wrong word.
            let mut count = 0;
            while section.get(&format!("AREA_{count}")).is_some() {
                count += 1;
            }
            assert_eq!(rule.areas.len(), count, "{}", section.name);
            assert!(count > 0 && rule.areas.iter().all(|(a, b, _)| a.cmplt(*b).all()));
        }
        let mut hashes: Vec<_> = parse(PICTURES).iter().map(|rule| rule.hash).collect();
        hashes.sort();
        let count = hashes.len();
        hashes.dedup();
        assert_eq!(hashes.len(), count, "a texture has two entries");
    }

    #[test]
    fn textures_are_told_apart_by_what_is_in_them() {
        let rule = &parse("[PICTURE_0]\nHASH=1f, 2f\nAREA_0=0,0,1,1,pine")[1];
        assert!(rule.is_for("any", Some(0x2f)) && !rule.is_for("any", Some(0x1f)));
        assert!(!rule.is_for("any", None));
        assert_ne!(texture_hash(b"12345678a"), texture_hash(b"12345678b"));
        assert_ne!(texture_hash(b"12345678"), texture_hash(b"12345679"));
    }
}
