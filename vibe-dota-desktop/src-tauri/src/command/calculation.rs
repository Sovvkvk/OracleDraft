#[tauri::command]
pub fn get_sorted_smoothed_winrate(rank_bucket: [bool; 8]) -> Result<Vec<(i32, f64)>, String> {
    crate::service::calculation::sorted_smoothed_winrate(rank_bucket)
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_sorted_smoothed_winrate_counter(
    hero_id: i32,
    rank_bucket: [bool; 8],
) -> Result<Vec<(i32, f64)>, String> {
    crate::service::calculation::sorted_smoothed_winrate_counter(hero_id, rank_bucket)
        .map_err(|error| error.to_string())
}
