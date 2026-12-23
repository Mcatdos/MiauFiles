//! MiauFiles — explorador de archivos para Android escrito en Rust (egui).

pub mod analyze;
#[cfg(feature = "receptor")]
pub mod bt_linux;
#[cfg(feature = "receptor")]
pub mod receptor;
pub mod app;
pub mod archive;
#[cfg(not(target_os = "android"))]
pub mod desk_script;
pub mod fsops;
pub mod jobs;
pub mod platform;
pub mod search;
pub mod transfer;
mod ui_files;
mod ui_home;
mod ui_pages;
pub mod thumbs;
pub mod util;
pub mod widgets;

use std::sync::Arc;

/// Archivo del sistema mapeado en memoria (sólo lectura, dura lo que dure la app).
struct Mapped {
    ptr: *const u8,
    len: usize,
}
// Es memoria de sólo lectura: se puede compartir entre hilos.
unsafe impl Send for Mapped {}
unsafe impl Sync for Mapped {}
impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}
impl Drop for Mapped {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.ptr as *mut libc::c_void, self.len) };
    }
}

/// Carga una fuente del sistema sin copiarla a la RAM: la de chino/japonés/coreano pesa unos 30 MB
/// y sólo se usan unos cuantos trazos. El sistema trae (y suelta) las páginas que hagan falta.
fn system_font(path: &str, index: u32) -> Option<egui::FontData> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len() as usize;
    if len == 0 {
        return None;
    }
    let ptr = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, f.as_raw_fd(), 0) };
    if ptr == libc::MAP_FAILED {
        return None;
    }
    Some(egui::FontData::from_blob(Arc::new(Mapped { ptr: ptr as *const u8, len }), index))
}

/// Fuentes: las de egui (incluyen iconos/emoji) + Roboto del sistema y una de respaldo
/// para nombres en coreano/japonés/chino si el teléfono la tiene.
pub fn setup_fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let candidates_main = ["/system/fonts/Roboto-Regular.ttf"];
    for path in candidates_main {
        if let Some(fd) = system_font(path, 0) {
            defs.font_data.insert("system".into(), Arc::new(fd));
            if let Some(f) = defs.families.get_mut(&egui::FontFamily::Proportional) {
                f.insert(0, "system".into());
            }
            break;
        }
    }
    let cjk = [
        ("/system/fonts/NotoSansCJK-Regular.ttc", 1u32), // índice 1 = coreano
        ("/system/fonts/NotoSansKR-Regular.otf", 0),
        ("/system/fonts/DroidSansFallback.ttf", 0),
        ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 1),
        ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 1),
    ];
    for (path, index) in cjk {
        if let Some(fd) = system_font(path, index) {
            defs.font_data.insert("cjk".into(), Arc::new(fd));
            for fam in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                if let Some(f) = defs.families.get_mut(&fam) {
                    f.push("cjk".into());
                }
            }
            break;
        }
    }
    ctx.set_fonts(defs);
}

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("MiauFiles"));
    std::panic::set_hook(Box::new(|info| {
        log::error!("PANIC: {info}");
    }));
    platform::set_app(app.clone());
    let opts = eframe::NativeOptions {
        android_app: Some(app),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    if let Err(e) = eframe::run_native("MiauFiles", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc))))) {
        log::error!("eframe: {e}");
    }
}

/// Versión de escritorio (Linux): sirve para probar y para usar la PC como emisor/receptor.
#[cfg(not(target_os = "android"))]
pub fn run_desktop() -> eframe::Result<()> {
    let _ = env_logger::try_init();
    let (w, h) = desk_script::window_size();
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([w, h]).with_title("MiauFiles"),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "MiauFiles",
        opts,
        Box::new(|cc| {
            let app = app::App::new(cc);
            Ok(Box::new(desk_script::Scripted::new(app)))
        }),
    )
}
