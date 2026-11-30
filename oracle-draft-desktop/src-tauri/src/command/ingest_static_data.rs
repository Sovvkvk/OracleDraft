#[tauri::command]
pub(crate) async fn update_all(
    window: tauri::Window,
    state: tauri::State<'_, crate::service::bp_recommendation::BpPoolState>,
) -> Result<(), String> {
    use tauri::Emitter;

    crate::service::ingest_static_data::run_full_ingest_with_progress(move |progress| {
        let _ = window.emit("ingest-progress", progress);
    })
    .await?;

    state.reload_database()
}

#[tauri::command]
pub(crate) async fn update_hero_position(
    token: String,
    state: tauri::State<'_, crate::service::bp_recommendation::BpPoolState>,
) -> Result<usize, String> {
    let row_count = crate::service::ingest_static_data::update_stratz_hero_position(&token).await?;

    state.reload_database()?;
    Ok(row_count)
}

#[tauri::command]
pub(crate) async fn update_hero_matchups(
    token: String,
    window: tauri::Window,
    state: tauri::State<'_, crate::service::bp_recommendation::BpPoolState>,
) -> Result<crate::service::ingest_static_data::HeroMatchupUpdateResult, String> {
    use tauri::Emitter;

    let result = crate::service::ingest_static_data::update_stratz_hero_matchups_with_progress(
        &token,
        move |progress| {
            let _ = window.emit("ingest-progress", progress);
        },
    )
    .await?;

    state.reload_database()?;
    Ok(result)
}

#[tauri::command]
pub(crate) async fn update_hero_synergies(
    token: String,
    window: tauri::Window,
) -> Result<crate::service::ingest_static_data::HeroSynergyUpdateResult, String> {
    use tauri::Emitter;

    crate::service::ingest_static_data::update_stratz_hero_synergies_with_progress(
        &token,
        move |progress| {
            let _ = window.emit("ingest-progress", progress);
        },
    )
    .await
}

#[tauri::command]
pub(crate) async fn update_hero_rank_stats(
    token: String,
    window: tauri::Window,
    state: tauri::State<'_, crate::service::bp_recommendation::BpPoolState>,
) -> Result<crate::service::ingest_static_data::HeroRankStatsUpdateResult, String> {
    use tauri::Emitter;

    let result = crate::service::ingest_static_data::update_stratz_hero_rank_stats_with_progress(
        &token,
        move |progress| {
            let _ = window.emit("ingest-progress", progress);
        },
    )
    .await?;

    state.reload_database()?;
    Ok(result)
}
