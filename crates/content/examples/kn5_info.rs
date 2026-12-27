//! Lists what is in KN5 files.

use acvk_content::kn5::{Kind, Kn5};
use acvk_content::plants::texture_hash;
use std::collections::BTreeMap;

fn main() -> acvk_content::Result<()> {
    let details = std::env::args().any(|a| a == "--details");
    for path in std::env::args().skip(1).filter(|a| a != "--details") {
        let data = std::fs::read(&path)?;
        let kn5 = Kn5::parse(&data)?;
        let (mut nodes, mut meshes, mut triangles, mut skinned) = (0, 0, 0, 0);
        let mut shaders: BTreeMap<&str, [usize; 3]> = BTreeMap::new();
        for material in &kn5.materials {
            shaders.entry(&material.shader).or_default()[0] += 1;
        }
        kn5.root.visit(&mut |node| {
            nodes += 1;
            if let Kind::Mesh(mesh) = &node.kind {
                meshes += 1;
                skinned += usize::from(!mesh.bones.is_empty());
                triangles += mesh.indices.len() / 3;
                let uses = shaders
                    .get_mut(&*kn5.materials[mesh.material].shader)
                    .expect("known shader");
                uses[1] += 1;
                uses[2] += mesh.indices.len() / 3;
            }
        });
        println!(
            "{path}: version {}, {} textures, {} materials, {nodes} nodes, {meshes} meshes \
             ({skinned} skinned), {triangles} triangles",
            kn5.version,
            kn5.textures.len(),
            kn5.materials.len(),
        );
        for (shader, [materials, meshes, triangles]) in &shaders {
            println!("  {shader}: {materials} materials, {meshes} meshes, {triangles} triangles");
        }
        if details {
            for texture in &kn5.textures {
                let size = |at| {
                    texture
                        .data
                        .get(at..at + 4)
                        .map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
                };
                let fourcc = texture.data.get(84..88).map(String::from_utf8_lossy);
                println!(
                    "  texture {texture:?} {:?}x{:?} mips {:?} {fourcc:?} bits {:?} dxgi {:?}",
                    size(16),
                    size(12),
                    size(28),
                    size(88),
                    size(128)
                );
            }
            for m in &kn5.materials {
                println!(
                    "  material {} {} {:?} test {} depth {}",
                    m.name, m.shader, m.blend, m.alpha_test, m.depth_mode
                );
                for p in &m.properties {
                    println!(
                        "    {} = {} {:?} {:?} {:?}",
                        p.name, p.scalar, p.vec2, p.vec3, p.vec4
                    );
                }
                for s in &m.samplers {
                    let texture = kn5.textures.iter();
                    let mut texture = texture.filter(|t| t.name.eq_ignore_ascii_case(&s.texture));
                    // As in tracks/pictures.ini.
                    let hash = texture.next().map_or(0, |t| texture_hash(t.data));
                    println!("    {} [{}] {} {hash:016x}", s.name, s.slot, s.texture);
                }
            }
            print_node(&kn5.root, 1);
        }
    }
    Ok(())
}

fn print_node(node: &acvk_content::kn5::Node, depth: usize) {
    print!("{:depth$}{} active {}", "", node.name, node.active);
    match &node.kind {
        Kind::Transform(m) => {
            let (s, r, t) = m.to_scale_rotation_translation();
            println!(" scale {s} rotation {r} translation {t}");
        }
        Kind::Mesh(m) => println!(
            " mesh {} vertices, {} triangles, material {}, visible {} renderable {} transparent {} shadows {} layer {} lod {}..{} bones {}",
            m.vertices.len(),
            m.indices.len() / 3,
            m.material,
            m.visible,
            m.renderable,
            m.transparent,
            m.cast_shadows,
            m.layer,
            m.lod_in,
            m.lod_out,
            m.bones.len()
        ),
    }
    for child in &node.children {
        print_node(child, depth + 1);
    }
}
