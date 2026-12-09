//! The numbers of the game: what is made, what is bought and what a reset
//! pays. Nothing here reads the time or the world, so the hours a player was
//! away run through the same steps as a frame.

use std::collections::{BTreeSet, HashMap};

use bevy::prelude::*;
use mge_runtime::prelude::*;
use mge_save::SaveSection;
use serde::{Deserialize, Serialize};

/// Money the first prestige point costs.
pub const PRESTIGE_AT: f64 = 1e6;
/// Production each prestige point adds, as a share.
pub const PRESTIGE_BONUS: f64 = 0.1;
/// Prestige points the first star costs.
pub const STAR_AT: f64 = 25.0;
/// What each star multiplies all production with.
pub const STAR_FACTOR: f64 = 2.0;
/// The share of what is earned the autobuyers may spend: the rest stays for
/// what the player wants to buy, also a pile saved up is never touched.
pub const AUTOBUY_SHARE: f64 = 0.1;
/// Steps the time away is run in at most.
pub const AWAY_STEPS: u32 = 1000;

/// The stat all production goes through, `production/<id>` is one generator.
pub const PRODUCTION: &str = "production";
/// The stat of what a click on a generator of the world pays.
pub const CLICK: &str = "click";

/// A row of the table `generators`, balanced in the data workspace of the editor.
#[derive(Reflect, Default, Clone, Debug)]
#[reflect(Default)]
pub struct GeneratorRow {
    /// Filled with the id of the row.
    pub id: String,
    pub name: String,
    /// What the next one costs, by how many are owned.
    pub base_cost: Growth,
    /// Units per second of one.
    pub production: Big,
    /// Money that has to be owned before it shows up.
    pub unlock_at: Big,
}

/// A row of the table `upgrades`: bought once, it changes stats for the rest
/// of the run.
#[derive(Reflect, Default, Clone, Debug)]
#[reflect(Default)]
pub struct UpgradeRow {
    /// Filled with the id of the row.
    pub id: String,
    pub name: String,
    /// What it does, for the player.
    pub note: String,
    pub cost: Big,
    /// On `production`, `production/<generator>` or `click`.
    pub effects: Vec<Modifier>,
    /// Money that has to be owned before it shows up.
    pub unlock_at: Big,
    /// The id of a generator that buys itself from then on.
    pub automates: String,
}

/// The generators the game knows, as the table lists them.
#[derive(Resource, Default)]
pub struct Generators(pub Vec<GeneratorRow>);

/// The upgrades the game knows. A world without the table has none.
#[derive(Resource, Default)]
pub struct Upgrades(pub Vec<UpgradeRow>);

/// How many of each generator were bought, by the id of its row.
#[derive(Resource, Default, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Owned(pub HashMap<String, u64>);

impl SaveSection for Owned {
    const KEY: &'static str = "owned";
}

impl Owned {
    pub fn of(&self, id: &str) -> u64 {
        self.0.get(id).copied().unwrap_or(0)
    }
}

/// The upgrades of this run, by the id of their row.
#[derive(Resource, Default, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Bought(pub BTreeSet<String>);

impl SaveSection for Bought {
    const KEY: &'static str = "upgrades";
}

/// What the player owns.
#[derive(Resource, Default, Serialize, Deserialize)]
pub struct Money(pub Big);

/// What the autobuyers may still spend. Not saved: after a load they start
/// from nothing and wait for what comes in.
#[derive(Resource, Debug, Clone, Copy, Default)]
pub struct Budget(pub Big);

impl SaveSection for Money {
    const KEY: &'static str = "money";
}

/// What stays when a prestige takes the money, the generators and the upgrades.
#[derive(Resource, Default, Serialize, Deserialize)]
pub struct Prestige {
    pub points: u64,
}

impl SaveSection for Prestige {
    const KEY: &'static str = "prestige";
}

/// What stays when an ascension takes the prestige points as well.
#[derive(Resource, Default, Serialize, Deserialize)]
pub struct Ascension {
    pub stars: u64,
}

impl SaveSection for Ascension {
    const KEY: &'static str = "ascension";
}

/// The prestige points this much money is worth.
pub fn points_for(money: Big) -> u64 {
    // a ratio stops at one, and money has no end
    let share = money / Big::from(PRESTIGE_AT);
    if share >= Big::from(1.0) { share.sqrt().to_f64() as u64 } else { 0 }
}

/// The stars this many prestige points are worth.
pub fn stars_for(points: u64) -> u64 {
    let share = points as f64 / STAR_AT;
    if share >= 1.0 { share.sqrt() as u64 } else { 0 }
}

/// Puts everything that changes a stat into `stats`: the upgrades of the run
/// and what the resets left.
pub fn restat(
    stats: &mut Stats,
    upgrades: &[UpgradeRow],
    bought: &Bought,
    prestige: &Prestige,
    ascension: &Ascension,
) {
    stats.clear();
    for row in upgrades.iter().filter(|row| bought.0.contains(&row.id)) {
        stats.set(&format!("upgrade/{}", row.id), &row.effects, 1);
    }
    let bonus = Modifier::new(PRODUCTION, ModOp::Increase, Big::from(PRESTIGE_BONUS));
    stats.set("prestige", &[bonus], prestige.points);
    let factor = Modifier::new(PRODUCTION, ModOp::More, Big::from(STAR_FACTOR));
    stats.set("ascension", &[factor], ascension.stars);
}

