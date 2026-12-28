//! CPU-side geometry for PdfDecomp's spatial WebGPU compositor.
//!
//! The TypeScript viewport in `packages/web-viewport` mirrors this module; the
//! native shells can reuse the same vertex layout and WGSL shader.

use bytemuck::{Pod, Zeroable};
use pdfdecomp_core::ir::{PageRenderData, PdfRect, SemanticLink};
use serde::{Deserialize, Serialize};

pub mod compositor;
pub use compositor::{CompositorInput, WgpuCompositor};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SHADER_WGSL: &str = include_str!("shader.wgsl");
pub const PAGE_GAP: f32 = 64.0;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
pub struct SolidVertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable, Serialize, Deserialize)]
pub struct TexVertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            pan_x: 0.0,
            pan_y: 0.0,
            zoom: 1.0,
        }
    }
}

impl Camera {
    pub fn display_to_screen(&self, x: f32, y: f32) -> [f32; 2] {
        [x * self.zoom + self.pan_x, y * self.zoom + self.pan_y]
    }

    pub fn screen_to_display(&self, x: f32, y: f32) -> [f32; 2] {
        [(x - self.pan_x) / self.zoom, (y - self.pan_y) / self.zoom]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PagePlacement {
    pub page_index: u32,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub media_box: PdfRect,
    pub rotation: i32,
}

pub fn page_display_size(page: &PageRenderData) -> (f32, f32) {
    let w = page.media_box.x1 - page.media_box.x0;
    let h = page.media_box.y1 - page.media_box.y0;
    let rot = ((page.rotation % 360) + 360) % 360;
    if rot == 90 || rot == 270 {
        (h, w)
    } else {
        (w, h)
    }
}

/// Convert a PDF user-space point (origin bottom-left) into display points
/// (origin top-left, y down), honoring page rotation.
pub fn pdf_to_display(page: &PageRenderData, x: f32, y: f32) -> [f32; 2] {
    let m = page.media_box;
    let w = m.x1 - m.x0;
    let h = m.y1 - m.y0;
    let px = x - m.x0;
    let py = y - m.y0;
    let rot = ((page.rotation % 360) + 360) % 360;
    match rot {
        90 => [py, px],
        180 => [w - px, py],
        270 => [h - py, w - px],
        _ => [px, h - py],
    }
}

pub fn pdf_rect_to_display(page: &PageRenderData, r: PdfRect) -> PdfRect {
    let pts = [
        pdf_to_display(page, r.x0, r.y0),
        pdf_to_display(page, r.x1, r.y0),
        pdf_to_display(page, r.x1, r.y1),
        pdf_to_display(page, r.x0, r.y1),
    ];
    PdfRect::new(
        pts.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min),
        pts.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min),
        pts.iter().map(|p| p[0]).fold(f32::NEG_INFINITY, f32::max),
        pts.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max),
    )
}

/// Lay pages out left-to-right with a fixed gap, matching the web viewport.
pub fn layout_pages(pages: &[PageRenderData], gap: f32) -> Vec<PagePlacement> {
    let mut x = 0.0f32;
    pages
        .iter()
        .map(|page| {
            let (width, height) = page_display_size(page);
            let placement = PagePlacement {
                page_index: page.page_index,
                x,
                y: 0.0,
                width,
                height,
                media_box: page.media_box,
                rotation: page.rotation,
            };
            x += width + gap;
            placement
        })
        .collect()
}

pub fn fit_page_camera(placement: &PagePlacement, viewport_w: f32, viewport_h: f32) -> Camera {
    let zoom = ((viewport_w - 96.0) / placement.width)
        .min((viewport_h - 96.0) / placement.height)
        .clamp(0.1, 6.0);
    Camera {
        zoom,
        pan_x: (viewport_w - placement.width * zoom) / 2.0 - placement.x * zoom,
        pan_y: (viewport_h - placement.height * zoom) / 2.0 - placement.y * zoom,
    }
}

pub fn push_solid_quad(out: &mut Vec<SolidVertex>, x0: f32, y0: f32, x1: f32, y1: f32, color: [f32; 4]) {
    let v = |x, y| SolidVertex { pos: [x, y], color };
    out.extend_from_slice(&[
        v(x0, y0),
        v(x1, y0),
        v(x1, y1),
        v(x0, y0),
        v(x1, y1),
        v(x0, y1),
    ]);
}

pub fn push_tex_quad(
    out: &mut Vec<TexVertex>,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    uv: [f32; 4],
    color: [f32; 4],
) {
    let [u0, v0, u1, v1] = uv;
    let v = |x, y, u, vv| TexVertex {
        pos: [x, y],
        uv: [u, vv],
        color,
    };
    out.extend_from_slice(&[
        v(x0, y0, u0, v0),
        v(x1, y0, u1, v0),
        v(x1, y1, u1, v1),
        v(x0, y0, u0, v0),
        v(x1, y1, u1, v1),
        v(x0, y1, u0, v1),
    ]);
}

