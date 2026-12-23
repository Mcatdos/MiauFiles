//! Comprimir y descomprimir: zip/jar/apk, 7z, rar (sólo extraer), tar, tar.gz/xz/bz2/zst, gz/xz/bz2/zst.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context as _, Result};

use crate::jobs::Job;
use crate::util;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Zip,
    SevenZ,
    Tar,
    TarGz,
    TarXz,
    TarBz2,
    TarZst,
    Jar,
}

impl Format {
    pub const ALL: [Format; 8] = [
        Format::Zip,
        Format::SevenZ,
        Format::TarGz,
        Format::TarXz,
        Format::TarZst,
        Format::TarBz2,
        Format::Tar,
        Format::Jar,
    ];
    pub fn ext(self) -> &'static str {
        match self {
            Format::Zip => "zip",
            Format::SevenZ => "7z",
            Format::Tar => "tar",
            Format::TarGz => "tar.gz",
            Format::TarXz => "tar.xz",
            Format::TarBz2 => "tar.bz2",
            Format::TarZst => "tar.zst",
            Format::Jar => "jar",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Format::Zip => "ZIP",
            Format::SevenZ => "7z",
            Format::Tar => "TAR (sin comprimir)",
            Format::TarGz => "TAR.GZ",
            Format::TarXz => "TAR.XZ",
            Format::TarBz2 => "TAR.BZ2",
            Format::TarZst => "TAR.ZST (muy rápido)",
            Format::Jar => "JAR",
        }
    }
    pub fn supports_password(self) -> bool {
        matches!(self, Format::Zip | Format::SevenZ)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Store,
    Fast,
    Normal,
    Max,
}

impl Level {
    pub const ALL: [Level; 4] = [Level::Store, Level::Fast, Level::Normal, Level::Max];
    pub fn label(self) -> &'static str {
        match self {
            Level::Store => "Sin compresión",
            Level::Fast => "Rápido",
            Level::Normal => "Normal",
            Level::Max => "Máximo",
        }
    }
}

/// Lector que cuenta bytes para la barra de progreso.
struct Counting<'a, R> {
    inner: R,
    job: &'a Job,
}

impl<R: Read> Read for Counting<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.job.cancelled() {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelado"));
        }
        let n = self.inner.read(buf)?;
        self.job.add_done(n as u64);
        Ok(n)
    }
}

struct Item {
    abs: PathBuf,
    name: String, // ruta dentro del archivo, con '/'
    is_dir: bool,
    size: u64,
}

fn collect(srcs: &[PathBuf], job: &Job) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    for s in srcs {
        let base = s.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        for e in walkdir::WalkDir::new(s).follow_links(false).sort_by_file_name() {
            job.check()?;
            let e = match e {
                Ok(e) => e,
                Err(_) => continue,
            };
            let ft = e.file_type();
            if !(ft.is_dir() || ft.is_file()) {
                continue;
            }
            let rel = e.path().strip_prefix(&base).unwrap_or(e.path());
            let name = rel.to_string_lossy().replace('\\', "/");
            let size = if ft.is_file() { e.metadata().map(|m| m.len()).unwrap_or(0) } else { 0 };
            items.push(Item { abs: e.path().to_path_buf(), name, is_dir: ft.is_dir(), size });
        }
    }
    Ok(items)
}

