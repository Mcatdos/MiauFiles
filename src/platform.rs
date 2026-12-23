//! Puente con Android (JNI hacia MiauActivity.java). En escritorio hay sustitutos
//! para poder probar la app y usarla en la PC (Linux) como emisor/receptor.

use std::path::PathBuf;
use std::sync::OnceLock;

use anyhow::Result;
use parking_lot::Mutex;

static CTX: OnceLock<egui::Context> = OnceLock::new();

pub fn set_ctx(ctx: &egui::Context) {
    let _ = CTX.set(ctx.clone());
}

pub fn wake() {
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

#[derive(Clone, Debug)]
pub struct PromptReq {
    pub id: u32,
    pub title: String,
    pub initial: String,
    pub hint: String,
    pub password: bool,
}

/// Resultado de un diálogo de texto: (id, Some(texto)) o (id, None) si se canceló.
pub type PromptResult = (u32, Option<String>);

// =====================================================================================
#[cfg(target_os = "android")]
mod imp {
    use super::*;
    use jni::objects::{JObject, JString, JValue};
    use jni::{JNIEnv, JavaVM};

    /// La app de android-activity. Ojo: ndk_context guarda la *Application*, no la Activity,
    /// así que los métodos de MiauActivity se llaman sobre `activity_as_ptr()`.
    static APP: parking_lot::Mutex<Option<winit::platform::android::activity::AndroidApp>> = parking_lot::Mutex::new(None);

    pub fn set_app(app: winit::platform::android::activity::AndroidApp) {
        *APP.lock() = Some(app);
    }

    fn with_env<R>(f: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<R>) -> Option<R> {
        let (vm_ptr, act_ptr) = {
            let g = APP.lock();
            let app = g.as_ref()?;
            (app.vm_as_ptr(), app.activity_as_ptr())
        };
        let vm = unsafe { JavaVM::from_raw(vm_ptr.cast()) }.ok()?;
        let mut env = vm.attach_current_thread_permanently().ok()?;
        let act = unsafe { JObject::from_raw(act_ptr.cast()) };
        // Marco local: libera las referencias locales (hilos nativos nunca vuelven a Java).
        let r = env.with_local_frame(32, |env| f(env, &act));
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                log::warn!("JNI: {e}");
                None
            }
        }
    }

    fn jstr(env: &mut JNIEnv, o: JObject) -> Option<String> {
        if o.is_null() {
            return None;
        }
        let s = JString::from(o);
        env.get_string(&s).ok().map(|s| s.into())
    }

    pub fn call_void(name: &str, sig: &str, args: &[JValue]) {
        with_env(|env, act| env.call_method(act, name, sig, args).map(|_| ()));
    }

    pub fn call_str(name: &str, sig: &str, args: &[JValue]) -> Option<String> {
        with_env(|env, act| {
            let o = env.call_method(act, name, sig, args)?.l()?;
            Ok(jstr(env, o))
        })
        .flatten()
    }

    pub fn call_bool(name: &str, sig: &str, args: &[JValue]) -> bool {
        with_env(|env, act| env.call_method(act, name, sig, args)?.z()).unwrap_or(false)
    }

    pub fn call_int(name: &str, sig: &str, args: &[JValue]) -> i32 {
        with_env(|env, act| env.call_method(act, name, sig, args)?.i()).unwrap_or(-1)
    }

    pub fn s1(name: &str, a: &str) {
        with_env(|env, act| {
            let a = env.new_string(a)?;
            env.call_method(act, name, "(Ljava/lang/String;)V", &[JValue::Object(&a)]).map(|_| ())
        });
    }

    pub fn open_file(path: &str, mime: &str, chooser: bool) {
        with_env(|env, act| {
            let p = env.new_string(path)?;
            let m = env.new_string(mime)?;
            env.call_method(
                act,
                "openFile",
                "(Ljava/lang/String;Ljava/lang/String;Z)V",
                &[JValue::Object(&p), JValue::Object(&m), JValue::Bool(chooser as u8)],
            )
            .map(|_| ())
        });
    }

    pub fn prompt(r: &PromptReq) {
        with_env(|env, act| {
            let t = env.new_string(&r.title)?;
            let i = env.new_string(&r.initial)?;
            let h = env.new_string(&r.hint)?;
            env.call_method(
                act,
                "promptText",
                "(ILjava/lang/String;Ljava/lang/String;Ljava/lang/String;Z)V",
                &[JValue::Int(r.id as i32), JValue::Object(&t), JValue::Object(&i), JValue::Object(&h), JValue::Bool(r.password as u8)],
            )
            .map(|_| ())
        });
    }

    pub fn thumbnail(path: &str, kind: i32, size: i32) -> Option<(usize, usize, Vec<u8>)> {
        with_env(|env, act| {
            let p = env.new_string(path)?;
            let o = env
                .call_method(act, "thumbnail", "(Ljava/lang/String;II)[B", &[JValue::Object(&p), JValue::Int(kind), JValue::Int(size)])?
                .l()?;
            if o.is_null() {
                return Ok(None);
            }
            let arr = jni::objects::JByteArray::from(o);
            let mut v = env.convert_byte_array(&arr)?;
            if v.len() < 8 {
                return Ok(None);
            }
            let w = u32::from_be_bytes([v[0], v[1], v[2], v[3]]) as usize;
            let h = u32::from_be_bytes([v[4], v[5], v[6], v[7]]) as usize;
            if w == 0 || h == 0 || v.len() < 8 + w * h * 4 {
                return Ok(None);
            }
            v.truncate(8 + w * h * 4);
            v.drain(..8);
            Ok(Some((w, h, v)))
        })
        .flatten()
    }

    pub fn bt_connect(mac: &str) -> i32 {
        with_env(|env, act| {
            let m = env.new_string(mac)?;
            env.call_method(act, "btConnect", "(Ljava/lang/String;)I", &[JValue::Object(&m)])?.i()
        })
        .unwrap_or(-1)
    }

    pub fn lock(key: &str, on: bool) {
        with_env(|env, act| {
            let k = env.new_string(key)?;
            env.call_method(act, "transferLock", "(Ljava/lang/String;Z)V", &[JValue::Object(&k), JValue::Bool(on as u8)]).map(|_| ())
        });
    }

    #[no_mangle]
    pub extern "system" fn Java_com_miau_files_MiauActivity_nativeWake(_env: JNIEnv, _this: JObject) {
        super::wake();
    }
}

