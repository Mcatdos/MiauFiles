//! Pantalla de Inicio (unidades, analizador, categorías, recientes) y Ajustes.

use std::path::PathBuf;
use std::time::Instant;

use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, RichText, Sense, Ui};

use crate::app::{App, Dialog, Page, ThemeMode, ViewMode, ACCENTS, PALETTES};
use crate::fsops;
use crate::platform::{self, RootKind};
use crate::search::Query;
use crate::util::{self, Kind};
use crate::widgets::{self as w, Theme};

#[derive(Clone)]
enum Cat {
    Kind(Kind),
    Exts(&'static str),
    Folder(&'static str),
    /// La primera carpeta que exista de la lista.
    Folders(&'static [&'static str]),
    Recent,
    Favorites,
    Send,
}

fn rgb(t: (u8, u8, u8)) -> Color32 {
    Color32::from_rgb(t.0, t.1, t.2)
}

impl App {
    /// Opacidad de entrada escalonada para las secciones de una página.
    fn stagger(&self, ui: &Ui, k: usize) -> f32 {
        let dur = self.s.dur(0.35);
        if dur <= 0.0 {
            return 1.0;
        }
        let el = self.page_at.elapsed().as_secs_f32() - k as f32 * dur * 0.18;
        if el < dur {
            ui.ctx().request_repaint();
        }
        w::ease(el / dur)
    }

    fn open_category(&mut self, ctx: &egui::Context, c: Cat) {
        let base = self.roots.first().map(|r| r.1.clone()).unwrap_or_else(|| PathBuf::from("/"));
        let mut q = Query { include_dirs: false, ..Default::default() };
        match c {
            Cat::Kind(k) => q.kind = Some(k),
            Cat::Exts(e) => q.exts = e.to_string(),
            Cat::Recent => q.recent_days = Some(7),
            Cat::Folders(list) => {
                match list.iter().map(|r| base.join(r)).find(|p| p.is_dir()) {
                    Some(p) => self.navigate(ctx, p),
                    None => self.toast("Todavía no hay capturas de pantalla"),
                }
                return;
            }
            Cat::Folder(rel) => {
                let p = base.join(rel);
                if p.is_dir() {
                    self.navigate(ctx, p);
                } else {
                    self.toast(format!("No existe la carpeta {rel}"));
                }
                return;
            }
            Cat::Favorites => {
                self.page = Page::Files;
                self.dialog = Some(Dialog::Roots);
                return;
            }
            Cat::Send => {
                self.page = Page::Transfer;
                return;
            }
        }
        self.search.q = q;
        self.search.scope_current = false;
        self.page = Page::Search;
        self.run_search();
    }

