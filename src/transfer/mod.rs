//! Transferencias inalámbricas: red local (TCP + descubrimiento UDP), internet P2P (iroh/QUIC
//! con perforación NAT y relevo de respaldo) y Bluetooth (RFCOMM puenteado a TCP local en Java).

pub mod proto;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::task::JoinHandle;

use crate::jobs::{Job, Jobs};
use crate::platform;

pub const LAN_PORT: u16 = 47800;
pub const BEACON_PORT: u16 = 47801;
pub const ALPN: &[u8] = b"miaufiles/transfer/1";

#[derive(Clone, Debug)]
pub struct Peer {
    pub name: String,
    pub addr: SocketAddr,
    pub last: Instant,
}

/// Dispositivo al que ya se le envió por internet (historial P2P).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct P2pPeer {
    pub name: String,
    pub code: String,
    /// segundos UNIX del último envío
    pub last: i64,
    #[serde(default)]
    pub sends: u32,
}

struct LanServer {
    port: u16,
    tasks: Vec<JoinHandle<()>>,
}

struct P2pServer {
    endpoint: iroh::Endpoint,
    task: JoinHandle<()>,
    /// Espera a estar en línea; si no se cancela, retiene la conexión después de apagar.
    waiter: JoinHandle<()>,
}

pub struct Transfer {
    rt: tokio::runtime::Runtime,
    jobs: Jobs,
    pub device_name: String,
    pub recv_dir: Arc<Mutex<PathBuf>>,
    data_dir: PathBuf,
    lan: Mutex<Option<LanServer>>,
    p2p: Mutex<Option<P2pServer>>,
    p2p_online: Arc<Mutex<bool>>,
    bt_listening: Mutex<bool>,
    pub peers: Arc<Mutex<Vec<Peer>>>,
    discovery: Mutex<Option<JoinHandle<()>>>,
    pub log: Arc<Mutex<Vec<String>>>,
    pub p2p_peers: Arc<Mutex<Vec<P2pPeer>>>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Beacon {
    app: String,
    name: String,
    port: u16,
}

/// Corre `f` hasta que termine o se cancele la tarea (aunque el otro equipo no conteste).
async fn or_cancel<T>(j: &Job, f: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::select! {
        r = f => r,
        _ = j.wait_cancelled() => Err(crate::jobs::Cancelled.into()),
    }
}

fn tune(s: &TcpStream) {
    let r = socket2::SockRef::from(s);
    let _ = r.set_send_buffer_size(4 << 20);
    let _ = r.set_recv_buffer_size(4 << 20);
    let _ = r.set_keepalive(true);
}

/// Direcciones IPv4 locales (Wi‑Fi, punto de acceso…) y su dirección de difusión.
pub fn local_ipv4() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    let mut out = Vec::new();
    unsafe {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut ifap) != 0 {
            return out;
        }
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = &*cur;
            cur = ifa.ifa_next;
            if ifa.ifa_addr.is_null() || ifa.ifa_netmask.is_null() {
                continue;
            }
            if (*ifa.ifa_addr).sa_family as i32 != libc::AF_INET {
                continue;
            }
            if ifa.ifa_flags & libc::IFF_LOOPBACK as u32 != 0 || ifa.ifa_flags & libc::IFF_UP as u32 == 0 {
                continue;
            }
            let a = &*(ifa.ifa_addr as *const libc::sockaddr_in);
            let m = &*(ifa.ifa_netmask as *const libc::sockaddr_in);
            let ip = Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr));
            let mask = u32::from_be(m.sin_addr.s_addr);
            let bc = Ipv4Addr::from(u32::from(ip) | !mask);
            // Los datos móviles (rmnet/ccmni) no sirven para la red local.
            let name = std::ffi::CStr::from_ptr(ifa.ifa_name).to_string_lossy();
            if name.starts_with("rmnet") || name.starts_with("ccmni") || name.starts_with("dummy") {
                continue;
            }
            out.push((ip, bc));
        }
        libc::freeifaddrs(ifap);
    }
    out
}

/// Código para recibir por internet: la clave pública del dispositivo en base32, en grupos.
pub fn encode_code(id: &iroh::EndpointId) -> String {
    let s = data_encoding::BASE32_NOPAD.encode(id.as_bytes()).to_lowercase();
    s.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("-")
}

