use super::*;
use wire::{Layout, Session, Storage};

const RAM: Layout = Layout {
    program: SRAM_START,
    limit: FABRIC_STAGE - SRAM_START,
    fabric: FABRIC_STAGE,
    fabric_size: IMAGE_BYTES,
    persistent: false,
};
const FLASH: Layout = Layout {
    program: USB_APP,
    limit: USB_RECORD - USB_APP,
    fabric: USB_FABRIC,
    fabric_size: IMAGE_BYTES,
    persistent: true,
};

#[derive(Default)]
struct Slots {
    program: Vec<u8>,
    fabric: Vec<u8>,
    record: Option<[u8; wire::RECORD]>,
    corrupt: bool,
    reject_erase: bool,
    reject_commit: bool,
}

impl Storage for Slots {
    fn invalidate(&mut self) -> bool {
        if self.reject_erase {
            return false;
        }
        self.record = None;
        self.program.clear();
        self.fabric.clear();
        true
    }
    fn erase_application(&mut self) -> bool {
        assert!(self.record.is_none());
        self.program.clear();
        self.fabric.clear();
        true
    }
    fn write(&mut self, persistent: bool, address: u32, data: &[u8]) -> bool {
        let slot = if persistent {
            assert!(self.record.is_none());
            FLASH
        } else {
            RAM
        };
        let (bytes, base, limit) = if address < slot.fabric {
            (&mut self.program, slot.program, slot.limit)
        } else {
            (&mut self.fabric, slot.fabric, slot.fabric_size)
        };
        assert_eq!(address, base + bytes.len() as u32);
        bytes.extend_from_slice(data);
        assert!(bytes.len() <= limit as usize);
        true
    }
    fn verify(&self, _: Layout, image: Image) -> bool {
        !self.corrupt && image == Image::new(&self.program, &self.fabric)
    }
    fn commit(&mut self, record: &[u8; wire::RECORD]) -> bool {
        assert_eq!(
            Image::parse(record, FLASH.limit, IMAGE_BYTES),
            Some(Image::new(&self.program, &self.fabric))
        );
        if self.reject_commit {
            return false;
        }
        self.record = Some(*record);
        true
    }
}

// Use the firmware state machine, including real framing, as a USB peer.
#[derive(Default)]
struct Peer {
    session: Session,
    storage: Slots,
    reply: [u8; wire::OVERHEAD],
    jump: Option<u32>,
    disconnect_at: Option<u32>,
    wrong_device: bool,
}

impl Link for Peer {
    fn write_all(&mut self, bytes: &[u8]) -> Result<()> {
        let request = Packet::decode(wire::REQUEST, bytes).unwrap();
        let seq = request.seq;
        ensure!(self.disconnect_at != Some(seq), "unplugged");
        let result = self.session.handle(request, RAM, FLASH, &mut self.storage);
        self.jump = result.ok().flatten();
        Packet {
            seq,
            offset: if self.wrong_device {
                0
            } else {
                ag32::DEVICE_ID
            },
            op: result.err().unwrap_or(wire::OK),
            data: &[],
        }
        .encode(wire::RESPONSE, &mut self.reply);
        Ok(())
    }
    fn read_exact(&mut self, out: &mut [u8], _: Duration) -> Result<()> {
        out.copy_from_slice(&self.reply);
        Ok(())
    }
}

#[test]
fn full_images_and_program_only() {
    for slot in [RAM, FLASH] {
        for length in [0, IMAGE_BYTES] {
            let mut peer = Peer::default();
            let program = vec![0x23; slot.limit as usize];
            let fabric = vec![0x94; length as usize];
            send(&mut peer, slot.persistent, &program, &fabric).unwrap();
            assert_eq!(peer.jump, Some(slot.program));
            assert_eq!(peer.storage.record.is_some(), slot.persistent);
            assert_eq!(peer.storage.program, program);
            assert_eq!(peer.storage.fabric, fabric);
        }
    }
}

#[test]
fn ram_preserves_the_saved_record_and_failed_commit_prevents_jump() {
    let old = Image::new(&[1; 8], &[]).record();
    let mut peer = Peer::default();
    peer.storage.record = Some(old);
    send(&mut peer, false, &[2; 4], &[]).unwrap();
    assert_eq!(peer.jump, Some(RAM.program));
    assert_eq!(peer.storage.record, Some(old));

    peer.storage.reject_commit = true;
    assert!(send(&mut peer, true, &[3; 4], &[]).is_err());
    assert!(peer.jump.is_none() && peer.storage.record.is_none());

    // Even a complete body cannot boot until the final magic word is written.
    for n in 0..4 {
        let mut torn = old;
        torn[n..4].fill(0xff);
        assert!(Image::parse(&torn, FLASH.limit, IMAGE_BYTES).is_none());
    }
}

