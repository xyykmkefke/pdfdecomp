use std::sync::Arc;

use hayro::hayro_interpret::font::{FontData, FontQuery};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};

use crate::error::{PdfDecompError, Result};
use crate::font::{FALLBACK_SANS_BYTES, FALLBACK_SERIF_BYTES};

fn interpreter_settings() -> InterpreterSettings {
    let sans: FontData = Arc::new(FALLBACK_SANS_BYTES);
    let serif: FontData = Arc::new(FALLBACK_SERIF_BYTES);
    InterpreterSettings {
        font_resolver: Arc::new(move |query| match query {
            FontQuery::Standard(standard) => Some(standard.get_font_data()),
            FontQuery::Fallback(fallback) => Some((
                if fallback.is_serif {
                    serif.clone()
                } else {
                    sans.clone()
                },
                0,
            )),
        }),
        ..InterpreterSettings::default()
    }
}

/// Reusable hayro renderer: parses the PDF once and reuses the parsed document
/// across page renders. Useful for multi-page thumbnails and repeated renders.
pub struct PageRenderer {
    pdf: Pdf,
    settings: InterpreterSettings,
}

impl PageRenderer {
    pub fn new(pdf_bytes: &[u8]) -> Result<Self> {
        let pdf = Pdf::new(pdf_bytes.to_vec())
            .map_err(|e| PdfDecompError::Render(format!("hayro open: {e:?}")))?;
        Ok(Self {
            pdf,
            settings: interpreter_settings(),
        })
    }

    pub fn render_page_png(&self, page_index: usize, scale: f32) -> Result<Vec<u8>> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(PdfDecompError::Render(format!(
                "scale must be a positive finite number, got {scale}"
            )));
        }
        let page = self
            .pdf
            .pages()
            .get(page_index)
            .ok_or_else(|| PdfDecompError::PageNotFound(page_index as u32))?;
        let render_settings = RenderSettings::default();
        let pixmap_settings = PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        };
        let cache = RenderCache::new();
        let rendered = render(
            page,
            &cache,
            &self.settings,
            &render_settings,
            &pixmap_settings,
        );
        rendered
            .into_png()
            .map_err(|e| PdfDecompError::Render(format!("hayro png: {e:?}")))
    }
}

/// Rasterize one PDF page with hayro (pure Rust, Apache-2.0/MIT) and return PNG bytes.
pub fn render_page_png(pdf_bytes: &[u8], page_index: usize, scale: f32) -> Result<Vec<u8>> {
    PageRenderer::new(pdf_bytes)?.render_page_png(page_index, scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_rejects_invalid_scale_and_pdf() {
        assert!(render_page_png(b"not a pdf", 0, 1.0).is_err());
        let bytes = std::fs::read("tests/fixtures/paper_01.pdf").unwrap_or_default();
        if !bytes.is_empty() {
            assert!(render_page_png(&bytes, 0, 0.0).is_err());
            assert!(render_page_png(&bytes, 0, f32::NAN).is_err());
            assert!(render_page_png(&bytes, 99, 1.0).is_err());
        }
    }
}
