//! Walks over the map saved by the editor, read straight from its project folder.
//! A build made by the editor brings the project along as `data` next to the program.
//!
//! wasd or left stick: walk, shift: run, space: jump, right click: look with the mouse,
//! right stick: look, escape: free the cursor, left click: use what the pointer is over.
//! The player may bind them anew, `bindings.ron` beside the saves keeps that.
//!
//! `MGE_PROJECT`, `MGE_WORLD` and `MGE_MAP` pick another project folder, world file
//! or map, e.g. `MGE_MAP=test_map cargo run`. The folder can also be passed as
//! argument or as `MAP_PROJECT`.
//!
//! With the `dev` feature (on by default) the map follows what the editor saves.

// a build opens no console on windows
#![cfg_attr(not(feature = "dev"), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::path::PathBuf;

use avian3d::prelude::*;
use bevy::picking::mesh_picking::MeshPickingCamera;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use mge_runtime::prelude::*;
use mge_runtime::num::duration;
use mge_save::{
    BeforeReset, OfflineProgress, OfflineSettings, SaveAppExt, SavePlugin, SaveSection, Saves,
};
use serde::{Deserialize, Serialize};

/// The name the game saves under.
const GAME: &str = "max-incremental";
const MAP: &str = "map_1";
/// The interface of the game, from its own asset folder.
const HUD: &str = "ui/hud.ui.ron";
/// Shown after a load when the player was away.
const WELCOME: &str = "ui/welcome_back.ui.ron";
/// The one save of the game.
const SLOT: &str = "main";
/// The save sections a prestige takes away.
const RUN_STATE: &str = "run";
/// Sound cues of the world. A world without them is silent.
const MUSIC: &str = "music";
const PURCHASE: &str = "purchase";
// effects of the world, one without them shows nothing
const CLICK_BURST: &str = "click_burst";
const COIN_POP: &str = "coin_pop";
/// Money the first prestige point costs.
const PRESTIGE_AT: f64 = 1e6;
/// Production each prestige point adds, as a share.
const PRESTIGE_BONUS: f64 = 0.1;

// the player a map without a character gets
const WALK: f32 = 5.0;
const RUN: f32 = 10.0;
const JUMP: f32 = 1.8;
const LOOK: f32 = 0.0025;
/// Radians a second a stick held all the way turns the view.
const TURN: f32 = 2.5;

// what the player does, bound in `actions`
const MOVE: &str = "move";
const RUN_FAST: &str = "run";
const JUMP_UP: &str = "jump";
const LOOK_MOUSE: &str = "look";
const LOOK_STICK: &str = "turn";
const GRAB: &str = "grab";
const RELEASE: &str = "release";

/// The actions of the game with what they are bound to at first.
fn actions(app: &mut App) {
    let game = mge_runtime::input::GAME;
    app.add_action(ActionDef::stick(
        MOVE,
        "Move",
        game,
        vec![Binding::wasd(), Binding::Stick(PadStick::Left)],
    ))
    .add_action(ActionDef::button(
        RUN_FAST,
        "Run",
        game,
        vec![
            Binding::key(KeyCode::ShiftLeft),
            Binding::pad(GamepadButton::LeftThumb),
        ],
    ))
    .add_action(ActionDef::button(
        JUMP_UP,
        "Jump",
        game,
        vec![
            Binding::key(KeyCode::Space),
            Binding::pad(GamepadButton::South),
        ],
    ))
    .add_action(
        ActionDef::stick(
            LOOK_MOUSE,
            "Look",
            game,
            vec![Binding::MouseMotion { scale: 1.0 }],
        )
        .fixed(),
    )
    .add_action(ActionDef::stick(
        LOOK_STICK,
        "Turn",
        game,
        vec![Binding::Stick(PadStick::Right)],
    ))
    .add_action(
        ActionDef::button(
            GRAB,
            "Look around",
            game,
            vec![Binding::mouse(MouseButton::Right)],
        )
        .fixed(),
    )
    .add_action(
        ActionDef::button(
            RELEASE,
            "Free the cursor",
            game,
            vec![Binding::key(KeyCode::Escape)],
        )
        .fixed(),
    );
    (app.world_mut().resource_mut::<Actions>()).push_context(game);
}

