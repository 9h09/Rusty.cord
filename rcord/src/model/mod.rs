//! Modèles de données Discord (API v10).

pub(crate) mod macros;

pub mod channel;
pub mod embed;
pub mod gateway;
pub mod guild;
pub mod id;
pub mod interaction;
pub mod message;
pub mod permissions;
pub mod user;

pub use channel::*;
pub use embed::*;
pub use gateway::*;
pub use guild::*;
pub use id::*;
pub use interaction::*;
pub use message::*;
pub use permissions::Permissions;
pub use user::*;
