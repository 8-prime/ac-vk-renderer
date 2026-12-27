use acvk_content::kn5::{Kind as NodeKind, Mesh, Node, Vertex};
use acvk_state::Name;

use super::*;

const BODY: u32 = 1;
const DOOR: u32 = 2;
const TYRE: u32 = 3;
const CALIPER: u32 = 4;
const BRAKE: u32 = 5;
const HOOD: u32 = 6;
const ROOF: u32 = 7;

fn mesh(name: &str, triangles: u32) -> Node {
    let vertex = Vertex {
        position: Vec3::ZERO,
        normal: Vec3::Y,
        uv: Default::default(),
        tangent: Vec3::X,
        sway: Default::default(),
    };
    let mesh = Mesh {
        cast_shadows: true,
        visible: true,
        transparent: false,
        renderable: true,
        vertices: vec![vertex; 3 * triangles as usize],
        indices: vec![0; 3 * triangles as usize],
        material: 0,
        layer: 0,
        lod_in: 0.0,
        lod_out: 0.0,
        bones: Vec::new(),
    };
    Node {
        name: name.into(),
        active: true,
        kind: NodeKind::Mesh(mesh),
        children: Vec::new(),
    }
}

fn node(name: &str, at: Vec3, children: Vec<Node>) -> Node {
    Node {
        name: name.into(),
        active: true,
        kind: NodeKind::Transform(Mat4::from_translation(at)),
        children,
    }
}

const WHEELS: [(&str, Vec3); 4] = [
    ("LF", Vec3::new(0.7, 0.3, 1.0)),
    ("RF", Vec3::new(-0.7, 0.3, 1.0)),
    ("LR", Vec3::new(0.7, 0.3, -1.0)),
    ("RR", Vec3::new(-0.7, 0.3, -1.0)),
];
const DOOR_AT: Vec3 = Vec3::new(0.8, 0.5, 0.3);
const BRAKE_AT: Vec3 = Vec3::new(0.0, 0.6, -1.5);

fn parts() -> Arc<Parts> {
    let mut children = vec![
        mesh("body", BODY),
        mesh("hood", HOOD),
        node("ROOF", Vec3::Y, vec![mesh("roof", ROOF)]),
        node("DOOR_L", DOOR_AT, vec![mesh("door", DOOR)]),
        node("REAR", BRAKE_AT, vec![mesh("LIGHT_BRAKE", BRAKE)]),
    ];
    for (name, at) in WHEELS {
        children.push(node(&format!("WHEEL_{name}"), at, vec![mesh("tyre", TYRE)]));
        children.push(node(
            &format!("SUSP_{name}"),
            at,
            vec![mesh("caliper", CALIPER)],
        ));
    }
    let mut parts = Parts::default();
    parts.add(&node("car", Vec3::ZERO, children));
    Arc::new(parts)
}

fn look(id: &str) -> Look {
    Look {
        id: Name::new(id).unwrap(),
        skin: Name::EMPTY,
    }
}

/// The game's own order, see `matrix`.
fn object(transform: Mat4) -> Block {
    let mut block = Block::ZERO;
    block.0[..16].copy_from_slice(&transform.transpose().to_cols_array());
    block
}

/// Looks along +z, with a field of view of 1.
fn camera(eye: Vec3, perspective: bool) -> Block {
    let mut block = Block::ZERO;
    let (right, up, back) = (Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z);
    for (row, axis) in [right, up, back].into_iter().enumerate() {
        block.0[4 * row..][..3].copy_from_slice(&axis.to_array());
        block.0[4 * row + 3] = -axis.dot(eye);
    }
    block.0[15] = 1.0;
    let scale = 1.0 / 0.5_f32.tan();
    let last = if perspective { [-1.0, 0.0] } else { [0.0, 1.0] };
    (block.0[16], block.0[21]) = (scale / 1.5, scale);
    (block.0[26], block.0[27]) = (-1.0, -0.1);
    block.0[30..32].copy_from_slice(&last);
    block.0[48..51].copy_from_slice(&eye.to_array());
    block
}

