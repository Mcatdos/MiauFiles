# MiauFiles

Explorador de archivos para Android hecho en Rust (egui + glow), al estilo de ES File Explorer.
Toda la lógica está en Rust (`libmiaufiles.so`); la capa Java (`android/java`) sólo hace lo que
Android exige desde Java.

## Funciones

| Función | Dónde | Cómo |
|---|---|---|
| Explorar y ordenar (nombre, tamaño, fecha de creación, modificación, tipo; carpetas primero) | `fsops.rs`, `ui_files.rs` | Listado en segundo plano, orden natural (foto2 < foto10), conteo de elementos por carpeta |
| Pestañas | `app.rs` (`Tab`) | Cada pestaña tiene su ruta e historial; el portapapeles (copiar/cortar) es compartido entre pestañas |
| Copiar, mover, renombrar, eliminar, nueva carpeta/archivo, propiedades, favoritos | `fsops.rs`, `jobs.rs` | Tareas con progreso, velocidad, tiempo restante y cancelación; nombres repetidos → «nombre (1)» |
| Búsqueda global | `search.rs` | Índice en memoria del almacenamiento; «hola», «*.pdf», «.pdf», comodines `*` `?`, extensiones, tipo, carpeta actual. Sin distinguir mayúsculas ni acentos |
| Analizador de espacio | `analyze.rs` | Tamaño por carpeta (navegable), 300 archivos más grandes, reparto por tipo, duplicados reales (tamaño → huella inicio/fin → BLAKE3 completo) |
| Comprimir / descomprimir | `archive.rs` | ZIP (con AES-256), 7z (con AES), TAR, TAR.GZ/XZ/BZ2/ZST, JAR. Extrae además RAR (v3/v5, con contraseña), APK, GZ/XZ/BZ2/ZST sueltos. Ver contenido sin extraer |
| Recibir archivos compartidos desde otras apps | `MiauActivity.handleIntent` | Aparece como «Guardar con MiauFiles»; se guarda en la carpeta actual o la que elijas, o se extrae |
| Transferencia por red local | `transfer/` | TCP con búferes de 4 MB, descubrimiento por difusión UDP (puertos 47800/47801), IP manual |
| Transferencia por internet P2P | `transfer/` (iroh) | QUIC cifrado, perforación de NAT directa y relevo de respaldo; código fijo por teléfono |
| Transferencia por Bluetooth | `MiauActivity` (RFCOMM) | Java puentea RFCOMM ↔ TCP local, así el mismo protocolo de Rust sirve para los tres medios |

RAR sólo se extrae: el formato es propietario y no se permite crearlo fuera de WinRAR.

## Compilar el APK

```
rustup target add aarch64-linux-android
./scripts/build_apk.sh
```

Variables: `ANDROID_NDK_HOME` (NDK r27+), `ANDROID_BUILD_TOOLS` (build-tools 35: aapt2, d8, zipalign,
apksigner), `ANDROID_JAR` (platform android-35). El APK queda en `target/dist/`. La llave
`android/miaufiles.keystore` firma todas las versiones (no la borres o tendrás que desinstalar para
actualizar).

## Versión de escritorio (Linux / CachyOS)

```
cargo run --release --example desk --features desk
```

Sirve para probar y también como emisor/receptor desde la PC (red local o internet).
Banco de pruebas con guion: `MIAU_SCRIPT="cd:/ruta;sort;shot:nombre;quit" MIAU_OUT=/tmp/capturas`
(ver `src/desk_script.rs`).

## Pruebas

```
cargo test --features desk                     # núcleo, compresión, búsqueda, duplicados, LAN, QUIC local
RAR_DIR=/ruta/a/rars cargo test --features desk --test rar
P2P_TEST=1 cargo test --features desk --test p2p   # necesita internet real (relevos de n0)
```

## Protocolo de transferencia

```
emisor   → "MIAU" + u32 + JSON {from, items:[{path,size,dir,mtime}]}
receptor → 1 (acepta)
emisor   → bytes de cada archivo en orden
receptor → 1 (todo guardado)
```

## Pendiente / ideas

- Miniaturas de imágenes y videos en la lista.
- Notificación persistente para transferencias largas con la app en segundo plano.
- Papelera de reciclaje.
