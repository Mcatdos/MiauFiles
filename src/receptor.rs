//! MiauFiles Receptor: app de escritorio (Linux) que sólo recibe lo que envías desde el teléfono
//! por red local, internet (P2P) o Bluetooth. Usa exactamente el mismo protocolo que la app.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{vec2, Color32, CornerRadius, RichText, Ui};

use crate::bt_linux::{self, BtServer};
use crate::jobs::{JobState, Jobs};
use crate::transfer::{self, Transfer};
use crate::util;
use crate::widgets::{self as w, Theme};

#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(default)]
struct Cfg {
    recv_dir: Option<PathBuf>,
    lan: bool,
    p2p: bool,
    bt: bool,
}

impl Default for Cfg {
    fn default() -> Self {
        Cfg { recv_dir: None, lan: true, p2p: true, bt: true }
    }
}

pub struct Receptor {
    th: Theme,
    cfg: Cfg,
    data_dir: PathBuf,
    jobs: Jobs,
    transfer: Transfer,
    bt: Option<BtServer>,
    bt_err: Option<String>,
    bt_rx: Option<Receiver<Result<BtServer, String>>>,
    lan_err: Option<String>,
    p2p_err: Option<String>,
    pick_rx: Option<Receiver<Option<PathBuf>>>,
    notified: HashSet<u64>,
    dismiss_at: std::collections::HashMap<u64, Instant>,
    toast: Option<(String, Instant)>,
    started: bool,
}

fn downloads_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()));
    let xdg = std::process::Command::new("xdg-user-dir")
        .arg("DOWNLOAD")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| p.is_dir() && p != &home);
    xdg.unwrap_or_else(|| {
        for n in ["Descargas", "Downloads"] {
            if home.join(n).is_dir() {
                return home.join(n);
            }
        }
        home.clone()
    })
    .join("MiauFiles")
}

