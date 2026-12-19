//! A silent BLE read leaves the current command outstanding. Registration and status
//! may keep reading it, but a different command must never inherit its late reply.
use crate::{ESC_STATUS, MachineError};

#[derive(Default)]
pub(super) struct Reply {
    status: bool,
    waiting: bool,
}

impl Reply {
    pub(super) fn start(&mut self, data: &[u8]) -> Result<(), MachineError> {
        if self.waiting {
            return Err(MachineError::Transport("Bluetooth LE cutter reply still pending. Reconnect before sending another command.".into()));
        }
        self.status = data == ESC_STATUS.as_bytes();
        Ok(())
    }

    pub(super) fn received(&mut self, n: usize) {
        self.waiting = n == 0;
    }

    pub(super) fn status_pending(&self) -> bool {
        self.status && self.waiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeviceStatus, MockTransport, Transport, query_status};

    #[derive(Default)]
    struct Delayed {
        link: MockTransport,
        reply: Reply,
    }
    impl Transport for Delayed {
        fn describe(&self) -> String {
            "delayed BLE".into()
        }
        fn write(&mut self, data: &[u8]) -> Result<usize, MachineError> {
            self.reply.start(data)?;
            self.link.write(data)
        }
        fn status_pending(&self) -> bool {
            self.reply.status_pending()
        }
        fn read(&mut self, buf: &mut [u8]) -> Result<usize, MachineError> {
            let n = self.link.read(buf)?;
            self.reply.received(n);
            Ok(n)
        }
    }

    #[test]
    fn silence_continues_the_same_status_query_but_blocks_unrelated_writes() {
        let mut t = Delayed { link: MockTransport::with_replies(&[b"", b"1\x03", b"0\x03"]), ..Default::default() };
        assert!(matches!(query_status(&mut t).unwrap(), DeviceStatus::Unknown(_)));
        assert!(t.write(b"FG\x03").is_err());
        assert_eq!(query_status(&mut t).unwrap(), DeviceStatus::Moving);
        assert_eq!(t.link.written, ESC_STATUS.as_bytes());
        assert_eq!(query_status(&mut t).unwrap(), DeviceStatus::Ready);
        assert_eq!(t.link.written.len(), 2 * ESC_STATUS.len());
    }

    #[test]
    fn delayed_registration_can_finish_without_allowing_a_status_query_in_between() {
        let mut t = Delayed { link: MockTransport::with_replies(&[b"", b"0\x03"]), ..Default::default() };
        t.write(b"registration").unwrap();
        let mut buf = [0; 16];
        assert_eq!(t.read(&mut buf).unwrap(), 0);
        assert!(query_status(&mut t).is_err());
        assert_eq!(t.read(&mut buf).unwrap(), 2);
        assert_eq!(&buf[..2], b"0\x03");
        assert!(t.write(b"next").is_ok());
    }
}
