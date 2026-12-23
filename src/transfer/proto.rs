//! Protocolo de transferencia (igual para red local, Bluetooth e internet):
//!
//!   emisor → "MIAU" + u32 largo + JSON {from, items[{path,size,dir,mtime}]}
//!   receptor → 1 byte (1 = acepto)
//!   emisor → contenido de cada archivo, uno tras otro
//!   receptor → 1 byte (1 = todo guardado)

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context as _, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::jobs::Job;
use crate::util;

pub const MAGIC: &[u8; 4] = b"MIAU";
/// Sondeo de la red local: "PING" → el receptor contesta su nombre en JSON y cierra.
pub const PING: &[u8; 4] = b"PING";

/// Nombre de este dispositivo (el receptor lo manda al aceptar, para el historial P2P).
pub static MY_NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();

pub enum First {
    Ping,
    Header(Header),
}

/// Lee lo primero que manda el otro lado: un sondeo o el encabezado de una transferencia.
pub async fn read_first<S: AsyncRead + Unpin>(s: &mut S) -> Result<First> {
    let mut m = [0u8; 4];
    s.read_exact(&mut m).await?;
    if &m == PING {
        return Ok(First::Ping);
    }
    if &m != MAGIC {
        bail!("Conexión desconocida");
    }
    Ok(First::Header(read_header_body(s).await?))
}

pub async fn answer_ping<S: AsyncWrite + Unpin>(s: &mut S) -> Result<()> {
    let j = serde_json::json!({"app": "miaufiles", "name": MY_NAME.get().cloned().unwrap_or_default()});
    let b = serde_json::to_vec(&j)?;
    s.write_u16(b.len() as u16).await?;
    s.write_all(&b).await?;
    s.flush().await?;
    Ok(())
}
const BUF: usize = 1 << 20;

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Item {
    pub path: String,
    pub size: u64,
    #[serde(default)]
    pub dir: bool,
    #[serde(default)]
    pub mtime: i64,
}

#[derive(serde::Serialize, serde::Deserialize, Debug)]
pub struct Header {
    pub from: String,
    pub items: Vec<Item>,
}

impl Header {
    pub fn total(&self) -> u64 {
        self.items.iter().filter(|i| !i.dir).map(|i| i.size).sum()
    }
    pub fn files(&self) -> usize {
        self.items.iter().filter(|i| !i.dir).count()
    }
}

/// Arma la lista (ruta absoluta, ruta relativa) de lo que se va a enviar, incluyendo carpetas.
pub fn plan(srcs: &[PathBuf]) -> Vec<(PathBuf, Item)> {
    let mut out = Vec::new();
    for s in srcs {
        let base = s.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        for e in walkdir::WalkDir::new(s).follow_links(false).sort_by_file_name().into_iter().flatten() {
            let ft = e.file_type();
            if !(ft.is_file() || ft.is_dir()) {
                continue;
            }
            let rel = e.path().strip_prefix(&base).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
            let meta = e.metadata().ok();
            let mtime = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            out.push((
                e.path().to_path_buf(),
                Item {
                    path: rel,
                    size: if ft.is_file() { meta.map(|m| m.len()).unwrap_or(0) } else { 0 },
                    dir: ft.is_dir(),
                    mtime,
                },
            ));
        }
    }
    out
}

pub async fn send<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    from: &str,
    plan: &[(PathBuf, Item)],
    job: &Job,
) -> Result<String> {
    send_named(s, from, plan, job).await.map(|x| x.0)
}

/// Igual que `send`, y además devuelve el nombre del receptor si lo dijo.
pub async fn send_named<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    from: &str,
    plan: &[(PathBuf, Item)],
    job: &Job,
) -> Result<(String, Option<String>)> {
    let header = Header { from: from.to_string(), items: plan.iter().map(|(_, i)| i.clone()).collect() };
    let json = serde_json::to_vec(&header)?;
    job.set_total(header.total());
    job.set_detail("Esperando al otro dispositivo…");
    s.write_all(MAGIC).await?;
    s.write_u32(json.len() as u32).await?;
    s.write_all(&json).await?;
    s.flush().await?;
    let ok = s.read_u8().await.context("El otro dispositivo cerró la conexión")?;
    let mut peer_name = None;
    if ok == 2 {
        let n = s.read_u16().await? as usize;
        let mut b = vec![0u8; n.min(512)];
        s.read_exact(&mut b).await?;
        peer_name = Some(String::from_utf8_lossy(&b).into_owned()).filter(|x| !x.is_empty());
    } else if ok != 1 {
        bail!("El otro dispositivo rechazó la transferencia");
    }
    let mut buf = vec![0u8; BUF];
    for (abs, it) in plan {
        if it.dir {
            continue;
        }
        job.set_detail(&it.path);
        let mut f = File::open(abs).with_context(|| format!("Leer {}", abs.display()))?;
        let mut left = it.size;
        while left > 0 {
            job.check()?;
            let want = (left as usize).min(BUF);
            let n = std::io::Read::read(&mut f, &mut buf[..want])?;
            if n == 0 {
                // El archivo se encogió mientras se enviaba: rellena con ceros para no romper el flujo.
                buf[..want].fill(0);
                s.write_all(&buf[..want]).await?;
                left -= want as u64;
                job.add_done(want as u64);
                continue;
            }
            s.write_all(&buf[..n]).await?;
            left -= n as u64;
            job.add_done(n as u64);
        }
    }
    s.flush().await?;
    job.set_detail("Confirmando…");
    let fin = s.read_u8().await.context("Se perdió la conexión al final")?;
    if fin != 1 {
        bail!("El receptor reportó un error al guardar");
    }
    let n = header.files();
    Ok((format!("Enviado{}: {} archivo{} ({})", if n == 1 { "" } else { "s" }, n, if n == 1 { "" } else { "s" }, util::human_size(header.total())), peer_name))
}

