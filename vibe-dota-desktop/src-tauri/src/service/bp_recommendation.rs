//! Draft recommendation state and scoring logic.
//!
//! The base score combines a candidate hero's global strength with the threat
//! reduction it provides against the currently selected enemy lineup. Player
//! hero-pool data can then adjust that score from three perspectives: the
//! picking player's own performance, teammates' performance with the hero,
//! and opponents' performance against the hero.

use serde::de::IntoDeserializer;

use crate::service::database::get_hero_ids;
use crate::service::player::{OneHeroInPool, Player};
use crate::service::winrate::{
    calculate_smoothed_winrate_meta, raw_winrate, smoothed_winrate, smoothed_winrate_counter,
};
use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Mutex;

#[derive(Default)]
/// Owns all active BP sessions. Each `pool_id` identifies one independent draft.
pub(crate) struct BpPoolState {
    pools: Mutex<HashMap<String, BpPool>>,
}

impl BpPoolState {
    pub(crate) fn create(&self, pool_id: String, rank_bucket: [bool; 8]) -> Result<(), String> {
        let mut pools = self.pools.lock().map_err(|error| error.to_string())?;

        if pools.contains_key(&pool_id) {
            return Err("BP pool already exists.".to_string());
        }

        pools.insert(pool_id, BpPool::new(rank_bucket)?);
        Ok(())
    }

    pub(crate) fn reset(&self, pool_id: &str, rank_bucket: [bool; 8]) -> Result<(), String> {
        let mut pools = self.pools.lock().map_err(|error| error.to_string())?;
        let pool = pools
            .get_mut(pool_id)
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        pool.reset(rank_bucket);
        Ok(())
    }

    pub(crate) fn select_hero(
        &self,
        pool_id: &str,
        hero_id: i32,
        team: &str,
        position: usize,
    ) -> Result<(), String> {
        let mut pools = self.pools.lock().map_err(|error| error.to_string())?;
        let pool = pools
            .get_mut(pool_id)
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        pool.select_hero(hero_id, team, position)
    }

    pub(crate) fn add_player(
        &self,
        pool_id: &str,
        account_id: i32,
        hero_pool: &[OneHeroInPool],
        team: &str,
    ) -> Result<(), String> {
        let mut pools = self.pools.lock().map_err(|error| error.to_string())?;
        let pool = pools
            .get_mut(pool_id)
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        pool.add_player(account_id, hero_pool, team)
    }

    pub(crate) fn remove_player(
        &self,
        pool_id: &str,
        account_id: i32,
        team: &str,
    ) -> Result<(), String> {
        let mut pools = self.pools.lock().map_err(|error| error.to_string())?;
        let pool = pools
            .get_mut(pool_id)
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        pool.remove_player(account_id, team)
    }

    pub(crate) fn sorted_choices(
        &self,
        pool_id: &str,
        team: &str,
        position: usize,
        player_id: i32,
        mode: [bool; 3],
    ) -> Result<Vec<(HeroScore, f64)>, String> {
        let pools = self.pools.lock().map_err(|error| error.to_string())?;
        let pool = pools
            .get(pool_id)
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        pool.sorted_choices(team, position, player_id, mode)
    }

    pub(crate) fn unpick_hero(
        &self,
        pool_id: &str,
        team: &str,
        position: usize,
    ) -> Result<(), String> {
        let mut pools = self.pools.lock().map_err(|error| error.to_string())?;
        let pool = pools
            .get_mut(pool_id)
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        pool.unpick_hero(team, position)
    }

    pub(crate) fn remove(&self, pool_id: &str) -> Result<(), String> {
        let mut pools = self.pools.lock().map_err(|error| error.to_string())?;
        pools.remove(pool_id);
        Ok(())
    }
}

struct BpPool {
    /// Selected heroes, indexed logically by `HeroScore::position`.
    radiant: Vec<HeroScore>,
    dire: Vec<HeroScore>,