/// The game, as far as its draws go.
#[derive(Default)]
struct Game {
    buffers: Buffers,
    draws: Vec<Draw>,
}

impl Game {
    fn new(cars: usize) -> Self {
        let mut game = Self::default();
        for car in 0..cars {
            for mesh in BODY..=ROOF {
                game.buffers.made(address(car, mesh), 44 * 3 * mesh);
            }
        }
        game
    }

    fn draw(&mut self, car: usize, mesh: u32, transform: Mat4, emission: f32) {
        let mut material = Block::ZERO;
        material.0[4] = emission;
        let mut lighting = Block::ZERO;
        lighting.0[1] = -1.0;
        lighting.0[37] = 2500.0;
        self.draws.push(Draw {
            on_screen: true,
            mesh: MeshSize {
                indices: 3 * mesh,
                bytes: 44 * 3 * mesh,
            },
            buffer: address(car, mesh),
            constants: Constants {
                camera: Some(camera(Vec3::new(1.0, 2.0, 3.0), true)),
                object: Some(object(transform)),
                lighting: Some(lighting),
                material: Some(material),
            },
        });
    }

    /// A car with an open door and turned wheels.
    fn draw_car(&mut self, car: usize, at: &Mat4, rolled: f32, braking: bool) {
        let door = Mat4::from_translation(DOOR_AT) * Mat4::from_rotation_y(1.0);
        self.draw(car, DOOR, *at * door, 0.0);
        for mesh in [BODY, HOOD] {
            self.draw(car, mesh, *at, 0.0);
        }
        self.draw(car, ROOF, *at * Mat4::from_translation(Vec3::Y), 0.0);
        let brake = Mat4::from_translation(BRAKE_AT);
        self.draw(car, BRAKE, *at * brake, if braking { 250.0 } else { 0.0 });
        for i in 0..4 {
            self.draw(car, CALIPER, *at * hub(i), 0.0);
            let wheel = hub(i) * Mat4::from_rotation_x(rolled);
            self.draw(car, TYRE, *at * wheel, 0.0);
        }
    }

    fn finish(&mut self, watcher: &mut Watcher, hints: &Hints) -> Option<State> {
        self.draws.drain(..).for_each(|draw| watcher.draw(&draw));
        watcher.finish(7, &self.buffers, hints)
    }
}

fn address(car: usize, mesh: u32) -> usize {
    // Not in the order in which they are made.
    1000 * (10 - car) + mesh as usize
}

fn hub(i: usize) -> Mat4 {
    let up = Vec3::new(0.0, 0.05, 0.0);
    let steering = if i < 2 { 0.3 } else { 0.0 };
    Mat4::from_translation(WHEELS[i].1 + up) * Mat4::from_rotation_y(steering)
}

fn close(a: &[f32; 16], b: &Mat4) -> bool {
    Mat4::from_cols_array(a).abs_diff_eq(*b, 1e-3)
}

fn place(x: f32, z: f32, turned: f32) -> Mat4 {
    Mat4::from_translation(Vec3::new(x, 5.0, z)) * Mat4::from_rotation_y(turned)
}

