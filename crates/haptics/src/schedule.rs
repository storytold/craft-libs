//! The haptics thread's loop, apart from the device so it runs in tests on any platform.

use crate::Pulse;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

pub(crate) enum Command {
    Play(Pulse),
    Stop,
}

/// Where the loop sends its work: the mouse, or a recorder in tests.
pub(crate) trait Sink {
    fn stop(&mut self);
    /// Plays `pulse`. Returns the repeats the device can't play by itself, and how long to wait
    /// after each trigger has gone out before the next, for the loop to trigger one at a time.
    fn start(&mut self, pulse: &Pulse) -> Option<(u8, Duration)>;
    /// One more playback of `pulse`, without repeats. `false` ends the repeats: the device went
    /// away or haptics were turned off.
    fn again(&mut self, pulse: &Pulse) -> bool;
}

enum Flow {
    Next(Command),
    Idle,
    Exit,
}

/// Runs commands until every sender is gone.
pub(crate) fn run(rx: &Receiver<Command>, sink: &mut impl Sink) {
    let Ok(mut command) = rx.recv() else { return };
    loop {
        let (newest, stop_skipped) = latest(command, rx);
        let flow = match newest {
            Command::Stop => {
                sink.stop();
                Flow::Idle
            }
            Command::Play(pulse) => {
                // The pulse may not play (a waveform the mouse doesn't list, haptics turned off),
                // so a stop it overtook still goes first.
                if stop_skipped {
                    sink.stop();
                }
                match sink.start(&pulse) {
                    Some((repeats, period)) => repeat(rx, sink, &pulse, repeats, period),
                    None => Flow::Idle,
                }
            }
        };
        command = match flow {
            Flow::Next(next) => next,
            Flow::Idle => match rx.recv() {
                Ok(next) => next,
                Err(_) => return,
            },
            Flow::Exit => return,
        };
    }
}

/// The newest of the commands waiting, so a burst of pulses never plays late, and whether a stop
/// was passed over on the way.
fn latest(mut command: Command, rx: &Receiver<Command>) -> (Command, bool) {
    let mut stop_skipped = false;
    while let Ok(newer) = rx.try_recv() {
        stop_skipped |= matches!(command, Command::Stop);
        command = newer;
    }
    (command, stop_skipped)
}

