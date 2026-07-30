use crate::service::calculation::smoothed_winrate_counter;
use crate::service::database::{get_benchmark_value, get_hero_ids};
use std::collections::HashMap;

pub struct BpPool {
    // team1 is user's team.
    team1: [i32; 5],
    team2: [i32; 5],

    rank_bucket: [bool; 8],
}

impl BpPool {
    fn new(rank_bucket: [bool; 8]) -> BpPool {
        BpPool {
            team1: [0, 0, 0, 0, 0],
            team2: [0, 0, 0, 0, 0],

            rank_bucket: rank_bucket,
        }
    }

    fn set_tean(&mut self, id: i32, team: i32, pos: usize) -> () {
        if team == 1 {
            self.team1[pos] = id;
        } else {
            self.team2[pos] = id;
        }
        ()
    }

    fn set_rank(&mut self, rank_bucket: [bool; 8]) -> () {
        self.rank_bucket = rank_bucket;
        ()
    }
}

pub struct HeroScore {
    id: i32,

    // percentile=5
    gold_pm: f64,

    damage_pm: f64,

    healing_pm: f64,

    kills_pm: f64,

    last_hits_pm: f64,

    tower_dmg: f64,

    xp_pm: f64,

    counter_winrates: [f64; 5],

    counter_scores: [f64; 5],

    with_scores: [f64; 5],
}

impl HeroScore {
    fn new(id: i32) -> Result<HeroScore, String> {
        Ok(HeroScore {
            id: id,
            gold_pm: get_benchmark_value(id, "gold_per_min").map_err(|e| e.to_string())?[4],
            damage_pm: get_benchmark_value(id, "damage_per_min").map_err(|e| e.to_string())?[4],
            healing_pm: get_benchmark_value(id, "healing_per_min").map_err(|e| e.to_string())?[4],
            kills_pm: get_benchmark_value(id, "kills_per_min").map_err(|e| e.to_string())?[4],
            last_hits_pm: get_benchmark_value(id, "last_hits_per_min")
                .map_err(|e| e.to_string())?[4],
            tower_dmg: get_benchmark_value(id, "tower_damage").map_err(|e| e.to_string())?[4],
            xp_pm: get_benchmark_value(id, "xp_per_min").map_err(|e| e.to_string())?[4],

            counter_winrates: [0.0, 0.0, 0.0, 0.0, 0.0],

            counter_scores: [0.0, 0.0, 0.0, 0.0, 0.0],

            with_scores: [0.0, 0.0, 0.0, 0.0, 0.0],
        })
    }
}

pub fn get_heroscore_map() -> Result<HashMap<i32, HeroScore>, String> {
    let mut result = HashMap::new();

    let ids = get_hero_ids().map_err(|e| e.to_string())?;

    for id in ids {
        result.insert(id, HeroScore::new(id));
    }

    Ok(result)
}

pub fn update_counter_winrates(
    heroscore_map: &mut HashMap<i32, HeroScore>,
    pool: BpPool,
) -> Result<HashMap<i32, HeroScore>, String> {
    for value in heroscore_map.values_mut() {
        let mut i: usize = 0;
        for counter_winrate in value.counter_scores {
            if pool.team2[i] != 0 {
                counter_winrate =
                    smoothed_winrate_counter(value.id, pool.team2[i], pool.rank_bucket)
                        .map_err(|e| e.to_string())?;
            }
            i += 1;
        }
    }
    Ok(heroscore_map)
}
