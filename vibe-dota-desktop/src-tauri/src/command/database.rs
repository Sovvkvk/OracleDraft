#[tauri::command]
pub fn get_hero_ids() -> Result<Vec<i32>, String> {
    crate::service::database::get_hero_ids().map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_hero_info(hero_id: i32) -> Result<[String; 3], String> {
    crate::service::database::get_hero_info(hero_id).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_all_hero_info() -> Result<Vec<crate::service::database::HeroInfo>, String> {
    crate::service::database::get_all_hero_info().map_err(|error| error.to_string())
}
