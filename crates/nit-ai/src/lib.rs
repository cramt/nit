//! The agent's work for a review: applying comments, co-review, questions, the reading guide,
//! guidelines, and the code tools it gets over MCP. The server's routes for all of it are in the
//! binary (`server/agent.rs`), which also says what the tools read from a review ([`tools::Engine`]).

pub mod comments;
pub mod coreview;
pub mod desk;
pub mod guidelines;
pub mod history;
pub mod jobs;
pub mod learned;
pub mod schema;
pub mod surface;
pub mod tools;
