//! Finds what rays hit: a tree of boxes around triangles, or around other things.

use glam::{Vec3, Vec3A, Vec4};

/// What a tree can hold.
pub trait Item: Copy + Send {
    fn bounds(&self) -> Bounds;
    fn middle(&self) -> Vec3;
}

/// A triangle, as a corner and the ways to the other two.
#[derive(Clone, Copy, Debug)]
pub struct Triangle {
    pub corner: Vec3,
    pub sides: [Vec3; 2],
    /// Free for the caller.
    pub tag: u32,
}

impl Triangle {
    pub fn new([a, b, c]: [Vec3; 3], tag: u32) -> Self {
        Self {
            corner: a,
            sides: [b - a, c - a],
            tag,
        }
    }

    pub fn corners(&self) -> [Vec3; 3] {
        let [b, c] = self.sides.map(|side| self.corner + side);
        [self.corner, b, c]
    }

    /// Towards the front. Its length is twice the area.
    pub fn normal(&self) -> Vec3 {
        self.sides[0].cross(self.sides[1])
    }
}

impl Item for Triangle {
    fn bounds(&self) -> Bounds {
        Bounds::of(self.corners())
    }

    fn middle(&self) -> Vec3 {
        self.corner + (self.sides[0] + self.sides[1]) / 3.0
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub low: Vec3,
    pub high: Vec3,
}

impl Bounds {
    const EMPTY: Self = Self {
        low: Vec3::INFINITY,
        high: Vec3::NEG_INFINITY,
    };

    pub fn of(places: impl IntoIterator<Item = Vec3>) -> Self {
        places.into_iter().fold(Self::EMPTY, |all, place| Self {
            low: all.low.min(place),
            high: all.high.max(place),
        })
    }

    pub fn corners(self) -> [Vec3; 8] {
        std::array::from_fn(|i| {
            let part = |axis: usize| i >> axis & 1 != 0;
            Vec3::select(
                glam::BVec3::new(part(0), part(1), part(2)),
                self.high,
                self.low,
            )
        })
    }

    fn with(self, other: Self) -> Self {
        Self {
            low: self.low.min(other.low),
            high: self.high.max(other.high),
        }
    }

    fn area(self) -> f32 {
        let size = (self.high - self.low).max(Vec3::ZERO);
        size.x * size.y + size.y * size.z + size.z * size.x
    }
}

/// Two numbers of 16 bytes, as the processor reads and compares these at once.
#[derive(Clone, Copy)]
struct Node {
    /// The lowest corner, and the bits of `first`.
    low: Vec4,
    /// The highest corner, and the bits of `count`.
    high: Vec4,
}

impl Node {
    /// Part of both numbers. Without it their bits would be those of floats close to 0, which processors are slow with.
    const USUAL: u32 = 1 << 30;

    fn new(bounds: Bounds, first: u32, count: u32) -> Self {
        debug_assert!(first < Self::USUAL >> 1 && count < Self::USUAL >> 1);
        Self {
            low: bounds.low.extend(f32::from_bits(Self::USUAL | first)),
            high: bounds.high.extend(f32::from_bits(Self::USUAL | count)),
        }
    }

    fn bounds(&self) -> Bounds {
        Bounds {
            low: self.low.truncate(),
            high: self.high.truncate(),
        }
    }

    /// The first item, or how far away the second child is. The first child is the next node.
    fn first(&self) -> u32 {
        self.low.w.to_bits() ^ Self::USUAL
    }

    /// Of items. 0 for nodes with children.
    fn count(&self) -> u32 {
        self.high.w.to_bits() ^ Self::USUAL
    }
}

pub struct Tree<T = Triangle> {
    nodes: Vec<Node>,
    pub items: Vec<T>,
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub distance: f32,
    /// An index in `Tree::items`.
    pub triangle: usize,
    /// How far the point is along both sides, as parts of them.
    pub at: [f32; 2],
    pub front: bool,
}

const BINS: usize = 12;
const LEAF: usize = 4;

impl<T: Item> Tree<T> {
    /// Changes the order of the items.
    pub fn of(mut items: Vec<T>) -> Self {
        let nodes = build(&mut items, 0, 0);
        Self { nodes, items }
    }

    /// `None` for an empty tree.
    pub fn bounds(&self) -> Option<Bounds> {
        self.nodes.first().map(Node::bounds)
    }

