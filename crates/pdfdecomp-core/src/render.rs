use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};

use crate::error::{PdfDecompError, Result};

/// Rasterize one PDF page with hayro (pure Rust, Apache-2.0/MIT) and return PNG bytes.
pub fn render_page_png(pdf_bytes: &[u8], page_index: usize, scale: f32) -> Result<Vec<u8>> {
    let pdf = Pdf::new(pdf_bytes.to_vec())
        .map_err(|e| PdfDecompError::Render(format!("hayro open: {e:?}")))?;
    let page = pdf
        .pages()
        .get(page_index)
        .ok_or_else(|| PdfDecompError::PageNotFound(page_index as u32))?;
    let cache = RenderCache::new();
    let settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let pixmap_settings = PixmapSettings {
        x_scale: scale.max(0.1),
        y_scale: scale.max(0.1),
        bg_color: WHITE,
    };
    let rendered = render(page, &cache, &settings, &render_settings, &pixmap_settings);
    rendered
        .into_png()
        .map_err(|e| PdfDecompError::Render(format!("hayro png: {e:?}")))
}
