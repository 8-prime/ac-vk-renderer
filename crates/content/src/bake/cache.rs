//! Keeps results in files, so that they are only computed once.

use std::env;
use std::path::PathBuf;

use acvk_renderer::LightVolume;
use acvk_renderer::volume::{Patch, RAYS};
use glam::{UVec3, Vec3};

use super::Digest;

const MAGIC: [u8; 8] = *b"acvkbake";

/// `$ACVK_CACHE`, or the user's directory for such files.
fn directory() -> Option<PathBuf> {
    let variable = |name: &str| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    variable("ACVK_CACHE").or_else(|| {
        let user = variable("LOCALAPPDATA")
            .or_else(|| variable("XDG_CACHE_HOME"))
            .or_else(|| Some(variable("HOME")?.join(".cache")))?;
        Some(user.join("ac-vk"))
    })
}

fn path(name: &str) -> Option<PathBuf> {
    // The names of tracks and cars are those of directories, so they can be names of files.
    Some(directory()?.join(name).with_extension("light"))
}

/// The content of a file, if it was made from the same things.
pub fn load(name: &str, digest: &Digest) -> Option<Vec<u8>> {
    let data = std::fs::read(path(name)?).ok()?;
    let rest = data.strip_prefix(&MAGIC)?;
    let rest = rest.strip_prefix(&digest.0.to_le_bytes())?;
    let content = rest.strip_prefix(&checksum(rest.get(8..)?).to_le_bytes())?;
    Some(content.to_vec())
}

fn checksum(data: &[u8]) -> u64 {
    let mut digest = Digest::new();
    let (words, rest) = data.as_chunks::<4>();
    words
        .iter()
        .for_each(|w| digest.add(u32::from_le_bytes(*w)));
    rest.iter().for_each(|b| digest.add(u32::from(*b)));
    digest.0
}

/// Failing to write only costs time, so the reason is just a remark. Returns where the file is.
pub fn store(name: &str, digest: &Digest, content: &[u8]) -> Result<PathBuf, String> {
    let path = path(name).ok_or("no directory for the cache")?;
    let write = || -> std::io::Result<()> {
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        // Under another name first, as another program may be reading or writing the file.
        let new = path.with_extension(format!("{}.new", std::process::id()));
        let header = [digest.0.to_le_bytes(), checksum(content).to_le_bytes()];
        std::fs::write(&new, [&MAGIC, header.as_flattened(), content].concat())?;
        std::fs::rename(&new, &path)
    };
    write().map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// Everything as numbers of 4 bytes, each list after its length.
pub fn to_bytes(volume: &LightVolume) -> Vec<u8> {
    let mut numbers: Vec<u32> = Vec::new();
    numbers.extend(volume.corner.to_array().map(f32::to_bits));
    numbers.extend(volume.cells.to_array());
    let mut list = |values: &mut dyn Iterator<Item = u32>| {
        let at = numbers.len();
        numbers.push(0);
        numbers.extend(values);
        numbers[at] = (numbers.len() - at - 1) as u32;
    };
    list(&mut volume.bricks.iter().copied());
    list(&mut volume.open.iter().map(|open| u32::from_le_bytes(*open)));
    list(&mut volume.points.iter().copied());
    list(&mut volume.rays.as_flattened().iter().copied());
    list(&mut volume.faded.iter().map(|x| x.to_bits()));
    list(&mut volume.patches.iter().flat_map(|patch| {
        let [a, b, c] = patch.normal.to_array().map(f32::to_bits);
        let [d, e, f] = patch.color.to_array().map(f32::to_bits);
        [a, b, c, d, e, f, patch.sun[0], patch.sun[1], patch.point]
    }));
    numbers.into_iter().flat_map(u32::to_le_bytes).collect()
}

pub fn from_bytes(data: &[u8]) -> Option<LightVolume> {
    let mut words = data.as_chunks::<4>().0;
    let mut take = |count: usize| -> Option<Vec<u32>> {
        let (taken, rest) = words.split_at_checked(count)?;
        words = rest;
        Some(taken.iter().map(|w| u32::from_le_bytes(*w)).collect())
    };
    let corner = take(3)?;
    let cells = take(3)?;
    let mut list = || {
        let count = take(1)?[0];
        take(count as usize)
    };
    let vector = |bits: &[u32]| Vec3::from_slice(&[0, 1, 2].map(|i| f32::from_bits(bits[i])));
    let volume = LightVolume {
        corner: vector(&corner),
        cells: UVec3::from_slice(&cells),
        bricks: list()?,
        open: list()?.into_iter().map(u32::to_le_bytes).collect(),
        points: list()?,
        rays: list()?.as_chunks::<RAYS>().0.to_vec(),
        faded: list()?.into_iter().map(f32::from_bits).collect(),
        patches: list()?
            .as_chunks::<9>()
            .0
            .iter()
            .map(|p| Patch {
                normal: vector(&p[..3]),
                color: vector(&p[3..6]),
                sun: [p[6], p[7]],
                point: p[8],
            })
            .collect(),
    };
    volume.check().ok()?;
    Some(volume)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volumes_survive_and_broken_files_do_not() {
        let volume = LightVolume {
            corner: Vec3::new(1.0, -2.0, 3.5),
            cells: UVec3::new(2, 1, 1),
            bricks: vec![LightVolume::NONE, 0],
            open: vec![[1, 2, 3, 4]; LightVolume::OPEN_POINTS],
            points: vec![1; LightVolume::LIGHT_POINTS],
            rays: vec![[LightVolume::SKY; RAYS], [0; RAYS]],
            faded: vec![1.0, 0.25],
            patches: vec![Patch {
                normal: Vec3::Y,
                color: Vec3::splat(0.5),
                sun: [7, 8],
                point: 1,
            }],
        };
        let bytes = to_bytes(&volume);
        assert_eq!(from_bytes(&bytes), Some(volume));
        for length in (0..bytes.len()).step_by(41) {
            assert_eq!(from_bytes(&bytes[..length]), None);
        }
        let mut wrong = bytes.clone();
        *wrong.last_mut().unwrap() = 1;
        assert_eq!(from_bytes(&wrong), None);
    }
}
