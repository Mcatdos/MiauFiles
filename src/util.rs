//! Utilidades: tamaños, fechas, tipos de archivo, orden natural.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use egui::Color32;

pub fn human_size(n: u64) -> String {
    const U: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if v >= 100.0 {
        format!("{:.0} {}", v, U[i])
    } else if v >= 10.0 {
        format!("{:.1} {}", v, U[i])
    } else {
        format!("{:.2} {}", v, U[i])
    }
}

pub fn human_speed(bytes_per_sec: f64) -> String {
    format!("{}/s", human_size(bytes_per_sec.max(0.0) as u64))
}

pub fn human_duration(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "—".into();
    }
    let s = secs.round() as u64;
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min {} s", s / 60, s % 60)
    } else {
        format!("{} h {} min", s / 3600, (s % 3600) / 60)
    }
}

pub fn fmt_time(t: Option<SystemTime>) -> String {
    match t {
        Some(t) => {
            let dt: chrono::DateTime<chrono::Local> = t.into();
            dt.format("%d/%m/%Y %H:%M").to_string()
        }
        None => "—".into(),
    }
}

pub fn fmt_time_short(t: Option<SystemTime>) -> String {
    match t {
        Some(t) => {
            let dt: chrono::DateTime<chrono::Local> = t.into();
            let now = chrono::Local::now();
            use chrono::Datelike;
            if dt.date_naive() == now.date_naive() {
                dt.format("Hoy %H:%M").to_string()
            } else if dt.year() == now.year() {
                // «%b» de chrono sale en inglés (Dec, Jan…).
                const MES: [&str; 12] = ["ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic"];
                format!("{:02} {} {}", dt.day(), MES[dt.month0() as usize], dt.format("%H:%M"))
            } else {
                dt.format("%d/%m/%Y").to_string()
            }
        }
        None => String::new(),
    }
}

/// Extensión en minúsculas; reconoce las dobles de tar (tar.gz, tar.xz…).
pub fn ext_of(name: &str) -> String {
    let lower = name.to_lowercase();
    for d in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if lower.ends_with(d) {
            return d[1..].to_string();
        }
    }
    match lower.rfind('.') {
        Some(i) if i > 0 && i + 1 < lower.len() => lower[i + 1..].to_string(),
        _ => String::new(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Folder,
    Image,
    Video,
    Audio,
    Document,
    Pdf,
    Archive,
    Apk,
    Code,
    Other,
}

impl Kind {
    pub fn of_ext(ext: &str) -> Kind {
        match ext {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "heic" | "heif" | "avif" | "svg"
            | "tif" | "tiff" | "ico" | "raw" | "dng" | "psd" | "exr" => Kind::Image,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "3gp" | "m4v" | "wmv" | "flv" | "ts" | "mpg"
            | "mpeg" => Kind::Video,
            "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wma" | "amr" | "mid"
            | "midi" | "aiff" => Kind::Audio,
            "pdf" => Kind::Pdf,
            "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods" | "csv" | "ppt"
            | "pptx" | "odp" | "epub" | "srt" | "ass" => Kind::Document,
            "zip" | "7z" | "rar" | "tar" | "gz" | "tgz" | "bz2" | "tbz2" | "xz" | "txz" | "zst"
            | "tar.gz" | "tar.bz2" | "tar.xz" | "tar.zst" | "jar" | "cab" | "iso" => Kind::Archive,
            "apk" | "apks" | "xapk" | "apkm" => Kind::Apk,
            "rs" | "c" | "cpp" | "h" | "hpp" | "py" | "js" | "java" | "kt" | "json"
            | "xml" | "html" | "css" | "sh" | "toml" | "yaml" | "yml" | "ini" | "cfg" | "log"
            | "jsx" | "lua" | "go" | "glsl" | "hlsl" => Kind::Code,
            _ => Kind::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Kind::Folder => "Carpetas",
            Kind::Image => "Imágenes",
            Kind::Video => "Videos",
            Kind::Audio => "Audio",
            Kind::Document => "Documentos",
            Kind::Pdf => "PDF",
            Kind::Archive => "Comprimidos",
            Kind::Apk => "APK",
            Kind::Code => "Código",
            Kind::Other => "Otros",
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            Kind::Folder => Color32::from_rgb(0xF2, 0xB1, 0x34),
            Kind::Image => Color32::from_rgb(0x3D, 0xA8, 0x6B),
            Kind::Video => Color32::from_rgb(0xE0, 0x4F, 0x5F),
            Kind::Audio => Color32::from_rgb(0xA0, 0x62, 0xD8),
            Kind::Document => Color32::from_rgb(0x3B, 0x82, 0xDB),
            Kind::Pdf => Color32::from_rgb(0xD9, 0x3A, 0x2B),
            Kind::Archive => Color32::from_rgb(0x8D, 0x6E, 0x4E),
            Kind::Apk => Color32::from_rgb(0x2E, 0xB8, 0xA6),
            Kind::Code => Color32::from_rgb(0x55, 0x6C, 0x8A),
            Kind::Other => Color32::from_rgb(0x80, 0x86, 0x90),
        }
    }

    /// Categorías del analizador (sin carpetas).
    pub const FILE_KINDS: [Kind; 9] = [
        Kind::Image,
        Kind::Video,
        Kind::Audio,
        Kind::Document,
        Kind::Pdf,
        Kind::Archive,
        Kind::Apk,
        Kind::Code,
        Kind::Other,
    ];
}

pub fn is_archive_ext(ext: &str) -> bool {
    matches!(
        ext,
        "zip" | "jar" | "apk" | "7z" | "rar" | "tar" | "tar.gz" | "tgz" | "tar.bz2" | "tbz2"
            | "tar.xz" | "txz" | "tar.zst" | "gz" | "bz2" | "xz" | "zst"
    )
}

pub fn mime_of_ext(ext: &str) -> &'static str {
    match ext {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "heic" | "heif" => "image/heif",
        "svg" => "image/svg+xml",
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "3gp" => "video/3gpp",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "ogg" | "opus" => "audio/ogg",
        "m4a" | "aac" => "audio/mp4",
        "pdf" => "application/pdf",
        "txt" | "log" | "md" | "ini" | "cfg" | "toml" | "rs" | "c" | "cpp" | "h" | "py"
        | "sh" => "text/plain",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "xml" => "text/xml",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "epub" => "application/epub+zip",
        "zip" => "application/zip",
        "7z" => "application/x-7z-compressed",
        "rar" => "application/vnd.rar",
        "apk" => "application/vnd.android.package-archive",
        _ => "*/*",
    }
}