pub fn decode_code(code: &str) -> Result<iroh::EndpointId> {
    let clean: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase();
    let bytes = data_encoding::BASE32_NOPAD
        .decode(clean.as_bytes())
        .map_err(|_| anyhow!("Código inválido"))?;
    let arr: [u8; 32] = bytes.try_into().map_err(|_| anyhow!("Código incompleto (deben ser 52 letras/números)"))?;
    iroh::EndpointId::from_bytes(&arr).map_err(|_| anyhow!("Código inválido"))
}

fn push_log(log: &Mutex<Vec<String>>, s: String) {
    let mut l = log.lock();
    l.push(s);
    if l.len() > 30 {
        l.remove(0);
    }
}

impl Transfer {
    pub fn new(jobs: Jobs, data_dir: PathBuf, recv_dir: PathBuf) -> Transfer {
        let _ = proto::MY_NAME.set(platform::device_name());
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(3)
            .thread_name("miau-net")
            .enable_all()
            .build()
            .expect("runtime");
        Transfer {
            rt,
            jobs,
            device_name: platform::device_name(),
            recv_dir: Arc::new(Mutex::new(recv_dir)),
            data_dir: data_dir.clone(),
            lan: Mutex::new(None),
            p2p: Mutex::new(None),
            p2p_online: Arc::new(Mutex::new(false)),
            bt_listening: Mutex::new(false),
            peers: Default::default(),
            discovery: Mutex::new(None),
            log: Default::default(),
            p2p_peers: Arc::new(Mutex::new(load_peers(&data_dir))),
        }
    }

    fn note(&self, s: impl Into<String>) {
        push_log(&self.log, s.into());
        self.jobs.repaint();
    }

    // ------------------------------------------------------------- recibir

    pub fn lan_port(&self) -> Option<u16> {
        self.lan.lock().as_ref().map(|s| s.port)
    }

    pub fn receiving(&self) -> bool {
        self.lan.lock().is_some()
    }