pub fn compress(
    srcs: &[PathBuf],
    dest: &Path,
    fmt: Format,
    level: Level,
    password: Option<&str>,
    job: &Job,
) -> Result<String> {
    job.set_detail("Preparando…");
    let items = collect(srcs, job)?;
    job.set_total(items.iter().map(|i| i.size).sum());
    if let Some(p) = dest.parent() {
        job.touch(p);
    }
    let tmp = dest.with_extension("miaupart");
    let r = (|| -> Result<()> {
        match fmt {
            Format::Zip | Format::Jar => write_zip(&items, &tmp, level, password, job),
            Format::SevenZ => write_7z(&items, &tmp, level, password, job),
            _ => write_tar(&items, &tmp, fmt, level, job),
        }
    })();
    if let Err(e) = r {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    fs::rename(&tmp, dest)?;
    let out = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    Ok(format!("Creado {} ({})", util::file_name(dest), util::human_size(out)))
}

fn write_zip(items: &[Item], dest: &Path, level: Level, password: Option<&str>, job: &Job) -> Result<()> {
    use zip::write::SimpleFileOptions;
    use zip::CompressionMethod;
    let f = BufWriter::with_capacity(1 << 20, File::create(dest).context("No se pudo crear el archivo")?);
    let mut zw = zip::ZipWriter::new(f);
    let (method, lvl) = match level {
        Level::Store => (CompressionMethod::Stored, None),
        Level::Fast => (CompressionMethod::Deflated, Some(1)),
        Level::Normal => (CompressionMethod::Deflated, Some(6)),
        Level::Max => (CompressionMethod::Deflated, Some(9)),
    };
    let pw = password.filter(|p| !p.is_empty());
    for it in items {
        job.check()?;
        let mut o = SimpleFileOptions::default()
            .compression_method(method)
            .compression_level(lvl)
            .unix_permissions(if it.is_dir { 0o755 } else { 0o644 })
            .large_file(it.size >= 0xFFFF_0000);
        if let Ok(t) = fs::metadata(&it.abs).and_then(|m| m.modified()) {
            let dt: chrono::DateTime<chrono::Local> = t.into();
            use chrono::{Datelike, Timelike};
            if let Ok(z) = zip::DateTime::from_date_and_time(
                dt.year().clamp(1980, 2107) as u16,
                dt.month() as u8,
                dt.day() as u8,
                dt.hour() as u8,
                dt.minute() as u8,
                dt.second().min(59) as u8,
            ) {
                o = o.last_modified_time(z);
            }
        }
        if let Some(p) = pw {
            o = o.with_aes_encryption(zip::AesMode::Aes256, p);
        }
        if it.is_dir {
            zw.add_directory(format!("{}/", it.name), o)?;
        } else {
            job.set_detail(&it.name);
            zw.start_file(&it.name, o)?;
            let mut r = Counting { inner: File::open(&it.abs)?, job };
            io::copy(&mut r, &mut zw)?;
        }
    }
    zw.finish()?.flush()?;
    Ok(())
}

fn write_7z(items: &[Item], dest: &Path, level: Level, password: Option<&str>, job: &Job) -> Result<()> {
    use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod, Password};
    let mut w = ArchiveWriter::create(dest).map_err(|e| anyhow!("7z: {e}"))?;
    let mut methods: Vec<EncoderConfiguration> = Vec::new();
    if let Some(p) = password.filter(|p| !p.is_empty()) {
        methods.push(AesEncoderOptions::new(Password::new(p)).into());
        w.set_encrypt_header(true);
    }
    match level {
        Level::Store => methods.push(EncoderMethod::COPY.into()),
        Level::Fast => methods.push(Lzma2Options::from_level(1).into()),
        Level::Normal => methods.push(Lzma2Options::from_level(5).into()),
        Level::Max => methods.push(Lzma2Options::from_level(7).into()),
    }
    w.set_content_methods(methods);
    for it in items {
        job.check()?;
        let entry = ArchiveEntry::from_path(&it.abs, it.name.clone());
        if it.is_dir {
            w.push_archive_entry::<&[u8]>(entry, None).map_err(|e| anyhow!("7z: {e}"))?;
        } else {
            job.set_detail(&it.name);
            let r = Counting { inner: BufReader::new(File::open(&it.abs)?), job };
            w.push_archive_entry(entry, Some(r)).map_err(|e| anyhow!("7z: {e}"))?;
        }
    }
    job.check()?;
    w.finish()?;
    Ok(())
}

fn write_tar(items: &[Item], dest: &Path, fmt: Format, level: Level, job: &Job) -> Result<()> {
    let f = BufWriter::with_capacity(1 << 20, File::create(dest).context("No se pudo crear el archivo")?);
    let enc: Box<dyn Write> = match fmt {
        Format::Tar => Box::new(f),
        Format::TarGz => {
            let l = match level {
                Level::Store => 0,
                Level::Fast => 1,
                Level::Normal => 6,
                Level::Max => 9,
            };
            Box::new(flate2::write::GzEncoder::new(f, flate2::Compression::new(l)))
        }
        Format::TarBz2 => {
            let l = match level {
                Level::Store | Level::Fast => 1,
                Level::Normal => 6,
                Level::Max => 9,
            };
            Box::new(bzip2::write::BzEncoder::new(f, bzip2::Compression::new(l)))
        }
        Format::TarXz => {
            let l = match level {
                Level::Store => 0,
                Level::Fast => 1,
                Level::Normal => 6,
                Level::Max => 8,
            };
            Box::new(liblzma::write::XzEncoder::new(f, l))
        }
        Format::TarZst => {
            let l = match level {
                Level::Store => 1,
                Level::Fast => 3,
                Level::Normal => 9,
                Level::Max => 19,
            };
            Box::new(zstd::stream::write::Encoder::new(f, l)?.auto_finish())
        }
        _ => unreachable!(),
    };
    let mut b = tar::Builder::new(enc);
    b.mode(tar::HeaderMode::Deterministic);
    for it in items {
        job.check()?;
        if it.is_dir {
            b.append_dir(&it.name, &it.abs)?;
        } else {
            job.set_detail(&it.name);
            let meta = fs::metadata(&it.abs)?;
            let mut h = tar::Header::new_gnu();
            h.set_metadata(&meta);
            h.set_mode(0o644);
            let r = Counting { inner: File::open(&it.abs)?, job };
            b.append_data(&mut h, &it.name, r)?;
        }
    }
    let mut enc = b.into_inner()?;
    enc.flush()?;
    drop(enc);
    Ok(())
}

