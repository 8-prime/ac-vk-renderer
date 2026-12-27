//! What a car consists of, so that the draws of the game can be told apart by the size of their
//! meshes.

use std::collections::HashMap;
use std::path::Path;

use acvk_renderer::scene::Lens;
use glam::{Mat4, Vec3};

use crate::Result;
use crate::kn5::{Kind, Kn5, Node};
use crate::lamps::lens;
use crate::models::read;

/// In the order of `acvk_state::Car::wheels`.
const WHEELS: [&str; 4] = ["LF", "RF", "LR", "RR"];

/// The size of a mesh. Few meshes have the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshSize {
    pub indices: u32,
    /// Of all vertices.
    pub bytes: u32,
}

/// A node that the game moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joint {
    /// With steering, suspension and rolling.
    Wheel(usize),
    /// Without the rolling.
    Hub(usize),
}

/// Where a mesh is in the model of a car.
#[derive(Clone, Debug)]
pub struct Place {
    /// From the mesh to the car, if nothing moves.
    pub to_car: Mat4,
    /// The joint that the mesh hangs on, and from the mesh to that.
    pub joint: Option<(Joint, Mat4)>,
    pub lens: Option<Lens>,
}

/// The meshes of a car, those for greater distances included.
#[derive(Clone, Debug, Default)]
pub struct Parts {
    /// Meshes of the same size share an entry. Those that are the same in several files count once.
    pub meshes: HashMap<MeshSize, Vec<Place>>,
    /// Where the model has its wheels.
    pub wheels: [Option<Vec3>; 4],
}

impl Parts {
    /// Of all models in a car's directory. Adds lines to a log for those that cannot be read.
    pub fn read(directory: &Path, log: &mut Vec<String>) -> Result<Self> {
        let mut parts = Self::default();
        let entries = std::fs::read_dir(directory);
        let mut paths = Vec::new();
        for entry in entries.map_err(|e| format!("{}: {e}", directory.display()))? {
            let path = entry?.path();
            let is_model = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("kn5"));
            // It is never drawn.
            let is_collider = path
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("collider.kn5"));
            if is_model && !is_collider {
                paths.push(path);
            }
        }
        // For the same result each time.
        paths.sort();
        for path in paths {
            let mut read = || -> Result<()> {
                parts.add(&Kn5::parse(&read(&path)?)?.root);
                Ok(())
            };
            if let Err(error) = read() {
                log.push(format!("{}: {error}", path.display()));
            }
        }
        if parts.meshes.is_empty() {
            return Err(format!("no models in {}", directory.display()).into());
        }
        Ok(parts)
    }

    pub fn add(&mut self, root: &Node) {
        self.visit(root, Mat4::IDENTITY, None);
    }

    fn visit(&mut self, node: &Node, to_car: Mat4, joint: Option<(Joint, Mat4)>) {
        let (to_car, joint) = match &node.kind {
            Kind::Transform(transform) => {
                let to_car = to_car * *transform;
                let joint = match joint_of(&node.name) {
                    Some(joint) => {
                        if let Joint::Wheel(i) = joint {
                            self.wheels[i].get_or_insert(to_car.w_axis.truncate());
                        }
                        Some((joint, Mat4::IDENTITY))
                    }
                    None => joint.map(|(joint, to_joint)| (joint, to_joint * *transform)),
                };
                (to_car, joint)
            }
            Kind::Mesh(mesh) => {
                // Those with bones are drawn in the world, without a transform.
                if mesh.bones.is_empty() {
                    let size = MeshSize {
                        indices: mesh.indices.len() as u32,
                        bytes: (mesh.vertices.len() * VERTEX) as u32,
                    };
                    let place = Place {
                        to_car,
                        joint,
                        lens: lens(&node.name),
                    };
                    let places = self.meshes.entry(size).or_default();
                    if !places.iter().any(|other| other.is_like(&place)) {
                        places.push(place);
                    }
                }
                (to_car, joint)
            }
        };
        for child in &node.children {
            self.visit(child, to_car, joint);
        }
    }

    /// Whether the two are the same model, perhaps under two names.
    pub fn is_like(&self, other: &Self) -> bool {
        self.meshes.len() == other.meshes.len()
            && self.meshes.iter().all(|(size, places)| {
                let others = other.meshes.get(size);
                others.is_some_and(|others| others.len() == places.len())
            })
    }
}