impl Receptor {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Receptor {
        let ctx = cc.egui_ctx.clone();
        crate::setup_fonts(&ctx);
        crate::platform::set_ctx(&ctx);
        let base = std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".config"));
        let data_dir = base.join("miaufiles-receptor");
        let _ = std::fs::create_dir_all(&data_dir);
        let cfg: Cfg = std::fs::read(data_dir.join("config.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let recv = cfg.recv_dir.clone().unwrap_or_else(downloads_dir);
        let jobs = Jobs::default();
        jobs.set_ctx(ctx.clone());
        let transfer = Transfer::new(jobs.clone(), data_dir.clone(), recv);
        let th = Theme::default();
        let mut v = egui::Visuals::dark();
        v.panel_fill = th.bg();
        v.override_text_color = Some(th.text());
        v.selection.bg_fill = th.accent;
        ctx.set_visuals(v);
        ctx.global_style_mut(|st| {
            st.spacing.item_spacing = vec2(8.0, 8.0);
            st.spacing.button_padding = vec2(12.0, 8.0);
        });
        Receptor {
            th,
            cfg,
            data_dir,
            jobs,
            transfer,
            bt: None,
            bt_err: None,
            bt_rx: None,
            lan_err: None,
            p2p_err: None,
            pick_rx: None,
            notified: HashSet::new(),
            dismiss_at: Default::default(),
            toast: None,
            started: false,
        }
    }

    fn save(&mut self) {
        self.cfg.recv_dir = Some(self.transfer.recv_dir.lock().clone());
        if let Ok(b) = serde_json::to_vec_pretty(&self.cfg) {
            let _ = std::fs::write(self.data_dir.join("config.json"), b);
        }
    }

    fn set_lan(&mut self, on: bool) {
        self.lan_err = None;
        if on {
            if let Err(e) = self.transfer.start_receiving() {
                self.lan_err = Some(format!("{e:#}"));
            }
        } else {
            self.transfer.stop_lan();
        }
    }

    fn set_p2p(&mut self, on: bool) {
        self.p2p_err = None;
        if on {
            if let Err(e) = self.transfer.start_p2p_receiving() {
                self.p2p_err = Some(format!("{e:#}"));
            }
        } else {
            self.transfer.stop_p2p();
        }
    }

    fn set_bt(&mut self, on: bool) {
        self.bt_err = None;
        if on {
            let (tx, rx) = channel();
            let jobs = self.jobs.clone();
            let dir = self.transfer.recv_dir.clone();
            self.transfer.runtime().spawn(async move {
                let r = BtServer::start(jobs, dir, Arc::new(|_m: String| {})).await.map_err(|e| format!("{e:#}"));
                let _ = tx.send(r);
            });
            self.bt_rx = Some(rx);
        } else if let Some(bt) = self.bt.take() {
            self.transfer.runtime().spawn(async move { bt.stop().await });
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.bt_rx {
            if let Ok(r) = rx.try_recv() {
                self.bt_rx = None;
                match r {
                    Ok(s) => self.bt = Some(s),
                    Err(e) => self.bt_err = Some(e),
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(200));
            }
        }
        if let Some(rx) = &self.pick_rx {
            if let Ok(r) = rx.try_recv() {
                self.pick_rx = None;
                if let Some(p) = r {
                    *self.transfer.recv_dir.lock() = p;
                    self.save();
                }
            }
        }
        // Notificación de escritorio al terminar cada recepción.
        for j in self.jobs.list() {
            if self.notified.contains(&j.id) {
                continue;
            }
            if let JobState::Done(m) = &*j.state.lock() {
                self.notified.insert(j.id);
                let (s, b) = ("Archivos recibidos".to_string(), m.clone());
                self.transfer.runtime().spawn(async move { bt_linux::desktop_notify(&s, &b).await });
            }
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        let th = self.th.clone();
        w::grad_card(ui, &th, th.accent, th.accent2, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(46.0, 46.0), egui::Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(14), w::with_alpha(Color32::WHITE, 40));
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, "📥", egui::FontId::proportional(24.0), Color32::WHITE);
                ui.vertical(|ui| {
                    ui.label(RichText::new("MiauFiles Receptor").size(21.0).strong());
                    ui.label(RichText::new(format!("Esta PC aparece como «{}»", self.transfer.device_name)).size(13.0));
                });
            });
        });
    }

    fn folder_card(&mut self, ui: &mut Ui) {
        let th = self.th.clone();
        let dir = self.transfer.recv_dir.lock().clone();
        w::card(ui, &th, |ui| {
            ui.label(RichText::new("📁 Carpeta de destino").size(16.0).strong());
            ui.label(RichText::new(dir.to_string_lossy()).size(13.5).color(th.weak()));
            ui.horizontal(|ui| {
                if w::secondary(ui, "Cambiar…", false, &th).clicked() && self.pick_rx.is_none() {
                    let (tx, rx) = channel();
                    let start = dir.clone();
                    self.transfer.runtime().spawn(async move {
                        let r = rfd::AsyncFileDialog::new().set_title("Carpeta para lo recibido").set_directory(&start).pick_folder().await;
                        let _ = tx.send(r.map(|h| h.path().to_path_buf()));
                    });
                    self.pick_rx = Some(rx);
                }
                if w::secondary(ui, "Abrir carpeta", false, &th).clicked() {
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
                }
            });
        });
    }

    fn methods(&mut self, ui: &mut Ui) {
        let th = self.th.clone();
        // Red local
        w::card(ui, &th, |ui| {
            let mut on = self.cfg.lan;
            if w::toggle_row(ui, "📶 Red local (Wi‑Fi / cable)", &mut on, &th) {
                self.cfg.lan = on;
                self.set_lan(on);
                self.save();
            }
            if let Some(e) = &self.lan_err {
                ui.label(RichText::new(e).color(Color32::from_rgb(0xFF, 0x7A, 0x7A)).size(13.0));
            } else if let Some(port) = self.transfer.lan_port() {
                let ips: Vec<String> = transfer::local_ipv4().into_iter().map(|(ip, _)| format!("{ip}:{port}")).collect();
                ui.label(RichText::new(format!("Lista. En el teléfono: Enviar › Red local › «{}».", self.transfer.device_name)).size(13.0).color(th.weak()));
                ui.label(RichText::new(format!("Dirección: {}", if ips.is_empty() { "sin red".into() } else { ips.join(" · ") })).size(13.0).color(th.weak()));
                ui.label(RichText::new("Si el teléfono no ve esta PC o falla al enviar, casi siempre es el cortafuegos.").size(12.0).color(th.weak()));
                if w::secondary(ui, "🛡 Permitir en el cortafuegos", false, &th).clicked() {
                    self.toast = Some((open_firewall(), Instant::now()));
                }
            }
        });
        ui.add_space(8.0);
        // Internet
        w::card(ui, &th, |ui| {
            let mut on = self.cfg.p2p;
            if w::toggle_row(ui, "🌐 Internet (P2P)", &mut on, &th) {
                self.cfg.p2p = on;
                self.set_p2p(on);
                self.save();
            }
            if let Some(e) = &self.p2p_err {
                ui.label(RichText::new(e).color(Color32::from_rgb(0xFF, 0x7A, 0x7A)).size(13.0));
            } else if let Some(code) = self.transfer.p2p_code() {
                let online = self.transfer.p2p_online();
                ui.label(RichText::new(if online { "En línea. Este código es fijo para esta PC:" } else { "Conectando a la red P2P…" }).size(13.0).color(th.weak()));
                egui::Frame::new().fill(th.bg()).corner_radius(CornerRadius::same(10)).inner_margin(egui::Margin::same(10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(&code).monospace().size(14.5));
                });
                if w::primary(ui, "Copiar código", false, &th).clicked() {
                    ui.ctx().copy_text(code.clone());
                    self.toast = Some(("Código copiado".into(), Instant::now()));
                }
                ui.label(RichText::new("En el teléfono: Enviar › Internet › pega el código.").size(12.5).color(th.weak()));
            }
        });
        ui.add_space(8.0);
        // Bluetooth
        w::card(ui, &th, |ui| {
            let mut on = self.cfg.bt;
            if w::toggle_row(ui, "🔵 Bluetooth", &mut on, &th) {
                self.cfg.bt = on;
                self.set_bt(on);
                self.save();
            }
            if self.bt_rx.is_some() {
                ui.horizontal(|ui| {
                    w::spinner(ui);
                    ui.label(RichText::new("Registrando en BlueZ…").size(13.0).color(th.weak()));
                });
            } else if let Some(e) = &self.bt_err {
                ui.label(RichText::new(e).color(Color32::from_rgb(0xFF, 0x7A, 0x7A)).size(13.0));
                if w::secondary(ui, "Reintentar", false, &th).clicked() {
                    self.set_bt(true);
                }
            } else if self.bt.is_some() {
                ui.label(RichText::new("Listo. El teléfono debe estar vinculado con esta PC; luego: Enviar › Bluetooth › esta PC.").size(13.0).color(th.weak()));
                if w::secondary(ui, "Hacer visible 3 min (para vincular)", false, &th).clicked() {
                    if let Some(bt) = &self.bt {
                        let r = self.transfer.runtime().block_on(bt.make_discoverable());
                        self.toast = Some((
                            match r {
                                Ok(()) => "Visible por 3 minutos: vincúlala desde el teléfono".into(),
                                Err(e) => format!("No se pudo: {e:#}"),
                            },
                            Instant::now(),
                        ));
                    }
                }
            }
        });
    }

    fn activity(&mut self, ui: &mut Ui) {
        let th = self.th.clone();
        let list = self.jobs.list();
        if list.is_empty() {
            return;
        }
        ui.add_space(8.0);
        w::section_title(ui, "Actividad", &th);
        for j in list.iter().rev().take(6) {
            let st = j.state.lock().clone();
            if st != JobState::Running {
                let at = *self.dismiss_at.entry(j.id).or_insert_with(|| Instant::now() + Duration::from_secs(60));
                if Instant::now() > at {
                    self.jobs.dismiss(j.id);
                    continue;
                }
            }
            w::card(ui, &th, |ui| {
                ui.label(RichText::new(&j.title).strong());
                match &st {
                    JobState::Running => {
                        let total = j.total.load(std::sync::atomic::Ordering::Relaxed);
                        let done = j.done.load(std::sync::atomic::Ordering::Relaxed);
                        let sp = j.speed();
                        ui.label(RichText::new(format!("{} de {} · {} — {}", util::human_size(done), util::human_size(total), util::human_speed(sp), j.detail.lock())).size(12.5).color(th.weak()));
                        w::ratio_bar(ui, j.fraction().unwrap_or(0.0), th.accent, &th, 6.0);
                    }
                    JobState::Done(m) => {
                        ui.label(RichText::new(format!("✔ {m}")).size(13.0).color(Color32::from_rgb(0x5C, 0xD6, 0x8A)));
                    }
                    JobState::Failed(m) => {
                        ui.label(RichText::new(format!("⚠ {m}")).size(13.0).color(Color32::from_rgb(0xFF, 0x7A, 0x7A)));
                    }
                    JobState::Cancelled => {
                        ui.label(RichText::new("Cancelado").size(13.0).color(th.weak()));
                    }
                }
            });
            ui.add_space(4.0);
        }
    }
}

