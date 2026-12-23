//! Estado de la app, marco general (barras, diálogos, tareas) y acciones sobre archivos.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{vec2, Color32, CornerRadius, Key, RichText, Ui};

use crate::analyze::{Analysis, DupGroup};
use crate::archive::{self, Format, Level};
use crate::fsops::{self, Entry, Sort};
use crate::jobs::{Job, JobState, Jobs};
use crate::platform::{self, PromptReq};
use crate::search::{self, Index, Query};
use crate::transfer::Transfer;
use crate::util;
use crate::widgets::{self as w, Theme};

pub const ACCENTS: [(u8, u8, u8); 12] = [
    (0x2F, 0x80, 0xED),
    (0x7C, 0x4D, 0xFF),
    (0xB4, 0x4D, 0xFF),
    (0xE9, 0x1E, 0x63),
    (0xFF, 0x5E, 0x7E),
    (0xF4, 0x43, 0x36),
    (0xFF, 0x8F, 0x00),
    (0xFF, 0xC1, 0x07),
    (0x43, 0xA0, 0x47),
    (0x00, 0x96, 0x88),
    (0x00, 0xAC, 0xC1),
    (0x5C, 0x6B, 0xC0),
];

/// Paletas de degradado listas: (nombre, color 1, color 2).
pub const PALETTES: [(&str, (u8, u8, u8), (u8, u8, u8)); 12] = [
    ("Océano", (0x3B, 0x8B, 0xFF), (0x8E, 0x4D, 0xFF)),
    ("Aurora", (0x00, 0xC9, 0xA7), (0x84, 0x5E, 0xC2)),
    ("Atardecer", (0xFF, 0x7E, 0x5F), (0xC1, 0x3F, 0x8E)),
    ("Sakura", (0xFF, 0x8A, 0xB4), (0xA7, 0x6B, 0xFF)),
    ("Neón", (0x00, 0xE5, 0xFF), (0xFF, 0x2E, 0xC4)),
    ("Bosque", (0x43, 0xC6, 0x6B), (0x0F, 0x8B, 0x8D)),
    ("Lava", (0xFF, 0x51, 0x2F), (0xDD, 0x24, 0x76)),
    ("Lavanda", (0xA1, 0x8C, 0xFF), (0x5F, 0x72, 0xBE)),
    ("Mango", (0xFF, 0xB3, 0x47), (0xFF, 0x5F, 0x6D)),
    ("Medianoche", (0x23, 0x25, 0x7A), (0x6A, 0x3D, 0xE8)),
    ("Menta", (0x2B, 0xD9, 0xA0), (0x2A, 0x9D, 0xF4)),
    ("Grafito", (0x6B, 0x72, 0x80), (0x37, 0x41, 0x51)),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum ThemeMode {
    Dark,
    Light,
    Amoled,
    System,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum ViewMode {
    Details,
    Compact,
    Icons,
}

impl ViewMode {
    pub fn label(self) -> &'static str {
        match self {
            ViewMode::Details => "Detalles",
            ViewMode::Compact => "Compacta",
            ViewMode::Icons => "Iconos",
        }
    }
    pub fn glyph(self) -> &'static str {
        match self {
            ViewMode::Details => "VIEW_DETAIL",
            ViewMode::Compact => "VIEW_LIST",
            ViewMode::Icons => "VIEW_GRID",
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(default)]
pub struct Settings {
    pub color1: (u8, u8, u8),
    pub color2: (u8, u8, u8),
    pub theme: ThemeMode,
    pub gradients: bool,
    pub radius: f32,
    pub ui_scale: f32,
    pub animations: bool,
    pub anim_speed: f32,
    pub view: ViewMode,
    pub icon_size: f32,
    pub nav_labels: bool,
    pub start_home: bool,
    pub home_storage: bool,
    pub home_analyzer: bool,
    pub home_categories: bool,
    pub home_recent: bool,
    pub show_hidden: bool,
    pub sort: Sort,
    pub recv_dir: Option<PathBuf>,
    pub tabs: Vec<PathBuf>,
    pub cur_tab: usize,
    pub bookmarks: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            color1: PALETTES[0].1,
            color2: PALETTES[0].2,
            theme: ThemeMode::Dark,
            gradients: true,
            radius: 16.0,
            ui_scale: 1.0,
            animations: true,
            anim_speed: 1.0,
            view: ViewMode::Details,
            icon_size: 96.0,
            nav_labels: true,
            start_home: true,
            home_storage: true,
            home_analyzer: true,
            home_categories: true,
            home_recent: true,
            show_hidden: false,
            sort: Sort::default(),
            recv_dir: None,
            tabs: Vec::new(),
            cur_tab: 0,
            bookmarks: Vec::new(),
        }
    }
}

impl Settings {
    /// Duración de una animación en segundos (0 si están apagadas).
    pub fn dur(&self, base: f32) -> f32 {
        if self.animations { base / self.anim_speed.max(0.2) } else { 0.0 }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Home,
    Files,
    Search,
    Analyze,
    Transfer,
    Settings,
}

pub struct Tab {
    pub path: PathBuf,
    pub entries: Vec<Entry>,
    pub err: Option<String>,
    pub sel: BTreeSet<PathBuf>,
    pub back: Vec<PathBuf>,
    pub fwd: Vec<PathBuf>,
    rx: Option<Receiver<(PathBuf, Result<Vec<Entry>, String>)>>,
    counts_rx: Option<Receiver<(PathBuf, Vec<(PathBuf, u32)>)>>,
    pub loading: bool,
    pub scroll_top: bool,
    /// Momento en que llegó el listado (animación de entrada).
    pub loaded_at: Instant,
    /// Búsqueda dentro de esta carpeta (y sus subcarpetas).
    pub find: Option<FolderFind>,
    /// Al llegar el próximo listado se reproduce la animación de entrada.
    pub pending_pop: bool,
}

pub struct FolderFind {
    pub query: String,
    pub results: Vec<Entry>,
    pub total: usize,
    pub rx: Option<Receiver<(Vec<Entry>, usize)>>,
    pub at: Instant,
}

impl Tab {
    pub fn new(path: PathBuf) -> Tab {
        Tab {
            path,
            entries: Vec::new(),
            err: None,
            sel: BTreeSet::new(),
            back: Vec::new(),
            fwd: Vec::new(),
            rx: None,
            counts_rx: None,
            loading: false,
            scroll_top: true,
            loaded_at: Instant::now(),
            find: None,
            pending_pop: true,
        }
    }

    pub fn title(&self) -> String {
        let n = util::file_name(&self.path);
        if self.path.as_os_str() == "/storage/emulated/0" {
            "Interno".into()
        } else if n.is_empty() || n == "/" {
            "/".into()
        } else {
            n
        }
    }

    pub fn load(&mut self, ctx: &egui::Context, show_hidden: bool, sort: Sort) {
        let (tx, rx) = channel();
        let p = self.path.clone();
        let c = ctx.clone();
        self.loading = true;
        std::thread::spawn(move || {
            let r = fsops::list_dir(&p, show_hidden).map_err(|e| format!("{e:#}")).map(|mut v| {
                fsops::sort_entries(&mut v, sort);
                v
            });
            let _ = tx.send((p, r));
            c.request_repaint();
        });
        self.rx = Some(rx);
    }

