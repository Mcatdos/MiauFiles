//! Página de Archivos (pestañas, ruta, lista, selección) y los diálogos/hojas inferiores.

use std::path::{Path, PathBuf};

use egui::{vec2, Align2, Color32, CornerRadius, FontId, RichText, Sense, Ui};

use crate::app::{App, Dialog, Page, PromptKind, ViewMode};
use crate::archive::{Format, Level};
use crate::fsops::{self, SortKey};
use crate::platform;
use crate::util::{self, Kind};
use crate::widgets::{self as w, Theme};

impl App {
    fn th(&self) -> Theme {
        self.th.clone()
    }

    pub fn files_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let th = self.th();
        egui::Panel::top("files_top")
            .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin { left: 6, right: 6, top: 6, bottom: 2 }))
            .show(ui, |ui| {
                w::soft_header_bg(ui.painter(), ui.max_rect().expand2(vec2(6.0, 6.0)), &th);
                self.tabs_strip(ui, &ctx);
                self.path_bar(ui, &ctx);
                if let Some(f) = &self.tabs[self.cur].find {
                    let busy = f.rx.is_some();
                    let label = if busy {
                        format!("Buscando «{}»…", f.query)
                    } else {
                        format!("«{}»: {} resultado{} aquí y en subcarpetas", f.query, f.total, if f.total == 1 { "" } else { "s" })
                    };
                    let mut close = false;
                    let mut edit = false;
                    egui::Frame::new().corner_radius(th.r()).inner_margin(egui::Margin::symmetric(10, 4)).fill(th.card()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let r = ui.max_rect();
                        w::grad_rect(ui.painter(), r.expand2(vec2(10.0, 4.0)), th.r(), th.soft_accent(), th.soft_accent2(), 0.0);
                        ui.horizontal(|ui| {
                            if busy {
                                w::spinner(ui);
                            } else {
                                ui.label(RichText::new("🔍").size(16.0));
                            }
                            let l = w::elide(ui, &label, &FontId::proportional(14.0), ui.available_width() - 92.0);
                            ui.label(RichText::new(l).size(14.0));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                close = w::icon_button(ui, "✖", &th).clicked();
                                edit = w::icon_button(ui, "✏", &th).clicked();
                            });
                        });
                    });
                    if close {
                        self.tabs[self.cur].find = None;
                        self.tabs[self.cur].loaded_at = std::time::Instant::now();
                    } else if edit {
                        let name = self.tabs[self.cur].title();
                        let prev = self.tabs[self.cur].find.as_ref().map(|f| f.query.clone()).unwrap_or_default();
                        self.ask(PromptKind::FolderFind(self.cur), &format!("Buscar en «{name}»"), &prev, "hola · *.pdf · .mp4", false);
                    }
                }
                if !self.incoming.is_empty() && self.dialog.is_none() {
                    let n = self.incoming.len();
                    w::card(ui, &th, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("📥 {n} archivo{} compartido{} sin guardar", if n == 1 { "" } else { "s" }, if n == 1 { "" } else { "s" })).size(14.0));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if w::secondary(ui, "Ver", false, &th).clicked() {
                                    self.dialog = Some(Dialog::Incoming);
                                }
                            });
                        });
                    });
                }
            });

        if !self.tabs[self.cur].sel.is_empty() {
            egui::Panel::bottom("selbar")
                .frame(egui::Frame::new().fill(th.card()).inner_margin(egui::Margin::symmetric(4, 4)))
                .show(ui, |ui| self.selection_bar(ui, &ctx, true));
        } else if let Some((n, cut)) = self.clip.as_ref().map(|c| (c.paths.len(), c.cut)) {
            egui::Panel::bottom("clipbar")
                .frame(egui::Frame::new().fill(th.card()).inner_margin(egui::Margin::symmetric(12, 8)))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!(
                            "{} {n} elemento{}",
                            if cut { "✂ Para mover:" } else { "📋 Para copiar:" },
                            if n == 1 { "" } else { "s" }
                        )).size(14.5));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if w::icon_button(ui, "✖", &th).clicked() {
                                self.clip = None;
                            }
                            if w::primary(ui, "Pegar aquí", false, &th).clicked() {
                                let d = self.cwd();
                                self.paste_into(d);
                            }
                        });
                    });
                });
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin::symmetric(2, 0)))
            .show(ui, |ui| {
                if !self.all_files_ok {
                    self.permission_card(ui);
                    return;
                }
                self.file_list(ui, &ctx);
            });
    }

    pub(crate) fn permission_card(&mut self, ui: &mut Ui) {
        let th = self.th();
        ui.add_space(24.0);
        w::card(ui, &th, |ui| {
            ui.label(RichText::new("Falta un permiso").size(20.0).strong());
            ui.add_space(4.0);
            ui.label("Para explorar, copiar, buscar y analizar todo tu almacenamiento, MiauFiles necesita «Acceso a todos los archivos». Android lo pide en una pantalla aparte: activa el interruptor y vuelve.");
            ui.add_space(10.0);
            if w::primary(ui, "Dar permiso", true, &th).clicked() {
                platform::request_all_files_access();
            }
        });
    }

    fn tabs_strip(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let th = self.th();
        let mut switch: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut add = false;
        ui.horizontal(|ui| {
            let avail = ui.available_width() - 46.0;
            egui::ScrollArea::horizontal().max_width(avail).id_salt("tabs").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (i, t) in self.tabs.iter().enumerate() {
                        let active = i == self.cur;
                        let title = t.title();
                        let font = FontId::proportional(14.0);
                        let label = w::elide(ui, &title, &font, 120.0);
                        let tw = ui.fonts_mut(|f| f.layout_no_wrap(label.clone(), font.clone(), Color32::WHITE).size().x);
                        let extra = if active && self.tabs.len() > 1 { 26.0 } else { 0.0 };
                        let (rect, resp) = ui.allocate_exact_size(vec2(tw + 28.0 + extra, 34.0), Sense::click());
                        let p = ui.painter();
                        let fill = if active { th.soft_accent() } else { th.card() };
                        p.rect_filled(rect, CornerRadius::same(10), fill);
                        if active {
                            let bar = egui::Rect::from_min_max(egui::pos2(rect.min.x + 10.0, rect.max.y - 3.0), egui::pos2(rect.max.x - 10.0 - extra, rect.max.y));
                            p.rect_filled(bar, CornerRadius::same(2), th.accent);
                        }
                        p.text(egui::pos2(rect.min.x + 14.0, rect.center().y), Align2::LEFT_CENTER, label, font, if active { th.text() } else { th.weak() });
                        let xr = egui::Rect::from_center_size(egui::pos2(rect.max.x - 17.0, rect.center().y), vec2(30.0, 34.0));
                        if extra > 0.0 {
                            p.text(xr.center(), Align2::CENTER_CENTER, "✖", FontId::proportional(12.0), th.weak());
                        }
                        if resp.clicked() {
                            let on_x = extra > 0.0 && resp.interact_pointer_pos().map(|p| xr.contains(p)).unwrap_or(false);
                            if on_x {
                                close = Some(i);
                            } else {
                                switch = Some(i);
                            }
                        }
                    }
                });
            });
            if w::icon_button(ui, "➕", &th).on_hover_text("Nueva pestaña").clicked() {
                add = true;
            }
        });
        if let Some(i) = switch {
            self.cur = i;
            self.save();
        }
        if let Some(i) = close {
            self.close_tab(i);
        }
        if add {
            let p = self.cwd();
            self.new_tab(ctx, p);
        }
    }

    fn path_bar(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let th = self.th();
        let path = self.cwd();
        let mut go: Option<PathBuf> = None;
        ui.horizontal(|ui| {
            if w::icon_button(ui, "💾", &th).on_hover_text("Unidades").clicked() {
                self.dialog = Some(Dialog::Roots);
            }
            // Cuatro botones de 42 px con sus separaciones (con menos, la ruta se encimaba con la lupa).
            let avail = ui.available_width() - 204.0;
            // Ruta tipo migas: la raíz del almacenamiento se muestra con su nombre.
            let root = self.roots.iter().filter(|r| path.starts_with(&r.1)).max_by_key(|r| r.1.as_os_str().len()).cloned();
            let mut crumbs: Vec<(String, PathBuf)> = Vec::new();
            if let Some((label, rp)) = &root {
                let short = if label.starts_with("Almacenamiento interno") { "Interno".to_string() } else { label.clone() };
                crumbs.push((short, rp.clone()));
                if let Ok(rest) = path.strip_prefix(rp) {
                    let mut acc = rp.clone();
                    for c in rest.components() {
                        acc.push(c);
                        crumbs.push((c.as_os_str().to_string_lossy().into_owned(), acc.clone()));
                    }
                }
            } else {
                for p in fsops::parent_chain(&path) {
                    let n = util::file_name(&p);
                    crumbs.push((if n.is_empty() { "/".into() } else { n }, p));
                }
            }
            egui::ScrollArea::horizontal().max_width(avail).id_salt("crumbs").stick_to_right(true).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let n = crumbs.len();
                    for (i, (label, p)) in crumbs.iter().enumerate() {
                        let last = i + 1 == n;
                        let txt = RichText::new(label).size(14.5).color(if last { th.text() } else { th.weak() });
                        let r = ui.add(egui::Button::new(if last { txt.strong() } else { txt }).frame(false).min_size(vec2(0.0, 34.0)));
                        let (long, used) = w::long_press(ui, &r);
                        if r.clicked() && !used {
                            go = Some(p.clone());
                        }
                        if long || r.secondary_clicked() {
                            platform::copy_text(&p.to_string_lossy());
                        }
                        if !last {
                            ui.label(RichText::new("›").color(th.weak()));
                        }
                    }
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::icon_button(ui, "⋮", &th).clicked() {
                    self.dialog = Some(Dialog::FolderMenu);
                }
                if w::icon_button(ui, "⬍", &th).on_hover_text("Ordenar").clicked() {
                    self.dialog = Some(Dialog::Sort);
                }
                if w::icon_button(ui, self.s.view.glyph(), &th).on_hover_text("Vista").clicked() {
                    self.dialog = Some(Dialog::View);
                }
                if w::icon_button(ui, "🔍", &th).on_hover_text("Buscar en esta carpeta").clicked() {
                    let name = self.tabs[self.cur].title();
                    let prev = self.tabs[self.cur].find.as_ref().map(|f| f.query.clone()).unwrap_or_default();
                    self.ask(PromptKind::FolderFind(self.cur), &format!("Buscar en «{name}»"), &prev, "hola · *.pdf · .mp4 · foto?2024*", false);
                }
            });
        });
        if let Some(p) = go {
            self.navigate(ctx, p);
        }
    }

    fn file_list(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let th = self.th();
        let cur = self.cur;
        let t = &self.tabs[cur];
        let finding = t.find.is_some();
        if !finding {
            if let Some(e) = &t.err {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("⚠").size(36.0).color(th.weak()));
                    ui.label(RichText::new(e).color(th.weak()));
                    ui.label(RichText::new("Android no deja abrir algunas carpetas del sistema (por ejemplo Android/data).").size(13.0).color(th.weak()));
                });
                return;
            }
        }
        let list: &[crate::fsops::Entry] = match &t.find {
            Some(f) => &f.results,
            None => &t.entries,
        };
        if list.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                let busy = t.find.as_ref().map(|f| f.rx.is_some()).unwrap_or(t.loading);
                if busy {
                    w::spinner(ui);
                } else if finding {
                    ui.label(RichText::new("🔍").size(40.0).color(th.weak()));
                    ui.label(RichText::new("No se encontró nada en esta carpeta").color(th.weak()));
                } else {
                    ui.label(RichText::new("🗀").size(40.0).color(th.weak()));
                    ui.label(RichText::new("Carpeta vacía").color(th.weak()));
                }
            });
            return;
        }
        let base = t.path.clone();
        let roots = self.roots.clone();
        let sub_fn = |e: &crate::fsops::Entry| -> Option<String> {
            if !finding {
                return None;
            }
            // En la búsqueda, el subtítulo dice dónde está el archivo.
            let parent = e.path.parent().unwrap_or(&base);
            let rel = parent
                .strip_prefix(&base)
                .map(|r| r.to_string_lossy().into_owned())
                .unwrap_or_else(|_| crate::ui_pages::shorten_root(&parent.to_string_lossy(), &roots));
            let place = if rel.is_empty() { "aquí".to_string() } else { rel };
            Some(if e.is_dir { place } else { format!("{} · {place}", util::human_size(e.size)) })
        };
        let dirs = list.iter().filter(|e| e.is_dir).count();
        let bytes: u64 = list.iter().map(|e| e.size).sum();
        let more = t.find.as_ref().filter(|f| f.total > f.results.len()).map(|f| format!(" (de {})", f.total)).unwrap_or_default();
        let files = list.len() - dirs;
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let footer = format!("{dirs} carpeta{} · {files} archivo{}{more} · {}", s(dirs), s(files), util::human_size(bytes));
        let params = ListParams {
            list,
            sel: &t.sel,
            salt: egui::Id::new(("list", cur, t.path.clone(), finding)),
            since: t.find.as_ref().map(|f| f.at).unwrap_or(t.loaded_at),
            scroll_top: t.scroll_top,
            footer: Some(footer),
            sub: &sub_fn,
            press: self.press.as_ref().map(|p| (p.0.as_path(), p.1)),
        };
        let action = render_entries(ui, &mut self.thumbs, &self.s, &th, params);
        self.tabs[cur].scroll_top = false;
        if let Some((i, r)) = action {
            let t = &self.tabs[cur];
            let e = match &t.find {
                Some(f) => f.results[i].clone(),
                None => t.entries[i].clone(),
            };
            if r.toggle {
                let t = &mut self.tabs[cur];
                if !t.sel.remove(&e.path) {
                    t.sel.insert(e.path.clone());
                }
            } else if r.menu {
                self.dialog = Some(Dialog::ItemMenu(e.path.clone()));
            } else if r.open {
                if e.is_dir {
                    self.tabs[cur].find = None;
                    self.press_open(ctx, e.path.clone());
                } else if util::is_archive_ext(&e.ext) && e.ext != "apk" {
                    self.view_archive(e.path.clone(), String::new());
                } else {
                    self.open_entry(ctx, &e.path, false);
                }
            }
        }
    }

    /// Abre una carpeta con la animación de "tecla": se hunde, rebota y luego navega.
    pub(crate) fn press_open(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.s.dur(1.0) <= 0.0 {
            self.navigate(ctx, path);
            return;
        }
        platform::haptic_tap();
        self.press = Some((path, std::time::Instant::now()));
        ctx.request_repaint();
    }

    /// Barra de acciones para la selección (Archivos y Buscar).
    pub fn selection_bar(&mut self, ui: &mut Ui, ctx: &egui::Context, in_files: bool) {
        let th = self.th();
        let n = if in_files { self.tabs[self.cur].sel.len() } else { self.search.sel.len() };
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new(format!("{n} seleccionado{}", if n == 1 { "" } else { "s" })).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::icon_button(ui, "✖", &th).clicked() {
                    if in_files {
                        self.tabs[self.cur].sel.clear();
                    } else {
                        self.search.sel.clear();
                    }
                }
                if in_files && ui.add(egui::Button::new(RichText::new("Todo").size(14.0)).frame(false)).clicked() {
                    let t = &mut self.tabs[self.cur];
                    let shown: Vec<PathBuf> = match &t.find {
                        Some(f) => f.results.iter().map(|e| e.path.clone()).collect(),
                        None => t.entries.iter().map(|e| e.path.clone()).collect(),
                    };
                    if t.sel.len() == shown.len() {
                        t.sel.clear();
                    } else {
                        t.sel = shown.into_iter().collect();
                    }
                }
            });
        });
        let actions: Vec<(&str, &str)> = {
            let mut v = vec![("📋", "Copiar"), ("✂", "Cortar"), ("🗑", "Eliminar")];
            if n == 1 {
                v.push(("✏", "Renombrar"));
            }
            v.push(("📦", "Comprimir"));
            v.push(("📡", "Enviar"));
            v.push(("…", "Más"));
            v
        };
        let bw = ui.available_width() / actions.len() as f32;
        let mut clicked: Option<&str> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (icon, label) in &actions {
                if w::action_button(ui, icon, label, bw, &th).clicked() {
                    clicked = Some(label);
                }
            }
        });
        if clicked.is_none() {
            return;
        }
        let sel: Vec<PathBuf> = if in_files { &self.tabs[self.cur].sel } else { &self.search.sel }.iter().cloned().collect();
        if sel.is_empty() {
            return;
        }
        let out_dir = if in_files {
            self.cwd()
        } else {
            sel[0].parent().map(|p| p.to_path_buf()).unwrap_or_else(|| self.cwd())
        };
        match clicked {
            Some("Copiar") => {
                self.set_clip(sel, false);
                self.clear_sel(in_files);
            }
            Some("Cortar") => {
                self.set_clip(sel, true);
                self.clear_sel(in_files);
            }
            Some("Eliminar") => self.dialog = Some(Dialog::ConfirmDelete(sel)),
            Some("Renombrar") => {
                let name = util::file_name(&sel[0]);
                self.ask(PromptKind::Rename(sel[0].clone()), "Renombrar", &name, "Nuevo nombre", false);
                self.clear_sel(in_files);
            }
            Some("Comprimir") => {
                self.open_compress(sel, out_dir);
                self.clear_sel(in_files);
            }
            Some("Enviar") => self.send_paths(ctx, sel),
            Some("Más") => self.dialog = Some(Dialog::MoreMenu(sel)),
            _ => {}
        }
    }

    fn clear_sel(&mut self, in_files: bool) {
        if in_files {
            self.tabs[self.cur].sel.clear();
        } else {
            self.search.sel.clear();
        }
    }

    // ------------------------------------------------------------------ hojas inferiores

    /// Dibuja una hoja inferior modal. Devuelve false si hay que cerrarla.
    fn sheet(ctx: &egui::Context, th: &Theme, title: &str, add: impl FnOnce(&mut Ui)) -> bool {
        let screen = ctx.content_rect();
        let mut keep = true;
        // Progreso de la animación de apertura (lo calcula `dialogs`).
        let t: f32 = ctx.data(|d| d.get_temp(egui::Id::new("sheet_anim"))).unwrap_or(1.0);
        egui::Area::new(egui::Id::new("sheet_dim"))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha((150.0 * t) as u8));
                if resp.clicked() {
                    keep = false;
                }
            });
        // Altura del cuadro anterior para pegar la hoja al borde inferior.
        let hid = egui::Id::new(("sheet_h", title));
        let last_h: f32 = ctx.data(|d| d.get_temp(hid)).unwrap_or(screen.height() * 0.5);
        let ins: [f32; 4] = ctx.data(|d| d.get_temp(egui::Id::new("system_insets"))).unwrap_or([0.0; 4]);
        let width = (screen.width() - ins[2] - ins[3]).min(640.0);
        let max_h = (screen.height() - ins[0] - ins[1]) * 0.80;
        let cx = (screen.min.x + ins[2] + screen.max.x - ins[3]) / 2.0;
        let top = (screen.max.y - last_h).max(screen.min.y + ins[0] + 24.0);
        let pos = egui::pos2(cx - width / 2.0, top + (1.0 - t) * (screen.max.y - top));
        let r = egui::Area::new(egui::Id::new(("sheet", title)))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .constrain(false)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                ui.set_max_width(width);
                let rr = (th.radius * 1.4).clamp(8.0, 32.0) as u8;
                let fr = egui::Frame::new()
                    .fill(th.bg())
                    .corner_radius(CornerRadius { nw: rr, ne: rr, sw: 0, se: 0 })
                    // El fondo llega hasta el borde, pero el contenido queda arriba de la barra de navegación.
                    .inner_margin(egui::Margin { left: 16, right: 16, top: 10, bottom: (18.0 + ins[1]).min(127.0) as i8 })
                    .show(ui, |ui| {
                        ui.set_width(width - 32.0);
                        let (grab, _) = ui.allocate_exact_size(vec2(ui.available_width(), 10.0), Sense::hover());
                        w::theme_grad(ui.painter(), egui::Rect::from_center_size(grab.center(), vec2(44.0, 5.0)), CornerRadius::same(3), th, 0.0);
                        if !title.is_empty() {
                            ui.label(RichText::new(title).size(18.0).strong());
                            ui.add_space(4.0);
                        }
                        let cid = egui::Id::new(("sheet_c", title));
                        let ch: f32 = ui.ctx().data(|d| d.get_temp(cid)).unwrap_or(0.0);
                        let o = egui::ScrollArea::vertical()
                            .max_height(max_h)
                            .min_scrolled_height(ch.min(max_h))
                            .auto_shrink([false, true])
                            .show(ui, |ui| add(ui));
                        if (o.content_size.y - ch).abs() > 0.5 {
                            ui.ctx().data_mut(|d| d.insert_temp(cid, o.content_size.y));
                            ui.ctx().request_repaint();
                        }
                        // Lo que falta para mostrar todo el contenido (el área visible puede venir recortada).
                        (o.content_size.y.min(max_h) - o.inner_rect.height()).max(0.0)
                    });
                fr.response.rect.height() + fr.inner
            });
        // Al tocar el fondo oscuro para cerrar, egui sube esa capa al frente; la siguiente vez
        // quedaba encima de la hoja (todo negro y sin poder tocar nada). La hoja va siempre arriba.
        ctx.move_to_top(r.response.layer_id);
        let h = r.inner;
        if (h - last_h).abs() > 0.5 {
            ctx.data_mut(|d| d.insert_temp(hid, h));
            ctx.request_repaint();
        }
        keep
    }

    fn menu_item(ui: &mut Ui, icon: &str, label: &str, th: &Theme) -> bool {
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
        if resp.is_pointer_button_down_on() || resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(10), th.card());
        }
        ui.painter().text(egui::pos2(rect.min.x + 18.0, rect.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(18.0), th.text());
        let font = FontId::proportional(15.5);
        let label = w::elide(ui, label, &font, rect.width() - 52.0);
        ui.painter().text(egui::pos2(rect.min.x + 44.0, rect.center().y), Align2::LEFT_CENTER, label, font, th.text());
        resp.clicked()
    }

    pub fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dlg) = self.dialog.take() else { return };
        // Animación de apertura; además se repinta unos cuadros al abrir para que la hoja
        // siempre termine de acomodarse (en Android sólo se dibuja cuando hay eventos).
        let dur = self.s.dur(0.26);
        let el = self.dialog_at.elapsed().as_secs_f32();
        let t = if dur > 0.0 { w::ease(el / dur) } else { 1.0 };
        ctx.data_mut(|d| d.insert_temp(egui::Id::new("sheet_anim"), t));
        if el < dur.max(0.4) {
            ctx.request_repaint();
        }
        let th = self.th();
        let mut keep = true;
        let mut next: Option<Dialog> = None;
        match dlg {
            Dialog::ConfirmDelete(paths) => {
                let n = paths.len();
                let title = if n == 1 { format!("¿Eliminar «{}»?", util::file_name(&paths[0])) } else { format!("¿Eliminar {n} elementos?") };
                keep = Self::sheet(ctx, &th, &title, |ui| {
                    ui.label(RichText::new("Se borrarán para siempre (no van a una papelera).").color(th.weak()));
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let half = (ui.available_width() - 8.0) / 2.0;
                        ui.allocate_ui(vec2(half, 46.0), |ui| {
                            if w::secondary(ui, "Cancelar", true, &th).clicked() {
                                keep = false;
                            }
                        });
                        ui.allocate_ui(vec2(half, 46.0), |ui| {
                            let red = th.danger();
                            if w::primary(ui, "Eliminar", true, &red).clicked() {
                                keep = false;
                                self.delete_now(paths.clone());
                            }
                        });
                    });
                }) && keep;
                if keep {
                    next = Some(Dialog::ConfirmDelete(paths));
                }
            }
            Dialog::ItemMenu(path) => {
                let name = util::file_name(&path);
                // Se consulta el disco una sola vez por apertura, no en cada cuadro.
                let (is_dir, is_arch) = w::memo(ctx, "item", (&path, self.dialog_at), || {
                    let d = path.is_dir();
                    (d, !d && crate::archive::kind_of(&path).is_some())
                });
                let mut chosen: Option<&str> = None;
                keep = Self::sheet(ctx, &th, &name, |ui| {
                    let mut items: Vec<(&str, &str)> = Vec::new();
                    if is_dir {
                        items.push(("🗀", "Abrir"));
                        items.push(("🗗", "Abrir en nueva pestaña"));
                    } else {
                        items.push(("↗", "Abrir"));
                        items.push(("☰", "Abrir con…"));
                    }
                    if is_arch {
                        items.push(("👁", "Ver contenido"));
                        items.push(("📤", "Extraer…"));
                    }
                    items.extend([("📋", "Copiar"), ("✂", "Cortar"), ("✏", "Renombrar"), ("📦", "Comprimir"), ("📡", "Enviar a otro dispositivo")]);
                    if !is_dir {
                        items.push(("🔗", "Compartir"));
                    }
                    items.extend([("ℹ", "Propiedades"), ("📝", "Copiar ruta"), ("🗑", "Eliminar")]);
                    for (i, l) in items {
                        if Self::menu_item(ui, i, l, &th) {
                            chosen = Some(l);
                        }
                    }
                });
                if let Some(c) = chosen {
                    keep = false;
                    let v = vec![path.clone()];
                    let parent = path.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| self.cwd());
                    match c {
                        "Abrir" => self.open_entry(ctx, &path, is_dir),
                        "Abrir en nueva pestaña" => self.new_tab(ctx, path.clone()),
                        "Abrir con…" => platform::open_file(&path, true),
                        "Ver contenido" => {
                            self.view_archive(path.clone(), String::new());
                            next = self.dialog.take();
                        }
                        "Extraer…" => {
                            self.open_extract(path.clone());
                            next = self.dialog.take();
                        }
                        "Copiar" => self.set_clip(v, false),
                        "Cortar" => self.set_clip(v, true),
                        "Renombrar" => self.ask(PromptKind::Rename(path.clone()), "Renombrar", &name, "Nuevo nombre", false),
                        "Comprimir" => {
                            self.open_compress(v, parent);
                            next = self.dialog.take();
                        }
                        "Enviar a otro dispositivo" => self.send_paths(ctx, v),
                        "Compartir" => platform::share_files(&v),
                        "Propiedades" => {
                            self.props(v, ctx);
                            next = self.dialog.take();
                        }
                        "Copiar ruta" => {
                            platform::copy_text(&path.to_string_lossy());
                            self.toast("Ruta copiada");
                        }
                        "Eliminar" => next = Some(Dialog::ConfirmDelete(v)),
                        _ => {}
                    }
                } else if keep {
                    next = Some(Dialog::ItemMenu(path));
                }
            }
            Dialog::MoreMenu(paths) => {
                let mut chosen: Option<&str> = None;
                let (one_arch, all_files) = w::memo(ctx, "more", (paths.len(), &paths[0], self.dialog_at), || {
                    (
                        paths.len() == 1 && !paths[0].is_dir() && crate::archive::kind_of(&paths[0]).is_some(),
                        paths.iter().all(|p| p.is_file()),
                    )
                });
                keep = Self::sheet(ctx, &th, &format!("{} elemento{}", paths.len(), if paths.len() == 1 { "" } else { "s" }), |ui| {
                    let mut items = vec![];
                    if all_files {
                        items.push(("🔗", "Compartir"));
                    }
                    if one_arch {
                        items.push(("📤", "Extraer…"));
                    }
                    if paths.len() == 1 {
                        items.push(("☰", "Abrir con…"));
                    }
                    items.extend([("ℹ", "Propiedades"), ("🔀", "Invertir selección")]);
                    for (i, l) in items {
                        if Self::menu_item(ui, i, l, &th) {
                            chosen = Some(l);
                        }
                    }
                });
                if let Some(c) = chosen {
                    keep = false;
                    match c {
                        "Compartir" => platform::share_files(&paths),
                        "Extraer…" => {
                            self.open_extract(paths[0].clone());
                            next = self.dialog.take();
                        }
                        "Abrir con…" => platform::open_file(&paths[0], true),
                        "Propiedades" => {
                            self.props(paths.clone(), ctx);
                            next = self.dialog.take();
                        }
                        "Invertir selección" => {
                            // Sobre lo que se ve: resultados de Buscar, de la carpeta, o el listado.
                            let invert = |shown: &[fsops::Entry], sel: &std::collections::BTreeSet<PathBuf>| shown.iter().map(|e| &e.path).filter(|p| !sel.contains(*p)).cloned().collect();
                            if self.page == Page::Search {
                                self.search.sel = invert(&self.search.results, &self.search.sel);
                            } else {
                                let t = &mut self.tabs[self.cur];
                                t.sel = invert(t.find.as_ref().map_or(&t.entries, |f| &f.results), &t.sel);
                            }
                        }
                        _ => {}
                    }
                } else if keep {
                    next = Some(Dialog::MoreMenu(paths));
                }
            }
            Dialog::View => {
                let mut changed = false;
                let mut resized = false;
                let cur = self.s.view;
                let mut size = self.s.icon_size;
                keep = Self::sheet(ctx, &th, "Vista", |ui| {
                    let opts = [
                        (ViewMode::Details, "Nombre, tamaño y fecha en dos líneas"),
                        (ViewMode::Compact, "Una línea por elemento: caben muchos más"),
                        (ViewMode::Icons, "Cuadrícula con iconos grandes"),
                    ];
                    for (v, desc) in opts {
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::click());
                        let on = cur == v;
                        let p = ui.painter();
                        if on {
                            w::grad_rect(p, rect, th.rs(0.8), th.soft_accent(), th.soft_accent2(), 0.0);
                        } else if resp.is_pointer_button_down_on() {
                            p.rect_filled(rect, th.rs(0.8), th.card());
                        }
                        let ic = egui::Rect::from_center_size(egui::pos2(rect.min.x + 30.0, rect.center().y), vec2(38.0, 38.0));
                        if on {
                            w::theme_grad(p, ic, CornerRadius::same(12), &th, 45.0);
                        } else {
                            p.rect_filled(ic, CornerRadius::same(12), th.card());
                        }
                        w::paint_glyph(p, ic.center(), v.glyph(), if on { Color32::WHITE } else { th.text() }, 18.0);
                        p.text(egui::pos2(rect.min.x + 60.0, rect.min.y + 19.0), Align2::LEFT_CENTER, v.label(), FontId::proportional(16.0), th.text());
                        p.text(egui::pos2(rect.min.x + 60.0, rect.min.y + 40.0), Align2::LEFT_CENTER, desc, FontId::proportional(12.5), th.weak());
                        if resp.clicked() && !on {
                            self.s.view = v;
                            changed = true;
                        }
                    }
                    if self.s.view == ViewMode::Icons {
                        ui.add_space(6.0);
                        if w::slider_row(ui, "Tamaño de los iconos", &mut size, 72.0..=150.0, |v| format!("{:.0}", v), &th) {
                            resized = true;
                        }
                    }
                });
                if resized {
                    self.s.icon_size = size;
                    self.save_pending = true;
                }
                if changed {
                    for t in &mut self.tabs {
                        t.loaded_at = std::time::Instant::now();
                    }
                    self.search.at = std::time::Instant::now();
                    self.save();
                }
                if keep {
                    next = Some(Dialog::View);
                }
            }
            Dialog::Sort => {
                let mut s = self.s.sort;
                let mut changed = false;
                keep = Self::sheet(ctx, &th, "Ordenar por", |ui| {
                    for k in SortKey::ALL {
                        let on = s.key == k;
                        let label = if on { format!("{}  {}", k.label(), if s.asc { "⏶" } else { "⏷" }) } else { k.label().to_string() };
                        if Self::menu_item(ui, if on { "⏺" } else { "○" }, &label, &th) {
                            if on {
                                s.asc = !s.asc;
                            } else {
                                s.key = k;
                                s.asc = matches!(k, SortKey::Name | SortKey::Type);
                            }
                            changed = true;
                        }
                    }
                    ui.separator();
                    let mut asc = s.asc;
                    if w::toggle_row(ui, "Orden ascendente", &mut asc, &th) {
                        s.asc = asc;
                        changed = true;
                    }
                    let mut ff = s.folders_first;
                    if w::toggle_row(ui, "Carpetas primero", &mut ff, &th) {
                        s.folders_first = ff;
                        changed = true;
                    }
                });
                if changed {
                    self.s.sort = s;
                    for t in &mut self.tabs {
                        fsops::sort_entries(&mut t.entries, s);
                        if let Some(f) = &mut t.find {
                            fsops::sort_entries(&mut f.results, s);
                        }
                    }
                    self.save();
                }
                if keep {
                    next = Some(Dialog::Sort);
                }
            }
            Dialog::Roots => {
                let mut go: Option<PathBuf> = None;
                let roots = self.roots.clone();
                let bookmarks = self.s.bookmarks.clone();
                // Espacio libre y carpetas comunes: se consultan una vez por apertura.
                let places: std::sync::Arc<Vec<(&'static str, String, PathBuf)>> = w::memo(ctx, "roots", (&roots, self.dialog_at), || {
                    let mut v = Vec::new();
                    for (label, p) in &roots {
                        let space = fsops::disk_space(p).map(|(_, f)| format!("  ·  {} libres", util::human_size(f))).unwrap_or_default();
                        let label = if label.starts_with("Almacenamiento interno") { "Interno" } else { label };
                        v.push(("💾", format!("{label}{space}"), p.clone()));
                    }
                    let base = roots.first().map(|r| r.1.clone()).unwrap_or_default();
                    for (icon, name) in [("⬇", "Download"), ("📷", "DCIM"), ("🖼", "Pictures"), ("🎬", "Movies"), ("🎵", "Music"), ("📄", "Documents")] {
                        let p = base.join(name);
                        if p.is_dir() {
                            v.push((icon, name.to_string(), p));
                        }
                    }
                    std::sync::Arc::new(v)
                });
                keep = Self::sheet(ctx, &th, "Ir a", |ui| {
                    for (icon, label, p) in places.iter() {
                        if Self::menu_item(ui, icon, label, &th) {
                            go = Some(p.clone());
                        }
                    }
                    if !bookmarks.is_empty() {
                        w::section_title(ui, "Favoritos", &th);
                        for b in &bookmarks {
                            if Self::menu_item(ui, "★", &util::file_name(b), &th) {
                                go = Some(b.clone());
                            }
                        }
                    }
                });
                if let Some(p) = go {
                    keep = false;
                    self.navigate(ctx, p);
                } else if keep {
                    next = Some(Dialog::Roots);
                }
            }
            Dialog::FolderMenu => {
                let cwd = self.cwd();
                let fav = self.s.bookmarks.contains(&cwd);
                let mut chosen: Option<&str> = None;
                let hidden = self.s.show_hidden;
                keep = Self::sheet(ctx, &th, "Esta carpeta", |ui| {
                    let items = [
                        ("🗀", "Nueva carpeta"),
                        ("📄", "Nuevo archivo"),
                        ("☑", "Seleccionar todo"),
                        ("⟳", "Actualizar"),
                        (if hidden { "🙈" } else { "👁" }, if hidden { "Ocultar archivos ocultos" } else { "Mostrar archivos ocultos" }),
                        (if fav { "☆" } else { "★" }, if fav { "Quitar de favoritos" } else { "Agregar a favoritos" }),
                        ("⌨", "Ir a una ruta…"),
                        ("🗗", "Duplicar pestaña"),
                        ("ℹ", "Propiedades"),
                    ];
                    for (i, l) in items {
                        if Self::menu_item(ui, i, l, &th) {
                            chosen = Some(l);
                        }
                    }
                });
                if let Some(c) = chosen {
                    keep = false;
                    match c {
                        "Nueva carpeta" => self.ask(PromptKind::NewFolder(cwd.clone()), "Nueva carpeta", "", "Nombre", false),
                        "Nuevo archivo" => self.ask(PromptKind::NewFile(cwd.clone()), "Nuevo archivo", "nuevo.txt", "Nombre", false),
                        "Seleccionar todo" => {
                            let t = &mut self.tabs[self.cur];
                            t.sel = t.find.as_ref().map_or(&t.entries, |f| &f.results).iter().map(|e| e.path.clone()).collect();
                        }
                        "Actualizar" => self.reload_tab(ctx),
                        "Ocultar archivos ocultos" | "Mostrar archivos ocultos" => {
                            self.s.show_hidden = !self.s.show_hidden;
                            self.reload_all(ctx);
                            self.save();
                        }
                        "Agregar a favoritos" => {
                            self.s.bookmarks.push(cwd.clone());
                            self.save();
                        }
                        "Quitar de favoritos" => {
                            self.s.bookmarks.retain(|b| b != &cwd);
                            self.save();
                        }
                        "Ir a una ruta…" => self.ask(PromptKind::GoTo, "Ir a", &cwd.to_string_lossy(), "/storage/emulated/0/…", false),
                        "Duplicar pestaña" => self.new_tab(ctx, cwd.clone()),
                        "Propiedades" => {
                            self.props(vec![cwd.clone()], ctx);
                            next = self.dialog.take();
                        }
                        _ => {}
                    }
                } else if keep {
                    next = Some(Dialog::FolderMenu);
                }
            }
            Dialog::Compress(mut d) => {
                let mut go = false;
                let mut ask_name = false;
                let mut ask_pw = false;
                keep = Self::sheet(ctx, &th, "Comprimir", |ui| {
                    let n = d.paths.len();
                    ui.label(RichText::new(format!("{n} elemento{} · se guarda en «{}»", if n == 1 { "" } else { "s" }, util::file_name(&d.out_dir))).color(th.weak()));
                    ui.add_space(6.0);
                    if w::secondary(ui, &format!("✏  {}.{}", d.name, d.fmt.ext()), true, &th).clicked() {
                        ask_name = true;
                    }
                    w::section_title(ui, "Formato", &th);
                    ui.horizontal_wrapped(|ui| {
                        for f in Format::ALL {
                            if w::pill(ui, f.label(), d.fmt == f, &th).clicked() {
                                d.fmt = f;
                            }
                        }
                    });
                    ui.label(RichText::new("RAR sólo se puede extraer: el formato es cerrado y no se permite crearlo fuera de WinRAR.").size(12.0).color(th.weak()));
                    w::section_title(ui, "Nivel", &th);
                    ui.horizontal_wrapped(|ui| {
                        for l in Level::ALL {
                            if w::pill(ui, l.label(), d.level == l, &th).clicked() {
                                d.level = l;
                            }
                        }
                    });
                    if d.fmt.supports_password() {
                        w::section_title(ui, "Contraseña (opcional)", &th);
                        let shown = if d.password.is_empty() { "Sin contraseña".to_string() } else { "•".repeat(d.password.chars().count().min(12)) };
                        if w::secondary(ui, &format!("🔒  {shown}"), true, &th).clicked() {
                            ask_pw = true;
                        }
                    }
                    ui.add_space(10.0);
                    if w::primary(ui, "Comprimir", true, &th).clicked() {
                        go = true;
                    }
                });
                if ask_name {
                    let name = d.name.clone();
                    self.ask(PromptKind::CompressName, "Nombre del archivo", &name, "Nombre (sin extensión)", false);
                }
                if ask_pw {
                    self.ask(PromptKind::CompressPassword, "Contraseña", "", "Vacío = sin contraseña", true);
                }
                if go {
                    self.do_compress(&d);
                    keep = false;
                }
                if keep {
                    next = Some(Dialog::Compress(d));
                }
            }
            Dialog::Extract(mut d) => {
                let mut go = false;
                let mut ask_pw = false;
                let mut view = false;
                let into = crate::archive::default_extract_dir(&d.archive);
                keep = Self::sheet(ctx, &th, &format!("Extraer {}", util::file_name(&d.archive)), |ui| {
                    if Self::menu_item(ui, if d.into_folder { "⏺" } else { "○" }, &format!("En una carpeta nueva «{}»", util::file_name(&into)), &th) {
                        d.into_folder = true;
                    }
                    if Self::menu_item(ui, if !d.into_folder { "⏺" } else { "○" }, "Aquí mismo", &th) {
                        d.into_folder = false;
                    }
                    let shown = if d.password.is_empty() { "Sin contraseña".to_string() } else { "•".repeat(d.password.chars().count().min(12)) };
                    if w::secondary(ui, &format!("🔒  {shown}"), true, &th).clicked() {
                        ask_pw = true;
                    }
                    ui.add_space(6.0);
                    if w::secondary(ui, "👁  Ver contenido", true, &th).clicked() {
                        view = true;
                    }
                    ui.add_space(6.0);
                    if w::primary(ui, "Extraer", true, &th).clicked() {
                        go = true;
                    }
                });
                if ask_pw {
                    self.ask(PromptKind::ExtractPassword, "Contraseña del archivo", "", "Contraseña", true);
                }
                if go {
                    self.do_extract(&d);
                    keep = false;
                } else if view {
                    let (a, pw) = (d.archive.clone(), d.password.clone());
                    self.view_archive(a, pw);
                    next = self.dialog.take();
                    keep = false;
                }
                if keep {
                    next = Some(Dialog::Extract(d));
                }
            }
            Dialog::Props { paths, size, rx } => {
                keep = Self::sheet(ctx, &th, "Propiedades", |ui| {
                    let row = |ui: &mut Ui, k: &str, v: &str| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(RichText::new(k).color(th.weak()).size(13.5));
                            ui.label(RichText::new(v).size(14.5));
                        });
                    };
                    if paths.len() == 1 {
                        let p = &paths[0];
                        let meta = std::fs::metadata(p).ok();
                        row(ui, "Nombre", &util::file_name(p));
                        row(ui, "Ubicación", &p.parent().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default());
                        let kind = if p.is_dir() { "Carpeta".to_string() } else {
                            let e = util::ext_of(&util::file_name(p));
                            format!("{} ({})", Kind::of_ext(&e).label(), if e.is_empty() { "sin extensión".into() } else { e.to_uppercase() })
                        };
                        row(ui, "Tipo", &kind);
                        if let Some(m) = &meta {
                            row(ui, "Modificado", &util::fmt_time(m.modified().ok()));
                            row(ui, "Creado", &util::fmt_time(m.created().ok()));
                            use std::os::unix::fs::PermissionsExt;
                            row(ui, "Permisos", &format!("{:o}", m.permissions().mode() & 0o777));
                        }
                    } else {
                        row(ui, "Elementos", &paths.len().to_string());
                    }
                    match size {
                        Some((b, f)) => row(ui, "Tamaño", &format!("{} ({} bytes) en {} archivo{}", util::human_size(b), b, f, if f == 1 { "" } else { "s" })),
                        None => {
                            ui.horizontal(|ui| {
                                w::spinner(ui);
                                ui.label("Calculando tamaño…");
                            });
                        }
                    }
                    if paths.len() == 1 && paths[0].is_dir() {
                        if let Some((t, f)) = fsops::disk_space(&paths[0]) {
                            row(ui, "Unidad", &format!("{} libres de {}", util::human_size(f), util::human_size(t)));
                        }
                    }
                });
                if keep {
                    next = Some(Dialog::Props { paths, size, rx });
                }
            }
            Dialog::ArchiveView { archive, items, rx, password } => {
                let mut extract = false;
                let mut ask_pw = false;
                keep = Self::sheet(ctx, &th, &util::file_name(&archive), |ui| {
                    match &items {
                        None => {
                            ui.horizontal(|ui| {
                                w::spinner(ui);
                                ui.label("Leyendo el contenido…");
                            });
                        }
                        Some(Ok(v)) => {
                            let total: u64 = v.iter().map(|i| i.size).sum();
                            ui.label(RichText::new(format!("{} elementos · {} sin comprimir", v.len(), util::human_size(total))).color(th.weak()));
                            ui.add_space(4.0);
                            if w::primary(ui, "Extraer…", true, &th).clicked() {
                                extract = true;
                            }
                            ui.add_space(6.0);
                            // Se reserva el alto de toda la lista y sólo se dibuja lo que se ve.
                            const H: f32 = 34.0;
                            let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), H * v.len() as f32), Sense::hover());
                            let clip = ui.clip_rect().intersect(all);
                            let a = (((clip.min.y - all.min.y) / H).max(0.0) as usize).min(v.len());
                            let b = (((clip.max.y - all.min.y) / H).ceil().max(0.0) as usize).clamp(a, v.len());
                            let (nf, sf) = (FontId::proportional(14.0), FontId::proportional(12.5));
                            for (i, it) in v[a..b].iter().enumerate() {
                                let y = all.min.y + H * ((a + i) as f32 + 0.5);
                                let p = ui.painter();
                                p.text(egui::pos2(all.min.x + 9.0, y), Align2::CENTER_CENTER, if it.is_dir { "🗀" } else { "📄" }, FontId::proportional(15.0), th.text());
                                let name = w::elide(ui, &it.name, &nf, all.width() - 106.0);
                                p.text(egui::pos2(all.min.x + 26.0, y), Align2::LEFT_CENTER, name, nf.clone(), th.text());
                                if !it.is_dir {
                                    p.text(egui::pos2(all.max.x, y), Align2::RIGHT_CENTER, util::human_size(it.size), sf.clone(), th.weak());
                                }
                            }
                        }
                        Some(Err(e)) => {
                            ui.label(RichText::new(e).color(Color32::from_rgb(0xE5, 0x73, 0x73)));
                            if e.contains("contraseña") && w::secondary(ui, "🔒 Escribir contraseña", true, &th).clicked() {
                                ask_pw = true;
                            }
                            if w::secondary(ui, "Abrir con otra app", true, &th).clicked() {
                                platform::open_file(&archive, true);
                            }
                        }
                    }
                });
                if ask_pw {
                    self.ask(PromptKind::ArchivePassword, "Contraseña del archivo", "", "Contraseña", true);
                }
                if extract {
                    keep = false;
                    next = Some(Dialog::Extract(crate::app::ExtractDlg { archive: archive.clone(), password: password.clone(), into_folder: true }));
                }
                if keep {
                    next = Some(Dialog::ArchiveView { archive, items, rx, password });
                }
            }
            Dialog::Incoming => {
                let files = self.incoming.clone();
                let cwd = self.cwd();
                let mut action: Option<&str> = None;
                let busy = platform::incoming_busy();
                let (total, is_arch) = w::memo(ctx, "incoming", (&files, self.dialog_at), || {
                    let total: u64 = files.iter().filter_map(|p| std::fs::metadata(p).ok()).map(|m| m.len()).sum();
                    (total, files.len() == 1 && crate::archive::kind_of(&files[0]).is_some())
                });
                keep = Self::sheet(ctx, &th, "Archivos compartidos contigo", |ui| {
                    ui.label(RichText::new(format!("{} archivo{} · {}", files.len(), if files.len() == 1 { "" } else { "s" }, util::human_size(total))).color(th.weak()));
                    if busy {
                        ui.horizontal(|ui| {
                            w::spinner(ui);
                            ui.label("Recibiendo de la otra app…");
                        });
                    }
                    for f in files.iter().take(8) {
                        ui.label(RichText::new(format!("• {}", util::file_name(f))).size(14.0));
                    }
                    if files.len() > 8 {
                        ui.label(RichText::new(format!("… y {} más", files.len() - 8)).color(th.weak()));
                    }
                    ui.add_space(8.0);
                    ui.label(RichText::new(format!("Carpeta actual: {}", crate::ui_pages::shorten_root(&cwd.to_string_lossy(), &self.roots))).size(13.0).color(th.weak()));
                    if w::primary(ui, "Guardar en la carpeta actual", true, &th).clicked() {
                        action = Some("here");
                    }
                    ui.add_space(4.0);
                    if w::secondary(ui, "Elegir otra carpeta…", true, &th).clicked() {
                        action = Some("choose");
                    }
                    if is_arch {
                        ui.add_space(4.0);
                        if w::secondary(ui, "📤 Extraer en la carpeta actual", true, &th).clicked() {
                            action = Some("extract");
                        }
                    }
                    ui.add_space(4.0);
                    if w::secondary(ui, "Descartar", true, &th).clicked() {
                        action = Some("discard");
                    }
                });
                match action {
                    Some("here") => {
                        self.clip = Some(crate::app::Clip { paths: files, cut: true });
                        self.paste_into(cwd);
                        self.incoming.clear();
                        keep = false;
                    }
                    Some("choose") => {
                        // Se usa el portapapeles: el usuario navega y toca «Pegar aquí».
                        self.clip = Some(crate::app::Clip { paths: files, cut: true });
                        self.incoming.clear();
                        self.toast("Ve a la carpeta donde lo quieres y toca «Pegar aquí»");
                        keep = false;
                    }
                    Some("extract") => {
                        let a = files[0].clone();
                        let dest = util::unique_path(&cwd, &{
                            let n = util::file_name(&a);
                            let e = util::ext_of(&n);
                            if e.is_empty() { n } else { n[..n.len() - e.len() - 1].to_string() }
                        });
                        self.jobs.spawn(format!("Extrayendo {}", util::file_name(&a)), move |j| {
                            let r = crate::archive::extract(&a, &dest, None, j);
                            let _ = std::fs::remove_file(&a);
                            r
                        });
                        self.incoming.clear();
                        keep = false;
                    }
                    Some("discard") => {
                        for f in &files {
                            let _ = std::fs::remove_file(f);
                        }
                        self.incoming.clear();
                        keep = false;
                    }
                    _ => {}
                }
                if keep {
                    next = Some(Dialog::Incoming);
                }
            }
        }
        if !keep && next.is_none() {
            self.dialog = None;
        } else {
            self.dialog = next;
        }
        let _ = Page::Files;
    }
}

