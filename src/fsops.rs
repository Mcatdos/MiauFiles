//! Listado de carpetas, orden y operaciones de archivos (copiar, mover, borrar…).

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{bail, Context as _, Result};

use crate::jobs::Job;
use crate::util::{self, Kind};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub ext: String,
    pub kind: Kind,
    pub hidden: bool,
    /// Elementos dentro (sólo carpetas; se calcula después).
    pub children: Option<u32>,
}

impl Entry {
    pub fn from_path(path: &Path) -> Option<Entry> {
        let lmeta = fs::symlink_metadata(path).ok()?;
        let is_link = lmeta.file_type().is_symlink();
        let meta = if is_link { fs::metadata(path).unwrap_or(lmeta) } else { lmeta };
        let name = util::file_name(path);
        let is_dir = meta.is_dir();
        let ext = if is_dir { String::new() } else { util::ext_of(&name) };
        Some(Entry {
            hidden: name.starts_with('.'),
            kind: if is_dir { Kind::Folder } else { Kind::of_ext(&ext) },
            size: if is_dir { 0 } else { meta.len() },
            modified: meta.modified().ok(),
            created: meta.created().ok().or_else(|| meta.modified().ok()),
            name,
            path: path.to_path_buf(),
            is_dir,
            is_link,
            ext,
            children: None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum SortKey {
    Name,
    Size,
    Created,
    Modified,
    Type,
}

impl SortKey {
    pub const ALL: [SortKey; 5] =
        [SortKey::Name, SortKey::Size, SortKey::Created, SortKey::Modified, SortKey::Type];
    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "Nombre",
            SortKey::Size => "Tamaño",
            SortKey::Created => "Fecha (creación)",
            SortKey::Modified => "Fecha de modificación",
            SortKey::Type => "Tipo",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub struct Sort {
    pub key: SortKey,
    pub asc: bool,
    pub folders_first: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Sort { key: SortKey::Name, asc: true, folders_first: true }
    }
}

pub fn sort_entries(v: &mut [Entry], s: Sort) {
    use std::cmp::Ordering;
    v.sort_by(|a, b| {
        if s.folders_first && a.is_dir != b.is_dir {
            return if a.is_dir { Ordering::Less } else { Ordering::Greater };
        }
        let by_name = || util::natural_cmp(&a.name, &b.name);
        let o = match s.key {
            SortKey::Name => by_name(),
            SortKey::Size => {
                let (sa, sb) = if a.is_dir && b.is_dir {
                    (a.children.unwrap_or(0) as u64, b.children.unwrap_or(0) as u64)
                } else {
                    (a.size, b.size)
                };
                sa.cmp(&sb).then_with(by_name)
            }
            SortKey::Created => a.created.cmp(&b.created).then_with(by_name),
            SortKey::Modified => a.modified.cmp(&b.modified).then_with(by_name),
            SortKey::Type => a.ext.cmp(&b.ext).then_with(by_name),
        };
        if s.asc { o } else { o.reverse() }
    });
}

pub fn list_dir(dir: &Path, show_hidden: bool) -> Result<Vec<Entry>> {
    let rd = fs::read_dir(dir).with_context(|| format!("No se puede abrir {}", dir.display()))?;
    let mut out = Vec::new();
    for de in rd.flatten() {
        if let Some(e) = Entry::from_path(&de.path()) {
            if !show_hidden && e.hidden {
                continue;
            }
            out.push(e);
        }
    }
    Ok(out)
}

pub fn count_children(dir: &Path, show_hidden: bool) -> u32 {
    match fs::read_dir(dir) {
        Ok(rd) => rd
            .flatten()
            .filter(|d| show_hidden || !d.file_name().to_string_lossy().starts_with('.'))
            .count() as u32,
        Err(_) => 0,
    }
}

/// Espacio total y libre del volumen que contiene `p`.
pub fn disk_space(p: &Path) -> Option<(u64, u64)> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c = CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
    if r != 0 {
        return None;
    }
    let bs = st.f_frsize as u64;
    Some((st.f_blocks as u64 * bs, st.f_bavail as u64 * bs))
}

/// Tamaño total (bytes, archivos) de un conjunto de rutas.
pub fn measure(paths: &[PathBuf], job: Option<&Job>) -> Result<(u64, u64)> {
    measure_while(paths, || job.map_or(Ok(()), |j| j.check()))
}

/// Igual, pero se detiene en cuanto `check` devuelve error.
pub fn measure_while(paths: &[PathBuf], check: impl Fn() -> Result<()>) -> Result<(u64, u64)> {
    let mut bytes = 0u64;
    let mut files = 0u64;
    for p in paths {
        for e in walkdir::WalkDir::new(p).follow_links(false).into_iter().flatten() {
            check()?;
            if e.file_type().is_file() {
                bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
                files += 1;
            }
        }
    }
    Ok((bytes, files))
}

fn copy_file_progress(src: &Path, dst: &Path, job: &Job) -> Result<()> {
    let mut r = fs::File::open(src).with_context(|| format!("Leer {}", src.display()))?;
    let mut w = fs::File::create(dst).with_context(|| format!("Crear {}", dst.display()))?;
    let mut buf = vec![0u8; 1 << 20];
    let copied = (|| -> Result<()> {
        loop {
            job.check()?;
            let n = r.read(&mut buf)?;
            if n == 0 {
                return Ok(());
            }
            w.write_all(&buf[..n])?;
            job.add_done(n as u64);
        }
    })();
    drop(w);
    if copied.is_err() {
        // Cancelado o sin espacio: no se deja un archivo a medias.
        let _ = fs::remove_file(dst);
    }
    copied?;
    if let Ok(m) = fs::metadata(src).and_then(|m| m.modified()) {
        if let Ok(f) = fs::File::options().write(true).open(dst) {
            let _ = f.set_modified(m);
        }
    }
    Ok(())
}

fn copy_tree(src: &Path, dst: &Path, job: &Job) -> Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.is_dir() {
        fs::create_dir_all(dst).with_context(|| format!("Crear {}", dst.display()))?;
        for de in fs::read_dir(src)?.flatten() {
            job.check()?;
            copy_tree(&de.path(), &dst.join(de.file_name()), job)?;
        }
    } else if meta.file_type().is_symlink() {
        // Los enlaces simbólicos se copian como el archivo al que apuntan.
        if fs::metadata(src).map(|m| m.is_file()).unwrap_or(false) {
            job.set_detail(util::file_name(src));
            copy_file_progress(src, dst, job)?;
        }
    } else {
        job.set_detail(util::file_name(src));
        copy_file_progress(src, dst, job)?;
    }
    Ok(())
}

fn is_inside(child: &Path, parent: &Path) -> bool {
    let c = child.canonicalize().unwrap_or_else(|_| child.to_path_buf());
    let p = parent.canonicalize().unwrap_or_else(|_| parent.to_path_buf());
    c.starts_with(&p)
}

/// Copia (o mueve) `srcs` a la carpeta `dest`. Si el nombre ya existe, crea "nombre (1)".
pub fn paste(srcs: &[PathBuf], dest: &Path, cut: bool, job: &Job) -> Result<String> {
    job.touch(dest);
    for s in srcs {
        if s.is_dir() && is_inside(dest, s) {
            bail!("No se puede {} una carpeta dentro de sí misma", if cut { "mover" } else { "copiar" });
        }
    }
    // Mover dentro del mismo volumen: renombrar (instantáneo).
    let mut pending = Vec::new();
    let mut moved = 0usize;
    if cut {
        for s in srcs {
            job.check()?;
            if let Some(parent) = s.parent() {
                job.touch(parent);
                if parent == dest {
                    moved += 1;
                    continue;
                }
            }
            let target = util::unique_path(dest, &util::file_name(s));
            match fs::rename(s, &target) {
                Ok(()) => moved += 1,
                Err(_) => pending.push(s.clone()),
            }
        }
    } else {
        pending = srcs.to_vec();
    }
    if !pending.is_empty() {
        job.set_detail("Calculando tamaño…");
        let (bytes, _) = measure(&pending, Some(job))?;
        job.set_total(bytes);
        for s in &pending {
            job.check()?;
            let target = util::unique_path(dest, &util::file_name(s));
            copy_tree(s, &target, job)?;
            if cut {
                if s.is_dir() {
                    fs::remove_dir_all(s)?;
                } else {
                    fs::remove_file(s)?;
                }
            }
        }
    }
    let n = moved + pending.len();
    Ok(format!("{} {} elemento{}", if cut { "Movido" } else { "Copiado" }, n, if n == 1 { "" } else { "s" }))
}

pub fn delete(paths: &[PathBuf], job: &Job) -> Result<String> {
    job.set_total(paths.len() as u64);
    for p in paths {
        job.check()?;
        job.set_detail(util::file_name(p));
        if let Some(parent) = p.parent() {
            job.touch(parent);
        }
        let m = fs::symlink_metadata(p)?;
        if m.is_dir() {
            fs::remove_dir_all(p).with_context(|| format!("Borrar {}", p.display()))?;
        } else {
            fs::remove_file(p).with_context(|| format!("Borrar {}", p.display()))?;
        }
        job.add_done(1);
    }
    Ok(format!("Eliminado{}: {}", if paths.len() == 1 { "" } else { "s" }, paths.len()))
}

pub fn rename(path: &Path, new_name: &str) -> Result<PathBuf> {
    let clean = util::sanitize_name(new_name);
    let parent = path.parent().context("Sin carpeta")?;
    let target = parent.join(&clean);
    if target.exists() && target != path {
        bail!("Ya existe «{clean}»");
    }
    fs::rename(path, &target).context("No se pudo renombrar")?;
    Ok(target)
}

pub fn mkdir(dir: &Path, name: &str) -> Result<PathBuf> {
    let p = dir.join(util::sanitize_name(name));
    if p.exists() {
        bail!("Ya existe");
    }
    fs::create_dir(&p).context("No se pudo crear la carpeta")?;
    Ok(p)
}

pub fn touch_file(dir: &Path, name: &str) -> Result<PathBuf> {
    let p = dir.join(util::sanitize_name(name));
    if p.exists() {
        bail!("Ya existe");
    }
    fs::File::create(&p).context("No se pudo crear el archivo")?;
    Ok(p)
}

pub fn parent_chain(p: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = p.ancestors().map(|a| a.to_path_buf()).collect();
    v.reverse();
    v
}