    pub fn poll(&mut self, ctx: &egui::Context, show_hidden: bool, sort: Sort) {
        if let Some(rx) = &self.rx {
            if let Ok((p, r)) = rx.try_recv() {
                self.rx = None;
                self.loading = false;
                if p != self.path {
                    return;
                }
                match r {
                    Ok(v) => {
                        self.err = None;
                        // La animación de entrada sólo al abrir la carpeta (no en cada recarga).
                        if self.pending_pop {
                            self.pending_pop = false;
                            self.loaded_at = Instant::now();
                        }
                        // Conserva los conteos que ya había: si no, parpadean en cada recarga.
                        let old: HashMap<PathBuf, u32> = self.entries.drain(..).filter_map(|e| e.children.map(|n| (e.path, n))).collect();
                        self.entries = v;
                        for e in &mut self.entries {
                            e.children = old.get(&e.path).copied();
                        }
                        let exists: BTreeSet<PathBuf> = self.entries.iter().map(|e| e.path.clone()).collect();
                        self.sel.retain(|s| exists.contains(s));
                        // Cuenta los elementos de cada carpeta en segundo plano.
                        let dirs: Vec<PathBuf> = self.entries.iter().filter(|e| e.is_dir).take(3000).map(|e| e.path.clone()).collect();
                        if !dirs.is_empty() {
                            let (tx, rx) = channel();
                            let c = ctx.clone();
                            let base = self.path.clone();
                            std::thread::spawn(move || {
                                let v = dirs.into_iter().map(|d| {
                                    let n = fsops::count_children(&d, show_hidden);
                                    (d, n)
                                });
                                let _ = tx.send((base, v.collect()));
                                c.request_repaint();
                            });
                            self.counts_rx = Some(rx);
                        }
                    }
                    Err(e) => {
                        self.entries.clear();
                        self.err = Some(e);
                    }
                }
            }
        }
        if let Some(rx) = &self.counts_rx {
            if let Ok((base, v)) = rx.try_recv() {
                self.counts_rx = None;
                if base == self.path {
                    let m: HashMap<PathBuf, u32> = v.into_iter().collect();
                    for e in &mut self.entries {
                        if let Some(n) = m.get(&e.path) {
                            e.children = Some(*n);
                        }
                    }
                    if sort.key == fsops::SortKey::Size {
                        fsops::sort_entries(&mut self.entries, sort);
                    }
                }
            }
        }
    }

