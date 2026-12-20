//! Modèles propres au gateway (READY, présence, payloads d'événements partiels).

use serde::{Deserialize, Serialize};

use super::channel::Channel;
use super::embed::Embed;
use super::guild::{Emoji, Role, UnavailableGuild};
use super::id::{ApplicationId, ChannelId, GuildId, MessageId, RoleId, UserId};
use super::macros::int_enum;
use super::user::{Member, User};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PartialApplication {
    pub id: ApplicationId,
    #[serde(default)]
    pub flags: u64,
}

/// Payload de l'événement `READY`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ready {
    #[serde(rename = "v")]
    pub version: u8,
    pub user: User,
    pub guilds: Vec<UnavailableGuild>,
    pub session_id: String,
    pub resume_gateway_url: String,
    #[serde(default)]
    pub shard: Option<[u32; 2]>,
    pub application: PartialApplication,
}

int_enum! {
    /// Type d'activité (`ActivityType`).
    pub enum ActivityType: u8 {
        Playing = 0,
        Streaming = 1,
        Listening = 2,
        Watching = 3,
        Custom = 4,
        Competing = 5,
    }
}

/// Activité affichée dans la présence du bot.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Activity {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: ActivityType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
}

impl Activity {
    pub fn playing(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: ActivityType::Playing,
            url: None,
            state: None,
        }
    }
    pub fn watching(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: ActivityType::Watching,
            url: None,
            state: None,
        }
    }
    pub fn listening(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: ActivityType::Listening,
            url: None,
            state: None,
        }
    }
    pub fn competing(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: ActivityType::Competing,
            url: None,
            state: None,
        }
    }
    pub fn streaming(name: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: ActivityType::Streaming,
            url: Some(url.into()),
            state: None,
        }
    }
    /// Statut personnalisé (texte libre sous le pseudo).
    pub fn custom(text: impl Into<String>) -> Self {
        Self {
            name: "Custom Status".into(),
            kind: ActivityType::Custom,
            url: None,
            state: Some(text.into()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OnlineStatus {
    #[default]
    Online,
    Idle,
    Dnd,
    Invisible,
    Offline,
}

/// Présence envoyée au gateway (op 3 / identify).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PresenceData {
    pub since: Option<u64>,
    pub activities: Vec<Activity>,
    pub status: OnlineStatus,
    pub afk: bool,
}

impl Default for PresenceData {
    fn default() -> Self {
        Self {
            since: None,
            activities: Vec::new(),
            status: OnlineStatus::Online,
            afk: false,
        }
    }
}

impl PresenceData {
    pub fn new(status: OnlineStatus, activity: Option<Activity>) -> Self {
        Self {
            since: None,
            activities: activity.into_iter().collect(),
            status,
            afk: false,
        }
    }
}

// ---------- Payloads d'événements ----------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuildMemberRemove {
    pub guild_id: GuildId,
    pub user: User,
}

/// `GUILD_MEMBER_UPDATE` : membre partiel (certains champs absents).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuildMemberUpdate {
    pub guild_id: GuildId,
    pub user: User,
    #[serde(default)]
    pub roles: Vec<RoleId>,
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub joined_at: Option<String>,
    #[serde(default)]
    pub premium_since: Option<String>,
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub communication_disabled_until: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuildMembersChunk {
    pub guild_id: GuildId,
    pub members: Vec<Member>,
    pub chunk_index: u32,
    pub chunk_count: u32,
    #[serde(default)]
    pub not_found: Vec<UserId>,
    #[serde(default)]
    pub nonce: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuildRoleEvent {
    pub guild_id: GuildId,
    pub role: Role,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuildRoleDelete {
    pub guild_id: GuildId,
    pub role_id: RoleId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuildBanEvent {
    pub guild_id: GuildId,
    pub user: User,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GuildEmojisUpdate {
    pub guild_id: GuildId,
    pub emojis: Vec<Emoji>,
}

/// `MESSAGE_UPDATE` : les champs absents n'ont pas changé.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MessageUpdate {
    pub id: MessageId,
    pub channel_id: ChannelId,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    #[serde(default)]
    pub author: Option<User>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub edited_timestamp: Option<String>,
    #[serde(default)]
    pub embeds: Option<Vec<Embed>>,
    #[serde(default)]
    pub pinned: Option<bool>,
    #[serde(default)]
    pub components: Option<Vec<serde_json::Value>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MessageDelete {
    pub id: MessageId,
    pub channel_id: ChannelId,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MessageDeleteBulk {
    pub ids: Vec<MessageId>,
    pub channel_id: ChannelId,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReactionEvent {
    pub user_id: Option<UserId>,
    pub channel_id: ChannelId,
    pub message_id: MessageId,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    #[serde(default)]
    pub member: Option<Member>,
    pub emoji: Emoji,
    #[serde(default)]
    pub message_author_id: Option<UserId>,
    #[serde(default)]
    pub burst: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReactionRemoveAll {
    pub channel_id: ChannelId,
    pub message_id: MessageId,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TypingStart {
    pub channel_id: ChannelId,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    pub user_id: UserId,
    pub timestamp: u64,
    #[serde(default)]
    pub member: Option<Member>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VoiceState {
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    pub channel_id: Option<ChannelId>,
    pub user_id: UserId,
    #[serde(default)]
    pub member: Option<Member>,
    pub session_id: String,
    #[serde(default)]
    pub deaf: bool,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub self_deaf: bool,
    #[serde(default)]
    pub self_mute: bool,
    #[serde(default)]
    pub self_stream: bool,
    #[serde(default)]
    pub self_video: bool,
    #[serde(default)]
    pub suppress: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PresenceUpdate {
    pub user: PartialUser,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    #[serde(default)]
    pub status: Option<OnlineStatus>,
    #[serde(default)]
    pub activities: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PartialUser {
    pub id: UserId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThreadListSync {
    pub guild_id: GuildId,
    #[serde(default)]
    pub threads: Vec<Channel>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InviteCreate {
    pub channel_id: ChannelId,
    pub code: String,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    #[serde(default)]
    pub inviter: Option<User>,
    #[serde(default)]
    pub max_age: u32,
    #[serde(default)]
    pub max_uses: u32,
    #[serde(default)]
    pub temporary: bool,
    #[serde(default)]
    pub uses: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InviteDelete {
    pub channel_id: ChannelId,
    pub code: String,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
}

/// Réponse de `GET /gateway/bot`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GatewayBot {
    pub url: String,
    pub shards: u32,
    pub session_start_limit: SessionStartLimit,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionStartLimit {
    pub total: u32,
    pub remaining: u32,
    pub reset_after: u64,
    pub max_concurrency: u32,
}
