use crate::backends::Link;
use anyhow::{Context, Result, bail, ensure};
use serialport::{SerialPort, SerialPortInfo, SerialPortType};
use std::{
    io::{Read, Write},
    time::{Duration, Instant},
};

pub fn ports() -> Result<Vec<SerialPortInfo>> {
    let mut ports = serialport::available_ports().context("enumerating serial ports")?;
    // macOS publishes dial-in and callout aliases for the same adapter.
    ports.retain(|p| !cfg!(target_os = "macos") || !p.port_name.starts_with("/dev/tty."));
    ports.sort_by(|a, b| a.port_name.cmp(&b.port_name));
    Ok(ports)
}
/// Older firmware capitalizes their product name.
pub fn is_named(usb: &serialport::UsbPortInfo, name: &str) -> bool {
    usb.product
        .as_deref()
        .is_some_and(|product| product.eq_ignore_ascii_case(name))
}
pub fn choose(
    ports: &[SerialPortInfo],
    vid: u16,
    pid: u16,
    serial: Option<&str>,
    product: Option<&str>,
) -> Result<String> {
    let matching: Vec<_> = ports
        .iter()
        .filter(|p| match &p.port_type {
            SerialPortType::UsbPort(u) => {
                u.vid == vid
                    && u.pid == pid
                    && match serial {
                        Some(s) => u.serial_number.as_deref() == Some(s),
                        None => product.is_none_or(|name| is_named(u, name)),
                    }
            }
            _ => false,
        })
        .collect();
    ensure!(
        !matching.is_empty(),
        "no matching USB serial bridge found; use `weirdo ports` and --port PATH"
    );
    ensure!(
        matching.len() == 1,
        "multiple matching bridges: {}; specify --port or serial in weird.toml",
        matching
            .iter()
            .map(|p| p.port_name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(matching[0].port_name.clone())
}
pub struct Connection {
    pub port: Box<dyn SerialPort>,
}
impl Connection {
    pub fn open(path: &str, baud: u32) -> Result<Self> {
        let port = weirdo::serial_port::open(path, baud)?;
        Ok(Self { port })
    }
}

impl Link for Connection {
    fn read_exact(&mut self, mut out: &mut [u8], timeout: Duration) -> Result<()> {
        let end = Instant::now() + timeout;
        while !out.is_empty() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "serial read deadline exceeded",
                )
                .into());
            }
            self.port
                .set_timeout(left.min(Duration::from_millis(100)))?;
            match self.port.read(out) {
                Ok(0) => bail!("serial port disconnected"),
                Ok(n) => out = &mut out[n..],
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
    fn write_all(&mut self, mut bytes: &[u8]) -> Result<()> {
        let end = Instant::now() + Duration::from_secs(2);
        while !bytes.is_empty() {
            let left = end.saturating_duration_since(Instant::now());
            ensure!(!left.is_zero(), "serial write deadline exceeded");
            self.port.set_timeout(left)?;
            let n = self.port.write(bytes)?;
            ensure!(n > 0, "serial write returned zero");
            bytes = &bytes[n..];
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn usb(path: &str, serial: &str) -> SerialPortInfo {
        SerialPortInfo {
            port_name: path.into(),
            port_type: SerialPortType::UsbPort(serialport::UsbPortInfo {
                vid: 0x1a86,
                pid: 0x7523,
                serial_number: Some(serial.into()),
                manufacturer: None,
                product: None,
            }),
        }
    }
    #[test]
    fn shared_development_ids_require_the_named_application() {
        let port = |name: &str| {
            let mut entry = usb(name, name);
            let SerialPortType::UsbPort(info) = &mut entry.port_type else {
                unreachable!()
            };
            info.vid = 0x1209;
            info.pid = 1;
            info.product = Some(name.to_owned());
            entry
        };
        let ports = [port("Diretta"), port("Diretta Boot"), port("Logica")];
        let selected = |ports: &[SerialPortInfo]| choose(ports, 0x1209, 1, None, Some("Logica"));
        assert!(selected(&ports[..2]).is_err());
        assert_eq!(selected(&ports).unwrap(), "Logica");
        assert_eq!(selected(&[port("logica")]).unwrap(), "logica");
        assert!(selected(&[port("Logica"), port("logica")]).is_err());
    }

    #[test]
    fn ambiguity_requires_selection() {
        let p = [usb("first", "1"), usb("second", "2")];
        assert!(choose(&p, 0x1a86, 0x7523, None, None).is_err());
        assert_eq!(
            choose(&p, 0x1a86, 0x7523, Some("2"), None).unwrap(),
            "second"
        );
        assert!(choose(&p, 1, 2, None, None).is_err());
    }
}