#[cfg(target_os = "android")]
use jni::objects::JValue;

#[cfg(target_os = "android")]
pub use imp::set_app;

/// Márgenes de las barras del sistema (arriba, abajo, izquierda, derecha) en píxeles.
pub fn insets_px() -> [f32; 4] {
    #[cfg(target_os = "android")]
    {
        let s = imp::call_str("insets", "()Ljava/lang/String;", &[]).unwrap_or_default();
        let v: Vec<f32> = s.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if v.len() == 4 {
            return [v[0], v[1], v[2], v[3]];
        }
        [0.0; 4]
    }
    #[cfg(not(target_os = "android"))]
    {
        [0.0; 4]
    }
}

/// Miniatura (ancho, alto, RGBA premultiplicado). kind: 0 imagen, 1 video, 2 APK, 3 PDF.
pub fn thumbnail(path: &std::path::Path, kind: i32, size: i32) -> Option<(usize, usize, Vec<u8>)> {
    #[cfg(target_os = "android")]
    {
        imp::thumbnail(&path.to_string_lossy(), kind, size)
    }
    #[cfg(not(target_os = "android"))]
    {
        // En escritorio sólo imágenes (para probar la interfaz).
        if kind != 0 {
            return None;
        }
        let img = image::open(path).ok()?.thumbnail(size as u32, size as u32).to_rgba8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        Some((w, h, img.into_raw()))
    }
}

