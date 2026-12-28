//! The mirrors of a car. Each has a picture that is drawn from behind it, through it as if it was a window.
//!
//! The glass in the files does not point where a driver would need it. So we adjust it, as a driver would do: from
//! the driver's eye it shows what is straight behind. All here is in the car's own space, which has +z ahead, +x to
//! the left and +y up.

use std::sync::Arc;

use ash::vk;
use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::environment::SMALL_VIEW;
use crate::frame::{Instance, moving_box, rows};
use crate::lens::Lens;
use crate::passes::{Passes, Use};
use crate::renderer::Settings;
use crate::scene::{ModelData, Wind};
use crate::view::{COLOR_FORMAT, Lighting, SceneView};
use crate::{Device, Image, ImageDesc, Result};

/// Matches `MAX_MIRRORS` in scene.glsl.
pub(crate) const MAX_MIRRORS: usize = 4;

/// Matches `Mirror` in scene.glsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct GpuMirror {
    pub matrix: Mat4,
    pub middle: Vec4,
    pub normal: Vec4,
    pub part: Vec4,
}

/// One mirror of a model.
#[derive(Clone, Debug)]
pub(crate) struct Glass {
    node: usize,
    /// In the space of the node.
    points: Vec<Vec3>,
    normal: Vec3,
}

/// Finds the mirrors of a model. A mesh may have several, which are not connected.
pub(crate) fn glasses(data: &ModelData) -> Vec<Glass> {
    let mut glasses = Vec::new();
    let meshes = data.meshes.iter();
    for mesh in meshes.filter(|mesh| data.materials[mesh.material].mirror) {
        let vertices = &data.vertices[mesh.first_vertex as usize..];
        // Triangles that share a place belong together.
        let mut pieces: Vec<Glass> = Vec::new();
        for triangle in data.indices[mesh.index_range()].as_chunks::<3>().0 {
            let corners = [0, 1, 2].map(|i| vertices[triangle[i] as usize]);
            let mut piece = Glass {
                node: mesh.node,
                points: corners.map(|corner| corner.position).to_vec(),
                normal: corners.iter().map(|corner| corner.normal).sum(),
            };
            pieces.retain(|other| {
                let near = |a: &Vec3| piece.points.iter().any(|b| a.distance_squared(*b) < 1e-8);
                let connected = other.points.iter().any(near);
                if connected {
                    piece.points.extend_from_slice(&other.points);
                    piece.normal += other.normal;
                }
                !connected
            });
            pieces.push(piece);
        }
        for mut piece in pieces {
            piece.normal = piece.normal.normalize_or_zero();
            piece
                .points
                .sort_by(|a, b| a.to_array().partial_cmp(&b.to_array()).expect("no NaN"));
            piece.points.dedup();
            if piece.normal != Vec3::ZERO {
                glasses.push(piece);
            }
        }
    }
    glasses
}

/// A mirror as the driver has adjusted it.
#[derive(Clone, Copy, Debug)]
struct Adjusted {
    middle: Vec3,
    radius: f32,
    normal: Vec3,
    /// 1 / the radius of the ball that the glass is a part of, or 0 if it is flat.
    bend: f32,
}

/// Things at this distance are in the right place in the picture. `mirror_light` in scene.frag has the same.
const FAR: f32 = 20.0;

impl Adjusted {
    /// `points` are those of the glass, and `width` is half of the car's.
    fn new(points: &[Vec3], driver: Vec3, width: f32) -> Self {
        let (low, high) = points
            .iter()
            .fold((Vec3::MAX, Vec3::MIN), |(low, high), point| {
                (low.min(*point), high.max(*point))
            });
        let middle = (low + high) / 2.0;
        let distances = points.iter().map(|point| point.distance(middle));
        let outside = middle.x.abs() > 0.5 * width;
        // Behind and a bit down, and those outside also a bit away from the car.
        let away = if outside {
            0.12 * middle.x.signum()
        } else {
            0.0
        };
        let shown = Vec3::new(away, -0.06, -1.0).normalize();
        Self {
            middle,
            radius: distances.fold(0.0, f32::max),
            normal: (shown - (middle - driver).normalize_or_zero()).normalize_or(-Vec3::Z),
            // Usual for cars in Europe.
            bend: if outside { 1.0 / 1.4 } else { 0.0 },
        }
    }

