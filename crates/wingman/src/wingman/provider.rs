//! Native Wingman provider settings and I/O. Reading settings never contacts a server.
//! Settings vocabulary: https://zed.dev/docs/ai/use-a-local-model and
//! https://zed.dev/docs/ai/use-api-access#openai-compatible (public documentation).
#[path = "provider_settings.rs"]
mod settings;
#[path = "provider_stream.rs"]
mod stream;
#[cfg(test)]
#[path = "provider_tests.rs"]
mod tests;
#[path = "provider_thinking.rs"]
mod thinking;
#[path = "provider_transport.rs"]
mod transport;

pub(super) use settings::mcp_servers;
pub use settings::set_config_dir;
pub use settings::{Agent, load, open_config};
pub use stream::{Reply, ToolCall};
pub use transport::{Discovery, Event, Job, discover, start, summarize};

#[cfg(test)]
pub(super) fn fixture_agent() -> Agent {
    settings::fixture_catalog(serde_json::json!({"language_models":{"openai_compatible":{"fixture":{
        "api_url":"http://127.0.0.1:9/v1","available_models":[{"name":"fixture"}]
    }}}}))
    .declared
    .remove(0)
}