    /// Rank brackets included when reading global and matchup statistics.
    rank_bucket: [bool; 8],

    /// Player-specific hero data keyed by account ID.
    radiant_player_pool: HashMap<i32, PlayerHeroPool>,
    dire_player_pool: HashMap<i32, PlayerHeroPool>,

    /// Raw global win rate for every hero under the selected rank buckets.
    global_winrate_map: HashMap<i32, f64>,
}

impl BpPool {
    fn new(rank_bucket: [bool; 8]) -> Result<Self, String> {
        let mut res = Self {
            radiant: Vec::new(),
            dire: Vec::new(),
            rank_bucket,
            radiant_player_pool: HashMap::new(),
            dire_player_pool: HashMap::new(),
            global_winrate_map: get_raw_global_winrate_map(&rank_bucket)?,
        };
        res.add_player(0, &[], "radiant")?;
        res.add_player(0, &[], "dire")?;
        Ok(res)
    }

    fn reset(&mut self, rank_bucket: [bool; 8]) -> Result<(), String> {
        self.rank_bucket = rank_bucket;
        self.radiant.clear();
        self.dire.clear();
        self.radiant_player_pool.clear();
        self.dire_player_pool.clear();
        self.global_winrate_map = get_raw_global_winrate_map(&rank_bucket)?;
        self.add_player(0, &[], "radiant")?;
        self.add_player(0, &[], "dire")?;
        Ok(())
    }

    fn select_hero(&mut self, hero_id: i32, team: &str, position: usize) -> Result<(), String> {
        if position >= 5 {
            return Err("Hero position must be between 0 and 4.".to_string());
        }

        let mut hero = HeroScore::new(hero_id, position, &self.rank_bucket)?;
        // `team` is the candidate's own team; its threat targets are therefore
        // the heroes currently selected by the opposite team.
        self.set_hero_threat_counter(&mut hero, team)?;
        //self.set_utility(&mut hero, team)?;
        self.add_hero(hero, team)?;
        self.refresh_opposing_team_threat_counters(team)
    }

    fn add_hero(&mut self, hero: HeroScore, team: &str) -> Result<(), String> {
        let selected_team = match team {
            "radiant" => &mut self.radiant,
            "dire" => &mut self.dire,
            _ => return Err(String::from("Team name does not match.")),
        };

        // A position is a draft slot, so selecting another hero for the same
        // slot replaces the previous choice instead of adding a sixth hero.
        if let Some(existing_hero) = selected_team
            .iter_mut()
            .find(|existing_hero| existing_hero.position == hero.position)
        {
            *existing_hero = hero;
        } else {
            selected_team.push(hero);
            selected_team.sort_by_key(|hero| hero.position);
        }

        Ok(())
    }

    fn unpick_hero(&mut self, team: &str, position: usize) -> Result<(), String> {
        if position >= 5 {
            return Err("Hero position must be between 0 and 4.".to_string());
        }

        let selected_team = match team {
            "radiant" => &mut self.radiant,
            "dire" => &mut self.dire,
            _ => return Err(String::from("Team name does not match.")),
        };
        let hero_index = selected_team
            .iter()
            .position(|hero| hero.position == position)
            .ok_or_else(|| "No hero is selected at this position.".to_string())?;

        selected_team.remove(hero_index);
        self.refresh_opposing_team_threat_counters(team)
    }

    fn set_hero_threat_counter(&self, hero: &mut HeroScore, team: &str) -> Result<(), String> {
        match team {
            "radiant" => hero.calculate_threat_counter(&self.dire, &self.rank_bucket),
            "dire" => hero.calculate_threat_counter(&self.radiant, &self.rank_bucket),
            _ => Err(String::from("Team name does not match.")),
        }
    }

