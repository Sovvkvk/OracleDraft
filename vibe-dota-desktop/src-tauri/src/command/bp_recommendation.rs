use crate::service::bp_recommendation::BpPoolState;
use crate::service::bp_recommendation::HeroScore;
use crate::service::player::OneHeroInPool;

#[tauri::command]
pub(crate) fn create_bp_pool(
    state: tauri::State<'_, BpPoolState>,
    pool_id: String,
    rank_bucket: [bool; 8],
) -> Result<(), String> {
    state.create(pool_id, rank_bucket)
}

#[tauri::command]
pub(crate) fn reset_bp_pool(
    state: tauri::State<'_, BpPoolState>,
    pool_id: String,
    rank_bucket: [bool; 8],
) -> Result<(), String> {
    state.reset(&pool_id, rank_bucket)
}

#[tauri::command]
pub(crate) fn select_bp_pool_hero(
    state: tauri::State<'_, BpPoolState>,
    pool_id: String,
    hero_id: i32,
    team: String,
    position: usize,
) -> Result<(), String> {
    state.select_hero(&pool_id, hero_id, &team, position)
}

#[tauri::command]
pub(crate) fn add_bp_pool_player(
    state: tauri::State<'_, BpPoolState>,
    pool_id: String,
    account_id: i32,
    hero_pool: Vec<OneHeroInPool>,
    team: String,
) -> Result<(), String> {
    state.add_player(&pool_id, account_id, &hero_pool, &team)
}

#[tauri::command]
pub(crate) fn remove_bp_pool_player(
    state: tauri::State<'_, BpPoolState>,
    pool_id: String,
    account_id: i32,
    team: String,
) -> Result<(), String> {
    state.remove_player(&pool_id, account_id, &team)
}

#[tauri::command]
pub(crate) fn get_bp_pool_sorted_choices(
    state: tauri::State<'_, BpPoolState>,
    pool_id: String,
    team: String,
    position: usize,
    player_id: i32,
    mode: [bool; 3],
) -> Result<Vec<(HeroScore, f64)>, String> {
    state.sorted_choices(&pool_id, &team, position, player_id, mode)
}

#[tauri::command]
pub(crate) fn unpick_bp_pool_hero(
    state: tauri::State<'_, BpPoolState>,
    pool_id: String,
    team: String,
    position: usize,
) -> Result<(), String> {
    state.unpick_hero(&pool_id, &team, position)
}

#[tauri::command]
pub(crate) fn remove_bp_pool(
    state: tauri::State<'_, BpPoolState>,
    pool_id: String,
) -> Result<(), String> {
    state.remove(&pool_id)
}