    /// The closest of the things that `visit` finds, in front of a distance, or with `any` the first one. `visit` gets the
    /// number of an item and how far away the thing may be, and returns how far away it is.
    pub fn search<H>(
        &self,
        from: Vec3,
        direction: Vec3,
        most: f32,
        any: bool,
        visit: impl Fn(usize, f32) -> Option<(f32, H)>,
    ) -> Option<H> {
        let start = Vec3A::from(from);
        let inverse = Vec3A::from(direction).recip();
        let mut most = most;
        let mut found = None;
        let enters = |node: &Node, most: f32| {
            let a = (Vec3A::from_vec4(node.low) - start) * inverse;
            let b = (Vec3A::from_vec4(node.high) - start) * inverse;
            let near = a.min(b).max_element().max(0.0);
            let far = a.max(b).min_element();
            (near <= far * 1.000_001 && near < most).then_some(near)
        };
        let mut waiting = [(0_u32, 0.0_f32); 64];
        let mut count = 0;
        let mut at = 0_usize;
        if self.nodes.is_empty() || enters(&self.nodes[0], most).is_none() {
            return None;
        }
        loop {
            let node = &self.nodes[at];
            if node.count() > 0 {
                let first = node.first() as usize;
                for i in first..first + node.count() as usize {
                    if let Some((distance, hit)) = visit(i, most) {
                        if any {
                            return Some(hit);
                        }
                        most = distance;
                        found = Some(hit);
                    }
                }
            } else {
                let children = [at + 1, at + node.first() as usize];
                let near = children.map(|child| enters(&self.nodes[child], most));
                match near {
                    [Some(a), Some(b)] => {
                        let (now, later, far) = if a <= b {
                            (children[0], children[1], b)
                        } else {
                            (children[1], children[0], a)
                        };
                        waiting[count] = (later as u32, far);
                        count += 1;
                        at = now;
                        continue;
                    }
                    [Some(_), None] => {
                        at = children[0];
                        continue;
                    }
                    [None, Some(_)] => {
                        at = children[1];
                        continue;
                    }
                    [None, None] => {}
                }
            }
            loop {
                if count == 0 {
                    return found;
                }
                count -= 1;
                let (next, near) = waiting[count];
                if near < most {
                    at = next as usize;
                    break;
                }
            }
        }
    }
}

impl Tree {
    /// Leaves out triangles without an area.
    pub fn new(mut triangles: Vec<Triangle>) -> Self {
        triangles.retain(|t| t.corner.is_finite() && t.normal().length_squared() > 0.0);
        Self::of(triangles)
    }

