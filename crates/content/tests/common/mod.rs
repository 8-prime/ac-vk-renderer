use glam::Vec3;
use std::path::PathBuf;

#[allow(dead_code, reason = "each test uses some of these")]
/// The AC install's files, or `None` after a message if they are not here.
pub fn assets() -> Option<PathBuf> {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/ac"));
    if root.join("content").is_dir() {
        return Some(root);
    }
    eprintln!("skipped: assets/ac is empty");
    None
}

/// Writes KN5 data. Independent of the loader's own types.
#[derive(Default)]
pub struct Writer(pub Vec<u8>);

#[allow(dead_code, reason = "each test uses some of these")]
impl Writer {
    pub fn u32(&mut self, value: u32) -> &mut Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    pub fn bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend(bytes);
        self
    }
    pub fn text(&mut self, text: &str) -> &mut Self {
        self.u32(text.len() as u32).bytes(text.as_bytes())
    }
    pub fn floats(&mut self, floats: &[f32]) -> &mut Self {
        for float in floats {
            self.bytes(&float.to_le_bytes());
        }
        self
    }
    pub fn node(&mut self, class: u32, name: &str, children: u32) -> &mut Self {
        self.u32(class).text(name).u32(children).bytes(&[1])
    }
    /// A translation: the last row, as for row vectors.
    pub fn matrix(&mut self, by: Vec3) -> &mut Self {
        self.floats(&[
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., by.x, by.y, by.z, 1.,
        ])
    }
}
