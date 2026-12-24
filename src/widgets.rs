//! Piezas de interfaz: tema con degradados, iconos dibujados, filas/celdas de archivo,
//! botones, tarjetas, anillos de progreso y animaciones.

use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Stroke, Ui};

use crate::fsops::Entry;
use crate::thumbs::ThumbView;
use crate::util::{self, Kind};

pub const ROW_H: f32 = 60.0;
pub const COMPACT_H: f32 = 44.0;

#[derive(Clone)]
pub struct Theme {
    /// Primer color del degradado (acento principal).
    pub accent: Color32,
    /// Segundo color del degradado.
    pub accent2: Color32,
    pub dark: bool,
    /// Negro puro (pantallas AMOLED).
    pub amoled: bool,
    /// Redondez de tarjetas y botones.
    pub radius: f32,
    /// Degradados activados.
    pub gradients: bool,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            accent: Color32::from_rgb(0x3B, 0x8B, 0xFF),
            accent2: Color32::from_rgb(0x8E, 0x4D, 0xFF),
            dark: true,
            amoled: false,
            radius: 14.0,
            gradients: true,
        }
    }
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()), f(a.a(), b.a()))
}

pub fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

impl Theme {
    pub fn with_accent(&self, c: Color32) -> Theme {
        Theme { accent: c, accent2: mix(c, Color32::BLACK, 0.25), ..self.clone() }
    }
    pub fn danger(&self) -> Theme {
        Theme { accent: Color32::from_rgb(0xF2, 0x4B, 0x5A), accent2: Color32::from_rgb(0xD0, 0x2B, 0x6B), ..self.clone() }
    }
    pub fn r(&self) -> CornerRadius {
        CornerRadius::same(self.radius.round().clamp(0.0, 40.0) as u8)
    }
    pub fn rs(&self, k: f32) -> CornerRadius {
        CornerRadius::same((self.radius * k).round().clamp(0.0, 60.0) as u8)
    }
    /// Segundo color efectivo (igual al primero si los degradados están apagados).
    pub fn g2(&self) -> Color32 {
        if self.gradients { self.accent2 } else { self.accent }
    }
    pub fn text(&self) -> Color32 {
        if self.dark { Color32::from_gray(236) } else { Color32::from_rgb(0x1A, 0x1B, 0x22) }
    }
    pub fn weak(&self) -> Color32 {
        if self.dark { Color32::from_gray(150) } else { Color32::from_gray(105) }
    }
    /// Fondo con un tinte muy leve del color del tema.
    pub fn bg(&self) -> Color32 {
        if self.dark {
            if self.amoled { Color32::BLACK } else { mix(Color32::from_rgb(0x12, 0x13, 0x17), self.accent, 0.035) }
        } else {
            mix(Color32::from_rgb(0xFA, 0xFA, 0xFC), self.accent, 0.025)
        }
    }
    pub fn card(&self) -> Color32 {
        if self.dark {
            if self.amoled { mix(Color32::from_rgb(0x10, 0x10, 0x13), self.accent, 0.05) } else { mix(Color32::from_rgb(0x20, 0x22, 0x28), self.accent, 0.06) }
        } else {
            mix(Color32::from_rgb(0xEF, 0xF0, 0xF4), self.accent, 0.05)
        }
    }
    pub fn line(&self) -> Color32 {
        if self.dark { mix(Color32::from_gray(46), self.accent, 0.08) } else { mix(Color32::from_gray(220), self.accent, 0.06) }
    }
    pub fn soft_accent(&self) -> Color32 {
        with_alpha(self.accent, if self.dark { 52 } else { 40 })
    }
    pub fn soft_accent2(&self) -> Color32 {
        with_alpha(self.g2(), if self.dark { 52 } else { 40 })
    }
}

// ---------------------------------------------------------------------------- degradados

/// Puntos del contorno de un rectángulo redondeado (sentido horario).
fn rounded_points(rect: Rect, r: f32) -> Vec<Pos2> {
    let r = r.min(rect.width() / 2.0).min(rect.height() / 2.0).max(0.0);
    let mut pts = Vec::with_capacity(40);
    let corners = [
        (pos2(rect.max.x - r, rect.min.y + r), -90.0f32),
        (pos2(rect.max.x - r, rect.max.y - r), 0.0),
        (pos2(rect.min.x + r, rect.max.y - r), 90.0),
        (pos2(rect.min.x + r, rect.min.y + r), 180.0),
    ];
    let steps = if r < 2.0 { 1 } else { 8 };
    for (c, start) in corners {
        for i in 0..=steps {
            let a = (start + 90.0 * i as f32 / steps as f32).to_radians();
            pts.push(pos2(c.x + r * a.cos(), c.y + r * a.sin()));
        }
    }
    pts
}

/// Rectángulo redondeado relleno con un degradado lineal (ángulo en grados, 0 = izquierda→derecha),
/// con borde suavizado.
pub fn grad_rect(p: &egui::Painter, rect: Rect, radius: CornerRadius, c1: Color32, c2: Color32, angle: f32) {
    if !rect.is_positive() {
        return;
    }
    if c1 == c2 {
        p.rect_filled(rect, radius, c1);
        return;
    }
    p.add(grad_shape(1.0 / p.ctx().pixels_per_point(), rect, radius, c1, c2, angle));
}

