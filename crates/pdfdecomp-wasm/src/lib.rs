use std::cell::RefCell;

use pdfdecomp_core::font::FALLBACK_SANS_BYTES;
use pdfdecomp_core::layout_onnx::{apply_detections_to_regions, decode_doclayout_yolo, letterbox_transform, preprocess_rgba_to_nchw, LayoutDetection};
use pdfdecomp_core::patcher::{preview_reflow as core_preview_reflow, PatchOptions};
use pdfdecomp_core::pipeline::DocumentSession;
use pdfdecomp_core::render::PageRenderer;
use pdfdecomp_core::scanner::{edit_scanned_region, recognize_page_ascii};
use serde_json::json;
use wasm_bindgen::prelude::*;

#[derive(Default)]
struct WasmState {
    session: Option<DocumentSession>,
    last_output: Vec<u8>,
    render_buffer: Vec<u8>,
    renderer: Option<(u64, PageRenderer)>,
}

thread_local! {
    static STATE: RefCell<WasmState> = RefCell::new(WasmState::default());
}

fn js_err(err: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&err.to_string())
}

fn with_session<R>(f: impl FnOnce(&mut DocumentSession) -> Result<R, JsValue>) -> Result<R, JsValue> {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let session = state
            .session
            .as_mut()
            .ok_or_else(|| JsValue::from_str("no document is open"))?;
        f(session)
    })
}

#[wasm_bindgen]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Open a PDF from bytes, build the DocumentIR and return its summary as JSON.
#[wasm_bindgen]
pub fn open_document(bytes: &[u8]) -> Result<String, JsValue> {
    let session = DocumentSession::open(bytes).map_err(js_err)?;
    let summary = serde_json::to_string(&session.summary()).map_err(js_err)?;
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.session = Some(session);
        state.last_output.clear();
        state.render_buffer.clear();
        state.renderer = None;
    });
    Ok(summary)
}

#[wasm_bindgen]
pub fn get_summary() -> Result<String, JsValue> {
    with_session(|s| serde_json::to_string(&s.summary()).map_err(js_err))
}

#[wasm_bindgen]
pub fn get_document_ir() -> Result<String, JsValue> {
    with_session(|s| serde_json::to_string(&s.ir).map_err(js_err))
}

#[wasm_bindgen]
pub fn get_blocks() -> Result<String, JsValue> {
    with_session(|s| serde_json::to_string(&s.inspect_blocks()).map_err(js_err))
}

#[wasm_bindgen]
pub fn get_links() -> Result<String, JsValue> {
    with_session(|s| serde_json::to_string(s.links()).map_err(js_err))
}

#[wasm_bindgen]
pub fn get_render_data() -> Result<String, JsValue> {
    with_session(|s| serde_json::to_string(&s.render_data()).map_err(js_err))
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

#[wasm_bindgen]
pub fn render_page_png(page_index: u32, scale: f32) -> Result<Vec<u8>, JsValue> {
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        let (key, fresh) = {
            let session = state
                .session
                .as_ref()
                .ok_or_else(|| JsValue::from_str("no document is open"))?;
            let bytes = &session.ir.source_bytes;
            let key = hash_bytes(bytes);
            let needs_new = state.renderer.as_ref().map(|(k, _)| *k) != Some(key);
            let fresh = if needs_new {
                Some(PageRenderer::new(bytes).map_err(js_err)?)
            } else {
                None
            };
            (key, fresh)
        };
        if let Some(renderer) = fresh {
            state.renderer = Some((key, renderer));
        }
        state
            .renderer
            .as_ref()
            .expect("renderer initialized")
            .1
            .render_page_png(page_index as usize, scale)
            .map_err(js_err)
    })
}

#[wasm_bindgen]
pub fn get_page_render_data(page_index: u32) -> Result<String, JsValue> {
    with_session(|s| {
        let data = s
            .page_render_data(page_index)
            .ok_or_else(|| JsValue::from_str("page not found"))?;
        serde_json::to_string(&data).map_err(js_err)
    })
}

/// Fill the shared render buffer with the current render payload and return its
/// pointer in wasm linear memory. JS can create a zero-copy Uint8Array view.
#[wasm_bindgen]
pub fn prepare_render_buffer() -> Result<u32, JsValue> {
    let json = with_session(|s| serde_json::to_string(&s.render_data()).map_err(js_err))?;
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.render_buffer = json.into_bytes();
        Ok(state.render_buffer.as_ptr() as u32)
    })
}

#[wasm_bindgen]
pub fn render_buffer_len() -> u32 {
    STATE.with(|cell| cell.borrow().render_buffer.len() as u32)
}

