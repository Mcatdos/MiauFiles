//! Búsqueda global. Se recorre el almacenamiento una vez y se guarda un índice en memoria;
//! las búsquedas siguientes son instantáneas (se puede reindexar a mano).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::fsops::Entry;
use crate::jobs::Job;
use crate::util::{self, Kind};

pub struct Rec {
    pub path: Box<str>,
    name_at: u32,
    pub size: u64,
    pub mtime: i64,
    pub is_dir: bool,
}

impl Rec {
    pub fn name(&self) -> &str {
        &self.path[self.name_at as usize..]
    }
    pub fn to_entry(&self) -> Entry {
        let name = self.name().to_string();
        let ext = if self.is_dir { String::new() } else { util::ext_of(&name) };
        let t = UNIX_EPOCH + Duration::from_secs(self.mtime.max(0) as u64);
        Entry {
            hidden: name.starts_with('.'),
            kind: if self.is_dir { Kind::Folder } else { Kind::of_ext(&ext) },
            path: PathBuf::from(&*self.path),
            is_dir: self.is_dir,
            is_link: false,
            size: self.size,
            modified: Some(t),
            created: Some(t),
            ext,
            name,
            children: None,
        }
    }
}

pub struct Index {
    pub roots: Vec<PathBuf>,
    pub recs: Vec<Rec>,
    pub built: Instant,
    pub took: Duration,
    summary: std::sync::OnceLock<Summary>,
}

/// Conteos por tipo y archivos más nuevos (pantalla de Inicio).
#[derive(Default)]
pub struct Summary {
    pub kinds: std::collections::HashMap<Kind, (u64, u64)>,
    pub recent: Vec<Entry>,
}

impl Index {
    pub fn build(roots: &[PathBuf], job: &Job) -> anyhow::Result<Index> {
        let t0 = Instant::now();
        let mut recs = Vec::with_capacity(50_000);
        for root in roots {
            let walker = walkdir::WalkDir::new(root).follow_links(false).into_iter();
            for e in walker.filter_map(|e| e.ok()) {
                if recs.len() % 2048 == 0 {
                    job.check()?;
                    job.set_done(recs.len() as u64);
                    job.set_detail(format!("{} elementos", recs.len()));
                }
                if e.depth() == 0 {
                    continue;
                }
                let ft = e.file_type();
                if !(ft.is_file() || ft.is_dir()) {
                    continue;
                }
                let (size, mtime) = match e.metadata() {
                    Ok(m) => (
                        if ft.is_file() { m.len() } else { 0 },
                        m.modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map(|d| d.as_secs() as i64)
                            .unwrap_or(0),
                    ),
                    Err(_) => (0, 0),
                };
                let path = e.path().to_string_lossy().into_owned();
                let name_at = path.rfind('/').map(|i| i + 1).unwrap_or(0) as u32;
                recs.push(Rec { path: path.into_boxed_str(), name_at, size, mtime, is_dir: ft.is_dir() });
            }
        }
        recs.shrink_to_fit();
        Ok(Index { roots: roots.to_vec(), recs, built: Instant::now(), took: t0.elapsed(), summary: Default::default() })
    }

    /// Se calcula una vez; conviene pedirlo antes en el hilo que indexa para no trabar la interfaz.
    pub fn summary(&self) -> &Summary {
        self.summary.get_or_init(|| {
            let mut s = Summary::default();
            let mut recent: Vec<&Rec> = Vec::new();
            for r in &self.recs {
                if r.is_dir || r.path.contains("/.") || r.path.contains("/Android/") {
                    continue;
                }
                let e = s.kinds.entry(Kind::of_ext(&util::ext_of(r.name()))).or_insert((0, 0));
                e.0 += 1;
                e.1 += r.size;
                recent.push(r);
            }
            let n = recent.len().min(30);
            if n > 0 {
                recent.select_nth_unstable_by(n - 1, |a, b| b.mtime.cmp(&a.mtime));
                recent.truncate(n);
                recent.sort_by(|a, b| b.mtime.cmp(&a.mtime));
            }
            s.recent = recent.into_iter().map(|r| r.to_entry()).collect();
            s
        })
    }

    pub fn covers(&self, p: &Path) -> bool {
        self.roots.iter().any(|r| p.starts_with(r))
    }