/// Vibración corta (al mantener presionado).
pub fn haptic() {
    #[cfg(target_os = "android")]
    imp::call_void("haptic", "(I)V", &[JValue::Int(0)]);
}

/// "Clic" corto de tecla (al abrir una carpeta).
pub fn haptic_tap() {
    #[cfg(target_os = "android")]
    imp::call_void("haptic", "(I)V", &[JValue::Int(1)]);
}

/// ¿El sistema está en modo oscuro?
pub fn system_dark() -> bool {
    #[cfg(target_os = "android")]
    {
        imp::call_bool("isNightMode", "()Z", &[])
    }
    #[cfg(not(target_os = "android"))]
    {
        std::env::var("MIAU_SYSTEM_LIGHT").is_err()
    }
}

/// Tipo de unidad para el icono de la pantalla de inicio.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RootKind {
    Internal,
    Sd,
    Usb,
    System,
}

static ROOT_KINDS: Mutex<Vec<(PathBuf, RootKind)>> = Mutex::new(Vec::new());

pub fn root_kind(p: &std::path::Path) -> RootKind {
    ROOT_KINDS.lock().iter().find(|(r, _)| r == p).map(|x| x.1).unwrap_or(if p == std::path::Path::new("/") { RootKind::System } else { RootKind::Internal })
}

pub const IS_ANDROID: bool = cfg!(target_os = "android");

#[cfg(not(target_os = "android"))]
static DESK_PROMPT: Mutex<Option<PromptReq>> = Mutex::new(None);
static PROMPT_RESULTS: Mutex<Vec<PromptResult>> = Mutex::new(Vec::new());
#[cfg(not(target_os = "android"))]
static DESK_INCOMING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// Unidades de almacenamiento: (etiqueta, ruta).
pub fn storage_roots() -> Vec<(String, PathBuf)> {
    #[cfg(target_os = "android")]
    {
        let s = imp::call_str("storageRoots", "()Ljava/lang/String;", &[]).unwrap_or_default();
        let mut kinds = Vec::new();
        let mut v: Vec<(String, PathBuf)> = Vec::new();
        for l in s.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 3 {
                continue;
            }
            let k = match f[0] {
                "usb" => RootKind::Usb,
                "sd" => RootKind::Sd,
                _ => RootKind::Internal,
            };
            kinds.push((PathBuf::from(f[2]), k));
            v.push((f[1].to_string(), PathBuf::from(f[2])));
        }
        if v.is_empty() {
            v.push(("Almacenamiento interno".into(), PathBuf::from("/storage/emulated/0")));
        }
        *ROOT_KINDS.lock() = kinds;
        v.push(("Sistema (raíz)".into(), PathBuf::from("/")));
        v
    }
    #[cfg(not(target_os = "android"))]
    {
        let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/"));
        let mut v = vec![("Almacenamiento interno".into(), home.clone())];
        let mut kinds = vec![(home, RootKind::Internal)];
        // MIAU_EXTRA_DRIVES="sd:Tarjeta SD:/ruta;usb:USB Kingston:/ruta" para probar en escritorio
        for d in std::env::var("MIAU_EXTRA_DRIVES").unwrap_or_default().split(';').filter(|x| !x.is_empty()) {
            let f: Vec<&str> = d.splitn(3, ':').collect();
            if f.len() == 3 {
                kinds.push((PathBuf::from(f[2]), if f[0] == "usb" { RootKind::Usb } else { RootKind::Sd }));
                v.push((f[1].to_string(), PathBuf::from(f[2])));
            }
        }
        *ROOT_KINDS.lock() = kinds;
        v.push(("Sistema (raíz)".into(), PathBuf::from("/")));
        v
    }
}