#[derive(Component)]
struct Player;

/// The camera the game brings itself, for a map without one.
#[derive(Component)]
struct OwnCamera;

/// Makes money over time. Put it on entities in the editor.
#[derive(Component, Reflect, Default)]
#[reflect(Component, Default)]
struct Generator {
    /// Units per second.
    rate: f64,
    /// The entity that receives the money.
    target: Option<Entity>,
}

/// A row of the table `generators`, balanced in the data workspace of the editor.
#[derive(Reflect, Default, Clone)]
#[reflect(Default)]
struct GeneratorRow {
    /// Filled with the id of the row.
    id: String,
    name: String,
    /// What the next one costs, by how many are owned.
    base_cost: Growth,
    /// Units per second of one.
    production: Big,
    /// Money that has to be owned before it shows up.
    unlock_at: Big,
}

/// Where the volumes are kept.
#[derive(Resource)]
struct VolumeFile(std::path::PathBuf);

/// Where the language the player picked is kept.
#[derive(Resource)]
struct LanguageFile(std::path::PathBuf);

/// The generators the game knows, as the table lists them.
#[derive(Resource, Default)]
struct Generators(Vec<GeneratorRow>);

/// How many of each generator were bought, by the id of its row.
#[derive(Resource, Default, Serialize, Deserialize)]
struct Owned(HashMap<String, u64>);

impl SaveSection for Owned {
    const KEY: &'static str = "owned";
}

impl Owned {
    fn of(&self, id: &str) -> u64 {
        self.0.get(id).copied().unwrap_or(0)
    }
}

/// The project the game is developed with, for a start without a build.
fn project_folder() -> PathBuf {
    std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("MAP_PROJECT").map(PathBuf::from))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("MapProjekte")
        })
}

fn main() {
    mge_save::install_panic_log(GAME);
    #[cfg(feature = "bench")]
    let bench = on_bench::config();
    let game = GAME;
    // a measured run leaves the save of the player alone
    #[cfg(feature = "bench")]
    let game = if bench.is_some() { on_bench::GAME } else { game };
    let saves = SavePlugin {
        game: game.into(),
        offline: Some(OfflineSettings::default()),
        ..default()
    };
    // the volumes belong to the player, not to a save
    let volumes = VolumeFile(saves.folder().with_file_name("audio.ron"));
    let bindings = saves.folder().with_file_name("bindings.ron");
    let language_file = LanguageFile(saves.folder().with_file_name("language.txt"));
    let window = Window {
        title: "max incremental".into(),
        // only a page has a canvas, it fills the page
        canvas: Some("#game".into()),
        fit_canvas_to_parent: true,
        prevent_default_event_handling: true,
        ..default()
    };
    #[cfg(feature = "bench")]
    let window = match &bench {
        Some(config) => config.window(window),
        None => window,
    };
    let mut app = App::new();
    // the overlay has to be there before the window
    #[cfg(feature = "steam")]
    app.add_plugins(mge_steam::SteamPlugin {
        app_id: on_steam::APP_ID,
        relaunch: !cfg!(feature = "dev"),
    });
    // finds the project before the asset plugin starts, a build only has its own data
    app.add_plugins(LaunchPlugin {
        fallback: cfg!(feature = "dev").then(project_folder),
    });
    app.add_plugins((
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: Some(window),
                ..default()
            })
            .set(LaunchPlugin::asset_plugin()),
        // physics runs in fixed steps, drawn in between it would stutter
        PhysicsPlugins::default().set(PhysicsInterpolationPlugin::interpolate_all()),
        MgePlugin::default(),
        WindowIconPlugin::default(),
        saves,
    ))
    .insert_resource(AudioSettings::load_or_default(&volumes.0))
    .insert_resource(volumes)
    .insert_resource(language_file)
    .insert_resource(Bindings::load_or_default(&bindings))
    .insert_resource(BindingsFile(bindings))
    .register_game_component::<Generator>()
    .register_table_row::<GeneratorRow>()
    .init_resource::<Generators>()
    .save_resource_in::<Owned>(RUN_STATE)
    .save_resource::<Prestige>()
    .add_systems(Startup, setup.run_if(not(resource_exists::<LaunchFailed>)))
    .add_systems(Startup, pick_language)
    .add_systems(Update, (grab_cursor, look, walk))
    .add_systems(Update, read_generators.run_if(on_message::<TableChanged>))
    .add_systems(Update, load_save)
    .add_systems(Update, work)
    .add_systems(
        Update,
        (buy, volume, language, prestige, grant, welcome, produce, show_hud).chain(),
    )
    .add_observer(place_player)
    .add_observer(enter_zone)
    .add_observer(leave_zone)
    .add_observer(earn)
    .add_observer(deliver)
    .add_observer(ring)
    .add_observer(unring)
    .save_resource_in::<Money>(RUN_STATE);
    actions(&mut app);
    #[cfg(feature = "steam")]
    on_steam::plugin(&mut app);
    #[cfg(feature = "bench")]
    if let Some(config) = bench {
        on_bench::plugin(&mut app, config);
    }
    app.run();
}

