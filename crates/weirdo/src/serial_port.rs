//! Serial opening policy shared by the CLI and hardware acceptance tools.
#[cfg(any(target_os = "linux", target_os = "macos"))]
use anyhow::ensure;
use anyhow::{Context, Result};
use serialport::SerialPort;
use std::time::Duration;

/// Open a binary console without intentionally pulsing reset lines.
/// On macOS/Linux, also disable OS hang-up-on-close. Driver open-time line
/// glitches are outside this guarantee and require board-specific qualification.
pub fn open(path: &str, baud: u32) -> Result<Box<dyn SerialPort>> {
    let builder = serialport::new(path, baud)
        .timeout(Duration::from_millis(100))
        .flow_control(serialport::FlowControl::None)
        .preserve_dtr_on_open();
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    let port: Box<dyn SerialPort> = {
        let mut native = builder
            .open_native()
            .with_context(|| format!("opening {path}"))?;
        preserve_control_lines(&native).context("disabling serial hang-up on close")?;
        // macOS represents IOSSIOSPEED rates with a placeholder in termios.
        // tcsetattr can restore that placeholder speed, so reapply the actual
        // requested rate through serialport after changing terminal flags.
        native
            .set_baud_rate(baud)
            .context("restoring serial baud rate")?;
        Box::new(native)
    };
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let port = builder.open().with_context(|| format!("opening {path}"))?;
    // Leave DTR/RTS under the existing driver state. Explicitly deasserting DTR
    // on the Q343 resets its application during serial reopen. Reset sequences
    // belong to qualified board-specific policy, not generic port opening.
    Ok(port)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn preserve_control_lines(port: &serialport::TTYPort) -> Result<()> {
    use rustix::termios::{ControlModes, OptionalActions, tcgetattr, tcsetattr};
    use std::os::fd::{AsRawFd, BorrowedFd};
    // SAFETY: port owns this descriptor for the complete borrow. No ownership
    // is transferred and no descriptor is stored after this function returns.
    let fd = unsafe { BorrowedFd::borrow_raw(port.as_raw_fd()) };
    let mut settings = tcgetattr(fd)?;
    if settings.control_modes.contains(ControlModes::HUPCL) {
        settings.control_modes.remove(ControlModes::HUPCL);
        tcsetattr(fd, OptionalActions::Now, &settings)?;
        ensure!(
            !tcgetattr(fd)?.control_modes.contains(ControlModes::HUPCL),
            "serial driver retained HUPCL"
        );
    }
    Ok(())
}
#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    #[test]
    fn hangup_disabled_without_changing_other_terminal_modes() -> Result<()> {
        use rustix::termios::{ControlModes, OptionalActions, tcgetattr, tcsetattr};
        use std::os::fd::{AsRawFd, BorrowedFd};
        let (_master, slave) = serialport::TTYPort::pair()?;
        // SAFETY: slave owns the descriptor until after the final read-back.
        let fd = unsafe { BorrowedFd::borrow_raw(slave.as_raw_fd()) };
        let mut before = tcgetattr(fd)?;
        before.control_modes.insert(ControlModes::HUPCL);
        tcsetattr(fd, OptionalActions::Now, &before)?;
        let before = tcgetattr(fd)?;
        preserve_control_lines(&slave)?;
        let after = tcgetattr(fd)?;
        assert_eq!(
            after.control_modes,
            before.control_modes - ControlModes::HUPCL
        );
        assert_eq!(after.input_modes, before.input_modes);
        assert_eq!(after.output_modes, before.output_modes);
        assert_eq!(after.local_modes, before.local_modes);
        preserve_control_lines(&slave)?;
        Ok(())
    }
}