pub fn grad_shape(feather: f32, rect: Rect, radius: CornerRadius, c1: Color32, c2: Color32, angle: f32) -> egui::Shape {
    let r = radius.nw as f32;
    let pts = rounded_points(rect, r);
    let dir = vec2(angle.to_radians().cos(), angle.to_radians().sin());
    let half = (rect.width() * dir.x.abs() + rect.height() * dir.y.abs()) / 2.0;
    let c = rect.center();
    let col = |q: Pos2| {
        let t = (((q - c).dot(dir) / half.max(1.0)) * 0.5 + 0.5).clamp(0.0, 1.0);
        mix(c1, c2, t)
    };
    let n = pts.len();
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(c, col(c));
    // anillo interior (opaco) y exterior (transparente) para suavizar el borde
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let next = pts[(i + 1) % n];
        let e1 = (pts[i] - prev).normalized();
        let e2 = (next - pts[i]).normalized();
        let nrm = vec2(e1.y + e2.y, -(e1.x + e2.x)).normalized();
        let q = pts[i];
        let inner = q - nrm * feather * 0.5;
        let outer = q + nrm * feather * 0.5;
        let cc = col(q);
        mesh.colored_vertex(inner, cc);
        mesh.colored_vertex(outer, with_alpha(cc, 0));
    }
    for i in 0..n as u32 {
        let a = 1 + 2 * i;
        let b = 1 + 2 * ((i + 1) % n as u32);
        mesh.add_triangle(0, a, b);
        mesh.add_triangle(a, a + 1, b);
        mesh.add_triangle(a + 1, b + 1, b);
    }
    egui::Shape::mesh(mesh)
}

/// Degradado del tema (acento → acento 2).
pub fn theme_grad(p: &egui::Painter, rect: Rect, radius: CornerRadius, th: &Theme, angle: f32) {
    grad_rect(p, rect, radius, th.accent, th.g2(), angle);
}

pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Progreso de una animación que empezó en `since` y dura `secs` (0 si las animaciones están apagadas).
pub fn anim_progress(ui: &Ui, since: std::time::Instant, secs: f32) -> f32 {
    if secs <= 0.0 {
        return 1.0;
    }
    let t = since.elapsed().as_secs_f32() / secs;
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    ease(t)
}

// ---------------------------------------------------------------------------- iconos

fn lighten(c: Color32, t: f32) -> Color32 {
    mix(c, Color32::WHITE, t)
}
fn darken(c: Color32, t: f32) -> Color32 {
    mix(c, Color32::BLACK, t)
}

/// Icono de carpeta o de archivo (hoja con la extensión), con degradado.
pub fn paint_icon(ui: &Ui, rect: Rect, kind: Kind, ext: &str, th: &Theme) {
    let p = ui.painter();
    let c = kind.color();
    let s = rect.height() / 36.0;
    let rr = |v: f32| CornerRadius::same((v * s).round().clamp(1.0, 30.0) as u8);
    if kind == Kind::Folder {
        let r = Rect::from_center_size(rect.center() + vec2(0.0, rect.height() * 0.04), vec2(rect.width() * 0.9, rect.height() * 0.68));
        let tab = Rect::from_min_size(r.min - vec2(0.0, r.height() * 0.16), vec2(r.width() * 0.44, r.height() * 0.32));
        p.rect_filled(tab, rr(4.0), darken(c, 0.12));
        p.rect_filled(r, rr(5.0), darken(c, 0.12));
        let front = Rect::from_min_max(pos2(r.min.x, r.min.y + r.height() * 0.2), r.max);
        grad_rect(p, front, rr(5.0), lighten(c, 0.22), c, 90.0);
        return;
    }
    let w = rect.height() * 0.74;
    let r = Rect::from_center_size(rect.center(), vec2(w, rect.height() * 0.92));
    let fold = w * 0.3;
    let bg = if th.dark { Color32::from_gray(62) } else { Color32::from_gray(238) };
    let pts = vec![r.min, pos2(r.max.x - fold, r.min.y), pos2(r.max.x, r.min.y + fold), r.max, pos2(r.min.x, r.max.y)];
    p.add(egui::Shape::convex_polygon(pts, bg, Stroke::NONE));
    p.add(egui::Shape::convex_polygon(
        vec![pos2(r.max.x - fold, r.min.y), pos2(r.max.x, r.min.y + fold), pos2(r.max.x - fold, r.min.y + fold)],
        darken(c, 0.15),
        Stroke::NONE,
    ));
    let band = Rect::from_min_max(pos2(r.min.x - 3.0 * s, r.center().y - r.height() * 0.02), pos2(r.max.x + 3.0 * s, r.center().y + r.height() * 0.3));
    grad_rect(p, band, rr(3.0), lighten(c, 0.1), darken(c, 0.15), 0.0);
    let label: String = ext.rsplit('.').next().unwrap_or("").chars().take(4).collect::<String>().to_uppercase();
    if !label.is_empty() {
        let fs = if label.len() > 3 { 9.0 } else { 10.5 } * s;
        p.text(band.center(), Align2::CENTER_CENTER, label, FontId::proportional(fs), Color32::WHITE);
    }
}

/// Cuadro redondeado con degradado y un icono blanco (categorías de la pantalla de inicio).
pub fn icon_tile(p: &egui::Painter, rect: Rect, icon: &str, c: Color32, th: &Theme) {
    let r = CornerRadius::same((rect.width() * 0.3).min(th.radius * 1.4).round() as u8);
    if th.gradients {
        grad_rect(p, rect, r, lighten(c, 0.18), darken(c, 0.12), 45.0);
    } else {
        p.rect_filled(rect, r, c);
    }
    p.text(rect.center(), Align2::CENTER_CENTER, icon, FontId::proportional(rect.height() * 0.46), Color32::WHITE);
}