#[wasm_bindgen]
pub fn preview_reflow(block_id: u64, new_text: &str) -> Result<String, JsValue> {
    with_session(|s| {
        let result = core_preview_reflow(&s.ir, block_id, new_text).map_err(js_err)?;
        serde_json::to_string(&result).map_err(js_err)
    })
}

/// Surgically replace a block and return a JSON summary. The updated PDF bytes
/// are available through `get_last_output_bytes`.
#[wasm_bindgen]
pub fn replace_text(block_id: u64, new_text: &str, preserve_layout: bool) -> Result<String, JsValue> {
    replace_text_with_options(block_id, new_text, preserve_layout, false)
}

#[wasm_bindgen]
pub fn replace_text_with_options(
    block_id: u64,
    new_text: &str,
    preserve_layout: bool,
    allow_overflow_shift: bool,
) -> Result<String, JsValue> {
    let options = PatchOptions {
        preserve_layout,
        allow_fallback: true,
        refresh_ir: true,
        allow_overflow_shift,
    };
    let outcome = with_session(|s| s.replace_text(block_id, new_text, &options).map_err(js_err))?;
    let summary = with_session(|s| serde_json::to_string(&s.summary()).map_err(js_err))?;
    let payload = json!({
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
        "output_bytes_len": outcome.output_bytes.len(),
        "summary": serde_json::from_str::<serde_json::Value>(&summary).unwrap_or(serde_json::Value::Null),
    });
    STATE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.last_output = outcome.output_bytes;
        state.renderer = None;
    });
    Ok(payload.to_string())
}

#[wasm_bindgen]
pub fn get_last_output_bytes() -> Vec<u8> {
    STATE.with(|cell| cell.borrow().last_output.clone())
}

/// Decode the largest image XObject on a page as PNG bytes (scanned pages).
#[wasm_bindgen]
pub fn get_page_image_png(page_index: u32) -> Result<Vec<u8>, JsValue> {
    with_session(|s| {
        Ok(pdfdecomp_core::pipeline::page_image_png(&s.ir, page_index)
            .map_err(js_err)?
            .unwrap_or_default())
    })
}

#[wasm_bindgen]
pub fn get_source_bytes() -> Vec<u8> {
    STATE.with(|cell| {
        cell.borrow()
            .session
            .as_ref()
            .map(|s| s.output_bytes().to_vec())
            .unwrap_or_default()
    })
}

/// Persist an edited scanned-page PNG into the session's incremental PDF output.
#[wasm_bindgen]
pub fn replace_scanned_image(page_index: u32, png_bytes: &[u8]) -> Result<String, JsValue> {
    let img = image::load_from_memory(png_bytes).map_err(js_err)?.to_rgb8();
    let summary = with_session(|s| {
        s.replace_page_image(page_index, img.as_raw(), img.width(), img.height())
            .map_err(js_err)?;
        serde_json::to_string(&s.summary()).map_err(js_err)
    })?;
    STATE.with(|cell| {
        cell.borrow_mut().renderer = None;
    });
    Ok(summary)
}

/// Extract reading-order text for a page, including invisible OCR layers.
#[wasm_bindgen]
pub fn get_page_text(page_index: u32) -> Result<String, JsValue> {
    with_session(|s| {
        pdfdecomp_core::parser::extract_page_text(&s.ir.source_bytes, page_index).map_err(js_err)
    })
}

/// Extract reading-order text lines with glyph boxes for highlighting.
#[wasm_bindgen]
pub fn get_page_text_lines(page_index: u32) -> Result<String, JsValue> {
    with_session(|s| {
        let lines = pdfdecomp_core::parser::extract_page_text_lines(&s.ir.source_bytes, page_index)
            .map_err(js_err)?;
        serde_json::to_string(&lines).map_err(js_err)
    })
}

/// Append an invisible searchable OCR text layer to a scanned page.
#[wasm_bindgen]
pub fn add_ocr_text_layer(
    page_index: u32,
    boxes_json: &str,
    image_width: u32,
    image_height: u32,
) -> Result<String, JsValue> {
    let lines: Vec<pdfdecomp_core::patcher::ocr_layer::OcrTextLine> =
        serde_json::from_str(boxes_json).map_err(js_err)?;
    let summary = with_session(|s| {
        let out = pdfdecomp_core::patcher::ocr_layer::add_ocr_text_layer(
            &s.ir,
            page_index,
            &lines,
            image_width,
            image_height,
        )
        .map_err(js_err)?;
        s.ir.source_bytes_len = out.len();
        s.ir.source_bytes = out;
        serde_json::to_string(&s.summary()).map_err(js_err)
    })?;
    STATE.with(|cell| {
        cell.borrow_mut().renderer = None;
    });
    Ok(summary)
}

