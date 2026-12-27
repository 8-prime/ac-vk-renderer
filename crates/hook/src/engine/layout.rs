//! Where the last version of the game, 1.16.4 for 64 bits, keeps what we need. The numbers are from
//! `acs.pdb`, which the game's makers ship beside `acs.exe`: offsets in bytes from the start of an object, and
//! addresses from the start of the module. Nothing here is used with any other `acs.exe`.

/// Tells the build: the identifier that the linker put into both files, as it is in the module's memory.
pub const BUILD: ([u8; 16], u32) = (
    [
        0x21, 0x74, 0xee, 0x9b, 0xfe, 0x88, 0xc4, 0x47, 0xb5, 0x6c, 0x15, 0x49, 0x64, 0x09, 0xa8,
        0xde,
    ],
    47,
);

/// Addresses of functions and variables.
pub mod address {
    /// `SimScreen::render(float)`, which draws the scene and nothing else.
    pub const SCREEN_RENDER: usize = 0x18_8610;
    /// `GraphicsManager::setScreenRenderTargets()`
    pub const SET_SCREEN_TARGETS: usize = 0x20_4880;
    /// `CarAvatar::setHeadlights(bool)`
    pub const SET_HEADLIGHTS: usize = 0xd_a340;
    pub const SWAPCHAIN: usize = 0x156_0eb0;
    pub const CONTEXT: usize = 0x156_0ea0;
    /// Jumps of two bytes, each with one to put in its place.
    pub const CLOCK: [(usize, [u8; 2], [u8; 2]); 4] = [
        // `SunAnimator::update(float)` stops the sun at 80 degrees and at -80. Now it never does.
        (0x1a_dd68, [0x77, 0x10], NOTHING),
        (0x1a_dd75, [0x72, 0x03], NOTHING),
        // `ACTimeFlow::render(float)` writes 18:00:00 for all hours after 17, and 08:00:00 for all before 8.
        // Now it always writes the time.
        (0x30_d59c, [0x7e, 0x11], [0xeb, 0x11]),
        (0x30_d5b2, [0x7d, 0x0e], [0xeb, 0x0e]),
    ];
    const NOTHING: [u8; 2] = [0x90, 0x90];
}

/// Addresses of the tables of virtual functions, which tell what an object is.
pub mod class {
    pub const SCREEN: usize = 0x4d_6208;
    pub const MESH: usize = 0x4e_da28;
    pub const SKINNED_MESH: usize = 0x4e_e360;
    pub const TEXT: usize = 0x4e_c760;
    pub const BRAKE_LIGHTS: usize = 0x4c_03e0;
    pub const SUN: usize = 0x4d_b280;
    /// The place of `GameObject::render(float)` in the table of each `GameObject`.
    pub const RENDER: usize = 0x10;
}

pub mod object {
    pub const GAME: usize = 0x8;
    /// A vector of pointers.
    pub const CHILDREN: usize = 0x40;
}

pub mod game {
    pub const GRAPHICS: usize = 0x138;
}

pub mod graphics {
    /// The colour of the high sun, times its strength.
    pub const SUN: usize = 0xc8;
    pub const FOG: usize = 0x104;
    /// One number, for grey.
    pub const CLOUD_COLOR: usize = 0x114;
    /// In degrees, as in `sun`.
    pub const SUN_ANGLE: usize = 0xd4;
    pub const SUN_HEADING: usize = 0xd8;
    pub const SUN_PITCH: usize = 0xdc;
}

pub mod screen {
    pub const SIM: usize = 0x58;
}

pub mod sim {
    pub const REPLAYS: usize = 0x1b0;
    /// A vector of pointers.
    pub const CARS: usize = 0x208;
    pub const FOCUSED: usize = 0x220;
    pub const CAMERA: usize = 0x238;
    pub const SKY: usize = 0x240;
}

/// A `SkyBox`.
pub mod sky {
    /// Width and height.
    pub const CLOUD_SIZE: usize = 0x3c;
    pub const CLOUDS: usize = 0x4c;
}

pub mod camera {
    /// Vertical, in degrees.
    pub const FOV: usize = 0x8;
    pub const MATRIX: usize = 0xc;
}

/// A `CarAvatar`.
pub mod car {
    pub const NAME: usize = 0x138;
    pub const SKIN: usize = 0x1138;
    pub const BODY: usize = 0x1b8;
    /// The root of its nodes. It is active while the car is connected.
    pub const ROOT: usize = 0x210;
    const STATE: usize = 0x268;
    /// Four matrices in the world each, in the order of `acvk_state::Car::wheels`.
    pub const HUBS: usize = STATE + 0x44;
    pub const TYRES: usize = STATE + 0x144;
    pub const BRAKE: usize = STATE + 0x264;
}

pub mod node {
    /// To its parent.
    pub const MATRIX: usize = 0x8;
    pub const CHILDREN: usize = 0x90;
    pub const PARENT: usize = 0xa8;
    pub const NAME: usize = 0xb8;
    pub const ACTIVE: usize = 0xd8;
}

/// A `Mesh` or a `SkinnedMesh`, which are nodes as well.
pub mod mesh {
    pub const VISIBLE: usize = 0xe1;
    pub const MATERIAL: usize = 0x138;
}

pub mod material {
    /// A vector of pointers to its variables.
    pub const VARIABLES: usize = 0x38;
    pub const VARIABLE_NAME: usize = 0x0;
    /// The value of one with one number.
    pub const VARIABLE_NUMBER: usize = 0x20;
    /// The value of one with three numbers.
    pub const VARIABLE_VECTOR: usize = 0x2c;
}

/// A `TextNode`, which is a node as well.
pub mod text {
    pub const TEXT: usize = 0xe0;
    pub const SCALE: usize = 0x100;
    /// Red, green and blue. The game has a fourth number, which is 0 for text that shows.
    pub const COLOR: usize = 0x104;
    /// See `Label::shift`.
    pub const ALIGN: usize = 0x114;
    /// 1 or 2, two bytes.
    pub const VERSION: usize = 0x118;
    pub const FONT: usize = 0x120;
}

/// A `StringBlitter3D`.
pub mod font {
    pub const MONOSPACE: usize = 0x4;
    pub const FILE: usize = 0x20;
    pub const SPACING: usize = 0x70;
}

pub mod brake_lights {
    pub const HEADLIGHTS_ON: usize = 0x78;
}

/// A `SunAnimator`.
pub mod replays {
    /// Whether a replay is on the screen.
    pub const SHOWN: usize = 0x148;
}

pub mod sun {
    /// In degrees, 16 per hour from 13:00.
    pub const START: usize = 0x58;
    /// In seconds.
    pub const PASSED: usize = 0x64;
    /// How many seconds of the day pass in one.
    pub const SPEED: usize = 0x68;
}
