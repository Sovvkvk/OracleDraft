pub mod command;
pub mod service;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            command::ingest_static_data::update_all,
            command::database::get_hero_ids,
            command::database::get_all_hero_info,
            command::calculation::get_sorted_smoothed_winrate_counter,
            command::calculation::get_sorted_hero_winrate,
            command::player::search_personname,
            command::player::serch_player,
            command::player::recent_matches,
            command::player::search_hero_pool,
            command::player::search_ward_map
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
