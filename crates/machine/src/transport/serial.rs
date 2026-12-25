//! Serial / USB-CDC transport (behind the `serial` feature): tty/COM devices
//! — Grbl/Marlin boards, many sign plotters, Graphtec CE serial ports — and
//! Bluetooth cutters once OS pairing exposes an RFCOMM port.

use std::io::{Read as _, Write as _};
use std::time::{Duration, Instant};

use super::{DEFAULT_TIMEOUT, Transport};
use crate::MachineError;

/// How long a write waits without the port taking a byte, so that a cutter which holds the
/// sender off while it works does not end the job.
const STALL_LIMIT: Duration = Duration::from_secs(120);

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
        Ok(SerialTransport { port, name: format!("serial:{path}@{baud}") })
    }
}

impl Transport for SerialTransport {
    fn write(&mut self, data: &[u8]) -> Result<usize, MachineError> {
        let mut rest = data;
        let mut progress = Instant::now();
        while !rest.is_empty() {
            match self.port.write(rest) {
                Ok(n) if n > 0 => {
                    rest = rest.get(n..).unwrap_or_default();
                    progress = Instant::now();
                    continue;
                }
                Ok(_) => std::thread::sleep(Duration::from_millis(10)),
                // Held off by flow control: the port's timeout is shorter than a long cut.
                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock) => {}
                Err(e) => return Err(MachineError::Transport(format!("{}: {e}", self.name))),
            }
            if progress.elapsed() >= STALL_LIMIT {
                return Err(MachineError::Transport(format!("{}: the device took no data for {} s", self.name, STALL_LIMIT.as_secs())));
            }
        }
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
