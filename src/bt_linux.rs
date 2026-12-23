//! Bluetooth en Linux (receptor de escritorio): registra un perfil RFCOMM en BlueZ con el mismo
//! UUID que usa el teléfono. BlueZ publica el registro SDP y nos entrega cada conexión como un
//! descriptor de archivo, que se usa con el mismo protocolo que la red local.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use zbus::wire::{ObjectPath, OwnedFd, OwnedVariant, Variant};

use crate::jobs::Jobs;
use crate::transfer::proto;

pub const UUID: &str = "6f2b3c9e-4a51-4f1e-9d33-5b8a7c1e2f60";
const PATH: &str = "/org/miaufiles/receptor";

struct Profile {
    jobs: Jobs,
    dir: Arc<Mutex<PathBuf>>,
    notify: Arc<dyn Fn(String) + Send + Sync>,
}

#[zbus::interface(name = "org.bluez.Profile1")]
impl Profile {
    fn release(&self) {}

    fn new_connection(&self, _device: ObjectPath<'_>, fd: OwnedFd, _props: HashMap<String, OwnedVariant>) {
        let fd: std::os::fd::OwnedFd = fd.into();
        let jobs = self.jobs.clone();
        let dest = self.dir.lock().clone();
        let notify = self.notify.clone();
        tokio::spawn(async move {
            let std_s = std::os::unix::net::UnixStream::from(fd);
            if std_s.set_nonblocking(true).is_err() {
                return;
            }
            let Ok(mut s) = tokio::net::UnixStream::from_std(std_s) else { return };
            match proto::read_header(&mut s).await {
                Ok(h) => {
                    let job = jobs.start(format!("Recibiendo de {} (Bluetooth)", h.from));
                    let r = proto::receive_body(&mut s, &h, &dest, &job).await;
                    if let Ok(m) = &r {
                        notify(m.clone());
                    }
                    jobs.finish(&job, r);
                }
                Err(e) => log::warn!("Bluetooth: conexión ignorada: {e}"),
            }
        });
    }

    fn request_disconnection(&self, _device: ObjectPath<'_>) {}
}

/// Mantiene el perfil registrado mientras exista.
pub struct BtServer {
    conn: zbus::Connection,
}

impl BtServer {
    pub async fn start(jobs: Jobs, dir: Arc<Mutex<PathBuf>>, notify: Arc<dyn Fn(String) + Send + Sync>) -> Result<BtServer> {
        let conn = zbus::connection::Builder::system()
            .serve_at(PATH, Profile { jobs, dir, notify })
            .build()
            .await
            .map_err(|e| anyhow!("No se pudo conectar al D-Bus del sistema: {e}"))?;
        let mut opts: HashMap<&str, Variant> = HashMap::new();
        opts.insert("Name", Variant::from("MiauFiles"));
        opts.insert("Role", Variant::from("server"));
        opts.insert("RequireAuthentication", Variant::from(false));
        opts.insert("RequireAuthorization", Variant::from(false));
        opts.insert("AutoConnect", Variant::from(false));
        let path = ObjectPath::try_from(PATH).map_err(|e| anyhow!("{e}"))?;
        conn.call_method(Some("org.bluez"), "/org/bluez", Some("org.bluez.ProfileManager1"), "RegisterProfile", &(path, UUID, opts))
            .await
            .map_err(|e| anyhow!("BlueZ no aceptó el perfil (¿está encendido el Bluetooth?): {e}"))?;
        Ok(BtServer { conn })
    }

    pub async fn stop(self) {
        if let Ok(path) = ObjectPath::try_from(PATH) {
            let _ = self
                .conn
                .call_method(Some("org.bluez"), "/org/bluez", Some("org.bluez.ProfileManager1"), "UnregisterProfile", &(path,))
                .await;
        }
    }

    /// Hace visible la PC por unos minutos para vincular un teléfono nuevo.
    pub async fn make_discoverable(&self) -> Result<()> {
        let adapter = "/org/bluez/hci0";
        for (prop, val) in [("DiscoverableTimeout", Variant::from(180u32)), ("Discoverable", Variant::from(true)), ("Pairable", Variant::from(true))] {
            self.conn
                .call_method(Some("org.bluez"), adapter, Some("org.freedesktop.DBus.Properties"), "Set", &("org.bluez.Adapter1", prop, val))
                .await
                .map_err(|e| anyhow!("{e}"))?;
        }
        Ok(())
    }
}

/// Notificación de escritorio (org.freedesktop.Notifications).
pub async fn desktop_notify(summary: &str, body: &str) {
    let Ok(conn) = zbus::Connection::session().await else { return };
    let hints: HashMap<&str, Variant> = HashMap::new();
    let actions: Vec<&str> = Vec::new();
    let _ = conn
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &("MiauFiles Receptor", 0u32, "folder-download", summary, body, actions, hints, 6000i32),
        )
        .await;
}