// ---------------------------------------------------------------------------- filas y celdas

#[derive(Default)]
pub struct RowResp {
    pub open: bool,
    pub toggle: bool,
    pub menu: bool,
}

/// Pulsación larga de medio segundo sin arrastrar.
/// Devuelve (se cumplió justo ahora, ignorar el clic que llega al soltar).
pub fn long_press(ui: &Ui, resp: &Response) -> (bool, bool) {
    long_press_id(ui, resp, resp.id.with("long_press"))
}

/// Igual, con un id fijo (las filas usan la ruta del archivo: así no se pierde el estado si la
/// lista cambia de lugar, por ejemplo al aparecer la barra de selección).
pub fn long_press_id(ui: &Ui, resp: &Response, id: egui::Id) -> (bool, bool) {
    let (now, pressed_at) = ui.input(|i| (i.time, i.pointer.press_start_time()));
    // (inicio, ya disparó, cancelada por arrastre)
    let st: Option<(f64, bool, bool)> = ui.ctx().data(|d| d.get_temp(id));
    // Si la fila salió de la pantalla a media pulsación quedó un estado viejo: no cuenta para ésta.
    let st = st.filter(|s| !resp.is_pointer_button_down_on() || pressed_at.is_none_or(|p| s.0 >= p));
    if resp.is_pointer_button_down_on() {
        let (start, mut fired, mut cancelled) = st.unwrap_or((now, false, false));
        if ui.input(|i| i.pointer.is_decidedly_dragging()) {
            cancelled = true;
        }
        let mut trig = false;
        if !fired && !cancelled {
            if now - start >= 0.5 {
                fired = true;
                trig = true;
                crate::platform::haptic();
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64((0.5 - (now - start)).max(0.01)));
            }
        }
        ui.ctx().data_mut(|d| d.insert_temp(id, (start, fired, cancelled)));
        return (trig, false);
    }
    if let Some((_, fired, _)) = st {
        ui.ctx().data_mut(|d| d.remove::<(f64, bool, bool)>(id));
        return (false, fired);
    }
    (false, false)
}

fn row_click(ui: &Ui, resp: &Response, path: &std::path::Path, sel_mode: bool, menu_rect: Option<Rect>) -> RowResp {
    let mut out = RowResp::default();
    let (long, used) = long_press_id(ui, resp, egui::Id::new(("long_press_row", path)));
    if long || resp.secondary_clicked() {
        out.toggle = true;
    } else if resp.clicked() && !used {
        let on_menu = menu_rect.zip(resp.interact_pointer_pos()).map(|(m, p)| m.contains(p)).unwrap_or(false);
        if sel_mode {
            out.toggle = true;
        } else if on_menu {
            out.menu = true;
        } else {
            out.open = true;
        }
    }
    out
}

/// Dibuja la miniatura en `rect` (recortada al centro), con una aparición suave.
/// Devuelve false si no hay miniatura (para dibujar el icono normal).
fn paint_thumb(ui: &Ui, rect: Rect, thumb: Option<ThumbView>, th: &Theme) -> bool {
    let Some(t) = thumb else { return false };
    let a = (t.since.elapsed().as_secs_f32() / 0.25).clamp(0.0, 1.0);
    if a < 1.0 {
        ui.ctx().request_repaint();
    }
    let p = ui.painter();
    let apk = t.kind == Kind::Apk;
    let (dest, uv) = if apk {
        (rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)))
    } else {
        // recorte "cover": llena el cuadro sin deformar
        let (w, h) = (t.size.x.max(1.0), t.size.y.max(1.0));
        let r = w / h;
        let uv = if r > 1.0 {
            let k = 1.0 / r;
            Rect::from_min_max(pos2((1.0 - k) / 2.0, 0.0), pos2((1.0 + k) / 2.0, 1.0))
        } else {
            Rect::from_min_max(pos2(0.0, (1.0 - r) / 2.0), pos2(1.0, (1.0 + r) / 2.0))
        };
        (rect, uv)
    };
    let radius = CornerRadius::same((rect.width() * 0.18).min(th.radius * 0.8).round() as u8);
    if !apk {
        p.rect_filled(dest, radius, th.card());
    }
    egui::Image::new((t.tex, t.size))
        .uv(uv)
        .corner_radius(if apk { CornerRadius::ZERO } else { radius })
        .tint(with_alpha(Color32::WHITE, (255.0 * a) as u8))
        .paint_at(ui, dest);
    let s = rect.width() / 36.0;
    match t.kind {
        Kind::Video => {
            let c = rect.center();
            p.circle_filled(c, 7.5 * s.max(1.0), with_alpha(Color32::BLACK, (150.0 * a) as u8));
            let k = 3.2 * s.max(1.0);
            p.add(egui::Shape::convex_polygon(
                vec![c + vec2(-k * 0.6, -k), c + vec2(k, 0.0), c + vec2(-k * 0.6, k)],
                with_alpha(Color32::WHITE, (255.0 * a) as u8),
                Stroke::NONE,
            ));
        }
        Kind::Pdf => {
            let tag = Rect::from_min_size(pos2(rect.min.x, rect.max.y - 11.0 * s.max(1.0)), vec2(22.0 * s.max(1.0), 11.0 * s.max(1.0)));
            p.rect_filled(tag, CornerRadius::same(3), with_alpha(Kind::Pdf.color(), (255.0 * a) as u8));
            p.text(tag.center(), Align2::CENTER_CENTER, "PDF", FontId::proportional(7.5 * s.max(1.0)), Color32::WHITE);
        }
        _ => {}
    }
    a >= 1.0 || a > 0.0
}