    fn refresh_opposing_team_threat_counters(&mut self, changed_team: &str) -> Result<(), String> {
        // Heroes on the unchanged team now face a different enemy lineup, so
        // their cached per-enemy threat values must be rebuilt.
        match changed_team {
            "radiant" => {
                for hero in &mut self.dire {
                    hero.calculate_threat_counter(&self.radiant, &self.rank_bucket)?;
                }
            }
            "dire" => {
                for hero in &mut self.radiant {
                    hero.calculate_threat_counter(&self.dire, &self.rank_bucket)?;
                }
            }
            _ => return Err(String::from("Team name does not match.")),
        }

        Ok(())
    }

    fn new_hero_score(&self, id: &i32, team: &str, position: usize) -> Result<HeroScore, String> {
        let mut hero_score = HeroScore::new(*id, position, &self.rank_bucket)?;

        self.set_hero_threat_counter(&mut hero_score, team)?;

        Ok(hero_score)
    }

    fn sorted_choices(
        &self,
        team: &str,
        position: usize,
        player_id: i32,
        mode: [bool; 3],
    ) -> Result<Vec<(HeroScore, f64)>, String> {
        if position >= 5 {
            return Err("Hero position must be between 0 and 4.".to_string());
        }

        // `current_team` owns the pick; `target_team` is the lineup being
        // countered by each recommendation candidate.
        let (current_team, target_team) = match team {
            "radiant" => (&self.radiant, &self.dire),
            "dire" => (&self.dire, &self.radiant),
            _ => return Err(String::from("Team name does not match.")),
        };

        // A recommendation for an occupied slot models replacing that hero,
        // so the old hero at this position is not part of team_before.
        let mut team_before: Vec<HeroScore> = current_team
            .iter()
            .filter(|hero| hero.position != position)
            .cloned()
            .collect();

        // Refresh copied scores against the complete current enemy team. A hero
        // may have originally been picked before all enemy heroes were known.
        for hero in &mut team_before {
            hero.calculate_threat_counter(target_team, &self.rank_bucket)?;
        }

        let picked = self.picked()?;
        let choices = get_hero_ids()
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter(|hero_id| !picked.contains(hero_id))
            .map(|hero_id| self.new_hero_score(&hero_id, team, position))
            .collect::<Result<Vec<_>, _>>()?;

        let mut utility_map = all_accumulated_utility_map(&team_before, target_team, choices)?;

        utility_map = adjuste_all_utilities_by_player(utility_map, self, player_id, team, mode)?;
        Ok(transform_utility_map_to_list(utility_map))
    }

    fn picked(&self) -> Result<Vec<i32>, String> {
        let mut res = Vec::new();

        for hero_score in &self.radiant {
            res.push(hero_score.hero_id);
        }

        for hero_score in &self.dire {
            res.push(hero_score.hero_id);
        }

        Ok(res)
    }

    fn add_player(
        &mut self,
        id: i32,
        one_hero_in_pool_list: &[OneHeroInPool],
        team: &str,
    ) -> Result<(), String> {
        // Store the same OpenDota response in three views so later scoring can
        // select the relevant self/with/against statistics directly.
        let pool = PlayerHeroPool::new(id, one_hero_in_pool_list);

        match team {
            "radiant" => self.radiant_player_pool.insert(pool.account_id, pool),
            "dire" => self.dire_player_pool.insert(pool.account_id, pool),
            _ => return Err("The team does not exist.".into()),
        };
        Ok(())
    }

    fn remove_player(&mut self, id: i32, team: &str) -> Result<(), String> {
        match team {
            "radiant" => self.radiant_player_pool.remove(&id),
            "dire" => self.dire_player_pool.remove(&id),
            _ => return Err("The team does not exist".into()),
        };
        Ok(())
    }
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeroScore {
    hero_id: i32,

    /// Draft-slot index (0..=4), not the Dota 1-to-5 role/position.
    position: usize,

    /// Smoothed global win rate for the pool's selected rank buckets.
    winrate_global: f64,

    /// `(enemy_hero_id, adjusted_threat)` for the current opposing lineup.
    threat_counter: Vec<(i32, f64)>,
    //utility: f64,
}

impl HeroScore {
    fn new(id: i32, position: usize, rank_bucket: &[bool; 8]) -> Result<Self, String> {
        Ok(HeroScore {
            hero_id: id,
            position,
            winrate_global: smoothed_winrate(id, rank_bucket).map_err(|e| e.to_string())?,
            threat_counter: Vec::new(),
            //utility: 0.0,
        })
    }

