use serde::{Deserialize, Serialize};

const OPENDOTA_SEARCH_URL: &str = "https://api.opendota.com/api/search";
const OPENDOTA_PLAYER_URL: &str = "https://api.opendota.com/api/players";
const OPENDOTA_RECENT_MATCHES_PATH: &str = "recentMatches";

#[derive(Deserialize)]
struct SearchPlayer {
    account_id: i32,
    avatarfull: Option<String>,
}

#[derive(Serialize)]
pub struct Player {
    pub rank_tier: Option<i32>,
    pub account_id: Option<i32>,
    pub personaname: Option<String>,
    pub avatarfull: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct GameMatch {
    pub match_id: i64,
    pub player_slot: Option<i32>,
    pub radiant_win: Option<bool>,
    pub duration: Option<i32>,
    pub game_mode: Option<i32>,
    pub lobby_type: Option<i32>,
    pub hero_id: Option<i32>,
    pub start_time: Option<i64>,
    pub version: Option<i32>,
    pub kills: Option<i32>,
    pub deaths: Option<i32>,
    pub assists: Option<i32>,
    pub skill: Option<i32>,
    pub xp_per_min: Option<i32>,
    pub gold_per_min: Option<i32>,
    pub hero_damage: Option<i32>,
    pub tower_damage: Option<i32>,
    pub hero_healing: Option<i32>,
    pub last_hits: Option<i32>,
    pub lane: Option<i32>,
    pub lane_role: Option<i32>,
    pub is_roaming: Option<bool>,
    pub cluster: Option<i32>,
    pub leaver_status: Option<i32>,
    pub party_size: Option<i32>,
}

#[derive(Deserialize)]
struct PlayerResponse {
    rank_tier: Option<i32>,
    profile: Option<PlayerProfile>,
}

#[derive(Deserialize)]
struct PlayerProfile {
    account_id: Option<i32>,
    personaname: Option<String>,
    avatarfull: Option<String>,
}

pub async fn search_personname(name: String) -> Result<Vec<(i32, String)>, String> {
    let players = reqwest::Client::new()
        .get(OPENDOTA_SEARCH_URL)
        .query(&[("q", name)])
        .send()
        .await
        .map_err(|e| format!("failed to fetch player search results: {e}"))?
        .error_for_status()
        .map_err(|e| format!("failed to fetch player search results: {e}"))?
        .json::<Vec<SearchPlayer>>()
        .await
        .map_err(|e| format!("failed to parse player search results: {e}"))?;

    Ok(players
        .into_iter()
        .map(|player| (player.account_id, player.avatarfull.unwrap_or_default()))
        .collect())
}

pub async fn search_player(id: i32) -> Result<Player, String> {
    let player_response = reqwest::Client::new()
        .get(format!("{OPENDOTA_PLAYER_URL}/{id}"))
        .send()
        .await
        .map_err(|e| format!("failed to fetch player: {e}"))?
        .error_for_status()
        .map_err(|e| format!("failed to fetch player: {e}"))?
        .json::<PlayerResponse>()
        .await
        .map_err(|e| format!("failed to parse player: {e}"))?;

    let profile = player_response.profile;

    Ok(Player {
        rank_tier: player_response.rank_tier,
        account_id: profile.as_ref().and_then(|profile| profile.account_id),
        personaname: profile
            .as_ref()
            .and_then(|profile| profile.personaname.clone()),
        avatarfull: profile.and_then(|profile| profile.avatarfull),
    })
}

pub async fn recent_matches(id: i32) -> Result<Vec<GameMatch>, String> {
    reqwest::Client::new()
        .get(format!(
            "{OPENDOTA_PLAYER_URL}/{id}/{OPENDOTA_RECENT_MATCHES_PATH}"
        ))
        .send()
        .await
        .map_err(|e| format!("failed to fetch recent matches: {e}"))?
        .error_for_status()
        .map_err(|e| format!("failed to fetch recent matches: {e}"))?
        .json::<Vec<GameMatch>>()
        .await
        .map_err(|e| format!("failed to parse recent matches: {e}"))
}