    pub fn home_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let th = self.th.clone();
        egui::Panel::top("home_top")
            .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin { left: 16, right: 8, top: 12, bottom: 8 }))
            .show(ui, |ui| {
                w::soft_header_bg(ui.painter(), ui.max_rect().expand2(vec2(16.0, 12.0)), &th);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                    w::theme_grad(ui.painter(), r, CornerRadius::same(13), &th, 45.0);
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, "M", FontId::proportional(22.0), Color32::WHITE);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new("MiauFiles").size(22.0).strong());
                        let h = chrono::Timelike::hour(&chrono::Local::now());
                        let hi = if h < 12 { "Buenos días" } else if h < 19 { "Buenas tardes" } else { "Buenas noches" };
                        ui.label(RichText::new(hi).size(13.0).color(th.weak()));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if w::icon_button(ui, "⚙", &th).clicked() {
                            self.page = Page::Settings;
                        }
                        if w::icon_button(ui, "🔍", &th).clicked() {
                            self.page = Page::Search;
                        }
                    });
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin::symmetric(12, 0)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("home").auto_shrink([false, false]).show(ui, |ui| {
                    ui.add_space(4.0);
                    if !self.all_files_ok {
                        self.permission_card(ui);
                        return;
                    }
                    let mut k = 0;
                    if self.s.home_storage {
                        let a = self.stagger(ui, k);
                        k += 1;
                        ui.scope(|ui| {
                            ui.multiply_opacity(a);
                            self.home_storage(ui, &ctx, &th);
                        });
                    }
                    if self.s.home_analyzer {
                        let a = self.stagger(ui, k);
                        k += 1;
                        ui.scope(|ui| {
                            ui.multiply_opacity(a);
                            self.home_analyzer(ui, &th);
                        });
                    }
                    if self.s.home_categories {
                        let a = self.stagger(ui, k);
                        k += 1;
                        ui.scope(|ui| {
                            ui.multiply_opacity(a);
                            self.home_categories(ui, &ctx, &th);
                        });
                    }
                    if self.s.home_recent {
                        let a = self.stagger(ui, k);
                        ui.scope(|ui| {
                            ui.multiply_opacity(a);
                            self.home_recent(ui, &ctx, &th);
                        });
                    }
                    ui.add_space(16.0);
                });
            });
        // Revisa cada pocos segundos si se conectó una USB o una tarjeta SD.
        ctx.request_repaint_after(std::time::Duration::from_secs(3));
    }

    fn home_storage(&mut self, ui: &mut Ui, ctx: &egui::Context, th: &Theme) {
        let drives: Vec<(String, PathBuf)> = self.roots.iter().filter(|r| r.1.as_os_str() != "/").cloned().collect();
        let mut go: Option<PathBuf> = None;
        for (label, path) in &drives {
            let kind = platform::root_kind(path);
            let (c1, c2, icon) = match kind {
                RootKind::Sd => (Color32::from_rgb(0x00, 0xB8, 0x94), Color32::from_rgb(0x2A, 0x6F, 0xDB), "💾"),
                RootKind::Usb => (Color32::from_rgb(0xFF, 0xA0, 0x3A), Color32::from_rgb(0xFF, 0x4E, 0x6A), "🔌"),
                _ => (th.accent, th.accent2, "📱"),
            };
            let (total, free) = fsops::disk_space(path).unwrap_or((0, 0));
            let used = total.saturating_sub(free);
            let frac = if total > 0 { used as f32 / total as f32 } else { 0.0 };
            let ((), resp) = w::grad_card_click(ui, th, c1, c2, true, |ui| {
                ui.horizontal(|ui| {
                    w::ring(ui, 72.0, frac, Color32::WHITE, w::with_alpha(Color32::WHITE, 210), w::with_alpha(Color32::WHITE, 55), &format!("{:.0}%", frac * 100.0));
                    ui.add_space(8.0);
                    ui.vertical(|ui| {
                        ui.add_space(4.0);
                        ui.label(RichText::new(format!("{icon} {label}")).size(17.0).strong());
                        ui.label(RichText::new(format!("{} usados de {}", util::human_size(used), util::human_size(total))).size(13.5));
                        ui.label(RichText::new(format!("{} libres", util::human_size(free))).size(13.0).color(w::with_alpha(Color32::WHITE, 200)));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new("›").size(30.0));
                    });
                });
            });
            if resp.map(|r| r.clicked()).unwrap_or(false) {
                go = Some(path.clone());
            }
            ui.add_space(8.0);
        }
        if drives.len() == 1 {
            ui.label(RichText::new("Conecta una memoria USB o una tarjeta SD y aparecerá aquí.").size(12.5).color(th.weak()));
            ui.add_space(4.0);
        }
        if let Some(p) = go {
            self.navigate(ctx, p);
        }
    }

    fn home_analyzer(&mut self, ui: &mut Ui, th: &Theme) {
        let mut go = false;
        w::grad_card(ui, th, th.accent2, w::with_alpha(th.accent, 255), |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 120.0).max(120.0));
                    ui.label(RichText::new("📊 Analizador de espacio").size(17.0).strong());
                    let sub = match &self.an.analysis {
                        Some(a) => format!("{} en {} archivos. Revisa lo más grande y los duplicados.", util::human_size(a.total_bytes), a.total_files),
                        None => "Mira qué ocupa más espacio, los archivos más grandes y los duplicados.".into(),
                    };
                    ui.label(RichText::new(sub).size(13.0));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.an.analysis.is_some() { "Ver" } else { "Analizar" };
                    let (r, resp) = ui.allocate_exact_size(vec2(104.0, 40.0), Sense::click());
                    let fill = if resp.is_pointer_button_down_on() { w::with_alpha(Color32::WHITE, 210) } else { Color32::WHITE };
                    ui.painter().rect_filled(r, CornerRadius::same(20), fill);
                    ui.painter().text(r.center(), Align2::CENTER_CENTER, label, FontId::proportional(15.0), th.accent2);
                    if resp.clicked() {
                        go = true;
                    }
                });
            });
        });
        if go {
            self.page = Page::Analyze;
            if self.an.analysis.is_none() {
                self.run_analysis();
            }
        }
        ui.add_space(10.0);
    }

    fn home_categories(&mut self, ui: &mut Ui, ctx: &egui::Context, th: &Theme) {
        let count = |ks: &[Kind]| -> Option<u64> {
            if self.kind_stats.is_empty() {
                return None;
            }
            Some(ks.iter().map(|k| self.kind_stats.get(k).map(|x| x.0).unwrap_or(0)).sum())
        };
        let mut cats: Vec<(&str, &str, Color32, Cat, Option<u64>)> = vec![
            ("🖼", "Imágenes", Kind::Image.color(), Cat::Kind(Kind::Image), count(&[Kind::Image])),
            ("🎬", "Videos", Kind::Video.color(), Cat::Kind(Kind::Video), count(&[Kind::Video])),
            ("🎵", "Música", Kind::Audio.color(), Cat::Kind(Kind::Audio), count(&[Kind::Audio])),
            ("📄", "Documentos", Kind::Document.color(), Cat::Exts("pdf, doc, docx, odt, rtf, txt, md, xls, xlsx, ods, csv, ppt, pptx, odp, epub"), count(&[Kind::Document, Kind::Pdf])),
            ("📱", "APK", Kind::Apk.color(), Cat::Kind(Kind::Apk), count(&[Kind::Apk])),
            ("📦", "Comprimidos", Kind::Archive.color(), Cat::Kind(Kind::Archive), count(&[Kind::Archive])),
            ("⬇", "Descargas", Color32::from_rgb(0x2A, 0x9D, 0xF4), Cat::Folder("Download"), None),
            ("🕘", "Recientes", Color32::from_rgb(0xFF, 0x7E, 0x5F), Cat::Recent, None),
        ];
        let extra: Vec<(&str, &str, Color32, Cat, Option<u64>)> = vec![
            ("📷", "Cámara", Color32::from_rgb(0x8E, 0x4D, 0xFF), Cat::Folder("DCIM/Camera"), None),
            ("📸", "Capturas", Color32::from_rgb(0x00, 0xC9, 0xA7), Cat::Folders(&["DCIM/Screenshots", "Pictures/Screenshots", "Screenshots"]), None),
            ("★", "Favoritos", Color32::from_rgb(0xFF, 0xB3, 0x47), Cat::Favorites, None),
            ("📡", "Enviar", Color32::from_rgb(0x5F, 0x72, 0xBE), Cat::Send, None),
            ("🔧", "Código", Kind::Code.color(), Cat::Kind(Kind::Code), count(&[Kind::Code])),
            ("📁", "Otros", Kind::Other.color(), Cat::Kind(Kind::Other), count(&[Kind::Other])),
        ];
        let more_t = ui.ctx().animate_bool_with_time(egui::Id::new("home_more"), self.home_more, self.s.dur(0.25));
        if more_t > 0.0 {
            cats.extend(extra);
        }
        w::card(ui, th, |ui| {
            ui.label(RichText::new("Categorías").size(16.0).strong());
            ui.add_space(4.0);
            let cols = 4;
            let cw = ui.available_width() / cols as f32;
            let ch = 92.0;
            let mut clicked: Option<Cat> = None;
            for (row, chunk) in cats.chunks(cols).enumerate() {
                let alpha = if row >= 2 { more_t } else { 1.0 };
                let h = if row >= 2 { ch * more_t } else { ch };
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                if alpha <= 0.01 {
                    continue;
                }
                for (i, (icon, label, color, cat, n)) in chunk.iter().enumerate() {
                    let cell = egui::Rect::from_min_size(rect.min + vec2(i as f32 * cw, 0.0), vec2(cw, ch));
                    let resp = ui.interact(cell, ui.id().with(("cat", row, i)), Sense::click());
                    let press = ui.ctx().animate_bool_with_time(resp.id.with("p"), resp.is_pointer_button_down_on(), 0.08);
                    let s = 54.0 * (1.0 - 0.08 * press);
                    let tile = egui::Rect::from_center_size(pos2(cell.center().x, cell.min.y + 30.0), vec2(s, s));
                    let mut pp = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                    pp.multiply_opacity(alpha);
                    w::icon_tile(&pp, tile, icon, *color, th);
                    pp.text(pos2(cell.center().x, cell.min.y + 68.0), Align2::CENTER_CENTER, *label, FontId::proportional(12.5), th.text());
                    if let Some(n) = n {
                        pp.text(pos2(cell.center().x, cell.min.y + 84.0), Align2::CENTER_CENTER, n.to_string(), FontId::proportional(11.0), th.weak());
                    }
                    if resp.clicked() {
                        clicked = Some(cat.clone());
                    }
                }
            }
            // Flecha para mostrar más categorías (gira al abrir).
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
            let c = r.center();
            let rot = more_t * std::f32::consts::PI;
            let pts = [vec2(-7.0, -3.0), vec2(0.0, 4.0), vec2(7.0, -3.0)].map(|v| {
                let (s, co) = rot.sin_cos();
                c + vec2(v.x * co - v.y * s, v.x * s + v.y * co)
            });
            ui.painter().add(egui::Shape::line(pts.to_vec(), egui::Stroke::new(2.5, th.accent)));
            if resp.clicked() {
                self.home_more = !self.home_more;
            }
            if let Some(c) = clicked {
                self.open_category(ctx, c);
            }
        });
        ui.add_space(10.0);
    }

    fn home_recent(&mut self, ui: &mut Ui, ctx: &egui::Context, th: &Theme) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Archivos recientes").size(16.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(RichText::new("Ver todo").size(13.5).color(th.accent)).frame(false)).clicked() {
                    self.open_category(ctx, Cat::Recent);
                }
            });
        });
        if self.recent.is_empty() {
            ui.horizontal(|ui| {
                if self.search.rx.is_some() {
                    w::spinner(ui);
                }
                ui.label(RichText::new(if self.search.rx.is_some() { "Revisando tu almacenamiento…" } else { "Aquí aparecerán tus archivos más nuevos." }).size(13.0).color(th.weak()));
            });
            return;
        }
        let list: Vec<_> = self.recent.iter().take(8).cloned().collect();
        let mut act: Option<(PathBuf, w::RowResp)> = None;
        for e in &list {
            let parent = e.path.parent().map(|p| crate::ui_pages::shorten_root(&p.to_string_lossy(), &self.roots)).unwrap_or_default();
            let sub = format!("{} · {} · {}", util::human_size(e.size), util::fmt_time_short(e.modified), parent);
            let thumb = self.thumbs.get(ui.ctx(), e);
            let r = w::file_row(ui, e, false, false, Some(&sub), thumb, th);
            if r.open || r.menu || r.toggle {
                act = Some((e.path.clone(), r));
            }
        }
        if let Some((p, r)) = act {
            if r.open {
                platform::open_file(&p, false);
            } else {
                self.dialog = Some(Dialog::ItemMenu(p));
            }
        }
    }

    // =============================================================== AJUSTES
    pub fn settings_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let th = self.th.clone();
        egui::Panel::top("settings_title")
            .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin { left: 16, right: 12, top: 12, bottom: 6 }))
            .show(ui, |ui| {
                w::soft_header_bg(ui.painter(), ui.max_rect().expand2(vec2(16.0, 12.0)), &th);
                ui.label(RichText::new("Ajustes").size(22.0).strong());
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin::symmetric(12, 0)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("settings").auto_shrink([false, false]).show(ui, |ui| {
                    let mut style = false; // hay que volver a aplicar el tema
                    let mut save = false;

                    // Vista previa en vivo.
                    w::grad_card(ui, &th, th.accent, th.accent2, |ui| {
                        let name = PALETTES.iter().find(|p| p.1 == self.s.color1 && p.2 == self.s.color2).map(|p| p.0).unwrap_or("Personalizada");
                        ui.label(RichText::new(format!("✨ {name}")).size(18.0).strong());
                        ui.label(RichText::new("Así se ven los degradados, botones y tarjetas con tu tema.").size(13.0));
                    });
                    ui.add_space(8.0);

                    w::card(ui, &th, |ui| {
                        ui.label(RichText::new("🎨 Tema").size(16.0).strong());
                        ui.horizontal_wrapped(|ui| {
                            for (m, l) in [(ThemeMode::Dark, "🌙 Oscuro"), (ThemeMode::Light, "☀ Claro"), (ThemeMode::Amoled, "⚫ AMOLED"), (ThemeMode::System, "🌗 Sistema")] {
                                if w::pill(ui, l, self.s.theme == m, &th).clicked() && self.s.theme != m {
                                    self.s.theme = m;
                                    self.system_dark = platform::system_dark();
                                    style = true;
                                }
                            }
                        });
                        w::section_title(ui, "Paletas con degradado", &th);
                        // Cuadrícula de paletas (celdas fijas para que se acomoden al ancho).
                        let cols = ((ui.available_width() / 64.0).floor() as usize).max(3);
                        let cw = ui.available_width() / cols as f32;
                        for chunk in PALETTES.chunks(cols) {
                            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
                            for (i, (name, a, b)) in chunk.iter().enumerate() {
                                let cell = egui::Rect::from_min_size(row.min + vec2(i as f32 * cw, 0.0), vec2(cw, 74.0));
                                let resp = ui.interact(cell, ui.id().with(("pal", *name)), Sense::click());
                                let on = self.s.color1 == *a && self.s.color2 == *b;
                                let sw = egui::Rect::from_center_size(pos2(cell.center().x, cell.min.y + 26.0), vec2(42.0, 42.0));
                                w::grad_rect(ui.painter(), sw, CornerRadius::same(21), rgb(*a), rgb(*b), 45.0);
                                if on {
                                    ui.painter().circle_stroke(sw.center(), 24.5, egui::Stroke::new(2.5, th.text()));
                                }
                                ui.painter().text(pos2(cell.center().x, cell.min.y + 62.0), Align2::CENTER_CENTER, *name, FontId::proportional(11.0), th.weak());
                                if resp.clicked() {
                                    self.s.color1 = *a;
                                    self.s.color2 = *b;
                                    style = true;
                                }
                            }
                        }
                        w::section_title(ui, "Color 1", &th);
                        style |= color_row(ui, &mut self.s.color1, &th);
                        w::section_title(ui, "Color 2", &th);
                        style |= color_row(ui, &mut self.s.color2, &th);
                        let mut g = self.s.gradients;
                        if w::toggle_row(ui, "Degradados", &mut g, &th) {
                            self.s.gradients = g;
                            style = true;
                        }
                    });
                    ui.add_space(8.0);

                    w::card(ui, &th, |ui| {
                        ui.label(RichText::new("📐 Forma y tamaño").size(16.0).strong());
                        let mut r = self.s.radius;
                        if w::slider_row(ui, "Redondez de las esquinas", &mut r, 0.0..=28.0, |v| format!("{v:.0}"), &th) {
                            self.s.radius = r.round();
                            style = true;
                        }
                        let mut sc = self.s.ui_scale;
                        if w::slider_row(ui, "Tamaño de la interfaz", &mut sc, 0.8..=1.3, |v| format!("{:.0}%", v * 100.0), &th) {
                            self.s.ui_scale = (sc * 20.0).round() / 20.0;
                            save = true;
                        }
                        let mut lb = self.s.nav_labels;
                        if w::toggle_row(ui, "Nombres en la barra inferior", &mut lb, &th) {
                            self.s.nav_labels = lb;
                            save = true;
                        }
                    });
                    ui.add_space(8.0);

                    w::card(ui, &th, |ui| {
                        ui.label(RichText::new("⚡ Animaciones").size(16.0).strong());
                        let mut a = self.s.animations;
                        if w::toggle_row(ui, "Animaciones", &mut a, &th) {
                            self.s.animations = a;
                            style = true;
                        }
                        if self.s.animations {
                            let mut sp = self.s.anim_speed;
                            if w::slider_row(ui, "Velocidad", &mut sp, 0.5..=2.0, |v| format!("{v:.1}×"), &th) {
                                self.s.anim_speed = (sp * 10.0).round() / 10.0;
                                style = true;
                            }
                        }
                    });
                    ui.add_space(8.0);

                    w::card(ui, &th, |ui| {
                        ui.label(RichText::new("🗀 Archivos").size(16.0).strong());
                        w::section_title(ui, "Vista", &th);
                        ui.horizontal_wrapped(|ui| {
                            for v in [ViewMode::Details, ViewMode::Compact, ViewMode::Icons] {
                                if w::pill(ui, v.label(), self.s.view == v, &th).clicked() {
                                    self.s.view = v;
                                    save = true;
                                }
                            }
                        });
                        if self.s.view == ViewMode::Icons {
                            let mut sz = self.s.icon_size;
                            if w::slider_row(ui, "Tamaño de los iconos", &mut sz, 72.0..=150.0, |v| format!("{v:.0}"), &th) {
                                self.s.icon_size = sz;
                                save = true;
                            }
                        }
                        let mut h = self.s.show_hidden;
                        if w::toggle_row(ui, "Mostrar archivos ocultos", &mut h, &th) {
                            self.s.show_hidden = h;
                            self.reload_all(&ctx);
                            save = true;
                        }
                        let mut ff = self.s.sort.folders_first;
                        if w::toggle_row(ui, "Carpetas primero", &mut ff, &th) {
                            self.s.sort.folders_first = ff;
                            self.reload_all(&ctx);
                            save = true;
                        }
                    });
                    ui.add_space(8.0);

                    w::card(ui, &th, |ui| {
                        ui.label(RichText::new("🏠 Inicio").size(16.0).strong());
                        let mut v = self.s.start_home;
                        if w::toggle_row(ui, "Abrir la app en Inicio", &mut v, &th) {
                            self.s.start_home = v;
                            save = true;
                        }
                        for (label, field) in [
                            ("Unidades de almacenamiento", 0),
                            ("Analizador de espacio", 1),
                            ("Categorías", 2),
                            ("Archivos recientes", 3),
                        ] {
                            let f = match field {
                                0 => &mut self.s.home_storage,
                                1 => &mut self.s.home_analyzer,
                                2 => &mut self.s.home_categories,
                                _ => &mut self.s.home_recent,
                            };
                            let mut b = *f;
                            if w::toggle_row(ui, label, &mut b, &th) {
                                *f = b;
                                save = true;
                            }
                        }
                    });
                    ui.add_space(8.0);

                    w::card(ui, &th, |ui| {
                        ui.label(RichText::new("Permisos").size(16.0).strong());
                        let ok = self.all_files_ok;
                        ui.label(RichText::new(if ok { "✔ Acceso a todos los archivos concedido" } else { "✖ Falta «Acceso a todos los archivos»" }).color(if ok { Color32::from_rgb(0x43, 0xA0, 0x47) } else { Color32::from_rgb(0xE5, 0x39, 0x35) }));
                        if !ok && w::primary(ui, "Dar permiso", true, &th).clicked() {
                            platform::request_all_files_access();
                        }
                    });
                    ui.add_space(8.0);
                    w::card(ui, &th, |ui| {
                        ui.label(RichText::new(format!("MiauFiles {}", env!("CARGO_PKG_VERSION"))).strong());
                        ui.label(RichText::new("Explorador de archivos en Rust: pestañas, búsqueda global, analizador de espacio, ZIP/7z/RAR/TAR y transferencias por red local, Bluetooth e internet.").size(13.0).color(th.weak()));
                        ui.label(RichText::new(format!("Dispositivo: {}", self.transfer.device_name)).size(13.0).color(th.weak()));
                        ui.add_space(4.0);
                        if w::secondary(ui, "Restablecer apariencia", true, &th).clicked() {
                            let d = crate::app::Settings::default();
                            self.s.color1 = d.color1;
                            self.s.color2 = d.color2;
                            self.s.theme = d.theme;
                            self.s.gradients = d.gradients;
                            self.s.radius = d.radius;
                            self.s.ui_scale = d.ui_scale;
                            self.s.animations = d.animations;
                            self.s.anim_speed = d.anim_speed;
                            self.s.nav_labels = d.nav_labels;
                            style = true;
                        }
                    });
                    ui.add_space(20.0);

                    // El tamaño de la interfaz se aplica al soltar el dedo (si no, el deslizador "salta").
                    let zoom_pending = (ctx.zoom_factor() - self.s.ui_scale).abs() > 0.001;
                    if zoom_pending && !ctx.input(|i| i.pointer.any_down()) {
                        style = true;
                    }
                    if style {
                        self.apply_style(&ctx);
                        save = true;
                    }
                    // Un deslizador cambia en cada cuadro: se escribe a disco al soltar el dedo.
                    self.save_pending |= save;
                });
            });
        let _ = Instant::now();
    }
}

fn color_row(ui: &mut Ui, value: &mut (u8, u8, u8), th: &Theme) -> bool {
    let mut changed = false;
    let cols = ((ui.available_width() / 40.0).floor() as usize).clamp(4, ACCENTS.len());
    let cw = ui.available_width() / cols as f32;
    for chunk in ACCENTS.chunks(cols) {
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
        for (i, c) in chunk.iter().enumerate() {
            let cell = egui::Rect::from_min_size(row.min + vec2(i as f32 * cw, 0.0), vec2(cw, 40.0));
            let resp = ui.interact(cell, ui.id().with(("col", c.0, c.1, c.2, value as *const _ as usize)), Sense::click());
            ui.painter().circle_filled(cell.center(), 14.0, rgb(*c));
            if *value == *c {
                ui.painter().circle_stroke(cell.center(), 17.0, egui::Stroke::new(2.5, th.text()));
            }
            if resp.clicked() && *value != *c {
                *value = *c;
                changed = true;
            }
        }
    }
    changed
}
