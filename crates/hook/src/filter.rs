//! Tells the app's scene draws from its UI draws, by the pipeline state of each draw.

use std::fmt::{self, Display, Formatter};
use std::str::FromStr;

/// What a draw belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
    Scene,
    /// Turns the scene into the picture on the backbuffer.
    Post,
    Ui,
    /// Into a small texture. It may hold a part of the UI, so it is kept by default.
    Offscreen,
}

/// A texture that a draw writes to or reads from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Backbuffer,
    Texture(u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Depth {
    None,
    /// There is a depth buffer, but the draw neither tests against it nor writes to it.
    Bound,
    Used,
}

/// The state that the rules look at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Draw {
    /// The first render target.
    pub target: Option<Surface>,
    pub depth: Depth,
    pub blend: bool,
    /// The largest texture among the pixel shader's first inputs that the GPU can write to.
    pub source: Option<Surface>,
}

/// The settings in `$ACVK_HOOK_FILTER`, separated by commas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    /// `off`: drop nothing, and put our image over everything at the end of the frame.
    pub enabled: bool,
    /// `depth=used|bound`: which draws with a depth buffer are scene draws.
    pub scene_depth: Depth,
    /// `ui-blend=any|required`: whether opaque draws can be UI.
    pub ui_needs_blend: bool,
    /// `layers=ui|post`: what draws are that blend a texture of the scene's size over the backbuffer.
    /// AC with CSP draws a part of its UI into such textures.
    pub layers_are_ui: bool,
    /// `offscreen=keep|drop`: what to do with draws into small textures.
    pub drop_offscreen: bool,
    /// `scene-size=PERCENT`: a render target is part of the scene or its post-processing from
    /// this share of the backbuffer's width and height. Lower it if the app upscales its scene.
    pub scene_size: u32,
    /// `post-slots=N`: how many pixel shader inputs to check for a scene target. Apps often
    /// leave old textures bound in slots that the shader does not use.
    pub post_slots: usize,
}

/// Number of shader inputs in D3D11.
pub const MAX_SLOTS: usize = 128;

impl Default for Rules {
    fn default() -> Self {
        Self {
            enabled: true,
            scene_depth: Depth::Used,
            ui_needs_blend: false,
            layers_are_ui: false,
            drop_offscreen: false,
            scene_size: 100,
            post_slots: 1,
        }
    }
}

impl Rules {
    /// For AC with CSP, whose frame is in `traces/ac-csp.txt`.
    pub fn for_ac_with_csp() -> Self {
        Self {
            layers_are_ui: true,
            ..Self::default()
        }
    }

    /// For AC alone. The end of its post-processing is an opaque draw to the backbuffer, whose inputs do
    /// not tell it from UI. All of the UI is blended and has no depth buffer, unlike the clouds.
    pub fn for_ac() -> Self {
        Self {
            scene_depth: Depth::Bound,
            ui_needs_blend: true,
            ..Self::default()
        }
    }

    /// Whether a target of this size is part of the scene or its post-processing.
    pub fn is_scene_sized(&self, surface: Surface, backbuffer: (u32, u32)) -> bool {
        match surface {
            Surface::Backbuffer => true,
            Surface::Texture(width, height) => {
                let reaches = |size: u32, full: u32| {
                    u64::from(size) * 100 >= u64::from(full) * u64::from(self.scene_size)
                };
                reaches(width, backbuffer.0) && reaches(height, backbuffer.1)
            }
        }
    }

    pub fn classify(&self, draw: &Draw, backbuffer: (u32, u32)) -> Pass {
        let scene_sized = |surface| self.is_scene_sized(surface, backbuffer);
        if draw.depth >= self.scene_depth {
            return Pass::Scene;
        }
        match draw.target {
            Some(target) if scene_sized(target) => {
                if draw.source.is_some_and(scene_sized) {
                    if self.layers_are_ui && draw.blend && target == Surface::Backbuffer {
                        Pass::Ui
                    } else {
                        Pass::Post
                    }
                } else if target != Surface::Backbuffer || (self.ui_needs_blend && !draw.blend) {
                    Pass::Scene
                } else {
                    Pass::Ui
                }
            }
            _ => Pass::Offscreen,
        }
    }

    pub fn drops(&self, pass: Pass) -> bool {
        match pass {
            Pass::Scene | Pass::Post => true,
            Pass::Ui => false,
            Pass::Offscreen => self.drop_offscreen,
        }
    }
}