    /// After T. Moeller and B. Trumbore, "Fast, Minimum Storage Ray/Triangle Intersection" (1997).
    pub fn cross(&self, index: usize, from: Vec3, direction: Vec3, most: f32) -> Option<Hit> {
        let Triangle {
            corner,
            sides: [a, b],
            ..
        } = self.items[index];
        let p = direction.cross(b);
        let volume = a.dot(p);
        if volume == 0.0 {
            return None;
        }
        let way = from - corner;
        let u = way.dot(p) / volume;
        let q = way.cross(a);
        let v = direction.dot(q) / volume;
        let distance = b.dot(q) / volume;
        let inside = u >= 0.0 && v >= 0.0 && u + v <= 1.0;
        (inside && distance > 0.0 && distance < most).then_some(Hit {
            distance,
            triangle: index,
            at: [u, v],
            front: volume > 0.0,
        })
    }
}

/// The nodes of some items, the root first. `first` is the place of the items among all.
fn build<T: Item>(items: &mut [T], first: usize, depth: usize) -> Vec<Node> {
    if items.is_empty() {
        return Vec::new();
    }
    let bounds = items
        .iter()
        .fold(Bounds::EMPTY, |all, t| all.with(t.bounds()));
    let leaf = |items: &[T]| Node::new(bounds, first as u32, items.len() as u32);
    // The search has room for so many levels.
    let split = if items.len() <= LEAF {
        None
    } else if depth > 48 {
        Some(items.len() / 2)
    } else {
        split(items, bounds)
    };
    let Some(split) = split else {
        return vec![leaf(items)];
    };
    let (left, right) = items.split_at_mut(split);
    let (left, right) = if depth < 5 && left.len() + right.len() > 10_000 {
        std::thread::scope(|scope| {
            let left = scope.spawn(|| build(left, first, depth + 1));
            let right = build(right, first + split, depth + 1);
            (left.join().expect("no panic"), right)
        })
    } else {
        (
            build(left, first, depth + 1),
            build(right, first + split, depth + 1),
        )
    };
    let mut nodes = Vec::with_capacity(1 + left.len() + right.len());
    nodes.push(Node::new(bounds, 1 + left.len() as u32, 0));
    nodes.extend(left);
    nodes.extend(right);
    nodes
}

/// Puts the items of the first child to the front, and returns how many there are.
fn split<T: Item>(items: &mut [T], bounds: Bounds) -> Option<usize> {
    let middles = items.iter().fold(Bounds::EMPTY, |all, t| {
        let middle = t.middle();
        all.with(Bounds {
            low: middle,
            high: middle,
        })
    });
    let size = middles.high - middles.low;
    if size.max_element() <= 0.0 {
        // All in the same place.
        return (items.len() > 64).then_some(items.len() / 2);
    }
    let axis = size.max_position();
    let scale = BINS as f32 * 0.9999 / size[axis];
    let bin = |t: &T| ((t.middle()[axis] - middles.low[axis]) * scale) as usize;
    let mut bins = [(Bounds::EMPTY, 0_usize); BINS];
    for item in items.iter() {
        let bin = &mut bins[bin(item).min(BINS - 1)];
        *bin = (bin.0.with(item.bounds()), bin.1 + 1);
    }
    // How much it costs to have the first bins on one side and the others on the other one.
    let cost = |side: &[(Bounds, usize)]| {
        let (bounds, count) = side
            .iter()
            .fold((Bounds::EMPTY, 0), |(b, n), (bounds, count)| {
                (b.with(*bounds), n + count)
            });
        (bounds.area() * count as f32, count)
    };
    let costs = (1..BINS).filter_map(|at| {
        let ((a, left), (b, right)) = (cost(&bins[..at]), cost(&bins[at..]));
        (left > 0 && right > 0).then_some((a + b, at))
    });
    let (best, at) = costs.min_by(|a, b| a.0.total_cmp(&b.0))?;
    let count = items.len();
    if count <= 4 * LEAF && best >= bounds.area() * (count as f32 - 1.0) {
        return None;
    }
    let mut front = 0;
    for i in 0..count {
        if bin(&items[i]).min(BINS - 1) < at {
            items.swap(i, front);
            front += 1;
        }
    }
    Some(front)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plants::Random;

    fn hit(
        tree: &Tree,
        from: Vec3,
        way: Vec3,
        most: f32,
        any: bool,
        counts: impl Fn(&Hit) -> bool,
    ) -> Option<Hit> {
        tree.search(from, way, most, any, |i, most| {
            let hit = tree.cross(i, from, way, most);
            hit.filter(&counts).map(|hit| (hit.distance, hit))
        })
    }

    #[test]
    fn the_tree_finds_what_a_search_through_everything_finds() {
        let mut random = Random::new(5);
        let triangles: Vec<_> = (0..3000)
            .map(|i| {
                let place = random.in_ball() * 8.0;
                let corners = [0; 3].map(|_| place + random.in_ball());
                Triangle::new(corners, i)
            })
            .collect();
        let tree = Tree::new(triangles);
        assert_eq!(tree.items.len(), 3000);
        let mut hits = 0;
        for _ in 0..500 {
            let (from, direction) = (random.in_ball() * 10.0, random.in_ball().normalize());
            let odd = |hit: &Hit| tree.items[hit.triangle].tag % 2 == 1;
            let all = (0..tree.items.len())
                .filter_map(|i| tree.cross(i, from, direction, 30.0))
                .filter(odd)
                .min_by(|a, b| a.distance.total_cmp(&b.distance));
            let found = hit(&tree, from, direction, 30.0, false, odd);
            assert_eq!(all.map(|h| h.triangle), found.map(|h| h.triangle));
            assert_eq!(
                found.is_some(),
                hit(&tree, from, direction, 30.0, true, odd).is_some()
            );
            hits += usize::from(found.is_some());
        }
        assert!((50..450).contains(&hits), "{hits}");
        assert!(
            Tree::new(Vec::new())
                .search(Vec3::ZERO, Vec3::X, 1.0, false, |_, _| Some((0.0, ())))
                .is_none()
        );
    }

    #[test]
    fn many_triangles_in_one_place_are_no_problem() {
        let corners = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let tree = Tree::new(vec![Triangle::new(corners, 0); 5000]);
        let from = Vec3::new(0.2, 0.2, 1.0);
        let front = hit(&tree, from, -Vec3::Z, 5.0, false, |_| true).unwrap();
        assert!(front.front && (front.distance - 1.0).abs() < 1e-6);
        let back = hit(&tree, from - Vec3::Z * 2.0, Vec3::Z, 5.0, false, |_| true);
        assert!(!back.unwrap().front);
    }
}