impl eframe::App for Receptor {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.started {
            self.started = true;
            let c = self.cfg.clone();
            if c.lan {
                self.set_lan(true);
            }
            if c.p2p {
                self.set_p2p(true);
            }
            if c.bt {
                self.set_bt(true);
            }
        }
        self.poll(&ctx);
        egui::CentralPanel::default().frame(egui::Frame::new().fill(self.th.bg()).inner_margin(egui::Margin::same(14))).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                self.header(ui);
                ui.add_space(8.0);
                self.folder_card(ui);
                ui.add_space(8.0);
                self.methods(ui);
                self.activity(ui);
                ui.add_space(10.0);
            });
        });
        if let Some((m, at)) = &self.toast {
            if at.elapsed() < Duration::from_secs(3) {
                egui::Area::new(egui::Id::new("toast")).anchor(egui::Align2::CENTER_BOTTOM, vec2(0.0, -20.0)).show(&ctx, |ui| {
                    egui::Frame::new().fill(Color32::from_gray(50)).corner_radius(CornerRadius::same(12)).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
                        ui.label(RichText::new(m).color(Color32::WHITE));
                    });
                });
                ctx.request_repaint_after(Duration::from_millis(300));
            } else {
                self.toast = None;
            }
        }
        ctx.request_repaint_after(Duration::from_secs(2));
    }

    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        self.th.bg().to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save();
        if let Some(bt) = self.bt.take() {
            self.transfer.runtime().block_on(bt.stop());
        }
    }
}

