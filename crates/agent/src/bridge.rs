//! The bridge to the open window.
//!
//! The agent runs on threads of its own and must not touch the document (it lives on the UI
//! thread). Every tool call becomes a request the UI thread answers with the app's
//! [`AgentTools`] in [`Bridge::serve`], confined to the agent folders the app passes there; the
//! answer comes back on the request's channel.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use craft_mcp::roots::Roots;
use serde_json::Value;

use crate::tools::{AgentTools, ToolResult, Wanted};

/// What the agent asks of the window.
enum Ask {
    Tools,
    Call { name: String, args: Value },
}

/// The window's answer.
enum Answer {
    Tools(Vec<Value>),
    Result(ToolResult),
}

/// One request from the agent's threads, waiting for the UI thread.
struct Pending {
    ask: Ask,
    reply: Sender<Answer>,
    /// The agent gives up waiting then: a request still queued at that point runs nothing.
    deadline: Instant,
    wanted: Wanted,
}

/// The UI side: the requests the agent's threads wait for.
pub struct Bridge {
    calls: Receiver<Pending>,
}

/// The agent side: sends requests and waits for their answers.
#[derive(Clone)]
pub struct Remote {
    tx: Sender<Pending>,
    /// Wakes the window, which is idle between frames while the agent waits for an answer.
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// A fresh pair: the UI keeps the bridge, the agent keeps the remote.
pub fn pair(wake: Arc<dyn Fn() + Send + Sync>) -> (Bridge, Remote) {
    let (tx, rx) = channel();
    (Bridge { calls: rx }, Remote { tx, wake })
}

impl Bridge {
    /// Answer every request waiting now with `tools`, each call confined to `roots` (the agent
    /// folders); how many were answered. Call it every frame while the agent works.
    pub fn serve(&self, tools: &mut dyn AgentTools, roots: &Roots) -> usize {
        let mut n = 0;
        while let Ok(pending) = self.calls.try_recv() {
            answer(pending, tools, roots);
            n += 1;
        }
        n
    }

    /// [`serve`](Self::serve) for an app whose tools wait for its window themselves (they post work
    /// to the UI thread and wait for its answer), so they run on a thread of the app's own: waits up
    /// to `timeout` for a request, then answers it and every other one waiting. `None` once the agent
    /// side is gone (every [`Remote`] dropped): nothing more will come.
    pub fn serve_wait(&self, tools: &mut dyn AgentTools, roots: &Roots, timeout: Duration) -> Option<usize> {
        match self.calls.recv_timeout(timeout) {
            Ok(pending) => {
                answer(pending, tools, roots);
                Some(1 + self.serve(tools, roots))
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Some(0),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => None,
        }
    }
}

/// Answer one request with `tools`, a call confined to `roots`.
fn answer(pending: Pending, tools: &mut dyn AgentTools, roots: &Roots) {
    // A call whose turn was stopped or ended, or whose agent stopped waiting, changes nothing.
    let stale = Instant::now() >= pending.deadline || !(pending.wanted)();
    let answer = match pending.ask {
        Ask::Tools => Answer::Tools(tools.tools()),
        Ask::Call { .. } if stale => {
            Answer::Result(ToolResult::error("Not run: the turn ended, or the read-only mode came on, before the window got to it"))
        }
        Ask::Call { name, args } => Answer::Result(tools.call_while(&name, &args, roots, &pending.wanted)),
    };
    // The agent may have stopped waiting (Stop, a time-out): nothing to tell then.
    let _ = pending.reply.send(answer);
}

impl Remote {
    /// How long one request waits for the window before giving up.
    const WAIT: Duration = Duration::from_secs(600);

    fn ask(&self, ask: Ask, wanted: Wanted) -> Result<Answer, String> {
        let (reply, answer) = channel();
        self.tx.send(Pending { ask, reply, deadline: Instant::now() + Self::WAIT, wanted }).map_err(|_| "the window closed".to_string())?;
        (self.wake)();
        answer.recv_timeout(Self::WAIT).map_err(|_| "the window did not answer in time".to_string())
    }

    /// The app's tools, as MCP lists them.
    pub fn tools(&self) -> Result<Vec<Value>, String> {
        match self.ask(Ask::Tools, Arc::new(|| true))? {
            Answer::Tools(t) => Ok(t),
            Answer::Result(r) => Err(r.joined_text()),
        }
    }

    /// Run one of the app's tools in the window.
    pub fn call(&self, name: &str, args: &Value) -> ToolResult {
        self.call_while(name, args, Arc::new(|| true))
    }

