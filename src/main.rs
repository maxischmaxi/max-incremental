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

use std::path::PathBuf;

use avian3d::prelude::*;
use bevy::picking::mesh_picking::MeshPickingCamera;
use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use mge_runtime::prelude::*;
use mge_runtime::num::duration;
use mge_save::{
    BeforeReset, OfflineProgress, OfflineSettings, SaveAppExt, SaveExported, SavePlugin, Saves,
};

mod economy;

use economy::*;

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
/// The save sections an ascension takes away on top.
const PRESTIGE_STATE: &str = "prestige";
/// Sound cues of the world. A world without them is silent.
const MUSIC: &str = "music";
const PURCHASE: &str = "purchase";
// effects of the world, one without them shows nothing
const CLICK_BURST: &str = "click_burst";
const COIN_POP: &str = "coin_pop";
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
    /// What a click pays, before the upgrades.
    rate: f64,
    /// The row of the table `generators` it stands for: it shows up once one
    /// of them is owned, and pays what one of them makes.
    row: String,
    /// The entity that receives the money.
    target: Option<Entity>,
}

/// Where the volumes are kept.
#[derive(Resource)]
struct VolumeFile(std::path::PathBuf);

/// Where the language the player picked is kept.
#[derive(Resource)]
struct LanguageFile(std::path::PathBuf);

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
        ..default()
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
    .register_table_row::<UpgradeRow>()
    .init_resource::<Generators>()
    .init_resource::<economy::Budget>()
    .init_resource::<Upgrades>()
    .init_resource::<SaveText>()
    .init_resource::<Page>()
    .save_resource_in::<Owned>(RUN_STATE)
    .save_resource_in::<Bought>(RUN_STATE)
    .save_resource_in::<Prestige>(PRESTIGE_STATE)
    .save_resource::<Ascension>()
    .add_systems(Startup, setup.run_if(not(resource_exists::<LaunchFailed>)))
    .add_systems(Startup, pick_language)
    .add_systems(Update, (grab_cursor, look, walk))
    .add_systems(Update, read_tables.run_if(on_message::<TableChanged>))
    .add_systems(Update, load_save)
    .add_systems(Update, (work, build, settle, reveal, turn_page))
    .add_systems(
        Update,
        (
            (buy, volume, language, prestige, save_text, grant),
            restat_all,
            (welcome, produce, show_hud),
        )
            .chain(),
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
    #[cfg(feature = "dev")]
    tryout::plugin(&mut app);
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

/// Plays a script in place of a player, to look at a state of the game
/// without clicking the way there. `MAX_TRYOUT` holds the steps, split by
/// spaces, one is done every quarter of a second from the third second on:
///
/// `MAX_TRYOUT="money=1e7 buy=cursor buy_upgrade=cursor_auto tab=1 wait=2 shot=/tmp/hud.png quit"`
///
/// `money=` sets the money, `tab=` opens a page of the hud, `wait=` takes
/// seconds, `shot=` writes a picture of the window, `quit` ends the game and
/// every other `name=argument` is sent as an action of the interface.
#[cfg(feature = "dev")]
mod tryout {
    use std::collections::VecDeque;

    use bevy::prelude::*;
    use bevy::render::view::window::screenshot::{Screenshot, save_to_disk};
    use mge_runtime::prelude::*;

    use super::{Money, Page};

    /// Seconds before the first step: the save is loaded by then.
    const START: f32 = 3.0;
    const PACE: f32 = 0.25;

    #[derive(Resource)]
    struct Script {
        steps: VecDeque<String>,
        wait: f32,
    }

    pub fn plugin(app: &mut App) {
        let Ok(script) = std::env::var("MAX_TRYOUT") else {
            return;
        };
        app.insert_resource(Script {
            steps: script.split_whitespace().map(str::to_owned).collect(),
            wait: START,
        })
        .add_systems(Update, play);
    }

    fn play(
        time: Res<Time>,
        mut script: ResMut<Script>,
        mut money: ResMut<Money>,
        mut page: ResMut<Page>,
        mut actions: MessageWriter<UiAction>,
        mut exit: MessageWriter<AppExit>,
        mut commands: Commands,
    ) {
        script.wait -= time.delta_secs();
        if script.wait > 0.0 {
            return;
        }
        let Some(step) = script.steps.pop_front() else {
            return;
        };
        script.wait = PACE;
        let (name, argument) = step.split_once('=').unwrap_or((&step, ""));
        info!("tryout: {step}");
        match name {
            "money" => money.0 = argument.parse().map(Big::from_f64).unwrap_or(money.0),
            "tab" => page.0 = argument.parse().unwrap_or(0),
            "wait" => script.wait = argument.parse().unwrap_or(1.0),
            "shot" => {
                let path = argument.to_owned();
                commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path));
            }
            "quit" => {
                exit.write(AppExit::Success);
            }
            _ => {
                actions.write(UiAction {
                    name: name.to_owned(),
                    argument: argument.to_owned(),
                    value: 0.0,
                    item: argument.to_owned(),
                });
            }
        }
    }
}

