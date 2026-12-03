//! Walks over the map saved by the editor, read straight from its project folder.
//!
//! wasd: walk, shift: run, space: jump, mouse: look, escape: free the cursor
//!
//! Another project folder can be passed as argument or as `MAP_PROJECT`.

use std::path::PathBuf;

use avian3d::prelude::*;
use bevy::asset::io::AssetSourceBuilder;
use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use mge_runtime::prelude::*;

/// Asset source the project folder is mounted as.
const PROJECT: &str = "project";
const WORLD: &str = "MapProjekte.world.ron";
const MAP: &str = "map_1";

const WALK: f32 = 5.0;
const RUN: f32 = 10.0;
const JUMP: f32 = 6.0;
const HEIGHT: f32 = 1.8;
const RADIUS: f32 = 0.35;
const LOOK: f32 = 0.0025;

#[derive(Component)]
struct Player;

/// Where the camera looks from, around the player.
#[derive(Resource)]
struct Look {
    yaw: f32,
    pitch: f32,
    distance: f32,
}

fn project_folder() -> PathBuf {
    std::env::args_os()
        .nth(1)
        .or_else(|| std::env::var_os("MAP_PROJECT"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("MapProjekte")
        })
}

fn main() {
    let folder = project_folder();
    let folder = folder.to_string_lossy().into_owned();
    let mut app = App::new();
    // sources have to be there before the asset plugin
    app.register_asset_source(PROJECT, AssetSourceBuilder::platform_default(&folder, None));
    app.add_plugins((
        DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "max incremental".into(),
                ..default()
            }),
            ..default()
        }),
        // physics runs in fixed steps, drawn in between it would stutter
        PhysicsPlugins::default().set(PhysicsInterpolationPlugin::interpolate_all()),
        MgePlugin::default(),
    ))
    .insert_resource(Look {
        yaw: 0.0,
        pitch: -0.3,
        distance: 6.0,
    })
    .add_systems(Startup, setup)
    .add_systems(Update, (grab_cursor, look, walk, follow).chain())
    .add_observer(place_player)
    .run();
}

fn setup(mut commands: Commands, server: Res<AssetServer>) {
    commands.insert_resource(ActiveWorld(server.load(format!("{PROJECT}://{WORLD}"))));
    commands.spawn_map(MAP);
    commands.spawn((Camera3d::default(), Transform::from_xyz(0.0, 20.0, 20.0)));
}

/// The terrain is ready with its map, so the player lands on the ground.
fn place_player(
    _ready: On<MapReady>,
    terrain: Terrain,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let ground = terrain.height_at(0.0, 0.0).unwrap_or(0.0);
    info!("map {MAP} is ready, ground at {ground}");
    commands.spawn((
        Player,
        Mesh3d(meshes.add(Capsule3d::new(RADIUS, HEIGHT - 2.0 * RADIUS))),
        MeshMaterial3d(materials.add(Color::srgb(0.9, 0.35, 0.2))),
        Transform::from_xyz(0.0, ground + HEIGHT, 0.0),
        RigidBody::Dynamic,
        Collider::capsule(RADIUS, HEIGHT - 2.0 * RADIUS),
        LockedAxes::ROTATION_LOCKED,
        Friction::new(0.0),
    ));
}

fn grab_cursor(
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>,
) {
    if buttons.just_pressed(MouseButton::Left) {
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
    }
    if keys.just_pressed(KeyCode::Escape) {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    }
}

fn look(
    motion: Res<AccumulatedMouseMotion>,
    cursor: Single<&CursorOptions, With<PrimaryWindow>>,
    mut look: ResMut<Look>,
) {
    if cursor.grab_mode == CursorGrabMode::None {
        return;
    }
    look.yaw -= motion.delta.x * LOOK;
    look.pitch = (look.pitch - motion.delta.y * LOOK).clamp(-1.4, 0.6);
}

fn walk(
    keys: Res<ButtonInput<KeyCode>>,
    look: Res<Look>,
    spatial: SpatialQuery,
    player: Single<(Entity, &Transform, &mut LinearVelocity), With<Player>>,
) {
    let (entity, transform, mut velocity) = player.into_inner();
    let axis =
        |positive, negative| f32::from(keys.pressed(positive)) - f32::from(keys.pressed(negative));
    let input = Vec3::new(
        axis(KeyCode::KeyD, KeyCode::KeyA),
        0.0,
        axis(KeyCode::KeyS, KeyCode::KeyW),
    );
    let speed = if keys.pressed(KeyCode::ShiftLeft) {
        RUN
    } else {
        WALK
    };
    let heading = Quat::from_rotation_y(look.yaw) * input.normalize_or_zero() * speed;
    velocity.x = heading.x;
    velocity.z = heading.z;

    let filter = SpatialQueryFilter::from_excluded_entities([entity]);
    let grounded = spatial
        .cast_ray(
            transform.translation,
            Dir3::NEG_Y,
            HEIGHT * 0.5 + 0.15,
            true,
            &filter,
        )
        .is_some();
    if grounded && keys.just_pressed(KeyCode::Space) {
        velocity.y = JUMP;
    }
}

fn follow(
    look: Res<Look>,
    player: Single<&Transform, (With<Player>, Without<Camera3d>)>,
    mut camera: Single<&mut Transform, With<Camera3d>>,
) {
    let rotation = Quat::from_euler(EulerRot::YXZ, look.yaw, look.pitch, 0.0);
    let head = player.translation + Vec3::Y * HEIGHT * 0.4;
    camera.translation = head + rotation * Vec3::Z * look.distance;
    camera.rotation = rotation;
}