/// Triggers `pulse` again `repeats` times, each a full `period` after the previous trigger has gone
/// out, so a slow send (a mouse slow to wake) never brings two playbacks closer than a period.
/// Any new command ends the repeats.
fn repeat(rx: &Receiver<Command>, sink: &mut impl Sink, pulse: &Pulse, repeats: u8, period: Duration) -> Flow {
    let mut due = Instant::now().checked_add(period);
    for _ in 0..repeats {
        // A period too long to count to never comes: wait for the next command instead.
        let Some(at) = due else {
            return rx.recv().map_or(Flow::Exit, Flow::Next);
        };
        match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
            Ok(command) => return Flow::Next(command),
            Err(RecvTimeoutError::Disconnected) => return Flow::Exit,
            Err(RecvTimeoutError::Timeout) => {
                if !sink.again(pulse) {
                    return Flow::Idle;
                }
                due = Instant::now().checked_add(period);
            }
        }
    }
    Flow::Idle
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Waveform;
    use std::sync::mpsc::{Sender, channel};

    #[derive(Debug, PartialEq)]
    enum Event {
        Stop,
        Start(Waveform),
        Again(Waveform),
    }

    /// Records what the loop asks for; `by_hand` is what `start` returns.
    struct Recorder {
        events: Sender<Event>,
        by_hand: Option<(u8, Duration)>,
    }

    impl Sink for Recorder {
        fn stop(&mut self) {
            let _ = self.events.send(Event::Stop);
        }
        fn start(&mut self, pulse: &Pulse) -> Option<(u8, Duration)> {
            let _ = self.events.send(Event::Start(pulse.waveform));
            self.by_hand
        }
        fn again(&mut self, pulse: &Pulse) -> bool {
            let _ = self.events.send(Event::Again(pulse.waveform));
            true
        }
    }

    /// Runs the loop over `commands`, already queued, until they run out.
    fn run_queued(commands: Vec<Command>) -> Vec<Event> {
        let (tx, rx) = channel();
        for command in commands {
            let _ = tx.send(command);
        }
        drop(tx);
        let (events, recorded) = channel();
        run(&rx, &mut Recorder { events, by_hand: None });
        recorded.try_iter().collect()
    }

    #[test]
    fn a_burst_plays_only_its_newest_pulse() {
        let events = run_queued(vec![Command::Play(Waveform::Step.into()), Command::Play(Waveform::Error.into())]);
        assert_eq!(events, vec![Event::Start(Waveform::Error)]);
    }

    #[test]
    fn a_stop_overtaken_by_a_newer_pulse_is_still_sent() {
        let events = run_queued(vec![Command::Play(Waveform::Step.into()), Command::Stop, Command::Play(Waveform::Error.into())]);
        assert_eq!(events, vec![Event::Stop, Event::Start(Waveform::Error)]);
    }

    #[test]
    fn repeats_the_device_cannot_play_are_triggered_one_by_one() {
        let (tx, rx) = channel();
        let (events, recorded) = channel();
        let worker = std::thread::spawn(move || run(&rx, &mut Recorder { events, by_hand: Some((3, Duration::from_millis(1))) }));
        let _ = tx.send(Command::Play(Waveform::Step.into()));
        let mut seen = Vec::new();
        while seen.len() < 4 {
            match recorded.recv_timeout(Duration::from_secs(10)) {
                Ok(event) => seen.push(event),
                Err(_) => break,
            }
        }
        drop(tx);
        assert!(worker.join().is_ok());
        let agains = seen.iter().filter(|e| **e == Event::Again(Waveform::Step)).count();
        assert_eq!((seen.first(), agains), (Some(&Event::Start(Waveform::Step)), 3));
    }

    /// A device whose repeat triggers take `slow` to go out; records when each began and ended.
    struct Slow {
        slow: Duration,
        sends: Vec<(Instant, Instant)>,
    }

    impl Sink for Slow {
        fn stop(&mut self) {}
        fn start(&mut self, _: &Pulse) -> Option<(u8, Duration)> {
            None
        }
        fn again(&mut self, _: &Pulse) -> bool {
            let began = Instant::now();
            std::thread::sleep(self.slow);
            self.sends.push((began, Instant::now()));
            true
        }
    }

    #[test]
    fn a_slow_send_never_brings_the_next_repeat_closer_than_a_period() {
        let period = Duration::from_millis(40);
        let (_tx, rx) = channel();
        let mut sink = Slow { slow: Duration::from_millis(30), sends: Vec::new() };
        let flow = repeat(&rx, &mut sink, &Waveform::Step.into(), 3, period);
        assert!(matches!(flow, Flow::Idle));
        assert_eq!(sink.sends.len(), 3);
        for pair in sink.sends.windows(2) {
            assert!(pair[1].0.duration_since(pair[0].1) >= period);
        }
    }

    #[test]
    fn a_stop_ends_repeats_in_progress() {
        let (tx, rx) = channel();
        let (events, recorded) = channel();
        let worker = std::thread::spawn(move || run(&rx, &mut Recorder { events, by_hand: Some((5, Duration::from_secs(60))) }));
        let _ = tx.send(Command::Play(Waveform::Step.into()));
        assert_eq!(recorded.recv_timeout(Duration::from_secs(10)), Ok(Event::Start(Waveform::Step)));
        let _ = tx.send(Command::Stop);
        assert_eq!(recorded.recv_timeout(Duration::from_secs(10)), Ok(Event::Stop));
        drop(tx);
        assert!(worker.join().is_ok());
        assert!(recorded.try_iter().all(|event| !matches!(event, Event::Again(_))));
    }
}
