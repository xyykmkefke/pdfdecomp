#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use base64::Engine;
use std::fs;
use std::path::PathBuf;

use pdfdecomp_core::pipeline::DocumentSession;
use tauri_plugin_deep_link::DeepLinkExt;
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

fn save_pdf_to_dir(dir: &std::path::Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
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
    Ok(path)
}

#[tauri::command]
fn save_pdf(name: String, bytes_b64: String) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(bytes_b64.as_bytes())
        .map_err(|e| e.to_string())?;
    let dir = dirs_downloads().ok_or_else(|| "could not resolve Downloads directory".to_string())?;
    let path = save_pdf_to_dir(&dir, &name, &bytes)?;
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
        .plugin(tauri_plugin_deep_link::init())
        .setup(|app| {
            #[cfg(any(windows, target_os = "linux"))]
            {
                app.deep_link().register_all()?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![core_version, inspect_pdf, save_pdf])
        .run(tauri::generate_context!())
        .expect("error while running PdfDecomp desktop shell");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_pdf_sanitizes_name_and_writes_bytes() {
        let dir = std::env::temp_dir().join(format!("pdfdecomp-desktop-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let bytes = b"%PDF-1.4\n% desktop save test\n%%EOF\n";
        let path = save_pdf_to_dir(&dir, "a/b:c*?.pdf", bytes).expect("save");
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("a_b_c__.pdf"));
        assert_eq!(fs::read(&path).expect("read"), bytes);
        let path2 = save_pdf_to_dir(&dir, "report", bytes).expect("save2");
        assert_eq!(path2.file_name().and_then(|n| n.to_str()), Some("report.pdf"));
        let _ = fs::remove_dir_all(&dir);
    }
}
