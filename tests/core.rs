//! Pruebas del núcleo: compresión, búsqueda, duplicados, copiar/mover y transferencia LAN.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use miaufiles::archive::{self, Format, Level};
use miaufiles::jobs::{JobState, Jobs};
use miaufiles::search::{self, Index, Query};
use miaufiles::{analyze, fsops};

fn tmp(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("miautest_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn sample(root: &Path) -> PathBuf {
    let d = root.join("Proyecto");
    fs::create_dir_all(d.join("sub/vacía")).unwrap();
    fs::write(d.join("hola mundo.txt"), "hola").unwrap();
    fs::write(d.join("tarea.PDF"), vec![7u8; 300_000]).unwrap();
    fs::write(d.join("sub/Holanda.jpg"), (0..2_000_000u32).map(|i| (i * 31 % 251) as u8).collect::<Vec<_>>()).unwrap();
    fs::write(d.join("sub/copia.jpg"), (0..2_000_000u32).map(|i| (i * 31 % 251) as u8).collect::<Vec<_>>()).unwrap();
    fs::write(d.join("sub/casi.jpg"), (0..2_000_000u32).map(|i| if i == 1_000_000 { 1 } else { (i * 31 % 251) as u8 }).collect::<Vec<_>>()).unwrap();
    fs::write(d.join("ñandú 한글.md"), "unicode").unwrap();
    d
}

fn run<F: FnOnce(&miaufiles::jobs::Job) -> anyhow::Result<String> + Send + 'static>(f: F) -> String {
    let jobs = Jobs::default();
    let j = jobs.spawn("t", f);
    while j.is_running() {
        std::thread::sleep(Duration::from_millis(10));
    }
    let st = j.state.lock().clone();
    match st {
        JobState::Done(m) => m,
        s => panic!("falló: {s:?}"),
    }
}

fn tree(p: &Path) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = walkdir::WalkDir::new(p)
        .min_depth(1)
        .into_iter()
        .flatten()
        .map(|e| {
            (
                e.path().strip_prefix(p).unwrap().to_string_lossy().into_owned(),
                if e.file_type().is_file() { fs::read(e.path()).unwrap().iter().map(|&b| b as u64).sum::<u64>() } else { 0 },
            )
        })
        .collect();
    v.sort();
    v
}

#[test]
fn archives_roundtrip() {
    let root = tmp("arch");
    let src = sample(&root);
    let want = tree(&root);
    for fmt in Format::ALL {
        for pw in [None, Some("secreta")] {
            if pw.is_some() && !fmt.supports_password() {
                continue;
            }
            let dest = root.join(format!("out.{}", fmt.ext()));
            let (s, d) = (src.clone(), dest.clone());
            let msg = run(move |j| archive::compress(&[s], &d, fmt, Level::Fast, pw, j));
            println!("{fmt:?} {pw:?}: {msg}");
            let list = archive::list(&dest, pw).unwrap();
            assert!(list.iter().any(|i| i.name.ends_with("Holanda.jpg")), "{fmt:?} list");
            let out = root.join(format!("x_{}_{}", fmt.ext(), pw.is_some()));
            let (a, o) = (dest.clone(), out.clone());
            run(move |j| archive::extract(&a, &o, pw, j));
            let got = tree(&out);
            // La carpeta vacía puede faltar en algunos formatos; los archivos deben coincidir.
            let files = |v: &Vec<(String, u64)>| v.iter().filter(|x| x.1 > 0).cloned().collect::<Vec<_>>();
            let w: Vec<(String, u64)> = files(&want).into_iter().filter(|(n, _)| n.starts_with("Proyecto")).collect();
            assert_eq!(files(&got), w, "{fmt:?} pw={pw:?}");
            if pw.is_some() {
                let bad = root.join("bad");
                let (a, b) = (dest.clone(), bad.clone());
                let jobs = Jobs::default();
                let j = jobs.spawn("t", move |j| archive::extract(&a, &b, Some("mala"), j));
                while j.is_running() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(matches!(*j.state.lock(), JobState::Failed(_)), "{fmt:?} contraseña mala debe fallar");
            }
            fs::remove_file(&dest).unwrap();
        }
    }
    // gz suelto
    let gz = root.join("hola.txt.gz");
    {
        let mut e = flate2::write::GzEncoder::new(fs::File::create(&gz).unwrap(), flate2::Compression::default());
        std::io::Write::write_all(&mut e, b"contenido gz").unwrap();
        e.finish().unwrap();
    }
    let o = root.join("gzout");
    let g2 = gz.clone();
    let o2 = o.clone();
    run(move |j| archive::extract(&g2, &o2, None, j));
    assert_eq!(fs::read(o.join("hola.txt")).unwrap(), b"contenido gz");
}