/// Lee el encabezado (se usa antes de crear la tarea para saber quién envía).
pub async fn read_header<S: AsyncRead + Unpin>(s: &mut S) -> Result<Header> {
    let mut m = [0u8; 4];
    s.read_exact(&mut m).await?;
    if &m != MAGIC {
        bail!("Conexión desconocida");
    }
    read_header_body(s).await
}

async fn read_header_body<S: AsyncRead + Unpin>(s: &mut S) -> Result<Header> {
    let len = s.read_u32().await? as usize;
    if len > 64 << 20 {
        bail!("Encabezado demasiado grande");
    }
    let mut j = vec![0u8; len];
    s.read_exact(&mut j).await?;
    Ok(serde_json::from_slice(&j)?)
}

pub async fn receive_body<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    header: &Header,
    dest: &Path,
    job: &Job,
) -> Result<String> {
    job.set_total(header.total());
    job.touch(dest);
    fs::create_dir_all(dest)?;
    // Nombres de primer nivel sin choques: "foto.jpg" → "foto (1).jpg" si ya existe.
    let mut renames: std::collections::HashMap<String, String> = Default::default();
    for it in &header.items {
        let top = it.path.split('/').next().unwrap_or("").to_string();
        if !renames.contains_key(&top) {
            let clean = util::sanitize_name(&top);
            let target = util::unique_path(dest, &clean);
            renames.insert(top, util::file_name(&target));
        }
    }
    // Acepta (2) y dice su nombre.
    let me = MY_NAME.get().cloned().unwrap_or_default();
    s.write_u8(2).await?;
    s.write_u16(me.len().min(512) as u16).await?;
    s.write_all(&me.as_bytes()[..me.len().min(512)]).await?;
    s.flush().await?;
    let mut buf = vec![0u8; BUF];
    for it in &header.items {
        let (top, rest) = it.path.split_once('/').unwrap_or((&it.path, ""));
        let top = renames.get(top).cloned().unwrap_or_else(|| util::sanitize_name(top));
        let rel = if rest.is_empty() { top } else { format!("{top}/{rest}") };
        let Some(rel) = util::safe_relative(&rel) else { bail!("Ruta inválida en la transferencia") };
        let out = dest.join(rel);
        if it.dir {
            fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(p) = out.parent() {
            fs::create_dir_all(p)?;
        }
        job.set_detail(&it.path);
        let mut f = std::io::BufWriter::with_capacity(BUF, File::create(&out).with_context(|| format!("Crear {}", out.display()))?);
        let mut left = it.size;
        let saved: Result<()> = async {
            while left > 0 {
                job.check()?;
                let want = (left as usize).min(BUF);
                // Se puede cancelar aunque el emisor haya dejado de mandar.
                let n = tokio::select! {
                    r = s.read(&mut buf[..want]) => r?,
                    _ = job.wait_cancelled() => bail!(crate::jobs::Cancelled),
                };
                if n == 0 {
                    bail!("La conexión se cortó a la mitad de «{}»", it.path);
                }
                f.write_all(&buf[..n])?;
                left -= n as u64;
                job.add_done(n as u64);
            }
            Ok(f.flush()?)
        }
        .await;
        drop(f);
        if saved.is_err() {
            // Ni cancelado, ni cortado, ni sin espacio: no se deja un archivo a medias.
            let _ = fs::remove_file(&out);
        }
        saved?;
        if it.mtime > 0 {
            if let Ok(file) = File::options().write(true).open(&out) {
                let _ = file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(it.mtime as u64));
            }
        }
    }
    s.write_u8(1).await?;
    s.flush().await?;
    // Espera a que el emisor cierre (así la confirmación final no se pierde en Bluetooth).
    let mut b = [0u8; 1];
    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), s.read(&mut b)).await;
    let n = header.files();
    Ok(format!(
        "Recibido{} de {}: {} archivo{} ({})",
        if n == 1 { "" } else { "s" },
        header.from,
        n,
        if n == 1 { "" } else { "s" },
        util::human_size(header.total())
    ))
}