    /// Run one of the app's tools in the window, unless `wanted` says no when the window gets to it
    /// (the turn that asked was stopped or is over): a call that has not started then runs nothing.
    /// The tool gets `wanted` too ([`AgentTools::call_while`]).
    pub fn call_while(&self, name: &str, args: &Value, wanted: Wanted) -> ToolResult {
        match self.ask(Ask::Call { name: name.to_string(), args: args.clone() }, wanted) {
            Ok(Answer::Result(r)) => r,
            Ok(Answer::Tools(_)) => ToolResult::error("the window answered another request"),
            Err(e) => ToolResult::error(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Tools that remember the roots of each call.
    struct Seen(Vec<(String, Vec<std::path::PathBuf>)>);

    impl AgentTools for Seen {
        fn tools(&mut self) -> Vec<Value> {
            vec![json!({"name": "make"})]
        }

        fn call(&mut self, name: &str, _args: &Value, roots: &Roots) -> ToolResult {
            self.0.push((name.to_string(), roots.write().to_vec()));
            ToolResult::text("made")
        }
    }

    #[test]
    fn a_call_runs_in_the_window_inside_the_roots_it_is_given() {
        let dir = std::env::temp_dir().join(format!("craft-agent-bridge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let roots = Roots::required(std::slice::from_ref(&dir), std::slice::from_ref(&dir)).expect("roots");
        let (bridge, remote) = pair(Arc::new(|| {}));
        let agent = std::thread::spawn(move || (remote.tools(), remote.call("make", &json!({}))));
        let mut tools = Seen(Vec::new());
        let mut served = 0;
        while served < 2 {
            served += bridge.serve(&mut tools, &roots);
            std::thread::yield_now();
        }
        let (listed, result) = agent.join().expect("agent thread");
        assert_eq!(listed.map(|t| t.len()), Ok(1));
        assert_eq!(result.first_text(), "made");
        assert_eq!(tools.0.len(), 1);
        assert!(!tools.0[0].1.is_empty(), "the call carried the agent folders");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_call_whose_turn_ended_while_it_waited_runs_nothing() {
        let (bridge, remote) = pair(Arc::new(|| {}));
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stopped.clone();
        let agent =
            std::thread::spawn(move || remote.call_while("make", &json!({}), Arc::new(move || !flag.load(std::sync::atomic::Ordering::Relaxed))));
        // Stop comes while the call waits for the window.
        let mut tools = Seen(Vec::new());
        let roots = Roots::default();
        stopped.store(true, std::sync::atomic::Ordering::Relaxed);
        while bridge.serve(&mut tools, &roots) == 0 {
            std::thread::yield_now();
        }
        let result = agent.join().expect("agent thread");
        assert!(result.is_error, "{result:?}");
        assert!(tools.0.is_empty(), "the tool never ran");
    }

    #[test]
    fn a_serving_thread_answers_calls_and_ends_once_the_agent_side_is_gone() {
        let (bridge, remote) = pair(Arc::new(|| {}));
        let server = std::thread::spawn(move || {
            let mut tools = Seen(Vec::new());
            let roots = Roots::default();
            while bridge.serve_wait(&mut tools, &roots, Duration::from_millis(20)).is_some() {}
            tools.0.len()
        });
        assert_eq!(remote.call("make", &json!({})).first_text(), "made");
        drop(remote);
        assert_eq!(server.join().expect("server thread"), 1, "the call ran once and the thread ended");
    }

    #[test]
    fn a_tool_that_hands_its_work_on_learns_when_the_call_is_no_longer_wanted() {
        /// Hands its work to a queue the window runs later: Stop comes meanwhile.
        struct Queued {
            stop: Arc<std::sync::atomic::AtomicBool>,
            seen: Vec<bool>,
        }
        impl AgentTools for Queued {
            fn tools(&mut self) -> Vec<Value> {
                Vec::new()
            }
            fn call(&mut self, _name: &str, _args: &Value, _roots: &Roots) -> ToolResult {
                ToolResult::error("call_while runs instead")
            }
            fn call_while(&mut self, _name: &str, _args: &Value, _roots: &Roots, wanted: &Wanted) -> ToolResult {
                self.seen.push(wanted());
                self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                self.seen.push(wanted());
                ToolResult::text("queued")
            }
        }
        let (bridge, remote) = pair(Arc::new(|| {}));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stop.clone();
        let agent =
            std::thread::spawn(move || remote.call_while("make", &json!({}), Arc::new(move || !flag.load(std::sync::atomic::Ordering::Relaxed))));
        let mut tools = Queued { stop, seen: Vec::new() };
        while bridge.serve(&mut tools, &Roots::default()) == 0 {
            std::thread::yield_now();
        }
        assert_eq!(agent.join().expect("agent thread").first_text(), "queued");
        assert_eq!(tools.seen, vec![true, false], "the tool sees the Stop that came after it started");
    }

    #[test]
    fn a_closed_window_fails_the_call_instead_of_hanging() {
        let (bridge, remote) = pair(Arc::new(|| {}));
        drop(bridge);
        let result = remote.call("make", &json!({}));
        assert!(result.is_error);
        assert!(result.first_text().contains("window closed"));
    }
}
