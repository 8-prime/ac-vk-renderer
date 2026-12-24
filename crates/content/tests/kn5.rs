//! The loader on a synthetic file, on broken versions of it, and on the real files.

mod common;

use std::path::{Path, PathBuf};

use acvk_content::kn5::{Blend, Kind, Kn5};
use glam::{Mat4, Vec3};

/// Writes KN5 data. Independent of the loader's own types.
#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn u32(&mut self, value: u32) -> &mut Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend(bytes);
        self
    }
    fn text(&mut self, text: &str) -> &mut Self {
        self.u32(text.len() as u32).bytes(text.as_bytes())
    }
    fn floats(&mut self, floats: &[f32]) -> &mut Self {
        for float in floats {
            self.bytes(&float.to_le_bytes());
        }
        self
    }
    fn node(&mut self, class: u32, name: &str, children: u32) -> &mut Self {
        self.u32(class).text(name).u32(children).bytes(&[1])
    }
    /// Translation by (1, 2, 3): the last row, as for row vectors.
    fn matrix(&mut self) -> &mut Self {
        self.floats(&[
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 1., 2., 3., 1.,
        ])
    }
}

/// One texture, one material, and a root with a mesh and a skinned mesh.
fn sample(version: u32) -> Vec<u8> {
    let mut w = Writer::default();
    w.bytes(b"sc6969").u32(version);
    if version >= 6 {
        w.u32(0);
    }
    // The second texture slot is unused, and has no more data.
    w.u32(2);
    w.u32(1).text("a.dds").u32(3).bytes(&[7, 8, 9]);
    w.u32(0);
    w.u32(1)
        .text("paint")
        .text("ksPerPixel")
        .bytes(&[1, 1])
        .u32(1);
    w.u32(1).text("ksDiffuse").floats(&[0.5]);
    w.floats(&[1., 2.])
        .floats(&[3., 4., 5.])
        .floats(&[6., 7., 8., 9.]);
    w.u32(1).text("txDiffuse").u32(4).text("a.dds");

    w.node(1, "root", 2).matrix();
    for skinned in [false, true] {
        w.node(
            2 + u32::from(skinned),
            if skinned { "skin" } else { "mesh" },
            0,
        );
        w.bytes(&[1, 1, 0]);
        if skinned {
            w.u32(1).text("bone").matrix();
        }
        w.u32(3);
        for i in 0..3 {
            let i = i as f32;
            w.floats(&[i, 1., 2., 0., 1., 0., 0.25, 0.75, 1., 0., 0.]);
            if skinned {
                w.floats(&[1., 0., 0., 0., 0., 0., 0., 0.]);
            }
        }
        w.u32(3).bytes(&[0, 0, 1, 0, 2, 0]);
        w.u32(0).u32(5).floats(&[10., 20.]);
        if !skinned {
            w.floats(&[1., 1., 2., 1.]).bytes(&[1]);
        }
    }
    w.0
}

#[test]
fn reads_every_part() {
    for version in [5, 6] {
        let data = sample(version);
        let kn5 = Kn5::parse(&data).unwrap();
        assert_eq!(kn5.version, version);
        assert_eq!(kn5.textures.len(), 1);
        assert_eq!(kn5.textures[0].name, "a.dds");
        assert_eq!(kn5.textures[0].data, [7, 8, 9]);

        let material = &kn5.materials[0];
        assert_eq!(
            (&*material.name, &*material.shader),
            ("paint", "ksPerPixel")
        );
        assert_eq!(material.blend, Blend::Alpha);
        assert!(material.alpha_test);
        assert_eq!(material.depth_mode, 1);
        let property = material.property("ksDiffuse").unwrap();
        assert_eq!(property.scalar, 0.5);
        assert_eq!(property.vec4, [6., 7., 8., 9.]);
        assert_eq!(material.texture("txDiffuse"), Some("a.dds"));
        assert_eq!(material.texture("txNormal"), None);

        let Kind::Transform(matrix) = kn5.root.kind else {
            panic!("the root is a transform");
        };
        assert_eq!(matrix, Mat4::from_translation(Vec3::new(1., 2., 3.)));
        for (name, bones) in [("mesh", 0), ("skin", 1)] {
            let Kind::Mesh(mesh) = &kn5.root.find(name).unwrap().kind else {
                panic!("{name} is a mesh");
            };
            assert_eq!(mesh.bones.len(), bones);
            assert_eq!(mesh.indices, [0, 1, 2]);
            assert_eq!(mesh.vertices[2].position, [2., 1., 2.].into());
            assert_eq!(mesh.vertices[2].uv, [0.25, 0.75].into());
            assert_eq!((mesh.layer, mesh.lod_in, mesh.lod_out), (5, 10., 20.));
            assert!(mesh.renderable && mesh.visible && !mesh.transparent);
        }
    }
}

