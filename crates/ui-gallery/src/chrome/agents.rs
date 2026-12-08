//! Agents in the open window: the agent link follows the saved agent settings without a restart. ThemeCraft's own
//! *Allow Agent Control* setting is its only switch: neither the suite's `AI-MCP` flag nor the ArtCraft Launcher's list
//! decides. The link is the framework's (`craft_automation::agents`); the editor answers the agents' requests (`craft_theme_editor::AgentControl`) inside the agent folders.

use std::path::PathBuf;
use std::sync::Arc;

use craft_automation::agents::{AgentLink, AgentSettings, LinkProblem, remove_stale_connection};
use craft_mcp::roots::Roots;
use craft_theme_automation::Files;
use craft_theme_editor::{AgentControl, Wake};
use craft_ui::runtime::windows::WindowHost;

/// The name the default agent folder is made under (`Documents/ArtCraft/Agents/ThemeCraft`).
const APP_NAME: &str = "ThemeCraft";

/// The agent link of the window and, while agents may connect, the control of their requests.
pub(super) struct Agents {
    link: AgentLink,
    wake: Wake,
    /// The requests of connected agents; none while the link's server is stopped.
    pub(super) control: Option<AgentControl>,
}

impl Agents {
    /// The link over the settings folder `dir`, not yet started. A connection file a crashed run left in `dir` is removed first.
    pub(super) fn start(ctx: &egui::Context, dir: Option<PathBuf>) -> Self {
        if let Some(dir) = &dir {
            remove_stale_connection(dir);
        }
        let wake: Wake = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        Agents { link: AgentLink::new(dir, format!("ThemeCraft {}", env!("CARGO_PKG_VERSION"))), wake, control: None }
    }

    /// Brings the link in line with `settings`: it starts, moves or stops its server, and does nothing while they did
    /// not change. Allow Agent Control off stops the server, so nothing listens.
    pub(super) fn sync(&mut self, settings: &AgentSettings, ctx: &egui::Context) {
        let update = self.link.sync(Some(settings), &WindowHost::of(ctx));
        if update.stopped {
            self.control = None;
        }
        if !update.changed && update.requests.is_none() {
            return;
        }
        let files = self.files(settings);
        match (update.requests, self.control.as_mut()) {
            (Some(requests), _) => self.control = Some(AgentControl::new(requests, files, Arc::clone(&self.wake))),
            (None, Some(control)) => control.set_files(files),
            (None, None) => {}
        }
    }

    /// The files agents may read and write: inside the agent folders, the default folder for one left empty. A folder
    /// that can't be used is noted on the link and none is granted.
    fn files(&mut self, settings: &AgentSettings) -> Option<Files> {
        let folders = settings.folders(APP_NAME);
        match Roots::new(&folders.read.into_iter().collect::<Vec<_>>(), &folders.write.into_iter().collect::<Vec<_>>()) {
            Ok(roots) => Some(Files::Confined(roots)),
            Err(error) => {
                self.link.note(LinkProblem::App(error.to_string()));
                None
            }
        }
    }
}