/// Frame time measurements, `max-incremental <project> --bench <file>` with
/// the options of `BenchConfig::from_args`. The toggle `walk` sends the player
/// around in circles.
#[cfg(feature = "bench")]
mod on_bench {
    use bevy::prelude::*;
    use bevy::winit::WinitSettings;
    use mge_runtime::bench::{BenchConfig, BenchPlugin};
    use mge_runtime::prelude::*;

    use super::Player;

    /// Folder of the saves of a run.
    pub const GAME: &str = "max-incremental-bench";
    /// Seconds one round takes.
    const ROUND: f32 = 12.0;

    pub fn config() -> Option<BenchConfig> {
        let args: Vec<String> = std::env::args().collect();
        BenchConfig::from_args(&args, "game")
    }

    pub fn plugin(app: &mut App, config: BenchConfig) {
        app.world_mut().resource_mut::<AudioSettings>().master = 0.0;
        // keeps measuring while another window has the focus
        app.insert_resource(WinitSettings::continuous())
            .add_plugins(BenchPlugin(config))
            .add_systems(Update, stroll.after(super::walk));
    }

    fn stroll(
        config: Res<BenchConfig>,
        time: Res<Time>,
        mut players: Query<&mut MoveIntent, With<Player>>,
    ) {
        if !config.has("walk") {
            return;
        }
        let angle = time.elapsed_secs() / ROUND * std::f32::consts::TAU;
        for mut intent in &mut players {
            intent.direction = Vec3::new(angle.cos(), 0.0, angle.sin());
        }
    }
}

/// What the game does with Steam. Without Steam every call does nothing.
#[cfg(feature = "steam")]
mod on_steam {
    use bevy::prelude::*;
    use mge_save::SaveClock;
    use mge_steam::Steam;

    use super::{Money, Owned, Prestige};

    /// The test app of Valve, until the game has its own id.
    pub const APP_ID: u32 = 480;
    // the API names on the Steamworks site
    const FIRST_GENERATOR: &str = "first_generator";
    const HUNDRED_GENERATORS: &str = "hundred_generators";
    const FIRST_MILLION: &str = "first_million";
    const FIRST_PRESTIGE: &str = "first_prestige";

    pub fn plugin(app: &mut App) {
        app.add_systems(Startup, trust_steam)
            .add_systems(Update, (achievements, presence));
    }

    fn now() -> u64 {
        let local = || {
            let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            since.map_or(0, |since| since.as_secs())
        };
        mge_steam::server_time().unwrap_or_else(local)
    }

    /// Time away is counted by the clock of Steam, not the one of the machine.
    fn trust_steam(steam: Res<Steam>, mut clock: ResMut<SaveClock>) {
        if steam.server_time().is_some() {
            clock.now = Box::new(now);
        }
    }

