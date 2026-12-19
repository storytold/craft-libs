# Native MCP across the Craft suite: what the plan became

**Status on 03/12/2026:** record, not a plan. This document proposed, on 23/10/2026, how the Craft
apps could get agent access that is ready when an app opens, cheap in tokens, and safe to switch
between apps in one conversation. Most of it has since been decided and built, mainly through the
MCP gateway epic, [craft-ai-integrations#195](https://github.com/storytold/craft-ai-integrations/issues/195),
which took its bounded discovery from this proposal. Work still open is tracked there, not here.

## What was decided

The epic fixed these rules for the suite on 12/11/2026:

1. **One switch.** ArtCraft Launcher › Settings › AI agents › *Let AI agents use Craft apps* is the
   person's consent for every app. Apps have no agents switch of their own. The suite flag `AI-MCP`
   (`craft-flags`) gates all of it.
2. **Only the launcher writes MCP client configurations.** One `ArtCraft` entry per client.
3. **Plain `<app>-cli mcp` works in the open window** while the person lets agents use the app, and
   headless otherwise. `--headless` forces headless.
4. **The switch and app list live in one crate**, `craft-ai-agents` in craft-ai-integrations.
5. **Each app finds its own window.** The gateway never reads a port or a token. The app's own CLI
   reads the app's connection file and talks to it with a token on loopback.

## What landed

| Proposal | Where it is now |
| --- | --- |
| Authenticated control channel, endpoint discovery, no restart to attach | `craft-control` (`auth`, `server`, `client`) and `craft_control::agents` on `main` ([craft-libs#2142](https://github.com/storytold/craft-libs/pull/2142), merged 18/11): the launcher's switch, the connection file (port, process id, token file, no secret), stale-file removal, and `Live`, which resolves the open window or headless before every tool call. `craft_automation::agents` re-exports it on `next` with the Agents page. |
| Bounded command discovery and a small stable tool set | The gateway `craft-ai-mcp` (craft-ai-integrations#197, merged 13/11): four tools, `craft_list_apps`, `craft_find_tools`, `craft_describe_tool` and `craft_call_tool`. It starts each app's existing `<app>-cli mcp`, so every app with a CLI is reachable headless with no change. |
| Shared MCP helpers only once two consumers exist | `craft-mcp` (sessions, initialisation and version negotiation, result and cursor-page helpers, `Roots` for file-path limits) and `craft-mcp-server` (stdio, lifecycle, tool schemas and argument checks). `craft-testkit` feature `mcp` adds a stdio test client. |
| One conversation across apps: 13 registrations or one thin connector | Settled on the connector: one gateway entry, shipped beside the launcher ([craft-launcher#1432](https://github.com/storytold/craft-launcher/pull/1432), merged 14/11). |
| Measure tool-list cost | First figure in the epic: PhotoCraft's own tool list is 34,446 bytes; the gateway's four tools are 1,530 bytes. Wire bytes, not model tokens. |
| No silent fallback to a new headless document | A rule of the epic: a command names its app and document, and a missing one is an error. |

## Answers to the review questions

1. **Does `craft-control` own endpoint, auth and reconnect?** Yes. `craft-control` owns the channel
   and the agents connection; `craft-mcp` and `craft-mcp-server` own the MCP protocol side.
   [craft-libs#32](https://github.com/storytold/craft-libs/issues/32) is still open, but the epic
   says the shared connection file, token file and handshake cover what it needs.
2. **Desktop attach as an opt-in mode?** Replaced by the launcher's switch. Plain `mcp` goes to the
   open window when the switch allows it. Each app's earlier flags (`--connect`, `--bridge`,
   `--attach`) keep working for one release.
3. **Which two apps pilot?** PhotoCraft went first and is done. The rest follow the epic's per-app
   checklist, one pull request per app.
4. **13 registrations or one connector?** One connector, the gateway.

## Still open

- **Per-app wiring.** See the [gateway epic's app table](https://github.com/storytold/craft-ai-integrations/issues/195)
  for current open-window and control-port token work. The 3 December 2026 record cited
  [filmcraft#5460](https://github.com/storytold/filmcraft/issues/5460),
  [cadcraft#3769](https://github.com/storytold/cadcraft/issues/3769) and
  [pdfcraft#9172](https://github.com/storytold/pdfcraft/issues/9172). All three example issues are now closed.
- **Gateway enforcement.** An app taken off the agents list can still be started and called
  ([craft-ai-integrations#208](https://github.com/storytold/craft-ai-integrations/issues/208)).
- **Suite-wide measurement.** Only PhotoCraft has a before and after figure. Matched model-token
  figures across all apps, and switching timings, have not been published.
- **Web and phone clients.** A hosted connector is proposed in craft-contrib
  [RFC-0016](https://github.com/storytold/craft-contrib/pull/23), still open.

## What this means for this document

Nothing in it needs a decision any more. New work goes to the epic or to a craft-contrib RFC. If
this record is not wanted in `craft-libs`, close the PR; the epic links to it for history.
