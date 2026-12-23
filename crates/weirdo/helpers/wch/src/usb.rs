//! Pure Rust USB transport. All WCH command encoding stays in upstream wchisp.
use anyhow::{Result, ensure};
use nusb::{
    DeviceInfo, MaybeFuture,
    io::{EndpointRead, EndpointWrite},
    transfer::{Bulk, In, Out},
};
use std::{
    io::{Read, Write},
    time::Duration,
};

pub fn devices() -> Result<Vec<DeviceInfo>> {
    Ok(nusb::list_devices()
        .wait()?
        .filter(|d| matches!(d.vendor_id(), 0x1a86 | 0x4348) && d.product_id() == 0x55e0)
        .collect())
}
pub struct Usb {
    reader: EndpointRead<Bulk>,
    writer: EndpointWrite<Bulk>,
}
impl Usb {
    pub fn open(info: DeviceInfo) -> Result<Self> {
        // Open the enumerated device itself; never re-enumerate by numeric index.
        let device = info.open().wait()?;
        // The WCH ROM can enumerate with no active configuration on macOS.
        // Select its sole configuration before looking up interface zero.
        device.set_configuration(1).wait()?;
        let interface = device.claim_interface(0).wait()?;
        Ok(Self {
            reader: interface.endpoint::<Bulk, In>(0x82)?.reader(64),
            writer: interface
                .endpoint::<Bulk, Out>(0x02)?
                .writer(64)
                .with_write_timeout(Duration::from_secs(5)),
        })
    }
}
impl wchisp::Transport for Usb {
    fn send_raw(&mut self, bytes: &[u8]) -> Result<()> {
        self.writer.write_all(bytes)?;
        self.writer.flush()?;
        Ok(())
    }
    fn recv_raw(&mut self, timeout: Duration) -> Result<Vec<u8>> {
        self.reader.set_read_timeout(timeout);
        let mut response = [0; 64];
        let length = self.reader.read(&mut response)?;
        ensure!(length >= 4, "truncated WCH USB response");
        Ok(response[..length].to_vec())
    }
}