    fn new_all(rank_bucket: &[bool; 8]) -> Result<Vec<HeroScore>, String> {
        let mut res = Vec::new();
        let ids = get_hero_ids().map_err(|e| e.to_string())?;

        for id in ids {
            res.push(HeroScore::new(id, 0, rank_bucket)?);
        }

        Ok(res)
    }

    fn calculate_threat_counter(
        &mut self,
        team: &Vec<HeroScore>,
        rank_bucket: &[bool; 8],
    ) -> Result<(), String> {
        // Rebuild instead of appending because the opposing lineup may have
        // changed since this HeroScore was created.
        let mut threat_counter = Vec::with_capacity(team.len());

        for target_hero in team {
            // The matchup API is directional: self is hero A, target is hero B.
            let matchup_winrate =
                smoothed_winrate_counter(self.hero_id, target_hero.hero_id, rank_bucket)
                    .map_err(|error| error.to_string())?;

            // Start from the target's global strength. A matchup above 50% for
            // self reduces that threat; a matchup below 50% increases it.
            let adjusted_threat =
                (target_hero.winrate_global + (0.5 - matchup_winrate)).clamp(0.0, 1.0);

            threat_counter.push((target_hero.hero_id, adjusted_threat));
        }

        self.threat_counter = threat_counter;

        Ok(())
    }
}

impl PartialEq for HeroScore {
    fn eq(&self, other: &Self) -> bool {
        self.hero_id == other.hero_id
    }
}

impl Eq for HeroScore {}

// Recommendation maps identify a candidate by hero ID. Other mutable scoring
// fields deliberately do not participate in equality or hashing.
impl Hash for HeroScore {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.hero_id.hash(state)
    }
}

// Allows HashMap<HeroScore, _> lookups directly with an `i32` hero ID.
impl Borrow<i32> for HeroScore {
    fn borrow(&self) -> &i32 {
        &self.hero_id
    }
}

/// Returns the utility gained by reducing the five enemy residual threats.
///
/// Squaring the threat means that reducing an already high threat is worth more
/// than the same absolute reduction at a lower threat level. Inputs use the
/// 0.0..=1.0 win-rate scale. Negative values are treated as no remaining threat.
fn residual_reduced_utility(
    threat_after: &Vec<(i32, f64)>,
    target_team: &Vec<HeroScore>,
) -> Result<f64, String> {
    target_team.iter().try_fold(0.0, |utility, target_hero| {
        let (_, after) = threat_after
            .iter()
            .find(|(hero_id, _)| *hero_id == target_hero.hero_id)
            .ok_or_else(|| {
                format!(
                    "missing threat-after value for hero {}",
                    target_hero.hero_id
                )
            })?;

        let before = target_hero.winrate_global.max(0.0);
        let after = (*after).max(0.0);

        Ok(utility + before * before - after * after)
    })
}

