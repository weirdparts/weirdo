use crate::{Error, projects::Projects};
use anyhow::Context;
use serialport::{SerialPort, SerialPortType};
use std::{
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{State, ipc::Channel};
struct Monitor {
    _lease: std::fs::File,
    port: Box<dyn SerialPort>,
    stop: Arc<AtomicBool>,
    reader: std::thread::JoinHandle<()>,
}
#[derive(Default)]
pub struct Console(Mutex<Option<Monitor>>);
#[tauri::command]
pub async fn ports() -> Result<Vec<(String, String, String, u16, u16)>, Error> {
    Ok(serialport::available_ports()?
        .into_iter()
        // macOS enumerates both dial-in and callout paths for one device.
        .filter(|p| !cfg!(target_os = "macos") || !p.port_name.starts_with("/dev/tty."))
        .filter_map(|p| match p.port_type {
            SerialPortType::UsbPort(info) => Some((
                p.port_name,
                info.product
                    .unwrap_or_else(|| format!("{:04x}:{:04x}", info.vid, info.pid)),
                info.serial_number.unwrap_or_default(),
                info.vid,
                info.pid,
            )),
            _ => None,
        })
        .collect())
}
#[tauri::command]
pub async fn serial_open(
    console: State<'_, Console>,
    projects: State<'_, Projects>,
    id: String,
    path: String,
    baud: u32,
    data: Channel<Vec<u8>>,
) -> Result<(), Error> {
    projects.get(&id, true)?;
    let (_, product, _, _, _) = ports()
        .await?
        .into_iter()
        .find(|(p, _, _, _, _)| p == &path)
        .context("Select an available USB port")?;
    let _lease = crate::device_lock::acquire(match product.to_ascii_lowercase().as_str() {
        "logica" | "aria" => "wch",
        "diretta" | "diretta boot" => "diretta",
        _ => "d121",
    })?;
    let mut active = console.0.lock().unwrap();
    if active.is_some() {
        return Err(anyhow::anyhow!("Close the current monitor first").into());
    }
    let mut port = serialport::new(&path, baud)
        .timeout(Duration::from_millis(100))
        .preserve_dtr_on_open()
        .open()?;
    port.write_data_terminal_ready(true)?;
    let mut input = port.try_clone()?;
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let reader = std::thread::spawn(move || {
        let mut buffer = [0; 4096];
        while !flag.load(Ordering::Acquire) {
            match input.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => {
                    if data.send(buffer[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => (),
                Err(_) => break,
            }
        }
        if !flag.load(Ordering::Acquire) {
            let _ = data.send(vec![]);
        }
    });
    *active = Some(Monitor {
        port,
        reader,
        stop,
        _lease,
    });
    Ok(())
}
#[tauri::command]
pub fn serial_send(console: State<Console>, text: String) -> Result<(), Error> {
    console
        .0
        .lock()
        .unwrap()
        .as_mut()
        .context("Serial closed")?
        .port
        .write_all(text.as_bytes())?;
    Ok(())
}
#[tauri::command]
pub fn serial_close(console: State<Console>) {
    if let Some(m) = console.0.lock().unwrap().take() {
        m.stop.store(true, Ordering::Release);
        let _ = m.reader.join();
    }
}

#[tauri::command]
pub async fn export_serial(app: tauri::AppHandle, text: String) -> Result<(), Error> {
    use tauri_plugin_dialog::DialogExt;
    if let Some(file) = app
        .dialog()
        .file()
        .set_file_name("serial.txt")
        .add_filter("Serial log", &["txt"])
        .blocking_save_file()
    {
        std::fs::write(file.into_path().context("Select a local file")?, text)?;
    }
    Ok(())
}
