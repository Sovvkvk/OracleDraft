use crate::service::database::{get_hero_ids};
use crate::service::winrate::{self, smoothed_winrate, smoothed_winrate_counter};
//use std::collections::HashMap;

pub struct BpPool {
    // team1 is user's team.
    team1: [HeroScore; 5],
    team2: [HeroScore; 5],

    residual_threat1: [f64; 5],
    residual_threat2: [f64; 5],

    rank_bucket: [bool; 8],
}

impl BpPool {
    fn new(rank_bucket: [bool; 8]) -> Result<BpPool, String> {
        Ok(BpPool {
            team1: [
                HeroScore::new(0, rank_bucket)?,
                HeroScore::new(0, rank_bucket)?,
                HeroScore::new(0, rank_bucket)?,
                HeroScore::new(0, rank_bucket)?,
                HeroScore::new(0, rank_bucket)?,
            ],
            team2: [
                HeroScore::new(0, rank_bucket)?,
                HeroScore::new(0, rank_bucket)?,
                HeroScore::new(0, rank_bucket)?,
                HeroScore::new(0, rank_bucket)?,
                HeroScore::new(0, rank_bucket)?,
            ],

            residual_threat1: [0.0; 5],
            residual_threat2: [0.0; 5],

            rank_bucket: rank_bucket,
        })
    }

    fn set_team(&mut self, mut hero_score: HeroScore, team: i32, pos: usize) -> () {
        if team == 1 {
            hero_score.state = 1;
            self.team1[pos] = hero_score;
        } else {
            hero_score.state = 2;
            self.team2[pos] = hero_score;
        }
        ()
    }

    fn set_rank(&mut self, rank_bucket: [bool; 8]) -> () {
        self.rank_bucket = rank_bucket;
        ()
    }

    fn calculate_residual(&mut self, team_num: i32) -> () {
        if team_num == 1 {
            self.residual_threat1 = [0.0; 5];
            for hero_score_team2 in &self.team2 {
                for (residual, winrate_counter) in self
                    .residual_threat1
                    .iter_mut()
                    .zip(hero_score_team2.winrate_counter.iter())
                {
                    // winrate_counter is team2's winrate against team1[i].
                    // Residual threat for team1[i] is the complementary winrate.
                    *residual += 1.0 - winrate_counter;
                }
            }

            for residual in &mut self.residual_threat1 {
                *residual /= 5.0;
            }
        } else {
            self.residual_threat2 = [0.0; 5];
            for hero_score_team1 in &self.team1 {
                for (residual, winrate_counter) in self
                    .residual_threat2
                    .iter_mut()
                    .zip(hero_score_team1.winrate_counter.iter())
                {
                    // winrate_counter is team1's winrate against team2[i].
                    // Residual threat for team2[i] is the complementary winrate.
                    *residual += 1.0 - winrate_counter;
                }
            }
            for residual in &mut self.residual_threat2 {
                *residual /= 5.0;
            }
        }

        ()
    }
}

pub struct HeroScore {
    hero_id: i32,
    winrate_global: f64,

    winrate_counter: [f64; 5],
 
    rank_bucket: [bool; 8],

    mitigation: [f64; 5],

    //1 team1; 2 team2; 3 unpicked;
    state: i32,
}

impl HeroScore {
    fn new(hero_id: i32, rank_bucket: [bool; 8]) -> Result<HeroScore, String> {
        if hero_id == 0 {
            return Ok(HeroScore {
                hero_id: hero_id,
                winrate_global: 0.5,
                winrate_counter: [0.5, 0.5, 0.5, 0.5, 0.5],
                rank_bucket: rank_bucket,
                mitigation: [0.0, 0.0, 0.0, 0.0, 0.0],
                state: 3,
            });
        }

        Ok(HeroScore {
            hero_id: hero_id,
            winrate_global: smoothed_winrate(hero_id, rank_bucket).map_err(|e| e.to_string())?,
            winrate_counter: [0.5, 0.5, 0.5, 0.5, 0.5],
            rank_bucket: rank_bucket,
            mitigation: [0.0, 0.0, 0.0, 0.0, 0.0],
            state: 3,
        })
    }

    fn set_winrate_counter(&mut self, target_team: [i32; 5]) -> Result<(), String> {
        for i in 0..5 {
            match smoothed_winrate_counter(self.hero_id, target_team[i], self.rank_bucket)
                .map_err(|e| e.to_string())
            {
                Ok(value) => self.winrate_counter[i] = value,
                Err(e) => continue,
            }
        }
        Ok(())
    }
}

fn mitigation_calculation(winrate_globale: f64, winrate_counter: f64) -> f64 {
    winrate_globale - (1.0 - winrate_counter)
}

fn mitigation(hero_score: &mut HeroScore, bp_pool: BpPool, team_number: i32) -> Result<(), String> {
    let team: [HeroScore; 5];
    match team_number {
        1 => team = bp_pool.team1,
        2 => team = bp_pool.team2,
        _ => return Err(String::from("The team does not exist.")),
    }

    for i in 0..5 {
        hero_score.mitigation[i] =
            mitigation_calculation(team[i].winrate_global, hero_score.winrate_counter[i]);
    }
    Ok(())
}