    fn achievements(
        mut steam: ResMut<Steam>,
        owned: Res<Owned>,
        money: Res<Money>,
        prestige: Res<Prestige>,
    ) {
        if owned.is_changed() {
            let all: u64 = owned.0.values().sum();
            if all >= 1 {
                steam.unlock(FIRST_GENERATOR);
            }
            if all >= 100 {
                steam.unlock(HUNDRED_GENERATORS);
            }
        }
        if money.is_changed() && money.0.to_f64() >= 1e6 {
            steam.unlock(FIRST_MILLION);
        }
        if prestige.is_changed() && prestige.points > 0 {
            steam.unlock(FIRST_PRESTIGE);
        }
    }

    fn presence(mut steam: ResMut<Steam>, prestige: Res<Prestige>) {
        if prestige.is_changed() {
            steam.set_presence(&format!("Prestige {}", prestige.points));
        }
    }
}

fn setup(
    mut commands: Commands,
    server: Res<AssetServer>,
    launch: Res<Launch>,
    mut ui: Ui,
    mut audio: Audio,
) {
    ui.show(HUD);
    // a world without this cue stays silent
    audio.music(Some(MUSIC), 2.0);
    let Some(world) = launch.world_path() else {
        error!("the project folder holds no world, or more than one: set MGE_WORLD");
        return;
    };
    commands.insert_resource(ActiveWorld(server.load(world)));
    commands.spawn_map(launch.map.as_deref().unwrap_or(MAP));
    commands.spawn((
        OwnCamera,
        Camera3d::default(),
        // water reads how deep it is
        WantsDepthPrepass,
        // interactables are found through this camera
        MeshPickingCamera,
        Transform::from_xyz(0.0, 20.0, 20.0),
    ));
}

/// Follows the table, also while the editor saves it.
fn read_generators(tables: Tables, mut generators: ResMut<Generators>) {
    let rows = tables.rows::<GeneratorRow>("generators");
    generators.0 = rows.into_iter().map(|(_, row)| row).collect();
    for row in &generators.0 {
        info!(
            "generator {} ({}): makes {}/s, first costs {}, from {}",
            row.id,
            row.name,
            row.production.short(),
            row.base_cost.at(0).short(),
            row.unlock_at.short()
        );
    }
}

/// Loads the save once the world and its tables are there: the time away is
/// worth nothing before the rates are known. A first start finds no save and
/// begins with the defaults.
fn load_save(
    active: Option<Res<ActiveWorld>>,
    worlds: Res<Assets<MgeWorld>>,
    tables: Tables,
    mut generators: ResMut<Generators>,
    mut saves: Saves,
    mut frames: Local<u8>,
) {
    if *frames >= 2 || active.is_none_or(|active| !worlds.contains(&active.0)) {
        return;
    }
    // the tables of a world are known a frame after the world
    *frames += 1;
    if *frames < 2 {
        return;
    }
    if !tables.ready() {
        *frames = 1;
        return;
    }
    let rows = tables.rows::<GeneratorRow>("generators");
    generators.0 = rows.into_iter().map(|(_, row)| row).collect();
    saves.load(SLOT);
}

/// What all bought generators make per second.
fn rate(generators: &Generators, owned: &Owned, prestige: &Prestige) -> Big {
    let each = generators.0.iter();
    let base = each.fold(Big::ZERO, |sum, row| sum + row.production * owned.of(&row.id) as f64);
    base * prestige.factor()
}

/// Advances the economy by `dt` seconds, a frame or the hours the player was
/// away. It never reads the time itself.
fn tick(
    money: &mut Money,
    generators: &Generators,
    owned: &Owned,
    prestige: &Prestige,
    dt: f64,
) {
    money.0 += rate(generators, owned, prestige) * dt;
}

/// The prestige points this much money is worth.
fn points_for(money: Big) -> u64 {
    let share = money.ratio(Big::from(PRESTIGE_AT));
    if share >= 1.0 { share.sqrt() as u64 } else { 0 }
}