/// Curva con rebote al final (para el "pop" de los elementos).
pub fn ease_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c1 = 1.70158;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

/// Transformación visual del "pop": escala con rebote y un pequeño desplazamiento hacia arriba.
pub fn pop_transform(rect: Rect, t: f32, from_scale: f32, rise: f32) -> egui::emath::TSTransform {
    let s = from_scale + (1.0 - from_scale) * ease_back(t);
    let dy = (1.0 - ease(t)) * rise;
    let c = rect.center().to_vec2();
    egui::emath::TSTransform::new(c * (1.0 - s) + vec2(0.0, dy), s)
}

fn row_bg(p: &egui::Painter, rect: Rect, selected: bool, pressed: bool, th: &Theme) {
    if selected {
        grad_rect(p, rect, th.rs(0.75), th.soft_accent(), th.soft_accent2(), 0.0);
    } else if pressed {
        p.rect_filled(rect, th.rs(0.75), th.card());
    }
}

fn check_badge(p: &egui::Painter, c: Pos2, selected: bool, th: &Theme) {
    if selected {
        let r = Rect::from_center_size(c, vec2(19.0, 19.0));
        grad_rect(p, r, CornerRadius::same(10), th.accent, th.g2(), 45.0);
        p.text(c, Align2::CENTER_CENTER, "✔", FontId::proportional(11.0), Color32::WHITE);
    } else {
        p.circle_filled(c, 9.0, th.bg());
        p.circle_stroke(c, 9.0, Stroke::new(1.5, th.weak()));
    }
}

fn subtitle(e: &Entry) -> String {
    if e.is_dir {
        let n = e.children.map(|n| format!("{n} elemento{} · ", if n == 1 { "" } else { "s" })).unwrap_or_default();
        format!("{n}{}", util::fmt_time_short(e.modified))
    } else {
        format!("{} · {}", util::human_size(e.size), util::fmt_time_short(e.modified))
    }
}

/// Vista «Detalles»: icono, nombre y una línea con tamaño y fecha.
pub fn file_row(ui: &mut Ui, e: &Entry, selected: bool, sel_mode: bool, sub: Option<&str>, thumb: Option<ThumbView>, th: &Theme) -> RowResp {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::click());
    if !ui.is_rect_visible(rect) {
        return RowResp::default();
    }
    let p = ui.painter();
    row_bg(p, rect.shrink2(vec2(4.0, 1.0)), selected, resp.is_pointer_button_down_on() || resp.hovered(), th);
    let icon = Rect::from_min_size(rect.min + vec2(12.0, 10.0), vec2(40.0, 40.0));
    if !paint_thumb(ui, icon, thumb, th) {
        paint_icon(ui, icon.shrink(2.0), e.kind, &e.ext, th);
    }
    if sel_mode {
        check_badge(p, pos2(icon.max.x - 2.0, icon.max.y - 2.0), selected, th);
    }
    let menu_rect = Rect::from_center_size(pos2(rect.max.x - 26.0, rect.center().y), vec2(44.0, 48.0));
    let text_x = icon.max.x + 14.0;
    let max_w = (menu_rect.min.x - text_x - 4.0).max(40.0);
    let name_font = FontId::proportional(16.0);
    let name = elide(ui, &e.name, &name_font, max_w);
    p.text(pos2(text_x, rect.min.y + 19.0), Align2::LEFT_CENTER, name, name_font, if e.hidden { th.weak() } else { th.text() });
    let sub_text = sub.map(|s| s.to_string()).unwrap_or_else(|| subtitle(e));
    let sf = FontId::proportional(13.0);
    let sub_text = elide(ui, &sub_text, &sf, max_w);
    p.text(pos2(text_x, rect.min.y + 41.0), Align2::LEFT_CENTER, sub_text, sf, th.weak());
    if !sel_mode {
        dots(p, menu_rect.center(), th.weak());
    }
    row_click(ui, &resp, &e.path, sel_mode, Some(menu_rect))
}

/// Vista «Compacta»: una sola línea, más elementos en pantalla.
pub fn compact_row(ui: &mut Ui, e: &Entry, selected: bool, sel_mode: bool, thumb: Option<ThumbView>, th: &Theme) -> RowResp {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, COMPACT_H), Sense::click());
    if !ui.is_rect_visible(rect) {
        return RowResp::default();
    }
    let p = ui.painter();
    row_bg(p, rect.shrink2(vec2(4.0, 1.0)), selected, resp.is_pointer_button_down_on() || resp.hovered(), th);
    let icon = Rect::from_min_size(rect.min + vec2(13.0, 7.0), vec2(30.0, 30.0));
    if !paint_thumb(ui, icon, thumb, th) {
        paint_icon(ui, icon.shrink(2.0), e.kind, &e.ext, th);
    }
    if sel_mode {
        check_badge(p, pos2(icon.max.x - 1.0, icon.max.y - 1.0), selected, th);
    }
    let right = if e.is_dir {
        e.children.map(|n| n.to_string()).unwrap_or_default()
    } else {
        util::human_size(e.size)
    };
    let rf = FontId::proportional(12.5);
    let rw = ui.fonts_mut(|f| f.layout_no_wrap(right.clone(), rf.clone(), Color32::WHITE).size().x);
    p.text(pos2(rect.max.x - 14.0, rect.center().y), Align2::RIGHT_CENTER, &right, rf, th.weak());
    let text_x = icon.max.x + 12.0;
    let max_w = (rect.max.x - 24.0 - rw - text_x).max(40.0);
    let font = FontId::proportional(15.0);
    let name = elide(ui, &e.name, &font, max_w);
    p.text(pos2(text_x, rect.center().y), Align2::LEFT_CENTER, name, font, if e.hidden { th.weak() } else { th.text() });
    row_click(ui, &resp, &e.path, sel_mode, None)
}

