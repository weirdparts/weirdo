//! Desktop preview of the actual HAL framebuffer, with an upstream reference.
#[cfg(test)]
mod multitouch_tests;

use embedded_graphics::{
    pixelcolor::{Rgb565, raw::RawU16},
    prelude::*,
};
use embedded_graphics_simulator::{OutputSettingsBuilder, SimulatorDisplay};
use std::{error::Error, path::PathBuf};
use weird_hal::framebuffer::{Rgb565Framebuffer, Rgb565Layout};
use weird_hal_graphics_scene::{HEIGHT, WIDTH};

fn render() -> SimulatorDisplay<Rgb565> {
    let layout = Rgb565Layout::new(WIDTH, HEIGHT, WIDTH as usize).unwrap();
    // Allocation is a desktop choice. The HAL only needs an exclusive slice.
    let mut storage = vec![0; layout.required_words()];
    let mut frame = Rgb565Framebuffer::new(layout, &mut storage).unwrap();
    weird_hal_graphics_scene::draw(&mut frame).unwrap();

    let mut actual = SimulatorDisplay::new(Size::new(WIDTH, HEIGHT));
    actual
        .fill_contiguous(
            &actual.bounding_box(),
            frame
                .words()
                .iter()
                .map(|&word| Rgb565::from(RawU16::new(word))),
        )
        .unwrap();

    // Compare independently rendered targets, rather than comparing two copies
    // of our framebuffer implementation. This also catches RGB565 conversion.
    let mut reference = SimulatorDisplay::new(Size::new(WIDTH, HEIGHT));
    weird_hal_graphics_scene::draw(&mut reference).unwrap();
    for point in reference.bounding_box().points() {
        assert_eq!(
            actual.get_pixel(point),
            reference.get_pixel(point),
            "pixel mismatch at {point:?}"
        );
    }
    println!("PASS: {WIDTH} x {HEIGHT} framebuffer matches upstream simulator pixel for pixel");
    actual
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args_os().skip(1);
    let mut output = None;
    let mut window = false;
    while let Some(arg) = args.next() {
        if arg == "--output" {
            output = Some(PathBuf::from(
                args.next().ok_or("--output needs a PNG path")?,
            ));
        } else if arg == "--window" {
            window = true;
        } else {
            return Err("usage: graphics-simulator [--output path.png] [--window]".into());
        }
    }
    #[cfg(not(feature = "window"))]
    if window {
        return Err("--window requires building with --features window and SDL2 installed".into());
    }

    let display = render();
    let settings = OutputSettingsBuilder::new().scale(1).build();
    if let Some(path) = output {
        display.to_rgb_output_image(&settings).save_png(&path)?;
        println!("Saved {}", path.display());
    }
    #[cfg(feature = "window")]
    if window {
        embedded_graphics_simulator::Window::new("weird-hal / RGB565 framebuffer", &settings)
            .show_static(&display);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use embedded_graphics::primitives::Rectangle;

    #[test]
    fn demo_matches_upstream() {
        render();
    }

    #[test]
    fn clipped_fills_match_upstream_and_preserve_padding() {
        let layout = Rgb565Layout::new(4, 3, 6).unwrap();
        for y in -4..5 {
            for x in -5..6 {
                for height in 0..6 {
                    for width in 0..7 {
                        let area = Rectangle::new(Point::new(x, y), Size::new(width, height));
                        for solid in [false, true] {
                            let mut words = [0xa55a; 20];
                            let mut frame = Rgb565Framebuffer::new(layout, &mut words).unwrap();
                            let mut reference = SimulatorDisplay::new(Size::new(4, 3));
                            frame.clear(Rgb565::BLACK).unwrap();
                            reference.clear(Rgb565::BLACK).unwrap();
                            if solid {
                                frame.fill_solid(&area, Rgb565::RED).unwrap();
                                reference.fill_solid(&area, Rgb565::RED).unwrap();
                            } else {
                                // Deliberately short on some rectangles, too.
                                let colors = (1..=17).map(|n| Rgb565::from(RawU16::new(n * 127)));
                                frame.fill_contiguous(&area, colors.clone()).unwrap();
                                reference.fill_contiguous(&area, colors).unwrap();
                            }
                            for point in reference.bounding_box().points() {
                                let actual = frame.row(point.y as u32).unwrap()[point.x as usize];
                                assert_eq!(
                                    actual,
                                    reference.get_pixel(point).into_storage(),
                                    "{area:?} at {point:?}, solid={solid}"
                                );
                            }
                            for row in frame.words().chunks_exact(6) {
                                assert_eq!(&row[4..], &[0xa55a; 2]);
                            }
                            assert_eq!(&words[18..], &[0xa55a; 2]);
                        }
                    }
                }
            }
        }
    }
}
