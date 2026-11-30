use crate::service::bp_recommendation::{BpPoolState, PlayerPositionInference};
use crate::service::player::OneHeroInPool;

#[tauri::command]
pub(crate) fn create_bp_pool(
    state: tauri::State<'_, BpPoolState>,
    rank_bucket: [bool; 8],
) -> Result<(), String> {
    state.create(rank_bucket)
}

#[tauri::command]
pub(crate) fn reset_bp_pool(
    state: tauri::State<'_, BpPoolState>,
    rank_bucket: [bool; 8],
) -> Result<(), String> {
    state.reset(rank_bucket)
}

#[tauri::command]
pub(crate) fn add_bp_pool_player(
    state: tauri::State<'_, BpPoolState>,
    account_id: i32,
    hero_pool: Vec<OneHeroInPool>,
    team: String,
    slot_index: Option<usize>,
    manual_role: Option<usize>,
) -> Result<(), String> {
    state.set_player(slot_index, account_id, &hero_pool, &team, manual_role)
}

#[tauri::command]
pub(crate) fn set_bp_pool_player_roles(
    state: tauri::State<'_, BpPoolState>,
    team: String,
    roles: [Option<usize>; 5],
) -> Result<(), String> {
    state.set_player_roles(&team, roles)
}

#[tauri::command]
pub(crate) fn remove_bp_pool_player(
    state: tauri::State<'_, BpPoolState>,
    account_id: i32,
    team: String,
    slot_index: Option<usize>,
) -> Result<(), String> {
    state.remove_player_slot(slot_index, account_id, &team)
}

#[tauri::command]
pub(crate) fn remove_bp_pool(state: tauri::State<'_, BpPoolState>) -> Result<(), String> {
    state.remove()
}

#[tauri::command]
pub(crate) fn infer_bp_player_position(
    state: tauri::State<'_, BpPoolState>,
    hero_pool: Vec<OneHeroInPool>,
) -> Result<PlayerPositionInference, String> {
    state.infer_player_position(&hero_pool)
}