// ------------------------------------------------------------------ extraer

pub fn kind_of(path: &Path) -> Option<&'static str> {
    let ext = util::ext_of(&util::file_name(path));
    Some(match ext.as_str() {
        "zip" | "jar" | "apk" | "apks" | "xapk" | "epub" | "docx" | "xlsx" | "pptx" | "odt" | "cbz" => "zip",
        "7z" => "7z",
        "rar" | "cbr" => "rar",
        "tar" => "tar",
        "tar.gz" | "tgz" => "tar.gz",
        "tar.bz2" | "tbz2" => "tar.bz2",
        "tar.xz" | "txz" => "tar.xz",
        "tar.zst" => "tar.zst",
        "gz" => "gz",
        "bz2" => "bz2",
        "xz" => "xz",
        "zst" => "zst",
        _ => return sniff(path),
    })
}

fn sniff(path: &Path) -> Option<&'static str> {
    let mut b = [0u8; 8];
    let n = File::open(path).ok()?.read(&mut b).ok()?;
    let b = &b[..n];
    if b.starts_with(b"PK\x03\x04") {
        Some("zip")
    } else if b.starts_with(&[b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C]) {
        Some("7z")
    } else if b.starts_with(b"Rar!") {
        Some("rar")
    } else if b.starts_with(&[0x1f, 0x8b]) {
        Some("gz")
    } else if b.starts_with(&[0xFD, b'7', b'z', b'X', b'Z']) {
        Some("xz")
    } else if b.starts_with(b"BZh") {
        Some("bz2")
    } else if b.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]) {
        Some("zst")
    } else {
        None
    }
}

fn friendly(e: anyhow::Error) -> anyhow::Error {
    let s = format!("{e:#}").to_lowercase();
    if s.contains("password") || s.contains("decrypt") || s.contains("contraseña") {
        anyhow!("El archivo tiene contraseña o la contraseña es incorrecta")
    } else {
        e
    }
}

fn write_entry(dest_root: &Path, rel: &str, r: &mut dyn Read, job: &Job) -> Result<()> {
    let Some(rel) = util::safe_relative(rel) else { return Ok(()) };
    let out = dest_root.join(rel);
    if let Some(p) = out.parent() {
        fs::create_dir_all(p)?;
    }
    let mut w = BufWriter::with_capacity(1 << 20, File::create(&out).with_context(|| format!("Crear {}", out.display()))?);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        job.check()?;
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n])?;
        job.add_done(n as u64);
    }
    w.flush()?;
    Ok(())
}

/// Extrae `archive` dentro de `dest` (se crea si no existe).
pub fn extract(archive: &Path, dest: &Path, password: Option<&str>, job: &Job) -> Result<String> {
    let kind = kind_of(archive).context("Formato no reconocido")?;
    fs::create_dir_all(dest)?;
    if let Some(p) = dest.parent() {
        job.touch(p);
    }
    job.touch(dest);
    let pw = password.filter(|p| !p.is_empty());
    let r = match kind {
        "zip" => extract_zip(archive, dest, pw, job),
        "7z" => extract_7z(archive, dest, pw, job),
        "rar" => extract_rar(archive, dest, pw, job),
        "gz" | "bz2" | "xz" | "zst" => extract_single(archive, dest, kind, job),
        _ => extract_tar(archive, dest, kind, job),
    };
    r.map_err(friendly)?;
    Ok(format!("Extraído en {}", util::file_name(dest)))
}

