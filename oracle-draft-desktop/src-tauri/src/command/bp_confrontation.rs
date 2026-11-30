use crate::service::bp_confrontation::{
    self, DraftOperationView, DraftStatus, MctsConfig, MctsReport,
};
use crate::service::bp_recommendation::{BpPoolState, DraftEvaluation};

#[tauri::command]
pub(crate) async fn search_bp_confrontation(
    state: tauri::State<'_, BpPoolState>,
    iterations: usize,
    c_puct: f64,
    prior_temperature: f64,
    uniform_prior_mix: f64,
    value_scale: f64,
) -> Result<MctsReport, String> {
    let config = MctsConfig {
        iterations,
        c_puct,
        prior_temperature,
        uniform_prior_mix,
        value_scale,
        ..MctsConfig::default()
    };
    let prepared = bp_confrontation::prepare_search(&state, config)?;
    tauri::async_runtime::spawn_blocking(move || bp_confrontation::run_prepared_search(prepared))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) fn get_bp_confrontation_state(
    state: tauri::State<'_, BpPoolState>,
) -> Result<DraftStatus, String> {
    bp_confrontation::draft_status(&state)
}

#[tauri::command]
pub(crate) fn evaluate_bp_confrontation(
    state: tauri::State<'_, BpPoolState>,
    value_scale: Option<f64>,
) -> Result<DraftEvaluation, String> {
    bp_confrontation::evaluate_draft(&state, value_scale)
}

#[tauri::command]
pub(crate) fn apply_bp_confrontation_choice(
    state: tauri::State<'_, BpPoolState>,
    hero_id: i32,
) -> Result<DraftStatus, String> {
    bp_confrontation::apply_choice(&state, hero_id)
}

#[tauri::command]
pub(crate) fn undo_bp_confrontation_choice(
    state: tauri::State<'_, BpPoolState>,
) -> Result<DraftStatus, String> {
    bp_confrontation::undo_choice(&state)
}

#[tauri::command]
pub(crate) fn set_bp_confrontation_sequence(
    state: tauri::State<'_, BpPoolState>,
    operations: Vec<DraftOperationView>,
) -> Result<DraftStatus, String> {
    bp_confrontation::set_draft_sequence(&state, operations)
}
