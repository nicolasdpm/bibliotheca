//! Visualizador PDF nativo em Rust puro (`hayro`) com renderização em thread dedicada.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;

use bibliotheca_core::pdf_render::{PdfRenderer, RenderedPage};
use egui::{ColorImage, TextureHandle, TextureOptions};

use crate::theme::Palette;

struct RenderRequest {
    path: PathBuf,
    page_1based: usize,
    scale: f32,
}

type RenderResult = Result<(PathBuf, RenderedPage), (PathBuf, String)>;

/// Estado do visualizador de páginas PDF embutido no painel Inspetor.
pub struct PdfViewerState {
    current_path: Option<PathBuf>,
    current_page: usize,
    total_pages: usize,
    zoom: f32,
    loading: bool,
    last_error: Option<String>,
    texture: Option<TextureHandle>,
    req_tx: Sender<RenderRequest>,
    res_rx: Receiver<RenderResult>,
}

impl Default for PdfViewerState {
    fn default() -> Self {
        let (req_tx, req_rx) = channel::<RenderRequest>();
        let (res_tx, res_rx) = channel::<RenderResult>();

        thread::spawn(move || {
            let mut renderer = PdfRenderer::new(24);
            while let Ok(req) = req_rx.recv() {
                let res = renderer
                    .render_page(&req.path, req.page_1based, req.scale)
                    .map(|page| (req.path.clone(), page))
                    .map_err(|e| (req.path.clone(), e.to_string()));
                if res_tx.send(res).is_err() {
                    break;
                }
            }
        });

        Self {
            current_path: None,
            current_page: 1,
            total_pages: 0,
            zoom: 1.0,
            loading: false,
            last_error: None,
            texture: None,
            req_tx,
            res_rx,
        }
    }
}

impl PdfViewerState {
    /// Abre um PDF e dispara a renderização imediata da página 1.
    pub fn open_pdf(&mut self, path: &Path) {
        self.current_path = Some(path.to_path_buf());
        self.current_page = 1;
        self.total_pages = 0;
        self.last_error = None;
        self.texture = None;
        self.request_render();
    }

    pub fn current_path(&self) -> Option<&Path> {
        self.current_path.as_deref()
    }

    pub fn current_page(&self) -> usize {
        self.current_page
    }

    fn request_render(&mut self) {
        if let Some(ref path) = self.current_path {
            self.loading = true;
            self.last_error = None;
            let _ = self.req_tx.send(RenderRequest {
                path: path.clone(),
                page_1based: self.current_page,
                scale: self.zoom.clamp(0.4, 2.5),
            });
        }
    }

    /// Drena resultados concluídos pela thread de renderização (não bloqueante).
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(res) = self.res_rx.try_recv() {
            match res {
                Ok((path, page)) => {
                    if self.current_path.as_deref() == Some(path.as_path()) {
                        self.total_pages = page.total_pages;
                        self.current_page = page.page_number;
                        self.loading = false;
                        self.last_error = None;
                        let img = ColorImage::from_rgba_unmultiplied(
                            [page.width as usize, page.height as usize],
                            &page.rgba,
                        );
                        self.texture =
                            Some(ctx.load_texture("pdf_active_page", img, TextureOptions::LINEAR));
                    }
                }
                Err((path, msg)) => {
                    if self.current_path.as_deref() == Some(path.as_path()) {
                        self.loading = false;
                        self.last_error = Some(msg);
                    }
                }
            }
        }
    }

    /// Desenha controles de paginação, zoom e a página renderizada.
    pub fn ui(&mut self, ui: &mut egui::Ui, pal: Palette) {
        if self.current_path.is_none() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "Selecione um PDF na biblioteca ou em um download concluido para visualizar.",
                    )
                    .color(pal.text_muted),
                )
                .wrap(),
            );
            return;
        }

        // Barra de controles compacta (glifos universais sem tofu)
        ui.horizontal_wrapped(|ui| {
            if ui.button("<").on_hover_text("Pagina anterior").clicked() && self.current_page > 1 {
                self.current_page -= 1;
                self.request_render();
            }
            let total_txt = if self.total_pages > 0 {
                format!("{}/{}", self.current_page, self.total_pages)
            } else {
                format!("{}", self.current_page)
            };
            ui.label(
                egui::RichText::new(total_txt)
                    .monospace()
                    .color(pal.text_primary),
            );
            if ui.button(">").on_hover_text("Proxima pagina").clicked()
                && (self.total_pages == 0 || self.current_page < self.total_pages)
            {
                self.current_page += 1;
                self.request_render();
            }

            ui.separator();

            if ui.button("-").on_hover_text("Reduzir zoom").clicked() {
                self.zoom = (self.zoom - 0.2).max(0.4);
                self.request_render();
            }
            ui.label(egui::RichText::new(format!("{:.0}%", self.zoom * 100.0)).monospace());
            if ui.button("+").on_hover_text("Aumentar zoom").clicked() {
                self.zoom = (self.zoom + 0.2).min(2.4);
                self.request_render();
            }
        });

        // Atalhos rápidos de folhas de rosto (págs. 1 a 15)
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("Folhas de rosto:")
                    .size(11.0)
                    .color(pal.text_muted),
            );
            for p in [1usize, 3, 5, 7, 9, 11, 13, 15] {
                if self.total_pages > 0 && p > self.total_pages {
                    break;
                }
                let selected = self.current_page == p;
                if ui.selectable_label(selected, format!("{p}")).clicked() {
                    self.current_page = p;
                    self.request_render();
                }
            }
        });

        ui.separator();

        if self.loading {
            ui.label(
                egui::RichText::new("Renderizando página em Rust puro (hayro)...")
                    .color(pal.text_secondary),
            );
        }
        if let Some(ref err) = self.last_error {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("Erro ao renderizar: {err}")).color(pal.status_err),
                )
                .wrap(),
            );
            return;
        }

        if let Some(ref tex) = self.texture {
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let avail = ui.available_width().max(120.0);
                    let size = tex.size_vec2();
                    let display_w = (avail - 12.0).max(80.0).min(size.x * self.zoom.max(0.7));
                    let aspect = if size.x > 0.0 { size.y / size.x } else { 1.414 };
                    ui.image((tex.id(), egui::vec2(display_w, display_w * aspect)));
                });
        }
    }
}
