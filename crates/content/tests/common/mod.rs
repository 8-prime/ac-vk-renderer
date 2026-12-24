use std::path::PathBuf;

/// The AC install's files, or `None` after a message if they are not here.
pub fn assets() -> Option<PathBuf> {
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/ac"));
    if root.join("content").is_dir() {
        return Some(root);
    }
    eprintln!("skipped: assets/ac is empty");
    None
}
