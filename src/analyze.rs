//! Analizador de espacio: qué ocupa más, archivos más grandes y duplicados.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;

use crate::jobs::Job;
use crate::search::Index;
use crate::util::{self, Kind};

pub struct Analysis {
    pub index: Arc<Index>,
    pub by_kind: Vec<(Kind, u64, u64)>, // (tipo, bytes, archivos)
    pub dir_sizes: HashMap<Box<str>, (u64, u64)>, // ruta → (bytes, archivos)
    pub largest: Vec<usize>,                       // índices en index.recs
    pub total_bytes: u64,
    pub total_files: u64,
}

impl Analysis {
    pub fn compute(index: Arc<Index>, job: &Job) -> Result<Analysis> {
        let mut by_kind: HashMap<Kind, (u64, u64)> = HashMap::new();
        let mut dir_sizes: HashMap<Box<str>, (u64, u64)> = HashMap::with_capacity(index.recs.len() / 6);
        let mut total_bytes = 0;
        let mut total_files = 0;
        job.set_total(index.recs.len() as u64);
        let roots: Vec<String> = index.roots.iter().map(|r| r.to_string_lossy().into_owned()).collect();
        for (i, r) in index.recs.iter().enumerate() {
            if i % 4096 == 0 {
                job.check()?;
                job.set_done(i as u64);
            }
            if r.is_dir {
                dir_sizes.entry(r.path.clone()).or_insert((0, 0));
                continue;
            }
            total_bytes += r.size;
            total_files += 1;
            let k = Kind::of_ext(&util::ext_of(r.name()));
            let e = by_kind.entry(k).or_insert((0, 0));
            e.0 += r.size;
            e.1 += 1;
            // Suma a cada carpeta antecesora hasta la raíz del índice.
            let path: &str = &r.path;
            let mut end = path.len();
            while let Some(slash) = path[..end].rfind('/') {
                let dir = &path[..slash];
                if dir.is_empty() {
                    break;
                }
                let e = dir_sizes.entry(dir.into()).or_insert((0, 0));
                e.0 += r.size;
                e.1 += 1;
                if roots.iter().any(|root| root == dir) {
                    break;
                }
                end = slash;
            }
        }
        let mut largest: Vec<usize> = (0..index.recs.len()).filter(|&i| !index.recs[i].is_dir).collect();
        let n = largest.len().min(300);
        if n > 0 {
            largest.select_nth_unstable_by(n - 1, |&a, &b| index.recs[b].size.cmp(&index.recs[a].size));
            largest.truncate(n);
            largest.sort_by(|&a, &b| index.recs[b].size.cmp(&index.recs[a].size));
        }
        let mut bk: Vec<(Kind, u64, u64)> = by_kind.into_iter().map(|(k, (b, f))| (k, b, f)).collect();
        bk.sort_by(|a, b| b.1.cmp(&a.1));
        Ok(Analysis { index, by_kind: bk, dir_sizes, largest, total_bytes, total_files })
    }

    /// Hijos directos de `dir` con su tamaño, de mayor a menor.
    pub fn children(&self, dir: &Path) -> Vec<(PathBuf, bool, u64, u64)> {
        let prefix = {
            let mut s = dir.to_string_lossy().into_owned();
            if !s.ends_with('/') {
                s.push('/');
            }
            s
        };
        let mut out: Vec<(PathBuf, bool, u64, u64)> = Vec::new();
        for r in &self.index.recs {
            if !r.path.starts_with(prefix.as_str()) || r.path[prefix.len()..].contains('/') {
                continue;
            }
            if r.is_dir {
                let (b, f) = self.dir_sizes.get(&r.path).copied().unwrap_or((0, 0));
                out.push((PathBuf::from(&*r.path), true, b, f));
            } else {
                out.push((PathBuf::from(&*r.path), false, r.size, 1));
            }
        }
        out.sort_by(|a, b| b.2.cmp(&a.2));
        out
    }

    pub fn size_of(&self, dir: &Path) -> u64 {
        let key = dir.to_string_lossy();
        self.dir_sizes.get(key.as_ref()).map(|x| x.0).unwrap_or(0)
    }
}

#[derive(Clone, Debug)]
pub struct DupGroup {
    pub size: u64,
    pub paths: Vec<PathBuf>,
}