/// What `owned` of a generator make per second.
pub fn made_by(row: &GeneratorRow, owned: u64, stats: &Stats) -> Big {
    let stat = format!("{PRODUCTION}/{}", row.id);
    stats.value(&stat, row.production * owned as f64)
}

/// What all bought generators make per second.
pub fn rate(generators: &[GeneratorRow], owned: &Owned, stats: &Stats) -> Big {
    (generators.iter()).fold(Big::ZERO, |sum, row| {
        sum + made_by(row, owned.of(&row.id), stats)
    })
}

/// The generators that buy themselves.
pub fn automated<'a>(upgrades: &'a [UpgradeRow], bought: &Bought) -> Vec<&'a str> {
    (upgrades.iter())
        .filter(|row| !row.automates.is_empty() && bought.0.contains(&row.id))
        .map(|row| row.automates.as_str())
        .collect()
}

/// Lets the automated generators buy what their `budget` pays for, it is
/// spent and never more than the money. Answers with how many were bought.
pub fn autobuy(
    money: &mut Big,
    budget: &mut Big,
    owned: &mut Owned,
    generators: &[GeneratorRow],
    automated: &[&str],
) -> u64 {
    let mut bought = 0;
    for row in generators.iter().filter(|row| automated.contains(&row.id.as_str())) {
        let have = owned.of(&row.id);
        if have == 0 && *money < row.unlock_at {
            continue;
        }
        let can = if *budget < *money { *budget } else { *money };
        let (count, cost) = row.base_cost.affordable(have, can);
        // what costs nothing is not worth counting
        if count == 0 || cost.is_zero() {
            continue;
        }
        *money -= cost;
        *budget -= cost;
        *owned.0.entry(row.id.clone()).or_default() += count;
        bought += count;
    }
    bought
}

/// Everything a step of the economy reads.
pub struct Economy<'a> {
    pub generators: &'a [GeneratorRow],
    pub automated: &'a [&'a str],
    pub stats: &'a Stats,
}