/// Vista «Iconos»: cuadrícula con iconos grandes y el nombre debajo.
pub fn grid_cell(ui: &mut Ui, e: &Entry, selected: bool, sel_mode: bool, size: Rect, thumb: Option<ThumbView>, th: &Theme) -> RowResp {
    let resp = ui.interact(size, ui.id().with(("cell", &e.path)), Sense::click());
    if !ui.is_rect_visible(size) {
        return RowResp::default();
    }
    let p = ui.painter();
    let rect = size.shrink(3.0);
    if selected {
        grad_rect(p, rect, th.rs(0.9), th.soft_accent(), th.soft_accent2(), 45.0);
    } else if resp.is_pointer_button_down_on() || resp.hovered() {
        p.rect_filled(rect, th.rs(0.9), th.card());
    }
    let icon_s = (rect.width() * 0.56).min(rect.height() - 40.0);
    let icon = Rect::from_center_size(pos2(rect.center().x, rect.min.y + 8.0 + icon_s / 2.0), vec2(icon_s, icon_s));
    // Las miniaturas usan casi todo el ancho de la celda.
    let big = (rect.width() - 12.0).min(rect.height() - 38.0);
    let tr = Rect::from_center_size(pos2(rect.center().x, rect.min.y + 5.0 + big / 2.0), vec2(big, big));
    let has_thumb = thumb.is_some() && thumb.map(|t| t.kind != Kind::Apk).unwrap_or(false);
    let icon = if has_thumb { tr } else { icon };
    if !paint_thumb(ui, if thumb.map(|t| t.kind == Kind::Apk).unwrap_or(false) { icon } else { tr }, thumb, th) {
        paint_icon(ui, icon, e.kind, &e.ext, th);
    }
    if sel_mode {
        check_badge(p, pos2(rect.max.x - 14.0, rect.min.y + 14.0), selected, th);
    }
    // Nombre en hasta dos líneas, centrado.
    let font = FontId::proportional(12.5);
    let max_w = rect.width() - 8.0;
    let mut job = egui::text::LayoutJob::simple(e.name.clone(), font.clone(), if e.hidden { th.weak() } else { th.text() }, max_w);
    job.wrap.max_rows = 2;
    job.wrap.break_anywhere = true;
    job.halign = egui::Align::Center;
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    p.galley(pos2(rect.center().x, icon.max.y + 4.0), galley, th.text());
    row_click(ui, &resp, &e.path, sel_mode, None)
}

thread_local! {
    /// Textos ya recortados: probar anchos cuesta varios acomodos de texto por fila y por cuadro.
    static ELIDED: std::cell::RefCell<std::collections::HashMap<u64, String>> = Default::default();
}

pub fn elide(ui: &Ui, s: &str, font: &FontId, max_w: f32) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (s, font, max_w.to_bits(), ui.ctx().pixels_per_point().to_bits()).hash(&mut h);
    let key = h.finish();
    if let Some(t) = ELIDED.with(|c| c.borrow().get(&key).cloned()) {
        return t;
    }
    let t = elide_now(ui, s, font, max_w);
    ELIDED.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= 1500 {
            c.clear();
        }
        c.insert(key, t.clone());
    });
    t
}

/// Guarda el resultado de algo costoso (disco, Bluetooth…) mientras `key` no cambie, para no
/// repetirlo en cada cuadro.
pub fn memo<T: Clone + Send + Sync + 'static>(ctx: &egui::Context, slot: &str, key: impl std::hash::Hash, f: impl FnOnce() -> T) -> T {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    let key = h.finish();
    let id = egui::Id::new(("memo", slot));
    if let Some((k, v)) = ctx.data(|d| d.get_temp::<(u64, T)>(id)) {
        if k == key {
            return v;
        }
    }
    let v = f();
    ctx.data_mut(|d| d.insert_temp(id, (key, v.clone())));
    v
}

/// Indicador de espera. El de egui repinta toda la app a la velocidad máxima de la pantalla;
/// éste va a unos 20 cuadros por segundo.
pub fn spinner(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let time = ui.input(|i| i.time);
    let start = time * std::f64::consts::TAU;
    let sweep = 240f64.to_radians() * time.sin();
    let pts: Vec<Pos2> = (0..=24)
        .map(|i| {
            let a = start + sweep * i as f64 / 24.0;
            rect.center() + vec2(a.cos() as f32, a.sin() as f32) * 11.0
        })
        .collect();
    ui.painter().add(egui::Shape::line(pts, Stroke::new(3.0, ui.visuals().strong_text_color())));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
}

