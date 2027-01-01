//! Version shown in Settings, `/healthz` and MCP `serverInfo`.
//!
//! Set by `build.rs`: the Cargo.toml timestamp version plus the short commit
//! as build metadata when known, for example `2026.12.30-1605Z+gf409c04`.

pub const VERSION: &str = env!("OPENBERRY_VERSION");
