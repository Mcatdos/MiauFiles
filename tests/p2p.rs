//! P2P por internet (necesita salida a internet; se omite si no hay red).
use std::time::{Duration, Instant};
use miaufiles::jobs::{JobState, Jobs};

#[test]
fn p2p_send() {
    if std::env::var("P2P_TEST").is_err() { return }
    let root = std::env::temp_dir().join("miaup2p");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let f = root.join("grande.bin");
    std::fs::write(&f, vec![42u8; 32 << 20]).unwrap();
    let jobs = Jobs::default();
    let rx = miaufiles::transfer::Transfer::new(jobs.clone(), root.join("d1"), root.join("rec"));
    let code = rx.start_p2p_receiving().unwrap();
    println!("código: {code}");
    let t = Instant::now();
    while !rx.p2p_online() && t.elapsed() < Duration::from_secs(25) { std::thread::sleep(Duration::from_millis(100)); }
    println!("receptor en línea: {} ({:.1}s)", rx.p2p_online(), t.elapsed().as_secs_f32());
    let tx = miaufiles::transfer::Transfer::new(jobs.clone(), root.join("d2"), root.join("rec2"));
    let t0 = Instant::now();
    let job = tx.send_p2p(&code, vec![f.clone()]).unwrap();
    while job.is_running() && t0.elapsed() < Duration::from_secs(90) { std::thread::sleep(Duration::from_millis(50)); }
    let dt = t0.elapsed().as_secs_f64();
    println!("estado {:?} en {dt:.1}s", job.state.lock());
    std::thread::sleep(Duration::from_millis(500));
    for j in jobs.list() { println!("{} => {:?}", j.title, j.state.lock()); }
    assert!(matches!(*job.state.lock(), JobState::Done(_)));
    assert_eq!(std::fs::metadata(root.join("rec/grande.bin")).unwrap().len(), 32 << 20);
}

/// Mismo protocolo sobre QUIC de iroh, pero con direcciones locales (sin relevos ni DNS).
#[test]
fn quic_local_protocol() {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let root = std::env::temp_dir().join("miauquic");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src/carpeta")).unwrap();
    std::fs::write(root.join("src/carpeta/a.bin"), vec![1u8; 48 << 20]).unwrap();
    std::fs::write(root.join("src/carpeta/b.txt"), b"hola").unwrap();
    let jobs = Jobs::default();
    rt.block_on(async {
        use iroh::{endpoint::presets, Endpoint, RelayMode};
        let alpn = miaufiles::transfer::ALPN;
        let rx = Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).alpns(vec![alpn.to_vec()]).bind().await.unwrap();
        let addr = rx.addr();
        println!("addr: {addr:?}");
        let dest = root.join("rec");
        let jr = jobs.start("rx");
        let jr2 = jr.clone();
        let rx2 = rx.clone();
        let server = tokio::spawn(async move {
            let inc = rx2.accept().await.unwrap();
            let conn = inc.await.unwrap();
            let (send, recv) = conn.accept_bi().await.unwrap();
            let mut s = tokio::io::join(recv, send);
            let h = miaufiles::transfer::proto::read_header(&mut s).await.unwrap();
            let r = miaufiles::transfer::proto::receive_body(&mut s, &h, &dest, &jr2).await;
            let _ = s.writer_mut().finish();
            let _ = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
            r
        });
        let tx = Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled).bind().await.unwrap();
        let t0 = Instant::now();
        let conn = tx.connect(addr, alpn).await.unwrap();
        let (send, recv) = conn.open_bi().await.unwrap();
        let mut s = tokio::io::join(recv, send);
        let plan = miaufiles::transfer::proto::plan(&[root.join("src/carpeta")]);
        let js = jobs.start("tx");
        let r = miaufiles::transfer::proto::send(&mut s, "yo", &plan, &js).await;
        let _ = s.writer_mut().finish();
        conn.close(0u32.into(), b"ok");
        println!("emisor: {r:?} en {:.2}s", t0.elapsed().as_secs_f32());
        let rr = server.await.unwrap();
        println!("receptor: {rr:?}");
        assert!(r.is_ok() && rr.is_ok());
        tx.close().await;
        rx.close().await;
    });
    assert_eq!(std::fs::metadata(root.join("rec/carpeta/a.bin")).unwrap().len(), 48 << 20);
    assert_eq!(std::fs::read(root.join("rec/carpeta/b.txt")).unwrap(), b"hola");
}
