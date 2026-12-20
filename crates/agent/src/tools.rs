//! What an app gives the agent: its tools ([`AgentTools`], on the UI thread) and the facts the
//! agent thread needs about it ([`AgentContext`]).

use craft_mcp::roots::Roots;
use serde_json::{Value, json};

use crate::skills::Skill;

/// What one tool call returned: MCP content blocks (`{"type": "text", "text"}`, `{"type":
/// "image", "mimeType", "data"}`) and whether it failed, as an MCP `tools/call` result has them.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ToolResult {
    pub content: Vec<Value>,
    pub is_error: bool,
    /// What the conversation shows the person beside the tool card, whole, however much of the
    /// result the agent reads (code a tool generated, an app's own card).
    pub shown: Vec<Shown>,
}

/// Something a tool result shows the person in the conversation.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Shown {
    /// Code, in its language (`"rust"`, `"json"`, empty when unknown), shown with a Copy button.
    Code { language: String, code: String },
    /// A card the app draws itself (the panel hands it back to the app); its meaning is the app's.
    App(Value),
}

impl ToolResult {
    /// A successful result of one text block.
    pub fn text(text: impl Into<String>) -> Self {
        Self { content: vec![json!({"type": "text", "text": text.into()})], is_error: false, shown: Vec::new() }
    }

    /// A failed result whose text says why.
    pub fn error(text: impl Into<String>) -> Self {
        Self { content: vec![json!({"type": "text", "text": text.into()})], is_error: true, shown: Vec::new() }
    }

    /// A successful result of `value` as JSON text.
    pub fn json(value: &Value) -> Self {
        Self::text(value.to_string())
    }

    /// A result from MCP content blocks.
    pub fn from_content(content: Vec<Value>, is_error: bool) -> Self {
        Self { content, is_error, shown: Vec::new() }
    }

    /// `self` showing `shown` to the person as well.
    #[must_use]
    pub fn showing(mut self, shown: Shown) -> Self {
        self.shown.push(shown);
        self
    }

    /// The first text block, or `""`.
    pub fn first_text(&self) -> &str {
        self.content.iter().find_map(|c| c.get("text").and_then(Value::as_str)).unwrap_or("")
    }

    /// The text blocks joined by line breaks.
    pub fn joined_text(&self) -> String {
        let texts: Vec<&str> = self.content.iter().filter_map(|c| c.get("text").and_then(Value::as_str)).filter(|t| !t.is_empty()).collect();
        texts.join("\n")
    }

    /// The first image block, when there is one.
    pub fn first_image(&self) -> Option<crate::Image> {
        self.content.iter().find_map(|c| {
            if c.get("type").and_then(Value::as_str) != Some("image") {
                return None;
            }
            let data = c.get("data").and_then(Value::as_str)?;
            let mime = c.get("mimeType").and_then(Value::as_str).unwrap_or("image/png");
            Some(crate::Image { mime: mime.to_string(), data: data.to_string() })
        })
    }

    /// The MCP `tools/call` result object.
    pub fn to_value(&self) -> Value {
        json!({"content": self.content, "isError": self.is_error})
    }
}

/// The app's tools, called on the UI thread (where the app's document lives) for the agent thread,
/// through [`Bridge::serve`](crate::bridge::Bridge::serve).
///
/// Every call carries the agent folders it is confined to: the app opens and saves files only
/// inside `roots`, as its `<app>-cli mcp` entry point does for an outside agent.
pub trait AgentTools {
    /// The tools as MCP lists them: `{name, description, inputSchema, annotations?}` each.
    fn tools(&mut self) -> Vec<Value>;

    /// Run one tool with its arguments (a JSON object), confined to `roots`.
    fn call(&mut self, name: &str, args: &Value, roots: &Roots) -> ToolResult;

    /// [`call`](Self::call) for an app whose tools hand their work on (to a queue the window runs
    /// later): `wanted` says whether the call is still wanted, so work it has not started yet can be
    /// dropped once the turn was stopped or is over. The default runs [`call`](Self::call).
    fn call_while(&mut self, name: &str, args: &Value, roots: &Roots, wanted: &Wanted) -> ToolResult {
        let _ = wanted;
        self.call(name, args, roots)
    }

    /// What the app tells the agent about the document with each request (its name, the
    /// selection, the current layer), or `None` for nothing.
    fn context(&mut self) -> Option<String> {
        None
    }
}

/// Whether a tool call is still wanted: `false` once its turn was stopped or is over, or the
/// read-only mode came on and refuses it.
pub type Wanted = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