#[test]
fn search_and_dups() {
    let root = tmp("search");
    sample(&root);
    let jobs = Jobs::default();
    let j = jobs.start("idx");
    let idx = Arc::new(Index::build(&[root.clone()], &j).unwrap());
    let q = |t: &str, e: &str| {
        let q = Query { text: t.into(), exts: e.into(), ..Default::default() };
        search::run(&idx, &q).0.into_iter().map(|e| e.name).collect::<Vec<_>>()
    };
    let mut r = q("hola", "");
    r.sort();
    assert_eq!(r, vec!["Holanda.jpg", "hola mundo.txt"]);
    assert_eq!(q("*.pdf", ""), vec!["tarea.PDF"]);
    assert_eq!(q(".pdf", ""), vec!["tarea.PDF"]);
    assert_eq!(q("", "pdf, md").len(), 2);
    assert_eq!(q("nandu", ""), vec!["ñandú 한글.md"]);
    assert_eq!(q("한글", ""), vec!["ñandú 한글.md"]);

    let a = analyze::Analysis::compute(idx.clone(), &j).unwrap();
    assert_eq!(a.total_files, 6);
    assert_eq!(a.largest.len(), 6);
    let d = analyze::find_duplicates(&idx, None, 1, &j).unwrap();
    assert_eq!(d.len(), 1, "{d:?}");
    assert_eq!(d[0].paths.len(), 2);
    assert!(d[0].paths.iter().all(|p| !p.ends_with("casi.jpg")));
    let kids = a.children(&root.join("Proyecto"));
    assert_eq!(util_name(&kids[0].0), "sub");
}

