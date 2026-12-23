//! MiauFiles Receptor (Linux): recibe archivos del teléfono por red local, internet o Bluetooth.
fn main() -> eframe::Result<()> {
    miaufiles::receptor::run()
}
