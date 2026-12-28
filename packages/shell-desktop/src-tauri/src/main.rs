#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use base64::Engine;
use std::fs;
use std::path::PathBuf;

use pdfdecomp_core::pipeline::DocumentSession;
use serde_json::json;

#[tauri::command]
fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn inspect_pdf(path: String) -> Result<String, String> {
    let session = DocumentSession::open_path(&path).map_err(|e| e.to_string())?;
    serde_json::to_string(&json!({
        "summary": session.summary(),
        "blocks": session.inspect_blocks(),
        "links": session.links(),
    }))
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn save_pdf(name: String, bytes_b64: String) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(bytes_b64.as_bytes())
        .map_err(|e| e.to_string())?;
    let dir = dirs_downloads().ok_or_else(|| "could not resolve Downloads directory".to_string())?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe_name = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect::<String>();
    let path = dir.join(if safe_name.to_lowercase().ends_with(".pdf") {
        safe_name
    } else {
        format!("{safe_name}.pdf")
    });
    fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

fn dirs_downloads() -> Option<PathBuf> {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = PathBuf::from(profile).join("Downloads");
        if p.exists() {
            return Some(p);
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        let p = PathBuf::from(home).join("Downloads");
        if p.exists() {
            return Some(p);
        }
    }
    None
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![core_version, inspect_pdf, save_pdf])
        .run(tauri::generate_context!())
        .expect("error while running PdfDecomp desktop shell");
}
