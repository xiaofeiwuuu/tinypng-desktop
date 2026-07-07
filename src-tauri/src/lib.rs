mod compress;
mod local;
mod metadata;

use compress::CancelState;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(CancelState(Arc::new(AtomicBool::new(false))))
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            compress::scan_images,
            compress::compress,
            compress::cancel_compress,
            compress::apply_metadata
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
