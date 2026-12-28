//! Serial / USB-CDC transport (behind the `serial` feature): tty/COM devices
//! — Grbl/Marlin boards, many sign plotters, Graphtec CE serial ports — and
//! Bluetooth cutters once OS pairing exposes an RFCOMM port.

use std::io::Read as _;
use std::time::{Duration, Instant};

use super::{DEFAULT_TIMEOUT, Transport};
use crate::MachineError;

/// How long a write waits without the port taking a byte, so that a cutter which holds the
/// sender off while it works does not end the job.
const STALL_LIMIT: Duration = Duration::from_secs(120);

/// How much goes to the port at once. A tty write blocks until all of it is queued, so a long one
/// would not come back from a device that holds the sender off.
const CHUNK: usize = 256;

/// Writes all of `data`, giving up after `stall` without the port taking a byte. With no `stall`,
/// the port's first timeout is the error.
fn write_through<W: std::io::Write + ?Sized>(port: &mut W, data: &[u8], stall: Duration) -> std::io::Result<()> {
    use std::io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    let mut rest = data;
    let mut progress = Instant::now();
    while !rest.is_empty() {
        match port.write(rest.get(..CHUNK).unwrap_or(rest)) {
            Ok(n) if n > 0 => {
                rest = rest.get(n..).unwrap_or_default();
                progress = Instant::now();
                continue;
            }
            Ok(_) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) if e.kind() == Interrupted => continue,
            // Held off by flow control: the port's timeout is shorter than a long cut.
            Err(e) if !stall.is_zero() && matches!(e.kind(), TimedOut | WouldBlock) => {}
            Err(e) => return Err(e),
        }
        if progress.elapsed() >= stall {
            return Err(std::io::Error::new(TimedOut, format!("the device took no data for {} s", stall.as_secs())));
        }
    }
    Ok(())
}

/// Who tells the sender to wait while the device's buffer is full.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SerialFlow {
    /// Nobody; the driver sends at the line's speed.
    #[default]
    None,
    /// The RTS and CTS lines.
    Hardware,
    /// XON and XOFF bytes.
    Software,
}

pub struct SerialTransport {
    port: Box<dyn serialport::SerialPort>,
    name: String,
    stall: Duration,
}

impl SerialTransport {
    pub fn open(path: &str, baud: u32) -> Result<Self, MachineError> {
        Self::open_with(path, baud, SerialFlow::None)
    }

    /// [`Self::open`] with flow control, which the device has to be set to as well.
    pub fn open_with(path: &str, baud: u32, flow: SerialFlow) -> Result<Self, MachineError> {
        let control = match flow {
            SerialFlow::None => serialport::FlowControl::None,
            SerialFlow::Hardware => serialport::FlowControl::Hardware,
            SerialFlow::Software => serialport::FlowControl::Software,
        };
        let mut port = serialport::new(path, baud)
            .timeout(DEFAULT_TIMEOUT)
            .flow_control(control)
            // Windows leaves DTR low unless asked, and some adapters wait for it.
            .dtr_on_open(true)
            .open()
            .map_err(|e| MachineError::Transport(format!("open {path}: {e}")))?;
        // Windows also drops RTS when it does not do the flow control.
        if flow != SerialFlow::Hardware {
            let _ = port.write_request_to_send(true);
        }
        // With nobody to hold the sender off, a write that times out is a fault. Reporting it at once
        // also keeps the stop and tool-off commands of a G-code device from waiting.
        let stall = if flow == SerialFlow::None { Duration::ZERO } else { STALL_LIMIT };
        Ok(SerialTransport { port, name: format!("serial:{path}@{baud}"), stall })
    }
}

impl Transport for SerialTransport {
    fn write(&mut self, data: &[u8]) -> Result<usize, MachineError> {
        write_through(&mut *self.port, data, self.stall).map_err(|e| MachineError::Transport(format!("{}: {e}", self.name)))?;
        Ok(data.len())
    }

    fn read(&mut self, buf: &mut [u8]) -> Result<usize, MachineError> {
        match self.port.read(buf) {
            Ok(n) => Ok(n),
            // No reply within the timeout reads as "nothing".
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(0),
            Err(e) => Err(MachineError::Transport(format!("{}: {e}", self.name))),
        }
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, MachineError> {
        self.port.set_timeout(timeout).map_err(|e| MachineError::Transport(format!("{}: {e}", self.name)))?;
        let n = self.read(buf);
        let _ = self.port.set_timeout(DEFAULT_TIMEOUT);
        n
    }

    fn describe(&self) -> String {
        self.name.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Takes `room` bytes, at most three at a time, then nothing.
    struct Slow {
        taken: Vec<u8>,
        room: usize,
    }

    impl std::io::Write for Slow {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            let n = data.len().min(3).min(self.room);
            if n == 0 {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            self.room -= n;
            self.taken.extend(data.iter().take(n));
            Ok(n)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_write_sends_every_piece_and_gives_up_when_nothing_moves() {
        let mut port = Slow { taken: Vec::new(), room: 8 };
        assert!(write_through(&mut port, b"PD100,0;", Duration::ZERO).is_ok());
        assert_eq!(port.taken, b"PD100,0;");
        let stalled = write_through(&mut port, b"PU;", Duration::ZERO);
        assert!(matches!(stalled, Err(e) if e.kind() == std::io::ErrorKind::TimedOut));
    }
}
