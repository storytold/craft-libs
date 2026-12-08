//! Agents in the open window: the agent link follows the saved agent settings and the ArtCraft Launcher's switch
//! without a restart, as in every Craft app. The link and the switch are the framework's (`craft_automation::agents`);
//! the editor answers the agents' requests (`craft_theme_editor::AgentControl`) inside the agent folders.

use std::path::PathBuf;
use std::sync::Arc;

use craft_automation::agents::{AgentLink, AgentSettings, AgentSwitch, LinkProblem, remove_stale_connection};
use craft_mcp::roots::Roots;
use craft_theme_automation::Files;
use craft_theme_editor::{AgentControl, Wake};
use craft_ui::runtime::windows::WindowHost;

/// The app id the ArtCraft Launcher's switch and the connection file name.
const LAUNCHER_APP_ID: &str = "themecraft";

/// The name the default agent folder is made under (`Documents/ArtCraft/Agents/ThemeCraft`).
const APP_NAME: &str = "ThemeCraft";

/// The agent link of the window, the launcher's switch and, while agents may connect, the control of their requests.
pub(super) struct Agents {
    switch: AgentSwitch,
    link: AgentLink,
    wake: Wake,
    /// The requests of connected agents; none while the link's server is stopped.
    pub(super) control: Option<AgentControl>,
}

impl Agents {
    /// The link over the settings folder `dir`, not yet started, and the launcher's switch, which repaints the window
    /// through `ctx` when it changes. A connection file a crashed run left in `dir` is removed first.
    pub(super) fn start(ctx: &egui::Context, dir: Option<PathBuf>) -> Self {
        if let Some(dir) = &dir {
            remove_stale_connection(dir);
        }
        let switch = AgentSwitch::watch(LAUNCHER_APP_ID, {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        });
        let wake: Wake = {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint())
        };
        Agents { switch, link: AgentLink::new(dir, format!("ThemeCraft {}", env!("CARGO_PKG_VERSION"))), wake, control: None }
    }

    /// Brings the link in line with `settings` and the launcher's switch: it starts, moves or stops its server, and does
    /// nothing while neither changed. With the suite's `AI-MCP` flag the launcher's switch decides; without it agents
    /// may connect, as ThemeCraft has no earlier consent of its own. Allow Agent Control off refuses them either way.
    pub(super) fn sync(&mut self, settings: &AgentSettings, ctx: &egui::Context) {
        let allowed = self.switch.allows(true);
        let update = self.link.sync(allowed.then_some(settings), &WindowHost::of(ctx));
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
