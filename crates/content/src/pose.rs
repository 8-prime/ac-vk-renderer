//! Moves the parts of a car the way that the game's own nodes stand.

use std::collections::HashMap;
use std::sync::Arc;

use acvk_renderer::Part;
use acvk_renderer::scene::{ModelData, Node};
use acvk_state::{Pose, Skeleton};
use glam::{Mat4, Vec3};

use crate::models::SIMPLE;

/// Nodes that the game hides with the whole model when it draws one of the car's others. We choose on our own.
const TURNING: [&str; 3] = ["WHEEL_", "SUSP_", "DISC_"];

/// What is known of a model's parts.
pub(crate) struct Parts {
    nodes: Vec<(String, Option<usize>)>,
    meshes: Vec<Mesh>,
}

struct Mesh {
    name: String,
    node: usize,
    hidden: bool,
    /// `Lenses` says whether it shines.
    is_lamp: bool,
    /// Only the driver sees it.
    inside: bool,
}

/// Which of the game's nodes the parts of a model are.
pub(crate) struct Binding {
    pub skeleton: Arc<Skeleton>,
    /// For each node its joint, and whether the parents of both belong together too.
    nodes: Vec<Option<(usize, bool)>>,
    meshes: Vec<Option<usize>>,
}

impl Parts {
    /// `names` has those of the model's meshes.
    pub fn new(model: &ModelData, names: Vec<String>) -> Self {
        let node = |node: &Node| (node.name.clone(), node.parent);
        let inside = |mesh: usize| {
            let above = std::iter::successors(Some(mesh), |node| model.nodes[*node].parent);
            let names = above.map(|node| &*model.nodes[node].name);
            names
                .into_iter()
                .any(|name| SIMPLE.iter().any(|(_, best)| *best == name))
        };
        let meshes = model.meshes.iter().zip(names);
        let meshes = meshes.map(|(mesh, name)| Mesh {
            name,
            node: mesh.node,
            hidden: mesh.hidden,
            is_lamp: model.materials[mesh.material].lens.is_some(),
            inside: inside(mesh.node),
        });
        Self {
            nodes: model.nodes.iter().map(node).collect(),
            meshes: meshes.collect(),
        }
    }

