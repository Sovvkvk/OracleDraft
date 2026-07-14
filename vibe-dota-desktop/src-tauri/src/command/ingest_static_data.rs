#[tauri::command]
pub async fn update_all() -> Result<(), String> {
    crate::service::ingest_static_data::run_full_ingest().await
}