    /// Empieza a recibir por red local (y anuncia el dispositivo por difusión UDP).
    pub fn start_receiving(&self) -> Result<u16> {
        if let Some(p) = self.lan_port() {
            return Ok(p);
        }
        let listener = self.rt.block_on(async {
            match TcpListener::bind((Ipv4Addr::UNSPECIFIED, LAN_PORT)).await {
                Ok(l) => Ok(l),
                Err(_) => TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).await,
            }
        })?;
        let port = listener.local_addr()?.port();
        platform::transfer_lock("recv", true);
        let jobs = self.jobs.clone();
        let dir = self.recv_dir.clone();
        let log = self.log.clone();
        let accept = self.rt.spawn(async move {
            loop {
                let Ok((mut s, addr)) = listener.accept().await else {
                    // Un error que se repite (p. ej. sin descriptores) giraría sin descanso.
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    continue;
                };
                tune(&s);
                let jobs = jobs.clone();
                let dest = dir.lock().clone();
                let log = log.clone();
                tokio::spawn(async move {
                    // Con límite: una conexión que no manda nada se quedaba abierta para siempre.
                    let first = tokio::time::timeout(Duration::from_secs(60), proto::read_first(&mut s)).await;
                    match first.unwrap_or_else(|_| Err(anyhow!("no envió nada"))) {
                        Ok(proto::First::Ping) => {
                            let _ = proto::answer_ping(&mut s).await;
                        }
                        Ok(proto::First::Header(h)) => {
                            let via = if addr.ip().is_loopback() { "Bluetooth" } else { "red local" };
                            let job = jobs.start(format!("Recibiendo de {} ({via})", h.from));
                            let r = proto::receive_body(&mut s, &h, &dest, &job).await;
                            jobs.finish(&job, r);
                        }
                        Err(e) => push_log(&log, format!("Conexión ignorada de {addr}: {e}")),
                    }
                });
            }
        });
        let name = self.device_name.clone();
        let beacon = self.rt.spawn(async move {
            let sock = match UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await {
                Ok(s) => s,
                Err(_) => return,
            };
            let _ = sock.set_broadcast(true);
            let msg = serde_json::to_vec(&Beacon { app: "miaufiles".into(), name, port }).unwrap();
            loop {
                let mut targets: Vec<Ipv4Addr> = local_ipv4().into_iter().map(|(_, b)| b).collect();
                targets.push(Ipv4Addr::BROADCAST);
                targets.dedup();
                for t in targets {
                    let _ = sock.send_to(&msg, (t, BEACON_PORT)).await;
                }
                tokio::time::sleep(Duration::from_millis(1000)).await;
            }
        });
        *self.lan.lock() = Some(LanServer { port, tasks: vec![accept, beacon] });
        self.note(format!("Recibiendo en el puerto {port}"));
        Ok(port)
    }

    pub fn stop_receiving(&self) {
        self.stop_lan();
        self.stop_bt();
        self.stop_p2p();
    }

    /// Deja de recibir por Bluetooth.
    pub fn stop_bt(&self) {
        let mut on = self.bt_listening.lock();
        if *on {
            platform::bt_stop_server();
            *on = false;
        }
    }

    /// Deja de recibir por red local (y de anunciarse).
    pub fn stop_lan(&self) {
        if let Some(s) = self.lan.lock().take() {
            for t in s.tasks {
                t.abort();
            }
        }
        platform::transfer_lock("recv", false);
    }

    /// Deja de recibir por internet.
    pub fn stop_p2p(&self) {
        if let Some(p) = self.p2p.lock().take() {
            p.task.abort();
            p.waiter.abort();
            let ep = p.endpoint;
            self.rt.spawn(async move { ep.close().await });
        }
        *self.p2p_online.lock() = false;
        platform::transfer_lock("p2p", false);
    }

    pub fn runtime(&self) -> &tokio::runtime::Runtime {
        &self.rt
    }

    pub fn bt_listening(&self) -> bool {
        *self.bt_listening.lock()
    }

    /// Recibir por Bluetooth: Java acepta RFCOMM y lo conecta a nuestro puerto TCP local.
    pub fn start_bt_receiving(&self) -> Result<()> {
        let port = self.start_receiving()?;
        platform::bt_start_server(port)?;
        *self.bt_listening.lock() = true;
        Ok(())
    }

    fn secret_key(&self) -> iroh::SecretKey {
        let p = self.data_dir.join("p2p.key");
        if let Ok(b) = std::fs::read(&p) {
            if let Ok(arr) = <[u8; 32]>::try_from(b.as_slice()) {
                return iroh::SecretKey::from_bytes(&arr);
            }
        }
        let k = iroh::SecretKey::generate();
        let _ = std::fs::create_dir_all(&self.data_dir);
        let _ = std::fs::write(&p, k.to_bytes());
        k
    }

    pub fn p2p_code(&self) -> Option<String> {
        self.p2p.lock().as_ref().map(|s| encode_code(&s.endpoint.id()))
    }

    pub fn p2p_online(&self) -> bool {
        *self.p2p_online.lock()
    }

    /// Recibir por internet: el código es fijo para este teléfono (se guarda la clave).
    pub fn start_p2p_receiving(&self) -> Result<String> {
        if let Some(c) = self.p2p_code() {
            return Ok(c);
        }
        let sk = self.secret_key();
        let ep = self.rt.block_on(async {
            iroh::Endpoint::builder(iroh::endpoint::presets::N0)
                .secret_key(sk)
                .alpns(vec![ALPN.to_vec()])
                .bind()
                .await
        })
        .map_err(|e| anyhow!("No se pudo iniciar P2P: {e}"))?;
        let code = encode_code(&ep.id());
        let jobs = self.jobs.clone();
        let dir = self.recv_dir.clone();
        let online = self.p2p_online.clone();
        let e2 = ep.clone();
        let (e3, jobs3) = (ep.clone(), self.jobs.clone());
        let waiter = self.rt.spawn(async move {
            e3.online().await;
            *online.lock() = true;
            jobs3.repaint();
        });
        let task = self.rt.spawn(async move {
            while let Some(incoming) = e2.accept().await {
                let jobs = jobs.clone();
                let dest = dir.lock().clone();
                tokio::spawn(async move {
                    let Ok(conn) = incoming.await else { return };
                    let Ok((send, recv)) = conn.accept_bi().await else { return };
                    let mut s = tokio::io::join(recv, send);
                    if let Ok(h) = proto::read_header(&mut s).await {
                        let job = jobs.start(format!("Recibiendo de {} (internet)", h.from));
                        let r = proto::receive_body(&mut s, &h, &dest, &job).await;
                        let _ = s.writer_mut().finish();
                        // Espera a que el emisor cierre para no cortar el último byte.
                        let _ = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
                        jobs.finish(&job, r);
                    }
                });
            }
        });
        *self.p2p.lock() = Some(P2pServer { endpoint: ep, task, waiter });
        platform::transfer_lock("p2p", true);
        self.note("Recibiendo por internet");
        Ok(code)
    }

    // ------------------------------------------------------------- descubrir

    pub fn discovering(&self) -> bool {
        self.discovery.lock().is_some()
    }

    pub fn start_discovery(&self) {
        if self.discovering() {
            return;
        }
        self.scan_lan();
        platform::wifi_multicast(true);
        let peers = self.peers.clone();
        let jobs = self.jobs.clone();
        let my_name = self.device_name.clone();
        let my_port = self.lan_port();
        let h = self.rt.spawn(async move {
            let sock = (|| -> std::io::Result<std::net::UdpSocket> {
                let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, None)?;
                s.set_reuse_address(true)?;
                #[cfg(unix)]
                let _ = s.set_reuse_port(true);
                s.set_broadcast(true)?;
                s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, BEACON_PORT)).into())?;
                s.set_nonblocking(true)?;
                Ok(s.into())
            })();
            let Ok(sock) = sock.and_then(UdpSocket::from_std) else { return };
            let mut buf = [0u8; 2048];
            let mine: Vec<IpAddr> = local_ipv4().into_iter().map(|(ip, _)| IpAddr::V4(ip)).collect();
            loop {
                let r = tokio::time::timeout(Duration::from_secs(1), sock.recv_from(&mut buf)).await;
                {
                    let mut p = peers.lock();
                    let before = p.len();
                    p.retain(|x| x.last.elapsed() < Duration::from_secs(40));
                    if p.len() != before {
                        jobs.repaint();
                    }
                }
                let Ok(Ok((n, from))) = r else { continue };
                let Ok(b) = serde_json::from_slice::<Beacon>(&buf[..n]) else { continue };
                if b.app != "miaufiles" {
                    continue;
                }
                if mine.contains(&from.ip()) && Some(b.port) == my_port && b.name == my_name {
                    continue;
                }
                let addr = SocketAddr::new(from.ip(), b.port);
                let mut p = peers.lock();
                if let Some(x) = p.iter_mut().find(|x| x.addr == addr) {
                    x.last = Instant::now();
                    x.name = b.name;
                } else {
                    p.push(Peer { name: b.name, addr, last: Instant::now() });
                    jobs.repaint();
                }
            }
        });
        *self.discovery.lock() = Some(h);
    }

    pub fn stop_discovery(&self) {
        if let Some(h) = self.discovery.lock().take() {
            h.abort();
        }
        self.peers.lock().clear();
        platform::wifi_multicast(false);
    }

    // ------------------------------------------------------------- enviar

    fn total_label(paths: &[PathBuf]) -> String {
        if paths.len() == 1 {
            crate::util::file_name(&paths[0])
        } else {
            format!("{} elementos", paths.len())
        }
    }

    pub fn send_lan(&self, addr: SocketAddr, to_name: &str, paths: Vec<PathBuf>) -> Arc<Job> {
        let job = self.jobs.start(format!("Enviando {} a {to_name}", Self::total_label(&paths)));
        let j = job.clone();
        let jobs = self.jobs.clone();
        let me = self.device_name.clone();
        let key = format!("send{}", job.id);
        platform::transfer_lock(&key, true);
        self.rt.spawn(async move {
            let r = or_cancel(&j, async {
                j.set_detail("Conectando…");
                let plan = tokio::task::spawn_blocking(move || proto::plan(&paths)).await?;
                let mut s = tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(addr))
                    .await
                    .map_err(|_| anyhow!("{addr} no responde. ¿Está abierto «Recibir» y permitido en el cortafuegos (47800/tcp)?"))?
                    .map_err(|e| anyhow!("No se pudo conectar a {addr} ({e}). Revisa el cortafuegos de la PC (47800/tcp)."))?;
                tune(&s);
                proto::send(&mut s, &me, &plan, &j).await
            })
            .await;
            jobs.finish(&j, r);
            platform::transfer_lock(&key, false);
        });
        job
    }

    pub fn send_bt(&self, mac: String, to_name: &str, paths: Vec<PathBuf>) -> Arc<Job> {
        let job = self.jobs.start(format!("Enviando {} a {to_name} (Bluetooth)", Self::total_label(&paths)));
        let j = job.clone();
        let jobs = self.jobs.clone();
        let me = self.device_name.clone();
        let key = format!("send{}", job.id);
        platform::transfer_lock(&key, true);
        self.rt.spawn(async move {
            let r = or_cancel(&j, async {
                j.set_detail("Conectando por Bluetooth…");
                let port = tokio::task::spawn_blocking(move || platform::bt_connect(&mac)).await??;
                let plan = tokio::task::spawn_blocking(move || proto::plan(&paths)).await?;
                let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await?;
                let r = proto::send(&mut s, &me, &plan, &j).await;
                if r.is_err() {
                    if let Some(e) = platform::bt_last_error() {
                        return Err(anyhow!("Bluetooth: {e}"));
                    }
                }
                r
            })
            .await;
            jobs.finish(&j, r);
            platform::transfer_lock(&key, false);
        });
        job
    }

    pub fn send_p2p(&self, code: &str, paths: Vec<PathBuf>) -> Result<Arc<Job>> {
        let id = decode_code(code)?;
        let code_str = encode_code(&id);
        let peers = self.p2p_peers.clone();
        let data_dir = self.data_dir.clone();
        let job = self.jobs.start(format!("Enviando {} por internet", Self::total_label(&paths)));
        let j = job.clone();
        let jobs = self.jobs.clone();
        let me = self.device_name.clone();
        let key = format!("send{}", job.id);
        platform::transfer_lock(&key, true);
        self.rt.spawn(async move {
            let r = async {
                j.set_detail("Buscando al otro dispositivo…");
                let plan = tokio::task::spawn_blocking(move || proto::plan(&paths)).await?;
                let ep = iroh::Endpoint::bind(iroh::endpoint::presets::N0)
                    .await
                    .map_err(|e| anyhow!("No se pudo iniciar P2P: {e}"))?;
                // La dirección del otro se publica por DNS (pkarr); reintenta mientras aparece.
                let r = or_cancel(&j, async {
                let deadline = std::time::Instant::now() + Duration::from_secs(45);
                let conn = loop {
                    j.check()?;
                    match tokio::time::timeout(Duration::from_secs(20), ep.connect(id, ALPN)).await {
                        Ok(Ok(c)) => break c,
                        Ok(Err(e)) if std::time::Instant::now() < deadline => {
                            j.set_detail(format!("Buscando al otro dispositivo… ({e})"));
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                        Ok(Err(e)) => anyhow::bail!("No se encontró el dispositivo ({e}). ¿Tiene «Recibir por internet» abierto y conexión?"),
                        Err(_) if std::time::Instant::now() < deadline => continue,
                        Err(_) => anyhow::bail!("No se encontró el dispositivo. ¿Tiene «Recibir por internet» abierto?"),
                    }
                };
                j.set_detail("Conectado");
                let (send, recv) = conn.open_bi().await.map_err(|e| anyhow!("{e}"))?;
                let mut s = tokio::io::join(recv, send);
                let r = proto::send_named(&mut s, &me, &plan, &j).await;
                let _ = s.writer_mut().finish();
                conn.close(0u32.into(), b"ok");
                r
                })
                .await;
                // Siempre se cierra: si fallaba o se cancelaba, la conexión quedaba viva.
                let _ = tokio::time::timeout(Duration::from_secs(5), ep.close()).await;
                r.map(|(msg, name)| {
                    remember_peer(&peers, &data_dir, &code_str, name);
                    msg
                })
            }
            .await;
            jobs.finish(&j, r);
            platform::transfer_lock(&key, false);
        });
        Ok(job)
    }
}

