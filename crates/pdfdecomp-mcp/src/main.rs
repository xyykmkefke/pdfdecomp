use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use pdfdecomp_core::patcher::PatchOptions;
use pdfdecomp_core::pipeline::DocumentSession;
use serde_json::{json, Value};

const PROTOCOL_VERSION: &str = "2024-11-05";

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let request: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                eprintln!("pdfdecomp-mcp: invalid JSON: {err}");
                continue;
            }
        };
        let method = request
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or_default();
        let id = request.get("id").cloned();
        if id.is_none() {
            continue;
        }
        let id = id.unwrap();
        let response = match method {
            "initialize" => Ok(json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": {
                    "name": "pdfdecomp-mcp",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": "PdfDecomp reverse-typesetting tools: inspect PDF structure, surgically replace text blocks, and extract semantic links."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(json!({ "tools": tool_definitions() })),
            "tools/call" => Ok(call_tool(request.get("params"))),
            other => Err((-32601, format!("method not found: {other}"))),
        };
        let payload = match response {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
            }
        };
        if writeln!(out, "{payload}").is_err() {
            break;
        }
        let _ = out.flush();
    }
}

fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "inspect_document_structure",
            "description": "Parse a PDF and return its DocumentIR summary, editable text blocks, and semantic links.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the PDF file." },
                    "include_blocks": { "type": "boolean", "default": true },
                    "include_links": { "type": "boolean", "default": true }
                },
                "required": ["path"]
            }
        }),
        json!({
            "name": "fluid_replace_text",
            "description": "Surgically replace a text block in a PDF, reflowing inside its clip bounds and writing an incremental update.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the source PDF." },
                    "block_id": { "type": "integer", "description": "Block id from inspect_document_structure." },
                    "new_text": { "type": "string", "description": "Replacement text." },
                    "output_path": { "type": "string", "description": "Where to write the edited PDF. Defaults to <name>.edited.pdf." },
                    "preserve_layout": { "type": "boolean", "default": true }
                },
                "required": ["path", "block_id", "new_text"]
            }
        }),
        json!({
            "name": "extract_semantic_links",
            "description": "Extract Sioyek-style semantic links (figure, table, equation, citation, section) from a PDF.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the PDF file." }
                },
                "required": ["path"]
            }
        }),
    ]
}

fn call_tool(params: Option<&Value>) -> Value {
    let params = match params {
        Some(p) => p,
        None => return tool_error("missing params"),
    };
    let name = params.get("name").and_then(|n| n.as_str()).unwrap_or_default();
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let result = match name {
        "inspect_document_structure" => inspect_document_structure(&args),
        "fluid_replace_text" => fluid_replace_text(&args),
        "extract_semantic_links" => extract_semantic_links(&args),
        other => Err(format!("unknown tool: {other}")),
    };
    match result {
        Ok(value) => json!({
            "content": [{ "type": "text", "text": serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string()) }],
            "isError": false
        }),
        Err(message) => tool_error(&message),
    }
}

fn tool_error(message: &str) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true
    })
}

fn require_path(args: &Value) -> Result<PathBuf, String> {
    args.get("path")
        .and_then(|p| p.as_str())
        .map(PathBuf::from)
        .ok_or_else(|| "missing required argument: path".to_string())
}

fn inspect_document_structure(args: &Value) -> Result<Value, String> {
    let path = require_path(args)?;
    let session = DocumentSession::open_path(&path).map_err(|e| e.to_string())?;
    let include_blocks = args
        .get("include_blocks")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let include_links = args
        .get("include_links")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let mut payload = json!({
        "path": path.display().to_string(),
        "summary": session.summary(),
    });
    if include_blocks {
        payload["blocks"] = serde_json::to_value(session.inspect_blocks()).map_err(|e| e.to_string())?;
    }
    if include_links {
        payload["links"] = serde_json::to_value(session.links()).map_err(|e| e.to_string())?;
    }
    Ok(payload)
}

fn extract_semantic_links(args: &Value) -> Result<Value, String> {
    let path = require_path(args)?;
    let session = DocumentSession::open_path(&path).map_err(|e| e.to_string())?;
    Ok(json!({
        "path": path.display().to_string(),
        "link_count": session.links().len(),
        "links": session.links(),
    }))
}

fn fluid_replace_text(args: &Value) -> Result<Value, String> {
    let path = require_path(args)?;
    let block_id = args
        .get("block_id")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "missing required argument: block_id".to_string())?;
    let new_text = args
        .get("new_text")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "missing required argument: new_text".to_string())?;
    let preserve_layout = args
        .get("preserve_layout")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let allow_overflow_shift = args
        .get("allow_overflow_shift")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let output_path = match args.get("output_path").and_then(|v| v.as_str()) {
        Some(p) => PathBuf::from(p),
        None => {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("document");
            path.with_file_name(format!("{stem}.edited.pdf"))
        }
    };
    let mut session = DocumentSession::open_path(&path).map_err(|e| e.to_string())?;
    let options = PatchOptions {
        preserve_layout,
        allow_fallback: true,
        refresh_ir: true,
        allow_overflow_shift,
    };
    let outcome = session
        .replace_text(block_id, new_text, &options)
        .map_err(|e| e.to_string())?;
    session
        .save_patch(&output_path, &outcome)
        .map_err(|e| e.to_string())?;
    Ok(json!({
        "path": path.display().to_string(),
        "output_path": output_path.display().to_string(),
        "output_bytes_len": outcome.output_bytes.len(),
        "record": outcome.record,
        "fallback_font_used": outcome.fallback_font_used,
        "tz_scale": outcome.tz_scale,
        "shifted_blocks": outcome.shifted_blocks,
        "gap_adjustments": outcome.gap_adjustments,
        "font_scale": outcome.font_scale,
        "overflow_tier": outcome.overflow_tier,
        "overflow_pt": outcome.overflow_pt,
        "reflow": {
            "engine": outcome.reflow.engine,
            "line_count": outcome.reflow.line_count,
            "width": outcome.reflow.width,
            "height": outcome.reflow.height,
            "overflow": outcome.reflow.overflow,
        },
        "summary": session.summary(),
    }))
}