fn extract_zip(archive: &Path, dest: &Path, pw: Option<&str>, job: &Job) -> Result<()> {
    let mut z = zip::ZipArchive::new(BufReader::new(File::open(archive)?))?;
    let mut total = 0u64;
    for i in 0..z.len() {
        if let Ok(f) = z.by_index_raw(i) {
            total += f.size();
        }
    }
    job.set_total(total);
    for i in 0..z.len() {
        job.check()?;
        let mut f = match pw {
            Some(p) => z.by_index_decrypt(i, p.as_bytes())?,
            None => z.by_index(i)?,
        };
        let name = match f.enclosed_name() {
            Some(n) => n.to_string_lossy().into_owned(),
            None => continue,
        };
        if f.is_dir() {
            if let Some(rel) = util::safe_relative(&name) {
                fs::create_dir_all(dest.join(rel))?;
            }
            continue;
        }
        job.set_detail(&name);
        write_entry(dest, &name, &mut f, job)?;
    }
    Ok(())
}

fn extract_7z(archive: &Path, dest: &Path, pw: Option<&str>, job: &Job) -> Result<()> {
    use sevenz_rust2::{ArchiveReader, Password};
    let mut r = ArchiveReader::open(archive, Password::new(pw.unwrap_or(""))).map_err(|e| anyhow!("7z: {e}"))?;
    job.set_total(r.archive().files.iter().map(|f| f.size).sum());
    let mut err: Option<anyhow::Error> = None;
    r.for_each_entries(|entry, reader| {
        if job.cancelled() {
            return Ok(false);
        }
        if entry.is_directory {
            if let Some(rel) = util::safe_relative(&entry.name) {
                let _ = fs::create_dir_all(dest.join(rel));
            }
            return Ok(true);
        }
        job.set_detail(&entry.name);
        if let Err(e) = write_entry(dest, &entry.name, reader, job) {
            err = Some(e);
            return Ok(false);
        }
        Ok(true)
    })
    .map_err(|e| anyhow!("7z: {e}"))?;
    job.check()?;
    if let Some(e) = err {
        return Err(e);
    }
    Ok(())
}

fn extract_rar(archive: &Path, dest: &Path, pw: Option<&str>, job: &Job) -> Result<()> {
    let path = archive.to_path_buf();
    // Primero el total para el progreso.
    let listing = match pw {
        Some(p) => unrar::Archive::with_password(&path, p.as_bytes()).open_for_listing(),
        None => unrar::Archive::new(&path).open_for_listing(),
    }
    .map_err(|e| anyhow!("RAR: {e}"))?;
    let mut total = 0u64;
    for h in listing.flatten() {
        total += h.unpacked_size;
    }
    job.set_total(total);
    let mut a = match pw {
        Some(p) => unrar::Archive::with_password(&path, p.as_bytes()).open_for_processing(),
        None => unrar::Archive::new(&path).open_for_processing(),
    }
    .map_err(|e| anyhow!("RAR: {e}"))?;
    while let Some(h) = a.read_header().map_err(|e| anyhow!("RAR: {e}"))? {
        job.check()?;
        let e = h.entry();
        let name = e.filename.to_string_lossy().into_owned();
        let size = e.unpacked_size;
        let ok_path = util::safe_relative(&name).is_some();
        a = if e.is_file() && ok_path {
            job.set_detail(&name);
            let r = h.extract_with_base(dest).map_err(|e| anyhow!("RAR: {e}"))?;
            job.add_done(size);
            r
        } else {
            h.skip().map_err(|e| anyhow!("RAR: {e}"))?
        };
    }
    Ok(())
}

fn decoder(kind: &str, r: impl Read + 'static) -> Result<Box<dyn Read>> {
    Ok(match kind {
        "tar" => Box::new(r),
        "tar.gz" | "gz" => Box::new(flate2::read::MultiGzDecoder::new(r)),
        "tar.bz2" | "bz2" => Box::new(bzip2::read::MultiBzDecoder::new(r)),
        "tar.xz" | "xz" => Box::new(liblzma::read::XzDecoder::new_multi_decoder(r)),
        "tar.zst" | "zst" => Box::new(zstd::stream::read::Decoder::new(r)?),
        _ => bail!("Formato no soportado"),
    })
}

/// Lector compartido que cuenta para el progreso (sin préstamos, para cajas 'static).
struct SharedCount {
    inner: BufReader<File>,
    counter: std::sync::Arc<std::sync::atomic::AtomicU64>,
}
impl Read for SharedCount {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.counter.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
        Ok(n)
    }
}