    pub fn go(&mut self, p: PathBuf, ctx: &egui::Context, show_hidden: bool, sort: Sort) {
        if p == self.path {
            return;
        }
        self.find = None;
        self.pending_pop = true;
        let old = std::mem::replace(&mut self.path, p);
        self.back.push(old);
        self.fwd.clear();
        self.sel.clear();
        self.scroll_top = true;
        self.load(ctx, show_hidden, sort);
    }
}

#[derive(Clone)]
pub struct Clip {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

pub enum PromptKind {
    RenamePeer(String),
    FolderFind(usize),
    Rename(PathBuf),
    NewFolder(PathBuf),
    NewFile(PathBuf),
    CompressName,
    CompressPassword,
    ExtractPassword,
    ArchivePassword,
    P2pCode,
    ManualIp,
    SearchText,
    SearchExts,
    GoTo,
}

pub struct CompressDlg {
    pub paths: Vec<PathBuf>,
    pub out_dir: PathBuf,
    pub name: String,
    pub fmt: Format,
    pub level: Level,
    pub password: String,
}

pub struct ExtractDlg {
    pub archive: PathBuf,
    pub password: String,
    pub into_folder: bool,
}

pub type ArchiveList = Result<Vec<archive::ListItem>, String>;

/// Medición de tamaño en segundo plano. Al soltarla (se cerró el diálogo) el hilo se detiene.
pub struct SizeTask {
    rx: Receiver<(u64, u64)>,
    _alive: Arc<()>,
}

impl SizeTask {
    fn start(paths: Vec<PathBuf>, ctx: &egui::Context) -> SizeTask {
        let (tx, rx) = channel();
        let alive = Arc::new(());
        let watch = Arc::downgrade(&alive);
        let c = ctx.clone();
        std::thread::spawn(move || {
            let check = || if watch.strong_count() == 0 { Err(anyhow::anyhow!("cancelado")) } else { Ok(()) };
            if let Ok(r) = fsops::measure_while(&paths, check) {
                let _ = tx.send(r);
                c.request_repaint();
            }
        });
        SizeTask { rx, _alive: alive }
    }
}

pub enum Dialog {
    ConfirmDelete(Vec<PathBuf>),
    ItemMenu(PathBuf),
    MoreMenu(Vec<PathBuf>),
    Sort,
    View,
    Roots,
    FolderMenu,
    Compress(CompressDlg),
    Extract(ExtractDlg),
    Props { paths: Vec<PathBuf>, size: Option<(u64, u64)>, rx: Option<SizeTask> },
    /// `items` es None mientras se lee el archivo en segundo plano.
    ArchiveView { archive: PathBuf, items: Option<ArchiveList>, rx: Option<Receiver<ArchiveList>>, password: String },
    Incoming,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AnTab {
    Folders,
    Largest,
    Duplicates,
    Types,
}

/// (ruta, es carpeta, bytes, archivos)
pub type Kids = Arc<Vec<(PathBuf, bool, u64, u64)>>;

pub struct AnalyzeUi {
    pub tab: AnTab,
    pub analysis: Option<Arc<Analysis>>,
    pub rx: Option<Receiver<(Arc<Index>, Analysis)>>,
    pub cwd: Option<PathBuf>,
    /// Contenido ya ordenado de `cwd`; la clave es (carpeta, análisis, borrados).
    pub kids: Option<((PathBuf, usize, usize), Kids)>,
    pub sel: BTreeSet<PathBuf>,
    pub dups: Option<Arc<Vec<DupGroup>>>,
    /// `dups` sin lo ya borrado (clave: cuántos borrados había).
    pub dups_view: Option<(usize, Arc<Vec<DupGroup>>)>,
    pub dup_rx: Option<Receiver<Vec<DupGroup>>>,
    pub dup_min: u64,
    pub deleted: std::collections::HashSet<PathBuf>,
}

pub struct SearchUi {
    pub q: Query,
    pub scope_current: bool,
    pub results: Vec<Entry>,
    pub total: usize,
    pub ran: bool,
    pub sel: BTreeSet<PathBuf>,
    pub rx: Option<Receiver<Arc<Index>>>,
    /// Búsqueda directa en una carpeta fuera del índice (/system…).
    pub direct_rx: Option<Receiver<(Vec<Entry>, usize)>>,
    pub run_after_index: bool,
    pub took_ms: f32,
    /// Cuándo llegaron los resultados (animación de entrada).
    pub at: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Lan,
    Bluetooth,
    Internet,
}

pub struct TransferUi {
    pub outbox: Vec<PathBuf>,
    pub outbox_size: Option<(u64, u64)>,
    pub size_rx: Option<SizeTask>,
    pub method: Method,
    pub last_code: String,
}

pub struct App {
    pub th: Theme,
    pub s: Settings,
    pub page: Page,
    pub tabs: Vec<Tab>,
    pub cur: usize,
    pub clip: Option<Clip>,
    pub jobs: Jobs,
    seen_gen: u64,
    /// Rutas que se están borrando o moviendo: al terminar se quitan de los resultados.
    gone: std::collections::HashSet<PathBuf>,
    /// Hay ajustes por guardar (se escriben al soltar el dedo).
    pub save_pending: bool,
    pub transfer: Transfer,
    pub index: Option<Arc<Index>>,
    pub index_dirty: bool,
    pub search: SearchUi,
    pub an: AnalyzeUi,
    pub tx: TransferUi,
    pub dialog: Option<Dialog>,
    prompts: HashMap<u32, PromptKind>,
    next_prompt: u32,
    toasts: Vec<(String, Instant)>,
    pub incoming: Vec<PathBuf>,
    pub roots: Vec<(String, PathBuf)>,
    data_dir: PathBuf,
    pub all_files_ok: bool,
    last_perm_check: Instant,
    started: bool,
    dismiss_at: HashMap<u64, Instant>,
    /// Animaciones: cambio de página y apertura de hojas.
    pub page_at: Instant,
    last_page: Page,
    pub dialog_at: Instant,
    last_dialog: Option<std::mem::Discriminant<Dialog>>,
    /// Inicio: categorías expandidas, conteos por tipo y archivos recientes.
    pub home_more: bool,
    pub kind_stats: HashMap<crate::util::Kind, (u64, u64)>,
    pub recent: Vec<Entry>,
    last_roots_check: Instant,
    stats_ptr: usize,
    last_night_check: Instant,
    pub system_dark: bool,
    pub thumbs: crate::thumbs::Thumbs,
    /// Carpeta presionada (animación de tecla) antes de abrirla.
    pub press: Option<(PathBuf, Instant)>,
    #[cfg(not(target_os = "android"))]
    desk_text: String,
}

fn load_settings(dir: &Path) -> Settings {
    std::fs::read(dir.join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> App {
        let ctx = cc.egui_ctx.clone();
        platform::set_ctx(&ctx);
        crate::setup_fonts(&ctx);
        let data_dir = platform::data_dir();
        let _ = std::fs::create_dir_all(&data_dir);
        let s = load_settings(&data_dir);
        let roots = platform::storage_roots();
        let home = roots.first().map(|r| r.1.clone()).unwrap_or_else(|| PathBuf::from("/"));
        let jobs = Jobs::default();
        jobs.set_ctx(ctx.clone());
        let recv = s.recv_dir.clone().unwrap_or_else(|| default_recv_dir(&home));
        let transfer = Transfer::new(jobs.clone(), data_dir.clone(), recv);
        let mut tabs: Vec<Tab> = s.tabs.iter().filter(|p| p.is_dir()).map(|p| Tab::new(p.clone())).collect();
        if tabs.is_empty() {
            tabs.push(Tab::new(home.clone()));
        }
        let cur = s.cur_tab.min(tabs.len() - 1);
        let start = if s.start_home { Page::Home } else { Page::Files };
        let mut app = App {
            th: Theme::default(),
            page: start,
            tabs,
            cur,
            clip: None,
            jobs,
            seen_gen: 0,
            gone: Default::default(),
            save_pending: false,
            transfer,
            index: None,
            index_dirty: false,
            search: SearchUi {
                q: Query { include_dirs: false, ..Default::default() },
                scope_current: false,
                results: Vec::new(),
                total: 0,
                ran: false,
                sel: BTreeSet::new(),
                rx: None,
                direct_rx: None,
                run_after_index: false,
                took_ms: 0.0,
                at: Instant::now(),
            },
            an: AnalyzeUi {
                tab: AnTab::Folders,
                analysis: None,
                rx: None,
                cwd: None,
                kids: None,
                sel: BTreeSet::new(),
                dups: None,
                dups_view: None,
                dup_rx: None,
                dup_min: 1 << 20,
                deleted: Default::default(),
            },
            tx: TransferUi { outbox: Vec::new(), outbox_size: None, size_rx: None, method: Method::Lan, last_code: String::new() },
            dialog: None,
            prompts: HashMap::new(),
            next_prompt: 1,
            toasts: Vec::new(),
            incoming: Vec::new(),
            roots,
            data_dir,
            all_files_ok: platform::has_all_files_access(),
            last_perm_check: Instant::now(),
            started: false,
            dismiss_at: HashMap::new(),
            page_at: Instant::now(),
            last_page: start,
            dialog_at: Instant::now(),
            last_dialog: None,
            home_more: false,
            kind_stats: HashMap::new(),
            recent: Vec::new(),
            last_roots_check: Instant::now(),
            stats_ptr: 0,
            last_night_check: Instant::now(),
            system_dark: platform::system_dark(),
            thumbs: Default::default(),
            press: None,
            s,
            #[cfg(not(target_os = "android"))]
            desk_text: String::new(),
        };
        app.apply_style(&ctx);
        app
    }

    pub fn save(&mut self) {
        self.save_pending = false;
        self.s.tabs = self.tabs.iter().map(|t| t.path.clone()).collect();
        self.s.cur_tab = self.cur;
        self.s.recv_dir = Some(self.transfer.recv_dir.lock().clone());
        if let Ok(b) = serde_json::to_vec_pretty(&self.s) {
            let _ = std::fs::write(self.data_dir.join("settings.json"), b);
        }
    }

    pub fn is_dark(&self) -> bool {
        match self.s.theme {
            ThemeMode::Dark | ThemeMode::Amoled => true,
            ThemeMode::Light => false,
            ThemeMode::System => self.system_dark,
        }
    }

    pub fn apply_style(&mut self, ctx: &egui::Context) {
        let c = |t: (u8, u8, u8)| Color32::from_rgb(t.0, t.1, t.2);
        let dark = self.is_dark();
        self.th = Theme {
            accent: c(self.s.color1),
            accent2: c(self.s.color2),
            dark,
            amoled: self.s.theme == ThemeMode::Amoled,
            radius: self.s.radius,
            gradients: self.s.gradients,
        };
        ctx.set_zoom_factor(self.s.ui_scale.clamp(0.75, 1.5));
        ctx.global_style_mut(|st| st.animation_time = self.s.dur(0.12));
        let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = self.th.bg();
        v.window_fill = self.th.card();
        v.extreme_bg_color = if dark { Color32::from_rgb(0x10, 0x11, 0x13) } else { Color32::from_gray(245) };
        v.selection.bg_fill = self.th.accent;
        v.hyperlink_color = self.th.accent;
        v.widgets.active.bg_fill = self.th.accent;
        v.widgets.hovered.bg_fill = self.th.soft_accent();
        v.window_corner_radius = CornerRadius::same(16);
        v.override_text_color = Some(self.th.text());
        ctx.set_visuals(v);
        platform::set_bars(self.th.bg(), !dark);
        ctx.global_style_mut(|st| {
            st.spacing.item_spacing = vec2(8.0, 8.0);
            st.spacing.button_padding = vec2(12.0, 8.0);
            st.spacing.interact_size.y = 40.0;
            st.spacing.scroll.bar_width = 6.0;
            st.spacing.scroll.floating = true;
            use egui::{FontFamily, FontId, TextStyle};
            st.text_styles = [
                (TextStyle::Heading, FontId::new(21.0, FontFamily::Proportional)),
                (TextStyle::Body, FontId::new(15.5, FontFamily::Proportional)),
                (TextStyle::Button, FontId::new(15.5, FontFamily::Proportional)),
                (TextStyle::Small, FontId::new(12.5, FontFamily::Proportional)),
                (TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace)),
            ]
            .into();
        });
    }

    pub fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.cur]
    }

    pub fn cwd(&self) -> PathBuf {
        self.tabs[self.cur].path.clone()
    }

