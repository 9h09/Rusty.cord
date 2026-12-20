//! # rcord
//!
//! Bibliothèque Discord en Rust dont l'API reprend celle de **discord.js**, conçue
//! pour la **stabilité** (reconnexion/RESUME automatiques, payloads inconnus
//! tolérés, rate limits respectés) et les **performances** (IDs `u64`, parsing
//! zéro-copie, cache opt-in, compression zlib-stream).
//!
//! ```no_run
//! use rcord::prelude::*;
//!
//! struct Bot;
//!
//! #[async_trait]
//! impl EventHandler for Bot {
//!     async fn ready(&self, _ctx: Context, ready: Ready) {
//!         println!("Connecté en tant que {}", ready.user.tag());
//!     }
//!
//!     async fn message_create(&self, ctx: Context, msg: Message) {
//!         if msg.content == "!ping" {
//!             let _ = msg.reply(&ctx, "Pong !").await;
//!         }
//!     }
//! }
//!
//! #[tokio::main]
//! async fn main() -> rcord::Result<()> {
//!     let intents = Intents::GUILDS | Intents::GUILD_MESSAGES | Intents::MESSAGE_CONTENT;
//!     Client::builder(std::env::var("DISCORD_TOKEN").unwrap(), intents)
//!         .event_handler(Bot)
//!         .build()?
//!         .start()
//!         .await
//! }
//! ```

#![warn(rust_2018_idioms)]

pub mod builder;
pub mod cache;
pub mod client;
mod error;
mod ext;
pub mod gateway;
pub mod http;
pub mod model;
pub mod util;
#[cfg(feature = "voice")]
pub mod voice;

pub use async_trait::async_trait;
pub use client::{Client, ClientBuilder, Context, EventHandler, ShardSpec};
pub use error::{DiscordApiError, Error, Result};
pub use ext::parse_emoji;

/// Tout ce qu'il faut pour écrire un bot : `use rcord::prelude::*;`
pub mod prelude {
    pub use crate::builder::{command::*, component::*, interaction::*, message::*, EmbedBuilder};
    pub use crate::cache::{Cache, CacheConfig, CacheFlags};
    pub use crate::client::{Client, Context, EventHandler, ShardSpec};
    pub use crate::gateway::{Event, Intents};
    pub use crate::http::Http;
    pub use crate::model::{
        channel::*, embed::*, gateway::*, guild::*, id::*, interaction::*, message::*,
        permissions::Permissions, user::*,
    };
    pub use crate::util::{escape_markdown, timestamp, TimestampStyle};
    #[cfg(feature = "voice")]
    pub use crate::voice::{Call, LoopMode, PlayerEvent, Track, TrackInfo, VoiceConfig};
    pub use crate::{async_trait, Error, Result};
}
