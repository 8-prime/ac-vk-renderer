//! What the app draws. Everything depends only on the frame number and the client size.
//!
//! Scene colours are given as displayed. The scene target holds their squares, and the
//! post-processing pass takes the square root, so a scene that skips that pass looks wrong.

use glam::camera::rh::{proj, view};
use glam::{Mat4, Vec3};

/// Displayed sky colour.
pub const SKY: [f32; 3] = [0.5, 0.7, 0.9];

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SceneVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// Per-object shader constants. Matches `Object` in `shaders.hlsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Object {
    pub model_view_projection: Mat4,
    /// Linear colour.
    pub color: [f32; 4],
    /// Model space offset per instance.
    pub instance_step: [f32; 4],
}

pub const PYLON_COUNT: u32 = 5;

pub struct Scene {
    /// Objects drawn one by one, in this order. All use the cube mesh.
    pub objects: Vec<Object>,
    /// `PYLON_COUNT` instances of the cube mesh.
    pub pylons: Object,
}

pub fn view_projection(size: (u32, u32)) -> Mat4 {
    let aspect = size.0 as f32 / size.1 as f32;
    proj::directx::perspective(50f32.to_radians(), aspect, 0.1, 100.0)
        * view::look_at_mat4(Vec3::new(0.0, 3.0, 8.0), Vec3::Y, Vec3::Y)
}

pub fn scene(frame: u32, size: (u32, u32)) -> Scene {
    let camera = view_projection(size);
    let object = |center: Vec3, half: Vec3, color: [f32; 3], step: f32| Object {
        model_view_projection: camera * Mat4::from_translation(center) * Mat4::from_scale(half),
        color: [
            color[0] * color[0],
            color[1] * color[1],
            color[2] * color[2],
            1.0,
        ],
        instance_step: [step, 0.0, 0.0, 0.0],
    };
    // The moving cube goes from left to right and starts again after 120 frames.
    let x = -3.0 + (frame % 120) as f32 * 0.05;
    Scene {
        objects: vec![
            // The red cube is in front of the blue one but drawn first, so that a missing
            // depth test shows.
            object(Vec3::new(-1.2, 1.0, 1.0), Vec3::ONE, [0.9, 0.2, 0.2], 0.0),
            object(Vec3::new(0.6, 1.0, -1.5), Vec3::ONE, [0.2, 0.3, 0.9], 0.0),
            object(
                Vec3::new(x, 0.3, 3.0),
                Vec3::splat(0.3),
                [0.9, 0.8, 0.1],
                0.0,
            ),
            // Ground: a flat box with its top at y = 0.
            object(
                Vec3::new(0.0, -0.1, 0.0),
                Vec3::new(20.0, 0.1, 20.0),
                [0.3, 0.5, 0.3],
                0.0,
            ),
        ],
        pylons: object(
            Vec3::new(-6.0, 1.5, -6.0),
            Vec3::new(0.2, 1.5, 0.2),
            [0.9, 0.9, 0.9],
            // In half extents: 3 units apart.
            15.0,
        ),
    }
}

