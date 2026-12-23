//! Tareas en segundo plano (copiar, mover, comprimir, transferir…) con progreso y cancelación.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;

#[derive(Clone, Debug, PartialEq)]
pub enum JobState {
    Running,
    Done(String),
    Failed(String),
    Cancelled,
}

pub struct Job {
    pub id: u64,
    pub title: String,
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub cancel: AtomicBool,
    pub state: Mutex<JobState>,
    pub detail: Mutex<String>,
    pub started: Instant,
    /// Carpeta(s) que hay que refrescar al terminar.
    pub touched: Mutex<Vec<std::path::PathBuf>>,
    speed: Mutex<(Instant, u64, f64)>,
}

impl Job {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub fn check(&self) -> anyhow::Result<()> {
        if self.cancelled() {
            anyhow::bail!(Cancelled)
        }
        Ok(())
    }
    pub fn add_total(&self, n: u64) {
        self.total.fetch_add(n, Ordering::Relaxed);
    }
    pub fn set_total(&self, n: u64) {
        self.total.store(n, Ordering::Relaxed);
    }
    pub fn add_done(&self, n: u64) {
        self.done.fetch_add(n, Ordering::Relaxed);
    }
    pub fn set_done(&self, n: u64) {
        self.done.store(n, Ordering::Relaxed);
    }
    pub fn set_detail(&self, s: impl Into<String>) {
        *self.detail.lock() = s.into();
    }
    pub fn touch(&self, p: impl Into<std::path::PathBuf>) {
        self.touched.lock().push(p.into());
    }
    pub fn fraction(&self) -> Option<f32> {
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 {
            None
        } else {
            Some((self.done.load(Ordering::Relaxed) as f64 / t as f64).clamp(0.0, 1.0) as f32)
        }
    }
    /// Velocidad suavizada en bytes/s.
    pub fn speed(&self) -> f64 {
        let mut s = self.speed.lock();
        let now = Instant::now();
        let dt = now.duration_since(s.0).as_secs_f64();
        if dt >= 0.5 {
            let d = self.done.load(Ordering::Relaxed);
            let inst = d.saturating_sub(s.1) as f64 / dt;
            s.2 = if s.2 == 0.0 { inst } else { s.2 * 0.6 + inst * 0.4 };
            s.0 = now;
            s.1 = d;
        }
        s.2
    }
    pub fn is_running(&self) -> bool {
        *self.state.lock() == JobState::Running
    }
}

#[derive(Debug)]
pub struct Cancelled;
impl std::fmt::Display for Cancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cancelado")
    }
}
impl std::error::Error for Cancelled {}

#[derive(Clone, Default)]
pub struct Jobs {
    inner: Arc<Mutex<Vec<Arc<Job>>>>,
    next: Arc<AtomicU64>,
    /// Sube cada vez que termina una tarea (para refrescar carpetas).
    pub generation: Arc<AtomicU64>,
    ctx: Arc<Mutex<Option<egui::Context>>>,
}

impl Jobs {
    pub fn set_ctx(&self, ctx: egui::Context) {
        *self.ctx.lock() = Some(ctx);
    }

    pub fn repaint(&self) {
        if let Some(c) = self.ctx.lock().as_ref() {
            c.request_repaint();
        }
    }

    /// Tarea manejada desde fuera (p. ej. una recepción asíncrona). Termínala con `finish`.
    pub fn start(&self, title: impl Into<String>) -> Arc<Job> {
        let job = Arc::new(Job {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            title: title.into(),
            total: AtomicU64::new(0),
            done: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
            state: Mutex::new(JobState::Running),
            detail: Mutex::new(String::new()),
            started: Instant::now(),
            touched: Mutex::new(Vec::new()),
            speed: Mutex::new((Instant::now(), 0, 0.0)),
        });
        self.inner.lock().push(job.clone());
        let me = self.clone();
        let j = job.clone();
        std::thread::spawn(move || {
            while j.is_running() {
                std::thread::sleep(std::time::Duration::from_millis(250));
                me.repaint();
            }
        });
        job
    }

    pub fn finish(&self, j: &Job, r: anyhow::Result<String>) {
        let st = match r {
            Ok(msg) => JobState::Done(msg),
            Err(e) if e.downcast_ref::<Cancelled>().is_some() || j.cancelled() => JobState::Cancelled,
            Err(e) => JobState::Failed(format!("{e:#}")),
        };
        *j.state.lock() = st;
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.repaint();
    }

    pub fn spawn<F>(&self, title: impl Into<String>, f: F) -> Arc<Job>
    where
        F: FnOnce(&Job) -> anyhow::Result<String> + Send + 'static,
    {
        let job = Arc::new(Job {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            title: title.into(),
            total: AtomicU64::new(0),
            done: AtomicU64::new(0),
            cancel: AtomicBool::new(false),
            state: Mutex::new(JobState::Running),
            detail: Mutex::new(String::new()),
            started: Instant::now(),
            touched: Mutex::new(Vec::new()),
            speed: Mutex::new((Instant::now(), 0, 0.0)),
        });
        self.inner.lock().push(job.clone());
        let j = job.clone();
        let me = self.clone();
        std::thread::Builder::new()
            .name("miau-job".into())
            .spawn(move || {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&j)));
                let st = match r {
                    Ok(Ok(msg)) => JobState::Done(msg),
                    Ok(Err(e)) if e.downcast_ref::<Cancelled>().is_some() || j.cancelled() => {
                        JobState::Cancelled
                    }
                    Ok(Err(e)) => JobState::Failed(format!("{e:#}")),
                    Err(_) => JobState::Failed("Error interno".into()),
                };
                *j.state.lock() = st;
                me.generation.fetch_add(1, Ordering::Relaxed);
                me.repaint();
            })
            .expect("hilo");
        // Repinta mientras corre para mostrar progreso.
        let me = self.clone();
        let j = job.clone();
        std::thread::spawn(move || {
            while j.is_running() {
                std::thread::sleep(std::time::Duration::from_millis(250));
                me.repaint();
            }
        });
        job
    }

    pub fn list(&self) -> Vec<Arc<Job>> {
        self.inner.lock().clone()
    }

    pub fn dismiss(&self, id: u64) {
        self.inner.lock().retain(|j| j.id != id);
    }

    pub fn dismiss_finished(&self) {
        self.inner.lock().retain(|j| j.is_running());
    }

    pub fn any_running(&self) -> bool {
        self.inner.lock().iter().any(|j| j.is_running())
    }
}