#[test]
fn every_truncation_is_an_error() {
    let data = sample(6);
    for length in 0..data.len() {
        assert!(Kn5::parse(&data[..length]).is_err(), "{length} bytes");
    }
    let mut longer = data.clone();
    longer.push(0);
    assert!(Kn5::parse(&longer).is_err());
}

/// Overwrites each place with values that make bad lengths, indices and enums. Some changes give
/// a valid file. None may panic, and a reference that is out of range must not get through.
fn corrupt(original: &[u8], places: impl Iterator<Item = usize>) {
    let mut data = original.to_vec();
    for at in places {
        for value in [0, 1, 0x7f, 0x80, 0xff] {
            for width in [1, 4] {
                let range = at..(at + width).min(data.len());
                data[range.clone()].fill(value);
                if let Ok(kn5) = Kn5::parse(&data) {
                    check(&kn5);
                }
                data[range.clone()].copy_from_slice(&original[range]);
            }
        }
    }
}

fn check(kn5: &Kn5) {
    kn5.root.visit(&mut |node| {
        if let Kind::Mesh(mesh) = &node.kind {
            assert!(mesh.material < kn5.materials.len());
            assert!(mesh.indices.len().is_multiple_of(3));
            let highest = mesh.indices.iter().max().copied();
            assert!(highest.is_none_or(|i| usize::from(i) < mesh.vertices.len()));
        }
    });
}

#[test]
fn corrupt_bytes_do_not_panic() {
    let data = sample(6);
    corrupt(&data, 0..data.len());
}

#[test]
fn endless_nesting_is_an_error() {
    let mut w = Writer::default();
    w.bytes(b"sc6969").u32(5).u32(0).u32(0);
    for _ in 0..100_000 {
        w.node(1, "", 1).matrix();
    }
    w.node(1, "", 0).matrix();
    let error = Kn5::parse(&w.0).unwrap_err();
    assert!(error.message.contains("nested"), "{error}");
}

fn kn5_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            kn5_files(&path, found);
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("kn5"))
        {
            found.push(path);
        }
    }
}

#[test]
fn reads_all_asset_files() {
    let Some(assets) = common::assets() else {
        return;
    };
    let mut files = Vec::new();
    kn5_files(&assets, &mut files);
    assert!(!files.is_empty());
    for path in files {
        let data = std::fs::read(&path).unwrap();
        // This also proves that the whole file was understood: a rest is an error.
        let kn5 = Kn5::parse(&data).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        check(&kn5);
        let (mut meshes, mut outward, mut inward) = (0, 0, 0);
        kn5.root.visit(&mut |node| {
            let Kind::Mesh(mesh) = &node.kind else { return };
            meshes += 1;
            for corners in mesh.indices.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[usize::from(corners[i])]);
                assert!([a, b, c].iter().all(|v| v.position.is_finite()));
                let face = (b.position - a.position).cross(c.position - a.position);
                match face.dot(a.normal + b.normal + c.normal) {
                    side if side > 0. => outward += 1,
                    side if side < 0. => inward += 1,
                    _ => {}
                }
            }
        });
        assert!(meshes > 0);
        // Vertex layout and winding are right: only two-sided grass and trees have faces against
        // their normals.
        assert!(
            outward > 3 * inward,
            "{}: {outward}, {inward}",
            path.display()
        );

        // Cut and damage the file at places spread over it. Fewer for large files.
        let places = if data.len() < 1_000_000 { 200 } else { 7 };
        for i in 0..places {
            assert!(Kn5::parse(&data[..data.len() / places * i]).is_err());
        }
        if data.len() < 1_000_000 {
            corrupt(&data, (0..places).map(|i| data.len() / places * i + i % 4));
        }
    }
}
