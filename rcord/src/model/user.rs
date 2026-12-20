use serde::{Deserialize, Serialize};

use super::id::{GuildId, RoleId, UserId};
use super::permissions::Permissions;

/// Utilisateur Discord (`User` dans discord.js).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct User {
    pub id: UserId,
    pub username: String,
    #[serde(default)]
    pub discriminator: Option<String>,
    #[serde(default)]
    pub global_name: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub bot: bool,
    #[serde(default)]
    pub system: bool,
    #[serde(default)]
    pub banner: Option<String>,
    #[serde(default)]
    pub accent_color: Option<u32>,
    #[serde(default)]
    pub public_flags: Option<u64>,
}

impl User {
    /// Nom affiché : `global_name` si présent, sinon `username` (comme `displayName`).
    pub fn display_name(&self) -> &str {
        self.global_name.as_deref().unwrap_or(&self.username)
    }

    /// `username` ou `username#1234` pour les anciens comptes/bots (`tag` dans discord.js).
    pub fn tag(&self) -> String {
        match self.discriminator.as_deref() {
            Some(d) if d != "0" => format!("{}#{}", self.username, d),
            _ => self.username.clone(),
        }
    }

    /// URL de l'avatar (`displayAvatarURL()`), avatar par défaut si aucun.
    pub fn avatar_url(&self, size: u16) -> String {
        match &self.avatar {
            Some(hash) => {
                let ext = if hash.starts_with("a_") { "gif" } else { "png" };
                format!(
                    "https://cdn.discordapp.com/avatars/{}/{}.{}?size={}",
                    self.id, hash, ext, size
                )
            }
            None => {
                let index = (self.id.0 >> 22) % 6;
                format!("https://cdn.discordapp.com/embed/avatars/{index}.png")
            }
        }
    }

    pub fn mention(&self) -> String {
        self.id.mention()
    }
}

/// Membre d'un serveur (`GuildMember`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Member {
    #[serde(default)]
    pub user: Option<User>,
    #[serde(default)]
    pub nick: Option<String>,
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub roles: Vec<RoleId>,
    #[serde(default)]
    pub joined_at: Option<String>,
    #[serde(default)]
    pub premium_since: Option<String>,
    #[serde(default)]
    pub deaf: bool,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub pending: bool,
    #[serde(default)]
    pub flags: u64,
    /// Présent uniquement dans les interactions (permissions calculées dans le salon).
    #[serde(default)]
    pub permissions: Option<Permissions>,
    #[serde(default)]
    pub communication_disabled_until: Option<String>,
    /// Ajouté par certains événements gateway.
    #[serde(default)]
    pub guild_id: Option<GuildId>,
}

impl Member {
    /// Pseudo serveur, sinon nom global, sinon username (`displayName`).
    pub fn display_name(&self) -> &str {
        if let Some(n) = &self.nick {
            return n;
        }
        self.user.as_ref().map(User::display_name).unwrap_or("")
    }

    pub fn user_id(&self) -> Option<UserId> {
        self.user.as_ref().map(|u| u.id)
    }

    pub fn has_role(&self, role: RoleId) -> bool {
        self.roles.contains(&role)
    }
}