    pub fn toast(&mut self, s: impl Into<String>) {
        self.toasts.push((s.into(), Instant::now()));
    }

    pub fn ask(&mut self, kind: PromptKind, title: &str, initial: &str, hint: &str, password: bool) {
        let id = self.next_prompt;
        self.next_prompt += 1;
        self.prompts.insert(id, kind);
        platform::prompt_text(PromptReq { id, title: title.into(), initial: initial.into(), hint: hint.into(), password });
    }

    pub fn navigate(&mut self, ctx: &egui::Context, p: PathBuf) {
        let (h, s) = (self.s.show_hidden, self.s.sort);
        self.tabs[self.cur].go(p, ctx, h, s);
        self.page = Page::Files;
        self.save();
    }

    pub fn reload_all(&mut self, ctx: &egui::Context) {
        let (h, s) = (self.s.show_hidden, self.s.sort);
        for t in &mut self.tabs {
            t.load(ctx, h, s);
        }
    }

    pub fn reload_tab(&mut self, ctx: &egui::Context) {
        let (h, s) = (self.s.show_hidden, self.s.sort);
        self.tabs[self.cur].load(ctx, h, s);
    }

    pub fn new_tab(&mut self, ctx: &egui::Context, p: PathBuf) {
        let mut t = Tab::new(p);
        t.load(ctx, self.s.show_hidden, self.s.sort);
        self.tabs.push(t);
        self.cur = self.tabs.len() - 1;
        self.page = Page::Files;
        self.save();
    }

    pub fn close_tab(&mut self, i: usize) {
        if self.tabs.len() > 1 {
            self.tabs.remove(i);
            if self.cur >= self.tabs.len() || self.cur > i {
                self.cur = self.cur.saturating_sub(1).min(self.tabs.len() - 1);
            }
            self.save();
        }
    }

    // ------------------------------------------------------------------ acciones

    pub fn open_entry(&mut self, ctx: &egui::Context, path: &Path, is_dir: bool) {
        if is_dir {
            self.navigate(ctx, path.to_path_buf());
        } else {
            platform::open_file(path, false);
        }
    }

    pub fn set_clip(&mut self, paths: Vec<PathBuf>, cut: bool) {
        let n = paths.len();
        self.clip = Some(Clip { paths, cut });
        self.toast(format!(
            "{} {n} elemento{}. Ve a otra carpeta o pestaña y toca Pegar.",
            if cut { "Cortado" } else { "Copiado" },
            if n == 1 { "" } else { "s" }
        ));
    }

    pub fn paste_into(&mut self, dir: PathBuf) {
        let Some(c) = self.clip.clone() else { return };
        if c.cut {
            self.gone.extend(c.paths.iter().cloned());
        }
        let title = format!("{} {} elemento{}", if c.cut { "Moviendo" } else { "Copiando" }, c.paths.len(), if c.paths.len() == 1 { "" } else { "s" });
        self.jobs.spawn(title, move |j| fsops::paste(&c.paths, &dir, c.cut, j));
        // Se pega una sola vez (copiar y cortar): para otra copia hay que volver a copiar.
        self.clip = None;
    }

    pub fn delete_now(&mut self, paths: Vec<PathBuf>) {
        let n = paths.len();
        for p in &paths {
            self.an.deleted.insert(p.clone());
            self.gone.insert(p.clone());
        }
        self.jobs.spawn(format!("Eliminando {n} elemento{}", if n == 1 { "" } else { "s" }), move |j| fsops::delete(&paths, j));
        for t in &mut self.tabs {
            t.sel.clear();
        }
        self.search.sel.clear();
        self.an.sel.clear();
    }

    pub fn open_compress(&mut self, paths: Vec<PathBuf>, out_dir: PathBuf) {
        let base = if paths.len() == 1 {
            let n = util::file_name(&paths[0]);
            let e = util::ext_of(&n);
            if !e.is_empty() && !paths[0].is_dir() { n[..n.len() - e.len() - 1].to_string() } else { n }
        } else {
            util::file_name(&out_dir)
        };
        self.dialog = Some(Dialog::Compress(CompressDlg {
            paths,
            out_dir,
            name: if base.is_empty() { "archivo".into() } else { base },
            fmt: Format::Zip,
            level: Level::Normal,
            password: String::new(),
        }));
    }

    pub fn open_extract(&mut self, archive: PathBuf) {
        self.dialog = Some(Dialog::Extract(ExtractDlg { archive, password: String::new(), into_folder: true }));
    }

    pub fn do_extract(&mut self, d: &ExtractDlg) {
        let dest = if d.into_folder {
            archive::default_extract_dir(&d.archive)
        } else {
            d.archive.parent().unwrap_or(Path::new("/")).to_path_buf()
        };
        let a = d.archive.clone();
        let pw = d.password.clone();
        self.jobs.spawn(format!("Extrayendo {}", util::file_name(&a)), move |j| {
            let r = archive::extract(&a, &dest, Some(&pw), j);
            if r.is_err() && d_is_empty(&dest) {
                let _ = std::fs::remove_dir(&dest);
            }
            r
        });
    }

    pub fn do_compress(&mut self, d: &CompressDlg) {
        let name = format!("{}.{}", util::sanitize_name(&d.name), d.fmt.ext());
        let dest = util::unique_path(&d.out_dir, &name);
        let (paths, fmt, level, pw) = (d.paths.clone(), d.fmt, d.level, d.password.clone());
        self.jobs.spawn(format!("Comprimiendo {}", util::file_name(&dest)), move |j| {
            archive::compress(&paths, &dest, fmt, level, Some(&pw).filter(|p| !p.is_empty()).map(|s| s.as_str()), j)
        });
    }

    pub fn props(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        let rx = SizeTask::start(paths.clone(), ctx);
        self.dialog = Some(Dialog::Props { paths, size: None, rx: Some(rx) });
    }

    pub fn send_paths(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        let rx = SizeTask::start(paths.clone(), ctx);
        self.tx.outbox = paths;
        self.tx.outbox_size = None;
        self.tx.size_rx = Some(rx);
        self.page = Page::Transfer;
        for t in &mut self.tabs {
            t.sel.clear();
        }
        self.search.sel.clear();
    }

