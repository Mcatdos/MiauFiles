//! Extrae los RAR de prueba de `rarfile` (ruta en RAR_DIR).
use std::time::Duration;
use miaufiles::jobs::{JobState, Jobs};

#[test]
fn rar_samples() {
    let Ok(dir) = std::env::var("RAR_DIR") else { return };
    let out = std::env::temp_dir().join("miaurar");
    let _ = std::fs::remove_dir_all(&out);
    let jobs = Jobs::default();
    let mut ok = 0;
    for name in ["rar3-subdirs.rar", "rar5-solid-qo.rar", "rar5-blake.rar", "rar3-comment-psw.rar", "rar5-psw.rar", "rar5-evil-symlink-traversal.rar", "seektest.rar"] {
        let a = std::path::Path::new(&dir).join(name);
        if !a.exists() { continue; }
        let pw = if name.contains("psw") { Some("password") } else { None };
        let list = miaufiles::archive::list(&a, pw);
        let o = out.join(name);
        let (a2, o2) = (a.clone(), o.clone());
        let j = jobs.spawn("x", move |j| miaufiles::archive::extract(&a2, &o2, pw, j));
        while j.is_running() { std::thread::sleep(Duration::from_millis(5)); }
        let st = j.state.lock().clone();
        let n = walkdir::WalkDir::new(&o).into_iter().flatten().filter(|e| e.file_type().is_file()).count();
        println!("{name}: lista={:?} estado={st:?} archivos={n}", list.as_ref().map(|l| l.len()).map_err(|e| e.to_string()));
        if matches!(st, JobState::Done(_)) { ok += 1; }
    }
    // Nada debe haberse escrito fuera de la carpeta de salida.
    assert!(!std::env::temp_dir().join("evil").exists());
    assert!(ok >= 5, "ok={ok}");
}