fn extract_tar(archive: &Path, dest: &Path, kind: &str, job: &Job) -> Result<()> {
    let f = File::open(archive)?;
    job.set_total(f.metadata()?.len());
    let counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let dec = decoder(kind, SharedCount { inner: BufReader::with_capacity(1 << 20, f), counter: counter.clone() })?;
    let mut a = tar::Archive::new(dec);
    a.set_preserve_permissions(false);
    a.set_preserve_mtime(true);
    a.set_overwrite(true);
    for e in a.entries()? {
        job.check()?;
        let mut e = e?;
        let name = e.path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        job.set_detail(&name);
        let t = e.header().entry_type();
        if t.is_symlink() || t.is_hard_link() {
            continue; // el almacenamiento compartido de Android no admite enlaces
        }
        e.unpack_in(dest).with_context(|| format!("Extraer {name}"))?;
        job.set_done(counter.load(std::sync::atomic::Ordering::Relaxed));
    }
    Ok(())
}

fn extract_single(archive: &Path, dest: &Path, kind: &str, job: &Job) -> Result<()> {
    let f = File::open(archive)?;
    job.set_total(f.metadata()?.len());
    let counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut dec = decoder(kind, SharedCount { inner: BufReader::with_capacity(1 << 20, f), counter: counter.clone() })?;
    let name = util::file_name(archive);
    let stem = name.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or_else(|| format!("{name}.out"));
    let out = util::unique_path(dest, &stem);
    let mut w = BufWriter::with_capacity(1 << 20, File::create(&out)?);
    let mut buf = vec![0u8; 1 << 20];
    loop {
        job.check()?;
        let n = dec.read(&mut buf)?;
        if n == 0 {
            break;
        }
        w.write_all(&buf[..n])?;
        job.set_done(counter.load(std::sync::atomic::Ordering::Relaxed));
    }
    w.flush()?;
    Ok(())
}

// ------------------------------------------------------------------ ver contenido

#[derive(Clone, Debug)]
pub struct ListItem {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

pub fn list(archive: &Path, password: Option<&str>) -> Result<Vec<ListItem>> {
    let kind = kind_of(archive).context("Formato no reconocido")?;
    let pw = password.filter(|p| !p.is_empty());
    let mut out = Vec::new();
    match kind {
        "zip" => {
            let mut z = zip::ZipArchive::new(BufReader::new(File::open(archive)?))?;
            for i in 0..z.len() {
                let f = z.by_index_raw(i)?;
                out.push(ListItem { name: f.name()?.to_string(), size: f.size(), is_dir: f.is_dir() });
            }
        }
        "7z" => {
            use sevenz_rust2::{Archive, Password};
            let a = Archive::open_with_password(archive, &Password::new(pw.unwrap_or("")))
                .map_err(|e| friendly(anyhow!("7z: {e}")))?;
            for f in a.files {
                out.push(ListItem { name: f.name, size: f.size, is_dir: f.is_directory });
            }
        }
        "rar" => {
            let path = archive.to_path_buf();
            let l = match pw {
                Some(p) => unrar::Archive::with_password(&path, p.as_bytes()).open_for_listing(),
                None => unrar::Archive::new(&path).open_for_listing(),
            }
            .map_err(|e| friendly(anyhow!("RAR: {e}")))?;
            for h in l {
                let h = h.map_err(|e| friendly(anyhow!("RAR: {e}")))?;
                out.push(ListItem {
                    name: h.filename.to_string_lossy().into_owned(),
                    size: h.unpacked_size,
                    is_dir: h.is_directory(),
                });
            }
        }
        "gz" | "bz2" | "xz" | "zst" => {
            let name = util::file_name(archive);
            let stem = name.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or(name);
            out.push(ListItem { name: stem, size: fs::metadata(archive)?.len(), is_dir: false });
        }
        _ => {
            let counter = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
            let dec = decoder(kind, SharedCount { inner: BufReader::new(File::open(archive)?), counter })?;
            let mut a = tar::Archive::new(dec);
            for e in a.entries()? {
                let e = e?;
                out.push(ListItem {
                    name: e.path()?.to_string_lossy().into_owned(),
                    size: e.header().size().unwrap_or(0),
                    is_dir: e.header().entry_type().is_dir(),
                });
                if out.len() > 50_000 {
                    break;
                }
            }
        }
    }
    Ok(out)
}

/// Carpeta de destino sugerida al extraer: "foto.zip" → "foto".
pub fn default_extract_dir(archive: &Path) -> PathBuf {
    let parent = archive.parent().unwrap_or(Path::new("/"));
    let name = util::file_name(archive);
    let ext = util::ext_of(&name);
    let stem = if !ext.is_empty() && name.len() > ext.len() + 1 {
        name[..name.len() - ext.len() - 1].to_string()
    } else {
        format!("{name}_extraído")
    };
    util::unique_path(parent, &stem)
}
