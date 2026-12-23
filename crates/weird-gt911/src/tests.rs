use super::*;
use embedded_hal::i2c::{ErrorKind, ErrorType, I2c, Operation};
use std::{vec, vec::Vec};

type Finger = (u8, u16, u16);

struct Bus {
    status: u8,
    records: Vec<u8>,
    calls: Vec<u16>,
    fail_data: bool,
    fail_status: bool,
    fail_ack: bool,
    dimensions: [u8; 4],
    product: [u8; 4],
    fail_init: Option<usize>,
}
impl Bus {
    fn report(points: &[Finger]) -> Self {
        let mut records = Vec::new();
        for &(id, x, y) in points {
            records.extend([
                id,
                x as u8,
                (x >> 8) as u8,
                y as u8,
                (y >> 8) as u8,
                9,
                0,
                0,
            ]);
        }
        Self {
            status: 0x80 | points.len() as u8,
            records,
            calls: Vec::new(),
            fail_data: false,
            fail_status: false,
            fail_ack: false,
            dimensions: [0xe0, 1, 0x10, 1],
            product: *b"911\0",
            fail_init: None,
        }
    }
}
impl ErrorType for Bus {
    type Error = ErrorKind;
}
impl I2c for Bus {
    fn transaction(&mut self, address: u8, ops: &mut [Operation<'_>]) -> Result<(), Self::Error> {
        assert_eq!(address, 0x5d);
        if self.fail_init == Some(self.calls.len()) {
            return Err(ErrorKind::Bus);
        }
        match ops {
            [Operation::Write(reg), Operation::Read(out)] if *reg == [0x80, 0x48] => {
                self.calls.push(0x8048);
                out.copy_from_slice(&self.dimensions);
            }
            [Operation::Write(bytes)] if *bytes == [0x80, 0x40, 0] => {
                self.calls.push(0x8040);
            }
            [Operation::Write(reg), Operation::Read(out)] if *reg == [0x81, 0x40] => {
                self.calls.push(0x8140);
                out.copy_from_slice(&self.product);
            }
            [Operation::Write(reg), Operation::Read(out)] if *reg == [0x81, 0x4e] => {
                self.calls.push(0x814e);
                if self.fail_status {
                    return Err(ErrorKind::Bus);
                }
                out.copy_from_slice(&[self.status]);
            }
            [Operation::Write(reg), Operation::Read(out)] if *reg == [0x81, 0x4f] => {
                self.calls.push(0x814f);
                if self.fail_data {
                    return Err(ErrorKind::Other);
                }
                out.copy_from_slice(&self.records);
            }
            [Operation::Write(bytes)] if *bytes == [0x81, 0x4e, 0] => {
                self.calls.push(0);
                if self.fail_ack {
                    return Err(ErrorKind::ArbitrationLoss);
                }
            }
            _ => panic!("unexpected GT911 transaction"),
        }
        Ok(())
    }
}

#[test]
fn initialization_validates_before_clearing_reports_and_preserves_bus_errors() {
    let mut bus = Bus::report(&[]);
    initialize(&mut bus, 0x5d, 480, 272).unwrap();
    assert_eq!(bus.calls, [0x8048, 0x8040, 0x8140, 0]);
    for fail in 0..4 {
        let mut bus = Bus::report(&[]);
        bus.fail_init = Some(fail);
        assert_eq!(
            initialize(&mut bus, 0x5d, 480, 272),
            Err(InitError::Bus(ErrorKind::Bus))
        );
        assert_eq!(bus.calls.len(), fail);
    }
    let mut bus = Bus::report(&[]);
    assert_eq!(
        initialize(&mut bus, 0x5d, 0, 272),
        Err(InitError::Dimensions)
    );
    assert!(bus.calls.is_empty());
    bus.dimensions[0] = 0;
    assert_eq!(
        initialize(&mut bus, 0x5d, 480, 272),
        Err(InitError::Dimensions)
    );
    assert_eq!(bus.calls, [0x8048]);
    let mut bus = Bus::report(&[]);
    bus.product = *b"1234";
    assert_eq!(
        initialize(&mut bus, 0x5d, 480, 272),
        Err(InitError::ProductId(*b"1234"))
    );
    assert_eq!(bus.calls, [0x8048, 0x8040, 0x8140]);
}

fn contacts(points: &[Finger]) -> Contacts {
    poll(&mut Bus::report(points), 0x5d, 480, 272)
        .unwrap()
        .unwrap()
}

#[test]
fn five_contacts_reordering_and_release_protocol() {
    let points = [
        (4, 479, 271),
        (2, 0, 271),
        (0, 0, 0),
        (3, 479, 0),
        (1, 240, 136),
    ];
    let mut bus = Bus::report(&points);
    let frame = poll(&mut bus, 0x5d, 480, 272).unwrap().unwrap();
    assert_eq!(frame.len(), 5);
    assert_eq!(frame.ids(), 0x1f);
    assert_eq!(bus.calls, [0x814e, 0x814f, 0]);

    let reordered = contacts(&[points[3], points[0], points[4], points[1], points[2]]);
    assert_eq!(reordered.ids(), frame.ids());
    let partial = contacts(&[points[2], points[4]]);
    assert_eq!(frame.ids() & !partial.ids(), 0b11100);
    assert_eq!(partial.len(), 2);

    let mut release = Bus::report(&[]);
    assert_eq!(
        poll(&mut release, 0x5d, 480, 272).unwrap().unwrap().len(),
        0
    );
    assert_eq!(release.calls, [0x814e, 0]);
    let mut not_ready = Bus::report(&points);
    not_ready.status &= !0x80;
    assert!(poll(&mut not_ready, 0x5d, 480, 272).unwrap().is_none());
    assert_eq!(not_ready.calls, [0x814e]);
}

#[test]
fn bad_counts_ids_coordinates_and_failed_reads_are_rejected() {
    for points in [
        vec![(0, 0, 0); 6],
        vec![(16, 0, 0)],
        vec![(0, 480, 0)],
        vec![(0, 0, 272)],
        vec![(1, 0, 0), (1, 10, 10)],
    ] {
        assert!(matches!(
            poll(&mut Bus::report(&points), 0x5d, 480, 272),
            Err(Error::InvalidReport)
        ));
    }
    let mut bus = Bus::report(&[(0, 20, 30)]);
    bus.fail_data = true;
    assert!(matches!(
        poll(&mut bus, 0x5d, 480, 272),
        Err(Error::Bus(ErrorKind::Other))
    ));
    assert_eq!(
        bus.calls,
        [0x814e, 0x814f],
        "a failed read must not acknowledge the report"
    );
}

#[test]
fn errors_preserve_the_bus_cause_and_never_publish_a_partial_frame() {
    let mut bus = Bus::report(&[(0, 20, 30)]);
    bus.fail_status = true;
    assert_eq!(
        poll(&mut bus, 0x5d, 480, 272),
        Err(Error::Bus(ErrorKind::Bus))
    );
    assert_eq!(bus.calls, [0x814e]);
    let mut bus = Bus::report(&[(0, 20, 30)]);
    bus.fail_ack = true;
    assert_eq!(
        poll(&mut bus, 0x5d, 480, 272),
        Err(Error::Bus(ErrorKind::ArbitrationLoss))
    );
    assert_eq!(bus.calls, [0x814e, 0x814f, 0]);
    let mut bus = Bus::report(&[(0, 0, 0); 6]);
    assert_eq!(poll(&mut bus, 0x5d, 480, 272), Err(Error::InvalidReport));
    assert_eq!(bus.calls, [0x814e]);
    let mut bus = Bus::report(&[(1, 10, 10), (1, 20, 20)]);
    assert_eq!(poll(&mut bus, 0x5d, 480, 272), Err(Error::InvalidReport));
    assert_eq!(bus.calls, [0x814e, 0x814f, 0]);
}

#[test]
fn public_contacts_preserve_coordinates_ids_and_report_order() {
    let frame = poll(
        &mut Bus::report(&[(15, 4095, 4095), (0, 0, 0)]),
        0x5d,
        4096,
        4096,
    )
    .unwrap()
    .unwrap();
    assert!(!frame.is_empty());
    assert_eq!(frame.len(), 2);
    assert_eq!(frame.ids(), 0x8001);
    assert_eq!(
        frame
            .iter()
            .map(|c| (c.id(), c.x(), c.y()))
            .collect::<Vec<_>>(),
        [(15, 4095, 4095), (0, 0, 0)]
    );
    assert!(Contacts::default().is_empty());
    assert_eq!(Contacts::default().iter().count(), 0);
    assert_eq!(
        poll(&mut Bus::report(&[(0, 4096, 0)]), 0x5d, 5000, 5000),
        Err(Error::InvalidReport)
    );
}
