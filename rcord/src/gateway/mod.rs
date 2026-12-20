//! Gateway WebSocket : shards, événements, intents.

#[cfg(feature = "zlib")]
pub(crate) mod compression;
pub mod event;
pub mod intents;
pub mod opcode;
pub(crate) mod shard;

pub use event::Event;
pub use intents::Intents;
pub use shard::ShardMessenger;