    pub fn age(&self) -> Duration {
        self.built.elapsed()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub text: String,
    /// Extensiones separadas por coma o espacio: "pdf, docx".
    pub exts: String,
    pub kind: Option<Kind>,
    /// Si es Some, sólo dentro de esta carpeta.
    pub within: Option<PathBuf>,
    pub include_dirs: bool,
    pub include_hidden: bool,
    pub min_size: u64,
    /// Sólo archivos modificados en los últimos N días (más nuevos primero).
    pub recent_days: Option<u32>,
}

enum Matcher {
    All,
    Words(Vec<String>),
    Glob(Vec<char>),
}

fn glob_match(p: &[char], s: &[char]) -> bool {
    // Comodines * y ? con retroceso (lineal en la práctica).
    let (mut pi, mut si) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = pi;
            mark = si;
            pi += 1;
        } else if star != usize::MAX {
            pi = star + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub struct Prepared {
    m: Matcher,
    exts: Vec<String>,
    kind: Option<Kind>,
    within: Option<String>,
    include_dirs: bool,
    include_hidden: bool,
    min_size: u64,
    min_mtime: Option<i64>,
}

impl Query {
    pub fn prepare(&self) -> Prepared {
        let mut exts: Vec<String> = self
            .exts
            .split([',', ' ', ';'])
            .map(|s| s.trim().trim_start_matches("*.").trim_start_matches('.').to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let t = util::fold(self.text.trim());
        let m = if t.is_empty() {
            Matcher::All
        } else if t.contains('*') || t.contains('?') {
            Matcher::Glob(t.chars().collect())
        } else if t.starts_with('.') && !t.contains(' ') && t.len() > 1 {
            // ".pdf" → todos los PDF
            exts.push(t[1..].to_string());
            Matcher::All
        } else {
            Matcher::Words(t.split_whitespace().map(|s| s.to_string()).collect())
        };
        Prepared {
            m,
            exts,
            kind: self.kind,
            within: self.within.as_ref().map(|p| {
                let mut s = p.to_string_lossy().into_owned();
                if !s.ends_with('/') {
                    s.push('/');
                }
                s
            }),
            include_dirs: self.include_dirs,
            include_hidden: self.include_hidden,
            min_size: self.min_size,
            min_mtime: self.recent_days.map(|d| now_secs() - d as i64 * 86400),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.exts.trim().is_empty() && self.kind.is_none() && self.recent_days.is_none()
    }
}

impl Prepared {
    pub fn matches(&self, r: &Rec) -> bool {
        if r.is_dir && !self.include_dirs {
            return false;
        }
        if let Some(w) = &self.within {
            if !r.path.starts_with(w.as_str()) {
                return false;
            }
        }
        if !self.include_hidden && r.path.contains("/.") {
            return false;
        }
        if !r.is_dir && r.size < self.min_size {
            return false;
        }
        if let Some(m) = self.min_mtime {
            if r.is_dir || r.mtime < m || r.path.contains("/Android/") {
                return false;
            }
        }
        let name = r.name();
        if !self.exts.is_empty() || self.kind.is_some() {
            if r.is_dir {
                return false;
            }
            let ext = util::ext_of(name);
            if !self.exts.is_empty() && !self.exts.iter().any(|e| *e == ext || ext.ends_with(&format!(".{e}"))) {
                return false;
            }
            if let Some(k) = self.kind {
                if Kind::of_ext(&ext) != k {
                    return false;
                }
            }
        }
        match &self.m {
            Matcher::All => true,
            Matcher::Words(ws) => {
                let n = util::fold(name);
                ws.iter().all(|w| n.contains(w.as_str()))
            }
            Matcher::Glob(p) => {
                let n: Vec<char> = util::fold(name).chars().collect();
                glob_match(p, &n)
            }
        }
    }
}

pub const MAX_RESULTS: usize = 20_000;

pub fn run(index: &Arc<Index>, q: &Query) -> (Vec<Entry>, usize) {
    let p = q.prepare();
    let mut hits: Vec<&Rec> = index.recs.iter().filter(|r| p.matches(r)).collect();
    let total = hits.len();
    if q.recent_days.is_some() {
        hits.sort_by(|a, b| b.mtime.cmp(&a.mtime));
    }
    let out = hits.into_iter().take(MAX_RESULTS).map(|r| r.to_entry()).collect();
    (out, total)
}

pub fn index_age_label(i: &Index) -> String {
    let s = i.age().as_secs();
    let when = if s < 60 {
        "hace un momento".to_string()
    } else if s < 3600 {
        format!("hace {} min", s / 60)
    } else {
        format!("hace {} h", s / 3600)
    };
    format!("{} elementos indexados {} ({:.1} s)", i.recs.len(), when, i.took.as_secs_f32())
}

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn globbing() {
        let p: Vec<char> = "*.pdf".chars().collect();
        assert!(glob_match(&p, &"tarea.pdf".chars().collect::<Vec<_>>()));
        assert!(!glob_match(&p, &"tarea.pdfx".chars().collect::<Vec<_>>()));
        let p: Vec<char> = "ho?a*".chars().collect();
        assert!(glob_match(&p, &"hola mundo".chars().collect::<Vec<_>>()));
    }
}