fn accumulated_utility(
    team_before: &Vec<HeroScore>,
    target_team: &Vec<HeroScore>,
    new_hero: &HeroScore,
) -> Result<f64, String> {
    // Even with no selected enemies, stronger-than-average heroes receive a
    // positive base score and weaker-than-average heroes a negative one.
    let base_strength_utility = new_hero.winrate_global.clamp(0.0, 1.0) - 0.5;

    target_team
        .iter()
        .try_fold(base_strength_utility, |utility, target_hero| {
            // Before any allied counter-adjustments, an enemy's threat is its
            // global win rate.
            let base_threat = target_hero.winrate_global.clamp(0.0, 1.0);

            // Existing allies each contribute the delta between their adjusted
            // view of this enemy and the enemy's base threat.
            let existing_adjustment = team_before.iter().try_fold(
                0.0,
                |adjustment, existing_hero| -> Result<f64, String> {
                    let (_, existing_after) = existing_hero
                        .threat_counter
                        .iter()
                        .find(|(hero_id, _)| *hero_id == target_hero.hero_id)
                        .ok_or_else(|| {
                            format!(
                                "missing threat-after value for hero {} in existing hero {}",
                                target_hero.hero_id, existing_hero.hero_id
                            )
                        })?;

                    Ok(adjustment + existing_after.clamp(0.0, 1.0) - base_threat)
                },
            )?;

            let raw_threat_before = base_threat + existing_adjustment;

            let (_, new_hero_after) = new_hero
                .threat_counter
                .iter()
                .find(|(hero_id, _)| *hero_id == target_hero.hero_id)
                .ok_or_else(|| {
                    format!(
                        "missing threat-after value for hero {} in new hero {}",
                        target_hero.hero_id, new_hero.hero_id
                    )
                })?;

            // Apply the candidate's own matchup delta on top of the current
            // lineup, then compare before and after on the same 0..=1 scale.
            let new_hero_adjustment = new_hero_after.clamp(0.0, 1.0) - base_threat;
            let raw_threat_after = raw_threat_before + new_hero_adjustment;

            let threat_before = raw_threat_before.clamp(0.0, 1.0);
            let threat_after = raw_threat_after.clamp(0.0, 1.0);

            // Squaring rewards reductions to high threats more than equal-sized
            // reductions to already-low threats.
            Ok(utility + threat_before * threat_before - threat_after * threat_after)
        })
}

/// Calculates the unpersonalized utility for every available candidate.
fn all_accumulated_utility_map(
    team_before: &Vec<HeroScore>,
    target_team: &Vec<HeroScore>,
    choices: Vec<HeroScore>,
) -> Result<HashMap<HeroScore, f64>, String> {
    let mut res = HashMap::new();

    for hero in choices {
        let utility = accumulated_utility(team_before, target_team, &hero)?;

        res.insert(hero, utility);
    }

    Ok(res)
}

/// Converts the working map into the API result ordered from best to worst.
fn transform_utility_map_to_list(map: HashMap<HeroScore, f64>) -> Vec<(HeroScore, f64)> {
    let mut res: Vec<_> = map.into_iter().collect();

    res.sort_by(|a, b| b.1.total_cmp(&a.1));

    res
}

/// One player's raw record for one hero in a particular relationship.
///
/// Depending on the containing pool, `games`/`wins` describe playing the hero,
/// playing with the hero, or playing against the hero.
struct HeroWithPlayer {
    id: i32,
    games: i32,
    wins: i32,
}

/// Three views of a single player's OpenDota hero-pool data.
struct PlayerHeroPool {
    account_id: i32,
    /// The player's own games and wins while playing each hero.
    self_pool: Vec<HeroWithPlayer>,
    /// The player's games and wins while each hero was an ally.
    ally_pool: Vec<HeroWithPlayer>,
    /// The player's games and wins while each hero was an opponent.
    enemy_pool: Vec<HeroWithPlayer>,
}

impl PlayerHeroPool {
    fn new(account_id: i32, one_hero_in_pool_list: &[OneHeroInPool]) -> PlayerHeroPool {
        let mut self_pool = Vec::new();
        let mut ally_pool = Vec::new();
        let mut enemy_pool = Vec::new();

        for &OneHeroInPool {
            hero_id,
            last_played: _,
            games,
            win,
            with_games,
            with_win,
            against_games,
            against_win,
        } in one_hero_in_pool_list
        {
            self_pool.push(HeroWithPlayer {
                id: hero_id,
                games: games,
                wins: win,
            });

            ally_pool.push(HeroWithPlayer {
                id: hero_id,
                games: with_games,
                wins: with_win,
            });

            enemy_pool.push(HeroWithPlayer {
                id: hero_id,
                games: against_games,
                wins: against_win,
            });
        }

        PlayerHeroPool {
            account_id,
            self_pool,
            ally_pool,
            enemy_pool,
        }
    }
}