impl FromStr for Rules {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let mut rules = Self::default();
        for setting in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let bad = || format!("bad setting: {setting}");
            match setting.split_once('=').unwrap_or((setting, "")) {
                ("off", "") => rules.enabled = false,
                ("depth", "used") => rules.scene_depth = Depth::Used,
                ("depth", "bound") => rules.scene_depth = Depth::Bound,
                ("ui-blend", "any") => rules.ui_needs_blend = false,
                ("ui-blend", "required") => rules.ui_needs_blend = true,
                ("layers", "ui") => rules.layers_are_ui = true,
                ("layers", "post") => rules.layers_are_ui = false,
                ("offscreen", "keep") => rules.drop_offscreen = false,
                ("offscreen", "drop") => rules.drop_offscreen = true,
                ("scene-size", value) => {
                    rules.scene_size = value.parse().ok().filter(|&n| n > 0).ok_or_else(bad)?;
                }
                ("post-slots", value) => {
                    let slots = value.parse().ok().filter(|&n| n <= MAX_SLOTS);
                    rules.post_slots = slots.ok_or_else(bad)?;
                }
                _ => return Err(bad()),
            }
        }
        Ok(rules)
    }
}

// The trace format, for example:
// target=1280x720 depth=used blend=off source=none

impl Display for Draw {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let surface = |surface| match surface {
            None => "none".into(),
            Some(Surface::Backbuffer) => "backbuffer".into(),
            Some(Surface::Texture(width, height)) => format!("{width}x{height}"),
        };
        let depth = match self.depth {
            Depth::None => "none",
            Depth::Bound => "bound",
            Depth::Used => "used",
        };
        write!(
            f,
            "target={} depth={depth} blend={} source={}",
            surface(self.target),
            if self.blend { "on" } else { "off" },
            surface(self.source),
        )
    }
}

impl FromStr for Draw {
    type Err = String;

