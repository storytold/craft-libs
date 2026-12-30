# craft-agent

The in-app agent window every Craft app can show: the person's own command-line agent (Claude
Code, Codex or OpenCode, signed in with their own plan) works on the open document with the app's
tools. First copied from FigCraft's in-app agent.

## What the app supplies

- `AgentTools`, on the UI thread: `tools()` lists the app's tools as MCP definitions, `call(name,
  args, roots)` runs one confined to the agent folders `roots` (a `craft_mcp::roots::Roots`), and
  `context()` is the document summary each request carries. The roots are an argument of every
  call: the app passes its agent folders (`agent_folders`), as its `<app>-cli mcp` entry point
  confines an outside agent.
- `AgentContext`, read on the agent's threads: the app's id and name, its instructions for the
  agent, which calls need the person's Allow (`approval`), which change the document
  (`mutating`), card titles, built-in skills, an optional read-only tool set (`ReadOnly`) and an
  optional look at the result after a turn that changed it (`Review`). A read-only set can offer
  tools of its own that only that mode lists (`ReadOnly::with_extra`).
- An app whose tools wait for its window themselves (they post work to the UI thread and wait for
  the answer) answers the bridge from a thread of its own with `Bridge::serve_wait` (the panel hands
  its bridge over with `AgentPanelState::take_bridge`), and an app that saves the conversation in a
  file of its own keeps the program's session with `Agent::resume`.

## How a turn runs

`Worker` owns the conversation on a thread of its own. A turn starts the program once,
non-interactively, with only the app's tools: Claude Code with `--strict-mcp-config`, `--tools ""`,
`--allowedTools mcp__<app>` and `--disable-slash-commands`; Codex in its read-only sandbox, the
app's server under a name of its own (`<app>_app`); OpenCode with an agent of the app's that has
only the app's tools. The program reaches the tools over a loopback MCP endpoint (`mcp_http`) on
127.0.0.1 that refuses requests without the bearer token handed to the child, any `Origin` header
and any `Host` that is not loopback. It serves at most 32 connections that have shown the token.
Up to 16 connections may wait to show the token. A new connection has 10 seconds to start the
request that shows the token. Once started, that request has 60 seconds to arrive in full, like
every request. When all 16 waiting places are taken, a new connection closes the one that has
waited longest. Each call is tied to the turn it arrived in and passes Stop, the read-only refusal
and the Ask/Auto gate (`Permission`), then runs in the window through the `bridge`; a call whose turn was stopped or is
over runs nothing, also when it was already waiting for the window. Every request names the skills
there are (`load_skill` gives one whole). The next turn resumes the program's conversation by the
session id it reported; Stop ends the program and what it started (on Windows its process tree, on
Unix its process group). The request goes to the program on standard input and the token in its
environment or, for Claude Code, in a private settings file of the run's, so neither is on a
command line. Each run of the program gets a token of its own, and the token is replaced
when the turn ends, so an earlier run (or what it left behind) can't reach the tools any more.

What the app decides (Ask, the roots, the read-only set) covers the app's tools only. Claude Code
and OpenCode get no tools of their own; Codex keeps its own read tools inside its read-only
sandbox, and what they can read depends on the person's Codex setup, so an app that offers Codex
should not promise that the agent sees nothing but the app.

The programs' JSON event streams are read as hostile input: a line is at most `cli::MAX_LINE`
bytes (a longer one is passed over, and at most a few lines wait to be read), a line that is not
JSON is ignored, counts that overflow saturate, and the error text and standard error kept are
bounded.

## The panel (`ui`)

`panel::AgentPanelState` (kept by the app) and `panel::AgentPanel` (a craft-ui pattern): the agent
program and model pickers, New chat, the Ask-first switch, the transcript with tool cards, code
blocks, errors with Try again and approval cards with Allow and Deny, Working… while a turn runs,
and the composer with Send or Stop. Its words are `panel::AgentWords` (`agent.*`). The end of a
turn, an error and an approval request are announced through the live region. When a chat or the
program's conversation can't be saved at the end of a turn or when the app moves to another folder,
a line under the conversation says so and is announced too. The same goes for a saved chat or
conversation that can't be read back (damaged, over 64 MiB, written by another version, or refused
by the system): its file stays as it is until a new request is saved or New chat is pressed, and is
then renamed, for example to `transcript.unread-1.json`. The crate never deletes the renamed files.
A conversation that can't be renamed after a request stays too, and is not resumed for the new chat.

## Not here yet

The API-key providers (an Anthropic and an OpenAI-compatible client, with keys) stay in FigCraft
for now. On the web (`wasm32`) the crate builds and every turn answers `UNSUPPORTED`.