/// Loads the raw global win-rate baseline used by player-specific adjustments.
fn get_raw_global_winrate_map(rank_bucket: &[bool; 8]) -> Result<HashMap<i32, f64>, String> {
    let mut res_map = HashMap::new();

    for id in get_hero_ids().map_err(|e| e.to_string())? {
        res_map.insert(
            id,
            raw_winrate(&id, rank_bucket).map_err(|e| e.to_string())?,
        );
    }

    Ok(res_map)
}

/// Measures how far a player's smoothed record is above or below the global rate.
///
/// The global rate acts as a 20-game prior, which keeps small samples close to
/// zero preference. Missing or invalid records are neutral and return `0.0`.
fn hero_preference(games_played: &i32, wins: &i32, global_winrate: &f64) -> f64 {
    const PLAYER_HERO_PRIOR_STRENGTH: f64 = 20.0;

    let games_played = *games_played;
    let wins = *wins;

    if games_played <= 0 || wins < 0 || wins > games_played {
        return 0.0;
    }

    let global_winrate = global_winrate.clamp(0.0, 1.0);
    let games_played = f64::from(games_played);
    let wins = f64::from(wins);

    let player_smoothed_winrate = (wins + PLAYER_HERO_PRIOR_STRENGTH * global_winrate)
        / (games_played + PLAYER_HERO_PRIOR_STRENGTH);

    player_smoothed_winrate - global_winrate
}

fn utility_adjusted_by_self_preference(utility: &f64, preference: &f64) -> f64 {
    // Personal proficiency matters more than ally/enemy history, but remains a
    // correction to the lineup-based utility rather than replacing it.
    const PROFICIENCY_WEIGHT: f64 = 0.3;

    utility + PROFICIENCY_WEIGHT * preference
}

/// Applies the picking player's self-pool adjustment to matching candidates.
/// Candidates without a self-pool entry are left unchanged.
fn adjuste_all_utility_by_self_preference(
    mut utility_map: HashMap<HeroScore, f64>,
    self_pool: &Vec<HeroWithPlayer>,
    winrate_map: &HashMap<i32, f64>,
) -> Result<HashMap<HeroScore, f64>, String> {
    for HeroWithPlayer { id, games, wins } in self_pool {
        let preference = hero_preference(games, wins, winrate_map.get(id).unwrap());

        let old_utility = match utility_map.get(id) {
            Some(x) => x,
            // The candidate may already have been filtered out (for example,
            // because it was picked). Its player-pool record is irrelevant.
            _ => continue,
        };

        let new_utility = utility_adjusted_by_self_preference(old_utility, &preference);

        if let Some(x) = utility_map.get_mut(id) {
            *x = new_utility;
        }
    }

    Ok(utility_map)
}

/// Computes one teammate's relative performance when paired with a hero.
fn ally_preference(games_played: &i32, wins: &i32, global_winrate: &f64) -> f64 {
    if !global_winrate.is_finite() {
        return 0.0;
    }

    hero_preference(games_played, wins, global_winrate)
}

/// Averages teammates' preferences so the effect does not grow with team size.
/// An empty list is neutral; explicit zero values participate in the average.
fn accumulated_ally_preference(preference_list: &Vec<f64>) -> f64 {
    if preference_list.is_empty() {
        return 0.0;
    }

    preference_list.iter().sum::<f64>() / preference_list.len() as f64
}

fn utility_adjusted_by_ally_preference(utility: &f64, accumulated_ally_preference: &f64) -> f64 {
    // Teammate history is intentionally weaker than the picking player's own
    // hero proficiency.
    const ALLY_PREFERENCE_WEIGHT: f64 = 0.1;

    utility + ALLY_PREFERENCE_WEIGHT * accumulated_ally_preference
}

