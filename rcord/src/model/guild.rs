use serde::{Deserialize, Serialize};

use super::channel::Channel;
use super::id::{ChannelId, EmojiId, GuildId, RoleId, UserId};
use super::permissions::Permissions;
use super::user::{Member, User};

/// Rôle (`Role`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Role {
    pub id: RoleId,
    pub name: String,
    #[serde(default)]
    pub color: u32,
    #[serde(default)]
    pub hoist: bool,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub unicode_emoji: Option<String>,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub managed: bool,
    #[serde(default)]
    pub mentionable: bool,
    #[serde(default)]
    pub flags: u64,
}

/// Emoji (custom ou unicode).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Emoji {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<EmojiId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub animated: bool,
}

impl Emoji {
    pub fn unicode(s: impl Into<String>) -> Self {
        Self {
            id: None,
            name: Some(s.into()),
            animated: false,
        }
    }

    pub fn custom(id: impl Into<EmojiId>, name: impl Into<String>, animated: bool) -> Self {
        Self {
            id: Some(id.into()),
            name: Some(name.into()),
            animated,
        }
    }

    /// Forme utilisée dans les routes de réactions (`name:id` ou l'unicode brut), encodée URL.
    pub fn reaction_path(&self) -> String {
        let raw = match (self.id, &self.name) {
            (Some(id), Some(name)) => format!("{name}:{id}"),
            (Some(id), None) => format!("_:{id}"),
            (None, Some(name)) => name.clone(),
            (None, None) => String::new(),
        };
        crate::http::routes::encode_component(&raw)
    }
}

impl std::fmt::Display for Emoji {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.id, &self.name) {
            (Some(id), name) => write!(
                f,
                "<{}:{}:{}>",
                if self.animated { "a" } else { "" },
                name.as_deref().unwrap_or("_"),
                id
            ),
            (None, Some(n)) => f.write_str(n),
            _ => Ok(()),
        }
    }
}

/// Serveur (`Guild`).
///
/// Pour limiter la RAM, le cache stocke les salons, membres et rôles à part ;
/// les vecteurs ci-dessous ne sont remplis que dans `GUILD_CREATE`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Guild {
    pub id: GuildId,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub splash: Option<String>,
    #[serde(default)]
    pub banner: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub owner_id: Option<UserId>,
    #[serde(default)]
    pub afk_channel_id: Option<ChannelId>,
    #[serde(default)]
    pub afk_timeout: u32,
    #[serde(default)]
    pub verification_level: u8,
    #[serde(default)]
    pub explicit_content_filter: u8,
    #[serde(default)]
    pub mfa_level: u8,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub system_channel_id: Option<ChannelId>,
    #[serde(default)]
    pub rules_channel_id: Option<ChannelId>,
    #[serde(default)]
    pub vanity_url_code: Option<String>,
    #[serde(default)]
    pub premium_tier: u8,
    #[serde(default)]
    pub premium_subscription_count: Option<u32>,
    #[serde(default)]
    pub preferred_locale: Option<String>,
    #[serde(default)]
    pub member_count: Option<u64>,
    #[serde(default)]
    pub approximate_member_count: Option<u64>,
    #[serde(default)]
    pub approximate_presence_count: Option<u64>,
    #[serde(default)]
    pub unavailable: bool,
    #[serde(default)]
    pub large: bool,
    #[serde(default)]
    pub joined_at: Option<String>,
    #[serde(default)]
    pub roles: Vec<Role>,
    #[serde(default)]
    pub emojis: Vec<Emoji>,
    #[serde(default)]
    pub channels: Vec<Channel>,
    #[serde(default)]
    pub threads: Vec<Channel>,
    #[serde(default)]
    pub members: Vec<Member>,
    /// États vocaux (uniquement dans `GUILD_CREATE`).
    #[serde(default)]
    pub voice_states: Vec<super::gateway::VoiceState>,
}

impl Guild {
    pub fn icon_url(&self, size: u16) -> Option<String> {
        self.icon.as_ref().map(|h| {
            let ext = if h.starts_with("a_") { "gif" } else { "png" };
            format!(
                "https://cdn.discordapp.com/icons/{}/{}.{}?size={}",
                self.id, h, ext, size
            )
        })
    }
}

/// Serveur indisponible (dans `READY` ou `GUILD_DELETE`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct UnavailableGuild {
    pub id: GuildId,
    #[serde(default)]
    pub unavailable: bool,
}

/// Bannissement.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ban {
    #[serde(default)]
    pub reason: Option<String>,
    pub user: User,
}