pub fn _unused(_: &Path) {}


/// Datos para dibujar una lista de archivos (Archivos y Buscar).
pub(crate) struct ListParams<'a> {
    pub list: &'a [crate::fsops::Entry],
    pub sel: &'a std::collections::BTreeSet<PathBuf>,
    pub salt: egui::Id,
    pub since: std::time::Instant,
    pub scroll_top: bool,
    pub footer: Option<String>,
    pub sub: &'a dyn Fn(&crate::fsops::Entry) -> Option<String>,
    /// Carpeta que se está "presionando" (animación de tecla) y desde cuándo.
    pub press: Option<(&'a Path, std::time::Instant)>,
}

/// Duración de la animación de tecla.
pub(crate) const PRESS_SECS: f32 = 0.16;

/// Hundimiento de la tecla: 0 = arriba, 1 = hasta el fondo. Baja rápido y sube con rebote.
fn press_depth(t: f32) -> f32 {
    if t < 0.35 {
        w::ease(t / 0.35)
    } else {
        1.0 - w::ease_back((t - 0.35) / 0.65)
    }
}

fn press_transform(rect: egui::Rect, depth: f32) -> egui::emath::TSTransform {
    let s = 1.0 - 0.07 * depth;
    let c = rect.center().to_vec2();
    egui::emath::TSTransform::new(c * (1.0 - s) + vec2(0.0, 3.0 * depth), s)
}