#[test]
fn a_car_is_found_with_its_wheels() {
    let mut watcher = Watcher::new(vec![(look("a"), Some(parts()))]);
    let mut game = Game::new(1);
    let at = place(-150.0, 240.0, 2.0);
    game.draw_car(0, &at, 0.5, true);
    let state = game.finish(&mut watcher, &Hints::default()).unwrap();

    assert_eq!(state.frame, 7);
    assert_eq!(state.time, 2.5);
    assert_eq!(state.sun, [0.0, 1.0, 0.0]);
    assert_eq!(state.camera.eye, [1.0, 2.0, 3.0]);
    assert_eq!(state.camera.forward, [0.0, 0.0, 1.0]);
    assert_eq!(state.camera.up, [0.0, 1.0, 0.0]);
    assert!((state.camera.fov - 1.0).abs() < 1e-5);
    let [car] = &state.cars[..] else { panic!() };
    assert_eq!(car.flags, PRESENT | BRAKE_LIGHTS);
    assert_eq!(car.look, look("a"));
    assert!(close(&car.body, &at));
    for i in 0..4 {
        assert!(close(&car.wheels[i], &(at * hub(i))), "wheel {i}");
        assert!((car.rolled[i] - 0.5).abs() < 1e-3);
    }

    // Without a scene there is nothing to say.
    assert_eq!(game.finish(&mut watcher, &Hints::default()), None);
    // Wheels that are not drawn stay where they were in the car.
    let at = place(10.0, 20.0, 1.0);
    for mesh in [BODY, HOOD] {
        game.draw(0, mesh, at, 0.0);
    }
    game.draw(0, ROOF, at * Mat4::from_translation(Vec3::Y), 0.0);
    let state = game.finish(&mut watcher, &Hints::default()).unwrap();
    assert!(close(&state.cars[0].wheels[1], &(at * hub(1))));
    assert_eq!(state.cars[0].flags, PRESENT);
    // A car that is not drawn at all is not there.
    game.draw(0, 99, at, 0.0);
    let state = game.finish(&mut watcher, &Hints::default()).unwrap();
    assert!(!state.cars[0].is_present());
}

/// Which of two equal cars is which follows from the order in which their buffers were made.
#[test]
fn equal_cars_are_told_apart() {
    let cars = ["a", "b", "a"].map(|id| (look(id), Some(parts())));
    let mut watcher = Watcher::new(cars.to_vec());
    let mut game = Game::new(3);
    // Side by side, drawn in another order.
    let places = [
        place(0.0, 0.0, 0.0),
        place(2.0, 0.5, 0.1),
        place(4.0, 0.0, 3.0),
    ];
    for car in [2, 0, 1] {
        game.draw_car(car, &places[car], car as f32, car == 1);
    }
    let state = game.finish(&mut watcher, &Hints::default()).unwrap();
    for (i, car) in state.cars.iter().enumerate() {
        assert!(close(&car.body, &places[i]), "car {i}");
        assert_eq!(car.flags & BRAKE_LIGHTS != 0, i == 1);
        assert!((car.rolled[0] - i as f32).abs() < 1e-3);
    }
    assert_eq!(state.focused, Some(0));

    // Without the order of the buffers, the player's position helps, and then where cars were.
    let mut watcher = Watcher::new(cars.to_vec());
    let mut game = Game::default();
    let hints = Hints {
        player: Some(Vec3::new(4.3, 5.0, 0.0)),
        ..Default::default()
    };
    let mut order = |cars: [usize; 3], moved: f32| {
        for car in cars {
            let at = Mat4::from_translation(Vec3::Z * moved) * places[car];
            game.draw_car(car, &at, 0.0, false);
        }
        let state = game.finish(&mut watcher, &hints).unwrap();
        state
            .cars
            .iter()
            .map(|car| car.body[12])
            .collect::<Vec<_>>()
    };
    let first = order([0, 1, 2], 0.0);
    assert_eq!(first[0], 4.0);
    assert_eq!(order([1, 0, 2], 0.3), first);
    assert_eq!(order([2, 1, 0], 0.6), first);
}

#[test]
fn only_the_camera_of_the_screen_counts() {
    let mut watcher = Watcher::new(vec![(look("a"), Some(parts()))]);
    let mut game = Game::new(1);
    let at = place(0.0, 0.0, 0.0);
    game.draw_car(0, &at, 0.0, false);
    let mut other = |on_screen, perspective| {
        let mut draw = game.draws[0];
        draw.on_screen = on_screen;
        draw.constants.camera = Some(camera(Vec3::ZERO, perspective));
        for _ in 0..100 {
            game.draws.push(draw);
        }
    };
    // A mirror and a shadow map.
    other(false, true);
    other(true, false);
    let state = game.finish(&mut watcher, &Hints::default()).unwrap();
    assert_eq!(state.camera.eye, [1.0, 2.0, 3.0]);
}