pub fn push_line(out: &mut Vec<SolidVertex>, a: [f32; 2], b: [f32; 2], width: f32, color: [f32; 4]) {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-4 {
        return;
    }
    let nx = -dy / len * width * 0.5;
    let ny = dx / len * width * 0.5;
    let v = |x, y| SolidVertex { pos: [x, y], color };
    out.extend_from_slice(&[
        v(a[0] + nx, a[1] + ny),
        v(b[0] + nx, b[1] + ny),
        v(b[0] - nx, b[1] - ny),
        v(a[0] + nx, a[1] + ny),
        v(b[0] - nx, b[1] - ny),
        v(a[0] - nx, a[1] - ny),
    ]);
}

/// Sample a cubic Bezier leader line into a polyline.
pub fn bezier_leader(p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], p3: [f32; 2], steps: usize) -> Vec<[f32; 2]> {
    let steps = steps.max(1);
    (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let u = 1.0 - t;
            let x = u * u * u * p0[0] + 3.0 * u * u * t * p1[0] + 3.0 * u * t * t * p2[0] + t * t * t * p3[0];
            let y = u * u * u * p0[1] + 3.0 * u * u * t * p1[1] + 3.0 * u * t * t * p2[1] + t * t * t * p3[1];
            [x, y]
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PortalRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl PortalRect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

/// Build page shadow + page texture quads for all visible placements.
pub fn build_page_quads(
    placements: &[PagePlacement],
    camera: &Camera,
    viewport_w: f32,
    viewport_h: f32,
    dpr: f32,
    solid: &mut Vec<SolidVertex>,
    textured: &mut Vec<TexVertex>,
) {
    let white = [1.0, 1.0, 1.0, 1.0];
    let shadow = [0.0, 0.0, 0.0, 0.35];
    for p in placements {
        let a = camera.display_to_screen(p.x, p.y);
        let b = camera.display_to_screen(p.x + p.width, p.y + p.height);
        if b[0] < -40.0 || b[1] < -40.0 || a[0] > viewport_w + 40.0 || a[1] > viewport_h + 40.0 {
            continue;
        }
        let (x0, y0, x1, y1) = (a[0] * dpr, a[1] * dpr, b[0] * dpr, b[1] * dpr);
        push_solid_quad(solid, x0 + 8.0 * dpr, y0 + 10.0 * dpr, x1 + 8.0 * dpr, y1 + 10.0 * dpr, shadow);
        push_solid_quad(solid, x0, y0, x1, y1, white);
        push_tex_quad(textured, x0, y0, x1, y1, [0.0, 0.0, 1.0, 1.0], white);
    }
}

/// Build the portal frame, target-page UV crop, and Bezier leader.
pub fn build_portal_geometry(
    portal: PortalRect,
    source: [f32; 2],
    target_uv: [f32; 4],
    dpr: f32,
    solid: &mut Vec<SolidVertex>,
    textured: &mut Vec<TexVertex>,
) {
    let accent = [0.43, 0.66, 1.0, 0.95];
    let white = [1.0, 1.0, 1.0, 1.0];
    let (x0, y0, x1, y1) = (portal.x * dpr, portal.y * dpr, (portal.x + portal.w) * dpr, (portal.y + portal.h) * dpr);
    push_solid_quad(solid, x0, y0, x1, y1, [0.055, 0.067, 0.086, 0.98]);
    push_tex_quad(textured, x0 + 2.0, y0 + 2.0, x1 - 2.0, y1 - 2.0, target_uv, white);
    let bw = 1.5 * dpr;
    push_solid_quad(solid, x0, y0, x1, y0 + bw, accent);
    push_solid_quad(solid, x0, y1 - bw, x1, y1, accent);
    push_solid_quad(solid, x0, y0, x0 + bw, y1, accent);
    push_solid_quad(solid, x1 - bw, y0, x1, y1, accent);

    let sx = source[0] * dpr;
    let sy = source[1] * dpr;
    let tx = if portal.x < source[0] { x1 } else { x0 };
    let ty = y0 + (y1 - y0) * 0.35;
    let c1 = [sx + (tx - sx) * 0.45, sy];
    let c2 = [sx + (tx - sx) * 0.55, ty];
    let pts = bezier_leader([sx, sy], c1, c2, [tx, ty], 28);
    for pair in pts.windows(2) {
        push_line(solid, pair[0], pair[1], 1.6 * dpr, accent);
    }
    push_solid_quad(solid, sx - 3.0 * dpr, sy - 3.0 * dpr, sx + 3.0 * dpr, sy + 3.0 * dpr, accent);
}

/// Compute the UV crop of a target page for a semantic link's target bbox.
pub fn portal_target_uv(page: &PageRenderData, target: PdfRect, margin_pt: f32) -> [f32; 4] {
    let (w, h) = page_display_size(page);
    let r = pdf_rect_to_display(page, target);
    let u0 = ((r.x0 - margin_pt) / w).clamp(0.0, 1.0);
    let v0 = ((r.y0 - margin_pt) / h).clamp(0.0, 1.0);
    let u1 = ((r.x1 + margin_pt) / w).clamp(0.0, 1.0);
    let v1 = ((r.y1 + margin_pt) / h).clamp(0.0, 1.0);
    [u0, v0, u1, v1]
}

/// Find the semantic link whose source bbox contains a PDF-space point.
pub fn hit_test_link(links: &[SemanticLink], page_index: u32, x: f32, y: f32, pad: f32) -> Option<&SemanticLink> {
    links.iter().find(|link| {
        let r = link.source_bbox;
        r.x0 - pad <= x && x <= r.x1 + pad && r.y0 - pad <= y && y <= r.y1 + pad && link.target_page_index == page_index
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pdfdecomp_core::ir::RenderGlyph;

    fn page(index: u32, w: f32, h: f32, rotation: i32) -> PageRenderData {
        PageRenderData {
            page_index: index,
            media_box: PdfRect::new(0.0, 0.0, w, h),
            rotation,
            is_scanned_image: false,
            glyphs: Vec::<RenderGlyph>::new(),
            paths: Vec::new(),
            images: Vec::new(),
        }
    }

    #[test]
    fn layout_places_pages_left_to_right() {
        let pages = vec![page(0, 595.0, 842.0, 0), page(1, 595.0, 842.0, 0)];
        let placements = layout_pages(&pages, PAGE_GAP);
        assert_eq!(placements.len(), 2);
        assert_eq!(placements[0].x, 0.0);
        assert_eq!(placements[1].x, 595.0 + PAGE_GAP);
        assert_eq!(placements[0].width, 595.0);
    }

    #[test]
    fn rotation_swaps_display_size() {
        let p = page(0, 595.0, 842.0, 90);
        assert_eq!(page_display_size(&p), (842.0, 595.0));
        let d = pdf_to_display(&p, 0.0, 0.0);
        assert_eq!(d, [0.0, 0.0]);
        let d2 = pdf_to_display(&p, 595.0, 842.0);
        assert_eq!(d2, [842.0, 595.0]);
    }

    #[test]
    fn fit_camera_centers_page() {
        let pages = vec![page(0, 595.0, 842.0, 0)];
        let placements = layout_pages(&pages, PAGE_GAP);
        let cam = fit_page_camera(&placements[0], 1440.0, 900.0);
        let center = cam.display_to_screen(595.0 / 2.0, 842.0 / 2.0);
        assert!((center[0] - 720.0).abs() < 0.01);
        assert!((center[1] - 450.0).abs() < 0.01);
    }

    #[test]
    fn page_quads_emit_six_vertices_per_quad() {
        let pages = vec![page(0, 595.0, 842.0, 0)];
        let placements = layout_pages(&pages, PAGE_GAP);
        let cam = fit_page_camera(&placements[0], 1440.0, 900.0);
        let mut solid = Vec::new();
        let mut textured = Vec::new();
        build_page_quads(&placements, &cam, 1440.0, 900.0, 1.0, &mut solid, &mut textured);
        assert_eq!(solid.len(), 12);
        assert_eq!(textured.len(), 6);
    }

    #[test]
    fn portal_geometry_has_frame_and_leader() {
        let mut solid = Vec::new();
        let mut textured = Vec::new();
        build_portal_geometry(
            PortalRect { x: 100.0, y: 100.0, w: 360.0, h: 460.0 },
            [40.0, 200.0],
            [0.1, 0.2, 0.5, 0.6],
            1.0,
            &mut solid,
            &mut textured,
        );
        assert_eq!(textured.len(), 6);
        assert!(solid.len() > 6 * 5);
    }

    #[test]
    fn bezier_leader_endpoints_match() {
        let pts = bezier_leader([0.0, 0.0], [10.0, 0.0], [20.0, 10.0], [30.0, 10.0], 16);
        assert_eq!(pts.len(), 17);
        assert_eq!(pts[0], [0.0, 0.0]);
        assert_eq!(*pts.last().unwrap(), [30.0, 10.0]);
    }
}
