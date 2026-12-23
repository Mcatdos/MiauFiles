//! Banco de pruebas de escritorio: ejecuta un guion de pasos (MIAU_SCRIPT, separados por «;»)
//! y guarda capturas en MIAU_OUT. Sirve para revisar la interfaz sin un teléfono.

use std::path::PathBuf;

use crate::app::{AnTab, App, Dialog, Page};
use crate::archive::Format;

pub fn window_size() -> (f32, f32) {
    let s = std::env::var("MIAU_SIZE").unwrap_or_default();
    if let Some((a, b)) = s.split_once('x') {
        if let (Ok(w), Ok(h)) = (a.parse(), b.parse()) {
            return (w, h);
        }
    }
    (400.0, 860.0)
}

pub struct Scripted {
    pub app: App,
    steps: Vec<String>,
    pos: usize,
    wait: u32,
    waiting_jobs: bool,
    shot_busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pause_until: Option<std::time::Instant>,
    out: PathBuf,
}

impl Scripted {
    pub fn new(app: App) -> Scripted {
        let steps: Vec<String> = std::env::var("MIAU_SCRIPT")
            .unwrap_or_default()
            .split(';')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        let out = PathBuf::from(std::env::var("MIAU_OUT").unwrap_or_else(|_| "/tmp".into()));
        Scripted { app, steps, pos: 0, wait: 8, waiting_jobs: false, shot_busy: Default::default(), pause_until: None, out }
    }

