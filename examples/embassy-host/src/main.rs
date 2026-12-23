//! Host-only integration smoke test. No serial ports or hardware are accessed.

use core::convert::Infallible;
use weird_hal::embedded_hal::digital::{ErrorType, OutputPin};
use weird_hal::time::{Delay, Instant};
use weird_hal_portable_example::pulse;

#[derive(Default)]
struct SimulatedLed {
    high: bool,
    edges: usize,
}

impl ErrorType for SimulatedLed {
    type Error = Infallible;
}

impl OutputPin for SimulatedLed {
    fn set_high(&mut self) -> Result<(), Self::Error> {
        assert!(!self.high, "expected alternating pin states");
        self.high = true;
        self.edges += 1;
        println!("simulated LED: on");
        Ok(())
    }

    fn set_low(&mut self) -> Result<(), Self::Error> {
        assert!(self.high, "expected alternating pin states");
        self.high = false;
        self.edges += 1;
        println!("simulated LED: off");
        Ok(())
    }
}

#[embassy_executor::main]
async fn main(_spawner: embassy_executor::Spawner) {
    let mut led = SimulatedLed::default();
    let mut delay = Delay;
    let start = Instant::now();

    for _ in 0..3 {
        pulse(&mut led, &mut delay, 10).await.unwrap();
    }

    assert_eq!(led.edges, 6);
    assert!(!led.high);
    assert!(start.elapsed().as_millis() >= 60);
    println!("Embassy smoke test passed: three pulses, six timed waits.");

    // The Embassy executor otherwise waits forever after its main task returns.
    // This finite host demo exits successfully once its assertions pass.
    std::process::exit(0);
}