    pub fn view_archive(&mut self, archive: PathBuf, password: String) {
        // En segundo plano: un TAR comprimido se lee entero y congelaba la app.
        let (tx, rx) = channel();
        let (a, pw) = (archive.clone(), password.clone());
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(|| archive::list(&a, Some(&pw)).map_err(|e| format!("{e:#}")));
            let _ = tx.send(r.unwrap_or_else(|_| Err("No se pudo leer el archivo".into())));
            platform::wake();
        });
        self.dialog = Some(Dialog::ArchiveView { archive, items: None, rx: Some(rx), password });
    }

    // ------------------------------------------------------------------ índice

    pub fn index_roots(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = self.roots.iter().map(|r| r.1.clone()).filter(|p| p.as_os_str() != "/").collect();
        if v.is_empty() {
            v.push(PathBuf::from("/"));
        }
        v
    }

    pub fn index_ready(&self) -> Option<Arc<Index>> {
        if self.index_dirty {
            return None;
        }
        self.index.clone()
    }

    pub fn build_index(&mut self) {
        if self.search.rx.is_some() {
            return;
        }
        let roots = self.index_roots();
        let (tx, rx) = channel();
        self.jobs.spawn("Indexando almacenamiento", move |j| {
            let idx = Index::build(&roots, j)?;
            let n = idx.recs.len();
            idx.summary();
            let _ = tx.send(Arc::new(idx));
            Ok(format!("{n} elementos indexados"))
        });
        self.search.rx = Some(rx);
    }

    pub fn run_search(&mut self) {
        let Some(idx) = self.index_ready() else {
            self.search.run_after_index = true;
            self.build_index();
            return;
        };
        let mut q = self.search.q.clone();
        if self.search.scope_current {
            q.within = Some(self.cwd());
        }
        if q.is_empty() && q.within.is_none() {
            self.search.results.clear();
            self.search.total = 0;
            self.search.ran = false;
            return;
        }
        let t0 = Instant::now();
        self.search.direct_rx = None;
        if let Some(w) = &q.within {
            if !idx.covers(w) {
                // Carpeta fuera del índice (p. ej. /system): búsqueda directa.
                let roots = vec![w.clone()];
                let (tx, rx) = channel();
                self.jobs.spawn("Buscando", move |j| {
                    let (r, n) = search::run(&Arc::new(Index::build(&roots, j)?), &q);
                    let _ = tx.send((r, n));
                    Ok(format!("{n} resultado{}", if n == 1 { "" } else { "s" }))
                });
                self.search.direct_rx = Some(rx);
                self.search.sel.clear();
                return;
            }
        }
        let (r, n) = search::run(&idx, &q);
        self.search.took_ms = t0.elapsed().as_secs_f32() * 1000.0;
        self.search.results = r;
        self.search.total = n;
        self.search.sel.clear();
        self.search.ran = true;
        self.search.at = Instant::now();
    }

    /// Busca dentro de la carpeta de la pestaña `ti` (incluye subcarpetas).
    pub fn folder_search(&mut self, ti: usize, query: String) {
        let root = self.tabs[ti].path.clone();
        let (tx, rx) = channel();
        let q = Query { text: query.clone(), include_dirs: true, include_hidden: self.s.show_hidden, ..Default::default() };
        let name = self.tabs[ti].title();
        self.jobs.spawn(format!("Buscando en {name}"), move |j| {
            let idx = Arc::new(Index::build(&[root], j)?);
            let (r, n) = search::run(&idx, &q);
            let msg = format!("{n} resultado{}", if n == 1 { "" } else { "s" });
            let _ = tx.send((r, n));
            Ok(msg)
        });
        let t = &mut self.tabs[ti];
        t.sel.clear();
        t.scroll_top = true;
        t.find = Some(FolderFind { query, results: Vec::new(), total: 0, rx: Some(rx), at: Instant::now() });
    }

    pub fn run_analysis(&mut self) {
        if self.an.rx.is_some() {
            return;
        }
        let idx = self.index_ready();
        let roots = self.index_roots();
        let (tx, rx) = channel();
        self.jobs.spawn("Analizando espacio", move |j| {
            let idx = match idx {
                Some(i) => i,
                None => {
                    j.set_detail("Recorriendo el almacenamiento…");
                    Arc::new(Index::build(&roots, j)?)
                }
            };
            idx.summary();
            j.set_done(0);
            j.set_detail("Sumando tamaños…");
            let a = Analysis::compute(idx.clone(), j)?;
            let msg = format!("{} en {} archivos", util::human_size(a.total_bytes), a.total_files);
            let _ = tx.send((idx, a));
            Ok(msg)
        });
        self.an.rx = Some(rx);
        self.an.dups = None;
        self.an.sel.clear();
        self.an.deleted.clear();
    }

    pub fn find_dups(&mut self) {
        let Some(a) = self.an.analysis.clone() else { return };
        let min = self.an.dup_min;
        let within = self.an.cwd.clone().filter(|_| false);
        let (tx, rx) = channel();
        self.jobs.spawn("Buscando duplicados", move |j| {
            let g = crate::analyze::find_duplicates(&a.index, within.as_deref(), min, j)?;
            let wasted: u64 = g.iter().map(|g| g.wasted()).sum();
            let msg = format!("{} grupos · {} recuperables", g.len(), util::human_size(wasted));
            let _ = tx.send(g);
            Ok(msg)
        });
        self.an.dup_rx = Some(rx);
        self.an.sel.clear();
    }

    // ------------------------------------------------------------------ eventos

    fn handle_prompts(&mut self, ctx: &egui::Context) {
        for (id, text) in platform::take_prompt_results() {
            let Some(kind) = self.prompts.remove(&id) else { continue };
            let Some(text) = text else { continue };
            match kind {
                PromptKind::RenamePeer(code) => {
                    if !text.trim().is_empty() {
                        self.transfer.rename_peer(&code, &text);
                    }
                }
                PromptKind::FolderFind(ti) => {
                    let t = text.trim().to_string();
                    if !t.is_empty() && ti < self.tabs.len() {
                        self.folder_search(ti, t);
                    }
                }
                PromptKind::Rename(p) => match fsops::rename(&p, &text) {
                    Ok(new) => {
                        self.renamed(&p, &new);
                        self.reload_all(ctx);
                        self.index_dirty = self.index.is_some();
                    }
                    Err(e) => self.toast(format!("{e:#}")),
                },
                PromptKind::NewFolder(d) => match fsops::mkdir(&d, &text) {
                    Ok(_) => {
                        self.reload_all(ctx);
                        self.index_dirty = self.index.is_some();
                    }
                    Err(e) => self.toast(format!("{e:#}")),
                },
                PromptKind::NewFile(d) => match fsops::touch_file(&d, &text) {
                    Ok(_) => {
                        self.reload_all(ctx);
                        self.index_dirty = self.index.is_some();
                    }
                    Err(e) => self.toast(format!("{e:#}")),
                },
                PromptKind::CompressName => {
                    if let Some(Dialog::Compress(d)) = &mut self.dialog {
                        let t = text.trim();
                        if !t.is_empty() {
                            d.name = t.to_string();
                        }
                    }
                }
                PromptKind::CompressPassword => {
                    if let Some(Dialog::Compress(d)) = &mut self.dialog {
                        d.password = text;
                    }
                }
                PromptKind::ExtractPassword => {
                    if let Some(Dialog::Extract(d)) = &mut self.dialog {
                        d.password = text;
                    }
                }
                PromptKind::ArchivePassword => {
                    if let Some(Dialog::ArchiveView { archive, .. }) = &self.dialog {
                        let a = archive.clone();
                        self.view_archive(a, text);
                    }
                }
                PromptKind::P2pCode => {
                    self.tx.last_code = text.trim().to_string();
                    let paths = self.tx.outbox.clone();
                    match self.transfer.send_p2p(&text, paths) {
                        Ok(_) => {}
                        Err(e) => self.toast(format!("{e:#}")),
                    }
                }
                PromptKind::ManualIp => {
                    let t = text.trim();
                    let with_port = if t.contains(':') { t.to_string() } else { format!("{t}:{}", crate::transfer::LAN_PORT) };
                    match with_port.parse::<std::net::SocketAddr>() {
                        Ok(a) => {
                            let paths = self.tx.outbox.clone();
                            self.transfer.send_lan(a, &a.ip().to_string(), paths);
                        }
                        Err(_) => self.toast("Dirección inválida. Ejemplo: 192.168.1.20:47800"),
                    }
                }
                PromptKind::SearchText => {
                    self.search.q.text = text;
                    self.run_search();
                }
                PromptKind::SearchExts => {
                    self.search.q.exts = text;
                    self.run_search();
                }
                PromptKind::GoTo => {
                    let p = PathBuf::from(text.trim());
                    if p.is_dir() {
                        self.navigate(ctx, p);
                    } else {
                        self.toast("Esa carpeta no existe");
                    }
                }
            }
        }
    }

    /// Conteos por tipo y archivos recientes para la pantalla de inicio (a partir del índice).
    fn refresh_home_stats(&mut self) {
        let Some(idx) = self.index.clone() else { return };
        let ptr = Arc::as_ptr(&idx) as usize;
        if ptr == self.stats_ptr {
            return;
        }
        self.stats_ptr = ptr;
        let sum = idx.summary();
        self.recent = sum.recent.clone();
        self.kind_stats = sum.kinds.clone();
    }

    /// Actualiza un elemento renombrado en los resultados que están en pantalla.
    fn renamed(&mut self, old: &Path, new: &Path) {
        let Some(e) = Entry::from_path(new) else { return };
        let lists = self.tabs.iter_mut().filter_map(|t| t.find.as_mut()).map(|f| &mut f.results);
        for l in lists.chain([&mut self.search.results, &mut self.recent]) {
            for x in l.iter_mut().filter(|x| x.path == old) {
                *x = e.clone();
            }
        }
    }

    /// Quita de resultados y recientes lo que ya se borró o se movió.
    fn drop_gone(&mut self) {
        let gone = &self.gone;
        let keep = |e: &Entry| !e.path.ancestors().any(|a| gone.contains(a)) || e.path.symlink_metadata().is_ok();
        for f in self.tabs.iter_mut().filter_map(|t| t.find.as_mut()) {
            let n = f.results.len();
            f.results.retain(keep);
            f.total -= n - f.results.len();
        }
        let n = self.search.results.len();
        self.search.results.retain(keep);
        self.search.total -= n - self.search.results.len();
        self.recent.retain(keep);
        if !self.jobs.any_running() {
            self.gone.clear();
            // Si se canceló o falló, lo que sigue ahí vuelve a aparecer en el analizador.
            self.an.deleted.retain(|p| p.symlink_metadata().is_err());
            self.an.kids = None;
            self.an.dups_view = None;
        }
    }

    fn poll_background(&mut self, ctx: &egui::Context) {
        self.refresh_home_stats();
        self.thumbs.poll(ctx);
        for t in &mut self.tabs {
            if let Some(f) = &mut t.find {
                if let Some(rx) = &f.rx {
                    match rx.try_recv() {
                        Ok((r, n)) => {
                            f.results = r;
                            f.total = n;
                            f.rx = None;
                            f.at = Instant::now();
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => f.rx = None,
                        Err(_) => {}
                    }
                }
            }
        }
        // Unidades nuevas (USB, SD) y tema del sistema: se revisan cada pocos segundos.
        if self.last_roots_check.elapsed() > Duration::from_secs(3) {
            self.last_roots_check = Instant::now();
            let r = platform::storage_roots();
            if r != self.roots {
                self.roots = r;
            }
        }
        if self.s.theme == ThemeMode::System && self.last_night_check.elapsed() > Duration::from_secs(2) {
            self.last_night_check = Instant::now();
            let d = platform::system_dark();
            if d != self.system_dark {
                self.system_dark = d;
                self.apply_style(ctx);
            }
        }
        let (h, s) = (self.s.show_hidden, self.s.sort);
        for t in &mut self.tabs {
            t.poll(ctx, h, s);
        }
        let g = self.jobs.generation.load(std::sync::atomic::Ordering::Relaxed);
        if g != self.seen_gen {
            self.seen_gen = g;
            self.drop_gone();
            self.reload_all(ctx);
            self.index_dirty = self.index.is_some();
        }
        if let Some(rx) = &self.search.rx {
            if let Ok(idx) = rx.try_recv() {
                self.search.rx = None;
                self.index = Some(idx);
                self.index_dirty = false;
                if self.search.run_after_index {
                    self.search.run_after_index = false;
                    self.run_search();
                }
            } else if !self.jobs.list().iter().any(|j| j.title == "Indexando almacenamiento" && j.is_running()) {
                self.search.rx = None;
            }
        }
        if let Some(rx) = &self.search.direct_rx {
            match rx.try_recv() {
                Ok((r, n)) => {
                    self.search.direct_rx = None;
                    self.search.results = r;
                    self.search.total = n;
                    self.search.ran = true;
                    self.search.at = Instant::now();
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.search.direct_rx = None,
                Err(_) => {}
            }
        }
        if let Some(rx) = &self.an.rx {
            if let Ok((idx, a)) = rx.try_recv() {
                self.an.rx = None;
                self.index = Some(idx);
                self.index_dirty = false;
                if self.an.cwd.is_none() {
                    self.an.cwd = a.index.roots.first().cloned();
                }
                self.an.analysis = Some(Arc::new(a));
                self.an.kids = None;
            } else if !self.jobs.list().iter().any(|j| j.title == "Analizando espacio" && j.is_running()) {
                self.an.rx = None;
            }
        }
        if let Some(rx) = &self.an.dup_rx {
            if let Ok(g) = rx.try_recv() {
                self.an.dup_rx = None;
                self.an.dups = Some(Arc::new(g));
                self.an.dups_view = None;
            } else if !self.jobs.list().iter().any(|j| j.title == "Buscando duplicados" && j.is_running()) {
                self.an.dup_rx = None;
            }
        }
        if let Some(t) = &self.tx.size_rx {
            if let Ok(r) = t.rx.try_recv() {
                self.tx.size_rx = None;
                self.tx.outbox_size = Some(r);
            }
        }
        match &mut self.dialog {
            Some(Dialog::Props { size, rx, .. }) => {
                if let Some(r) = rx.as_ref().and_then(|t| t.rx.try_recv().ok()) {
                    *size = Some(r);
                    *rx = None;
                }
            }
            Some(Dialog::ArchiveView { items, rx, .. }) => {
                if let Some(r) = rx.as_ref().and_then(|r| r.try_recv().ok()) {
                    *items = Some(r);
                    *rx = None;
                }
            }
            _ => {}
        }
        let inc = platform::take_incoming();
        if !inc.is_empty() {
            self.incoming.extend(inc);
            self.page = Page::Files;
            self.dialog = Some(Dialog::Incoming);
        }
        if !self.all_files_ok && self.last_perm_check.elapsed() > Duration::from_millis(800) {
            self.last_perm_check = Instant::now();
            self.all_files_ok = platform::has_all_files_access();
            if self.all_files_ok {
                self.reload_all(ctx);
                self.build_index();
            } else {
                ctx.request_repaint_after(Duration::from_millis(900));
            }
        }
    }

    /// Botón "atrás" de Android (o Esc en escritorio).
    fn handle_back(&mut self, ctx: &egui::Context) {
        let back = ctx.input(|i| i.key_pressed(Key::BrowserBack) || i.key_pressed(Key::Escape));
        if !back {
            return;
        }
        if self.dialog.is_some() {
            self.dialog = None;
            return;
        }
        if self.page == Page::Search && !self.search.sel.is_empty() {
            self.search.sel.clear();
            return;
        }
        if self.page == Page::Analyze && !self.an.sel.is_empty() {
            self.an.sel.clear();
            return;
        }
        if self.page == Page::Analyze && self.an.tab == AnTab::Folders {
            if let (Some(cwd), Some(a)) = (&self.an.cwd, &self.an.analysis) {
                if !a.index.roots.contains(cwd) {
                    self.an.cwd = cwd.parent().map(|p| p.to_path_buf());
                    return;
                }
            }
        }
        match self.page {
            Page::Home => {
                platform::move_to_back();
                return;
            }
            Page::Analyze => {
                self.page = Page::Home;
                return;
            }
            Page::Files => {}
            _ => {
                self.page = if self.s.start_home { Page::Home } else { Page::Files };
                return;
            }
        }
        if !self.tabs[self.cur].sel.is_empty() {
            self.tabs[self.cur].sel.clear();
            return;
        }
        if self.tabs[self.cur].find.is_some() {
            self.tabs[self.cur].find = None;
            return;
        }
        let (h, s) = (self.s.show_hidden, self.s.sort);
        let t = &mut self.tabs[self.cur];
        if let Some(prev) = t.back.pop() {
            let cur = std::mem::replace(&mut t.path, prev);
            t.fwd.push(cur);
            t.sel.clear();
            t.pending_pop = true;
            t.load(ctx, h, s);
            self.save();
            return;
        }
        if let Some(parent) = t.path.parent().map(|p| p.to_path_buf()) {
            if !self.roots.iter().any(|r| r.1 == t.path) {
                t.path = parent;
                t.pending_pop = true;
                t.load(ctx, h, s);
                self.save();
                return;
            }
        }
        if self.s.start_home {
            self.page = Page::Home;
        } else {
            platform::move_to_back();
        }
    }

    // ------------------------------------------------------------------ dibujo

    fn bottom_nav(&mut self, ui: &mut Ui) {
        let th = self.th.clone();
        let items = [
            (Page::Home, "🏠", "Inicio"),
            (Page::Files, "🗀", "Archivos"),
            (Page::Search, "🔍", "Buscar"),
            (Page::Transfer, "📡", "Enviar"),
            (Page::Settings, "⚙", "Ajustes"),
        ];
        let cur_page = if self.page == Page::Analyze { Page::Home } else { self.page };
        let idx = items.iter().position(|it| it.0 == cur_page).unwrap_or(0) as f32;
        let x = ui.ctx().animate_value_with_time(egui::Id::new("nav_pill"), idx, self.s.dur(0.25));
        let labels = self.s.nav_labels;
        let h = if labels { 62.0 } else { 50.0 };
        let w = ui.available_width() / items.len() as f32;
        let origin = ui.cursor().min;
        // Píldora con degradado que se desliza hasta la pestaña activa.
        let icon_y = if labels { origin.y + 22.0 } else { origin.y + h / 2.0 };
        let pill = egui::Rect::from_center_size(egui::pos2(origin.x + w * (x + 0.5), icon_y), vec2(58.0, 32.0));
        w::theme_grad(ui.painter(), pill, CornerRadius::same(16), &th, 0.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (i, (pg, icon, label)) in items.into_iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(vec2(w, h), egui::Sense::click());
                let near = (1.0 - (x - i as f32).abs()).clamp(0.0, 1.0);
                let col = w::with_alpha(Color32::WHITE, (255.0 * near) as u8);
                let p = ui.painter();
                let c = egui::pos2(rect.center().x, icon_y);
                w::paint_glyph(p, c, icon, th.weak(), 19.0);
                if near > 0.01 {
                    w::paint_glyph(p, c, icon, col, 19.0);
                }
                if labels {
                    let active = cur_page == pg;
                    p.text(egui::pos2(rect.center().x, rect.min.y + 50.0), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(12.0), if active { th.text() } else { th.weak() });
                }
                if resp.clicked() {
                    self.page = pg;
                    if pg == Page::Transfer && !self.tx.outbox.is_empty() && self.tx.method == Method::Lan {
                        self.transfer.start_discovery();
                    }
                }
            }
        });
    }

    fn jobs_panel(&mut self, ui: &mut Ui) {
        let th = self.th.clone();
        let list = self.jobs.list();
        for j in list.iter().rev().take(4).rev() {
            let st = j.state.lock().clone();
            if st != JobState::Running {
                let at = *self.dismiss_at.entry(j.id).or_insert_with(|| {
                    Instant::now() + if matches!(st, JobState::Failed(_)) { Duration::from_secs(12) } else { Duration::from_secs(4) }
                });
                if Instant::now() >= at {
                    self.jobs.dismiss(j.id);
                    self.dismiss_at.remove(&j.id);
                    continue;
                }
                ui.ctx().request_repaint_after(Duration::from_millis(500));
                // Las terminadas se muestran en una sola línea compacta.
                let (icon, col, msg) = match &st {
                    JobState::Done(m) => ("✔", Color32::from_rgb(0x43, 0xA0, 0x47), m.clone()),
                    JobState::Failed(m) => ("⚠", Color32::from_rgb(0xE5, 0x39, 0x35), m.clone()),
                    _ => ("✖", th.weak(), "Cancelado".to_string()),
                };
                let mut close = false;
                egui::Frame::new()
                    .fill(th.card())
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(12, 4))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icon).color(col).size(15.0));
                            // El resultado ya dice qué se hizo; con el título delante se recortaba lo importante.
                            let txt = if matches!(st, JobState::Done(_)) { msg.clone() } else { format!("{}: {msg}", j.title) };
                            let txt = w::elide(ui, &txt, &egui::FontId::proportional(13.5), ui.available_width() - 48.0);
                            ui.label(RichText::new(txt).size(13.5));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                close = w::icon_button(ui, "✖", &th).clicked();
                            });
                        });
                    });
                if close {
                    self.jobs.dismiss(j.id);
                }
                ui.add_space(3.0);
                continue;
            }
            egui::Frame::new()
                .fill(th.card())
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (icon, col) = match &st {
                            JobState::Running => ("⏳", th.accent),
                            JobState::Done(_) => ("✔", Color32::from_rgb(0x43, 0xA0, 0x47)),
                            JobState::Failed(_) => ("⚠", Color32::from_rgb(0xE5, 0x39, 0x35)),
                            JobState::Cancelled => ("✖", th.weak()),
                        };
                        ui.label(RichText::new(icon).color(col).size(16.0));
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 48.0);
                            ui.label(RichText::new(&j.title).size(14.5).strong());
                            let sub = match &st {
                                JobState::Running => {
                                    let mut s = j.detail.lock().clone();
                                    let sp = j.speed();
                                    if let Some(f) = j.fraction() {
                                        let total = j.total.load(std::sync::atomic::Ordering::Relaxed);
                                        let done = j.done.load(std::sync::atomic::Ordering::Relaxed);
                                        let eta = if sp > 1.0 { util::human_duration((total - done.min(total)) as f64 / sp) } else { "…".into() };
                                        if total > 4096 {
                                            s = format!("{:.0}% · {} · {} · faltan {} — {s}", f * 100.0, util::human_size(done), util::human_speed(sp), eta);
                                        } else {
                                            s = format!("{:.0}% — {s}", f * 100.0);
                                        }
                                    }
                                    s
                                }
                                JobState::Done(m) => m.clone(),
                                JobState::Failed(m) => m.clone(),
                                JobState::Cancelled => "Cancelado".into(),
                            };
                            let sub = w::elide(ui, &sub, &egui::FontId::proportional(12.5), ui.available_width());
                            ui.label(RichText::new(sub).size(12.5).color(th.weak()));
                            if st == JobState::Running {
                                let f = j.fraction();
                                match f {
                                    Some(f) => w::ratio_bar(ui, f, th.accent, &th, 5.0),
                                    None => {
                                        let t = ui.input(|i| i.time) as f32;
                                        let x = (t * 0.8).fract();
                                        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), egui::Sense::hover());
                                        ui.painter().rect_filled(rect, CornerRadius::same(2), th.line());
                                        let seg = egui::Rect::from_min_size(egui::pos2(rect.min.x + rect.width() * (x * 1.3 - 0.3).max(0.0), rect.min.y), vec2(rect.width() * 0.3, 5.0)).intersect(rect);
                                        ui.painter().rect_filled(seg, CornerRadius::same(2), th.accent);
                                        ui.ctx().request_repaint_after(Duration::from_millis(33));
                                    }
                                }
                            }
                        });
                        let r = w::icon_button(ui, "✖", &th);
                        if r.clicked() {
                            if st == JobState::Running {
                                j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                            } else {
                                self.jobs.dismiss(j.id);
                            }
                        }
                    });
                });
            ui.add_space(4.0);
        }
        // Avisos breves.
        self.toasts.retain(|t| t.1.elapsed() < Duration::from_millis(3200));
        if let Some((msg, _)) = self.toasts.last() {
            egui::Frame::new()
                .fill(if th.dark { Color32::from_gray(60) } else { Color32::from_gray(40) })
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(msg).color(Color32::WHITE).size(14.0));
                });
            ui.ctx().request_repaint_after(Duration::from_millis(400));
        }
    }

    #[cfg(not(target_os = "android"))]
    fn desk_prompt(&mut self, ctx: &egui::Context) {
        let Some(req) = platform::desk_prompt() else {
            self.desk_text.clear();
            return;
        };
        if self.desk_text.is_empty() && !req.initial.is_empty() {
            self.desk_text = req.initial.clone();
        }
        let mut answer: Option<Option<String>> = None;
        egui::Modal::new(egui::Id::new("desk_prompt")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading(&req.title);
            let r = ui.add(egui::TextEdit::singleline(&mut self.desk_text).hint_text(&req.hint).password(req.password).desired_width(300.0));
            r.request_focus();
            ui.horizontal(|ui| {
                if ui.button("Cancelar").clicked() {
                    answer = Some(None);
                }
                if ui.button("Aceptar").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    answer = Some(Some(self.desk_text.clone()));
                }
            });
        });
        if let Some(a) = answer {
            platform::desk_prompt_answer(req.id, a);
            self.desk_text.clear();
        }
    }
}