    fn step(&mut self, ctx: &egui::Context, s: &str) {
        let (cmd, arg) = s.split_once(':').unwrap_or((s, ""));
        let a = &mut self.app;
        match cmd {
            "wait" => self.wait = arg.parse().unwrap_or(10),
            "pause" => self.pause_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(arg.parse().unwrap_or(500))),
            "waitjobs" => self.waiting_jobs = true,
            "page" => {
                a.page = match arg {
                    "home" => Page::Home,
                    "search" => Page::Search,
                    "analyze" => Page::Analyze,
                    "transfer" => Page::Transfer,
                    "settings" => Page::Settings,
                    _ => Page::Files,
                }
            }
            "cd" => a.navigate(ctx, PathBuf::from(arg)),
            "newtab" => a.new_tab(ctx, PathBuf::from(arg)),
            "tab" => a.cur = arg.parse::<usize>().unwrap_or(0).min(a.tabs.len() - 1),
            "sel" => {
                let i: usize = arg.parse().unwrap_or(0);
                let t = a.tab();
                if let Some(e) = t.entries.get(i) {
                    let p = e.path.clone();
                    t.sel.insert(p);
                }
            }
            "selname" => {
                let t = a.tab();
                if let Some(e) = t.entries.iter().find(|e| e.name == arg) {
                    let p = e.path.clone();
                    t.sel.insert(p);
                }
            }
            "clearsel" => a.tab().sel.clear(),
            "copy" | "cut" => {
                let v: Vec<PathBuf> = a.tab().sel.iter().cloned().collect();
                a.set_clip(v, cmd == "cut");
                a.tab().sel.clear();
            }
            "paste" => {
                let d = a.cwd();
                a.paste_into(d);
            }
            "item" => {
                let i: usize = arg.parse().unwrap_or(0);
                if let Some(e) = a.tab().entries.get(i) {
                    a.dialog = Some(Dialog::ItemMenu(e.path.clone()));
                }
            }
            "sort" => a.dialog = Some(Dialog::Sort),
            "roots" => a.dialog = Some(Dialog::Roots),
            "folder" => a.dialog = Some(Dialog::FolderMenu),
            "close" => a.dialog = None,
            "props" => {
                let v: Vec<PathBuf> = a.tab().sel.iter().cloned().collect();
                a.props(v, ctx);
            }
            "compressdlg" => {
                let v: Vec<PathBuf> = a.tab().sel.iter().cloned().collect();
                let d = a.cwd();
                a.open_compress(v, d);
            }
            "compress" => {
                let v: Vec<PathBuf> = a.tab().sel.iter().cloned().collect();
                let d = a.cwd();
                a.open_compress(v, d);
                if let Some(Dialog::Compress(mut c)) = a.dialog.take() {
                    c.fmt = Format::ALL.iter().copied().find(|f| f.ext() == arg).unwrap_or(Format::Zip);
                    c.name = format!("prueba_{}", arg.replace('.', "_"));
                    a.do_compress(&c);
                }
                a.tab().sel.clear();
            }
            "extract" => {
                let p = a.cwd().join(arg);
                a.open_extract(p);
                if let Some(Dialog::Extract(d)) = a.dialog.take() {
                    a.do_extract(&d);
                }
            }
            "view" => {
                let p = a.cwd().join(arg);
                a.view_archive(p, String::new());
            }
            "search" => {
                a.page = Page::Search;
                a.search.q.text = arg.to_string();
                a.run_search();
            }
            "searchkind" => {
                a.search.q.kind = crate::util::Kind::FILE_KINDS.iter().copied().find(|k| k.label() == arg);
                a.run_search();
            }
            "searchsel" => {
                let i: usize = arg.parse().unwrap_or(0);
                if let Some(e) = a.search.results.get(i) {
                    a.search.sel.insert(e.path.clone());
                }
            }
            "analyze" => {
                a.page = Page::Analyze;
                a.run_analysis();
            }
            "antab" => {
                a.an.tab = match arg {
                    "largest" => AnTab::Largest,
                    "dups" => AnTab::Duplicates,
                    "types" => AnTab::Types,
                    _ => AnTab::Folders,
                }
            }
            "dupmin" => a.an.dup_min = arg.parse().unwrap_or(1),
            "dups" => a.find_dups(),
            "dupsel" => {
                if let Some(g) = a.an.dups.clone() {
                    for g in g.iter() {
                        for p in g.paths.iter().skip(1) {
                            a.an.sel.insert(p.clone());
                        }
                    }
                }
            }
            "recv" => {
                if let Err(e) = a.transfer.start_receiving() {
                    eprintln!("recv: {e}");
                }
            }
            "recvdir" => *a.transfer.recv_dir.lock() = PathBuf::from(arg),
            "p2precv" => match a.transfer.start_p2p_receiving() {
                Ok(c) => {
                    let _ = std::fs::write(self.out.join("p2p_code.txt"), c);
                }
                Err(e) => eprintln!("p2p: {e}"),
            },
            "outbox" => {
                let v: Vec<PathBuf> = a.tab().sel.iter().cloned().collect();
                a.send_paths(ctx, v);
            }
            "sendlan" => {
                let addr: std::net::SocketAddr = arg.parse().expect("addr");
                let v = a.tx.outbox.clone();
                a.transfer.send_lan(addr, "prueba", v);
            }
            "sendp2p" => {
                let code = std::fs::read_to_string(arg).unwrap_or_else(|_| arg.to_string());
                let v = a.tx.outbox.clone();
                if let Err(e) = a.transfer.send_p2p(&code, v) {
                    eprintln!("p2p send: {e}");
                }
            }
            "method" => {
                a.tx.method = match arg {
                    "bt" => crate::app::Method::Bluetooth,
                    "net" => crate::app::Method::Internet,
                    _ => crate::app::Method::Lan,
                }
            }
            "incoming" => {
                crate::platform::desk_push_incoming(arg.split(',').map(PathBuf::from).collect());
            }
            "theme" => {
                a.s.theme = match arg {
                    "light" => crate::app::ThemeMode::Light,
                    "amoled" => crate::app::ThemeMode::Amoled,
                    _ => crate::app::ThemeMode::Dark,
                };
                a.apply_style(ctx);
            }
            "palette" => {
                let i: usize = arg.parse().unwrap_or(0);
                let p = crate::app::PALETTES[i % crate::app::PALETTES.len()];
                a.s.color1 = p.1;
                a.s.color2 = p.2;
                a.apply_style(ctx);
            }
            "viewmode" => {
                a.s.view = match arg {
                    "icons" => crate::app::ViewMode::Icons,
                    "compact" => crate::app::ViewMode::Compact,
                    _ => crate::app::ViewMode::Details,
                };
            }
            "viewdlg" => a.dialog = Some(Dialog::View),
            "findq" => {
                let c = a.cur;
                a.folder_search(c, arg.to_string());
            }
            "animspeed" => a.s.anim_speed = arg.parse().unwrap_or(1.0),
            "pressname" => {
                if let Some(e) = a.tab().entries.iter().find(|e| e.name == arg) {
                    let p = e.path.clone();
                    a.press_open(ctx, p);
                }
            }
            "peers" => {
                for p in a.transfer.peers.lock().iter() {
                    eprintln!("PEER {} {}", p.name, p.addr);
                }
            }
            "scanonly" => a.transfer.scan_lan(),
            "clipstate" => eprintln!("CLIP: {}", if a.clip.is_some() { "lleno" } else { "vacío" }),
            "homemore" => a.home_more = true,
            "jobs" => {
                for j in a.jobs.list() {
                    eprintln!("JOB {} => {:?}", j.title, j.state.lock());
                }
            }
            "shot" => {
                let name = arg.to_string();
                let out = self.out.clone();
                let flag = self.shot_busy.clone();
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                let c = ctx.clone();
                ctx.request_screenshot(move |img| {
                    let [w, h] = img.size;
                    let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
                    for p in &img.pixels {
                        ppm.extend_from_slice(&[p.r(), p.g(), p.b()]);
                    }
                    let _ = std::fs::write(out.join(format!("{name}.ppm")), ppm);
                    eprintln!("captura {name}");
                    flag.store(false, std::sync::atomic::Ordering::SeqCst);
                    c.request_repaint();
                });
            }
            "quit" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => eprintln!("paso desconocido: {s}"),
        }
    }
}

impl eframe::App for Scripted {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let busy = self.shot_busy.load(std::sync::atomic::Ordering::SeqCst);
        // Terminado el guion ya no se repinta: así se puede medir el consumo en reposo.
        if self.pos < self.steps.len() && !busy {
            if let Some(t) = self.pause_until {
                if std::time::Instant::now() < t {
                    ctx.request_repaint();
                    self.app.ui(ui, frame);
                    return;
                }
                self.pause_until = None;
            }
            if self.waiting_jobs {
                if !self.app.jobs.any_running() {
                    self.waiting_jobs = false;
                    self.wait = 6;
                }
            } else if self.wait > 0 {
                self.wait -= 1;
            } else if self.pos < self.steps.len() {
                let s = self.steps[self.pos].clone();
                self.pos += 1;
                eprintln!("paso: {s}");
                self.step(&ctx, &s);
                self.wait = 6;
            }
            ctx.request_repaint();
        }
        self.app.ui(ui, frame);
    }
}