/// The tool set an agent gets while the app is in a mode that only reads (FigCraft's Developer
/// Mode): only these tools are listed and run, and the agent is told so.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReadOnly {
    /// The names of the tools that only read.
    pub tools: Vec<String>,
    /// What the agent is told, after the app's instructions, while the mode is on.
    pub note: String,
    /// What a resumed conversation is told when the mode went off again.
    pub left_note: String,
    /// Tools only this mode offers (their MCP definitions), listed after the app's read-only ones:
    /// [`AgentTools::call`] runs them like the others.
    pub extra: Vec<Value>,
}

impl ReadOnly {
    /// The read-only set of `tools`, with the notes the agent gets.
    pub fn new(tools: impl IntoIterator<Item = impl Into<String>>, note: impl Into<String>, left_note: impl Into<String>) -> Self {
        Self { tools: tools.into_iter().map(Into::into).collect(), note: note.into(), left_note: left_note.into(), extra: Vec::new() }
    }

    /// `self` offering `extra` as well ([`ReadOnly::extra`]).
    #[must_use]
    pub fn with_extra(mut self, extra: Vec<Value>) -> Self {
        self.extra = extra;
        self
    }

    /// The definitions of `all` that this set lists, then its [`extra`](Self::extra) ones.
    pub fn filter(&self, all: &[Value]) -> Vec<Value> {
        let own = |n: &str| n == crate::skills::TOOL_NAME || self.tools.iter().any(|t| t == n);
        let listed = all.iter().filter(|t| t.get("name").and_then(Value::as_str).is_some_and(own));
        listed.chain(&self.extra).cloned().collect()
    }

    /// Whether `name` is one of the tools that only read (the skills tool always is).
    pub fn allows(&self, name: &str) -> bool {
        name == crate::skills::TOOL_NAME || self.tools.iter().any(|t| t == name) || self.extra_names().any(|t| t == name)
    }

    fn extra_names(&self) -> impl Iterator<Item = &str> {
        self.extra.iter().filter_map(|t| t.get("name").and_then(Value::as_str))
    }
}

/// A look at the result after a turn that changed the document: the tool that captures it (its
/// answer's first image is handed to the agent) and what the agent is told with the picture.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Review {
    pub tool: String,
    pub args: Value,
    pub prompt: String,
}

impl Review {
    pub fn new(tool: impl Into<String>, args: Value, prompt: impl Into<String>) -> Self {
        Self { tool: tool.into(), args, prompt: prompt.into() }
    }
}

/// What the agent thread knows about the app: its names, its instructions for the agent and its
/// rules for the approval gate. Read on the agent's threads, so it holds no document state.
pub trait AgentContext: Send + Sync {
    /// The app's id, lowercase (`"photocraft"`): the MCP server's name in the agent and the start of
    /// the names the agent's tools get there (`mcp__photocraft__…`).
    fn app_id(&self) -> &str;

    /// The app's name as people read it (`"PhotoCraft"`).
    fn app_name(&self) -> &str;

    /// The name the agent's changes run as in the app (its avatar, its signature).
    fn agent_name(&self) -> String {
        format!("{} Agent", self.app_name())
    }

    /// How the agent behaves in the open window, added to the agent program's own instructions.
    fn instructions(&self) -> String;

    /// The tool conventions the MCP endpoint's `initialize` answer carries (the app's MCP server
    /// instructions), or `None`.
    fn mcp_instructions(&self) -> Option<String> {
        None
    }

    /// Why a call needs the person's Allow while the agent asks first ([`Permission::Ask`](crate::Permission::Ask)),
    /// or `None` when it runs at once (it only changes the open document).
    fn approval(&self, tool: &str, args: &Value) -> Option<String>;

    /// Whether a call can change what the document looks like (so a [`Review`] is worth it).
    fn mutating(&self, tool: &str, args: &Value) -> bool {
        let _ = (tool, args);
        false
    }

    /// The title of a call's card in the conversation: the tool's name by default.
    fn tool_title(&self, tool: &str, args: &Value) -> String {
        if tool == crate::skills::TOOL_NAME {
            return format!("Skill: {}", args.get("name").and_then(Value::as_str).unwrap_or(""));
        }
        tool.to_string()
    }

    /// The skills the app ships; the person's own files replace one of the same name.
    fn skills(&self) -> Vec<Skill> {
        Vec::new()
    }

    /// The read-only tool set, for an app with a mode that only reads.
    fn read_only(&self) -> Option<ReadOnly> {
        None
    }

    /// Why a call is refused while the agent reads only, or `None` when it may run. The default
    /// allows the tools [`read_only`](Self::read_only) lists.
    fn read_only_refusal(&self, tool: &str, args: &Value) -> Option<String> {
        let _ = args;
        match self.read_only() {
            Some(set) if set.allows(tool) => None,
            _ => Some(format!("the agent only reads now: `{tool}` would change the document or act outside it")),
        }
    }

    /// The look at the result after a turn that changed the document, or `None`.
    fn review(&self) -> Option<Review> {
        None
    }
}
