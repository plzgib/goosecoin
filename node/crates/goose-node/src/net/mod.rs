//! The network part of the node (INTERFACE §1-§7; chain3/goosenode/net): the HTTP server and its
//! calls, the core thread, the peers and the sync. Mirrors the Python reference module by module.

pub mod client;
pub mod desk;
pub mod explorer;
pub mod guard;
pub mod jobs;
pub mod json;
pub mod limits;
pub mod mining;
pub mod node;
pub mod peers;
pub mod routes;
pub mod server;
pub mod sync;
pub mod wire;
