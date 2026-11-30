#[tauri::command]
pub fn get_all_hero_info() -> Result<Vec<crate::service::database::HeroInfo>, String> {
    crate::service::database::get_all_hero_info().map_err(|error| error.to_string())
}