    /// Reads a line of a trace. Words without a known name are skipped.
    fn from_str(line: &str) -> Result<Self, String> {
        let value = |name: &str| {
            line.split_whitespace()
                .find_map(|word| word.strip_prefix(name)?.strip_prefix('='))
                .ok_or(format!("no {name}: {line}"))
        };
        let bad = |value: &str| format!("bad value {value}: {line}");
        let surface = |value: &str| match value {
            "none" => Ok(None),
            "backbuffer" => Ok(Some(Surface::Backbuffer)),
            size => size
                .split_once('x')
                .and_then(|(w, h)| Some(Surface::Texture(w.parse().ok()?, h.parse().ok()?)))
                .map(Some)
                .ok_or(bad(size)),
        };
        Ok(Self {
            target: surface(value("target")?)?,
            depth: match value("depth")? {
                "none" => Depth::None,
                "bound" => Depth::Bound,
                "used" => Depth::Used,
                other => return Err(bad(other)),
            },
            blend: match value("blend")? {
                "on" => true,
                "off" => false,
                other => return Err(bad(other)),
            },
            source: surface(value("source")?)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Pass::{Offscreen, Post, Scene, Ui};
    use super::*;

    const SCREEN: (u32, u32) = (1280, 720);

    fn classify(rules: &str, draw: &str) -> Pass {
        classify_at(rules, draw, SCREEN)
    }

    fn classify_at(rules: &str, draw: &str, screen: (u32, u32)) -> Pass {
        let rules: Rules = rules.parse().unwrap();
        rules.classify(&draw.parse().unwrap(), screen)
    }

    /// The passes of the draws in a trace, by the default rules.
    fn passes(trace: &str) -> Vec<Pass> {
        trace
            .lines()
            .filter(|line| line.contains("Draw"))
            .map(|line| classify("", line))
            .collect()
    }

    /// Recorded from the test app with `ACVK_HOOK_TRACE=1`.
    #[test]
    fn recorded_frames() {
        let scene_and_post = [Scene, Scene, Scene, Scene, Scene, Post, Ui, Ui];
        assert_eq!(
            passes(include_str!("../traces/default.txt")),
            scene_and_post
        );
        // Also `--direct`: the scene goes to the backbuffer, and its depth buffer stays bound.
        let direct = [Scene, Scene, Scene, Scene, Scene, Ui, Ui];
        assert_eq!(passes(include_str!("../traces/direct.txt")), direct);
    }

    /// The menu before a session in AC 1.16.4 with CSP 0.2.11, recorded with `ACVK_HOOK_TRACE`.
    #[test]
    fn recorded_frame_of_ac() {
        let trace = include_str!("../traces/ac-csp.txt");
        assert_eq!("layers=ui".parse(), Ok(Rules::for_ac_with_csp()));
        let to_screen = trace.lines().filter(|l| l.contains("target=backbuffer"));
        let passes: Vec<_> = to_screen
            .map(|l| classify_at("layers=ui", l, (2560, 1440)))
            .collect();
        // The end of the post-processing, and then only UI.
        assert_eq!(passes[0], Post);
        assert_eq!(passes.len(), 55);
        assert!(passes[1..].iter().all(|pass| *pass == Ui));
        let others = trace.lines().filter(|l| !l.contains("target=backbuffer"));
        for line in others {
            assert_ne!(classify_at("layers=ui", line, (2560, 1440)), Ui, "{line}");
        }
    }

    /// A race in AC 1.16.4 without CSP. The menu before it, on the grid, and from behind the car.
    #[test]
    fn recorded_frames_of_ac_alone() {
        const SCREEN: (u32, u32) = (2560, 1440);
        for (trace, ui) in [
            (include_str!("../traces/ac-menu.txt"), 111),
            (include_str!("../traces/ac-cockpit.txt"), 297),
            (include_str!("../traces/ac-chase.txt"), 437),
        ] {
            let draws = trace.lines().filter(|line| line.contains("Draw"));
            let pass = |line: &str| Rules::for_ac().classify(&line.parse().unwrap(), SCREEN);
            let passes: Vec<_> = draws.map(pass).collect();
            // All of the UI comes last, and what ends the post-processing is not a part of it.
            let first = passes.iter().position(|pass| *pass == Ui).unwrap();
            assert!(passes[first..].iter().all(|pass| *pass == Ui));
            assert_eq!(passes.len() - first, ui);
            let to_screen = trace.lines().filter(|l| l.contains("target=backbuffer"));
            assert_eq!(to_screen.count(), 1 + ui);
            assert!(Rules::for_ac().drops(passes[first - 1]));
            // The rules for other apps would take it for UI.
            let draws = trace.lines().filter(|line| line.contains("Draw"));
            let line = draws.clone().nth(first - 1).unwrap();
            assert_eq!(classify_at("", line, SCREEN), Ui);
        }
    }

    /// Patterns that games use. Written by hand, not recorded.
    #[test]
    fn other_patterns() {
        for (what, draw, pass) in [
            (
                "shadow map",
                "target=none depth=used blend=off source=none",
                Scene,
            ),
            (
                "mirror or cube map",
                "target=512x512 depth=used blend=off source=none",
                Scene,
            ),
            (
                "sky without depth",
                "target=1280x720 depth=bound blend=off source=none",
                Scene,
            ),
            (
                "post-processing between textures",
                "target=1280x720 depth=none blend=off source=1280x720",
                Post,
            ),
            (
                "downscaling of a supersampled scene",
                "target=backbuffer depth=none blend=off source=2560x1440",
                Post,
            ),
            (
                "mirror shown in the UI",
                "target=backbuffer depth=none blend=on source=512x128",
                Ui,
            ),
            (
                "UI widget drawn to a texture",
                "target=256x256 depth=none blend=on source=none",
                Offscreen,
            ),
            (
                "no output",
                "target=none depth=none blend=off source=none",
                Offscreen,
            ),
        ] {
            assert_eq!(classify("", draw), pass, "{what}");
        }
    }

    #[test]
    fn settings_change_the_result() {
        for (setting, draw, before, after) in [
            (
                "depth=bound",
                "target=backbuffer depth=bound blend=on source=none",
                Ui,
                Scene,
            ),
            (
                "ui-blend=required",
                "target=backbuffer depth=none blend=off source=none",
                Ui,
                Scene,
            ),
            (
                "layers=ui",
                "target=backbuffer depth=none blend=on source=1280x720",
                Post,
                Ui,
            ),
            (
                "layers=ui",
                "target=backbuffer depth=none blend=off source=1280x720",
                Post,
                Post,
            ),
            (
                "scene-size=50",
                "target=backbuffer depth=none blend=off source=640x360",
                Ui,
                Post,
            ),
        ] {
            assert_eq!(classify("", draw), before, "{setting}");
            assert_eq!(classify(setting, draw), after, "{setting}");
        }
        let drops = |rules: &str| {
            let rules: Rules = rules.parse().unwrap();
            [Scene, Post, Ui, Offscreen].map(|pass| rules.drops(pass))
        };
        assert_eq!(drops(""), [true, true, false, false]);
        assert_eq!(drops("offscreen=drop"), [true, true, false, true]);
    }

    #[test]
    fn settings_are_parsed() {
        assert_eq!("".parse(), Ok(Rules::default()));
        let rules: Rules = "off, post-slots=4".parse().unwrap();
        assert!(!rules.enabled);
        assert_eq!(rules.post_slots, 4);
        for bad in [
            "on",
            "off=1",
            "depth",
            "depth=x",
            "scene-size=0",
            "post-slots=129",
        ] {
            assert!(bad.parse::<Rules>().is_err(), "{bad}");
        }
    }

    #[test]
    fn trace_lines_are_read_back() {
        for text in [
            "target=backbuffer depth=none blend=on source=none",
            "target=1280x720 depth=used blend=off source=64x32",
            "target=none depth=bound blend=off source=none",
        ] {
            assert_eq!(text.parse::<Draw>().unwrap().to_string(), text);
        }
        assert!("target=none depth=none blend=on".parse::<Draw>().is_err());
        assert!(
            "target=1x depth=none blend=on source=none"
                .parse::<Draw>()
                .is_err()
        );
    }
}
