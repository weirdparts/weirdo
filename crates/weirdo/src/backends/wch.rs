//! WCH ROM discovery without a project, target toolchain or flashing session.
use anyhow::{Result, bail, ensure};
use nusb::{
    DeviceInfo, MaybeFuture,
    transfer::{Buffer, Bulk, In, Out},
};
use std::time::{Duration, Instant};

fn loaders() -> Result<impl Iterator<Item = DeviceInfo>> {
    Ok(nusb::list_devices()
        .wait()?
        .filter(|d| matches!(d.vendor_id(), 0x1a86 | 0x4348) && d.product_id() == 0x55e0))
}

pub fn list_ports() -> Result<()> {
    for d in loaders()? {
        println!(
            "USB ISP {:04x}:{:04x} bus={} address={}  WCH ROM; use weirdo info to identify the chip",
            d.vendor_id(),
            d.product_id(),
            d.bus_id(),
            d.device_address()
        );
    }
    Ok(())
}

// IDENTIFY is the only ISP packet this path sends. The USB ID is shared
// across WCH families. The reply identifies silicon, not package or PCB.
const IDENTIFY: &[u8] = b"\xa1\x12\0\0\0MCU ISP & WCH.CN";

fn check_aria(reply: &[u8]) -> Result<()> {
    match reply {
        [0xa1, 0, 2, 0, 0x72, 0x13] => Ok(()),
        [0xa1, 0, 2, 0, chip, family] => bail!(
            "expected CH572 (72 13), found WCH ID {chip:02x} {family:02x}. Check which board is in BOOT mode"
        ),
        _ => bail!("invalid WCH identify response"),
    }
}

pub fn identify_aria() -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(60);
    eprintln!(
        "Hold Aria's left BOOT button while connecting USB, then release it. Waiting up to 60s."
    );
    let info = loop {
        let mut devices = loaders()?;
        if let Some(info) = devices.next() {
            ensure!(
                devices.next().is_none(),
                "multiple WCH loaders connected. Leave only Aria in BOOT mode"
            );
            break info;
        }
        ensure!(Instant::now() < deadline, "no WCH USB loader appeared");
        std::thread::sleep(Duration::from_millis(150));
    };
    let device = info.open().wait()?;
    if device.active_configuration().is_err() {
        device.set_configuration(1).wait()?;
    }
    let interface = device.claim_interface(0).wait()?;
    let mut input = interface.endpoint::<Bulk, In>(0x82)?;
    let mut output = interface.endpoint::<Bulk, Out>(2)?;
    let timeout = Duration::from_secs(3);
    let sent = output.transfer_blocking(IDENTIFY.into(), timeout);
    sent.status?;
    ensure!(
        sent.actual_len == IDENTIFY.len(),
        "short WCH identify request"
    );
    let reply = input
        .transfer_blocking(Buffer::new(64), timeout)
        .into_result()?;
    check_aria(&reply)?;
    println!("CH572 detected (WCH USB ISP 72 13). Check the PCB for the ARIA V1 marking.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aria_requires_both_id_bytes_and_an_exact_successful_frame() {
        assert_eq!(IDENTIFY.len(), 21);
        let id = [0xa1, 0, 2, 0, 0x72, 0x13];
        check_aria(&id).unwrap();
        for i in 0..id.len() {
            let mut bad = id;
            bad[i] ^= 1;
            assert!(check_aria(&bad).is_err());
            assert!(check_aria(&id[..i]).is_err());
        }
        assert!(check_aria(&[0xa1, 0, 2, 0, 0x56, 0x23]).is_err());
        assert!(check_aria(&[0xa1, 0, 2, 0, 0x72, 0x13, 0]).is_err());
    }
}
