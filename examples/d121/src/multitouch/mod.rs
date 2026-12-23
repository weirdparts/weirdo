//! Small application renderer shared with the desktop regression tests.
pub mod telemetry;

pub use weird_gt911::Contacts;
use weird_hal::embedded_graphics_core::{
    draw_target::DrawTarget,
    geometry::{Point, Size},
    pixelcolor::{Rgb565, RgbColor},
    primitives::Rectangle,
};

/// Marker state for the two physical framebuffers. Commit history only after
/// presentation completes, so failed or cancelled waits never advance it.
pub struct Scene {
    current: Contacts,
    previous: [Contacts; 2],
    back: bool,
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Scene {
    #[inline]
    pub fn new() -> Self {
        Self {
            current: Contacts::default(),
            previous: [Contacts::default(); 2],
            back: true,
        }
    }

    #[inline]
    pub fn contacts(&self) -> &Contacts {
        &self.current
    }

    #[inline]
    pub fn update(&mut self, contacts: Contacts) {
        self.current = contacts;
    }

    #[inline]
    pub fn draw<D: DrawTarget<Color = Rgb565>>(&self, target: &mut D) -> Result<(), D::Error> {
        render(
            target,
            &self.previous[usize::from(self.back)],
            &self.current,
        )
    }

    #[inline]
    pub fn presented(&mut self) {
        self.previous[usize::from(self.back)] = self.current;
        self.back = !self.back;
    }
}

/// Erase every old marker before drawing any new marker, including overlaps.
/// `previous` must describe the physical back buffer being updated.
pub fn render<D: DrawTarget<Color = Rgb565>>(
    target: &mut D,
    previous: &Contacts,
    current: &Contacts,
) -> Result<(), D::Error> {
    for &(contacts, erase) in &[(previous, true), (current, false)] {
        for contact in contacts.iter() {
            let at = Point::new(i32::from(contact.x()), i32::from(contact.y()));
            let color = if erase {
                Rgb565::BLUE
            } else {
                // Color follows the controller's tracking ID, not report order.
                [
                    Rgb565::YELLOW,
                    Rgb565::CYAN,
                    Rgb565::MAGENTA,
                    Rgb565::GREEN,
                    Rgb565::RED,
                ][usize::from(contact.id()) % 5]
            };
            target.fill_solid(
                &Rectangle::new(at - Point::new(12, 12), Size::new(25, 25)),
                color,
            )?;
        }
    }
    Ok(())
}