/// Groups all teammates' preferences by hero, averages them, and adjusts each
/// matching candidate once. Heroes absent from all ally pools remain unchanged.
fn adjuste_all_utility_by_ally_preference(
    mut utility_map: HashMap<HeroScore, f64>,
    ally_pools: Vec<&Vec<HeroWithPlayer>>,
    winrate_map: &HashMap<i32, f64>,
) -> Result<HashMap<HeroScore, f64>, String> {
    let mut preference_map = HashMap::new();
    for ally_pool in ally_pools {
        for HeroWithPlayer { id, games, wins } in ally_pool {
            let Some(x) = winrate_map.get(id) else {
                return Err("The global_winrate does not exist in winrate_map.".into());
            };
            let preference = ally_preference(games, wins, x);

            preference_map
                .entry(id)
                .or_insert_with(Vec::<f64>::new)
                .push(preference);
        }
    }

    for (id, preference_list) in preference_map {
        let accumulated_preference = accumulated_ally_preference(&preference_list);

        let Some(old_utility) = utility_map.get(id) else {
            // Player-pool data can contain heroes that are not current
            // candidates. Skip those records instead of failing every result.
            continue;
        };

        let new_utility = utility_adjusted_by_ally_preference(old_utility, &accumulated_preference);

        if let Some(value) = utility_map.get_mut(id) {
            *value = new_utility;
        }
    }

    Ok(utility_map)
}

/// `global_winrate` is the candidate hero's rate; `wins` counts the opponent's wins.
/// Positive values mean the opponent underperforms against the candidate.
fn enemy_not_preference(games_played: &i32, wins: &i32, global_winrate: &f64) -> f64 {
    if !global_winrate.is_finite() {
        return 0.0;
    }

    let expected_enemy_winrate = 1.0 - global_winrate.clamp(0.0, 1.0);

    -hero_preference(games_played, wins, &expected_enemy_winrate)
}

/// Averages opponent weaknesses so adding more known opponents does not increase
/// the adjustment solely because more records are available.
fn accumulated_enemy_not_preference(preference_list: &Vec<f64>) -> f64 {
    if preference_list.is_empty() {
        return 0.0;
    }

    preference_list.iter().sum::<f64>() / preference_list.len() as f64
}

fn utility_adjusted_by_enemy_preference(utility: &f64, preference: &f64) -> f64 {
    // Positive "not preference" means the opponent historically struggles
    // against the candidate, so it increases the candidate's utility.
    const ENEMY_PREFERENCE_WEIGHT: f64 = 0.1;

    utility + ENEMY_PREFERENCE_WEIGHT * preference
}

/// Groups all opponents' weaknesses by hero, averages them, and adjusts each
/// matching candidate once. Heroes absent from all enemy pools remain unchanged.
fn adjuste_all_utility_by_enemy_preference(
    mut utility_map: HashMap<HeroScore, f64>,
    enemy_pools: Vec<&Vec<HeroWithPlayer>>,
    winrate_map: &HashMap<i32, f64>,
) -> Result<HashMap<HeroScore, f64>, String> {
    let mut preference_map = HashMap::new();
    for enemy_pool in enemy_pools {
        for HeroWithPlayer { id, games, wins } in enemy_pool {
            let Some(x) = winrate_map.get(&id) else {
                return Err("The global_winrate does not exist in winrate_map.".into());
            };
            let preference = enemy_not_preference(&games, &wins, x);

            preference_map
                .entry(id)
                .or_insert_with(Vec::<f64>::new)
                .push(preference);
        }
    }

    for (id, preference_list) in preference_map {
        let accumulated_preference = accumulated_enemy_not_preference(&preference_list);

        let Some(old_utility) = utility_map.get(id) else {
            // Player-pool data can contain heroes that are not current
            // candidates. Skip those records instead of failing every result.
            continue;
        };

        let new_utility =
            utility_adjusted_by_enemy_preference(old_utility, &accumulated_preference);

        if let Some(value) = utility_map.get_mut(id) {
            *value = new_utility;
        }
    }

    Ok(utility_map)
}

