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

/// Fuentes: las de egui (incluyen iconos/emoji) + Roboto del sistema y una de respaldo
/// para nombres en coreano/japonés/chino si el teléfono la tiene.
pub fn setup_fonts(ctx: &egui::Context) {
    let mut defs = egui::FontDefinitions::default();
    let candidates_main = ["/system/fonts/Roboto-Regular.ttf"];
    for path in candidates_main {
        if let Ok(b) = std::fs::read(path) {
            defs.font_data.insert("system".into(), Arc::new(egui::FontData::from_owned(b)));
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
        if let Ok(b) = std::fs::read(path) {
            let mut fd = egui::FontData::from_owned(b);
            fd.index = index;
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
