//! Optional DocLayout-YOLO (ONNX) layout adapter with heuristic fallback.
//!
//! The browser/native shell can run the ONNX model with any runtime and feed
//! the raw output tensor here. This module owns the model-independent parts:
//! letterbox preprocessing, YOLO output decoding, NMS, page-space mapping and
//! applying detections to the heuristic layout regions. When no model output
//! is available the existing heuristic layout is returned unchanged.

use crate::ir::{LayoutRegion, PdfRect, RegionKind};
use serde::{Deserialize, Serialize};

/// DocLayout-YOLO (DocSynth300K) class names in model output order.
pub const DOCLAYOUT_CLASSES: [&str; 11] = [
    "title",
    "plain text",
    "abandon",
    "figure",
    "figure_caption",
    "table",
    "table_caption",
    "table_footnote",
    "isolate_formula",
    "formula",
    "formula_caption",
];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LetterboxTransform {
    pub scale: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    pub target: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LayoutDetection {
    pub class_id: usize,
    pub class_name: String,
    pub confidence: f32,
    pub bbox: PdfRect,
}

pub fn letterbox_transform(width: u32, height: u32, target: u32) -> LetterboxTransform {
    let target = target.max(1);
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let scale = (target as f32 / w).min(target as f32 / h);
    let new_w = w * scale;
    let new_h = h * scale;
    LetterboxTransform {
        scale,
        pad_x: (target as f32 - new_w) * 0.5,
        pad_y: (target as f32 - new_h) * 0.5,
        target,
    }
}

/// Convert RGBA8 pixels into a letterboxed NCHW RGB float tensor in `[0, 1]`.
/// Padding uses the standard YOLO gray (114/255).
pub fn preprocess_rgba_to_nchw(rgba: &[u8], width: u32, height: u32, target: u32) -> Vec<f32> {
    let t = letterbox_transform(width, height, target);
    let target = t.target as usize;
    let mut out = vec![114.0 / 255.0; 3 * target * target];
    let src_w = width.max(1) as usize;
    let src_h = height.max(1) as usize;
    if rgba.len() < src_w * src_h * 4 {
        return out;
    }
    let new_w = (src_w as f32 * t.scale).round().max(1.0) as usize;
    let new_h = (src_h as f32 * t.scale).round().max(1.0) as usize;
    let off_x = ((target as f32 - new_w as f32) * 0.5).round().max(0.0) as usize;
    let off_y = ((target as f32 - new_h as f32) * 0.5).round().max(0.0) as usize;
    for y in 0..new_h.min(target) {
        let sy = ((y as f32 + 0.5) / t.scale).floor() as usize;
        let sy = sy.min(src_h - 1);
        for x in 0..new_w.min(target) {
            let sx = ((x as f32 + 0.5) / t.scale).floor() as usize;
            let sx = sx.min(src_w - 1);
            let si = (sy * src_w + sx) * 4;
            let di = (y + off_y) * target + (x + off_x);
            out[di] = rgba[si] as f32 / 255.0;
            out[target * target + di] = rgba[si + 1] as f32 / 255.0;
            out[2 * target * target + di] = rgba[si + 2] as f32 / 255.0;
        }
    }
    out
}

fn iou(a: &PdfRect, b: &PdfRect) -> f32 {
    let x0 = a.x0.max(b.x0);
    let y0 = a.y0.max(b.y0);
    let x1 = a.x1.min(b.x1);
    let y1 = a.y1.min(b.y1);
    let inter = (x1 - x0).max(0.0) * (y1 - y0).max(0.0);
    let union = a.width() * a.height() + b.width() * b.height() - inter;
    if union <= 1e-6 {
        0.0
    } else {
        inter / union
    }
}

fn map_box_to_page(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    transform: &LetterboxTransform,
    media_box: &PdfRect,
) -> PdfRect {
    let target = transform.target.max(1) as f32;
    let px0 = ((x0 - transform.pad_x) / transform.scale).clamp(0.0, target);
    let py0 = ((y0 - transform.pad_y) / transform.scale).clamp(0.0, target);
    let px1 = ((x1 - transform.pad_x) / transform.scale).clamp(0.0, target);
    let py1 = ((y1 - transform.pad_y) / transform.scale).clamp(0.0, target);
    let w = media_box.width();
    let h = media_box.height();
    let fx0 = media_box.x0 + (px0.min(px1) / target) * w;
    let fx1 = media_box.x0 + (px0.max(px1) / target) * w;
    let fy1 = media_box.y1 - (py0.min(py1) / target) * h;
    let fy0 = media_box.y1 - (py0.max(py1) / target) * h;
    PdfRect::new(fx0, fy0, fx1, fy1)
}

/// Decode a DocLayout-YOLO output tensor.
///
/// Accepts `[1, 4+nc, N]` (channels-first, YOLOv8/v10 export) or
/// `[1, N, 4+nc]` / `[N, 4+nc]` (channels-last). Boxes are expected as
/// `cx, cy, w, h` in letterboxed input pixels; class scores are sigmoid
/// probabilities. Coordinates are mapped back to PDF user space.
pub fn decode_doclayout_yolo(
    output: &[f32],
    shape: &[usize],
    transform: &LetterboxTransform,
    media_box: &PdfRect,
    conf_threshold: f32,
    iou_threshold: f32,
) -> Vec<LayoutDetection> {
    let nc = DOCLAYOUT_CLASSES.len();
    let end2end_rows = match shape {
        [1, n, 6] => Some(*n),
        [n, 6] => Some(*n),
        _ => None,
    };
    if let Some(rows) = end2end_rows {
        if output.len() < rows * 6 {
            return Vec::new();
        }
        let mut dets: Vec<LayoutDetection> = Vec::new();
        for i in 0..rows {
            let row = &output[i * 6..i * 6 + 6];
            let score = row[4];
            if !score.is_finite() || score < conf_threshold {
                continue;
            }
            let class_id = row[5].round() as isize;
            if class_id < 0 || class_id as usize >= nc {
                continue;
            }
            let bbox = map_box_to_page(row[0], row[1], row[2], row[3], transform, media_box);
            if bbox.width() < 0.5 || bbox.height() < 0.5 {
                continue;
            }
            let class_id = class_id as usize;
            dets.push(LayoutDetection {
                class_id,
                class_name: DOCLAYOUT_CLASSES[class_id].to_string(),
                confidence: score,
                bbox,
            });
        }
        dets.sort_by(|a, b| {
            b.confidence
                .partial_cmp(&a.confidence)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        return dets;
    }

    let channels = 4 + nc;
    let (channels_first, anchors) = match shape {
        [1, a, b] if *a == channels => (true, *b),
        [1, a, b] if *b == channels => (false, *a),
        [a, b] if *a == channels => (true, *b),
        [a, b] if *b == channels => (false, *a),
        _ => return Vec::new(),
    };
    if anchors == 0 || output.len() < channels * anchors {
        return Vec::new();
    }
    let at = |anchor: usize, ch: usize| -> f32 {
        if channels_first {
            output[ch * anchors + anchor]
        } else {
            output[anchor * channels + ch]
        }
    };

    let mut candidates: Vec<LayoutDetection> = Vec::new();
    for i in 0..anchors {
        let cx = at(i, 0);
        let cy = at(i, 1);
        let bw = at(i, 2);
        let bh = at(i, 3);
        if !cx.is_finite() || !cy.is_finite() || bw <= 0.0 || bh <= 0.0 {
            continue;
        }
        let mut best_class = 0usize;
        let mut best_score = f32::NEG_INFINITY;
        for c in 0..nc {
            let score = at(i, 4 + c);
            if score > best_score {
                best_score = score;
                best_class = c;
            }
        }
        if best_score < conf_threshold {
            continue;
        }
        let bbox = map_box_to_page(
            cx - bw * 0.5,
            cy - bh * 0.5,
            cx + bw * 0.5,
            cy + bh * 0.5,
            transform,
            media_box,
        );
        if bbox.width() < 0.5 || bbox.height() < 0.5 {
            continue;
        }
        candidates.push(LayoutDetection {
            class_id: best_class,
            class_name: DOCLAYOUT_CLASSES[best_class].to_string(),
            confidence: best_score,
            bbox,
        });
    }

    candidates.sort_by(|a, b| {
        b.confidence
            .partial_cmp(&a.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut kept: Vec<LayoutDetection> = Vec::new();
    for cand in candidates {
        let suppressed = kept.iter().any(|k| {
            k.class_id == cand.class_id && iou(&k.bbox, &cand.bbox) > iou_threshold
        });
        if !suppressed {
            kept.push(cand);
        }
    }
    kept
}

fn region_kind_for_class(class_name: &str) -> Option<RegionKind> {
    match class_name {
        "table" => Some(RegionKind::Table),
        "figure" => Some(RegionKind::Figure),
        "isolate_formula" | "formula" => Some(RegionKind::Formula),
        _ => None,
    }
}

/// Apply ONNX detections to heuristic regions: refine table/figure/formula
/// kinds by maximum overlap and order regions top-to-bottom, left-to-right.
pub fn apply_detections_to_regions(
    regions: &mut [LayoutRegion],
    detections: &[LayoutDetection],
) {
    if detections.is_empty() {
        return;
    }
    for region in regions.iter_mut() {
        let mut best: Option<(&LayoutDetection, f32)> = None;
        for det in detections {
            let overlap = iou(&region.bbox, &det.bbox);
            if overlap > 0.25 && best.map_or(true, |(_, score)| overlap > score) {
                best = Some((det, overlap));
            }
        }
        if let Some((det, _)) = best {
            if let Some(kind) = region_kind_for_class(&det.class_name) {
                region.kind = kind;
            }
        }
    }
    let mut order: Vec<usize> = (0..regions.len()).collect();
    order.sort_by(|&a, &b| {
        let ra = &regions[a];
        let rb = &regions[b];
        rb.bbox
            .y1
            .partial_cmp(&ra.bbox.y1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| {
                ra.bbox
                    .x0
                    .partial_cmp(&rb.bbox.x0)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    for (rank, idx) in order.into_iter().enumerate() {
        regions[idx].reading_order = rank as u32;
    }
}

/// Use ONNX detections when they decode to at least one box, otherwise keep
/// the heuristic layout. Returns `(regions, used_onnx)`.
pub fn detect_layout_with_fallback(
    mut heuristic: Vec<LayoutRegion>,
    output: Option<(&[f32], &[usize])>,
    transform: &LetterboxTransform,
    media_box: &PdfRect,
    conf_threshold: f32,
    iou_threshold: f32,
) -> (Vec<LayoutRegion>, bool) {
    let Some((data, shape)) = output else {
        return (heuristic, false);
    };
    let detections = decode_doclayout_yolo(
        data,
        shape,
        transform,
        media_box,
        conf_threshold,
        iou_threshold,
    );
    if detections.is_empty() {
        return (heuristic, false);
    }
    apply_detections_to_regions(&mut heuristic, &detections);
    (heuristic, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{LayoutRegion, PdfRect, RegionKind};

    fn region(kind: RegionKind, bbox: PdfRect) -> LayoutRegion {
        LayoutRegion {
            id: 1,
            kind,
            bbox,
            hard_clip_bounds: bbox,
            blocks: Vec::new(),
            column_index: 0,
            reading_order: 0,
        }
    }

    #[test]
    fn letterbox_preserves_aspect_ratio() {
        let t = letterbox_transform(1000, 500, 1024);
        assert!((t.scale - 1.024).abs() < 1e-5);
        assert!(t.pad_x.abs() < 1e-4);
        assert!((t.pad_y - 256.0).abs() < 1e-3);
    }

    #[test]
    fn preprocess_letterboxes_with_gray_padding() {
        let rgba = vec![255u8; 4 * 2 * 4];
        let tensor = preprocess_rgba_to_nchw(&rgba, 4, 2, 4);
        assert_eq!(tensor.len(), 3 * 4 * 4);
        assert!((tensor[0] - 114.0 / 255.0).abs() < 1e-4);
        let center = 1 * 4 + 1;
        assert!((tensor[center] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn decode_maps_boxes_and_applies_nms() {
        let media = PdfRect::new(0.0, 0.0, 100.0, 100.0);
        let t = letterbox_transform(100, 100, 100);
        let nc = DOCLAYOUT_CLASSES.len();
        let channels = 4 + nc;
        let anchors = 3;
        let mut out = vec![0.0f32; channels * anchors];
        let set = |out: &mut Vec<f32>, anchor: usize, ch: usize, v: f32| {
            out[ch * anchors + anchor] = v;
        };
        // table box covering the whole page
        set(&mut out, 0, 0, 50.0);
        set(&mut out, 0, 1, 50.0);
        set(&mut out, 0, 2, 100.0);
        set(&mut out, 0, 3, 100.0);
        set(&mut out, 0, 4 + 5, 0.9);
        // duplicate table box, lower confidence
        set(&mut out, 1, 0, 50.0);
        set(&mut out, 1, 1, 50.0);
        set(&mut out, 1, 2, 100.0);
        set(&mut out, 1, 3, 100.0);
        set(&mut out, 1, 4 + 5, 0.7);
        // low-confidence figure
        set(&mut out, 2, 0, 20.0);
        set(&mut out, 2, 1, 20.0);
        set(&mut out, 2, 2, 10.0);
        set(&mut out, 2, 3, 10.0);
        set(&mut out, 2, 4 + 3, 0.2);

        let dets = decode_doclayout_yolo(&out, &[1, channels, anchors], &t, &media, 0.5, 0.5);
        assert_eq!(dets.len(), 1);
        assert_eq!(dets[0].class_name, "table");
        assert!((dets[0].bbox.x0 - 0.0).abs() < 1e-3);
        assert!((dets[0].bbox.y0 - 0.0).abs() < 1e-3);
        assert!((dets[0].bbox.x1 - 100.0).abs() < 1e-3);
        assert!((dets[0].bbox.y1 - 100.0).abs() < 1e-3);
    }

    #[test]
    fn decode_supports_channels_last() {
        let media = PdfRect::new(0.0, 0.0, 100.0, 100.0);
        let t = letterbox_transform(100, 100, 100);
        let nc = DOCLAYOUT_CLASSES.len();
        let channels = 4 + nc;
        let anchors = 2;
        let mut out = vec![0.0f32; anchors * channels];
        // anchor 0: figure box at (10,10)-(50,50)
        out[0] = 30.0;
        out[1] = 30.0;
        out[2] = 40.0;
        out[3] = 40.0;
        out[4 + 3] = 0.8;
        let dets = decode_doclayout_yolo(&out, &[1, anchors, channels], &t, &media, 0.5, 0.5);
        assert_eq!(dets.len(), 1);
        assert_eq!(dets[0].class_name, "figure");
        assert!((dets[0].bbox.x0 - 10.0).abs() < 1e-3);
        assert!((dets[0].bbox.y0 - 50.0).abs() < 1e-3);
        assert!((dets[0].bbox.x1 - 50.0).abs() < 1e-3);
        assert!((dets[0].bbox.y1 - 90.0).abs() < 1e-3);
    }

    #[test]
    fn decode_rejects_bad_shape_and_empty_output() {
        let media = PdfRect::new(0.0, 0.0, 100.0, 100.0);
        let t = letterbox_transform(100, 100, 100);
        assert!(decode_doclayout_yolo(&[], &[1, 15, 2], &t, &media, 0.5, 0.5).is_empty());
        assert!(decode_doclayout_yolo(&[0.0; 6], &[1, 2, 3], &t, &media, 0.5, 0.5).is_empty());
    }

    #[test]
    fn nms_is_per_class() {
        let media = PdfRect::new(0.0, 0.0, 100.0, 100.0);
        let t = letterbox_transform(100, 100, 100);
        let nc = DOCLAYOUT_CLASSES.len();
        let channels = 4 + nc;
        let anchors = 2;
        let mut out = vec![0.0f32; channels * anchors];
        let set = |out: &mut Vec<f32>, anchor: usize, ch: usize, v: f32| {
            out[ch * anchors + anchor] = v;
        };
        for anchor in 0..2 {
            set(&mut out, anchor, 0, 50.0);
            set(&mut out, anchor, 1, 50.0);
            set(&mut out, anchor, 2, 80.0);
            set(&mut out, anchor, 3, 80.0);
        }
        set(&mut out, 0, 4 + 5, 0.9); // table
        set(&mut out, 1, 4 + 3, 0.8); // figure
        let dets = decode_doclayout_yolo(&out, &[1, channels, anchors], &t, &media, 0.5, 0.5);
        assert_eq!(dets.len(), 2);
        assert!(dets.iter().any(|d| d.class_name == "table"));
        assert!(dets.iter().any(|d| d.class_name == "figure"));
    }

    #[test]
    fn decode_yolov10_end_to_end_output() {
        let media = PdfRect::new(0.0, 0.0, 100.0, 100.0);
        let t = letterbox_transform(100, 100, 100);
        let rows = 3;
        let mut out = vec![0.0f32; rows * 6];
        // row 0: table box (10,10)-(90,90), score 0.9, class 5
        out[0..6].copy_from_slice(&[10.0, 10.0, 90.0, 90.0, 0.9, 5.0]);
        // row 1: low score
        out[6..12].copy_from_slice(&[0.0, 0.0, 50.0, 50.0, 0.1, 1.0]);
        // row 2: padded zero row
        let dets = decode_doclayout_yolo(&out, &[1, rows, 6], &t, &media, 0.25, 0.45);
        assert_eq!(dets.len(), 1);
        assert_eq!(dets[0].class_name, "table");
        assert!((dets[0].bbox.x0 - 10.0).abs() < 1e-3);
        assert!((dets[0].bbox.y1 - 90.0).abs() < 1e-3);
    }

    #[test]
    fn fallback_keeps_heuristic_without_output() {
        let media = PdfRect::new(0.0, 0.0, 100.0, 100.0);
        let t = letterbox_transform(100, 100, 100);
        let heuristic = vec![region(RegionKind::Body, media)];
        let (regions, used) =
            detect_layout_with_fallback(heuristic.clone(), None, &t, &media, 0.5, 0.5);
        assert!(!used);
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].kind, RegionKind::Body);
    }

    #[test]
    fn detections_refine_region_kind() {
        let media = PdfRect::new(0.0, 0.0, 100.0, 100.0);
        let mut regions = vec![region(RegionKind::Body, media)];
        let dets = vec![LayoutDetection {
            class_id: 5,
            class_name: "table".into(),
            confidence: 0.9,
            bbox: media,
        }];
        apply_detections_to_regions(&mut regions, &dets);
        assert_eq!(regions[0].kind, RegionKind::Table);
    }
}