fn load_peers(dir: &std::path::Path) -> Vec<P2pPeer> {
    std::fs::read(dir.join("p2p_peers.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_peers(dir: &std::path::Path, v: &[P2pPeer]) {
    if let Ok(b) = serde_json::to_vec_pretty(v) {
        let _ = std::fs::write(dir.join("p2p_peers.json"), b);
    }
}

fn remember_peer(peers: &Arc<Mutex<Vec<P2pPeer>>>, dir: &std::path::Path, code: &str, name: Option<String>) {
    let now = crate::search::now_secs();
    let mut v = peers.lock();
    if let Some(p) = v.iter_mut().find(|p| p.code == code) {
        p.last = now;
        p.sends += 1;
        // si el usuario no lo renombró, se actualiza con el nombre que dice el otro equipo
        if let Some(n) = name {
            if p.name.starts_with("Dispositivo ") {
                p.name = n;
            }
        }
    } else {
        let short = code.split('-').next().unwrap_or("").to_string();
        v.push(P2pPeer { name: name.unwrap_or_else(|| format!("Dispositivo {short}")), code: code.to_string(), last: now, sends: 1 });
    }
    v.sort_by(|a, b| b.last.cmp(&a.last));
    save_peers(dir, &v);
}

impl Transfer {
    pub fn forget_peer(&self, code: &str) {
        let mut v = self.p2p_peers.lock();
        v.retain(|p| p.code != code);
        save_peers(&self.data_dir, &v);
    }

    pub fn rename_peer(&self, code: &str, name: &str) {
        let mut v = self.p2p_peers.lock();
        if let Some(p) = v.iter_mut().find(|p| p.code == code) {
            p.name = name.trim().to_string();
        }
        save_peers(&self.data_dir, &v);
    }

    /// Busca receptores en la red local preguntando directamente a cada equipo (sirve aunque
    /// el router no deje pasar los anuncios por difusión entre Wi‑Fi y cable).
    pub fn scan_lan(&self) {
        let peers = self.peers.clone();
        let jobs = self.jobs.clone();
        let my_port = self.lan_port();
        self.rt.spawn(async move {
            let mine: Vec<Ipv4Addr> = local_ipv4().into_iter().map(|(ip, _)| ip).collect();
            let sem = Arc::new(tokio::sync::Semaphore::new(96));
            let mut tasks = Vec::new();
            for (ip, bc) in local_ipv4() {
                let ipu = u32::from(ip);
                let _ = bc;
                // Red /24 alrededor de nuestra IP (lo común en casa); si la máscara es más chica, también.
                let net = ipu & 0xFFFF_FF00;
                for host in 1..255u32 {
                    let t = Ipv4Addr::from(net | host);
                    if mine.contains(&t) && my_port == Some(LAN_PORT) {
                        continue;
                    }
                    let sem = sem.clone();
                    let peers = peers.clone();
                    let jobs = jobs.clone();
                    tasks.push(tokio::spawn(async move {
                        let _permit = sem.acquire().await;
                        let addr = SocketAddr::from((t, LAN_PORT));
                        let Ok(Ok(mut s)) = tokio::time::timeout(Duration::from_millis(700), TcpStream::connect(addr)).await else { return };
                        use tokio::io::{AsyncReadExt, AsyncWriteExt};
                        if s.write_all(proto::PING).await.is_err() {
                            return;
                        }
                        let r = tokio::time::timeout(Duration::from_millis(1500), async {
                            let n = s.read_u16().await.ok()? as usize;
                            let mut b = vec![0u8; n.min(4096)];
                            s.read_exact(&mut b).await.ok()?;
                            serde_json::from_slice::<serde_json::Value>(&b).ok()
                        })
                        .await;
                        let Ok(Some(v)) = r else { return };
                        if v["app"] != "miaufiles" {
                            return;
                        }
                        let name = v["name"].as_str().unwrap_or("Equipo").to_string();
                        let mut p = peers.lock();
                        if let Some(x) = p.iter_mut().find(|x| x.addr == addr) {
                            x.last = Instant::now();
                        } else {
                            p.push(Peer { name, addr, last: Instant::now() });
                        }
                        jobs.repaint();
                    }));
                }
            }
            for t in tasks {
                let _ = t.await;
            }
        });
    }
}
