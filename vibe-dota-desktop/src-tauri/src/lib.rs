use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::Duration,
};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

use serde::Serialize;
use serde_json::Value;

pub mod service;

const LOCAL_API_BASE: &str = "http://127.0.0.1:8010";
const LOCAL_API_ROUTES_URL: &str = "http://127.0.0.1:8010/routes";

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Default)]
struct PythonApiProcessState {
    child: Mutex<Option<Child>>,
}

#[derive(Serialize)]
struct PythonApiStartResponse {
    status: String,
    url: String,
}

// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
#[tauri::command]
fn greet(name: &str) -> String {
    format!("test!{}", name)
}

fn workspace_root() -> Result<PathBuf, String> {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| "failed to resolve workspace root".to_string())
}

fn spawn_python_api_process(project_root: &Path) -> Result<Child, String> {
    let mut last_error = None;

    for executable in ["python", "py"] {
        let mut command = Command::new(executable);
        command
            .arg("-m")
            .arg("service.api_server")
            .current_dir(project_root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(target_os = "windows")]
        command.creation_flags(CREATE_NO_WINDOW);

        match command.spawn() {
            Ok(child) => return Ok(child),
            Err(err) => last_error = Some(format!("{executable}: {err}")),
        }
    }

    Err(format!(
        "failed to launch python api server: {}",
        last_error.unwrap_or_else(|| "no python launcher candidates succeeded".to_string())
    ))
}

fn is_safe_route_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

async fn is_local_api_available() -> bool {
    reqwest::Client::new()
        .get(LOCAL_API_ROUTES_URL)
        .send()
        .await
        .map(|response| response.status().is_success())
        .unwrap_or(false)
}

fn start_response(status: &str) -> PythonApiStartResponse {
    PythonApiStartResponse {
        status: status.to_string(),
        url: LOCAL_API_BASE.to_string(),
    }
}

#[tauri::command]
async fn start_python_api(
    state: tauri::State<'_, PythonApiProcessState>,
) -> Result<PythonApiStartResponse, String> {
    if is_local_api_available().await {
        return Ok(start_response("already_running"));
    }

    {
        let mut guard = state
            .child
            .lock()
            .map_err(|_| "failed to lock python api process state".to_string())?;

        if let Some(child) = guard.as_mut() {
            match child.try_wait() {
                Ok(None) => {}
                Ok(Some(_)) => {
                    *guard = None;
                }
                Err(err) => {
                    return Err(format!("failed to inspect python api process: {err}"));
                }
            }
        }

        if guard.is_none() {
            let project_root = workspace_root()?;
            *guard = Some(spawn_python_api_process(&project_root)?);
        }
    }

    for _ in 0..25 {
        if is_local_api_available().await {
            return Ok(start_response("started"));
        }

        std::thread::sleep(Duration::from_millis(200));
    }

    Err(format!(
        "python api server did not become ready at {}",
        LOCAL_API_ROUTES_URL
    ))
}

async fn post_local_api(scope: &str, route: &str, params: Value) -> Result<Value, String> {
    if !is_safe_route_segment(route) {
        return Err("route must contain only letters, numbers, or underscores".to_string());
    }

    let client = reqwest::Client::new();
    let url = format!("{LOCAL_API_BASE}/{scope}/{route}");

    let response = client
        .post(&url)
        .json(&params)
        .send()
        .await
        .map_err(|e| format!("failed to call python api: {e}"))?;

    let status = response.status();

    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(format!(
            "python api returned {} for {}: {}",
            status, url, body
        ));
    }

    response
        .json::<Value>()
        .await
        .map_err(|e| format!("python api returned invalid json for {url}: {e}"))
}

#[tauri::command]
async fn call_output_api(route: String, params: Value) -> Result<Value, String> {
    post_local_api("output", &route, params).await
}

#[tauri::command]
async fn call_input_api(route: String, params: Value) -> Result<Value, String> {
    post_local_api("input", &route, params).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(PythonApiProcessState::default())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            greet,
            start_python_api,
            call_output_api,
            call_input_api
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