fn elide_now(ui: &Ui, s: &str, font: &FontId, max_w: f32) -> String {
    let width = |t: &str| ui.fonts_mut(|f| f.layout_no_wrap(t.to_string(), font.clone(), Color32::WHITE).size().x);
    if width(s) <= max_w {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    // Corta por en medio para conservar la extensión: "documento_lar…final.pdf"
    let mut keep = chars.len();
    while keep > 4 {
        keep = keep * 9 / 10;
        let head = keep * 2 / 3;
        let tail = keep - head;
        let t: String = chars[..head].iter().chain(['…'].iter()).chain(chars[chars.len() - tail..].iter()).collect();
        if width(&t) <= max_w {
            return t;
        }
    }
    "…".into()
}

// ---------------------------------------------------------------------------- botones

/// Botón tipo píldora; activo = relleno con el degradado.
pub fn pill(ui: &mut Ui, text: &str, active: bool, th: &Theme) -> Response {
    let font = FontId::proportional(14.5);
    let text = &elide(ui, text, &font, ui.ctx().content_rect().width() - 90.0);
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE));
    let size = vec2(galley.size().x + 26.0, 36.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_with_time(resp.id.with("on"), active, 0.15);
        let p = ui.painter();
        p.rect(rect, CornerRadius::same(18), th.card(), Stroke::new(1.0, th.line()), egui::StrokeKind::Inside);
        if t > 0.01 {
            let inner = Rect::from_center_size(rect.center(), rect.size() * (0.85 + 0.15 * t));
            grad_rect(p, inner, CornerRadius::same(18), with_alpha(th.accent, (255.0 * t) as u8), with_alpha(th.g2(), (255.0 * t) as u8), 0.0);
        }
        let fg = mix(th.text(), Color32::WHITE, t);
        p.text(rect.center(), Align2::CENTER_CENTER, text, font, fg);
    }
    resp
}

/// Botón principal con degradado, a todo lo ancho si `full`.
pub fn primary(ui: &mut Ui, text: &str, full: bool, th: &Theme) -> Response {
    let font = FontId::proportional(16.0);
    let text = &elide(ui, text, &font, ui.available_width() - 24.0);
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE));
    let w = if full { ui.available_width() } else { galley.size().x + 36.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 46.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let press = ui.ctx().animate_bool_with_time(resp.id.with("press"), resp.is_pointer_button_down_on(), 0.08);
        let r = Rect::from_center_size(rect.center(), rect.size() * (1.0 - 0.03 * press));
        // sombra suave del color del tema
        if ui.visuals().dark_mode || true {
            ui.painter().rect_filled(r.translate(vec2(0.0, 3.0)), th.r(), with_alpha(th.g2(), 40));
        }
        theme_grad(ui.painter(), r, th.r(), th, 0.0);
        ui.painter().text(r.center(), Align2::CENTER_CENTER, text, font, Color32::WHITE);
    }
    resp
}

/// Botón secundario con borde.
pub fn secondary(ui: &mut Ui, text: &str, full: bool, th: &Theme) -> Response {
    let font = FontId::proportional(15.0);
    let text = &elide(ui, text, &font, ui.available_width() - 24.0);
    let galley = ui.fonts_mut(|f| f.layout_no_wrap(text.to_string(), font.clone(), Color32::WHITE));
    let w = if full { ui.available_width() } else { galley.size().x + 30.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 42.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.is_pointer_button_down_on() { th.line() } else { th.card() };
        ui.painter().rect(rect, th.r(), fill, Stroke::new(1.0, th.line()), egui::StrokeKind::Inside);
        ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, font, th.text());
    }
    resp
}

/// Botón de icono con etiqueta pequeña debajo (barra de acciones).
pub fn action_button(ui: &mut Ui, icon: &str, label: &str, w: f32, th: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 58.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.is_pointer_button_down_on() {
            grad_rect(ui.painter(), rect.shrink(3.0), th.rs(0.7), th.soft_accent(), th.soft_accent2(), 0.0);
        }
        ui.painter().text(rect.center() - vec2(0.0, 9.0), Align2::CENTER_CENTER, icon, FontId::proportional(20.0), th.text());
        ui.painter().text(rect.center() + vec2(0.0, 15.0), Align2::CENTER_CENTER, label, FontId::proportional(11.5), th.weak());
    }
    resp
}

/// Botón de icono simple. Algunos iconos se dibujan: "⋮" (menú) y "VIEW_*" (vistas).
pub fn icon_button(ui: &mut Ui, icon: &str, th: &Theme) -> Response {
    icon_button_col(ui, icon, th.text(), th)
}

pub fn icon_button_col(ui: &mut Ui, icon: &str, col: Color32, th: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(42.0, 42.0), Sense::click());
    if ui.is_rect_visible(rect) {
        if resp.is_pointer_button_down_on() || resp.hovered() {
            ui.painter().circle_filled(rect.center(), 20.0, with_alpha(th.text(), 22));
        }
        paint_glyph(ui.painter(), rect.center(), icon, col, 19.0);
    }
    resp
}

/// Dibuja un icono: los especiales se trazan a mano; el resto es texto.
pub fn paint_glyph(p: &egui::Painter, c: Pos2, icon: &str, col: Color32, size: f32) {
    match icon {
        "⋮" => dots(p, c, col),
        "VIEW_GRID" => {
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                p.rect_filled(Rect::from_center_size(c + vec2(dx * 4.5, dy * 4.5), vec2(7.0, 7.0)), CornerRadius::same(2), col);
            }
        }
        "VIEW_LIST" => {
            for dy in [-6.0, 0.0, 6.0] {
                p.rect_filled(Rect::from_center_size(c + vec2(0.0, dy), vec2(16.0, 2.6)), CornerRadius::same(1), col);
            }
        }
        "VIEW_DETAIL" => {
            for dy in [-5.0, 5.0] {
                p.rect_filled(Rect::from_center_size(c + vec2(-6.0, dy), vec2(6.0, 6.0)), CornerRadius::same(1), col);
                p.rect_filled(Rect::from_center_size(c + vec2(4.0, dy - 1.5), vec2(10.0, 2.4)), CornerRadius::same(1), col);
                p.rect_filled(Rect::from_center_size(c + vec2(3.0, dy + 1.8), vec2(8.0, 1.8)), CornerRadius::same(1), with_alpha(col, 150));
            }
        }
        _ => {
            p.text(c, Align2::CENTER_CENTER, icon, FontId::proportional(size), col);
        }
    }
}

