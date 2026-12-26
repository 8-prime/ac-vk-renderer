//! What kinds of trees there are, and the numbers that make them look different.

/// The trees that stand around Magione in AC's pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Species {
    /// A wide, round crown on a short trunk, like a maple or a lime.
    Round,
    /// Wide at the bottom, with branches in layers, like a hornbeam or an elm.
    Layered,
    /// A young tree with a narrow crown.
    Slim,
    /// Branches that grow straight up.
    Poplar,
    Spruce,
}

/// How the branches of one order grow from those of the order before.
pub(super) struct Order {
    /// Of a parent as long as the tree is high. Shorter ones have fewer.
    pub per_height: f32,
    /// The first one, as a part of the parent's length.
    pub start: f32,
    /// From the parent's direction, at its start and at its end. In degrees.
    pub angle: (f32, f32),
    /// The longest one as a part of the parent's length. The crown's shape limits it too.
    pub length: f32,
    /// How much they turn upwards on their way. Negative ones hang.
    pub rise: f32,
    /// How crooked they are.
    pub wobble: f32,
    /// 1 if they grow to both sides of a flat parent only, 0 if they grow all around.
    pub flat: f32,
}

pub(super) struct Shape {
    /// In metres. The model has this size, and is scaled from it.
    pub height: f32,
    /// Of the trunk at its foot, in metres.
    pub radius: f32,
    /// How high the trunk reaches, as a part of the height.
    pub trunk: f32,
    pub trunk_wobble: f32,
    /// Height and radius of the crown, as parts of the height.
    pub crown: &'static [(f32, f32)],
    /// How uneven the crown is.
    pub lumps: f32,
    pub orders: [Order; 3],
    /// Metres between two leaves of a twig.
    pub leaf_step: f32,
    pub leaf_length: f32,
    pub leaf_width: f32,
    /// How far leaves hang down.
    pub leaf_droop: f32,
    /// Needles are on all twigs and branches, not just the last ones.
    pub needles: bool,
    /// Multiplies the colour of the leaves' texture.
    pub tint: [f32; 3],
}

