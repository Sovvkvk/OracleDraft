pub mod command;
pub mod service;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            service::database::init_runtime_paths(app.handle())
                .map_err(|error| Box::<dyn std::error::Error>::from(error))?;
            Ok(())
        })
        .manage(service::bp_recommendation::BpPoolState::default())
        .invoke_handler(tauri::generate_handler![
            command::bp_recommendation::create_bp_pool,
            command::bp_recommendation::reset_bp_pool,
            command::bp_recommendation::add_bp_pool_player,
            command::bp_recommendation::remove_bp_pool_player,
            command::bp_recommendation::set_bp_pool_player_roles,
            command::bp_recommendation::infer_bp_player_position,
            command::bp_recommendation::remove_bp_pool,
            command::bp_confrontation::search_bp_confrontation,
            command::bp_confrontation::get_bp_confrontation_state,
            command::bp_confrontation::evaluate_bp_confrontation,
            command::bp_confrontation::apply_bp_confrontation_choice,
            command::bp_confrontation::undo_bp_confrontation_choice,
            command::bp_confrontation::set_bp_confrontation_sequence,
            command::ingest_static_data::update_all,
            command::ingest_static_data::update_hero_position,
            command::ingest_static_data::update_hero_matchups,
            command::ingest_static_data::update_hero_synergies,
            command::ingest_static_data::update_hero_rank_stats,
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
