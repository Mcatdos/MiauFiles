//! Miniaturas de imágenes, videos, APK y PDF: se piden al ver la fila, se generan en dos hilos
//! (lo más reciente primero) y se guardan como texturas con un límite de memoria.

use std::collections::{HashMap, VecDeque};

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use parking_lot::{Condvar, Mutex};

use crate::util::Kind;

pub const SIZE: i32 = 192;
const MAX_TEXTURES: usize = 360;

/// Lo que necesita una fila para dibujar la miniatura.
#[derive(Clone, Copy)]
pub struct ThumbView {
    pub tex: egui::TextureId,
    pub size: egui::Vec2,
    pub since: Instant,
    pub kind: Kind,
}

enum State {
    Pending,
    /// textura, cuándo llegó, último cuadro en que se dibujó
    Ready(egui::TextureHandle, Instant, u64),
    Failed,
}

struct Shared {
    queue: Mutex<VecDeque<(PathBuf, i32)>>,
    cv: Condvar,
    done: Mutex<Vec<(PathBuf, Option<(usize, usize, Vec<u8>)>)>>,
}

pub struct Thumbs {
    map: HashMap<PathBuf, State>,
    frame: u64,
    shared: Arc<Shared>,
    started: bool,
    pub enabled: bool,
}

/// Tipo de miniatura que corresponde a un archivo (o None si no tiene).
pub fn thumb_kind(kind: Kind, ext: &str) -> Option<i32> {
    match kind {
        Kind::Image if !matches!(ext, "svg" | "psd" | "exr" | "raw" | "dng" | "ico" | "tif" | "tiff") => Some(0),
        Kind::Video => Some(1),
        Kind::Apk if ext == "apk" => Some(2),
        Kind::Pdf => Some(3),
        _ => None,
    }
}

impl Default for Thumbs {
    fn default() -> Self {
        Thumbs {
            map: HashMap::new(),
            frame: 0,
            shared: Arc::new(Shared { queue: Mutex::new(VecDeque::new()), cv: Condvar::new(), done: Mutex::new(Vec::new()) }),
            started: false,
            enabled: true,
        }
    }
}

impl Thumbs {
    fn start(&mut self, ctx: &egui::Context) {
        if self.started {
            return;
        }
        self.started = true;
        for i in 0..2 {
            let sh = self.shared.clone();
            let ctx = ctx.clone();
            std::thread::Builder::new()
                .name(format!("miau-thumb{i}"))
                .spawn(move || loop {
                    let job = {
                        let mut q = sh.queue.lock();
                        while q.is_empty() {
                            sh.cv.wait(&mut q);
                        }
                        q.pop_back() // lo último que se pidió es lo que está en pantalla
                    };
                    let Some((path, kind)) = job else { continue };
                    let r = std::panic::catch_unwind(|| crate::platform::thumbnail(&path, kind, SIZE)).ok().flatten();
                    sh.done.lock().push((path, r));
                    ctx.request_repaint();
                })
                .ok();
        }
    }

    /// Recoge las miniaturas terminadas y las sube como texturas.
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        let done = std::mem::take(&mut *self.shared.done.lock());
        for (path, r) in done {
            let st = match r {
                Some((w, h, px)) => {
                    let img = egui::ColorImage::from_rgba_premultiplied([w, h], &px);
                    let tex = ctx.load_texture(format!("thumb:{}", path.display()), img, egui::TextureOptions::LINEAR);
                    State::Ready(tex, Instant::now(), self.frame)
                }
                None => State::Failed,
            };
            self.map.insert(path, st);
        }
        // Límite de memoria: se olvidan las que llevan más tiempo sin verse
        // (nunca las que están en pantalla, para que no parpadeen).
        let ready = self.map.values().filter(|s| matches!(s, State::Ready(..))).count();
        if ready > MAX_TEXTURES {
            let mut olds: Vec<(u64, PathBuf)> = self
                .map
                .iter()
                .filter_map(|(p, s)| match s {
                    State::Ready(_, _, used) if *used + 3 < self.frame => Some((*used, p.clone())),
                    _ => None,
                })
                .collect();
            olds.sort_by_key(|x| x.0);
            for (_, p) in olds.into_iter().take(ready - MAX_TEXTURES + 40) {
                self.map.remove(&p);
            }
        }
        // Si la cola creció mucho (desplazamiento rápido) se descartan los pedidos más viejos;
        // si vuelven a verse se piden otra vez.
        let mut q = self.shared.queue.lock();
        while q.len() > 48 {
            if let Some((p, _)) = q.pop_front() {
                if matches!(self.map.get(&p), Some(State::Pending)) {
                    self.map.remove(&p);
                }
            }
        }
    }

    /// Miniatura lista para `path`, o la pide si todavía no existe.
    pub fn get(&mut self, ctx: &egui::Context, path: &Path, kind: Kind, ext: &str) -> Option<ThumbView> {
        if !self.enabled {
            return None;
        }
        let tk = thumb_kind(kind, ext)?;
        match self.map.get_mut(path) {
            Some(State::Ready(t, since, used)) => {
                *used = self.frame;
                Some(ThumbView { tex: t.id(), size: t.size_vec2(), since: *since, kind })
            }
            Some(_) => None,
            None => {
                self.start(ctx);
                self.map.insert(path.to_path_buf(), State::Pending);
                self.shared.queue.lock().push_back((path.to_path_buf(), tk));
                self.shared.cv.notify_one();
                None
            }
        }
    }

    pub fn forget(&mut self, path: &Path) {
        self.map.remove(path);
    }
}