#[test]
fn the_player_brakes_unseen() {
    let mut watcher = Watcher::new(vec![(look("a"), Some(parts()))]);
    let mut game = Game::new(1);
    game.draw_car(0, &place(0.0, 0.0, 0.0), 0.0, false);
    let hints = Hints {
        player_brakes: true,
        ..Default::default()
    };
    let state = game.finish(&mut watcher, &hints).unwrap();
    assert_eq!(state.cars[0].flags, PRESENT | BRAKE_LIGHTS);
}

/// Draws of a trace of the game without CSP, up to the UI, and their vertex buffers. The camera and the light
/// are whole. The transforms and materials are only those of meshes that a car may have.
fn recorded(trace: &str) -> (Vec<Draw>, Buffers) {
    let mut constants = Constants::default();
    let mut draws = Vec::new();
    let mut buffers = Buffers::default();
    for line in trace.lines() {
        if let Some((name, numbers)) = line.split_once(": ") {
            let mut block = Block::ZERO;
            for (to, number) in block.0.iter_mut().zip(numbers.split_whitespace()) {
                *to = number.parse().unwrap();
            }
            let constant = match name {
                "camera" => &mut constants.camera,
                "object" => &mut constants.object,
                "lighting" => &mut constants.lighting,
                "material" => &mut constants.material,
                other => panic!("{other}"),
            };
            *constant = Some(block);
        }
        if !line.contains("Draw") {
            continue;
        }
        let value = |key: &str| line.split_once(key)?.1.split_whitespace().next();
        if value(" target=") == Some("backbuffer") {
            break;
        }
        let Some((indices, bytes)) = value(" mesh=").and_then(|mesh| mesh.split_once('/')) else {
            // Something else than a car. Only its camera is of interest.
            draws.push(Draw {
                on_screen: value(" target=") == Some("2560x1440")
                    && value(" depth=") != Some("none"),
                mesh: MeshSize {
                    indices: 0,
                    bytes: 0,
                },
                buffer: 0,
                constants,
            });
            continue;
        };
        let buffer = usize::from_str_radix(value(" buffer=").unwrap(), 16).unwrap();
        let bytes = bytes.parse().unwrap();
        let (place, count) = value(" made=").unwrap().split_once('/').unwrap();
        let place = (bytes, place.parse().unwrap());
        buffers.places.insert(buffer, place);
        buffers.counts.insert(bytes, count.parse().unwrap());
        draws.push(Draw {
            on_screen: value(" target=") == Some("2560x1440"),
            mesh: MeshSize {
                indices: indices.parse().unwrap(),
                bytes,
            },
            buffer,
            constants,
        });
    }
    (draws, buffers)
}

const MENU: &str = include_str!("../../traces/ac-menu.txt");
const COCKPIT: &str = include_str!("../../traces/ac-cockpit.txt");
const CHASE: &str = include_str!("../../traces/ac-chase.txt");

/// A race at Magione without CSP. The numbers for the field of view are those that the game's own settings have.
#[test]
fn the_camera_is_found_in_recorded_frames() {
    for (trace, eye, fov) in [
        (MENU, [-45.50, 6.74, -56.86], 40.0),
        (COCKPIT, [-44.30, 6.17, -60.01], 56.0),
        (CHASE, [-41.84, 6.73, -56.60], 60.0),
    ] {
        let (draws, buffers) = recorded(trace);
        let mut watcher = Watcher::new(vec![(look("abarth500"), None)]);
        draws.iter().for_each(|draw| watcher.draw(draw));
        let state = watcher.finish(1, &buffers, &Hints::default()).unwrap();
        let at = Vec3::from(state.camera.eye);
        assert!(at.distance(eye.into()) < 0.01, "{at}");
        assert!((state.camera.fov.to_degrees() - fov).abs() < 0.01);
        let forward = Vec3::from(state.camera.forward);
        assert!(forward.is_normalized() && forward.dot(state.camera.up.into()).abs() < 1e-3);
        // An afternoon.
        assert!((0.74..0.75).contains(&state.sun[1]));
        // Its model is not known.
        assert!(!state.cars[0].is_present());
    }
}