#[test]
fn interruption_and_bad_readback_never_publish_partial_images() {
    let old = Image::new(&[1; 8], &[]).record();
    for seq in 0..=5 {
        let mut peer = Peer {
            disconnect_at: Some(seq),
            ..Default::default()
        };
        peer.storage.record = Some(old);
        assert!(send(&mut peer, true, &[2; 2500], &[]).is_err());
        assert_eq!(peer.storage.record, if seq < 2 { Some(old) } else { None });
        assert!(peer.jump.is_none());
        peer.disconnect_at = None;
        send(&mut peer, true, &[3; 100], &[]).unwrap();
        assert_eq!(peer.jump, Some(USB_APP));
    }
    let mut peer = Peer::default();
    peer.storage.corrupt = true;
    assert!(send(&mut peer, true, &[0; 4], &[7; IMAGE_BYTES as usize]).is_err());
    assert!(peer.storage.record.is_none() && peer.jump.is_none());
    for written in 0..old.len() {
        let mut torn = [0xff; wire::RECORD];
        torn[..written].copy_from_slice(&old[..written]);
        assert!(Image::parse(&torn, FLASH.limit, IMAGE_BYTES).is_none());
    }
}

#[test]
fn invalid_handshake_or_image_leaves_flash_alone() {
    let old = Image::new(&[1; 4], &[]).record();
    let mut peer = Peer::default();
    peer.storage.record = Some(old);
    peer.wrong_device = true;
    assert!(send(&mut peer, true, &[2; 4], &[]).is_err());
    peer.wrong_device = false;
    peer.storage.reject_erase = true;
    assert!(send(&mut peer, true, &[2; 4], &[]).is_err());
    peer.storage.reject_erase = false;
    for length in [0, 3, FLASH.limit + 4, u32::MAX] {
        hello(&mut peer).unwrap();
        let mut image = Image::new(&[], &[]);
        image.program = length;
        assert!(
            exchange(
                &mut peer,
                Packet {
                    seq: 1,
                    offset: 0,
                    op: wire::FLASH,
                    data: &image.record(),
                }
            )
            .is_err()
        );
    }
    assert_eq!(peer.storage.record, Some(old));
    assert!(peer.storage.program.is_empty());
}

#[test]
fn reject_gaps_replays_cross_slot_writes_and_early_finish() {
    let data = [0; 8];
    for (seq, offset, op, n) in [
        (1, 0, wire::DATA, 4),
        (2, 4, wire::DATA, 4),
        (2, 0, wire::DATA, 8),
        (2, 0, wire::FINISH, 0),
        (2, 0, wire::DATA, 1),
    ] {
        let mut peer = Peer::default();
        hello(&mut peer).unwrap();
        exchange(
            &mut peer,
            Packet {
                seq: 1,
                offset: 0,
                op: wire::FLASH,
                data: &Image::new(&[0; 4], &[]).record(),
            },
        )
        .unwrap();
        assert!(
            exchange(
                &mut peer,
                Packet {
                    seq,
                    offset,
                    op,
                    data: &data[..n]
                }
            )
            .is_err()
        );
        assert!(peer.storage.program.is_empty() && peer.jump.is_none());
    }
    let mut frame = [0u8; wire::OVERHEAD];
    Packet {
        seq: 0,
        offset: 0,
        op: wire::HELLO,
        data: &[],
    }
    .encode(wire::REQUEST, &mut frame);
    for n in 0..frame.len() {
        assert!(Packet::decode(wire::REQUEST, &frame[..n]).is_none());
        let mut bad = frame;
        bad[n] ^= 1;
        assert!(Packet::decode(wire::REQUEST, &bad).is_none());
    }
}