/// What the game does with Steam. Without Steam every call does nothing.
#[cfg(feature = "steam")]
mod on_steam {
    use bevy::prelude::*;
    use mge_save::SaveClock;
    use mge_steam::Steam;

    use super::{Ascension, Bought, Money, Owned, Prestige, Upgrades, automated};

    /// The id of the game on Steam, from `MAX_STEAM_APP_ID` when it is
    /// built. Without one it is the test app of Valve.
    pub const APP_ID: u32 = match option_env!("MAX_STEAM_APP_ID") {
        Some(id) => number(id),
        None => 480,
    };

    const fn number(text: &str) -> u32 {
        let digits = text.as_bytes();
        assert!(!digits.is_empty(), "MAX_STEAM_APP_ID is empty");
        let mut value = 0;
        let mut at = 0;
        while at < digits.len() {
            assert!(digits[at].is_ascii_digit(), "MAX_STEAM_APP_ID is not a number");
            value = value * 10 + (digits[at] - b'0') as u32;
            at += 1;
        }
        value
    }

    // the API names on the Steamworks site
    const FIRST_GENERATOR: &str = "first_generator";
    const HUNDRED_GENERATORS: &str = "hundred_generators";
    const FIRST_MILLION: &str = "first_million";
    const FIRST_PRESTIGE: &str = "first_prestige";
    const FIRST_UPGRADE: &str = "first_upgrade";
    const FIRST_AUTOBUYER: &str = "first_autobuyer";
    const FIRST_STAR: &str = "first_star";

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
        bought: Res<Bought>,
        upgrades: Res<Upgrades>,
        ascension: Res<Ascension>,
    ) {
        if bought.is_changed() && !bought.0.is_empty() {
            steam.unlock(FIRST_UPGRADE);
            if !automated(&upgrades.0, &bought).is_empty() {
                steam.unlock(FIRST_AUTOBUYER);
            }
        }
        if ascension.is_changed() && ascension.stars > 0 {
            steam.unlock(FIRST_STAR);
        }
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

/// Follows the tables, also while the editor saves them.
fn read_tables(tables: Tables, mut generators: ResMut<Generators>, mut upgrades: ResMut<Upgrades>) {
    read_rows(&tables, &mut generators, &mut upgrades);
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
    info!("{} upgrades", upgrades.0.len());
}

fn read_rows(tables: &Tables, generators: &mut Generators, upgrades: &mut Upgrades) {
    let rows = tables.rows::<GeneratorRow>("generators");
    generators.0 = rows.into_iter().map(|(_, row)| row).collect();
    // a world without upgrades has none
    let rows = tables.rows::<UpgradeRow>("upgrades");
    upgrades.0 = rows.into_iter().map(|(_, row)| row).collect();
}

/// Loads the save once the world and its tables are there: the time away is
/// worth nothing before the rates are known. A first start finds no save and
/// begins with the defaults.
fn load_save(
    active: Option<Res<ActiveWorld>>,
    worlds: Res<Assets<MgeWorld>>,
    tables: Tables,
    mut generators: ResMut<Generators>,
    mut upgrades: ResMut<Upgrades>,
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
    read_rows(&tables, &mut generators, &mut upgrades);
    saves.load(SLOT);
}

/// The buttons that reset: prestige and ascension, and the one that closes
/// the welcome.
fn prestige(
    mut actions: MessageReader<UiAction>,
    money: Res<Money>,
    prestige: Res<Prestige>,
    mut saves: Saves,
    mut ui: Ui,
) {
    for action in actions.read() {
        match action.name.as_str() {
            "prestige" if points_for(money.0) > 0 => saves.reset(RUN_STATE),
            "ascend" if stars_for(prestige.points) > 0 => {
                saves.reset(RUN_STATE);
                saves.reset(PRESTIGE_STATE);
            }
            "welcome_done" => ui.hide(WELCOME),
            _ => {}
        }
    }
}

/// Pays what a reset is worth while the old state is still there.
fn grant(
    mut resets: MessageReader<BeforeReset>,
    money: Res<Money>,
    mut prestige: ResMut<Prestige>,
    mut ascension: ResMut<Ascension>,
) {
    let resets: Vec<_> = resets.read().map(|reset| reset.group.clone()).collect();
    // an ascension pays for the points, not for the money of the run
    if resets.iter().any(|group| group == PRESTIGE_STATE) {
        let stars = stars_for(prestige.points);
        ascension.stars += stars;
        info!("ascension: {stars} stars, now {}", ascension.stars);
    } else if resets.iter().any(|group| group == RUN_STATE) {
        let points = points_for(money.0);
        prestige.points += points;
        info!("prestige: {points} points, now {}", prestige.points);
    }
}

/// Keeps the stats in step with what was bought and what the resets left.
fn restat_all(
    upgrades: Res<Upgrades>,
    bought: Res<Bought>,
    prestige: Res<Prestige>,
    ascension: Res<Ascension>,
    mut stats: ResMut<Stats>,
) {
    if upgrades.is_changed()
        || bought.is_changed()
        || prestige.is_changed()
        || ascension.is_changed()
    {
        restat(&mut stats, &upgrades.0, &bought, &prestige, &ascension);
    }
}

/// Credits the time away and tells the player what it made.
fn welcome(
    mut away: MessageReader<OfflineProgress>,
    shop: Shop,
    mut owned: ResMut<Owned>,
    mut money: ResMut<Money>,
    mut budget: ResMut<economy::Budget>,
    mut values: ResMut<UiValues>,
    mut ui: Ui,
) {
    for away in away.read().filter(|away| away.seconds > 0.0) {
        let before = money.0;
        let automated = automated(&shop.upgrades.0, &shop.bought);
        let economy = Economy {
            generators: &shop.generators.0,
            automated: &automated,
            stats: &shop.stats,
        };
        let seconds = away.seconds * away.efficiency;
        let built = economy.away(&mut money.0, &mut budget.0, &mut owned, seconds);
        // what the autobuyers spent is not a loss to show
        let gained = if money.0 > before { money.0 - before } else { Big::ZERO };
        values.set("offline_gold", gained);
        values.set("offline_built", built);
        values.set("offline_any_built", built > 0);
        values.set("offline_time", duration(away.seconds));
        values.set("offline_capped", away.capped);
        info!(
            "away for {}, credited {}, {built} bought themselves",
            duration(away.away),
            duration(away.seconds)
        );
        if !ui.is_shown(WELCOME) {
            ui.push(WELCOME);
        }
    }
}

/// The buy buttons of the hud.
fn buy(
    mut actions: MessageReader<UiAction>,
    generators: Res<Generators>,
    upgrades: Res<Upgrades>,
    mut owned: ResMut<Owned>,
    mut bought: ResMut<Bought>,
    mut money: ResMut<Money>,
    mut audio: Audio,
) {
    for action in actions.read() {
        let cost = match action.name.as_str() {
            "buy" => (generators.0.iter())
                .find(|row| row.id == action.argument)
                .map(|row| row.base_cost.at(owned.of(&row.id))),
            "buy_upgrade" => (upgrades.0.iter())
                .find(|row| row.id == action.argument && !bought.0.contains(&row.id))
                .map(|row| row.cost),
            _ => None,
        };
        let Some(cost) = cost.filter(|cost| money.0 >= *cost) else {
            continue;
        };
        money.0 -= cost;
        if action.name == "buy" {
            *owned.0.entry(action.argument.clone()).or_default() += 1;
        } else {
            bought.0.insert(action.argument.clone());
        }
        audio.play_optional(PURCHASE);
    }
}

/// What the player wrote into the field for a save, and what came of it.
#[derive(Resource, Default)]
struct SaveText {
    written: String,
    /// A key of the texts, empty while there is nothing to say.
    note: String,
}

/// The save as a line of text: the game writes it into the field, or takes
/// over what the player put there.
fn save_text(
    mut actions: MessageReader<UiAction>,
    mut exported: MessageReader<SaveExported>,
    mut text: ResMut<SaveText>,
    mut saves: Saves,
) {
    for action in actions.read() {
        match action.name.as_str() {
            "save_typed" => text.written = action.argument.clone(),
            "save_export" => saves.export_text(),
            "save_import" => {
                text.note = match saves.import_text(text.written.trim()) {
                    Ok(()) => "#save.imported".into(),
                    Err(error) => {
                        warn!("the text is no save: {error}");
                        "#save.refused".into()
                    }
                };
            }
            _ => {}
        }
    }
    for exported in exported.read() {
        text.written = exported.text.clone();
        text.note = "#save.exported".into();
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

/// What a step of the economy reads besides the money and what is owned.
#[derive(bevy::ecs::system::SystemParam)]
struct Shop<'w> {
    generators: Res<'w, Generators>,
    upgrades: Res<'w, Upgrades>,
    bought: Res<'w, Bought>,
    stats: Res<'w, Stats>,
}

fn produce(
    shop: Shop,
    mut owned: ResMut<Owned>,
    mut money: ResMut<Money>,
    mut budget: ResMut<economy::Budget>,
    time: Res<Time>,
) {
    let automated = automated(&shop.upgrades.0, &shop.bought);
    let economy = Economy {
        generators: &shop.generators.0,
        automated: &automated,
        stats: &shop.stats,
    };
    // only what bought something counts as changed
    let (mut now, mut have) = (money.0, owned.bypass_change_detection().clone());
    if economy.step(&mut now, &mut budget.0, &mut have, time.delta_secs_f64()) > 0 {
        *owned = have;
    }
    money.0 = now;
}

/// What the player has, for the hud.
#[derive(bevy::ecs::system::SystemParam)]
struct Books<'w> {
    owned: Res<'w, Owned>,
    money: Res<'w, Money>,
    prestige: Res<'w, Prestige>,
    ascension: Res<'w, Ascension>,
}

/// The page of the hud that is open, by its place among the tabs.
#[derive(Resource, Default)]
struct Page(u32);

/// A tab was pressed. The game keeps the page, so it can open one as well.
fn turn_page(
    mut actions: MessageReader<UiAction>,
    mut page: ResMut<Page>,
    mut values: ResMut<UiValues>,
) {
    for action in actions.read().filter(|action| action.name == "tab") {
        page.0 = action.value as u32;
    }
    if page.is_changed() {
        values.set("tab", page.0);
    }
}

/// Hands the hud what it shows.
fn show_hud(
    shop: Shop,
    books: Books,
    volumes: Res<AudioSettings>,
    texts: Res<Texts>,
    save: Res<SaveText>,
    mut values: ResMut<UiValues>,
) {
    let Shop { generators, upgrades, bought, stats } = shop;
    let Books { owned, money, prestige, ascension } = books;
    values.set("language_name", native_name(texts.language()));
    values.set("many_languages", texts.languages().len() > 1);
    values.set("volume_master", volumes.master);
    values.set("volume_music", volumes.music);
    values.set("volume_effects", volumes.effects);
    values.set("save_text", save.written.as_str());
    // the note is a key of the texts
    values.set("save_note", &*texts.resolve(&save.note));
    values.set("money", money.0);
    values.set("rate", rate(&generators.0, &owned, &stats));
    values.set("prestige", prestige.points);
    values.set("prestige_bonus", PRESTIGE_BONUS * prestige.points as f64);
    values.set("prestige_gain", points_for(money.0));
    values.set("can_prestige", points_for(money.0) > 0);
    values.set("stars", ascension.stars);
    values.set("star_factor", STAR_FACTOR.powf(ascension.stars as f64));
    values.set("star_gain", stars_for(prestige.points));
    values.set("can_ascend", stars_for(prestige.points) > 0);
    // the second layer shows up once it is in reach
    values.set("knows_stars", ascension.stars > 0 || prestige.points > 0);
    let buys_itself = automated(&upgrades.0, &bought);
    let rows = generators.0.iter().filter(|row| {
        // what was bought stays, the rest shows up once it is in reach
        owned.of(&row.id) > 0 || money.0 >= row.unlock_at
    });
    let items = rows.map(|row| {
        let have = owned.of(&row.id);
        let cost = row.base_cost.at(have);
        UiItem::new(row.id.as_str())
            .with("name", &*texts.resolve(&row.name))
            .with("count", have)
            .with("production", made_by(row, 1, &stats))
            .with("affordable", money.0 >= cost)
            .with("automated", buys_itself.contains(&row.id.as_str()))
            .with("cost", cost)
    });
    values.set_list("generators", items.collect());
    let rows = (upgrades.0.iter())
        .filter(|row| !bought.0.contains(&row.id) && money.0 >= row.unlock_at);
    let items = rows.map(|row| {
        UiItem::new(row.id.as_str())
            // the table names keys of the texts
            .with("name", &*texts.resolve(&row.name))
            .with("note", &*texts.resolve(&row.note))
            .with("affordable", money.0 >= row.cost)
            .with("cost", row.cost)
    });
    values.set_list("upgrades", items.collect());
    values.set("upgrades_bought", bought.0.len() as u64);
    values.set("upgrades_all", upgrades.0.len() as u64);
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

/// A click on a generator pays its rate once, with what the upgrades add.
fn earn(
    click: On<Clicked>,
    generators: Query<(&Generator, &Name, &GlobalTransform)>,
    stats: Res<Stats>,
    mut money: ResMut<Money>,
    mut effects: Effects,
) {
    let Ok((generator, name, place)) = generators.get(click.entity) else {
        return;
    };
    let paid = stats.value(CLICK, Big::from(generator.rate));
    money.0 += paid;
    effects.spawn(CLICK_BURST, click.position.unwrap_or(place.translation()));
    effects.spawn(COIN_POP, place.translation());
    info!("{name} paid {}, now {}", paid.short(), money.0.short());
}

/// What the game put on a marker for the generators bought.
#[derive(Component)]
struct Building {
    /// The marker it stands on.
    site: Entity,
    count: u64,
    /// How far the ground is above the marker.
    ground: f32,
}

/// On a building that has not found the ground under its marker yet.
#[derive(Component)]
struct Unsettled;

/// How tall a building of this many generators is.
fn height(count: u64) -> f32 {
    1.0 + (count as f32).log2().max(0.0) * 0.6
}

/// A marker of the kind `building` that is named after a generator gets a
/// building once one is owned, and the building grows with their number. A
/// click on it pays what one of them makes in a second.
fn build(
    generators: Res<Generators>,
    owned: Res<Owned>,
    sites: Query<(Entity, &Marker, &Name)>,
    mut buildings: Query<(Entity, &mut Building, &mut Transform)>,
    (mut meshes, mut materials): (ResMut<Assets<Mesh>>, ResMut<Assets<StandardMaterial>>),
    mut commands: Commands,
    mut seen: Local<usize>,
) {
    let count = sites.iter().len();
    if !owned.is_changed() && !generators.is_changed() && *seen == count {
        return;
    }
    *seen = count;
    for (site, marker, name) in &sites {
        let row = (generators.0.iter().enumerate())
            .find(|(_, row)| marker.kind == BUILDING && row.id == name.as_str());
        let Some((index, row)) = row else {
            continue;
        };
        let have = owned.of(&row.id);
        let built = buildings.iter_mut().find(|(_, building, _)| building.site == site);
        match built {
            Some((entity, _, _)) if have == 0 => commands.entity(entity).despawn(),
            Some((_, mut building, mut transform)) if building.count != have => {
                building.count = have;
                transform.scale.y = height(have);
                transform.translation.y = building.ground + height(have) / 2.0;
            }
            None if have > 0 => {
                // every generator has its own colour, around the wheel
                let hue = index as f32 * 360.0 / generators.0.len().max(1) as f32;
                commands.spawn((
                    Building { site, count: have, ground: 0.0 },
                    Unsettled,
                    Generator {
                        rate: row.production.to_f64(),
                        row: row.id.clone(),
                        target: None,
                    },
                    Interactable::default(),
                    Name::new(row.name.clone()),
                    Mesh3d(meshes.add(Cuboid::new(1.6, 1.0, 1.6))),
                    MeshMaterial3d(materials.add(Color::hsl(hue, 0.55, 0.55))),
                    Transform::from_xyz(0.0, height(have) / 2.0, 0.0)
                        .with_scale(Vec3::new(1.0, height(have), 1.0)),
                    ChildOf(site),
                ));
            }
            _ => {}
        }
    }
}

/// Stands a new building on the ground below or above its marker, so a
/// marker does not have to be placed to the centimetre. It waits for the
/// ground to have its collider.
fn settle(
    spatial: SpatialQuery,
    sites: Query<&GlobalTransform>,
    mut buildings: Query<(Entity, &mut Building, &mut Transform), With<Unsettled>>,
    mut commands: Commands,
) {
    /// How far above and below the marker the ground is looked for.
    const REACH: f32 = 50.0;
    for (entity, mut building, mut transform) in &mut buildings {
        let Ok(site) = sites.get(building.site) else {
            continue;
        };
        let from = site.translation() + Vec3::Y * REACH;
        let filter = SpatialQueryFilter::default();
        let Some(hit) = spatial.cast_ray(from, Dir3::NEG_Y, REACH * 2.0, true, &filter) else {
            continue;
        };
        building.ground = REACH - hit.distance;
        transform.translation.y = building.ground + height(building.count) / 2.0;
        commands.entity(entity).remove::<Unsettled>();
    }
}

/// A generator of the map that stands for a row is there once one is owned.
fn reveal(
    owned: Res<Owned>,
    mut placed: Query<(&Generator, &mut Visibility), Without<Building>>,
) {
    for (generator, mut visibility) in &mut placed {
        if generator.row.is_empty() {
            continue;
        }
        let wanted = if owned.of(&generator.row) > 0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *visibility != wanted {
            *visibility = wanted;
        }
    }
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