impl Species {
    pub const ALL: [Self; 5] = [
        Self::Round,
        Self::Layered,
        Self::Slim,
        Self::Poplar,
        Self::Spruce,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Round => "round",
            Self::Layered => "layered",
            Self::Slim => "slim",
            Self::Poplar => "poplar",
            Self::Spruce => "spruce",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|species| species.name() == name)
    }

    pub(super) fn shape(self) -> Shape {
        match self {
            Self::Round => Shape {
                height: 18.0,
                radius: 0.34,
                trunk: 0.8,
                trunk_wobble: 0.1,
                crown: &[
                    (0.12, 0.05),
                    (0.17, 0.3),
                    (0.3, 0.46),
                    (0.5, 0.48),
                    (0.7, 0.41),
                    (0.85, 0.29),
                    (0.95, 0.15),
                    (1.0, 0.02),
                ],
                lumps: 0.16,
                orders: [
                    Order {
                        per_height: 44.0,
                        start: 0.18,
                        angle: (72.0, 25.0),
                        length: 0.8,
                        rise: 0.35,
                        wobble: 0.16,
                        flat: 0.0,
                    },
                    Order {
                        per_height: 62.0,
                        start: 0.22,
                        angle: (55.0, 35.0),
                        length: 0.6,
                        rise: 0.12,
                        wobble: 0.2,
                        flat: 0.3,
                    },
                    Order {
                        per_height: 150.0,
                        start: 0.1,
                        angle: (55.0, 35.0),
                        length: 0.5,
                        rise: 0.0,
                        wobble: 0.25,
                        flat: 0.4,
                    },
                ],
                leaf_step: 0.05,
                leaf_length: 0.14,
                leaf_width: 0.8,
                leaf_droop: 0.35,
                needles: false,
                tint: [0.66, 0.68, 0.4],
            },
            Self::Layered => Shape {
                height: 18.0,
                radius: 0.36,
                trunk: 0.88,
                trunk_wobble: 0.07,
                crown: &[
                    (0.08, 0.05),
                    (0.12, 0.38),
                    (0.22, 0.49),
                    (0.38, 0.42),
                    (0.55, 0.38),
                    (0.72, 0.32),
                    (0.87, 0.21),
                    (0.96, 0.1),
                    (1.0, 0.02),
                ],
                lumps: 0.26,
                orders: [
                    Order {
                        per_height: 56.0,
                        start: 0.13,
                        angle: (80.0, 30.0),
                        length: 0.8,
                        rise: 0.16,
                        wobble: 0.12,
                        flat: 0.0,
                    },
                    Order {
                        per_height: 68.0,
                        start: 0.18,
                        angle: (55.0, 40.0),
                        length: 0.66,
                        rise: 0.02,
                        wobble: 0.16,
                        flat: 0.55,
                    },
                    Order {
                        per_height: 150.0,
                        start: 0.1,
                        angle: (55.0, 40.0),
                        length: 0.45,
                        rise: -0.05,
                        wobble: 0.2,
                        flat: 0.7,
                    },
                ],
                leaf_step: 0.045,
                leaf_length: 0.13,
                leaf_width: 0.72,
                leaf_droop: 0.2,
                needles: false,
                tint: [0.52, 0.53, 0.32],
            },
            Self::Slim => Shape {
                height: 14.0,
                radius: 0.16,
                trunk: 0.95,
                trunk_wobble: 0.05,
                crown: &[
                    (0.14, 0.03),
                    (0.2, 0.15),
                    (0.35, 0.18),
                    (0.6, 0.16),
                    (0.8, 0.11),
                    (0.93, 0.06),
                    (1.0, 0.01),
                ],
                lumps: 0.25,
                orders: [
                    Order {
                        per_height: 56.0,
                        start: 0.18,
                        angle: (62.0, 30.0),
                        length: 0.5,
                        rise: 0.2,
                        wobble: 0.14,
                        flat: 0.0,
                    },
                    Order {
                        per_height: 90.0,
                        start: 0.15,
                        angle: (50.0, 35.0),
                        length: 0.5,
                        rise: 0.0,
                        wobble: 0.2,
                        flat: 0.2,
                    },
                    Order {
                        per_height: 190.0,
                        start: 0.1,
                        angle: (50.0, 35.0),
                        length: 0.6,
                        rise: -0.1,
                        wobble: 0.25,
                        flat: 0.2,
                    },
                ],
                leaf_step: 0.045,
                leaf_length: 0.12,
                leaf_width: 0.8,
                leaf_droop: 0.6,
                needles: false,
                tint: [0.58, 0.62, 0.36],
            },
            Self::Poplar => Shape {
                height: 20.0,
                radius: 0.26,
                trunk: 0.96,
                trunk_wobble: 0.03,
                crown: &[
                    (0.08, 0.03),
                    (0.14, 0.08),
                    (0.3, 0.125),
                    (0.5, 0.12),
                    (0.7, 0.085),
                    (0.88, 0.04),
                    (1.0, 0.01),
                ],
                lumps: 0.2,
                orders: [
                    Order {
                        per_height: 95.0,
                        start: 0.08,
                        angle: (35.0, 16.0),
                        length: 0.3,
                        rise: 0.45,
                        wobble: 0.08,
                        flat: 0.0,
                    },
                    Order {
                        per_height: 100.0,
                        start: 0.12,
                        angle: (32.0, 22.0),
                        length: 0.42,
                        rise: 0.3,
                        wobble: 0.12,
                        flat: 0.0,
                    },
                    Order {
                        per_height: 200.0,
                        start: 0.1,
                        angle: (45.0, 30.0),
                        length: 0.45,
                        rise: 0.15,
                        wobble: 0.2,
                        flat: 0.0,
                    },
                ],
                leaf_step: 0.05,
                leaf_length: 0.09,
                leaf_width: 0.9,
                leaf_droop: 0.4,
                needles: false,
                tint: [0.48, 0.52, 0.32],
            },
            Self::Spruce => Shape {
                height: 20.0,
                radius: 0.32,
                trunk: 0.99,
                trunk_wobble: 0.01,
                crown: &[
                    (0.04, 0.1),
                    (0.07, 0.36),
                    (0.2, 0.33),
                    (0.4, 0.25),
                    (0.6, 0.17),
                    (0.8, 0.09),
                    (0.95, 0.03),
                    (1.0, 0.005),
                ],
                lumps: 0.14,
                orders: [
                    Order {
                        per_height: 150.0,
                        start: 0.05,
                        angle: (100.0, 60.0),
                        length: 0.5,
                        rise: 0.05,
                        wobble: 0.06,
                        flat: 0.0,
                    },
                    Order {
                        per_height: 130.0,
                        start: 0.12,
                        angle: (62.0, 45.0),
                        length: 0.42,
                        rise: -0.16,
                        wobble: 0.08,
                        flat: 0.95,
                    },
                    Order {
                        per_height: 130.0,
                        start: 0.15,
                        angle: (50.0, 40.0),
                        length: 0.4,
                        rise: -0.2,
                        wobble: 0.1,
                        flat: 0.8,
                    },
                ],
                leaf_step: 0.06,
                leaf_length: 0.2,
                leaf_width: 0.42,
                leaf_droop: 0.3,
                needles: true,
                tint: [1.0, 1.05, 0.9],
            },
        }
    }
}
