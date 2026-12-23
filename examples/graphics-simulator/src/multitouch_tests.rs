// Exercise the same example library used by the firmware.
use weird_hal_d121_examples::multitouch::{self, telemetry};

use embedded_graphics::{pixelcolor::Rgb565, prelude::*, primitives::Rectangle};
use embedded_graphics_simulator::SimulatorDisplay;
use multitouch::Contacts;
use weird_hal::{
    embedded_hal::i2c::{ErrorKind, ErrorType, I2c, Operation},
    framebuffer::{Rgb565Framebuffer, Rgb565Layout},
};

type Finger = (u8, u16, u16);

struct Bus {
    status: u8,
    records: Vec<u8>,
    calls: Vec<u16>,
    fail_data: bool,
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
        }
    }
}
impl ErrorType for Bus {
    type Error = ErrorKind;
}
impl I2c for Bus {
    fn transaction(&mut self, address: u8, ops: &mut [Operation<'_>]) -> Result<(), Self::Error> {
        assert_eq!(address, 0x5d);
        match ops {
            [Operation::Write(reg), Operation::Read(out)] if *reg == [0x81, 0x4e] => {
                self.calls.push(0x814e);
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
            }
            _ => panic!("unexpected GT911 transaction"),
        }
        Ok(())
    }
}

fn contacts(points: &[Finger]) -> Contacts {
    weird_gt911::poll(&mut Bus::report(points), 0x5d, 480, 272)
        .unwrap()
        .unwrap()
}

#[test]
fn alternating_buffers_match_full_redraw_after_overlaps_and_releases() {
    let frames: &[&[Finger]] = &[
        &[],
        &[
            (0, 0, 0),
            (1, 479, 0),
            (2, 479, 271),
            (3, 0, 271),
            (4, 240, 136),
        ],
        &[
            (4, 240, 136),
            (0, 230, 136),
            (1, 250, 136),
            (3, 240, 126),
            (2, 240, 146),
        ],
        &[(2, 240, 146), (0, 240, 136), (4, 250, 136)],
        &[(4, 250, 136), (0, 240, 136)],
        &[(0, 479, 271)],
        &[],
        &[],
    ];
    let layout = Rgb565Layout::new(480, 272, 480).unwrap();
    let mut buffers = [vec![0x001f; 480 * 272], vec![0x001f; 480 * 272]];
    let mut scene = multitouch::Scene::new();
    for (frame, points) in frames.iter().enumerate() {
        let back = (frame + 1) % 2;
        let current = contacts(points);
        // The last frame simulates no fresh report after every finger released.
        if frame + 1 != frames.len() {
            scene.update(current);
        }
        assert_eq!(scene.contacts().ids(), current.ids());
        let mut target = Rgb565Framebuffer::new(layout, &mut buffers[back]).unwrap();
        scene.draw(&mut target).unwrap();

        let mut reference = SimulatorDisplay::new(Size::new(480, 272));
        reference.clear(Rgb565::BLUE).unwrap();
        for &(id, x, y) in *points {
            let color = match id {
                0 => Rgb565::YELLOW,
                1 => Rgb565::CYAN,
                2 => Rgb565::MAGENTA,
                3 => Rgb565::GREEN,
                4 => Rgb565::RED,
                _ => unreachable!(),
            };
            reference
                .fill_solid(
                    &Rectangle::new(
                        Point::new(i32::from(x) - 12, i32::from(y) - 12),
                        Size::new(25, 25),
                    ),
                    color,
                )
                .unwrap();
        }
        for point in reference.bounding_box().points() {
            assert_eq!(
                target.row(point.y as u32).unwrap()[point.x as usize],
                reference.get_pixel(point).into_storage(),
                "frame {frame}, pixel {point:?}"
            );
        }
        scene.presented();
    }
}

#[test]
fn telemetry_keeps_tracking_counts_peak_and_failure_wire_format() {
    let status = telemetry::Telemetry::new();
    let empty = contacts(&[]);
    let five = contacts(&[
        (0, 10, 10),
        (1, 20, 20),
        (2, 30, 30),
        (3, 40, 40),
        (4, 50, 50),
    ]);
    let reordered = contacts(&[
        (4, 50, 50),
        (3, 40, 40),
        (2, 30, 30),
        (1, 20, 20),
        (0, 10, 10),
    ]);
    let three = contacts(&[(4, 50, 50), (0, 10, 10), (2, 30, 30)]);
    status.contacts(&empty, &five);
    status.presented();
    status.contacts(&five, &reordered);
    status.presented();
    status.contacts(&reordered, &three);
    status.presented();
    // A not-ready report still presents a frame but adds no touches/releases.
    status.presented();
    status.contacts(&three, &empty);
    status.presented();
    for _ in 0..99 {
        assert!(!status.tick());
    }
    assert!(status.tick());
    assert_eq!(
        &status.line(),
        b"UI 00000001 00000005 00000064 0000000d 00000005 00000500 \r\n"
    );

    status.failed(7);
    assert_eq!(
        &status.line(),
        b"UI 00000007 00000005 00000064 0000000d 00000005 00000500 \r\n"
    );
}