    fn normal_at(&self, point: Vec3) -> Vec3 {
        let along = point - self.middle;
        let flat = along - self.normal * along.dot(self.normal);
        (self.normal + flat * self.bend).normalize()
    }

    /// What the glass shows to an eye, if that is in front of it.
    fn window(&self, points: &[Vec3], eye: Vec3, real_normal: Vec3) -> Option<Lens> {
        let distance = (eye - self.middle).dot(self.normal);
        if distance < 0.05 || (eye - self.middle).dot(real_normal) < 0.02 {
            return None;
        }
        let behind = eye - self.normal * 2.0 * distance;
        let right = self.normal.cross(Vec3::Y).normalize_or(Vec3::X);
        // How far parts of the real glass and its frame may stand before the adjusted one.
        let tilt = self.normal.cross(real_normal).length();
        let mut lens = Lens {
            eye: behind,
            forward: self.normal,
            right,
            up: right.cross(self.normal),
            low: Vec2::MAX,
            high: Vec2::MIN,
            near: distance + self.radius * tilt + 0.02,
        };
        for point in points {
            let way = (*point - eye).normalize();
            let shown = *point + reflected(way, self.normal_at(*point)) * FAR - behind;
            let depth = shown.dot(self.normal);
            if depth < 0.1 {
                return None;
            }
            let at = Vec2::new(shown.dot(lens.right), shown.dot(lens.up)) / depth;
            lens.low = lens.low.min(at);
            lens.high = lens.high.max(at);
        }
        let margin = 0.02 * (lens.high - lens.low);
        lens.low -= margin;
        lens.high += margin;
        Some(lens)
    }
}

fn reflected(way: Vec3, normal: Vec3) -> Vec3 {
    way - 2.0 * way.dot(normal) * normal
}

struct Mirror {
    picture: Option<Image>,
    /// For how many frames the picture was not drawn.
    age: u32,
    /// What it was drawn with, and for which eye.
    shown: GpuMirror,
    eye: Vec3,
}

/// A mirror whose picture is drawn in this frame. The window is in the world.
struct Job {
    mirror: usize,
    lens: Lens,
    /// The part of the picture that is used, in both directions.
    part: f32,
}

#[derive(Default)]
pub(crate) struct Mirrors {
    per_frame: usize,
    /// Draws them all, one after the other.
    view: Option<SceneView>,
    mirrors: Vec<Mirror>,
    /// In the order of `mirrors`, for the shaders. Those without a picture have a radius of 0.
    shown: Vec<GpuMirror>,
    jobs: Vec<Job>,
    /// Where the driver's eye is in the car. Known as soon as a camera was there.
    driver: Option<Vec3>,
    /// The model of the last frame's car, and where it was.
    car: Option<(u32, Vec3)>,
    to_car: [Vec4; 3],
}

impl Mirrors {
    pub const SIZE: vk::Extent2D = vk::Extent2D {
        width: 640,
        height: 320,
    };
    pub const SETTINGS: Settings = Settings {
        leaf_size: 6.0,
        plant_size: 4000.0,
        ..SMALL_VIEW
    };

    /// The part of a picture that a mirror needs which is `size` pixels large on the screen. In a few steps, as a
    /// change can be seen.
    fn part(size: f32) -> f32 {
        let parts = [0.25, 0.5];
        let enough = parts
            .into_iter()
            .find(|part| part * Self::SIZE.height as f32 >= size);
        enough.unwrap_or(1.0)
    }

    pub fn new(per_frame: u32) -> Self {
        Self {
            per_frame: per_frame as usize,
            ..Default::default()
        }
    }

    pub fn has_view(&self) -> bool {
        self.view.is_some()
    }

    pub fn set_view(&mut self, view: SceneView) {
        self.view = Some(view);
    }

    /// Those that are drawn in this frame and have no picture yet.
    pub fn without_picture(&self) -> Vec<usize> {
        let jobs = self.jobs.iter().map(|job| job.mirror);
        jobs.filter(|i| self.mirrors[*i].picture.is_none())
            .collect()
    }