/// The prestige button of the hud, and the button that closes the welcome.
fn prestige(
    mut actions: MessageReader<UiAction>,
    money: Res<Money>,
    mut saves: Saves,
    mut ui: Ui,
) {
    for action in actions.read() {
        match action.name.as_str() {
            "prestige" if points_for(money.0) > 0 => saves.reset(RUN_STATE),
            "welcome_done" => ui.hide(WELCOME),
            _ => {}
        }
    }
}

/// Pays the prestige points while the money is still there.
fn grant(
    mut resets: MessageReader<BeforeReset>,
    money: Res<Money>,
    mut prestige: ResMut<Prestige>,
) {
    for _ in resets.read().filter(|reset| reset.group == RUN_STATE) {
        let points = points_for(money.0);
        prestige.points += points;
        info!("prestige: {points} points, now {}", prestige.points);
    }
}

/// Credits the time away and tells the player what it made.
fn welcome(
    mut away: MessageReader<OfflineProgress>,
    generators: Res<Generators>,
    owned: Res<Owned>,
    prestige: Res<Prestige>,
    mut money: ResMut<Money>,
    mut values: ResMut<UiValues>,
    mut ui: Ui,
) {
    for away in away.read().filter(|away| away.seconds > 0.0) {
        let before = money.0;
        // nothing buys on its own, so the rate holds for the whole time
        let seconds = away.seconds * away.efficiency;
        tick(&mut money, &generators, &owned, &prestige, seconds);
        values.set("offline_gold", money.0 - before);
        values.set("offline_time", duration(away.seconds));
        values.set("offline_capped", away.capped);
        info!("away for {}, credited {}", duration(away.away), duration(away.seconds));
        if !ui.is_shown(WELCOME) {
            ui.push(WELCOME);
        }
    }
}

/// The buy buttons of the hud.
fn buy(
    mut actions: MessageReader<UiAction>,
    generators: Res<Generators>,
    mut owned: ResMut<Owned>,
    mut money: ResMut<Money>,
    mut audio: Audio,
) {
    for action in actions.read().filter(|action| action.name == "buy") {
        let Some(row) = generators.0.iter().find(|row| row.id == action.argument) else {
            continue;
        };
        let cost = row.base_cost.at(owned.of(&row.id));
        if money.0 >= cost {
            money.0 -= cost;
            *owned.0.entry(row.id.clone()).or_default() += 1;
            audio.play_optional(PURCHASE);
        }
    }
}

/// The sliders of the hud set the volumes, the file keeps them.
fn volume(
    mut actions: MessageReader<UiAction>,
    mut settings: ResMut<AudioSettings>,
    file: Res<VolumeFile>,
) {
    let mut changed = false;
    for action in actions.read() {
        let bus = match action.name.as_str() {
            "volume_master" => &mut settings.master,
            "volume_music" => &mut settings.music,
            "volume_effects" => &mut settings.effects,
            _ => continue,
        };
        *bus = action.value.clamp(0.0, 1.0);
        changed = true;
    }
    if changed && let Err(error) = settings.save(&file.0) {
        warn!("the volumes could not be saved: {error}");
    }
}

/// The language of the last run. Without one the runtime takes the
/// language of the system, on Steam the one the player set there.
fn pick_language(
    file: Res<LanguageFile>,
    mut texts: ResMut<Texts>,
    #[cfg(feature = "steam")] steam: Res<mge_steam::Steam>,
) {
    let saved = mge_runtime::platform::read_text(&file.0);
    let saved = saved.map(|code| code.trim().to_owned());
    #[cfg(feature = "steam")]
    let saved = saved.or_else(|| steam.language().map(str::to_owned));
    if let Some(code) = saved.filter(|code| !code.is_empty()) {
        texts.set_language(&code);
    }
}

