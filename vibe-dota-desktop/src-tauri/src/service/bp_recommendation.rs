use crate::service::database::get_hero_ids;
use crate::service::winrate::{smoothed_winrate, smoothed_winrate_counter};
use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Default)]
pub(crate) struct BpPoolState {
    pools: Mutex<HashMap<String, BpPool>>,
}

impl BpPoolState {
    pub(crate) fn create(&self, pool_id: String, rank_bucket: [bool; 8]) -> Result<(), String> {
        let mut pools = self.pools.lock().map_err(|error| error.to_string())?;

        if pools.contains_key(&pool_id) {
            return Err("BP pool already exists.".to_string());
        }

        pools.insert(pool_id, BpPool::new(rank_bucket));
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

    pub(crate) fn sorted_choices(
        &self,
        pool_id: &str,
        team: &str,
        position: usize,
    ) -> Result<Vec<(HeroScore, f64)>, String> {
        let pools = self.pools.lock().map_err(|error| error.to_string())?;
        let pool = pools
            .get(pool_id)
            .ok_or_else(|| "BP pool is not initialized.".to_string())?;

        pool.sorted_choices(team, position)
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
    radiant: Vec<HeroScore>,
    dire: Vec<HeroScore>,

    rank_bucket: [bool; 8],
}

impl BpPool {
    fn new(rank_bucket: [bool; 8]) -> Self {
        Self {
            radiant: Vec::new(),
            dire: Vec::new(),
            rank_bucket,
        }
    }

    fn reset(&mut self, rank_bucket: [bool; 8]) -> () {
        self.rank_bucket = rank_bucket;
        self.radiant.clear();
        self.dire.clear();
    }

    fn select_hero(&mut self, hero_id: i32, team: &str, position: usize) -> Result<(), String> {
        if position >= 5 {
            return Err("Hero position must be between 0 and 4.".to_string());
        }

        let mut hero = HeroScore::new(hero_id, position, &self.rank_bucket)?;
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

    fn new_heroScore(&self, id: &i32, team: &str, position: usize) -> Result<HeroScore, String> {
        let mut hero_score = HeroScore::new(*id, position, &self.rank_bucket)?;

        self.set_hero_threat_counter(&mut hero_score, team)?;

        Ok(hero_score)
    }

    fn sorted_choices(
        &self,
        team: &str,
        position: usize,
    ) -> Result<Vec<(HeroScore, f64)>, String> {
        if position >= 5 {
            return Err("Hero position must be between 0 and 4.".to_string());
        }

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
            .map(|hero_id| self.new_heroScore(&hero_id, team, position))
            .collect::<Result<Vec<_>, _>>()?;

        sorted_accumulate_tuility(&team_before, target_team, choices)
    }

    fn picked(&self)-> Result<Vec<i32>, String>{
        let mut res=Vec::new();

        for hero_score in &self.radiant{
            res.push(hero_score.hero_id);
        }

        for hero_score in &self.dire{
            res.push(hero_score.hero_id);
        }

        Ok(res)
    }
}


#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HeroScore {
    hero_id: i32,

    position: usize,

    winrate_global: f64,

    // (id, threat)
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
        let mut threat_counter = Vec::with_capacity(team.len());

        for target_hero in team {
            let matchup_winrate =
                smoothed_winrate_counter(self.hero_id, target_hero.hero_id, rank_bucket)
                    .map_err(|error| error.to_string())?;

            let adjusted_threat =
                (target_hero.winrate_global + (0.5 - matchup_winrate)).clamp(0.0, 1.0);

            threat_counter.push((target_hero.hero_id, adjusted_threat));
        }

        self.threat_counter = threat_counter;

        Ok(())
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

fn accumulate_utility(
    team_before: &Vec<HeroScore>,
    target_team: &Vec<HeroScore>,
    new_hero: &HeroScore,
) -> Result<f64, String> {
    let base_strength_utility = new_hero.winrate_global.clamp(0.0, 1.0) - 0.5;

    target_team
        .iter()
        .try_fold(base_strength_utility, |utility, target_hero| {
            let base_threat = target_hero.winrate_global.clamp(0.0, 1.0);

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

            let new_hero_adjustment = new_hero_after.clamp(0.0, 1.0) - base_threat;
            let raw_threat_after = raw_threat_before + new_hero_adjustment;

            let threat_before = raw_threat_before.clamp(0.0, 1.0);
            let threat_after = raw_threat_after.clamp(0.0, 1.0);

            Ok(utility + threat_before * threat_before - threat_after * threat_after)
        })
}

fn sorted_accumulate_tuility(
    team_before: &Vec<HeroScore>,
    target_team: &Vec<HeroScore>,
    choices: Vec<HeroScore>
) -> Result<Vec<(HeroScore, f64)>, String> {

    let mut res=Vec::new();

    for hero in choices{
        let utility=accumulate_utility(team_before, target_team, &hero)?;

        res.push((hero, utility));

    }

    res.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());

    Ok(res)
}