    pub fn add_picture(&mut self, device: &Arc<Device>, mirror: usize) -> Result<vk::ImageView> {
        let desc = ImageDesc {
            format: COLOR_FORMAT,
            extent: Self::SIZE,
            usage: vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::TRANSFER_DST,
            ..Default::default()
        };
        let picture = self.mirrors[mirror]
            .picture
            .insert(Image::new(device, &desc)?);
        Ok(picture.view)
    }

    /// For `Lighting`.
    pub fn pictures(&self) -> &[GpuMirror] {
        &self.shown
    }

    pub fn to_car(&self) -> [Vec4; 3] {
        self.to_car
    }

    /// Chooses which mirrors are drawn for a camera whose picture has so many rows.
    pub fn prepare(&mut self, lens: &Lens, height: u32, car: Option<&Instance>) {
        /// Smaller ones are not worth it. In pixels.
        const SMALLEST: f32 = 10.0;
        self.jobs.clear();
        self.shown.clear();
        let Some(car) = car.filter(|_| self.per_frame > 0) else {
            return;
        };
        let glasses = car.model.mirrors();
        let glasses = &glasses[..glasses.len().min(MAX_MIRRORS)];
        if glasses.is_empty() {
            return;
        }
        // Nothing of another car is of use, nor of the same one in another place.
        let now = (car.model.number(), car.root.w_axis.truncate());
        let same = |(model, place): (u32, Vec3)| model == now.0 && place.distance(now.1) < 20.0;
        if !self.car.replace(now).is_some_and(same) {
            self.driver = None;
            let mirrors = self.mirrors.iter_mut();
            mirrors.for_each(|mirror| mirror.shown = GpuMirror::default());
        }
        let to_car = car.root.inverse();
        self.to_car = rows(&to_car);
        let eye = to_car.transform_point3(lens.eye);
        // Pictures stay with their place in the list, also when another car comes.
        while self.mirrors.len() < glasses.len() {
            self.mirrors.push(Mirror {
                picture: None,
                age: 0,
                shown: GpuMirror::default(),
                eye,
            });
        }
        let nodes = car.model.to_world(&Mat4::IDENTITY, car.transforms);
        let Some((car_box, half_size)) = moving_box(car) else {
            return;
        };
        let box_middle = to_car.transform_point3(car_box.w_axis.truncate());
        let inside = ((eye - box_middle).abs() - half_size).max_element() < 0.0;
        // Small movements of the head do not adjust the mirrors.
        if inside && self.driver.is_none_or(|known| known.distance(eye) > 0.15) {
            self.driver = Some(eye);
            self.mirrors
                .iter_mut()
                .for_each(|mirror| mirror.shown = GpuMirror::default());
        }
        // Until we know better, about where people sit.
        let driver = self
            .driver
            .unwrap_or(box_middle + half_size * Vec3::new(0.4, 0.5, -0.15));

        let mut wanted = Vec::new();
        for (i, glass) in glasses.iter().enumerate() {
            let node = nodes[glass.node];
            let points: Vec<_> = glass
                .points
                .iter()
                .map(|p| node.transform_point3(*p))
                .collect();
            let normal = node.transform_vector3(glass.normal).normalize_or_zero();
            let adjusted = Adjusted::new(&points, driver, half_size.x);
            self.mirrors[i].age += 1;
            // Is it in the camera's picture?
            let middle = car.root.transform_point3(adjusted.middle) - lens.eye;
            let depth = middle.dot(lens.forward);
            let at = Vec2::new(middle.dot(lens.right), middle.dot(lens.up));
            let (low, high) = (lens.low * depth, lens.high * depth);
            let around = Vec2::splat(adjusted.radius * 1.5);
            let size = adjusted.radius / depth / lens.half().y * height as f32;
            if depth < 0.02
                || (at + around).cmplt(low).any()
                || (at - around).cmpgt(high).any()
                || size < SMALLEST
            {
                continue;
            }
            let Some(window) = adjusted.window(&points, eye, normal) else {
                continue;
            };
            let part = Self::part(size);
            let shown = GpuMirror {
                matrix: window.matrix(),
                middle: adjusted.middle.extend(adjusted.radius * 1.1),
                normal: adjusted.normal.extend(adjusted.bend),
                part: Vec4::splat(part),
            };
            wanted.push((i, window, shown, part));
        }
        // Those without a picture, or with that of another camera, must be drawn. Then come the oldest ones.
        let known = |mirror: &Mirror| mirror.shown.middle.w > 0.0 && mirror.eye.distance(eye) < 0.3;
        wanted.sort_by_key(|(i, ..)| (known(&self.mirrors[*i]), u32::MAX - self.mirrors[*i].age));
        let new = wanted
            .iter()
            .filter(|(i, ..)| !known(&self.mirrors[*i]))
            .count();
        for (mirror, window, shown, part) in wanted.into_iter().take(new.max(self.per_frame)) {
            self.mirrors[mirror].shown = shown;
            self.mirrors[mirror].age = 0;
            self.mirrors[mirror].eye = eye;
            let turned = |way: Vec3| car.root.transform_vector3(way).normalize();
            let lens = Lens {
                eye: car.root.transform_point3(window.eye),
                forward: turned(window.forward),
                right: turned(window.right),
                up: turned(window.up),
                ..window
            };
            self.jobs.push(Job { mirror, lens, part });
        }
        self.shown = self.mirrors.iter().map(|mirror| mirror.shown).collect();
    }

