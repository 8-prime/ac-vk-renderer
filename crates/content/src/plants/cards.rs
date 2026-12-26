//! Finds the plants that AC draws as pictures on crossed cards.

use std::collections::HashMap;

use glam::{Vec2, Vec3};

use super::Species;
use crate::ini;
use crate::kn5::Mesh;

/// The files of tracks whose trees we know, by the name of the track's directory.
const TRACKS: [(&str, &str); 1] = [("magione", include_str!("../../tracks/magione.ini"))];

/// Which species the pictures of one material show.
#[derive(Clone, Debug)]
pub(crate) struct TreeRule {
    material: String,
    /// So far from the track that single trees do not matter.
    pub far: bool,
    /// Corners of a part of the texture, from 0 to 1.
    areas: Vec<(Vec2, Vec2, Species)>,
}

/// What we know about a track. The name is in lower case.
pub(crate) fn track_file(track: &str) -> Option<&'static str> {
    let file = TRACKS.iter().find(|(name, _)| *name == track);
    file.map(|(_, text)| *text)
}

pub(crate) fn rules(track: &str) -> Vec<TreeRule> {
    track_file(track).map(parse).unwrap_or_default()
}

fn parse(text: &str) -> Vec<TreeRule> {
    let sections = ini::parse(text).into_iter();
    let sections = sections.filter(|section| section.name.starts_with("TREES_"));
    let rule = |section: ini::Section| {
        let area = |i| {
            let parts: Vec<_> = section.get(&format!("AREA_{i}"))?.split(',').collect();
            let number = |i: usize| parts.get(i)?.trim().parse::<f32>().ok();
            let low = Vec2::new(number(0)?, number(1)?);
            let high = Vec2::new(number(2)?, number(3)?);
            Some((low, high, Species::from_name(parts.get(4)?.trim())?))
        };
        Some(TreeRule {
            material: section.get("MATERIAL")?.to_string(),
            far: section.get("FAR") == Some("1"),
            areas: (0..).map_while(area).collect(),
        })
    };
    sections.filter_map(rule).collect()
}

impl TreeRule {
    pub fn is_for(&self, material: &str) -> bool {
        self.material == material
    }

    fn species(&self, uv: Vec2) -> Option<Species> {
        let uv = uv - uv.floor();
        let inside =
            |(low, high, _): &&(Vec2, Vec2, Species)| uv.cmpge(*low).all() && uv.cmplt(*high).all();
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
}

impl Card {
    pub fn middle(&self) -> Vec3 {
        (self.ends[0] + self.ends[1]) / 2.0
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

/// The pieces of a mesh of cards.
pub(crate) fn cards(mesh: &Mesh, to_world: impl Fn(Vec3) -> Vec3) -> Vec<Card> {
    let card = |piece: Vec<usize>| {
        let points: Vec<Vec3> = piece
            .iter()
            .map(|i| to_world(mesh.vertices[*i].position))
            .collect();
        let low = points.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        let high = points.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        let mut ends = [points[0]; 2];
        // Pieces have a few points only. A larger one is no card, and needs no exact answer.
        let some = &points[..points.len().min(32)];
        for a in some {
            for b in some {
                let far = |[a, b]: [Vec3; 2]| (a - b).with_y(0.0).length_squared();
                if far([*a, *b]) > far(ends) {
                    ends = [*a, *b];
                }
            }
        }
        let uv: Vec2 = piece.iter().map(|i| mesh.vertices[*i].uv).sum();
        Card {
            ends: ends.map(|end| end.with_y(low)),
            height: high - low,
            uv: uv / piece.len() as f32,
        }
    };
    pieces(mesh).into_iter().map(card).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlacedTree {
    pub place: Vec3,
    pub height: f32,
    pub species: Species,
}

/// The trees that the cards show. Cards that share a vertical axis are one tree, whether they end there or
/// cross there. What is left over is one tree for each card.
pub(crate) fn trees(cards: &[Card], rule: &TreeRule) -> Vec<PlacedTree> {
    // Cards of the same tree share vertices, so this is only for rounding.
    let key = |place: Vec3| (place * 8.0).round().as_ivec3().to_array();
    let mut axes: HashMap<[i32; 3], Vec<(usize, Vec3)>> = HashMap::new();
    if !rule.far {
        for (i, card) in cards.iter().enumerate() {
            for place in [card.ends[0], card.ends[1], card.middle()] {
                let list = axes.entry(key(place.with_y(0.0))).or_default();
                if list.iter().all(|(other, _)| *other != i) {
                    list.push((i, place));
                }
            }
        }
    }
    let mut axes: Vec<_> = axes.into_iter().collect();
    // Most cards first, then in an order that is the same in every run.
    axes.sort_by_key(|(key, list)| (std::cmp::Reverse(list.len()), *key));
    let mut used = vec![false; cards.len()];
    let mut trees: Vec<PlacedTree> = Vec::new();
    let mut add = |place: Vec3, members: &[&Card], alone: bool| {
        let Some(species) = rule.species(members[0].uv) else {
            return false;
        };
        let low = members.iter().map(|c| c.ends[0].y).fold(f32::MAX, f32::min);
        let tops = members.iter().map(|c| c.ends[0].y + c.height);
        let height = tops.fold(f32::MIN, f32::max) - low;
        // Rests of trees that were found already, and hedges of many cards.
        let near = |tree: &PlacedTree| tree.place.with_y(0.0).distance(place.with_y(0.0)) < 1.0;
        if height < 0.5 || (!rule.far && alone && trees.iter().any(near)) {
            return true;
        }
        trees.push(PlacedTree {
            place: place.with_y(low),
            height,
            species,
        });
        true
    };
    for (_, list) in axes {
        let members: Vec<_> = list.into_iter().filter(|(i, _)| !used[*i]).collect();
        if members.len() < 2 {
            continue;
        }
        let cards: Vec<&Card> = members.iter().map(|(i, _)| &cards[*i]).collect();
        if add(members[0].1, &cards, cards.len() < 4) {
            for (i, _) in members {
                used[i] = true;
            }
        }
    }
    for (card, _) in cards.iter().zip(&used).filter(|(_, used)| !**used) {
        add(card.middle(), &[card], true);
    }
    trees
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(a: Vec3, b: Vec3, uv: Vec2) -> Card {
        Card {
            ends: [a, b],
            height: 10.0,
            uv,
        }
    }

    #[test]
    fn cards_with_one_axis_are_one_tree() {
        let rule =
            &parse("[TREES_0]\nMATERIAL=T\nAREA_0=0,0,0.5,1,round\nAREA_1=0.5,0,1,1,spruce")[0];
        assert!(rule.is_for("T") && !rule.is_for("U") && !rule.far);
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
        let found = trees(&cards, rule);
        assert_eq!(found.len(), 2, "{found:?}");
        assert_eq!((found[0].place, found[0].species), (place, Species::Round));
        assert_eq!((found[1].place, found[1].species), (other, Species::Spruce));
        assert_eq!(found[0].height, 10.0);
    }

    #[test]
    fn rules_of_known_tracks_are_complete() {
        for (name, _) in TRACKS {
            let rules = rules(name);
            assert!(!rules.is_empty() && rules.iter().all(|rule| rule.areas.len() >= 5));
        }
        assert!(rules("no such track").is_empty());
    }
}
