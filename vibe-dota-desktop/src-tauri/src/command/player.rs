#[tauri::command]
pub async fn search_personname(name: String) -> Result<Vec<(i32, String)>, String> {
    crate::service::player::search_personname(name).await
}

#[tauri::command]
pub async fn serch_player(id: i32) -> Result<crate::service::player::Player, String> {
    crate::service::player::search_player(id).await
}

#[tauri::command]
pub async fn recent_matches(id: i32) -> Result<Vec<crate::service::player::GameMatch>, String> {
    crate::service::player::recent_matches(id).await
}

#[tauri::command]
pub async fn search_hero_pool(
    id: i32,
) -> Result<Vec<crate::service::player::OneHeroInPool>, String> {
    crate::service::player::search_hero_pool(id).await
}

#[tauri::command]
pub async fn search_ward_map(id: i32) -> Result<crate::service::player::WardMap, String> {
    crate::service::player::search_ward_map(id).await
}