impl Economy<'_> {
    /// Advances by `dt` seconds. Answers with how many generators bought
    /// themselves.
    /// `budget` is what the autobuyers may still spend, a share of every
    /// earning goes into it.
    pub fn step(&self, money: &mut Big, budget: &mut Big, owned: &mut Owned, dt: f64) -> u64 {
        let earned = rate(self.generators, owned, self.stats) * dt;
        *money += earned;
        if self.automated.is_empty() {
            return 0;
        }
        *budget += earned * AUTOBUY_SHARE;
        autobuy(money, budget, owned, self.generators, self.automated)
    }

    /// The time the player was away. Without autobuyers the rate holds for
    /// all of it, with them it is run step by step.
    pub fn away(&self, money: &mut Big, budget: &mut Big, owned: &mut Owned, seconds: f64) -> u64 {
        if self.automated.is_empty() {
            return self.step(money, budget, owned, seconds);
        }
        let mut bought = 0;
        mge_save::simulate(seconds, AWAY_STEPS, |dt| {
            bought += self.step(money, budget, owned, dt)
        });
        bought
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn generator(id: &str, cost: f64, production: f64) -> GeneratorRow {
        GeneratorRow {
            id: id.into(),
            name: id.into(),
            base_cost: Growth::Exponential {
                base: Big::from(cost),
                rate: 1.15,
            },
            production: Big::from(production),
            unlock_at: Big::ZERO,
        }
    }

    fn upgrade(id: &str, effects: Vec<Modifier>, automates: &str) -> UpgradeRow {
        UpgradeRow {
            id: id.into(),
            name: id.into(),
            effects,
            automates: automates.into(),
            ..Default::default()
        }
    }

    fn close(value: Big, wanted: f64) -> bool {
        (value.to_f64() - wanted).abs() <= wanted.abs() * 1e-9
    }

    #[test]
    fn upgrades_and_resets_stack_on_the_rate() {
        let generators = [generator("cursor", 10.0, 1.0), generator("farm", 100.0, 10.0)];
        let upgrades = [
            upgrade(
                "sharp",
                vec![Modifier::new("production/cursor", ModOp::More, Big::from(2.0))],
                "",
            ),
            upgrade(
                "all",
                vec![Modifier::new(PRODUCTION, ModOp::Increase, Big::from(0.5))],
                "",
            ),
        ];
        let mut owned = Owned::default();
        owned.0.insert("cursor".into(), 3);
        owned.0.insert("farm".into(), 1);
        let mut stats = Stats::default();
        let (mut bought, mut prestige, mut ascension) = default();

        restat(&mut stats, &upgrades, &bought, &prestige, &ascension);
        assert!(close(rate(&generators, &owned, &stats), 13.0));

        bought.0.insert("sharp".into());
        restat(&mut stats, &upgrades, &bought, &prestige, &ascension);
        assert!(close(rate(&generators, &owned, &stats), 16.0));

        bought.0.insert("all".into());
        prestige.points = 5;
        restat(&mut stats, &upgrades, &bought, &prestige, &ascension);
        // the shares add up: 1 + 0.5 + 5 * 0.1
        assert!(close(rate(&generators, &owned, &stats), 32.0));

        ascension.stars = 2;
        restat(&mut stats, &upgrades, &bought, &prestige, &ascension);
        assert!(close(rate(&generators, &owned, &stats), 128.0));

        // a prestige takes the upgrades, the rest stays
        bought.0.clear();
        restat(&mut stats, &upgrades, &bought, &prestige, &ascension);
        assert!(close(rate(&generators, &owned, &stats), 13.0 * 1.5 * 4.0));
    }

    #[test]
    fn an_autobuyer_spends_its_budget_and_no_more() {
        let generators = [generator("cursor", 10.0, 1.0), generator("farm", 100.0, 10.0)];
        let mut owned = Owned::default();
        let mut money = Big::from(1000.0);
        let mut budget = Big::from(100.0);
        let bought = autobuy(&mut money, &mut budget, &mut owned, &generators, &["cursor"]);
        // 100 pays for 6 cursors: 10 * (1.15^6 - 1) / 0.15
        assert_eq!(bought, 6);
        assert_eq!(owned.of("cursor"), 6);
        assert_eq!(owned.of("farm"), 0);
        assert!(money >= Big::from(900.0) && money < Big::from(1000.0));
        assert!(budget < Big::from(100.0) && budget >= Big::ZERO);
        // however often it runs, the rest of the money is not touched
        for _ in 0..100 {
            autobuy(&mut money, &mut budget, &mut owned, &generators, &["cursor"]);
        }
        assert_eq!(owned.of("cursor"), 6);
        assert!(money >= Big::from(900.0));
    }

    #[test]
    fn a_pile_saved_up_is_left_to_the_player() {
        // what the testbed saw: an autobuyer bought late took 40% of the money
        let generators = [generator("cursor", 10.0, 1.0)];
        let stats = Stats::default();
        let mut owned = Owned::default();
        owned.0.insert("cursor".into(), 10);
        let economy = Economy {
            generators: &generators,
            automated: &["cursor"],
            stats: &stats,
        };
        let (mut money, mut budget) = (Big::from(1e6), Big::ZERO);
        let mut earned = Big::ZERO;
        for _ in 0..600 {
            let rate = rate(&generators, &owned, &stats);
            earned += rate * 0.1;
            economy.step(&mut money, &mut budget, &mut owned, 0.1);
        }
        // never more than a tenth of what came in went to the autobuyer
        let spent = Big::from(1e6) + earned - money;
        assert!(spent <= earned * AUTOBUY_SHARE, "{spent:?} of {earned:?}");
        assert!(owned.of("cursor") > 10);
    }

    #[test]
    fn what_is_not_in_reach_is_not_bought() {
        let mut far = generator("bank", 1.0, 1.0);
        far.unlock_at = Big::from(1e6);
        let mut owned = Owned::default();
        let mut money = Big::from(1000.0);
        let mut budget = Big::from(1000.0);
        assert_eq!(autobuy(&mut money, &mut budget, &mut owned, &[far], &["bank"]), 0);
        assert_eq!(money, Big::from(1000.0));
    }

    #[test]
    fn the_time_away_buys_as_well() {
        let generators = [generator("cursor", 10.0, 1.0)];
        let stats = Stats::default();
        let mut owned = Owned::default();
        owned.0.insert("cursor".into(), 1);

        // nothing buys: an hour is an hour of the rate
        let plain = Economy {
            generators: &generators,
            automated: &[],
            stats: &stats,
        };
        let mut money = Big::ZERO;
        let mut budget = Big::ZERO;
        assert_eq!(plain.away(&mut money, &mut budget, &mut owned.clone(), 3600.0), 0);
        assert!(close(money, 3600.0));

        let buying = Economy {
            generators: &generators,
            automated: &["cursor"],
            stats: &stats,
        };
        let mut money = Big::ZERO;
        let bought = buying.away(&mut money, &mut budget, &mut owned, 3600.0);
        assert!(bought > 0);
        assert_eq!(owned.of("cursor"), 1 + bought);
        // and what was bought made money for the rest of the time
        assert!(money > Big::from(3600.0));
    }

    #[test]
    fn resets_pay_by_the_root() {
        assert_eq!(points_for(Big::from(9e5)), 0);
        assert_eq!(points_for(Big::from(1e6)), 1);
        assert_eq!(points_for(Big::from(1e8)), 10);
        assert_eq!(stars_for(24), 0);
        assert_eq!(stars_for(25), 1);
        assert_eq!(stars_for(100), 2);
    }
}
