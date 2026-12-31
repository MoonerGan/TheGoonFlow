//! `goonflow-mcp` — the MCP sidecar for the GoonFlow vault (#134).
//!
//! A separate exe, spawned by the MCP client, that speaks MCP on stdio and talks to the running
//! app over its own loopback companion API. The app's release binary carries no MCP code: this is
//! the only place any of it lives, and the app's shape does not change because of it — the sidecar
//! is a client of the companion API, exactly like the browser extension.
//!
//! Three things hold this together:
//!
//! * **discovery** — the app writes a pointer file (`port`, `token`, the allow-list, `pid`,
//!   `written`) into its own data folder while the vault is unlocked and the MCP setting is on, and
//!   removes it on lock, on the panic key, on the setting going off, and on exit. `pointer` reads it
//!   and says what its absence means; there is no fixed port to hunt for.
//! * **the tool list** — `commands` is generated at build time from the app's own
//!   `tauri::generate_handler!`, so the list cannot drift from the commands that exist, and each
//!   entry says whether the command reads the vault or changes it.
//! * **named refusals** — `refuse` holds every way this can fail, said in words. An empty answer is
//!   the failure mode this crate exists to avoid: an agent cannot tell "the vault holds nothing"
//!   from "I could not ask".
//!
//! What is deliberately not here: the Settings surface and pairing UI (card #133), the read tools
//! (#131) and write tools (#132) that give the companion API its doors, and the contract harness
//! (#135). A command nothing implements yet answers *"the app has no door for it yet"*.

pub mod client;
pub mod commands;
pub mod pointer;
pub mod refuse;
pub mod server;
pub mod session;