    pub fn record(
        &mut self,
        passes: &mut Passes,
        lighting: &Lighting,
        wind: &Wind,
        instances: &[Instance],
    ) -> Result<()> {
        let Some(view) = self.view.as_mut().filter(|_| !self.jobs.is_empty()) else {
            return Ok(());
        };
        // Mirrors in mirrors are like any other surface.
        let lighting = Lighting {
            mirrors: &[],
            ..*lighting
        };
        passes.group("mirrors", |passes| {
            for Job { mirror, lens, part } in &self.jobs {
                view.set_area(vk::Extent2D {
                    width: (Self::SIZE.width as f32 * part) as u32,
                    height: (Self::SIZE.height as f32 * part) as u32,
                });
                view.upload(passes, lens, &lighting, wind, instances)?;
                view.draw(passes, &lighting);
                let picture = self.mirrors[*mirror].picture.as_ref().expect("made before");
                view.copy_light(passes, picture);
                passes.barrier(&[Use::Fragment(picture)]);
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mirror at the car's left, that points anywhere backwards.
    fn points() -> Vec<Vec3> {
        let corners = [(-1., -1.), (-1., 1.), (1., -1.), (1., 1.)];
        corners
            .map(|(x, y)| Vec3::new(0.85 + x * 0.09, 1.05 + y * 0.06, 0.13 - x * 0.02))
            .to_vec()
    }

    const DRIVER: Vec3 = Vec3::new(0.33, 1.12, -0.25);

    #[test]
    fn drivers_see_what_is_behind() {
        let mirror = Adjusted::new(&points(), DRIVER, 0.8);
        let way = reflected((mirror.middle - DRIVER).normalize(), mirror.normal);
        assert!(way.z < -0.98 && way.x > 0.05 && way.y < 0.0, "{way}");
        let window = mirror.window(&points(), DRIVER, -Vec3::Z).unwrap();
        // The eye looks through the mirror from its other side.
        assert!(window.eye.z > 0.3, "{}", window.eye);
        let at = window
            .matrix()
            .project_point3(mirror.middle + way * FAR)
            .truncate();
        assert!(at.length() < 0.2, "{at}");
        // Nobody sees it from ahead of the car.
        assert!(
            mirror
                .window(&points(), Vec3::new(0.8, 1.0, 3.0), -Vec3::Z)
                .is_none()
        );
    }

    #[test]
    fn bent_mirrors_show_more() {
        let bent = Adjusted::new(&points(), DRIVER, 0.8);
        let flat = Adjusted { bend: 0.0, ..bent };
        let width = |mirror: Adjusted| {
            let window = mirror.window(&points(), DRIVER, -Vec3::Z).unwrap();
            window.half().x
        };
        assert!(
            width(bent) > 1.5 * width(flat),
            "{} {}",
            width(bent),
            width(flat)
        );
    }
}