/// Dibuja la lista en la vista elegida (Detalles, Compacta o Iconos), con miniaturas,
/// la animación de entrada y la de tecla. Devuelve el elemento tocado.
pub(crate) fn render_entries(
    ui: &mut Ui,
    thumbs: &mut crate::thumbs::Thumbs,
    s: &crate::app::Settings,
    th: &Theme,
    p: ListParams,
) -> Option<(usize, w::RowResp)> {
    let n = p.list.len();
    let sel_mode = !p.sel.is_empty();
    let mut sa = egui::ScrollArea::vertical().id_salt(p.salt).auto_shrink([false, false]);
    if p.scroll_top {
        sa = sa.vertical_scroll_offset(0.0);
    }
    let view = s.view;
    let dur = s.dur(0.42);
    let width = ui.available_width();
    let (row_h, cols) = match view {
        ViewMode::Details => (w::ROW_H, 1usize),
        ViewMode::Compact => (w::COMPACT_H, 1usize),
        ViewMode::Icons => {
            let cols = ((width / s.icon_size.clamp(72.0, 160.0)).floor() as usize).max(2);
            let cw = width / cols as f32;
            (cw * 0.62 + 44.0, cols)
        }
    };
    let rows = n.div_ceil(cols);
    let since = p.since;
    // "Pop" de entrada: cada elemento aparece un poco después del anterior, crece con un
    // pequeño rebote y sube unos píxeles.
    let pop_t = |ui: &Ui, k: usize| -> f32 {
        if dur <= 0.0 {
            return 1.0;
        }
        let el = since.elapsed().as_secs_f32() - k as f32 * dur * 0.11;
        if el < dur {
            ui.ctx().request_repaint();
        }
        (el / dur).clamp(0.0, 1.0)
    };
    let press = p.press.map(|(path, at)| {
        let t = (at.elapsed().as_secs_f32() / s.dur(PRESS_SECS).max(0.01)).clamp(0.0, 1.0);
        (path, press_depth(t))
    });
    if press.is_some() {
        ui.ctx().request_repaint();
    }
    let depth_of = |path: &Path| press.filter(|(pp, _)| *pp == path).map(|x| x.1).unwrap_or(0.0);
    let mut action = None;
    // `show_rows` suma el espacio entre filas de *este* ui. Si no es cero aquí, calcula filas de 68 px
    // cuando miden 60: la lista brincaba al desplazarse y quedaba un hueco abajo.
    ui.spacing_mut().item_spacing.y = 0.0;
    sa.show_rows(ui, row_h, rows + if p.footer.is_some() { 1 } else { 0 }, |ui, range| {
        let first = range.start;
        for row in range {
            if row == rows {
                if let Some(f) = &p.footer {
                    ui.allocate_ui(vec2(ui.available_width(), row_h), |ui| {
                        ui.centered_and_justified(|ui| {
                            ui.label(RichText::new(f).size(12.5).color(th.weak()));
                        });
                    });
                }
                continue;
            }
            let k = row.saturating_sub(first);
            match view {
                ViewMode::Details | ViewMode::Compact => {
                    let e = &p.list[row];
                    let pt = pop_t(ui, k);
                    let rect = egui::Rect::from_min_size(ui.cursor().min, vec2(width, row_h));
                    let thumb = thumbs.get(ui.ctx(), e);
                    let sel = p.sel.contains(&e.path);
                    let sub = (p.sub)(e);
                    let depth = depth_of(&e.path);
                    let tf = press_transform(rect, depth) * w::pop_transform(rect, pt, 0.86, 22.0);
                    let r = ui
                        .with_visual_transform(tf, |ui| {
                            ui.multiply_opacity(w::ease((pt * 1.8).min(1.0)));
                            if depth > 0.0 {
                                // la "tecla" se ilumina mientras está hundida
                                let hl = rect.shrink2(vec2(4.0, 1.0));
                                w::grad_rect(ui.painter(), hl, th.rs(0.75), w::with_alpha(th.accent, (140.0 * depth) as u8), w::with_alpha(th.g2(), (140.0 * depth) as u8), 0.0);
                            }
                            if view == ViewMode::Details {
                                w::file_row(ui, e, sel, sel_mode, sub.as_deref(), thumb, th)
                            } else {
                                w::compact_row(ui, e, sel, sel_mode, thumb, th)
                            }
                        })
                        .inner;
                    if r.open || r.toggle || r.menu {
                        action = Some((row, r));
                    }
                }
                ViewMode::Icons => {
                    let (rect, _) = ui.allocate_exact_size(vec2(width, row_h), egui::Sense::hover());
                    let cw = width / cols as f32;
                    for c in 0..cols {
                        let i = row * cols + c;
                        if i >= n {
                            break;
                        }
                        let cell = egui::Rect::from_min_size(rect.min + vec2(c as f32 * cw, 0.0), vec2(cw, row_h));
                        let e = &p.list[i];
                        let thumb = thumbs.get(ui.ctx(), e);
                        let pt = pop_t(ui, k * cols / 2 + c);
                        let depth = depth_of(&e.path);
                        let tf = press_transform(cell, depth) * w::pop_transform(cell, pt, 0.45, 16.0);
                        let r = ui
                            .with_visual_transform(tf, |ui| {
                                ui.multiply_opacity(w::ease((pt * 1.8).min(1.0)));
                                if depth > 0.0 {
                                    w::grad_rect(ui.painter(), cell.shrink(3.0), th.rs(0.9), w::with_alpha(th.accent, (140.0 * depth) as u8), w::with_alpha(th.g2(), (140.0 * depth) as u8), 45.0);
                                }
                                w::grid_cell(ui, e, p.sel.contains(&e.path), sel_mode, cell, thumb, th)
                            })
                            .inner;
                        if r.open || r.toggle || r.menu {
                            action = Some((i, r));
                        }
                    }
                }
            }
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Al desplazarse, la primera fila visible debe corresponder al desplazamiento real y las
    /// filas deben cubrir toda la pantalla.
    #[test]
    fn scroll_matches_row_height() {
        let ctx = egui::Context::default();
        let now = std::time::SystemTime::now();
        let list: Vec<fsops::Entry> = (0..200)
            .map(|i| fsops::Entry {
                name: format!("{i}"),
                path: PathBuf::from(format!("/{i}")),
                is_dir: false,
                is_link: false,
                size: 1,
                modified: Some(now),
                created: None,
                ext: String::new(),
                kind: Kind::Other,
                hidden: false,
                children: None,
            })
            .collect();
        let s = crate::app::Settings { view: ViewMode::Compact, animations: false, ..Default::default() };
        let (h, th) = (640.0, Theme::default());
        let mut thumbs = crate::thumbs::Thumbs::default();
        let sel = Default::default();
        let seen = std::cell::RefCell::new(Vec::<usize>::new());
        for frame in 0..90 {
            seen.borrow_mut().clear();
            let mut events = vec![egui::Event::PointerMoved(egui::pos2(100.0, 100.0))];
            if frame == 3 {
                events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -2222.0), modifiers: Default::default(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Unknown });
            }
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(360.0, h))),
                time: Some(frame as f64 / 60.0),
                events,
                ..Default::default()
            };
            let sub = |e: &fsops::Entry| {
                seen.borrow_mut().push(e.name.parse().unwrap());
                None
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0); // como en la app
                let p = ListParams { list: &list, sel: &sel, salt: egui::Id::new("t"), since: std::time::Instant::now(), scroll_top: false, footer: None, sub: &sub, press: None };
                render_entries(ui, &mut thumbs, &s, &th, p);
            });
            out.textures_delta.clear();
        }
        let seen = seen.into_inner();
        assert_eq!(seen[0], (2222.0 / w::COMPACT_H) as usize, "primera fila visible");
        assert!((seen.len() - 1) as f32 * w::COMPACT_H >= h, "queda un hueco abajo: {} filas", seen.len());
    }
}