/// The language button of the hud steps through the languages of the world.
fn language(
    mut actions: MessageReader<UiAction>,
    mut texts: ResMut<Texts>,
    file: Res<LanguageFile>,
) {
    if !actions.read().any(|action| action.name == "language") {
        return;
    }
    let languages = texts.languages();
    let now = languages.iter().position(|code| code == texts.language());
    let Some(next) = languages.get((now.map_or(0, |now| now + 1)) % languages.len().max(1)) else {
        return;
    };
    let next = next.clone();
    texts.set_language(&next);
    if let Err(error) = mge_runtime::platform::write_text(&file.0, &next) {
        warn!("the language could not be saved: {error}");
    }
}

fn produce(
    generators: Res<Generators>,
    owned: Res<Owned>,
    prestige: Res<Prestige>,
    mut money: ResMut<Money>,
    time: Res<Time>,
) {
    tick(&mut money, &generators, &owned, &prestige, time.delta_secs_f64());
}

/// Hands the hud what it shows.
fn show_hud(
    generators: Res<Generators>,
    owned: Res<Owned>,
    money: Res<Money>,
    prestige: Res<Prestige>,
    volumes: Res<AudioSettings>,
    texts: Res<Texts>,
    mut values: ResMut<UiValues>,
) {
    values.set("language_name", native_name(texts.language()));
    values.set("many_languages", texts.languages().len() > 1);
    values.set("volume_master", volumes.master);
    values.set("volume_music", volumes.music);
    values.set("volume_effects", volumes.effects);
    values.set("money", money.0);
    values.set("rate", rate(&generators, &owned, &prestige));
    values.set("prestige", prestige.points);
    values.set("prestige_bonus", prestige.factor() - 1.0);
    values.set("prestige_gain", points_for(money.0));
    values.set("can_prestige", points_for(money.0) > 0);
    let rows = generators.0.iter().filter(|row| {
        // what was bought stays, the rest shows up once it is in reach
        owned.of(&row.id) > 0 || money.0 >= row.unlock_at
    });
    let items = rows.map(|row| {
        let cost = row.base_cost.at(owned.of(&row.id));
        UiItem::new(row.id.as_str())
            .with("name", row.name.as_str())
            .with("count", owned.of(&row.id))
            .with("production", row.production)
            .with("affordable", money.0 >= cost)
            .with("cost", cost)
    });
    values.set_list("generators", items.collect());
}

/// The player walked into a trigger zone of the map.
fn enter_zone(entered: On<Entered>, zones: Query<&Trigger>, players: Query<(), With<Player>>) {
    if let Ok(zone) = zones.get(entered.entity)
        && players.contains(entered.other)
    {
        info!("entered {}", zone.name);
    }
}

fn leave_zone(left: On<Left>, zones: Query<&Trigger>, players: Query<(), With<Player>>) {
    if let Ok(zone) = zones.get(left.entity)
        && players.contains(left.other)
    {
        info!("left {}", zone.name);
    }
}

/// Seconds a worker stays at a building.
const STAY: f32 = 2.0;
/// The kind of the markers workers walk between.
const BUILDING: &str = "building";

/// What a navigation agent of the map does between its walks.
#[derive(Component)]
struct Worker {
    wait: f32,
    seed: u32,
}

/// Every navigation agent of the map is a worker: it walks from building
/// to building, or about the place where the map marks none.
fn work(
    time: Res<Time>,
    nav: Nav,
    markers: Query<(&Marker, &GlobalTransform)>,
    mut workers: Query<(Entity, &mut NavAgent, &Transform, Option<&mut Worker>)>,
    mut commands: Commands,
) {
    if !nav.ready() {
        return;
    }
    for (entity, mut agent, transform, worker) in &mut workers {
        let Some(mut worker) = worker else {
            // each starts off at another time
            let seed = entity.index_u32().wrapping_mul(2654435761) | 1;
            let wait = (seed % 100) as f32 / 100.0 * STAY;
            commands.entity(entity).insert(Worker { wait, seed });
            continue;
        };
        if agent.moving() {
            continue;
        }
        worker.wait -= time.delta_secs();
        if worker.wait > 0.0 {
            continue;
        }
        worker.wait = STAY;
        let at = transform.translation;
        // not the building it stands at
        let buildings: Vec<Vec3> = (markers.iter())
            .filter(|(marker, _)| marker.kind == BUILDING)
            .map(|(_, place)| place.translation())
            .filter(|place| place.distance(at) > 1.5)
            .collect();
        let goal = match buildings.len() {
            0 => nav.random_point(at, 12.0, &mut worker.seed),
            count => {
                worker.seed = worker.seed.wrapping_mul(1664525).wrapping_add(1013904223);
                Some(buildings[(worker.seed >> 8) as usize % count])
            }
        };
        if let Some(goal) = goal {
            agent.go_to(goal);
        }
    }
}