/// Comparación natural ("foto2" < "foto10"), sin distinguir mayúsculas.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(|c| c.is_ascii_digit()) {
                    na.push(c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(|c| c.is_ascii_digit()) {
                    nb.push(c);
                    bi.next();
                }
                let ta = na.trim_start_matches('0');
                let tb = nb.trim_start_matches('0');
                let o = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                let lx = fold_char(x);
                let ly = fold_char(y);
                if lx != ly {
                    return lx.cmp(&ly);
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// Minúscula y sin acento (para ordenar y buscar).
pub fn fold_char(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    match c {
        'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
        'é' | 'è' | 'ë' | 'ê' => 'e',
        'í' | 'ì' | 'ï' | 'î' => 'i',
        'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
        'ú' | 'ù' | 'ü' | 'û' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        _ => c,
    }
}

pub fn fold(s: &str) -> String {
    // Quita también los acentos combinados (nombres en forma NFD).
    s.chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).map(fold_char).collect()
}

/// Nombre libre en `dir`: "foto.jpg" → "foto (1).jpg".
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() && first.symlink_metadata().is_err() {
        return first;
    }
    let ext = ext_of(name);
    let (stem, dot_ext) = if !ext.is_empty() && name.len() > ext.len() + 1 {
        let cut = name.len() - ext.len() - 1;
        (&name[..cut], &name[cut..])
    } else {
        (name, "")
    };
    for i in 1..100_000 {
        let p = dir.join(format!("{stem} ({i}){dot_ext}"));
        if p.symlink_metadata().is_err() {
            return p;
        }
    }
    first
}

/// Nombre de archivo válido (sin / ni caracteres prohibidos en FAT/exFAT).
pub fn sanitize_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if (c as u32) < 32 => '_',
            c => c,
        })
        .collect();
    let s = s.trim().trim_end_matches('.').to_string();
    if s.is_empty() || s == "." || s == ".." {
        "archivo".into()
    } else {
        s
    }
}

/// Ruta relativa segura (sin "..", sin raíz), para recibir archivos o extraer.
pub fn safe_relative(rel: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in rel.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        out.push(sanitize_name(part));
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

pub fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn natural() {
        let mut v = vec!["foto10", "Foto2", "foto1", "árbol", "zeta", "abc"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["abc", "árbol", "foto1", "Foto2", "foto10", "zeta"]);
    }
    #[test]
    fn exts() {
        assert_eq!(ext_of("a.TAR.GZ"), "tar.gz");
        assert_eq!(ext_of(".bashrc"), "");
        assert_eq!(ext_of("x.pdf"), "pdf");
    }
    #[test]
    fn rel() {
        assert!(safe_relative("../x").is_none());
        assert_eq!(safe_relative("/a/b.txt").unwrap(), PathBuf::from("a/b.txt"));
    }
}