    /// `level` is the place of the model among those of its car, from the best one.
    pub fn bind(&self, skeleton: &Arc<Skeleton>, level: usize) -> Binding {
        let mut joints: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, joint) in skeleton.joints.iter().enumerate() {
            joints.entry(&joint.name).or_default().push(i);
        }
        let mut used = vec![false; skeleton.joints.len()];
        let mut nodes: Vec<Option<(usize, bool)>> = Vec::with_capacity(self.nodes.len());
        for (name, parent) in &self.nodes {
            let same = joints.get(&**name).map_or(&[][..], |list| list);
            let above = parent
                .and_then(|parent| nodes[parent])
                .map(|(joint, _)| joint);
            let below = |joint: &&usize| {
                above.is_some() && skeleton.joints[**joint].parent == above && !used[**joint]
            };
            let found = match same.iter().find(below) {
                Some(joint) => Some((*joint, true)),
                // The game hangs wheels and the steering wheel elsewhere, those of all of the car's models side by side.
                None => same.get(level).map(|joint| (*joint, false)),
            };
            let found = found.filter(|(joint, _)| !std::mem::replace(&mut used[*joint], true));
            nodes.push(found);
        }
        let mut meshes: HashMap<(usize, &str), Vec<usize>> = HashMap::new();
        for (i, mesh) in skeleton.meshes.iter().enumerate().rev() {
            if let Some(parent) = mesh.parent {
                meshes.entry((parent, &mesh.name)).or_default().push(i);
            }
        }
        let ours = self.meshes.iter();
        let ours = ours.map(|mesh| meshes.get_mut(&(nodes[mesh.node]?.0, &*mesh.name))?.pop());
        let meshes: Vec<Option<usize>> = ours.collect();
        Binding {
            skeleton: skeleton.clone(),
            nodes,
            meshes,
        }
    }

    /// Changes the transforms, which are as in the file, and returns what is shown. `body` is the place of the model.
    pub fn move_to(
        &self,
        binding: &Binding,
        pose: &Pose,
        body: &Mat4,
        transforms: &mut [Mat4],
    ) -> Vec<Part> {
        let places = places(pose);
        let reached = reached(pose);
        let mut ours: Vec<Mat4> = Vec::with_capacity(self.nodes.len());
        let mut shown: Vec<bool> = Vec::with_capacity(self.nodes.len());
        // While the game shows another model, it does not care for this one.
        let watched = binding.nodes.first().copied().flatten();
        let watched = watched.is_some_and(|(joint, _)| pose.shown[joint]);
        for (i, (name, parent)) in self.nodes.iter().enumerate() {
            let above = parent.map_or(*body, |parent| ours[parent]);
            let mut place = above * transforms[i];
            let mut visible = true;
            if let Some((joint, attached)) = binding.nodes[i] {
                if attached {
                    transforms[i] = Mat4::from_cols_array(&pose.transforms[joint]);
                    place = above * transforms[i];
                } else if places[joint].is_finite() && above.determinant().abs() > 1e-9 {
                    place = places[joint];
                    transforms[i] = above.inverse() * place;
                }
                let ours = parent.is_none() || TURNING.iter().any(|start| name.starts_with(start));
                // What hangs elsewhere has other parents there. The game hides the steering wheel with one that it adds.
                visible = ours
                    || if attached {
                        pose.shown[joint]
                    } else {
                        reached[joint]
                    };
            }
            ours.push(place);
            shown.push(visible && parent.is_none_or(|parent| shown[parent]));
        }
        let meshes = self.meshes.iter().zip(&binding.meshes);
        let part = |(mesh, joint): (&Mesh, &Option<usize>)| {
            let surface = joint.map(|joint| pose.meshes[joint]).filter(|_| watched);
            let Some(surface) = surface else {
                return Part {
                    shown: !mesh.hidden,
                    ..Default::default()
                };
            };
            Part {
                shown: surface.shown && shown[mesh.node],
                glow: if mesh.is_lamp {
                    Vec3::ZERO
                } else {
                    glow(surface.emissive)
                },
                inside: mesh.inside,
            }
        };
        meshes.map(part).collect()
    }
}

/// From each joint to the world.
pub(crate) fn places(pose: &Pose) -> Vec<Mat4> {
    let root = Mat4::from_cols_array(&pose.root);
    let mut places: Vec<Mat4> = Vec::with_capacity(pose.transforms.len());
    for (joint, transform) in pose.skeleton.joints.iter().zip(&pose.transforms) {
        let parent = joint.parent.map_or(root, |parent| places[parent]);
        places.push(parent * Mat4::from_cols_array(transform));
    }
    places
}

/// Which joints are shown with all of their parents.
fn reached(pose: &Pose) -> Vec<bool> {
    let mut reached: Vec<bool> = Vec::with_capacity(pose.shown.len());
    for (joint, shown) in pose.skeleton.joints.iter().zip(&pose.shown) {
        reached.push(*shown && joint.parent.is_none_or(|parent| reached[parent]));
    }
    reached
}

/// The game's numbers go from 1 for a lit gauge to 100 for a lamp, and it squeezes them into what a screen can show.
fn glow(emissive: [f32; 3]) -> Vec3 {
    const HALF: f32 = 3.0;
    const MOST: f32 = 4.0;
    let emissive = Vec3::from(emissive).max(Vec3::ZERO);
    let largest = emissive.max_element();
    if largest < 1e-3 {
        return Vec3::ZERO;
    }
    emissive * (MOST / (largest + HALF))
}

#[cfg(test)]
mod tests {
    use acvk_state::{Joint, Surface};

    use super::*;

    fn joint(name: &str, parent: Option<usize>) -> Joint {
        Joint {
            name: name.into(),
            parent,
        }
    }

    fn mesh(name: &str, node: usize, hidden: bool) -> Mesh {
        Mesh {
            name: name.into(),
            node,
            hidden,
            is_lamp: false,
            inside: false,
        }
    }

