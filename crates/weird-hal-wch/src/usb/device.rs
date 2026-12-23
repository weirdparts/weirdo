//! Descriptors and class dispatch for the CDC console and the optional HID
//! and MIDI functions. Generic over the bus so host tests run the real
//! `usb-device` stack against the register fixture.
pub use super::hid::HidReports;
use usb_device::{
    bus::{UsbBus, UsbBusAllocator},
    device::{StringDescriptors, UsbDevice, UsbDeviceBuilder, UsbVidPid},
};
use usbd_serial::SerialPort;

/// Functions offered beside the CDC console. The console, its 1200-baud ROM
/// entry and its endpoints stay the same in every combination.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Classes {
    /// HID reports on one interface; empty for no HID interface.
    pub hid: HidReports,
    /// A USB-MIDI 1.0 function with one input and one output cable.
    pub midi: bool,
}
#[cfg_attr(not(any(feature = "usb-hid", feature = "usb-midi")), allow(dead_code))]
impl Classes {
    /// CDC console only: the original device, class 02h, no IAD.
    pub const NONE: Self = Self {
        hid: HidReports::NONE,
        midi: false,
    };
    /// Whether the device is composite.
    pub const fn composite(self) -> bool {
        self.midi || !self.hid.is_empty()
    }
    /// bcdDevice: 0x0010 for the console alone, otherwise 0x01xx with the HID
    /// report bits in xx and 0x10 for MIDI. Hosts that cache drivers per
    /// VID/PID/bcdDevice then see a distinct device per function set.
    pub const fn device_release(self) -> u16 {
        if self.composite() {
            0x0100 | self.hid.bits() as u16 | if self.midi { 0x10 } else { 0 }
        } else {
            0x0010
        }
    }
}

/// Device and string descriptor identity.
pub struct Identity<'a> {
    /// Vendor ID.
    pub vid: u16,
    /// Product ID.
    pub pid: u16,
    /// Manufacturer string.
    pub manufacturer: &'a str,
    /// Product string.
    pub product: &'a str,
    /// Serial number string.
    pub serial: &'a str,
}

/// A class that contributes nothing, standing in for an absent function.
#[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
struct Absent;
#[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
impl<B: UsbBus> usb_device::class::UsbClass<B> for Absent {}

pub(crate) struct Device<'a, B: UsbBus> {
    pub device: UsbDevice<'a, B>,
    pub serial: SerialPort<'a, B>,
    #[cfg(feature = "usb-hid")]
    pub hid: Option<usbd_hid::hid_class::HIDClass<'a, B>>,
    #[cfg(feature = "usb-hid")]
    pub hid_reports: HidReports,
    /// Last keyboard LED output report (bit 0 Num Lock, 1 Caps Lock, 2 Scroll Lock).
    #[cfg(feature = "usb-hid")]
    pub leds: u8,
    #[cfg(feature = "usb-midi")]
    pub midi: Option<usbd_midi::UsbMidiClass<'a, B>>,
}

/// Build the device. `hid_descriptor` is the composed report descriptor; it is
/// ignored unless `classes.hid` is nonempty. MIDI is allocated first because
/// usbd-midi's AudioControl header names MIDIStreaming interface 1.
#[inline(always)]
pub(crate) fn build<'a, B: UsbBus>(
    alloc: &'a UsbBusAllocator<B>,
    identity: &Identity<'a>,
    classes: Classes,
    hid_descriptor: &'static [u8],
) -> Device<'a, B> {
    #[cfg(not(any(feature = "usb-hid", feature = "usb-midi")))]
    {
        // Without the composite features this is the hardware-qualified CDC
        // chain, unchanged, so console-only images keep their size and bytes.
        // Generated board code refuses HID/MIDI without the features at
        // compile time; other callers get the console alone.
        let _ = (classes, hid_descriptor);
        let serial = SerialPort::new(alloc);
        let device = UsbDeviceBuilder::new(alloc, UsbVidPid(identity.vid, identity.pid))
            .device_class(usbd_serial::USB_CLASS_CDC)
            .strings(&[StringDescriptors::default()
                .manufacturer(identity.manufacturer)
                .product(identity.product)
                .serial_number(identity.serial)])
            .unwrap()
            .max_packet_size_0(64)
            .unwrap()
            .build();
        Device { device, serial }
    }
    #[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
    composite(alloc, identity, classes, hid_descriptor)
}