/// Tres puntos verticales (menú), dibujados porque no todas las fuentes traen «⋮».
pub fn dots(p: &egui::Painter, c: Pos2, col: Color32) {
    for dy in [-6.0, 0.0, 6.0] {
        p.circle_filled(c + vec2(0.0, dy), 2.2, col);
    }
}

// ---------------------------------------------------------------------------- tarjetas y barras

pub fn card<R>(ui: &mut Ui, th: &Theme, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(th.card())
        .corner_radius(th.r())
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Tarjeta con fondo degradado intenso y texto blanco.
pub fn grad_card<R>(ui: &mut Ui, th: &Theme, c1: Color32, c2: Color32, add: impl FnOnce(&mut Ui) -> R) -> R {
    grad_card_click(ui, th, c1, c2, false, add).0
}

/// Igual que `grad_card`, pero toda la tarjeta se puede tocar (sólo si no lleva botones dentro).
pub fn grad_card_click<R>(ui: &mut Ui, th: &Theme, c1: Color32, c2: Color32, clickable: bool, add: impl FnOnce(&mut Ui) -> R) -> (R, Option<Response>) {
    let slot = ui.painter().add(egui::Shape::Noop);
    let r = egui::Frame::new()
        .corner_radius(th.rs(1.2))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.visuals_mut().override_text_color = Some(Color32::WHITE);
            add(ui)
        });
    let rect = r.response.rect;
    let resp = clickable.then(|| ui.interact(rect, r.response.id.with("card_click"), Sense::click()));
    let pressed = resp.as_ref().map(|r| r.is_pointer_button_down_on()).unwrap_or(false);
    let f = 1.0 / ui.ctx().pixels_per_point();
    let (a, b) = if th.gradients { (c1, c2) } else { (c1, c1) };
    let (a, b) = if pressed { (darken(a, 0.12), darken(b, 0.12)) } else { (a, b) };
    // El brillo cubre toda la tarjeta: en un rectángulo aparte se le veía el borde.
    let shapes = vec![
        grad_shape(f, rect, th.rs(1.2), a, b, 30.0),
        grad_shape(f, rect, th.rs(1.2), with_alpha(Color32::WHITE, 0), with_alpha(Color32::WHITE, if th.gradients { 20 } else { 0 }), -45.0),
    ];
    ui.painter().set(slot, egui::Shape::Vec(shapes));
    (r.inner, resp)
}

pub fn section_title(ui: &mut Ui, s: &str, th: &Theme) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new(s).size(13.5).color(th.weak()).strong());
    ui.add_space(2.0);
}

/// Barra horizontal de proporción con degradado.
pub fn ratio_bar(ui: &mut Ui, frac: f32, color: Color32, th: &Theme, h: f32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    // Pasos de 0.5 %: ver `ring`.
    let frac = (frac.clamp(0.0, 1.0) * 200.0).round() / 200.0;
    let frac = ui.ctx().animate_value_with_time(resp.id.with("frac"), frac, 0.35);
    let p = ui.painter();
    let r = CornerRadius::same((h / 2.0) as u8);
    p.rect_filled(rect, r, th.line());
    let mut f = rect;
    f.set_width(rect.width() * frac);
    if f.width() > h {
        if th.gradients {
            grad_rect(p, f, r, lighten(color, 0.2), color, 0.0);
        } else {
            p.rect_filled(f, r, color);
        }
    }
}

/// Anillo de progreso (pantalla de inicio): porcentaje en el centro.
pub fn ring(ui: &mut Ui, size: f32, frac: f32, c1: Color32, c2: Color32, track: Color32, label: &str) {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    // En pasos de 1 %: el espacio libre cambia unos KB a cada rato y cada cambio reiniciaba la
    // animación, con lo que Inicio se repintaba sin parar.
    let frac = (frac.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    let frac = ui.ctx().animate_value_with_time(resp.id.with("ring"), frac, 0.8);
    let p = ui.painter();
    let c = rect.center();
    let w = size * 0.11;
    let rad = size / 2.0 - w;
    p.circle_stroke(c, rad, Stroke::new(w, track));
    let n = (64.0 * frac).ceil().max(2.0) as usize;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * frac * i as f32 / n as f32;
            c + vec2(a.cos(), a.sin()) * rad
        })
        .collect();
    if frac > 0.005 {
        let stroke = egui::epaint::PathStroke::new_uv(w, move |r: Rect, pos: Pos2| {
            let t = ((pos.y - r.min.y) / r.height().max(1.0)).clamp(0.0, 1.0);
            mix(c1, c2, t)
        });
        p.add(egui::Shape::line(pts.clone(), stroke));
        p.circle_filled(pts[0], w / 2.0, c1);
        p.circle_filled(*pts.last().unwrap(), w / 2.0, mix(c1, c2, 0.5));
    }
    p.text(c, Align2::CENTER_CENTER, label, FontId::proportional(size * 0.24), Color32::WHITE);
}