/// OCR a scanned PNG with the lightweight ASCII template engine.
#[wasm_bindgen]
pub fn ocr_png(png_bytes: &[u8], font_size: f32) -> Result<String, JsValue> {
    let img = image::load_from_memory(png_bytes)
        .map_err(js_err)?
        .to_rgb8();
    let boxes = recognize_page_ascii(img.as_raw(), img.width(), img.height(), FALLBACK_SANS_BYTES, font_size)
        .map_err(js_err)?;
    let payload: Vec<serde_json::Value> = boxes
        .into_iter()
        .map(|b| {
            json!({
                "x0": b.x0, "y0": b.y0, "x1": b.x1, "y1": b.y1,
                "text": b.text, "confidence": b.confidence,
                "angle_deg": b.angle_deg, "ink_rgb": b.ink_rgb,
            })
        })
        .collect();
    serde_json::to_string(&payload).map_err(js_err)
}

/// Inpaint a scanned text box and reprint replacement text, returning PNG bytes.
#[wasm_bindgen]
pub fn edit_scanned_png(
    png_bytes: &[u8],
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    new_text: &str,
    font_size: f32,
) -> Result<Vec<u8>, JsValue> {
    let img = image::load_from_memory(png_bytes)
        .map_err(js_err)?
        .to_rgb8();
    let result = edit_scanned_region(
        img.as_raw(),
        img.width(),
        img.height(),
        (x0, y0, x1, y1),
        new_text,
        FALLBACK_SANS_BYTES,
        font_size,
        [28, 28, 30],
    )
    .map_err(js_err)?;
    let out = image::RgbImage::from_raw(result.width, result.height, result.image_rgb)
        .ok_or_else(|| JsValue::from_str("failed to build output image"))?;
    let mut cursor = std::io::Cursor::new(Vec::new());
    out.write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(js_err)?;
    Ok(cursor.into_inner())
}

/// Preprocess RGBA pixels into a letterboxed NCHW float tensor for DocLayout-YOLO.
#[wasm_bindgen]
pub fn doclayout_preprocess_rgba(rgba: &[u8], width: u32, height: u32, target: u32) -> Vec<f32> {
    preprocess_rgba_to_nchw(rgba, width, height, target)
}

/// Decode a DocLayout-YOLO output tensor into page-space detections (JSON).
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn doclayout_decode(
    output: &[f32],
    shape: &[u32],
    page_x0: f32,
    page_y0: f32,
    page_x1: f32,
    page_y1: f32,
    image_width: u32,
    image_height: u32,
    target: u32,
    conf_threshold: f32,
    iou_threshold: f32,
) -> Result<String, JsValue> {
    let transform = letterbox_transform(image_width, image_height, target);
    let media_box = pdfdecomp_core::ir::PdfRect::new(page_x0, page_y0, page_x1, page_y1);
    let dims: Vec<usize> = shape.iter().map(|v| *v as usize).collect();
    let detections = decode_doclayout_yolo(
        output,
        &dims,
        &transform,
        &media_box,
        conf_threshold,
        iou_threshold,
    );
    serde_json::to_string(&detections).map_err(js_err)
}

/// Apply ONNX detections to heuristic layout regions and return refined JSON.
#[wasm_bindgen]
pub fn doclayout_apply_detections(
    regions_json: &str,
    detections_json: &str,
) -> Result<String, JsValue> {
    let mut regions: Vec<pdfdecomp_core::ir::LayoutRegion> =
        serde_json::from_str(regions_json).map_err(js_err)?;
    let detections: Vec<pdfdecomp_core::layout_onnx::LayoutDetection> =
        serde_json::from_str(detections_json).map_err(js_err)?;
    pdfdecomp_core::layout_onnx::apply_detections_to_regions(&mut regions, &detections);
    serde_json::to_string(&regions).map_err(js_err)
}

/// Apply ONNX detections to the open session's layout regions and return the
/// updated summary. Region kinds and reading order are refined in place.
#[wasm_bindgen]
pub fn apply_layout_detections(page_index: u32, detections_json: &str) -> Result<String, JsValue> {
    let detections: Vec<LayoutDetection> = serde_json::from_str(detections_json).map_err(js_err)?;
    with_session(|s| {
        let page = s
            .ir
            .pages
            .get_mut(page_index as usize)
            .ok_or_else(|| JsValue::from_str("page not found"))?;
        apply_detections_to_regions(&mut page.layout_regions, &detections);
        serde_json::to_string(&s.summary()).map_err(js_err)
    })
}
