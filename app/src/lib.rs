pub mod answers;
mod awake;
pub mod download;
#[cfg(windows)]
pub mod elevate;
pub mod job;

use bootiso_core::iso;
use bootiso_disks::Disk;
use job::{Failure, Job, Outcome, Progress};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, WindowEvent};

static CANCEL: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);

const SITE: &str = "https://getiso.2c2t.dev";

fn site() -> String {
    // Another catalogue, to try one out. Not in the published application.
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("BOOTISO_SITE") {
        return url;
    }
    SITE.to_string()
}

async fn away<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    tauri::async_runtime::spawn_blocking(work).await.expect("the task ends")
}

/// The GetISO catalogue. Without a network, the last one received.
#[tauri::command]
async fn catalogue(app: AppHandle) -> Result<serde_json::Value, String> {
    let saved = app.path().app_cache_dir().map(|d| d.join("catalogue.json"));
    away(move || {
        let fetched = download::agent()
            .get(format!("{}/api/v1/catalogue", site()))
            .call()
            .and_then(|mut r| r.body_mut().read_json::<serde_json::Value>())
            .map_err(|e| e.to_string());
        match (fetched, saved) {
            (Ok(data), Ok(path)) => {
                let _ = path.parent().map(std::fs::create_dir_all);
                let _ = std::fs::write(path, data.to_string());
                Ok(data)
            }
            (Ok(data), Err(_)) => Ok(data),
            (Err(e), Ok(path)) => std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or(e),
            (Err(e), Err(_)) => Err(e),
        }
    })
    .await
}

#[tauri::command]
async fn disks() -> Result<Vec<Disk>, String> {
    away(|| bootiso_disks::list().map_err(|e| e.to_string())).await
}

#[tauri::command]
async fn inspect(path: PathBuf) -> Result<iso::Info, String> {
    away(move || {
        let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        iso::inspect(&file).map_err(|e| e.to_string())
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    File(PathBuf),
    Download { urls: Vec<String>, sha256: Option<String>, name: String },
}

/// Only addresses of the catalogue's site: the interface never sends the download elsewhere.
fn allowed(url: &str) -> bool {
    url.strip_prefix(&site()).is_some_and(|rest| rest.starts_with("/isos/"))
}

/// Downloads if needed, then makes the key. Returns the ISO file, to offer it again next time.
#[tauri::command]
async fn create(app: AppHandle, source: Source, disk: Disk, choices: answers::Choices) -> Result<PathBuf, Failure> {
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err(Failure::Busy);
    }
    CANCEL.store(false, Ordering::SeqCst);
    let result = away(move || {
        let _awake = awake::keep();
        let window = app.clone();
        let mut last: Option<(job::Step, Instant)> = None;
        let mut progress = move |p: Progress| {
            // Ten times a second is enough to look smooth.
            let due = last.is_none_or(|(step, at)| step != p.step || at.elapsed() > Duration::from_millis(100));
            if due || p.done == p.total {
                last = Some((p.step, Instant::now()));
                let _ = window.emit("progress", p);
            }
        };
        let path = match source {
            Source::File(path) => path,
            Source::Download { urls, sha256, name } => {
                let folder = app.path().download_dir().map_err(|e| Failure::Other { detail: e.to_string() })?;
                let urls: Vec<String> = urls.into_iter().filter(|u| allowed(u)).collect();
                download::fetch(&urls, sha256.as_deref(), &format!("{name}.iso"), &folder, &CANCEL, &mut progress)?
            }
        };
        let job = Job { source: path.clone(), disk, answers: answers::xml(choices) };
        make(&job, &mut progress)?;
        Ok(path)
    })
    .await;
    BUSY.store(false, Ordering::SeqCst);
    result
}

fn make(job: &Job, progress: &mut impl FnMut(Progress)) -> Outcome {
    #[cfg(windows)]
    return elevate::run(job, &CANCEL, progress);
    #[cfg(not(windows))]
    job::run(job, &CANCEL, progress)
}

#[tauri::command]
fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

/// Tells the interface when keys come and go.
fn watch(app: AppHandle) {
    std::thread::spawn(move || {
        let mut known = None;
        loop {
            // The key being written comes and goes by itself.
            if !BUSY.load(Ordering::SeqCst) {
                let now = bootiso_disks::list().ok();
                if now != known {
                    let _ = app.emit("disks", now.clone().unwrap_or_default());
                    known = now;
                }
            }
            std::thread::sleep(Duration::from_millis(1500));
        }
    });
}

/// Stops the key being made, leaves it the time to close, then closes the application.
#[tauri::command]
async fn quit(app: AppHandle) {
    CANCEL.store(true, Ordering::SeqCst);
    away(|| {
        let since = Instant::now();
        while BUSY.load(Ordering::SeqCst) && since.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
        }
    })
    .await;
    app.exit(0);
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![catalogue, disks, inspect, create, cancel, quit])
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if BUSY.load(Ordering::SeqCst) {
                    api.prevent_close();
                    // The interface asks first: the key would be unusable.
                    let _ = window.emit("closing", ());
                }
            }
        })
        .setup(|app| {
            watch(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("the window opens");
}
