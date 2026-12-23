#![no_std]
#![forbid(unsafe_code)]
//! One drawing function for the D121-sized framebuffer and desktop simulator.
//! This example uses fixed 480 x 272 coordinates; the HAL has no fixed size.

use embedded_graphics::{
    mono_font::{
        MonoTextStyle,
        ascii::{FONT_6X10, FONT_10X20},
    },
    pixelcolor::Rgb565,
    prelude::*,
    primitives::{Circle, Line, PrimitiveStyle, Rectangle},
    text::{Baseline, Text},
};

/// Width of this example scene in pixels.
pub const WIDTH: u32 = 480;
/// Height of this example scene in pixels.
pub const HEIGHT: u32 = 272;

/// Draw the same scene on any RGB565 target, without allocation or an executor.
pub fn draw<D: DrawTarget<Color = Rgb565>>(target: &mut D) -> Result<(), D::Error> {
    let background = Rgb565::new(2, 5, 5);
    let ink = Rgb565::new(28, 59, 27);
    let muted = Rgb565::new(14, 33, 16);
    let accent = Rgb565::new(24, 60, 8);
    target.clear(background)?;
    Text::with_baseline(
        "weird.parts",
        Point::new(24, 20),
        MonoTextStyle::new(&FONT_10X20, ink),
        Baseline::Top,
    )
    .draw(target)?;
    Text::with_baseline(
        "GRAPHICS / 001",
        Point::new(350, 26),
        MonoTextStyle::new(&FONT_6X10, accent),
        Baseline::Top,
    )
    .draw(target)?;
    Line::new(Point::new(24, 56), Point::new(455, 56))
        .into_styled(PrimitiveStyle::with_stroke(muted, 1))
        .draw(target)?;
    Text::with_baseline(
        "One scene. Any DrawTarget.",
        Point::new(24, 78),
        MonoTextStyle::new(&FONT_10X20, ink),
        Baseline::Top,
    )
    .draw(target)?;
    Text::with_baseline(
        "RGB565  /  480 x 272  /  no_std",
        Point::new(24, 110),
        MonoTextStyle::new(&FONT_6X10, muted),
        Baseline::Top,
    )
    .draw(target)?;
    for (index, color) in [Rgb565::RED, Rgb565::GREEN, Rgb565::BLUE, accent, ink]
        .into_iter()
        .enumerate()
    {
        Rectangle::new(Point::new(24 + index as i32 * 53, 148), Size::new(45, 48))
            .into_styled(PrimitiveStyle::with_fill(color))
            .draw(target)?;
    }
    Circle::new(Point::new(352, 134), 72)
        .into_styled(PrimitiveStyle::with_stroke(accent, 3))
        .draw(target)?;
    Circle::new(Point::new(375, 157), 26)
        .into_styled(PrimitiveStyle::with_fill(accent))
        .draw(target)?;
    Line::new(Point::new(24, 224), Point::new(455, 224))
        .into_styled(PrimitiveStyle::with_stroke(muted, 1))
        .draw(target)?;
    Text::with_baseline(
        "CPU framebuffer + embedded-graphics",
        Point::new(24, 243),
        MonoTextStyle::new(&FONT_6X10, ink),
        Baseline::Top,
    )
    .draw(target)?;
    Ok(())
}
