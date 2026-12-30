//! Renderizador nativo de páginas PDF em Rust puro via `hayro` com cache LRU em memória.

use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use hayro_syntax::Pdf;
use lru::LruCache;

use crate::error::{CoreError, Result};

/// Imagem rasterizada em memória (RGBA 8-bit não pré-multiplicado).
#[derive(Debug, Clone)]
pub struct RenderedPage {
    pub page_number: usize,
    pub total_pages: usize,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl RenderedPage {
    /// Codifica a página rasterizada como PNG em memória (útil para inspeção visual opt-in).
    pub fn to_png_bytes(&self) -> Result<Vec<u8>> {
        let mut buf = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut buf, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().map_err(|e| CoreError::PdfRender {
                page: self.page_number,
                message: format!("Falha ao gravar cabeçalho PNG: {e}"),
            })?;
            writer
                .write_image_data(&self.rgba)
                .map_err(|e| CoreError::PdfRender {
                    page: self.page_number,
                    message: format!("Falha ao gravar dados PNG: {e}"),
                })?;
        }
        Ok(buf)
    }
}

/// Chave do cache LRU de páginas renderizadas.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    path: PathBuf,
    page_1based: usize,
    scale_pct: u32,
}

/// Renderizador de PDF com cache LRU em memória para manter a GUI fluida.
pub struct PdfRenderer {
    cache: LruCache<CacheKey, RenderedPage>,
}

impl Default for PdfRenderer {
    fn default() -> Self {
        Self::new(24)
    }
}

impl PdfRenderer {
    pub fn new(capacity: usize) -> Self {
        let cap = NonZeroUsize::new(capacity.max(4)).unwrap();
        Self {
            cache: LruCache::new(cap),
        }
    }

    /// Renderiza uma página (1-indexed) com cache LRU.
    pub fn render_page(
        &mut self,
        path: &Path,
        page_1based: usize,
        scale: f32,
    ) -> Result<RenderedPage> {
        let clamped_scale = scale.clamp(0.25, 3.0);
        let key = CacheKey {
            path: path.to_path_buf(),
            page_1based,
            scale_pct: (clamped_scale * 100.0).round() as u32,
        };
        if let Some(hit) = self.cache.get(&key) {
            return Ok(hit.clone());
        }
        let rendered = render_pdf_page(path, page_1based, clamped_scale)?;
        self.cache.put(key, rendered.clone());
        Ok(rendered)
    }

    /// Limpa o cache de páginas renderizadas.
    pub fn clear(&mut self) {
        self.cache.clear();
    }
}

/// Renderiza diretamente uma página (1-indexed) de um PDF em buffer RGBA.
pub fn render_pdf_page(path: &Path, page_1based: usize, scale: f32) -> Result<RenderedPage> {
    let bytes = std::fs::read(path).map_err(|source| CoreError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let data = Arc::new(bytes);
    let pdf = Pdf::new(data).map_err(|e| CoreError::PdfParse {
        path: path.to_path_buf(),
        message: format!("Falha ao abrir PDF no hayro: {e:?}"),
    })?;

    let pages = pdf.pages();
    let total_pages = pages.len();
    if total_pages == 0 {
        return Err(CoreError::PdfRender {
            page: page_1based,
            message: "PDF não possui páginas.".into(),
        });
    }
    let idx = page_1based.saturating_sub(1).min(total_pages - 1);
    let page = &pages[idx];

    let render_settings = RenderSettings::default();
    let pixmap_settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let interpreter_settings = InterpreterSettings::default();
    let cache = RenderCache::new();
    let pixmap = hayro::render(
        page,
        &cache,
        &interpreter_settings,
        &render_settings,
        &pixmap_settings,
    );

    let width = pixmap.width() as u32;
    let height = pixmap.height() as u32;
    // Como bg_color é WHITE (opaco), os canais RGBA já estão prontos para exibição/PNG.
    let rgba = pixmap.data_as_u8_slice().to_vec();

    Ok(RenderedPage {
        page_number: idx + 1,
        total_pages,
        width,
        height,
        rgba,
    })
}

/// Renderiza múltiplas páginas como PNG em memória (para análise visual opt-in por IA).
pub fn render_pages_as_png(
    path: &Path,
    pages_1based: &[usize],
    scale: f32,
) -> Result<Vec<(usize, Vec<u8>)>> {
    let mut out = Vec::with_capacity(pages_1based.len());
    for &p in pages_1based {
        let rendered = render_pdf_page(path, p, scale)?;
        let png = rendered.to_png_bytes()?;
        out.push((rendered.page_number, png));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf_forensics::create_synthetic_pdf;
    use tempfile::tempdir;

    #[test]
    fn renderiza_pdf_em_rgba_e_png_via_hayro() {
        let dir = tempdir().unwrap();
        let pdf = dir.path().join("render_test.pdf");
        create_synthetic_pdf(&pdf, Some("Marsilio Ficino\nTheologia Platonica")).unwrap();

        let page = render_pdf_page(&pdf, 1, 0.5).unwrap();
        assert_eq!(page.page_number, 1);
        assert_eq!(page.total_pages, 1);
        assert!(page.width > 50);
        assert!(page.height > 50);
        assert_eq!(page.rgba.len(), (page.width * page.height * 4) as usize);

        let png_bytes = page.to_png_bytes().unwrap();
        assert!(png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));

        // Cache LRU hit
        let mut renderer = PdfRenderer::new(4);
        let p1 = renderer.render_page(&pdf, 1, 0.5).unwrap();
        let p2 = renderer.render_page(&pdf, 1, 0.5).unwrap();
        assert_eq!(p1.rgba.len(), p2.rgba.len());
    }
}