pub fn run() -> eframe::Result<()> {
    let _ = env_logger::try_init();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([460.0, 760.0])
            .with_min_inner_size([360.0, 480.0])
            .with_title("MiauFiles Receptor")
            .with_app_id("miaufiles-receptor")
            .with_icon(icon()),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("MiauFiles Receptor", opts, Box::new(|cc| Ok(Box::new(Receptor::new(cc)))))
}

fn icon() -> egui::IconData {
    let bytes = include_bytes!("../android/res/mipmap-xxxhdpi/ic_launcher.png");
    match image::load_from_memory(bytes) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            egui::IconData { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() }
        }
        Err(_) => egui::IconData::default(),
    }
}

#[allow(dead_code)]
fn _p(_: &Path) {}

/// Abre 47800/tcp y 47801/udp en ufw o firewalld (pide la contraseña con pkexec).
fn open_firewall() -> String {
    let has = |cmd: &str| std::process::Command::new("sh").arg("-c").arg(format!("command -v {cmd}")).output().map(|o| o.status.success()).unwrap_or(false);
    let script = if has("ufw") {
        "ufw allow 47800/tcp comment MiauFiles && ufw allow 47801/udp comment MiauFiles"
    } else if has("firewall-cmd") {
        "firewall-cmd --permanent --add-port=47800/tcp --add-port=47801/udp && firewall-cmd --reload"
    } else {
        return "No encontré ufw ni firewalld: probablemente no hay cortafuegos bloqueando".into();
    };
    match std::process::Command::new("pkexec").arg("sh").arg("-c").arg(script).status() {
        Ok(st) if st.success() => "Listo: puertos 47800/tcp y 47801/udp permitidos".into(),
        Ok(_) => "No se aplicó (¿cancelaste la contraseña?)".into(),
        Err(e) => format!("No se pudo ejecutar pkexec: {e}"),
    }
}