#[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
fn composite<'a, B: UsbBus>(
    alloc: &'a UsbBusAllocator<B>,
    identity: &Identity<'a>,
    classes: Classes,
    hid_descriptor: &'static [u8],
) -> Device<'a, B> {
    assert!(
        cfg!(feature = "usb-hid") || classes.hid.is_empty(),
        "HID requested without the usb-hid feature"
    );
    assert!(
        cfg!(feature = "usb-midi") || !classes.midi,
        "MIDI requested without the usb-midi feature"
    );
    let _ = hid_descriptor;
    #[cfg(feature = "usb-midi")]
    let midi = classes
        .midi
        .then(|| usbd_midi::UsbMidiClass::new(alloc, 1, 1).unwrap());
    let serial = SerialPort::new(alloc);
    #[cfg(feature = "usb-hid")]
    let hid = (!classes.hid.is_empty()).then(|| {
        use usbd_hid::hid_class::{HIDClass, HidClassSettings};
        HIDClass::new_ep_in_with_settings(alloc, hid_descriptor, 1, HidClassSettings::default())
    });
    let builder = UsbDeviceBuilder::new(alloc, UsbVidPid(identity.vid, identity.pid));
    let builder = if classes.composite() {
        builder
            .composite_with_iads()
            .device_release(classes.device_release())
    } else {
        builder.device_class(usbd_serial::USB_CLASS_CDC)
    };
    let device = builder
        .strings(&[StringDescriptors::default()
            .manufacturer(identity.manufacturer)
            .product(identity.product)
            .serial_number(identity.serial)])
        .unwrap()
        .max_packet_size_0(64)
        .unwrap()
        .build();
    Device {
        device,
        serial,
        #[cfg(feature = "usb-hid")]
        hid,
        #[cfg(feature = "usb-hid")]
        hid_reports: classes.hid,
        #[cfg(feature = "usb-hid")]
        leds: 0,
        #[cfg(feature = "usb-midi")]
        midi,
    }
}

impl<B: UsbBus> Device<'_, B> {
    /// Whether a host has selected the configuration.
    #[cfg_attr(
        not(any(test, feature = "usb-hid", feature = "usb-midi")),
        allow(dead_code)
    )]
    pub fn configured(&self) -> bool {
        self.device.state() == usb_device::device::UsbDeviceState::Configured
    }
    /// Service the controller once: the console-only device polls just CDC.
    #[cfg(not(any(feature = "usb-hid", feature = "usb-midi")))]
    pub fn poll(&mut self) -> bool {
        self.device.poll(&mut [&mut self.serial])
    }
    /// Service the controller once. Classes are polled in allocation order.
    #[cfg(any(feature = "usb-hid", feature = "usb-midi"))]
    pub fn poll(&mut self) -> bool {
        use usb_device::class::UsbClass;
        let (mut no_midi, mut no_hid) = (Absent, Absent);
        #[cfg(feature = "usb-midi")]
        let midi: &mut dyn UsbClass<B> = match self.midi.as_mut() {
            Some(m) => m,
            None => &mut no_midi,
        };
        #[cfg(not(feature = "usb-midi"))]
        let midi: &mut dyn UsbClass<B> = &mut no_midi;
        #[cfg(feature = "usb-hid")]
        let hid: &mut dyn UsbClass<B> = match self.hid.as_mut() {
            Some(h) => h,
            None => &mut no_hid,
        };
        #[cfg(not(feature = "usb-hid"))]
        let hid: &mut dyn UsbClass<B> = &mut no_hid;
        let event = self.device.poll(&mut [midi, &mut self.serial, hid]);
        #[cfg(feature = "usb-hid")]
        if let Some(hid) = self.hid.as_mut() {
            let mut report = [0; 8];
            if let Ok(info) = hid.pull_raw_report(&mut report) {
                // Hosts prefix the data stage with the report ID when IDs are used.
                let data = match &report[..info.len] {
                    [id, leds, ..] if *id == super::hid::KEYBOARD_ID => Some(*leds),
                    [leds] => Some(*leds),
                    _ => None,
                };
                if info.report_id == super::hid::KEYBOARD_ID
                    && matches!(info.report_type, usbd_hid::hid_class::ReportType::Output)
                    && let Some(leds) = data
                {
                    self.leds = leds;
                }
            }
        }
        event
    }
}

#[cfg(test)]
mod tests {
    use super::super::bus::{
        Bus, Dma,
        fixture::{control, lock, no_event},
    };
    use super::*;
    use std::{boxed::Box, vec::Vec};