#[test]
fn erase_needs_a_fresh_handshake_and_leaves_the_loader_ready() {
    let mut peer = Peer::default();
    send(&mut peer, true, &[1; 8], &[]).unwrap();
    let old = peer.storage.record.unwrap();
    for (offset, data) in [(0, &[][..]), (1, &[][..]), (0, &[1; 4][..])] {
        if offset != 0 || !data.is_empty() {
            hello(&mut peer).unwrap();
        }
        assert!(
            exchange(
                &mut peer,
                Packet {
                    seq: 1,
                    offset,
                    op: wire::ERASE,
                    data
                }
            )
            .is_err()
        );
        assert_eq!(peer.storage.record, Some(old));
    }
    peer.storage.reject_erase = true;
    assert!(erase_saved(&mut peer).is_err());
    assert_eq!(peer.storage.record, Some(old));
    peer.storage.reject_erase = false;
    erase_saved(&mut peer).unwrap();
    assert!(peer.storage.record.is_none() && peer.jump.is_none());
    assert!(peer.storage.program.is_empty() && peer.storage.fabric.is_empty());
    send(&mut peer, true, &[2; 4], &[]).unwrap();
    assert_eq!(peer.jump, Some(FLASH.program));
}

fn port(name: &str, product: &str, vid: u16, pid: u16) -> SerialPortInfo {
    SerialPortInfo {
        port_name: name.into(),
        port_type: SerialPortType::UsbPort(serialport::UsbPortInfo {
            vid,
            pid,
            serial_number: None,
            manufacturer: Some("weirdware".into()),
            product: Some(product.into()),
        }),
    }
}

#[test]
fn old_product_names_are_not_selected() {
    for name in ["Diretta App", "Diretta Loader"] {
        let ports = [port("old", name, 0x1209, 1)];
        assert_eq!(select_port(&ports, None).unwrap(), None);
        assert_eq!(select_port(&ports, Some("old")).unwrap(), None);
    }
}

#[test]
fn only_an_opted_in_diretta_app_can_be_touched() {
    assert_eq!(weird_hal_agm::usb::APP_PRODUCT, "diretta");
    assert_eq!(wire::PRODUCT, "diretta boot");
    assert_eq!(
        weird_hal_agm::system::USB_MAILBOX as usize,
        USB_MAILBOX as usize
    );
    let mut ports = vec![
        port("other", "Serial", 0x1209, 1),
        port("direct", "AG32 USB", 0x1209, 1),
        port("wrong-vid", "Diretta", 0x1234, 1),
        port("wrong-pid", "Diretta", 0x1209, 2),
    ];
    assert_eq!(select_port(&ports, None).unwrap(), None);
    ports.push(port("app", weird_hal_agm::usb::APP_PRODUCT, 0x1209, 1));
    assert_eq!(
        select_port(&ports, None).unwrap(),
        Some(("app", Device::Application))
    );
    assert_eq!(select_port(&ports, Some("other")).unwrap(), None);
    ports[4] = port("app", wire::PRODUCT, 0x1209, 1);
    assert_eq!(
        select_port(&ports, None).unwrap(),
        Some(("app", Device::Loader))
    );
}

#[test]
fn assigned_pid_is_specific_to_diretta_and_shared_by_both_modes() {
    for (product, mode) in [
        ("diretta", Device::Application),
        (wire::PRODUCT, Device::Loader),
        ("Diretta", Device::Application),
        ("Diretta Boot", Device::Loader),
    ] {
        let ports = [
            port("logica", product, 0x16d0, 0x1600),
            port("aria", product, 0x16d0, 0x1602),
            port("wrong", "Logica", 0x16d0, 0x1601),
            port("selected", product, 0x16d0, 0x1601),
        ];
        assert_eq!(select_port(&ports, None).unwrap(), Some(("selected", mode)));
    }
}

#[test]
fn multiple_boards_require_an_explicit_choice_before_reset_or_upload() {
    let mut ports = vec![
        port("one", "Diretta", 0x1209, 1),
        port("two", "Diretta", 0x16d0, 0x1601),
    ];
    assert!(select_port(&ports, None).is_err());
    ports[1] = port("two", wire::PRODUCT, 0x1209, 1);
    assert!(select_port(&ports, None).is_err());
    assert_eq!(
        select_port(&ports, Some("one")).unwrap(),
        Some(("one", Device::Application))
    );
    assert_eq!(
        select_port(&ports, Some("two")).unwrap(),
        Some(("two", Device::Loader))
    );
    ports[0] = port("one", wire::PRODUCT, 0x1209, 1);
    assert!(select_port(&ports, None).is_err());
    assert_eq!(select_port(&ports, Some("absent")).unwrap(), None);
}