fn util_name(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
fn copy_move_delete() {
    let root = tmp("ops");
    let src = sample(&root);
    let dst = root.join("destino");
    fs::create_dir_all(&dst).unwrap();
    let (s, d) = (vec![src.clone()], dst.clone());
    run(move |j| fsops::paste(&s, &d, false, j));
    assert!(dst.join("Proyecto/sub/Holanda.jpg").exists());
    // Copiar otra vez → "Proyecto (1)"
    let (s, d) = (vec![src.clone()], dst.clone());
    run(move |j| fsops::paste(&s, &d, false, j));
    assert!(dst.join("Proyecto (1)/tarea.PDF").exists());
    // Mover un archivo
    let f = src.join("hola mundo.txt");
    let (s, d) = (vec![f.clone()], dst.clone());
    run(move |j| fsops::paste(&s, &d, true, j));
    assert!(!f.exists() && dst.join("hola mundo.txt").exists());
    // Carpeta dentro de sí misma
    let jobs = Jobs::default();
    let (s, d) = (vec![src.clone()], src.join("sub"));
    let j = jobs.spawn("t", move |j| fsops::paste(&s, &d, false, j));
    while j.is_running() {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(*j.state.lock(), JobState::Failed(_)));
    let v = vec![dst.join("Proyecto (1)")];
    run(move |j| fsops::delete(&v, j));
    assert!(!dst.join("Proyecto (1)").exists());
    // Orden por nombre natural, carpetas primero
    let mut e = fsops::list_dir(&src, false).unwrap();
    fsops::sort_entries(&mut e, fsops::Sort::default());
    assert_eq!(e[0].name, "sub");
}

#[test]
fn lan_transfer_loopback() {
    let root = tmp("lan");
    let src = sample(&root);
    let recv = root.join("recibidos");
    let jobs = Jobs::default();
    let t = miaufiles::transfer::Transfer::new(jobs.clone(), root.join("data"), recv.clone());
    let port = t.start_receiving().unwrap();
    let addr: std::net::SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let job = t.send_lan(addr, "yo", vec![src.clone(), root.join("Proyecto/tarea.PDF")]);
    let t0 = std::time::Instant::now();
    while job.is_running() && t0.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("{:?}", job.state.lock());
    assert!(matches!(*job.state.lock(), JobState::Done(_)));
    // espera a que el receptor termine
    std::thread::sleep(Duration::from_millis(300));
    for j in jobs.list() {
        println!("{} => {:?}", j.title, j.state.lock());
    }
    assert_eq!(fs::read(recv.join("Proyecto/sub/Holanda.jpg")).unwrap(), fs::read(src.join("sub/Holanda.jpg")).unwrap());
    assert!(recv.join("Proyecto/sub/vacía").is_dir());
    assert!(recv.join("tarea.PDF").exists());
    // Segunda vez: no pisa, crea "Proyecto (1)"
    let job = t.send_lan(addr, "yo", vec![src.clone()]);
    while job.is_running() {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(300));
    assert!(recv.join("Proyecto (1)/hola mundo.txt").exists());
    t.stop_receiving();
}

#[test]
fn code_roundtrip() {
    let k = iroh::SecretKey::generate();
    let c = miaufiles::transfer::encode_code(&k.public());
    let back = miaufiles::transfer::decode_code(&c.to_uppercase().replace('-', " ")).unwrap();
    assert_eq!(back, k.public());
    assert!(miaufiles::transfer::decode_code("abc").is_err());
}

/// Cancelar a media compresión o extracción debe terminar la tarea (antes, `io::copy` reintentaba
/// para siempre y el hilo se quedaba al 100 % de CPU).
#[test]
fn cancel_stops_archives() {
    let root = tmp("cancel");
    let big = root.join("grande.bin");
    let mut x = 1u64;
    let data: Vec<u8> = (0..40_000_000).map(|_| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x as u8 }).collect();
    fs::write(&big, data).unwrap();
    let wait_cancel = |j: Arc<miaufiles::jobs::Job>, what: &str| {
        let t0 = std::time::Instant::now();
        while j.is_running() && j.done.load(std::sync::atomic::Ordering::Relaxed) == 0 {
            std::thread::yield_now();
        }
        j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        while j.is_running() {
            assert!(t0.elapsed() < Duration::from_secs(20), "{what}: no se detuvo");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*j.state.lock(), JobState::Cancelled, "{what}");
    };
    let jobs = Jobs::default();
    for fmt in [Format::Zip, Format::SevenZ, Format::TarXz] {
        let (b, d) = (big.clone(), root.join(format!("c.{}", fmt.ext())));
        let d2 = d.clone();
        wait_cancel(jobs.spawn("t", move |j| archive::compress(&[b], &d2, fmt, Level::Normal, None, j)), fmt.ext());
        assert!(!d.exists());
    }
    let (b, d) = (big.clone(), root.join("ok.tar.gz"));
    let d2 = d.clone();
    run(move |j| archive::compress(&[b], &d2, Format::TarGz, Level::Fast, None, j));
    let o = root.join("x");
    wait_cancel(jobs.spawn("t", move |j| archive::extract(&d, &o, None, j)), "extraer tar.gz");
    let _ = fs::remove_dir_all(&root);
}

/// Sólo las tareas que cambian archivos obligan a recargar carpetas y rehacer el índice.
#[test]
fn only_file_changes_bump_generation() {
    let root = tmp("gen");
    fs::write(root.join("a.txt"), "a").unwrap();
    let jobs = Jobs::default();
    let gen = || jobs.generation.load(std::sync::atomic::Ordering::Relaxed);
    let done = |j: Arc<miaufiles::jobs::Job>| while j.is_running() { std::thread::sleep(Duration::from_millis(5)) };
    let r = root.clone();
    done(jobs.spawn("idx", move |j| Index::build(&[r], j).map(|_| String::new())));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(gen(), 0);
    let v = vec![root.join("a.txt")];
    done(jobs.spawn("del", move |j| fsops::delete(&v, j)));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(gen(), 1);
}

/// Un envío a un equipo que acepta la conexión pero no contesta se puede cancelar.
#[test]
fn cancel_send_without_answer() {
    let root = tmp("mudo");
    fs::write(root.join("a.txt"), "a").unwrap();
    let srv = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let t = miaufiles::transfer::Transfer::new(Jobs::default(), root.join("data"), root.join("r"));
    let j = t.send_lan(srv.local_addr().unwrap(), "mudo", vec![root.join("a.txt")]);
    let _s = srv.accept().unwrap();
    std::thread::sleep(Duration::from_millis(200));
    j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(*j.state.lock(), JobState::Cancelled);
}