/// The map is ready: its character is the player and its follow camera
/// the view. A map without them gets a capsule and the game's own camera.
#[allow(clippy::too_many_arguments)]
fn place_player(
    _ready: On<MapReady>,
    terrain: Terrain,
    launch: Res<Launch>,
    players: Query<(), With<Player>>,
    // a character that finds its own way is a worker
    characters: Query<Entity, (With<CharacterController>, Without<NavAgent>)>,
    views: Query<Entity, With<FollowCamera>>,
    own: Query<Entity, With<OwnCamera>>,
    markers: Query<(&Marker, &Transform)>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    // a reloaded map reports ready again, the player stays where it is
    if !players.is_empty() {
        return;
    }
    let map = launch.map.as_deref().unwrap_or(MAP);
    let player = match characters.iter().next() {
        Some(placed) => {
            info!("map {map} is ready, it brings its character");
            placed
        }
        None => {
            // the marker of the map wins, its own transform is enough at the top level
            // (the global one is only right a frame after the spawn)
            let start = markers
                .iter()
                .find(|(marker, _)| marker.kind == "player_start")
                .map(|(_, transform)| transform.translation);
            let spot = start.unwrap_or_else(|| {
                let ground = terrain.height_at(0.0, 0.0).unwrap_or(0.0);
                Vec3::new(0.0, ground, 0.0)
            });
            info!("map {map} is ready, ground at {}", spot.y);
            let def = CharacterControllerDef {
                speed: WALK,
                sprint_speed: RUN,
                jump_height: JUMP,
                ..default()
            };
            let (radius, height) = (def.radius, def.capsule_height());
            commands
                .spawn((
                    CharacterController::new(def),
                    Transform::from_translation(spot + Vec3::Y * 0.5),
                    Visibility::default(),
                    children![(
                        Mesh3d(meshes.add(Capsule3d::new(radius, height - 2.0 * radius))),
                        MeshMaterial3d(materials.add(Color::srgb(0.9, 0.35, 0.2))),
                        Transform::from_xyz(0.0, height * 0.5, 0.0),
                    )],
                ))
                .id()
        }
    };
    commands.entity(player).insert(Player);
    match views.iter().next() {
        // the camera of the map takes over
        Some(view) => {
            commands.entity(view).insert(MeshPickingCamera);
            for own in &own {
                commands.entity(own).despawn();
            }
        }
        None => {
            let def = FollowCameraDef {
                pitch: 17.0,
                min_pitch: -34.0,
                max_pitch: 80.0,
                ..default()
            };
            for own in &own {
                (commands.entity(own)).insert(FollowCamera::new(def).with_target(player));
            }
        }
    }
}

/// What the player owns.
#[derive(Resource, Default, Serialize, Deserialize)]
struct Money(Big);

impl SaveSection for Money {
    const KEY: &'static str = "money";
}

/// What stays when a prestige takes the money and the generators.
#[derive(Resource, Default, Serialize, Deserialize)]
struct Prestige {
    points: u64,
}

impl Prestige {
    /// What all production is multiplied with.
    fn factor(&self) -> f64 {
        1.0 + PRESTIGE_BONUS * self.points as f64
    }
}

impl SaveSection for Prestige {
    const KEY: &'static str = "prestige";
}