/// Bytes of a vertex without bones, in the file and in the game's buffers.
const VERTEX: usize = 44;

fn joint_of(node: &str) -> Option<Joint> {
    let (kind, wheel) = node.split_once('_')?;
    let wheel = WHEELS.iter().position(|name| *name == wheel)?;
    match kind {
        "WHEEL" => Some(Joint::Wheel(wheel)),
        "SUSP" => Some(Joint::Hub(wheel)),
        _ => None,
    }
}

impl Place {
    fn is_like(&self, other: &Self) -> bool {
        let joint = |place: &Self| place.joint.map(|(joint, _)| joint);
        self.to_car.abs_diff_eq(other.to_car, 1e-4)
            && joint(self) == joint(other)
            && self.lens == other.lens
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kn5::{Mesh, Vertex};

    fn mesh(name: &str, triangles: usize) -> Node {
        let mesh = Mesh {
            cast_shadows: true,
            visible: true,
            transparent: false,
            renderable: true,
            vertices: vec![
                Vertex {
                    position: Vec3::ZERO,
                    normal: Vec3::Y,
                    uv: Default::default(),
                    tangent: Vec3::X,
                    sway: Default::default(),
                };
                3
            ],
            indices: vec![0; 3 * triangles],
            material: 0,
            layer: 0,
            lod_in: 0.0,
            lod_out: 0.0,
            bones: Vec::new(),
        };
        Node {
            name: name.into(),
            active: true,
            kind: Kind::Mesh(mesh),
            children: Vec::new(),
        }
    }

    fn node(name: &str, at: Vec3, children: Vec<Node>) -> Node {
        Node {
            name: name.into(),
            active: true,
            kind: Kind::Transform(Mat4::from_translation(at)),
            children,
        }
    }

    #[test]
    fn meshes_know_their_place() {
        let rim = node("RIM_LF", Vec3::Z, vec![mesh("rim", 2)]);
        let near = node(
            "car",
            Vec3::ZERO,
            vec![
                mesh("body", 1),
                node("WHEEL_LF", Vec3::X, vec![rim]),
                node("SUSP_LF", Vec3::X, vec![mesh("caliper", 3)]),
                node("REAR", Vec3::Y, vec![mesh("LIGHT_BRAKE", 4)]),
            ],
        );
        // With another mesh of the size of the rim, and the same body.
        let far = node(
            "car",
            Vec3::ZERO,
            vec![mesh("body", 1), mesh("something", 2)],
        );
        let mut parts = Parts::default();
        parts.add(&near);
        parts.add(&far);

        let size = |triangles: u32| MeshSize {
            indices: 3 * triangles,
            bytes: 132,
        };
        assert_eq!(parts.wheels, [Some(Vec3::X), None, None, None]);
        assert_eq!(parts.meshes[&size(1)].len(), 1);
        let rims = &parts.meshes[&size(2)];
        assert_eq!(rims.len(), 2);
        assert_eq!(rims[0].to_car.w_axis.truncate(), Vec3::X + Vec3::Z);
        let (joint, to_joint) = rims[0].joint.unwrap();
        assert_eq!(joint, Joint::Wheel(0));
        assert_eq!(to_joint.w_axis.truncate(), Vec3::Z);
        assert_eq!(rims[1].joint.map(|(joint, _)| joint), None);
        let caliper = &parts.meshes[&size(3)][0];
        assert_eq!(caliper.joint.unwrap().0, Joint::Hub(0));
        assert_eq!(parts.meshes[&size(4)][0].lens, Some(Lens::BrakeLight));

        let mut other = Parts::default();
        other.add(&near);
        assert!(!other.is_like(&parts));
        other.add(&far);
        assert!(other.is_like(&parts));
    }
}