pub fn has_all_files_access() -> bool {
    #[cfg(target_os = "android")]
    {
        imp::call_bool("hasAllFiles", "()Z", &[])
    }
    #[cfg(not(target_os = "android"))]
    {
        true
    }
}

pub fn request_all_files_access() {
    #[cfg(target_os = "android")]
    imp::call_void("requestAllFiles", "()V", &[]);
}

pub fn open_file(path: &std::path::Path, chooser: bool) {
    let ext = crate::util::ext_of(&crate::util::file_name(path));
    let mime = crate::util::mime_of_ext(&ext);
    #[cfg(target_os = "android")]
    imp::open_file(&path.to_string_lossy(), mime, chooser);
    #[cfg(not(target_os = "android"))]
    {
        let _ = (mime, chooser);
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

pub fn share_files(paths: &[PathBuf]) {
    let s = paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n");
    #[cfg(target_os = "android")]
    imp::s1("shareFiles", &s);
    #[cfg(not(target_os = "android"))]
    log::info!("compartir: {s}");
}

pub fn prompt_text(req: PromptReq) {
    #[cfg(target_os = "android")]
    imp::prompt(&req);
    #[cfg(not(target_os = "android"))]
    {
        *DESK_PROMPT.lock() = Some(req);
    }
}

/// Escritorio: diálogo pendiente que la UI debe dibujar.
#[cfg(not(target_os = "android"))]
pub fn desk_prompt() -> Option<PromptReq> {
    DESK_PROMPT.lock().clone()
}

#[cfg(not(target_os = "android"))]
pub fn desk_prompt_answer(id: u32, text: Option<String>) {
    *DESK_PROMPT.lock() = None;
    PROMPT_RESULTS.lock().push((id, text));
}

pub fn take_prompt_results() -> Vec<PromptResult> {
    #[cfg(target_os = "android")]
    {
        while let Some(s) = imp::call_str("takePrompt", "()Ljava/lang/String;", &[]) {
            let mut it = s.splitn(3, '\n');
            let id: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let ok = it.next() == Some("1");
            let text = it.next().unwrap_or("").to_string();
            PROMPT_RESULTS.lock().push((id, if ok { Some(text) } else { None }));
        }
    }
    std::mem::take(&mut *PROMPT_RESULTS.lock())
}

/// Archivos que otra app compartió con MiauFiles (ya copiados a una carpeta temporal).
pub fn take_incoming() -> Vec<PathBuf> {
    #[cfg(target_os = "android")]
    {
        imp::call_str("takeIncoming", "()Ljava/lang/String;", &[])
            .map(|s| s.lines().filter(|l| !l.is_empty()).map(PathBuf::from).collect())
            .unwrap_or_default()
    }
    #[cfg(not(target_os = "android"))]
    {
        std::mem::take(&mut *DESK_INCOMING.lock())
    }
}

/// Escritorio: simula "compartir hacia la app" (para el banco de pruebas).
#[cfg(not(target_os = "android"))]
pub fn desk_push_incoming(p: Vec<PathBuf>) {
    DESK_INCOMING.lock().extend(p);
}

pub fn incoming_busy() -> bool {
    #[cfg(target_os = "android")]
    {
        imp::call_bool("incomingBusy", "()Z", &[])
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

pub fn copy_text(s: &str) {
    #[cfg(target_os = "android")]
    imp::s1("copyText", s);
    #[cfg(not(target_os = "android"))]
    if let Some(c) = CTX.get() {
        c.copy_text(s.to_string());
    }
}

pub fn share_text(s: &str) {
    #[cfg(target_os = "android")]
    imp::s1("shareText", s);
    #[cfg(not(target_os = "android"))]
    copy_text(s);
}

pub fn move_to_back() {
    #[cfg(target_os = "android")]
    imp::call_void("moveToBack", "()V", &[]);
}

pub fn device_name() -> String {
    #[cfg(target_os = "android")]
    {
        imp::call_str("deviceName", "()Ljava/lang/String;", &[]).unwrap_or_else(|| "Android".into())
    }
    #[cfg(not(target_os = "android"))]
    {
        std::fs::read_to_string("/etc/hostname")
            .map(|s| s.trim().to_string())
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "PC".into())
    }
}

pub fn data_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        imp::call_str("filesDir", "()Ljava/lang/String;", &[])
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/data/local/tmp/miaufiles"))
    }
    #[cfg(not(target_os = "android"))]
    {
        let base = std::env::var("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".config"));
        base.join("miaufiles")
    }
}

pub fn wifi_multicast(on: bool) {
    #[cfg(target_os = "android")]
    imp::call_void("wifiMulticast", "(Z)V", &[JValue::Bool(on as u8)]);
    #[cfg(not(target_os = "android"))]
    let _ = on;
}

/// Mantiene CPU, Wi‑Fi y pantalla despiertos mientras haya alguna transferencia (`key` la identifica).
pub fn transfer_lock(key: &str, on: bool) {
    #[cfg(target_os = "android")]
    imp::lock(key, on);
    #[cfg(not(target_os = "android"))]
    let _ = (key, on);
}

/// Color de las barras del sistema (estado y navegación) según el tema.
pub fn set_bars(c: egui::Color32, light_bg: bool) {
    #[cfg(target_os = "android")]
    {
        let argb = (0xFFu32 << 24) | ((c.r() as u32) << 16) | ((c.g() as u32) << 8) | c.b() as u32;
        imp::call_void("setBars", "(IZ)V", &[JValue::Int(argb as i32), JValue::Bool(light_bg as u8)]);
    }
    #[cfg(not(target_os = "android"))]
    let _ = (c, light_bg);
}

// ------------------------------------------------------------------ Bluetooth

pub fn bt_available() -> bool {
    IS_ANDROID
}

pub fn bt_enabled() -> bool {
    #[cfg(target_os = "android")]
    {
        imp::call_bool("btEnabled", "()Z", &[])
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

/// Pide permisos de Bluetooth y que se encienda.
pub fn bt_prepare() {
    #[cfg(target_os = "android")]
    imp::call_void("btPrepare", "()V", &[]);
}

pub fn bt_open_settings() {
    #[cfg(target_os = "android")]
    imp::call_void("btOpenSettings", "()V", &[]);
}

pub fn bt_paired() -> Vec<(String, String)> {
    #[cfg(target_os = "android")]
    {
        imp::call_str("btPaired", "()Ljava/lang/String;", &[])
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('\t'))
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }
    #[cfg(not(target_os = "android"))]
    {
        Vec::new()
    }
}

pub fn bt_start_server(local_port: u16) -> Result<()> {
    #[cfg(target_os = "android")]
    {
        if imp::call_bool("btStartServer", "(I)Z", &[JValue::Int(local_port as i32)]) {
            Ok(())
        } else {
            anyhow::bail!(bt_last_error().unwrap_or_else(|| "No se pudo activar Bluetooth".into()))
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = local_port;
        anyhow::bail!("Bluetooth sólo está disponible en Android")
    }
}

pub fn bt_stop_server() {
    #[cfg(target_os = "android")]
    imp::call_void("btStopServer", "()V", &[]);
}

/// Conecta por RFCOMM y devuelve un puerto TCP local que Java puentea hacia el Bluetooth.
pub fn bt_connect(mac: &str) -> Result<u16> {
    #[cfg(target_os = "android")]
    {
        let p = imp::bt_connect(mac);
        if p > 0 {
            Ok(p as u16)
        } else {
            anyhow::bail!(bt_last_error().unwrap_or_else(|| "No se pudo conectar por Bluetooth".into()))
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = mac;
        anyhow::bail!("Bluetooth sólo está disponible en Android")
    }
}

pub fn bt_last_error() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        imp::call_str("btLastError", "()Ljava/lang/String;", &[]).filter(|s| !s.is_empty())
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}
