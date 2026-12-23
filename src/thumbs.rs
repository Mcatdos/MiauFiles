//! Miniaturas de imágenes, videos, APK y PDF: se piden al ver la fila, se generan en dos hilos
//! (lo más reciente primero) y se guardan como texturas con un límite de memoria.

use std::collections::{HashMap, VecDeque};

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime};

use parking_lot::{Condvar, Mutex};

use crate::util::Kind;

pub const SIZE: i32 = 192;
const MAX_TEXTURES: usize = 360;
/// Máximo de rutas recordadas (incluye las que no tienen miniatura).
const MAX_ENTRIES: usize = 4000;

/// Versión del archivo: si cambia, la miniatura guardada ya no sirve.
type Stamp = (Option<SystemTime>, u64);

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
    queue: Mutex<VecDeque<(PathBuf, Stamp, i32)>>,
    cv: Condvar,
    done: Mutex<Vec<(PathBuf, Stamp, Option<(usize, usize, Vec<u8>)>)>>,
}

pub struct Thumbs {
    map: HashMap<PathBuf, (Stamp, State)>,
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
                    let Some((path, stamp, kind)) = job else { continue };
                    let r = std::panic::catch_unwind(|| crate::platform::thumbnail(&path, kind, SIZE)).ok().flatten();
                    sh.done.lock().push((path, stamp, r));
                    ctx.request_repaint();
                })
                .ok();
        }
    }

    /// Recoge las miniaturas terminadas y las sube como texturas.
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        let done = std::mem::take(&mut *self.shared.done.lock());
        for (path, stamp, r) in done {
            // El archivo cambió mientras se generaba: ya hay otro pedido en camino.
            if self.map.get(&path).is_some_and(|(s, _)| *s != stamp) {
                continue;
            }
            let st = match r {
                Some((w, h, px)) => {
                    let img = egui::ColorImage::from_rgba_premultiplied([w, h], &px);
                    let tex = ctx.load_texture(format!("thumb:{}", path.display()), img, egui::TextureOptions::LINEAR);
                    State::Ready(tex, Instant::now(), self.frame)
                }
                None => State::Failed,
            };
            self.map.insert(path, (stamp, st));
        }
        // Límite de memoria: se olvidan las que llevan más tiempo sin verse
        // (nunca las que están en pantalla, para que no parpadeen).
        let ready = self.map.values().filter(|(_, s)| matches!(s, State::Ready(..))).count();
        if ready > MAX_TEXTURES {
            let mut olds: Vec<(u64, PathBuf)> = self
                .map
                .iter()
                .filter_map(|(p, (_, s))| match s {
                    State::Ready(_, _, used) if *used + 3 < self.frame => Some((*used, p.clone())),
                    _ => None,
                })
                .collect();
            olds.sort_by_key(|x| x.0);
            for (_, p) in olds.into_iter().take(ready - MAX_TEXTURES + 40) {
                self.map.remove(&p);
            }
        }
        // Las que fallaron no ocupan textura, pero sus rutas se acumulaban sin límite.
        if self.map.len() > MAX_ENTRIES {
            self.map.retain(|_, (_, s)| !matches!(s, State::Failed));
        }
        // Si la cola creció mucho (desplazamiento rápido) se descartan los pedidos más viejos;
        // si vuelven a verse se piden otra vez.
        let mut q = self.shared.queue.lock();
        while q.len() > 48 {
            if let Some((p, stamp, _)) = q.pop_front() {
                if matches!(self.map.get(&p), Some((s, State::Pending)) if *s == stamp) {
                    self.map.remove(&p);
                }
            }
        }
    }

    /// Miniatura lista para `path`, o la pide si todavía no existe.
    pub fn get(&mut self, ctx: &egui::Context, e: &crate::fsops::Entry) -> Option<ThumbView> {
        if !self.enabled {
            return None;
        }
        let (path, kind) = (e.path.as_path(), e.kind);
        let tk = thumb_kind(kind, &e.ext)?;
        // En segundos: el índice (Recientes y Buscar) no guarda fracciones.
        let secs = e.modified.map(|t| {
            let s = t.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(s)
        });
        let stamp: Stamp = (secs, e.size);
        match self.map.get_mut(path).filter(|(s, _)| *s == stamp).map(|x| &mut x.1) {
            Some(State::Ready(t, since, used)) => {
                *used = self.frame;
                Some(ThumbView { tex: t.id(), size: t.size_vec2(), since: *since, kind })
            }
            Some(_) => None,
            None => {
                self.start(ctx);
                self.map.insert(path.to_path_buf(), (stamp, State::Pending));
                self.shared.queue.lock().push_back((path.to_path_buf(), stamp, tk));
                self.shared.cv.notify_one();
                None
            }
        }
    }

    pub fn forget(&mut self, path: &Path) {
        self.map.remove(path);
    }
}