/// Returns the hero-playing history of the player receiving the recommendation.
fn get_self_pool<'a>(
    bp_pool: &'a BpPool,
    player_id: i32,
    team: &str,
) -> Result<&'a Vec<HeroWithPlayer>, String> {
    match team {
        "radiant" => {
            for (id, player_hero_pool) in &bp_pool.radiant_player_pool {
                if *id == player_id {
                    return Ok(&player_hero_pool.self_pool);
                }
            }
        }
        "dire" => {
            for (id, player_hero_pool) in &bp_pool.dire_player_pool {
                if *id == player_id {
                    return Ok(&player_hero_pool.self_pool);
                }
            }
        }
        _ => return Err("The team does not exist.".into()),
    }

    Err("The player does not exist.".into())
}

/// Returns every teammate's "played with this hero" records, excluding the
/// player who will make the pick.
fn get_ally_pools<'a>(
    bp_pool: &'a BpPool,
    player_id: i32,
    team: &str,
) -> Result<Vec<&'a Vec<HeroWithPlayer>>, String> {
    let mut res = Vec::new();

    match team {
        "radiant" => {
            for (id, player_hero_pool) in &bp_pool.radiant_player_pool {
                if *id != player_id {
                    res.push(&player_hero_pool.ally_pool);
                }
            }
        }
        "dire" => {
            for (id, player_hero_pool) in &bp_pool.dire_player_pool {
                if *id != player_id {
                    res.push(&player_hero_pool.ally_pool);
                }
            }
        }
        _ => return Err("The team does not exist.".into()),
    }

    Ok(res)
}

/// Returns the opposing players' "played against this hero" records.
/// `team` is the team receiving the recommendation, not the source of the data.
fn get_enemy_pools<'a>(
    bp_pool: &'a BpPool,
    player_id: i32,
    team: &str,
) -> Result<Vec<&'a Vec<HeroWithPlayer>>, String> {
    let mut res = Vec::new();

    match team {
        "radiant" => {
            for (id, player_hero_pool) in &bp_pool.dire_player_pool {
                if *id != player_id {
                    res.push(&player_hero_pool.enemy_pool);
                }
            }
        }
        "dire" => {
            for (id, player_hero_pool) in &bp_pool.radiant_player_pool {
                if *id != player_id {
                    res.push(&player_hero_pool.enemy_pool);
                }
            }
        }
        _ => return Err("The team does not exist.".into()),
    }

    Ok(res)
}

/// Applies enabled player-specific adjustments to every candidate utility.
///
/// `mode` is `[self, ally, enemy]`. All three adjustments are additive, so their
/// execution order does not materially change the result. Missing hero records
/// are absent from the corresponding preference map and therefore leave utility
/// unchanged.
fn adjuste_all_utilities_by_player(
    mut utility_map: HashMap<HeroScore, f64>,
    bp_pool: &BpPool,
    player_id: i32,
    team: &str,
    mode: [bool; 3],
) -> Result<HashMap<HeroScore, f64>, String> {
    let [self_adjustement, ally_adjustement, enemy_adjustement] = mode;
    let winrate_map = &bp_pool.global_winrate_map;

    if self_adjustement {
        let self_pool = get_self_pool(bp_pool, player_id, team)?;
        utility_map = adjuste_all_utility_by_self_preference(utility_map, self_pool, winrate_map)?;
    }

    if ally_adjustement {
        let ally_pools = get_ally_pools(bp_pool, player_id, team)?;
        utility_map = adjuste_all_utility_by_ally_preference(utility_map, ally_pools, winrate_map)?;
    }

    if enemy_adjustement {
        let enemy_pools = get_enemy_pools(bp_pool, player_id, team)?;
        utility_map =
            adjuste_all_utility_by_enemy_preference(utility_map, enemy_pools, winrate_map)?;
    }

    Ok(utility_map)
}
