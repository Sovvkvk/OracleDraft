#[tauri::command]
pub async fn update_all(window: tauri::Window) -> Result<(), String> {
    use tauri::Emitter;

    crate::service::ingest_static_data::run_full_ingest_with_progress(move |progress| {
        let _ = window.emit("ingest-progress", progress);
    })
    .await
}
