//! Páginas: Buscar, Espacio (analizador), Enviar/Recibir y Ajustes.

use std::path::PathBuf;

use egui::{vec2, Color32, RichText, Ui};

use crate::app::{AnTab, App, Dialog, Method, PromptKind};
use crate::fsops::{self, Entry};
use crate::platform;
use crate::search;
use crate::util::{self, Kind};
use crate::widgets::{self as w, Theme};

fn page_title(ui: &mut Ui, th: &Theme, title: &str) {
    egui::Panel::top(egui::Id::new(("title", title)))
        .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin { left: 16, right: 12, top: 12, bottom: 6 }))
        .show(ui, |ui| {
            w::soft_header_bg(ui.painter(), ui.max_rect().expand2(vec2(16.0, 12.0)), th);
            ui.label(RichText::new(title).size(22.0).strong());
        });
}

impl App {
    fn t(&self) -> Theme {
        self.th.clone()
    }

    // =============================================================== BUSCAR
    pub fn search_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let th = self.t();
        page_title(ui, &th, "Buscar");
        if !self.search.sel.is_empty() {
            egui::Panel::bottom("search_sel")
                .frame(egui::Frame::new().fill(th.card()).inner_margin(egui::Margin::symmetric(4, 4)))
                .show(ui, |ui| self.selection_bar(ui, &ctx, false));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin::symmetric(12, 0)))
            .show(ui, |ui| {
                // Caja de búsqueda: en Android abre el teclado del sistema en un diálogo.
                let shown = if self.search.q.text.is_empty() { "Nombre: hola, *.pdf, foto?2024…".to_string() } else { self.search.q.text.clone() };
                #[cfg(target_os = "android")]
                {
                    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, egui::CornerRadius::same(24), th.card());
                    ui.painter().text(rect.left_center() + vec2(18.0, 0.0), egui::Align2::LEFT_CENTER, "🔍", egui::FontId::proportional(17.0), th.weak());
                    let col = if self.search.q.text.is_empty() { th.weak() } else { th.text() };
                    ui.painter().text(rect.left_center() + vec2(46.0, 0.0), egui::Align2::LEFT_CENTER, w::elide(ui, &shown, &egui::FontId::proportional(15.5), rect.width() - 64.0), egui::FontId::proportional(15.5), col);
                    if resp.clicked() {
                        let t = self.search.q.text.clone();
                        self.ask(PromptKind::SearchText, "Buscar archivos", &t, "hola · *.pdf · .mp4 · foto?2024*", false);
                    }
                }
                #[cfg(not(target_os = "android"))]
                {
                    let _ = shown;
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut self.search.q.text)
                            .hint_text("Nombre: hola, *.pdf, foto?2024…")
                            .desired_width(f32::INFINITY)
                            .min_size(vec2(0.0, 40.0)),
                    );
                    if r.changed() {
                        self.run_search();
                    }
                }
                ui.add_space(6.0);
                let mut rerun = false;
                egui::ScrollArea::horizontal().id_salt("kinds").show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if w::pill(ui, "Todo", self.search.q.kind.is_none(), &th).clicked() {
                            self.search.q.kind = None;
                            rerun = true;
                        }
                        for k in [Kind::Image, Kind::Video, Kind::Audio, Kind::Document, Kind::Pdf, Kind::Archive, Kind::Apk] {
                            if w::pill(ui, k.label(), self.search.q.kind == Some(k), &th).clicked() {
                                self.search.q.kind = if self.search.q.kind == Some(k) { None } else { Some(k) };
                                rerun = true;
                            }
                        }
                    });
                });
                ui.horizontal_wrapped(|ui| {
                    let ext_label = if self.search.q.exts.is_empty() { "Extensiones: cualquiera".to_string() } else { format!("Extensiones: {}", self.search.q.exts) };
                    if w::pill(ui, &ext_label, !self.search.q.exts.is_empty(), &th).clicked() {
                        let e = self.search.q.exts.clone();
                        self.ask(PromptKind::SearchExts, "Extensiones", &e, "pdf, docx, jpg", false);
                    }
                    let scope = if self.search.scope_current { format!("En: {}", self.tabs[self.cur].title()) } else { "En: todo el almacenamiento".into() };
                    if w::pill(ui, &scope, self.search.scope_current, &th).clicked() {
                        self.search.scope_current = !self.search.scope_current;
                        rerun = true;
                    }
                    if w::pill(ui, "Incluir carpetas", self.search.q.include_dirs, &th).clicked() {
                        self.search.q.include_dirs = !self.search.q.include_dirs;
                        rerun = true;
                    }
                    if w::pill(ui, "Ocultos", self.search.q.include_hidden, &th).clicked() {
                        self.search.q.include_hidden = !self.search.q.include_hidden;
                        rerun = true;
                    }
                });
                if rerun {
                    self.run_search();
                }
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let label = match (&self.index, self.index_dirty) {
                        (Some(i), false) => search::index_age_label(i),
                        (Some(_), true) => "El índice está desactualizado; se rehace al buscar".into(),
                        (None, _) => "La primera búsqueda recorre todo el almacenamiento (unos segundos)".into(),
                    };
                    // Con ancho fijo el texto baja de renglón en vez de quedar debajo del botón.
                    let lw = ui.available_width() - 112.0;
                    ui.allocate_ui_with_layout(vec2(lw, 20.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.label(RichText::new(label).size(12.0).color(th.weak()));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add(egui::Button::new(RichText::new("⟳ Reindexar").size(13.0)).frame(false)).clicked() {
                            self.index_dirty = true;
                            self.search.run_after_index = self.search.ran;
                            self.build_index();
                        }
                    });
                });
                ui.separator();
                if self.search.rx.is_some() || self.search.direct_rx.is_some() {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| {
                        w::spinner(ui);
                        ui.label(RichText::new(if self.search.rx.is_some() { "Indexando…" } else { "Buscando…" }).color(th.weak()));
                    });
                    return;
                }
                if !self.search.ran {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("Escribe un nombre o elige un tipo.").color(th.weak()));
                        ui.label(RichText::new("«hola» encuentra todo lo que tenga hola en el nombre;\n«*.pdf» o «.pdf» encuentra todos los PDF.").size(13.0).color(th.weak()));
                    });
                    return;
                }
                let n = self.search.results.len();
                let more = if self.search.total > n { format!(" (se muestran {n})") } else { String::new() };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} resultado{}{more} · {:.0} ms", self.search.total, if self.search.total == 1 { "" } else { "s" }, self.search.took_ms)).size(13.0).color(th.weak()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if w::icon_button(ui, self.s.view.glyph(), &th).on_hover_text("Vista").clicked() {
                            self.dialog = Some(Dialog::View);
                        }
                    });
                });
                let roots = self.roots.clone();
                let sub_fn = |e: &Entry| -> Option<String> {
                    let parent = e.path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    let parent = shorten_root(&parent, &roots);
                    Some(if e.is_dir { parent } else { format!("{} · {}", util::human_size(e.size), parent) })
                };
                let params = crate::ui_files::ListParams {
                    list: &self.search.results,
                    sel: &self.search.sel,
                    salt: egui::Id::new(("results", self.search.q.text.clone())),
                    since: self.search.at,
                    scroll_top: false,
                    footer: None,
                    sub: &sub_fn,
                    press: self.press.as_ref().map(|p| (p.0.as_path(), p.1)),
                };
                let th2 = th.clone();
                let act = crate::ui_files::render_entries(ui, &mut self.thumbs, &self.s, &th2, params);
                if let Some((i, r)) = act {
                    let e = self.search.results[i].clone();
                    if r.toggle {
                        if !self.search.sel.remove(&e.path) {
                            self.search.sel.insert(e.path.clone());
                        }
                    } else if r.menu {
                        self.dialog = Some(Dialog::ItemMenu(e.path.clone()));
                    } else if e.is_dir {
                        self.press_open(&ctx, e.path.clone());
                    } else {
                        platform::open_file(&e.path, false);
                    }
                }
            });
    }

    // =============================================================== ESPACIO
    pub fn analyze_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let th = self.t();
        page_title(ui, &th, "Espacio");
        if !self.an.sel.is_empty() {
            egui::Panel::bottom("an_sel")
                .frame(egui::Frame::new().fill(th.card()).inner_margin(egui::Margin::symmetric(12, 8)))
                .show(ui, |ui| {
                    // Con «Seleccionar copias» son miles de archivos: no se consulta el disco en cada cuadro.
                    let sel = &self.an.sel;
                    let bytes: u64 = w::memo(ui.ctx(), "an_sel", sel, || {
                        sel.iter().filter_map(|p| std::fs::metadata(p).ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
                    });
                    let n = sel.len();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("{n} seleccionado{} · {}", if n == 1 { "" } else { "s" }, util::human_size(bytes))).strong());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if w::icon_button(ui, "✖", &th).clicked() {
                                self.an.sel.clear();
                            }
                            let red = th.danger();
                            if w::primary(ui, "🗑 Eliminar", false, &red).clicked() {
                                self.dialog = Some(Dialog::ConfirmDelete(self.an.sel.iter().cloned().collect()));
                            }
                        });
                    });
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin::symmetric(12, 0)))
            .show(ui, |ui| {
                // Uso de cada unidad.
                for (label, p) in self.roots.clone().iter().filter(|r| r.1.as_os_str() != "/") {
                    if let Some((total, free)) = fsops::disk_space(p) {
                        let used = total.saturating_sub(free);
                        w::card(ui, &th, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(label).strong());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(format!("{} de {}", util::human_size(used), util::human_size(total))).color(th.weak()).size(13.5));
                                });
                            });
                            let frac = if total > 0 { used as f32 / total as f32 } else { 0.0 };
                            let col = if frac > 0.9 { Color32::from_rgb(0xE5, 0x39, 0x35) } else { th.accent };
                            w::ratio_bar(ui, frac, col, &th, 10.0);
                            ui.label(RichText::new(format!("{} libres", util::human_size(free))).size(13.0).color(th.weak()));
                        });
                        ui.add_space(6.0);
                    }
                }
                let running = self.an.rx.is_some();
                let Some(a) = self.an.analysis.clone() else {
                    ui.add_space(8.0);
                    if running {
                        ui.vertical_centered(|ui| {
                            w::spinner(ui);
                            ui.label(RichText::new("Analizando… (mira el progreso abajo)").color(th.weak()));
                        });
                    } else {
                        ui.label(RichText::new("Recorre tu almacenamiento para ver qué carpetas y archivos ocupan más espacio, y encontrar duplicados.").color(th.weak()));
                        ui.add_space(6.0);
                        if w::primary(ui, "Analizar almacenamiento", true, &th).clicked() {
                            self.run_analysis();
                        }
                    }
                    return;
                };
                let tabs = [AnTab::Folders, AnTab::Largest, AnTab::Duplicates, AnTab::Types];
                let cur = tabs.iter().position(|t| *t == self.an.tab).unwrap_or(0);
                if let Some(i) = w::segmented(ui, "an_tabs", &["Carpetas", "Grandes", "Duplicados", "Tipos"], cur, &th) {
                    self.an.tab = tabs[i];
                    self.an.sel.clear();
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("{} en {} archivos", util::human_size(a.total_bytes), a.total_files)).size(12.5).color(th.weak()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !running && ui.add(egui::Button::new(RichText::new("⟳ Volver a analizar").size(13.0)).frame(false)).clicked() {
                            self.index_dirty = true;
                            self.run_analysis();
                        }
                    });
                });
                match self.an.tab {
                    AnTab::Types => self.an_types(ui, &a, &th),
                    AnTab::Folders => self.an_folders(ui, &ctx, &a, &th),
                    AnTab::Largest => self.an_largest(ui, &a, &th),
                    AnTab::Duplicates => self.an_dups(ui, &th),
                }
            });
    }

    fn an_types(&mut self, ui: &mut Ui, a: &crate::analyze::Analysis, th: &Theme) {
        let max = a.by_kind.first().map(|x| x.1).unwrap_or(1).max(1);
        egui::ScrollArea::vertical().id_salt("types").show(ui, |ui| {
            for (k, b, f) in &a.by_kind {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(36.0, 36.0), egui::Sense::hover());
                    let ext = match k {
                        Kind::Image => "jpg",
                        Kind::Video => "mp4",
                        Kind::Audio => "mp3",
                        Kind::Pdf => "pdf",
                        Kind::Archive => "zip",
                        Kind::Apk => "apk",
                        Kind::Code => "txt",
                        Kind::Document => "doc",
                        _ => "",
                    };
                    w::paint_icon(ui, r, *k, ext, th);
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(k.label()).strong());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.label(RichText::new(format!("{} · {} archivos", util::human_size(*b), f)).size(13.0).color(th.weak()));
                            });
                        });
                        w::ratio_bar(ui, *b as f32 / max as f32, k.color(), th, 8.0);
                    });
                });
                ui.add_space(8.0);
            }
            let total: u64 = a.by_kind.iter().map(|x| x.1).sum::<u64>().max(1);
            // Barra apilada con todo el reparto.
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), egui::Sense::hover());
            let mut x = rect.min.x;
            for (k, b, _) in &a.by_kind {
                let wdt = rect.width() * (*b as f32 / total as f32);
                ui.painter().rect_filled(egui::Rect::from_min_size(egui::pos2(x, rect.min.y), vec2(wdt, rect.height())), egui::CornerRadius::ZERO, k.color());
                x += wdt;
            }
        });
    }

    fn an_folders(&mut self, ui: &mut Ui, ctx: &egui::Context, a: &crate::analyze::Analysis, th: &Theme) {
        let cwd = self.an.cwd.clone().unwrap_or_else(|| a.index.roots.first().cloned().unwrap_or_default());
        let at_root = a.index.roots.contains(&cwd);
        ui.horizontal(|ui| {
            if !at_root && w::icon_button(ui, "⬅", th).clicked() {
                self.an.cwd = cwd.parent().map(|p| p.to_path_buf());
            }
            let label = shorten_root(&cwd.to_string_lossy(), &self.roots);
            let label = w::elide(ui, &label, &egui::FontId::proportional(15.5), ui.available_width() - 90.0);
            ui.label(RichText::new(label).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(util::human_size(a.size_of(&cwd))).color(th.weak()));
            });
        });
        // `children` recorre todo el índice: se guarda en vez de repetirlo en cada cuadro.
        let key = (cwd.clone(), a as *const _ as usize, self.an.deleted.len());
        if self.an.kids.as_ref().is_none_or(|k| k.0 != key) {
            let v = a.children(&cwd).into_iter().filter(|k| !self.an.deleted.contains(&k.0)).collect();
            self.an.kids = Some((key, std::sync::Arc::new(v)));
        }
        let kids = self.an.kids.as_ref().map(|k| k.1.clone()).unwrap_or_default();
        let max = kids.first().map(|k| k.2).unwrap_or(1).max(1);
        let total = a.size_of(&cwd).max(1);
        let mut go: Option<PathBuf> = None;
        let mut open_files: Option<PathBuf> = None;
        egui::ScrollArea::vertical().id_salt(("anf", cwd.clone())).auto_shrink([false, false]).show_rows(ui, 64.0, kids.len(), |ui, range| {
            for i in range {
                let (p, is_dir, bytes, files) = &kids[i];
                let selected = self.an.sel.contains(p);
                let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 64.0), egui::Sense::click());
                if selected {
                    ui.painter().rect_filled(rect.shrink(1.0), egui::CornerRadius::same(10), th.soft_accent());
                }
                let name = util::file_name(p);
                let ext = util::ext_of(&name);
                let kind = if *is_dir { Kind::Folder } else { Kind::of_ext(&ext) };
                w::paint_icon(ui, egui::Rect::from_min_size(rect.min + vec2(8.0, 10.0), vec2(34.0, 34.0)), kind, &ext, th);
                let tx = rect.min.x + 54.0;
                let tw = rect.width() - 54.0 - 8.0;
                let font = egui::FontId::proportional(15.0);
                let n = w::elide(ui, &name, &font, tw - 90.0);
                ui.painter().text(egui::pos2(tx, rect.min.y + 16.0), egui::Align2::LEFT_CENTER, n, font, th.text());
                let pct = *bytes as f64 / total as f64 * 100.0;
                ui.painter().text(egui::pos2(rect.max.x - 8.0, rect.min.y + 16.0), egui::Align2::RIGHT_CENTER, util::human_size(*bytes), egui::FontId::proportional(14.0), th.text());
                let bar = egui::Rect::from_min_size(egui::pos2(tx, rect.min.y + 32.0), vec2(tw, 7.0));
                ui.painter().rect_filled(bar, egui::CornerRadius::same(3), th.line());
                let mut f = bar;
                f.set_width(bar.width() * (*bytes as f32 / max as f32));
                ui.painter().rect_filled(f, egui::CornerRadius::same(3), kind.color());
                let sub = if *is_dir { format!("{pct:.1}% · {files} archivos") } else { format!("{pct:.1}%") };
                ui.painter().text(egui::pos2(tx, rect.min.y + 52.0), egui::Align2::LEFT_CENTER, sub, egui::FontId::proportional(12.0), th.weak());
                let (long, used) = w::long_press(ui, &resp);
                if long || resp.secondary_clicked() {
                    if !self.an.sel.remove(p) {
                        self.an.sel.insert(p.clone());
                    }
                } else if resp.clicked() && !used {
                    if !self.an.sel.is_empty() {
                        if !self.an.sel.remove(p) {
                            self.an.sel.insert(p.clone());
                        }
                    } else if *is_dir {
                        go = Some(p.clone());
                    } else {
                        open_files = Some(p.clone());
                    }
                }
            }
        });
        if let Some(p) = go {
            self.an.cwd = Some(p);
        }
        if let Some(p) = open_files {
            // Abre la carpeta del archivo en Archivos.
            if let Some(parent) = p.parent() {
                self.navigate(ctx, parent.to_path_buf());
                self.tabs[self.cur].sel.insert(p);
            }
        }
    }

    fn check_row(&mut self, ui: &mut Ui, p: &PathBuf, sub: &str, th: &Theme) {
        let selected = self.an.sel.contains(p);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 56.0), egui::Sense::click());
        if !ui.is_rect_visible(rect) {
            return;
        }
        if selected {
            ui.painter().rect_filled(rect.shrink(1.0), egui::CornerRadius::same(10), th.soft_accent());
        }
        let c = egui::pos2(rect.min.x + 20.0, rect.center().y);
        ui.painter().circle_stroke(c, 10.0, egui::Stroke::new(1.6, if selected { th.accent } else { th.weak() }));
        if selected {
            ui.painter().circle_filled(c, 10.0, th.accent);
            ui.painter().text(c, egui::Align2::CENTER_CENTER, "✔", egui::FontId::proportional(11.0), Color32::WHITE);
        }
        let name = util::file_name(p);
        let ext = util::ext_of(&name);
        w::paint_icon(ui, egui::Rect::from_min_size(rect.min + vec2(40.0, 11.0), vec2(32.0, 32.0)), Kind::of_ext(&ext), &ext, th);
        let tx = rect.min.x + 82.0;
        let tw = rect.max.x - tx - 8.0;
        let font = egui::FontId::proportional(15.0);
        let n = w::elide(ui, &name, &font, tw);
        ui.painter().text(egui::pos2(tx, rect.min.y + 18.0), egui::Align2::LEFT_CENTER, n, font, th.text());
        let sf = egui::FontId::proportional(12.5);
        let s = w::elide(ui, sub, &sf, tw);
        ui.painter().text(egui::pos2(tx, rect.min.y + 39.0), egui::Align2::LEFT_CENTER, s, sf, th.weak());
        let (long, used) = w::long_press(ui, &resp);
        if resp.clicked() && !used {
            if !self.an.sel.remove(p) {
                self.an.sel.insert(p.clone());
            }
        }
        if long || resp.secondary_clicked() {
            platform::open_file(p, false);
        }
    }

    fn an_largest(&mut self, ui: &mut Ui, a: &crate::analyze::Analysis, th: &Theme) {
        ui.label(RichText::new("Toca para seleccionar; mantén presionado para abrir.").size(12.5).color(th.weak()));
        let list: Vec<usize> = a.largest.iter().copied().filter(|&i| !self.an.deleted.contains(&PathBuf::from(&*a.index.recs[i].path))).collect();
        egui::ScrollArea::vertical().id_salt("largest").auto_shrink([false, false]).show_rows(ui, 56.0, list.len(), |ui, range| {
            for i in range {
                let r = &a.index.recs[list[i]];
                let p = PathBuf::from(&*r.path);
                let parent = shorten_root(&p.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default(), &self.roots);
                let sub = format!("{} · {}", util::human_size(r.size), parent);
                self.check_row(ui, &p, &sub, th);
            }
        });
    }

    fn an_dups(&mut self, ui: &mut Ui, th: &Theme) {
        let running = self.an.dup_rx.is_some();
        match self.an.dups.clone() {
            None => {
                ui.label(RichText::new("Compara el contenido real de los archivos (no sólo el nombre). Primero agrupa por tamaño, luego por huella rápida y al final verifica todo el archivo con BLAKE3.").color(th.weak()));
                ui.horizontal_wrapped(|ui| {
                    ui.label("Ignorar menores a:");
                    for (l, v) in [("0 B", 1u64), ("100 KB", 100 << 10), ("1 MB", 1 << 20), ("10 MB", 10 << 20)] {
                        if w::pill(ui, l, self.an.dup_min == v, th).clicked() {
                            self.an.dup_min = v;
                        }
                    }
                });
                ui.add_space(6.0);
                if running {
                    ui.horizontal(|ui| {
                        w::spinner(ui);
                        ui.label("Buscando duplicados…");
                    });
                } else if w::primary(ui, "Buscar duplicados", true, th).clicked() {
                    self.find_dups();
                }
            }
            Some(groups) => {
                // Sólo se rehace la lista cuando se borró algo (antes se copiaba entera en cada cuadro).
                let deleted = &self.an.deleted;
                if self.an.dups_view.as_ref().is_none_or(|v| v.0 != deleted.len()) {
                    let v = groups.iter().cloned().map(|mut g| {
                        g.paths.retain(|p| !deleted.contains(p));
                        g
                    });
                    self.an.dups_view = Some((deleted.len(), std::sync::Arc::new(v.filter(|g| g.paths.len() > 1).collect())));
                }
                let groups = self.an.dups_view.as_ref().map(|v| v.1.clone()).unwrap_or_default();
                let wasted: u64 = groups.iter().map(|g| g.wasted()).sum();
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{} grupos · {} recuperables", groups.len(), util::human_size(wasted))).strong());
                });
                ui.horizontal(|ui| {
                    if w::secondary(ui, "Seleccionar copias (deja 1 de cada)", false, th).clicked() {
                        self.an.sel.clear();
                        for g in groups.iter() {
                            for p in g.paths.iter().skip(1) {
                                self.an.sel.insert(p.clone());
                            }
                        }
                    }
                    if !running && w::icon_button(ui, "⟳", th).clicked() {
                        self.an.dups = None;
                    }
                });
                egui::ScrollArea::vertical().id_salt("dups").auto_shrink([false, false]).show(ui, |ui| {
                    for g in groups.iter().take(500) {
                        ui.add_space(6.0);
                        ui.label(RichText::new(format!("{} copias · {} cada una", g.paths.len(), util::human_size(g.size))).size(13.0).color(th.weak()));
                        for p in &g.paths {
                            let parent = shorten_root(&p.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default(), &self.roots);
                            self.check_row(ui, p, &parent, th);
                        }
                    }
                });
            }
        }
    }

    // =============================================================== TRANSFERIR
    pub fn transfer_page(&mut self, ui: &mut Ui) {
        let th = self.t();
        page_title(ui, &th, "Enviar y recibir");
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin::symmetric(12, 0)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("transfer").auto_shrink([false, false]).show(ui, |ui| {
                    self.send_card(ui, &th);
                    ui.add_space(10.0);
                    self.receive_card(ui, &th);
                    ui.add_space(10.0);
                    let log = self.transfer.log.lock().clone();
                    if !log.is_empty() {
                        w::section_title(ui, "Actividad", &th);
                        for l in log.iter().rev().take(6) {
                            ui.label(RichText::new(l).size(12.5).color(th.weak()));
                        }
                    }
                    ui.add_space(20.0);
                });
            });
    }

    fn send_card(&mut self, ui: &mut Ui, th: &Theme) {
        w::card(ui, th, |ui| {
            ui.label(RichText::new("📤 Enviar").size(18.0).strong());
            if self.tx.outbox.is_empty() {
                ui.label(RichText::new("Selecciona archivos o carpetas en Archivos (mantén presionado) y toca «Enviar».").color(th.weak()));
                ui.add_space(4.0);
                if w::secondary(ui, "Ir a Archivos", true, th).clicked() {
                    self.page = crate::app::Page::Files;
                }
                return;
            }
            let n = self.tx.outbox.len();
            let size = match self.tx.outbox_size {
                Some((b, f)) => format!("{} · {} archivo{}", util::human_size(b), f, if f == 1 { "" } else { "s" }),
                None => "calculando…".into(),
            };
            let first = util::file_name(&self.tx.outbox[0]);
            let what = if n == 1 { first } else { format!("{first} y {} más", n - 1) };
            ui.horizontal(|ui| {
                let l = w::elide(ui, &format!("{what}  ({size})"), &egui::FontId::proportional(14.5), ui.available_width() - 52.0);
                ui.label(RichText::new(l).size(14.5));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if w::icon_button(ui, "✖", th).clicked() {
                        self.tx.outbox.clear();
                        self.transfer.stop_discovery();
                    }
                });
            });
            if self.tx.outbox.is_empty() {
                return;
            }
            ui.add_space(4.0);
            let methods = [Method::Lan, Method::Bluetooth, Method::Internet];
            let cur = methods.iter().position(|m| *m == self.tx.method).unwrap_or(0);
            if let Some(i) = w::segmented(ui, "tx_method", &["📶 Red local", "🔵 Bluetooth", "🌐 Internet"], cur, th) {
                let m = methods[i];
                self.tx.method = m;
                if m == Method::Lan {
                    self.transfer.start_discovery();
                } else {
                    self.transfer.stop_discovery();
                }
                if m == Method::Bluetooth {
                    platform::bt_prepare();
                }
            }
            ui.add_space(6.0);
            match self.tx.method {
                Method::Lan => {
                    if !self.transfer.discovering() {
                        self.transfer.start_discovery();
                    }
                    ui.label(RichText::new("Dispositivos con MiauFiles en «Recibir» dentro de tu misma red Wi‑Fi (o punto de acceso). Es lo más rápido.").size(13.0).color(th.weak()));
                    let peers = self.transfer.peers.lock().clone();
                    if peers.is_empty() {
                        ui.horizontal(|ui| {
                            w::spinner(ui);
                            ui.label(RichText::new("Buscando…").color(th.weak()));
                        });
                    }
                    for p in peers {
                        if w::secondary(ui, &format!("📱 {}   ({})", p.name, p.addr.ip()), true, th).clicked() {
                            let paths = self.tx.outbox.clone();
                            self.transfer.send_lan(p.addr, &p.name, paths);
                        }
                        ui.add_space(4.0);
                    }
                    ui.horizontal(|ui| {
                        if ui.add(egui::Button::new(RichText::new("⟳ Buscar de nuevo").size(14.0)).frame(false)).clicked() {
                            self.transfer.scan_lan();
                            self.toast("Buscando equipos en tu red…");
                        }
                        if ui.add(egui::Button::new(RichText::new("Escribir la IP a mano…").size(14.0)).frame(false)).clicked() {
                            self.ask(PromptKind::ManualIp, "IP del otro dispositivo", "", "192.168.1.20:47800", false);
                        }
                    });
                    ui.label(RichText::new("¿No aparece tu PC? Ambos deben estar en el mismo router (Wi‑Fi o cable, da igual) y el cortafuegos de la PC debe permitir 47800/tcp: el Receptor tiene un botón para eso.").size(12.0).color(th.weak()));
                }
                Method::Bluetooth => {
                    if !platform::bt_available() {
                        ui.label(RichText::new("Bluetooth sólo funciona en el teléfono.").color(th.weak()));
                        return;
                    }
                    ui.label(RichText::new("Para teléfonos sin Wi‑Fi en común. Es lento (unos cientos de KB/s): úsalo para archivos pequeños. El otro teléfono debe tener MiauFiles con «Recibir por Bluetooth» activado y estar vinculado.").size(13.0).color(th.weak()));
                    // Preguntar al sistema en cada cuadro es caro: basta cada 2 segundos.
                    let tick = (ui.input(|i| i.time) / 2.0) as u64;
                    if !w::memo(ui.ctx(), "bt_on", tick, platform::bt_enabled) {
                        ui.ctx().request_repaint_after(std::time::Duration::from_secs(2));
                        if w::primary(ui, "Activar Bluetooth", true, th).clicked() {
                            platform::bt_prepare();
                        }
                        return;
                    }
                    let paired = w::memo(ui.ctx(), "bt_paired", tick, platform::bt_paired);
                    if paired.is_empty() {
                        ui.label(RichText::new("No hay dispositivos vinculados.").color(th.weak()));
                    }
                    for (name, mac) in paired {
                        if w::secondary(ui, &format!("🔵 {name}"), true, th).clicked() {
                            let paths = self.tx.outbox.clone();
                            self.transfer.send_bt(mac, &name, paths);
                        }
                        ui.add_space(4.0);
                    }
                    if ui.add(egui::Button::new(RichText::new("Vincular un dispositivo nuevo…").size(14.0)).frame(false)).clicked() {
                        platform::bt_open_settings();
                    }
                }
                Method::Internet => {
                    ui.label(RichText::new("P2P directo por internet (QUIC, cifrado de punta a punta). Si los dos están detrás de NAT estrictos, pasa por un relevo y baja un poco la velocidad. Pide al otro dispositivo su código de «Recibir por internet».").size(13.0).color(th.weak()));
                    ui.add_space(4.0);
                    let peers = self.transfer.p2p_peers.lock().clone();
                    if !peers.is_empty() {
                        w::section_title(ui, "Dispositivos guardados", th);
                        let mut send_to: Option<String> = None;
                        let mut forget: Option<String> = None;
                        let mut rename: Option<(String, String)> = None;
                        for p in &peers {
                            let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), egui::Sense::click());
                            let pr = ui.painter();
                            if resp.is_pointer_button_down_on() {
                                w::grad_rect(pr, rect, th.rs(0.8), th.soft_accent(), th.soft_accent2(), 0.0);
                            } else {
                                pr.rect_filled(rect, th.rs(0.8), th.bg());
                            }
                            let ic = egui::Rect::from_center_size(egui::pos2(rect.min.x + 28.0, rect.center().y), vec2(38.0, 38.0));
                            w::theme_grad(pr, ic, egui::CornerRadius::same(12), th, 45.0);
                            let initial: String = p.name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                            pr.text(ic.center(), egui::Align2::CENTER_CENTER, initial, egui::FontId::proportional(18.0), Color32::WHITE);
                            let tx = rect.min.x + 56.0;
                            let font = egui::FontId::proportional(15.5);
                            let name = w::elide(ui, &p.name, &font, rect.width() - 150.0);
                            pr.text(egui::pos2(tx, rect.min.y + 20.0), egui::Align2::LEFT_CENTER, name, font, th.text());
                            let ago = crate::search::now_secs() - p.last;
                            let when = if ago < 3600 { "hace un rato".to_string() } else if ago < 86400 { format!("hace {} h", ago / 3600) } else if ago < 172800 { "ayer".to_string() } else { format!("hace {} días", ago / 86400) };
                            pr.text(egui::pos2(tx, rect.min.y + 40.0), egui::Align2::LEFT_CENTER, format!("{} envío{} · {when}", p.sends, if p.sends == 1 { "" } else { "s" }), egui::FontId::proportional(12.0), th.weak());
                            // botones a la derecha: renombrar y olvidar
                            let xr = egui::Rect::from_center_size(egui::pos2(rect.max.x - 22.0, rect.center().y), vec2(40.0, 44.0));
                            let er = egui::Rect::from_center_size(egui::pos2(rect.max.x - 62.0, rect.center().y), vec2(40.0, 44.0));
                            pr.text(xr.center(), egui::Align2::CENTER_CENTER, "✖", egui::FontId::proportional(14.0), th.weak());
                            pr.text(er.center(), egui::Align2::CENTER_CENTER, "✏", egui::FontId::proportional(15.0), th.weak());
                            if resp.clicked() {
                                match resp.interact_pointer_pos() {
                                    Some(q) if xr.contains(q) => forget = Some(p.code.clone()),
                                    Some(q) if er.contains(q) => rename = Some((p.code.clone(), p.name.clone())),
                                    _ => send_to = Some(p.code.clone()),
                                }
                            }
                        }
                        if let Some(c) = send_to {
                            let paths = self.tx.outbox.clone();
                            if let Err(e) = self.transfer.send_p2p(&c, paths) {
                                self.toast(format!("{e:#}"));
                            }
                        }
                        if let Some(c) = forget {
                            self.transfer.forget_peer(&c);
                            self.toast("Dispositivo olvidado");
                        }
                        if let Some((c, n)) = rename {
                            self.ask(PromptKind::RenamePeer(c), "Nombre del dispositivo", &n, "Mi PC", false);
                        }
                        ui.add_space(6.0);
                    }
                    if w::primary(ui, if peers.is_empty() { "Pegar o escribir código y enviar" } else { "Enviar a un código nuevo" }, true, th).clicked() {
                        let last = self.tx.last_code.clone();
                        self.ask(PromptKind::P2pCode, "Código del otro dispositivo", &last, "xxxx-xxxx-…", false);
                    }
                    ui.label(RichText::new("Cada dispositivo al que le envías se guarda aquí con su nombre.").size(12.0).color(th.weak()));
                }
            }
        });
    }

    fn receive_card(&mut self, ui: &mut Ui, th: &Theme) {
        w::card(ui, th, |ui| {
            ui.label(RichText::new("📥 Recibir").size(18.0).strong());
            let dir = self.transfer.recv_dir.lock().clone();
            ui.label(RichText::new(format!("Se guarda en: {}", shorten_root(&dir.to_string_lossy(), &self.roots))).size(13.0).color(th.weak()));
            if ui.add(egui::Button::new(RichText::new("Usar la carpeta de la pestaña actual").size(13.5)).frame(false)).clicked() {
                *self.transfer.recv_dir.lock() = self.cwd();
                self.save();
            }
            ui.separator();
            let mut lan = self.transfer.receiving();
            let name = self.transfer.device_name.clone();
            if w::toggle_row(ui, "📶 Red local (Wi‑Fi / punto de acceso)", &mut lan, th) {
                if lan {
                    if let Err(e) = self.transfer.start_receiving() {
                        self.toast(format!("{e:#}"));
                    }
                } else {
                    // El Bluetooth entra por el mismo puerto local; internet no se toca.
                    self.transfer.stop_bt();
                    self.transfer.stop_lan();
                }
            }
            if let Some(port) = self.transfer.lan_port() {
                let tick = (ui.input(|i| i.time) / 2.0) as u64;
                let ips: Vec<String> = w::memo(ui.ctx(), "ips", (tick, port), || crate::transfer::local_ipv4().into_iter().map(|(ip, _)| format!("{ip}:{port}")).collect());
                ui.label(RichText::new(format!("Visible como «{name}». Dirección: {}", if ips.is_empty() { "sin red".into() } else { ips.join(" · ") })).size(13.0).color(th.weak()));
            }
            if platform::bt_available() {
                let mut bt = self.transfer.bt_listening();
                if w::toggle_row(ui, "🔵 Bluetooth", &mut bt, th) {
                    if bt {
                        platform::bt_prepare();
                        if let Err(e) = self.transfer.start_bt_receiving() {
                            self.toast(format!("{e:#}"));
                        }
                    } else {
                        self.transfer.stop_bt();
                    }
                }
            }
            let mut p2p = self.transfer.p2p_code().is_some();
            if w::toggle_row(ui, "🌐 Internet (P2P)", &mut p2p, th) {
                if p2p {
                    if let Err(e) = self.transfer.start_p2p_receiving() {
                        self.toast(format!("{e:#}"));
                    }
                } else {
                    self.transfer.stop_p2p();
                }
            }
            if let Some(code) = self.transfer.p2p_code() {
                let online = self.transfer.p2p_online();
                ui.label(RichText::new(if online { "Listo. Comparte este código (siempre es el mismo en este teléfono):" } else { "Conectando a la red P2P…" }).size(13.0).color(th.weak()));
                egui::Frame::new().fill(th.bg()).corner_radius(egui::CornerRadius::same(10)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(&code).monospace().size(14.0));
                });
                ui.horizontal(|ui| {
                    if w::secondary(ui, "Copiar", false, th).clicked() {
                        platform::copy_text(&code);
                        self.toast("Código copiado");
                    }
                    if w::secondary(ui, "Compartir", false, th).clicked() {
                        platform::share_text(&code);
                    }
                });
            }
            if self.transfer.receiving() || p2p {
                ui.label(RichText::new("Mantén MiauFiles abierto mientras recibes.").size(12.5).color(th.weak()));
            }
        });
    }
}

/// "/storage/emulated/0/Download" → "Interno/Download".
pub fn shorten_root(p: &str, roots: &[(String, PathBuf)]) -> String {
    for (label, r) in roots {
        let rs = r.to_string_lossy();
        if rs != "/" && p.starts_with(rs.as_ref()) {
            let short = if label.starts_with("Almacenamiento interno") { "Interno" } else { label.as_str() };
            return format!("{short}{}", &p[rs.len()..]);
        }
    }
    p.to_string()
}

#[allow(dead_code)]
fn _e(_: Entry) {}