/// Returns the utility gained by reducing the five enemy residual threats.
///
/// Squaring the threat means that reducing an already high threat is worth more
/// than the same absolute reduction at a lower threat level. Inputs use the
/// 0.0..=1.0 win-rate scale. Negative values are treated as no remaining threat.
fn residual_reduced_utility(threat: [f64; 5], residual: [f64; 5]) -> f64 {
    threat
        .iter()
        .zip(residual.iter())
        .map(|(&before, &after)| {
            let before = before.max(0.0);
            let after = after.max(0.0);
            before * before - after * after
        })
        .sum()
}

fn all_residual_reduced_utility(team: [HeroScore; 5]) -> Result<Vec<(i32, f64)>, String> {
    let ids=get_hero_ids().map_err(|e| e.to_string())?;


}

#[cfg(test)]
mod tests {
    use super::{mitigation_calculation, residual_reduced_utility, BpPool, HeroScore};

    const RANK_BUCKET: [bool; 8] = [true; 8];

    fn hero(
        hero_id: i32,
        winrate_global: f64,
        winrate_counter: [f64; 5],
        state: i32,
    ) -> HeroScore {
        HeroScore {
            hero_id,
            winrate_global,
            winrate_counter,
            rank_bucket: RANK_BUCKET,
            mitigation: [0.0; 5],
            state,
        }
    }

    fn empty_pool() -> BpPool {
        BpPool {
            team1: std::array::from_fn(|_| hero(0, 0.5, [0.5; 5], 3)),
            team2: std::array::from_fn(|_| hero(0, 0.5, [0.5; 5], 3)),
            residual_threat1: [0.0; 5],
            residual_threat2: [0.0; 5],
            rank_bucket: RANK_BUCKET,
        }
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-12);
    }

    #[test]
    fn residual_uses_the_complement_of_opponent_winrate() {
        let mut pool = empty_pool();
        pool.team1[0] = hero(1, 0.55, [0.5; 5], 1);
        pool.team2[0] = hero(10, 0.50, [0.60, 0.50, 0.50, 0.50, 0.50], 2);
        pool.team2[1] = hero(11, 0.50, [0.80, 0.50, 0.50, 0.50, 0.50], 2);

        pool.calculate_residual(1);

        // A's chances against X and Y are 40% and 20%. Empty slots are 50%.
        // (0.40 + 0.20 + 0.50 + 0.50 + 0.50) / 5 = 0.42.
        assert_close(pool.residual_threat1[0], 0.42);
    }

    #[test]
    fn residual_uses_the_same_complement_direction_for_team_two() {
        let mut pool = empty_pool();
        pool.team2[0] = hero(2, 0.54, [0.5; 5], 2);
        pool.team1[0] = hero(10, 0.50, [0.70, 0.50, 0.50, 0.50, 0.50], 1);

        pool.calculate_residual(2);

        // Team2[0]'s chance against team1[0] is 30%; remaining slots are 50%.
        // (0.30 + 0.50 + 0.50 + 0.50 + 0.50) / 5 = 0.46.
        assert_close(pool.residual_threat2[0], 0.46);
    }

    #[test]
    fn mitigation_uses_candidate_winrate_against_target() {
        // Target global threat 55%, candidate beats target 60%:
        // mitigation = 0.55 - (1 - 0.60) = 0.15.
        assert_close(mitigation_calculation(0.55, 0.60), 0.15);
    }

    #[test]
    fn reducing_a_higher_threat_has_more_utility() {
        let high_threat_reduction =
            residual_reduced_utility([0.60, 0.0, 0.0, 0.0, 0.0], [0.50, 0.0, 0.0, 0.0, 0.0]);
        let low_threat_reduction =
            residual_reduced_utility([0.50, 0.0, 0.0, 0.0, 0.0], [0.40, 0.0, 0.0, 0.0, 0.0]);

        assert!(high_threat_reduction > low_threat_reduction);
    }

    #[test]
    fn a_smaller_high_threat_reduction_can_still_be_more_valuable() {
        let high_threat_reduction =
            residual_reduced_utility([0.60, 0.0, 0.0, 0.0, 0.0], [0.51, 0.0, 0.0, 0.0, 0.0]);
        let low_threat_reduction =
            residual_reduced_utility([0.50, 0.0, 0.0, 0.0, 0.0], [0.40, 0.0, 0.0, 0.0, 0.0]);

        assert!(high_threat_reduction > low_threat_reduction);
    }

    #[test]
    fn increasing_threat_has_negative_utility() {
        let utility =
            residual_reduced_utility([0.50, 0.0, 0.0, 0.0, 0.0], [0.60, 0.0, 0.0, 0.0, 0.0]);

        assert!(utility < 0.0);
    }
}