    fn identity() -> Identity<'static> {
        Identity {
            vid: 0x1209,
            pid: 1,
            manufacturer: "weird.parts",
            product: "ch32-pico",
            serial: "A1B2C3D400000004",
        }
    }
    fn get(ep0: *const Dma, poll: &mut dyn FnMut(), value: u16, index: u16) -> Vec<u8> {
        let [v0, v1] = value.to_le_bytes();
        let [i0, i1] = index.to_le_bytes();
        let request = if value >> 8 == 0x22 { 0x81 } else { 0x80 };
        control(ep0, poll, [request, 6, v0, v1, i0, i1, 255, 0], &[]).unwrap()
    }
    fn enumerate(ep0: *const Dma, poll: &mut dyn FnMut()) -> (Vec<u8>, Vec<u8>) {
        no_event();
        control(ep0, poll, [0, 5, 7, 0, 0, 0, 0, 0], &[]).unwrap();
        let device = get(ep0, poll, 0x0100, 0);
        let config = get(ep0, poll, 0x0200, 0);
        control(ep0, poll, [0, 9, 1, 0, 0, 0, 0, 0], &[]).unwrap();
        (device, config)
    }
    /// (type, bytes) of each descriptor in a configuration descriptor.
    fn split(config: &[u8]) -> Vec<(u8, &[u8])> {
        assert_eq!(
            u16::from_le_bytes([config[2], config[3]]) as usize,
            config.len()
        );
        let mut out = Vec::new();
        let mut at = 0;
        while at < config.len() {
            let len = usize::from(config[at]);
            out.push((config[at + 1], &config[at..at + len]));
            at += len;
        }
        out
    }

    #[test]
    fn console_only_device_matches_the_qualified_cdc_chain() {
        let _registers = lock();
        // The descriptor chain used by the hardware-qualified console. Console-
        // only firmware runs this chain inline in `Console::start`; `build`
        // must enumerate identically so composite builds without classes match.
        let dma = Box::leak(Box::new([const { Dma::new() }; 4]));
        let raw = dma.as_ptr();
        let alloc = Box::leak(Box::new(UsbBusAllocator::new(Bus::new(dma))));
        let mut serial = SerialPort::new(alloc);
        let mut device = UsbDeviceBuilder::new(alloc, UsbVidPid(0x1209, 1))
            .device_class(usbd_serial::USB_CLASS_CDC)
            .strings(&[StringDescriptors::default()
                .manufacturer("weird.parts")
                .product("ch32-pico")
                .serial_number("A1B2C3D400000004")])
            .unwrap()
            .max_packet_size_0(64)
            .unwrap()
            .build();
        let reference = enumerate(raw, &mut || {
            device.poll(&mut [&mut serial]);
        });

        let dma = Box::leak(Box::new([const { Dma::new() }; 4]));
        let raw = dma.as_ptr();
        let alloc = Box::leak(Box::new(UsbBusAllocator::new(Bus::new(dma))));
        let mut built = build(alloc, &identity(), Classes::NONE, &[]);
        let ours = enumerate(raw, &mut || {
            built.poll();
        });
        assert_eq!(ours, reference);
        assert!(built.configured());
        let (device, config) = ours;
        assert_eq!(&device[4..7], &[2, 0, 0]);
        assert_eq!(u16::from_le_bytes([device[12], device[13]]), 0x0010);
        let endpoints: Vec<u8> = split(&config)
            .iter()
            .filter(|d| d.0 == 5)
            .map(|d| d.1[2])
            .collect();
        assert_eq!(endpoints, [0x81, 0x83, 0x02]);
        assert!(!split(&config).iter().any(|d| d.0 == 11));
    }

    #[cfg(all(feature = "usb-hid", feature = "usb-midi"))]
    #[test]
    fn composite_keeps_cdc_and_1200_baud_and_offers_hid_and_midi() {
        use super::super::{
            bus::fixture::{UsbToken, event, tx_len},
            hid,
        };
        let _registers = lock();
        let reports = HidReports::KEYBOARD
            .union(HidReports::MOUSE)
            .union(HidReports::CONSUMER)
            .union(HidReports::GAMEPAD);
        let buffer = Box::leak(Box::new([0; hid::DESCRIPTOR_CAPACITY]));
        let len = hid::compose(reports, buffer);
        let descriptor: &'static [u8] = &buffer[..len];
        let dma = Box::leak(Box::new([const { Dma::new() }; 7]));
        let raw = dma.as_ptr();
        let alloc = Box::leak(Box::new(UsbBusAllocator::new(Bus::new(dma))));
        let classes = Classes {
            hid: reports,
            midi: true,
        };
        let built = std::cell::RefCell::new(build(alloc, &identity(), classes, descriptor));
        let mut poll = || {
            built.borrow_mut().poll();
        };
        let (device, config) = enumerate(raw, &mut poll);
        // Miscellaneous/IAD composite, bcdDevice naming the function set.
        assert_eq!(&device[4..7], &[0xef, 2, 1]);
        assert_eq!(u16::from_le_bytes([device[12], device[13]]), 0x011f);
        let parts = split(&config);
        let interfaces: Vec<&[u8]> = parts.iter().filter(|d| d.0 == 4).map(|d| d.1).collect();
        // (number, class, subclass): MIDI AC/MS, CDC comm/data, HID.
        let summary: Vec<(u8, u8, u8)> = interfaces.iter().map(|i| (i[2], i[5], i[6])).collect();
        assert_eq!(
            summary,
            [(0, 1, 1), (1, 1, 3), (2, 2, 2), (3, 10, 0), (4, 3, 0)]
        );
        assert_eq!(config[4], 5);
        // The AudioControl header must name the MIDIStreaming interface.
        let ac_header = parts.iter().find(|d| d.0 == 0x24).unwrap().1;
        assert_eq!((ac_header[2], ac_header[7], ac_header[8]), (1, 1, 1));
        // The CDC IAD groups interfaces 2 and 3.
        let iad = parts.iter().find(|d| d.0 == 11).unwrap().1;
        assert_eq!(&iad[2..5], &[2, 2, 2]);
        let endpoints: Vec<(u8, u8, u8)> = parts
            .iter()
            .filter(|d| d.0 == 5)
            .map(|d| (d.1[2], d.1[3], d.1[6]))
            .collect();
        assert_eq!(
            endpoints,
            [
                (0x01, 2, 0),
                (0x82, 2, 0),
                (0x83, 3, 255),
                (0x86, 2, 0),
                (0x05, 2, 0),
                (0x87, 3, 1)
            ]
        );
        let hid_class = parts.iter().find(|d| d.0 == 0x21).unwrap().1;
        assert_eq!(
            u16::from_le_bytes([hid_class[7], hid_class[8]]) as usize,
            len
        );
        assert_eq!(get(raw, &mut poll, 0x2200, 4), descriptor);
        assert!(built.borrow().configured());
        assert_eq!(built.borrow().hid_reports, reports);

        // Opening the CDC port at 1200 baud still reaches the line coding.
        control(
            raw,
            &mut poll,
            [0x21, 0x20, 0, 0, 2, 0, 7, 0],
            &[0xb0, 4, 0, 0, 0, 0, 8],
        )
        .unwrap();
        assert_eq!(built.borrow().serial.line_coding().data_rate(), 1200);

        // Keyboard LEDs arrive as SET_REPORT(Output, ID 2) with the ID prefix.
        control(raw, &mut poll, [0x21, 9, 2, 2, 4, 0, 2, 0], &[2, 0b010]).unwrap();
        assert_eq!(built.borrow().leds, 0b010);

        // An input report is the ID followed by the payload on EP7.
        let pad = hid::GamepadReport {
            buttons: 1,
            ..Default::default()
        };
        let mut report = std::vec![hid::GAMEPAD_ID];
        report.extend_from_slice(&pad.bytes());
        built
            .borrow()
            .hid
            .as_ref()
            .unwrap()
            .push_raw_input(&report)
            .unwrap();
        assert_eq!(tx_len(7), 8);
        let mut sent = [0; 8];
        unsafe {
            (*raw.add(6)).read(&mut sent);
        }
        assert_eq!(&sent[..], &report[..]);
        event(UsbToken::IN, 7, true, 0);
        poll();

        // A MIDI event packet from the host arrives on EP1.
        unsafe {
            (*raw.add(1)).write(&[0x09, 0x90, 60, 100]);
        }
        event(UsbToken::OUT, 1, true, 4);
        poll();
        let mut packet = [0; 64];
        let n = built
            .borrow_mut()
            .midi
            .as_mut()
            .unwrap()
            .read(&mut packet)
            .unwrap();
        assert_eq!(&packet[..n], &[0x09, 0x90, 60, 100]);
    }

    #[cfg(feature = "usb-hid")]
    #[test]
    fn hid_only_device_keeps_the_console_endpoints() {
        use super::super::hid;
        let _registers = lock();
        let buffer = Box::leak(Box::new([0; hid::DESCRIPTOR_CAPACITY]));
        let len = hid::compose(HidReports::GAMEPAD, buffer);
        let dma = Box::leak(Box::new([const { Dma::new() }; 7]));
        let raw = dma.as_ptr();
        let alloc = Box::leak(Box::new(UsbBusAllocator::new(Bus::new(dma))));
        let classes = Classes {
            hid: HidReports::GAMEPAD,
            midi: false,
        };
        let mut built = build(alloc, &identity(), classes, &buffer[..len]);
        let (device, config) = enumerate(raw, &mut || {
            built.poll();
        });
        assert_eq!(u16::from_le_bytes([device[12], device[13]]), 0x0108);
        let endpoints: Vec<u8> = split(&config)
            .iter()
            .filter(|d| d.0 == 5)
            .map(|d| d.1[2])
            .collect();
        assert_eq!(endpoints, [0x81, 0x83, 0x02, 0x85]);
    }
}