impl DupGroup {
    pub fn wasted(&self) -> u64 {
        self.size * (self.paths.len() as u64 - 1)
    }
}

fn quick_hash(p: &Path, size: u64) -> Option<[u8; 32]> {
    const CHUNK: u64 = 64 * 1024;
    let mut f = File::open(p).ok()?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; CHUNK as usize];
    let n = f.read(&mut buf).ok()?;
    h.update(&buf[..n]);
    if size > CHUNK * 2 {
        f.seek(SeekFrom::Start(size - CHUNK)).ok()?;
        let n = f.read(&mut buf).ok()?;
        h.update(&buf[..n]);
    }
    h.update(&size.to_le_bytes());
    Some(*h.finalize().as_bytes())
}

fn full_hash(p: &Path, job: &Job) -> Option<[u8; 32]> {
    let mut f = File::open(p).ok()?;
    let mut h = blake3::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        if job.cancelled() {
            return None;
        }
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        job.add_done(n as u64);
    }
    Some(*h.finalize().as_bytes())
}

/// Busca duplicados reales: agrupa por tamaño → huella rápida (inicio+fin) → BLAKE3 completo.
pub fn find_duplicates(index: &Index, within: Option<&Path>, min_size: u64, job: &Job) -> Result<Vec<DupGroup>> {
    job.set_detail("Agrupando por tamaño…");
    let prefix = within.map(|w| {
        let mut s = w.to_string_lossy().into_owned();
        if !s.ends_with('/') {
            s.push('/');
        }
        s
    });
    let mut by_size: HashMap<u64, Vec<&str>> = HashMap::new();
    for r in &index.recs {
        if r.is_dir || r.size < min_size.max(1) {
            continue;
        }
        if let Some(p) = &prefix {
            if !r.path.starts_with(p.as_str()) {
                continue;
            }
        }
        // Lo que está en Android/data y carpetas ocultas de apps casi nunca se debe tocar.
        if r.path.contains("/Android/data/") || r.path.contains("/Android/obb/") {
            continue;
        }
        by_size.entry(r.size).or_default().push(&r.path);
    }
    let candidates: Vec<(u64, Vec<&str>)> = by_size.into_iter().filter(|(_, v)| v.len() > 1).collect();
    let n_cand: usize = candidates.iter().map(|(_, v)| v.len()).sum();
    job.set_total(n_cand as u64);
    job.set_detail(format!("Huella rápida de {n_cand} archivos…"));
    let mut stage2: Vec<(u64, Vec<PathBuf>)> = Vec::new();
    let mut done = 0u64;
    for (size, paths) in candidates {
        job.check()?;
        let mut m: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
        for p in paths {
            done += 1;
            job.set_done(done);
            if let Some(h) = quick_hash(Path::new(p), size) {
                m.entry(h).or_default().push(PathBuf::from(p));
            }
        }
        for (_, v) in m {
            if v.len() > 1 {
                stage2.push((size, v));
            }
        }
    }
    // Comparación completa (los archivos pequeños ya quedaron cubiertos por la huella rápida).
    let bytes: u64 = stage2.iter().filter(|(s, _)| *s > 128 * 1024).map(|(s, v)| s * v.len() as u64).sum();
    job.set_done(0);
    job.set_total(bytes);
    job.set_detail("Verificando contenido…");
    let mut groups = Vec::new();
    for (size, paths) in stage2 {
        job.check()?;
        if size <= 128 * 1024 {
            groups.push(DupGroup { size, paths });
            continue;
        }
        let mut m: HashMap<[u8; 32], Vec<PathBuf>> = HashMap::new();
        for p in paths {
            job.set_detail(util::file_name(&p));
            if let Some(h) = full_hash(&p, job) {
                m.entry(h).or_default().push(p);
            }
        }
        job.check()?;
        for (_, v) in m {
            if v.len() > 1 {
                groups.push(DupGroup { size, paths: v });
            }
        }
    }
    for g in &mut groups {
        // Primero el más antiguo (suele ser el original); a igual fecha, la ruta más corta.
        let mt = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        g.paths.sort_by(|a, b| mt(a).cmp(&mt(b)).then(a.as_os_str().len().cmp(&b.as_os_str().len())).then(a.cmp(b)));
    }
    groups.sort_by(|a, b| b.wasted().cmp(&a.wasted()));
    Ok(groups)
}