    /// A car with a needle, and with a wheel that the game hangs beside the car.
    fn parts() -> (Parts, Pose) {
        let nodes = [("CAR", None), ("ARROW", Some(0)), ("WHEEL_LF", Some(0))];
        let parts = Parts {
            nodes: nodes.map(|(name, parent)| (name.into(), parent)).to_vec(),
            meshes: vec![
                mesh("needle", 1, false),
                mesh("tyre", 2, false),
                mesh("led", 0, true),
                mesh("unknown", 0, true),
            ],
        };
        let skeleton = Skeleton {
            joints: vec![
                joint("world", None),
                joint("CAR", Some(0)),
                joint("ARROW", Some(1)),
                joint("WHEEL_LF", Some(0)),
                // Those of the simpler model.
                joint("CAR", Some(0)),
                joint("WHEEL_LF", Some(0)),
            ],
            meshes: vec![
                joint("led", Some(1)),
                joint("needle", Some(2)),
                joint("tyre", Some(3)),
            ],
        };
        let transforms = [
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::X * 10.0),
            Mat4::from_rotation_z(1.0),
            Mat4::from_translation(Vec3::X * 11.0),
            Mat4::IDENTITY,
            Mat4::IDENTITY,
        ];
        let dark = Surface {
            shown: true,
            emissive: [0.0; 3],
        };
        let lit = Surface {
            shown: true,
            emissive: [30.0, 0.0, 0.0],
        };
        let pose = Pose {
            car: 0,
            root: Mat4::IDENTITY.to_cols_array(),
            skeleton: Arc::new(skeleton),
            transforms: transforms.map(|m| m.to_cols_array()).to_vec(),
            shown: vec![true; 6],
            meshes: vec![lit, dark, dark],
            labels: Vec::new(),
        };
        (parts, pose)
    }

    fn move_to(parts: &Parts, pose: &Pose) -> (Vec<Part>, Vec<Mat4>) {
        let mut transforms = vec![Mat4::IDENTITY; 3];
        let binding = parts.bind(&pose.skeleton, 0);
        let body = Mat4::from_translation(Vec3::X * 10.0);
        let shown = parts.move_to(&binding, pose, &body, &mut transforms);
        (shown, transforms)
    }

    #[test]
    fn parts_go_where_the_game_has_them() {
        let (parts, pose) = parts();
        let (shown, transforms) = move_to(&parts, &pose);
        assert!(transforms[1].abs_diff_eq(Mat4::from_rotation_z(1.0), 1e-5));
        // Its place in the world is the same, although it hangs elsewhere.
        let wheel = Mat4::from_translation(Vec3::X);
        assert!(transforms[2].abs_diff_eq(wheel, 1e-5));
        // What the file hides is shown if the game does, and left alone if it does not know it.
        assert_eq!(
            shown.iter().map(|part| part.shown).collect::<Vec<_>>(),
            [true, true, true, false]
        );
        assert!(shown[2].glow.x > 1.0 && shown[2].glow.y == 0.0);
        assert_eq!(shown[0].glow, Vec3::ZERO);
    }

    #[test]
    fn a_hidden_node_hides_its_meshes() {
        let (parts, mut pose) = parts();
        pose.shown[2] = false;
        // We choose on our own which wheels to draw.
        pose.shown[3] = false;
        let (shown, _) = move_to(&parts, &pose);
        assert!(!shown[0].shown && shown[1].shown);
        // The game draws a simpler model now. Ours stays as in the file.
        pose.shown[1] = false;
        let (shown, _) = move_to(&parts, &pose);
        assert!(shown[0].shown && !shown[2].shown);
    }

    #[test]
    fn the_steering_wheel_goes_with_its_new_parent() {
        let (mut parts, mut pose) = parts();
        parts.nodes[2].0 = "STEER_HR".into();
        let mut skeleton = (*pose.skeleton).clone();
        skeleton.joints[3] = joint("STEER_TRANSFORM", Some(0));
        skeleton.joints[5] = joint("STEER_HR", Some(3));
        skeleton.meshes[2].parent = Some(5);
        pose.skeleton = Arc::new(skeleton);
        assert!(move_to(&parts, &pose).0[1].shown);
        // As from the dash.
        pose.shown[3] = false;
        let (shown, _) = move_to(&parts, &pose);
        assert!(shown[0].shown && !shown[1].shown);
    }
}
