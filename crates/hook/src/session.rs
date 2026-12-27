//! Which cars the game loads, from the `race.ini` that its launcher writes.

use acvk_content::ini;
use acvk_state::{Look, Name};

/// In the order of the game. The first is the player's. Empty if the file has none.
///
/// For a race on a server, the file only has the player's car.
pub fn cars(race: &str) -> Vec<Look> {
    let sections = ini::parse(race);
    let section = |name: &str| sections.iter().find(|section| section.name == name);
    let Some(race) = section("RACE") else {
        return Vec::new();
    };
    let count = race.get("CARS").and_then(|count| count.parse().ok());
    let count: usize = count.unwrap_or(1).clamp(1, acvk_state::MAX_CARS);
    let cars = (0..count).map(|i| {
        let own = section(&format!("CAR_{i}"));
        let value = |key: &str| own?.get(key).filter(|value| !value.is_empty());
        // The player's section has a dash in place of the name.
        let id = value("MODEL").filter(|id| *id != "-");
        let first = |key| race.get(key).filter(|_| i == 0);
        let id = id.or(first("MODEL")).unwrap_or_default();
        let skin = value("SKIN").or(first("SKIN")).unwrap_or_default();
        Look {
            id: Name::new(id).unwrap_or_default(),
            skin: Name::new(skin).unwrap_or_default(),
        }
    });
    cars.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cars_come_in_order() {
        let race = "[RACE]\r\nMODEL=a\r\nSKIN=red\r\nCARS=3\r\n\
                    [CAR_1]\r\nMODEL=b\r\nSKIN=\r\n[CAR_0]\r\nMODEL=-\r\nSKIN=blue\r\n";
        let cars = cars(race);
        let names = cars.iter().map(|car| (car.id.as_str(), car.skin.as_str()));
        assert_eq!(
            names.collect::<Vec<_>>(),
            [
                (Some("a"), Some("blue")),
                (Some("b"), Some("")),
                (Some(""), Some(""))
            ]
        );
        assert!(super::cars("").is_empty());
    }
}