/// The same race with the models of its cars. Screenshots of it showed the blue car at the place of the third one, the
/// white Alfa at that of the last one, and the lamps of those that brake.
#[test]
fn all_cars_are_found_in_recorded_frames() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/ac/content/cars");
    let ids = [
        "abarth500",
        "abarth500",
        "abarth500_s1",
        "ks_abarth_595ss",
        "ks_abarth_595ss_s1",
        "ks_abarth_595ss_s2",
        "ks_alfa_romeo_4c",
    ];
    let paths = ids.map(|id| std::path::Path::new(root).join(id));
    if !paths.iter().all(|path| path.is_dir()) {
        eprintln!("skipped: assets/ac has not the cars");
        return;
    }
    let parts = |path| Some(Arc::new(Parts::read(path, &mut Vec::new()).unwrap()));
    let cars = ids.iter().zip(&paths);
    let cars: Vec<_> = cars.map(|(id, path)| (look(id), parts(path))).collect();

    let grid = [
        [-44.17, -60.43],
        [-66.03, -97.73],
        [-57.62, -94.15],
        [-58.77, -85.42],
        [-50.36, -81.72],
        [-51.47, -72.79],
        [-43.21, -69.50],
    ];
    let later = [
        [-44.17, -60.43],
        [-21.84, -127.06],
        [-33.38, -128.04],
        [-82.73, -253.52],
        [-85.56, -267.14],
        [-76.06, -220.24],
        [-87.00, -271.63],
    ];
    for (name, trace, places, braking) in [
        ("menu", MENU, grid, vec![0, 4, 5]),
        ("cockpit", COCKPIT, grid, vec![1, 2, 3, 4, 5]),
        ("chase", CHASE, later, vec![]),
    ] {
        let (draws, buffers) = recorded(trace);
        let mut watcher = Watcher::new(cars.clone());
        draws.iter().for_each(|draw| watcher.draw(draw));
        let state = watcher.finish(1, &buffers, &Hints::default()).unwrap();
        assert_eq!(state.focused, Some(0), "{name}");
        let brakes = |i: &usize| state.cars[*i].flags & BRAKE_LIGHTS != 0;
        assert_eq!((0..7).filter(brakes).collect::<Vec<_>>(), braking, "{name}");
        for (i, (car, [x, z])) in state.cars.iter().zip(places).enumerate() {
            assert!(car.is_present(), "{name}: car {i}");
            let at = Vec3::from_slice(&car.body[12..]);
            assert!((at.x - x).hypot(at.z - z) < 0.01, "{name}: car {i} at {at}");
            // Far away, the game draws a car without separate wheels. They are where the model has them.
            let far = name == "chase" && [3, 4, 6].contains(&i);
            for wheel in &car.wheels {
                let hub = Vec3::from_slice(&wheel[12..]);
                if far {
                    assert_eq!(*wheel, [0.0; 16], "{name}: car {i}");
                    continue;
                }
                assert!(
                    (0.2..0.4).contains(&(hub.y - at.y)),
                    "{name}: car {i}, {hub}"
                );
                assert!(
                    (1.0..2.0).contains(&hub.distance(at)),
                    "{name}: car {i}, {hub}"
                );
            }
            let rolls = car.rolled.iter().any(|rolled| rolled.abs() > 0.1);
            let drives = name == "chase" && i > 0 && !far;
            assert_eq!(rolls, drives, "{name}: car {i}");
        }
    }
}
