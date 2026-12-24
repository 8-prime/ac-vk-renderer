//! AC's INI files: sections, `KEY=VALUE`, and comments after `;` or `//`.

use glam::Vec3;

#[derive(Debug, PartialEq, Eq)]
pub struct Section<'a> {
    pub name: &'a str,
    entries: Vec<(&'a str, &'a str)>,
}

pub fn parse(text: &str) -> Vec<Section<'_>> {
    let mut sections: Vec<Section> = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.split(';').next().unwrap_or_default();
        let line = line.split("//").next().unwrap_or_default().trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push(Section {
                name: name.trim(),
                entries: Vec::new(),
            });
        } else if let (Some((key, value)), Some(section)) =
            (line.split_once('='), sections.last_mut())
        {
            section.entries.push((key.trim(), value.trim()));
        }
    }
    sections
}

impl<'a> Section<'a> {
    pub fn get(&self, key: &str) -> Option<&'a str> {
        let entry = self.entries.iter().find(|(k, _)| *k == key);
        entry.map(|(_, value)| *value)
    }

    /// Three numbers with commas between them.
    pub fn vector(&self, key: &str) -> Option<Vec3> {
        let numbers: Result<Vec<f32>, _> = self
            .get(key)?
            .split(',')
            .map(|n| n.trim().parse())
            .collect();
        <[f32; 3]>::try_from(numbers.ok()?).ok().map(Vec3::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sections() {
        let text = "\u{feff}IGNORED=1\n[A]\r\nX = 1 ; one\r\nV=1 ,2.5, -3 // three\n\n[B]\nX=2\n?";
        let sections = parse(text);
        assert_eq!(sections.len(), 2);
        assert_eq!((sections[0].name, sections[0].get("X")), ("A", Some("1")));
        assert_eq!(sections[0].vector("V"), Some(Vec3::new(1., 2.5, -3.)));
        assert_eq!(
            (sections[0].vector("X"), sections[0].get("Y")),
            (None, None)
        );
        assert_eq!(sections[1].get("X"), Some("2"));
    }
}