/// A cube from -1 to 1 with flat normals and counter-clockwise front faces.
pub fn cube() -> (Vec<SceneVertex>, Vec<u16>) {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    for normal in [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
    ] {
        let u = if normal.y == 0.0 { Vec3::Y } else { Vec3::X };
        let v = normal.cross(u);
        let base = vertices.len() as u16;
        for corner in [-u - v, u - v, u + v, -u + v] {
            vertices.push(SceneVertex {
                position: (normal + corner).to_array(),
                normal: normal.to_array(),
            });
        }
        indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
    }
    (vertices, indices)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UiVertex {
    /// In pixels from the top left.
    pub position: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

pub struct Ui {
    /// Plain rectangles, two triangles each.
    pub shapes: Vec<UiVertex>,
    /// Rectangles textured with the digit font.
    pub text: Vec<UiVertex>,
}

/// Bits in the frame counter, lowest bit on the right.
pub const COUNTER_BITS: u32 = 16;
pub const COUNTER_CELL: f32 = 12.0;

pub fn ui(frame: u32, size: (u32, u32)) -> Ui {
    let (width, height) = (size.0 as f32, size.1 as f32);
    let full = [0.0, 0.0, 1.0, 1.0];
    let mut shapes = Vec::new();
    // Opaque marker, top left.
    quad(
        &mut shapes,
        [20.0, 20.0, 160.0, 40.0],
        full,
        [0.9, 0.1, 0.5, 1.0],
    );
    // Translucent banner, top centre.
    quad(
        &mut shapes,
        [width / 2.0 - 100.0, 20.0, 200.0, 60.0],
        full,
        [1.0, 1.0, 1.0, 0.25],
    );
    // Translucent instrument panel with an opaque bar, bottom left.
    quad(
        &mut shapes,
        [20.0, height - 140.0, 300.0, 120.0],
        full,
        [0.0, 0.0, 0.0, 0.5],
    );
    quad(
        &mut shapes,
        [40.0, height - 60.0, 200.0, 20.0],
        full,
        [1.0, 0.6, 0.0, 1.0],
    );
    // Opaque binary frame counter, top right.
    for bit in 0..COUNTER_BITS {
        let x = width - 20.0 - (bit + 1) as f32 * COUNTER_CELL;
        let value = ((frame >> bit) & 1) as f32;
        quad(
            &mut shapes,
            [x, 20.0, COUNTER_CELL, COUNTER_CELL],
            full,
            [value, value, value, 1.0],
        );
    }
    // The frame number in digits, on the panel.
    let mut text = Vec::new();
    for place in 0..3 {
        let digit = (frame / 10u32.pow(2 - place) % 10) as f32;
        quad(
            &mut text,
            [40.0 + place as f32 * 32.0, height - 124.0, 24.0, 40.0],
            [digit / 10.0, 0.0, (digit + 0.75) / 10.0, 1.0],
            [1.0, 1.0, 1.0, 1.0],
        );
    }
    Ui { shapes, text }
}

/// `rect` is x, y, width, height; `uv` is left, top, right, bottom.
fn quad(out: &mut Vec<UiVertex>, rect: [f32; 4], uv: [f32; 4], color: [f32; 4]) {
    let [x, y, w, h] = rect;
    let vertex = |cx: f32, cy: f32| UiVertex {
        position: [x + cx * w, y + cy * h],
        uv: [uv[0] + cx * (uv[2] - uv[0]), uv[1] + cy * (uv[3] - uv[1])],
        color,
    };
    let (a, b, c, d) = (
        vertex(0.0, 0.0),
        vertex(1.0, 0.0),
        vertex(1.0, 1.0),
        vertex(0.0, 1.0),
    );
    out.extend([a, b, c, a, c, d]);
}

pub const FONT_WIDTH: usize = 40;
pub const FONT_HEIGHT: usize = 5;

/// RGBA texels of the digits 0-9: 3x5 pixels each, in cells 4 pixels wide.
pub fn font() -> Vec<u8> {
    const ROWS: [&str; FONT_HEIGHT] = [
        "### .#. ### ### #.# ### ### ### ### ### ",
        "#.# ##. ..# ..# #.# #.. #.. ..# #.# #.# ",
        "#.# .#. ### ### ### ### ### ..# ### ### ",
        "#.# .#. #.. ..# ..# ..# #.# ..# #.# ..# ",
        "### ### ### ### ..# ### ### ..# ### ### ",
    ];
    ROWS.iter()
        .flat_map(|row| row.bytes())
        .flat_map(|c| [255, 255, 255, if c == b'#' { 255 } else { 0 }])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cube_faces_point_outwards() {
        let (vertices, indices) = cube();
        assert_eq!((vertices.len(), indices.len()), (24, 36));
        for triangle in indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| vertices[triangle[i] as usize]);
            let [pa, pb, pc] = [a, b, c].map(|v| Vec3::from(v.position));
            let winding = (pb - pa).cross(pc - pa).normalize();
            assert!(winding.dot(Vec3::from(a.normal)) > 0.99);
            assert!(pa.dot(Vec3::from(a.normal)) > 0.99);
        }
    }

    #[test]
    fn font_has_the_declared_size() {
        assert_eq!(font().len(), FONT_WIDTH * FONT_HEIGHT * 4);
    }

    #[test]
    fn counter_encodes_the_frame() {
        let counter = |frame| {
            let shapes = ui(frame, (1280, 720)).shapes;
            let cells = &shapes[shapes.len() - 6 * COUNTER_BITS as usize..];
            cells
                .chunks(6)
                .enumerate()
                .map(|(bit, cell)| (cell[0].color[0] as u32) << bit)
                .sum::<u32>()
        };
        assert_eq!(counter(0), 0);
        assert_eq!(counter(0xa5c3), 0xa5c3);
    }
}