fn d_is_empty(p: &Path) -> bool {
    std::fs::read_dir(p).map(|mut r| r.next().is_none()).unwrap_or(false)
}

pub fn default_recv_dir(home: &Path) -> PathBuf {
    let d = home.join("Download");
    if d.is_dir() { d.join("MiauFiles") } else { home.join("MiauFiles") }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.started {
            self.started = true;
            self.reload_all(&ctx);
            if self.all_files_ok {
                self.build_index(); // para la pantalla de inicio (conteos y recientes)
            }
        }
        self.handle_prompts(&ctx);
        self.poll_background(&ctx);
        // Termina la animación de tecla y abre la carpeta.
        if let Some((p, at)) = &self.press {
            if at.elapsed().as_secs_f32() >= self.s.dur(crate::ui_files::PRESS_SECS) {
                let p = p.clone();
                self.press = None;
                self.navigate(&ctx, p);
            }
        }
        self.handle_back(&ctx);

        let th = self.th.clone();
        // Barras del sistema: la ventana dibuja detrás de ellas, así que se dejan libres.
        let ins = system_insets(&ctx);
        if ins[0] > 0.5 {
            egui::Panel::top("inset_top").exact_size(ins[0]).resizable(false).show_separator_line(false)
                .frame(egui::Frame::new().fill(th.bg())).show(ui, |_| {});
        }
        if ins[1] > 0.5 {
            egui::Panel::bottom("inset_bottom").exact_size(ins[1]).resizable(false).show_separator_line(false)
                .frame(egui::Frame::new().fill(th.bg())).show(ui, |_| {});
        }
        if ins[2] > 0.5 {
            egui::Panel::left("inset_left").exact_size(ins[2]).resizable(false).show_separator_line(false)
                .frame(egui::Frame::new().fill(th.bg())).show(ui, |_| {});
        }
        if ins[3] > 0.5 {
            egui::Panel::right("inset_right").exact_size(ins[3]).resizable(false).show_separator_line(false)
                .frame(egui::Frame::new().fill(th.bg())).show(ui, |_| {});
        }
        egui::Panel::bottom("nav")
            .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin { left: 0, right: 0, top: 2, bottom: 4 }).stroke(egui::Stroke::new(1.0, th.line())))
            .show(ui, |ui| self.bottom_nav(ui));
        let has_jobs = !self.jobs.list().is_empty() || !self.toasts.is_empty();
        if has_jobs {
            egui::Panel::bottom("jobs")
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(th.bg()).inner_margin(egui::Margin::symmetric(8, 4)))
                .show(ui, |ui| self.jobs_panel(ui));
        }
        // Fuera de «Enviar» no se buscan equipos (dejaba el Wi‑Fi escuchando todo el tiempo).
        if self.page != Page::Transfer && self.transfer.discovering() {
            self.transfer.stop_discovery();
        }
        if self.save_pending && !ctx.input(|i| i.pointer.any_down()) {
            self.save();
        }
        // Transición suave al cambiar de página.
        if self.page != self.last_page {
            self.last_page = self.page;
            self.page_at = Instant::now();
        }
        let a = w::anim_progress(ui, self.page_at, self.s.dur(0.22));
        ui.scope(|ui| {
            ui.multiply_opacity(0.25 + 0.75 * a);
            match self.page {
                Page::Home => self.home_page(ui),
                Page::Files => self.files_page(ui),
                Page::Search => self.search_page(ui),
                Page::Analyze => self.analyze_page(ui),
                Page::Transfer => self.transfer_page(ui),
                Page::Settings => self.settings_page(ui),
            }
        });
        // Momento en que se abrió el diálogo actual (para la animación de la hoja).
        let d = self.dialog.as_ref().map(std::mem::discriminant);
        if d != self.last_dialog {
            if d.is_some() && self.last_dialog.is_none() {
                self.dialog_at = Instant::now();
            }
            self.last_dialog = d;
        }
        self.dialogs(&ctx);
        #[cfg(not(target_os = "android"))]
        self.desk_prompt(&ctx);
    }

    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        self.th.bg().to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save();
    }
}

/// Márgenes del sistema en puntos (arriba, abajo, izquierda, derecha). También quedan guardados
/// en la memoria de egui para que las hojas inferiores no queden debajo de los botones.
pub fn system_insets(ctx: &egui::Context) -> [f32; 4] {
    let mut px = platform::insets_px();
    #[cfg(not(target_os = "android"))]
    if let Ok(s) = std::env::var("MIAU_INSETS") {
        let v: Vec<f32> = s.split(',').filter_map(|x| x.parse().ok()).collect();
        if v.len() == 4 {
            px = [v[0], v[1], v[2], v[3]];
        }
    }
    let ppp = if platform::IS_ANDROID { ctx.pixels_per_point() } else { 1.0 };
    let pts = px.map(|v| (v / ppp).max(0.0));
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("system_insets"), pts));
    pts
}

pub fn job_running(jobs: &[Arc<Job>], title: &str) -> bool {
    jobs.iter().any(|j| j.title == title && j.is_running())
}
