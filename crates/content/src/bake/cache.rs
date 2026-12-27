//! Keeps results in files, so that they are only computed once.

use std::env;
use std::io::Write;
use std::path::PathBuf;

use acvk_renderer::LightVolume;
use acvk_renderer::volume::{Column, Grid, Patch, RAYS};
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
    Some(directory()?.join(format!("{name}.light")))
}

/// The content of a file, if it was made from the same things.
pub fn load(name: &str, digest: &Digest) -> Option<Vec<u8>> {
    let mut data = std::fs::read(path(name)?).ok()?;
    let rest = data.strip_prefix(&MAGIC)?;
    let rest = rest.strip_prefix(&digest.0.to_le_bytes())?;
    let content = rest.strip_prefix(&checksum(rest.get(8..)?).to_le_bytes())?;
    // Not copied, as it may be a gigabyte.
    let header = data.len() - content.len();
    data.drain(..header);
    Some(data)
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
        let mut file = std::fs::File::create(&new)?;
        for part in [&MAGIC, header.as_flattened(), content] {
            file.write_all(part)?;
        }
        drop(file);
        std::fs::rename(&new, &path)
    };
    write().map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

/// Everything as numbers of 4 bytes, each list after its length.
pub fn to_bytes(volume: &LightVolume) -> Vec<u8> {
    let mut bytes: Vec<u8> = Vec::new();
    let mut add = |value: u32| bytes.extend(value.to_le_bytes());
    let corner = volume.corner.to_array().map(f32::to_bits);
    corner.into_iter().for_each(&mut add);
    volume.grid.cells.to_array().into_iter().for_each(&mut add);
    let mut list = |values: &mut dyn Iterator<Item = u32>| {
        let at = bytes.len();
        bytes.extend([0; 4]);
        values.for_each(|value| bytes.extend(value.to_le_bytes()));
        let count = (bytes.len() - at) / 4 - 1;
        bytes[at..at + 4].copy_from_slice(&(count as u32).to_le_bytes());
    };
    list(&mut volume.grid.columns.iter().flat_map(|column| {
        [
            column.first,
            u32::from(column.low) | u32::from(column.count) << 16,
        ]
    }));
    list(&mut volume.open.iter().map(|open| u32::from_le_bytes(*open)));
    list(&mut volume.points.iter().copied());
    list(&mut volume.rays.as_flattened().iter().copied());
    list(&mut volume.faded.iter().map(|x| x.to_bits()));
    list(&mut volume.patches.iter().flat_map(|patch| {
        let [a, b, c] = patch.normal.to_array().map(f32::to_bits);
        let [d, e, f] = patch.color.to_array().map(f32::to_bits);
        [a, b, c, d, e, f, patch.sun[0], patch.sun[1], patch.point]
    }));
    bytes
}

pub fn from_bytes(data: &[u8]) -> Option<LightVolume> {
    type Word = [u8; 4];
    let mut words = data.as_chunks::<4>().0;
    let mut take = |count: usize| -> Option<&[Word]> {
        let (taken, rest) = words.split_at_checked(count)?;
        words = rest;
        Some(taken)
    };
    let number = |word: &Word| u32::from_le_bytes(*word);
    let vector =
        |words: &[Word]| Vec3::from_slice(&[0, 1, 2].map(|i| f32::from_le_bytes(words[i])));
    let corner = vector(take(3)?);
    let cells = take(3)?;
    let cells = UVec3::from_slice(&[0, 1, 2].map(|i| number(&cells[i])));
    // Nothing is copied twice, as there may be hundreds of megabytes.
    let mut list = || {
        let count = number(&take(1)?[0]);
        take(count as usize)
    };
    let volume = LightVolume {
        corner,
        grid: Grid {
            cells,
            columns: (list()?.as_chunks::<2>().0.iter())
                .map(|[first, rows]| Column {
                    first: number(first),
                    low: number(rows) as u16,
                    count: (number(rows) >> 16) as u16,
                })
                .collect(),
        },
        open: list()?.to_vec(),
        points: list()?.iter().map(number).collect(),
        rays: (list()?.as_chunks::<RAYS>().0.iter())
            .map(|rays| rays.map(u32::from_le_bytes))
            .collect(),
        faded: list()?.iter().map(|x| f32::from_le_bytes(*x)).collect(),
        patches: (list()?.as_chunks::<9>().0.iter())
            .map(|p| Patch {
                normal: vector(&p[..3]),
                color: vector(&p[3..6]),
                sun: [number(&p[6]), number(&p[7])],
                point: number(&p[8]),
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
            grid: Grid::new(UVec3::new(2, 1, 1), [UVec3::X]),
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