pub fn toggle_row(ui: &mut Ui, label: &str, value: &mut bool, th: &Theme) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 44.0), Sense::click());
    if resp.clicked() {
        *value = !*value;
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let max_w = rect.width() - 64.0;
        let font = FontId::proportional(15.5);
        let l = elide(ui, label, &font, max_w);
        p.text(pos2(rect.min.x, rect.center().y), Align2::LEFT_CENTER, l, font, th.text());
        let sw = Rect::from_center_size(pos2(rect.max.x - 26.0, rect.center().y), vec2(46.0, 26.0));
        let t = ui.ctx().animate_bool_with_time(resp.id, *value, 0.18);
        p.rect_filled(sw, CornerRadius::same(13), th.line());
        if t > 0.01 {
            grad_rect(p, sw, CornerRadius::same(13), with_alpha(th.accent, (255.0 * t) as u8), with_alpha(th.g2(), (255.0 * t) as u8), 0.0);
        }
        let x = egui::lerp(sw.min.x + 13.0..=sw.max.x - 13.0, ease(t));
        p.circle_filled(pos2(x, sw.center().y + 1.0), 10.5, with_alpha(Color32::BLACK, 40));
        p.circle_filled(pos2(x, sw.center().y), 10.0, Color32::WHITE);
    }
    resp.clicked()
}

/// Deslizador con etiqueta y valor (Ajustes). Devuelve true si cambió.
pub fn slider_row(ui: &mut Ui, label: &str, value: &mut f32, range: std::ops::RangeInclusive<f32>, fmt: impl Fn(f32) -> String, th: &Theme) -> bool {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(15.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(fmt(*value)).size(13.5).color(th.weak()));
        });
    });
    let (lo, hi) = (*range.start(), *range.end());
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click_and_drag());
    let mut changed = false;
    if let Some(pos) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.clicked() || resp.is_pointer_button_down_on() {
            let t = ((pos.x - rect.min.x - 12.0) / (rect.width() - 24.0)).clamp(0.0, 1.0);
            let v = lo + (hi - lo) * t;
            if (v - *value).abs() > f32::EPSILON {
                *value = v;
                changed = true;
            }
        }
    }
    let p = ui.painter();
    let track = Rect::from_min_max(pos2(rect.min.x + 12.0, rect.center().y - 3.0), pos2(rect.max.x - 12.0, rect.center().y + 3.0));
    p.rect_filled(track, CornerRadius::same(3), th.line());
    let t = ((*value - lo) / (hi - lo)).clamp(0.0, 1.0);
    let mut fill = track;
    fill.set_width(track.width() * t);
    if fill.width() > 2.0 {
        theme_grad(p, fill, CornerRadius::same(3), th, 0.0);
    }
    let knob = pos2(track.min.x + track.width() * t, rect.center().y);
    p.circle_filled(knob + vec2(0.0, 1.0), 11.0, with_alpha(Color32::BLACK, 50));
    p.circle_filled(knob, 10.0, Color32::WHITE);
    p.circle_filled(knob, 5.0, mix(th.accent, th.g2(), t));
    changed
}

/// Muestra de paleta (dos colores) para elegir en Ajustes.
pub fn palette_swatch(ui: &mut Ui, c1: Color32, c2: Color32, selected: bool, th: &Theme) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(52.0, 52.0), Sense::click());
    let p = ui.painter();
    let r = Rect::from_center_size(rect.center(), vec2(42.0, 42.0));
    grad_rect(p, r, CornerRadius::same(21), c1, c2, 45.0);
    if selected {
        p.circle_stroke(rect.center(), 24.0, Stroke::new(2.5, th.text()));
    }
    resp
}

/// Encabezado con degradado suave detrás (parte superior de las páginas).
pub fn soft_header_bg(p: &egui::Painter, rect: Rect, th: &Theme) {
    if !th.gradients {
        return;
    }
    let a = if th.dark { 46 } else { 34 };
    let mut mesh = egui::Mesh::default();
    let c1 = with_alpha(th.accent, a);
    let c2 = with_alpha(th.g2(), a);
    let z = Color32::TRANSPARENT;
    mesh.colored_vertex(rect.left_top(), c1);
    mesh.colored_vertex(rect.right_top(), c2);
    mesh.colored_vertex(rect.right_bottom(), z);
    mesh.colored_vertex(rect.left_bottom(), z);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(mesh));
}

/// Control segmentado que siempre ocupa el ancho disponible (no se desborda en pantallas angostas).
/// El indicador con degradado se desliza a la opción elegida.
pub fn segmented(ui: &mut Ui, id: &str, labels: &[&str], selected: usize, th: &Theme) -> Option<usize> {
    let n = labels.len().max(1);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
    let p = ui.painter();
    p.rect(rect, CornerRadius::same(19), th.card(), Stroke::new(1.0, th.line()), egui::StrokeKind::Inside);
    let w = rect.width() / n as f32;
    let x = ui.ctx().animate_value_with_time(egui::Id::new(("seg", id)), selected as f32, 0.2);
    let ind = Rect::from_min_size(pos2(rect.min.x + w * x, rect.min.y), vec2(w, rect.height())).shrink(3.0);
    theme_grad(p, ind, CornerRadius::same(16), th, 0.0);
    let mut out = None;
    for (i, l) in labels.iter().enumerate() {
        let cell = Rect::from_min_size(pos2(rect.min.x + w * i as f32, rect.min.y), vec2(w, rect.height()));
        let resp = ui.interact(cell, ui.id().with(("seg", id, i)), Sense::click());
        let near = (1.0 - (x - i as f32).abs()).clamp(0.0, 1.0);
        let font = FontId::proportional(13.5);
        let txt = elide(ui, l, &font, w - 10.0);
        ui.painter().text(cell.center(), Align2::CENTER_CENTER, txt, font, mix(th.text(), Color32::WHITE, near));
        if resp.clicked() && i != selected {
            out = Some(i);
        }
    }
    out
}
