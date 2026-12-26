//! Which steps change an output bit that nobody writes.
pub static STEP: u8 = 0;
pub static mut DONE: u8 = 0;
pub static mut A: u8 = 0;
pub static mut B: u8 = 0;
pub static mut C: u8 = 0;
fn sync(to: u8) {
    DONE = to;
    while STEP != to {}
}
fn main() {
    let mut test: u8 = 0;
    loop {
        // The pins are low here.
        IO0.set_input();
        IO1.set_input();
        IO0.set_low();
        IO1.set_low();
        A = sfr::read(sfr::PORT_IO);
        sync(1);
        // Now they are high.
        delay_us(5);
        if test == 1 {
            sfr::write(sfr::PORT_DIR, 0x0c);
        } else if test == 2 {
            IO1.set_low();
        } else if test == 3 {
            IO0.set_low();
        } else if test == 4 {
            IO1.set_input();
        } else if test == 5 {
            IO0.set_input();
        }
        delay_us(5);
        B = sfr::read(sfr::PORT_IO);
        sync(2);
        // And low again.
        delay_us(5);
        C = sfr::read(sfr::PORT_IO);
        sfr::write(sfr::PORT_DIR, 0);
        sync(3);
        test += 1;
    }
}