/// A cart that follows a path drops coins at every point it passes.
fn deliver(
    passed: On<PathPointPassed>,
    carts: Query<&GlobalTransform, With<PathFollower>>,
    mut effects: Effects,
) {
    if let Ok(place) = carts.get(passed.entity) {
        effects.spawn(COIN_POP, place.translation());
    }
}

/// The ring under the generator the pointer is over.
#[derive(Component)]
struct Ring;

/// A white ring with a clear border, drawn here so the game needs no file for it.
fn ring_image() -> Image {
    use bevy::asset::RenderAssetUsages;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

    const SIZE: u32 = 128;
    let mut data = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let place = (Vec2::new(x as f32, y as f32) + 0.5) / SIZE as f32 * 2.0 - 1.0;
            let alpha = ((1.0 - (place.length() - 0.8).abs() / 0.08) * 4.0).clamp(0.0, 1.0);
            data.extend([255, 255, 255, (alpha * 255.0) as u8]);
        }
    }
    let size = Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 };
    let format = TextureFormat::Rgba8UnormSrgb;
    Image::new(size, TextureDimension::D2, data, format, RenderAssetUsages::default())
}

/// Shows which generator a click would pay.
fn ring(
    hover: On<HoverStarted>,
    generators: Query<&GlobalTransform, With<Generator>>,
    mut images: ResMut<Assets<Image>>,
    mut image: Local<Option<Handle<Image>>>,
    mut commands: Commands,
) {
    if let Ok(place) = generators.get(hover.entity) {
        let image = image.get_or_insert_with(|| images.add(ring_image())).clone();
        let gold = Color::srgb(1.0, 0.8, 0.2);
        commands.spawn_decal(image, place.translation(), Vec2::splat(3.0), gold).insert(Ring);
    }
}

fn unring(_left: On<HoverEnded>, rings: Query<Entity, With<Ring>>, mut commands: Commands) {
    for ring in &rings {
        commands.entity(ring).despawn();
    }
}

/// A click on a generator pays its rate once.
fn earn(
    click: On<Clicked>,
    generators: Query<(&Generator, &Name, &GlobalTransform)>,
    mut money: ResMut<Money>,
    mut effects: Effects,
) {
    let Ok((generator, name, place)) = generators.get(click.entity) else {
        return;
    };
    money.0 += generator.rate;
    effects.spawn(CLICK_BURST, click.position.unwrap_or(place.translation()));
    effects.spawn(COIN_POP, place.translation());
    info!("{name} paid {}, now {}", generator.rate, money.0.short());
}

fn grab_cursor(
    actions: Res<Actions>,
    mut cursor: Single<&mut CursorOptions, With<PrimaryWindow>>,
) {
    // the left button clicks things in the world
    if actions.just_pressed(GRAB) {
        cursor.grab_mode = CursorGrabMode::Locked;
        cursor.visible = false;
    }
    if actions.just_pressed(RELEASE) {
        cursor.grab_mode = CursorGrabMode::None;
        cursor.visible = true;
    }
}

fn look(
    actions: Res<Actions>,
    time: Res<Time>,
    cursor: Single<&CursorOptions, With<PrimaryWindow>>,
    mut camera: Single<&mut CameraInput>,
) {
    // a stick turns at a rate, up looks up
    let stick = actions.stick(LOOK_STICK) * TURN * time.delta_secs();
    let mut turned = Vec2::new(stick.x, -stick.y);
    if cursor.grab_mode != CursorGrabMode::None {
        turned += actions.stick(LOOK_MOUSE) * LOOK;
    }
    if turned != Vec2::ZERO {
        camera.rotate += turned;
    }
}

fn walk(
    actions: Res<Actions>,
    camera: Single<&Transform, With<Camera3d>>,
    mut player: Single<&mut MoveIntent, With<Player>>,
) {
    // a stick held half way walks half as fast
    player.direction = camera_relative(&camera, actions.stick(MOVE));
    player.sprint = actions.pressed(RUN_FAST);
    player.jump |= actions.just_pressed(JUMP_UP);
}
