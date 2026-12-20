//! Construction de messages (`MessageCreateOptions` / `MessageEditOptions`).

use bytes::Bytes;
use serde::Serialize;

use super::component::Component;
use crate::model::embed::Embed;
use crate::model::id::{MessageId, RoleId, StickerId, UserId};
use crate::model::message::{MessageFlags, MessageReference};

/// Fichier joint (`AttachmentBuilder`). Le contenu est un `Bytes` : cloner un
/// message (ex. retry après 429) ne recopie jamais les données.
#[derive(Clone, Debug)]
pub struct CreateAttachment {
    pub filename: String,
    pub data: Bytes,
    pub description: Option<String>,
}

impl CreateAttachment {
    pub fn bytes(data: impl Into<Bytes>, filename: impl Into<String>) -> Self {
        Self {
            filename: filename.into(),
            data: data.into(),
            description: None,
        }
    }

    /// Lit un fichier depuis le disque.
    pub async fn path(path: impl AsRef<std::path::Path>) -> std::io::Result<Self> {
        let path = path.as_ref();
        let data = tokio::fs::read(path).await?;
        let filename = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        Ok(Self::bytes(data, filename))
    }

    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = Some(d.into());
        self
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct AttachmentMeta<'a> {
    pub id: usize,
    pub filename: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<&'a str>,
}

/// Contrôle des mentions (`allowedMentions`).
#[derive(Clone, Debug, Default, Serialize)]
pub struct AllowedMentions {
    pub parse: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub users: Vec<UserId>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<RoleId>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub replied_user: bool,
}

impl AllowedMentions {
    /// Aucune mention ne notifie (recommandé pour du contenu saisi par des utilisateurs).
    pub fn none() -> Self {
        Self::default()
    }

    pub fn all() -> Self {
        Self {
            parse: vec!["users", "roles", "everyone"],
            replied_user: true,
            ..Default::default()
        }
    }

    pub fn users(mut self, ids: impl IntoIterator<Item = UserId>) -> Self {
        self.users.extend(ids);
        self
    }

    pub fn roles(mut self, ids: impl IntoIterator<Item = RoleId>) -> Self {
        self.roles.extend(ids);
        self
    }

    pub fn replied_user(mut self, v: bool) -> Self {
        self.replied_user = v;
        self
    }
}

/// Message à envoyer. Sert aussi pour les réponses d'interaction, les followups et les webhooks.
#[derive(Clone, Debug, Default, Serialize)]
pub struct CreateMessage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub embeds: Vec<Embed>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<Component>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_mentions: Option<AllowedMentions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_reference: Option<MessageReference>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sticker_ids: Vec<StickerId>,
    #[serde(skip_serializing_if = "MessageFlags::is_empty")]
    pub flags: MessageFlags,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tts: bool,
    /// Webhooks uniquement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// Webhooks uniquement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    #[serde(skip)]
    pub files: Vec<CreateAttachment>,
}

impl CreateMessage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn content(mut self, c: impl Into<String>) -> Self {
        self.content = Some(c.into());
        self
    }

    pub fn embed(mut self, e: Embed) -> Self {
        self.embeds.push(e);
        self
    }

    pub fn embeds(mut self, e: impl IntoIterator<Item = Embed>) -> Self {
        self.embeds.extend(e);
        self
    }

    pub fn components(mut self, c: impl IntoIterator<Item = impl Into<Component>>) -> Self {
        self.components.extend(c.into_iter().map(Into::into));
        self
    }

    pub fn component(mut self, c: impl Into<Component>) -> Self {
        self.components.push(c.into());
        self
    }

    pub fn allowed_mentions(mut self, a: AllowedMentions) -> Self {
        self.allowed_mentions = Some(a);
        self
    }

    /// Réponse à un message (`reply`). `fail_if_not_exists = false` : pas d'erreur si supprimé.
    pub fn reply_to(mut self, id: MessageId) -> Self {
        self.message_reference = Some(MessageReference {
            message_id: Some(id),
            fail_if_not_exists: Some(false),
            ..Default::default()
        });
        self
    }

    pub fn file(mut self, f: CreateAttachment) -> Self {
        self.files.push(f);
        self
    }

    pub fn flags(mut self, f: MessageFlags) -> Self {
        self.flags |= f;
        self
    }

    /// Visible uniquement par l'auteur de l'interaction.
    pub fn ephemeral(self, e: bool) -> Self {
        if e {
            self.flags(MessageFlags::EPHEMERAL)
        } else {
            self
        }
    }

    pub fn suppress_notifications(self) -> Self {
        self.flags(MessageFlags::SUPPRESS_NOTIFICATIONS)
    }

    pub fn tts(mut self, t: bool) -> Self {
        self.tts = t;
        self
    }

    /// Pseudo du webhook (exécution de webhook uniquement).
    pub fn username(mut self, u: impl Into<String>) -> Self {
        self.username = Some(u.into());
        self
    }

    pub fn avatar_url(mut self, u: impl Into<String>) -> Self {
        self.avatar_url = Some(u.into());
        self
    }

    pub fn validate(&self) -> crate::Result<()> {
        if let Some(c) = &self.content {
            if c.chars().count() > 2000 {
                return Err(crate::Error::Validation("content > 2000 caractères".into()));
            }
        }
        if self.embeds.len() > 10 {
            return Err(crate::Error::Validation("plus de 10 embeds".into()));
        }
        let total: usize = self.embeds.iter().map(Embed::length).sum();
        if total > 6000 {
            return Err(crate::Error::Validation(
                "embeds : total > 6000 caractères".into(),
            ));
        }
        for e in &self.embeds {
            e.validate()?;
        }
        if self.components.len() > 40 {
            return Err(crate::Error::Validation("trop de composants".into()));
        }
        if self.files.len() > 10 {
            return Err(crate::Error::Validation("plus de 10 fichiers".into()));
        }
        Ok(())
    }
}

impl From<&str> for CreateMessage {
    fn from(s: &str) -> Self {
        CreateMessage::new().content(s)
    }
}

impl From<String> for CreateMessage {
    fn from(s: String) -> Self {
        CreateMessage::new().content(s)
    }
}

impl From<Embed> for CreateMessage {
    fn from(e: Embed) -> Self {
        CreateMessage::new().embed(e)
    }
}

/// Modification d'un message. Les `Option<Option<…>>` permettent de distinguer
/// « ne pas toucher » (`None`) et « effacer » (`Some(None)` / vecteur vide).
#[derive(Clone, Debug, Default, Serialize)]
pub struct EditMessage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub embeds: Option<Vec<Embed>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub components: Option<Vec<Component>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_mentions: Option<AllowedMentions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flags: Option<MessageFlags>,
    #[serde(skip)]
    pub files: Vec<CreateAttachment>,
}

impl EditMessage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn content(mut self, c: impl Into<String>) -> Self {
        self.content = Some(Some(c.into()));
        self
    }

    pub fn clear_content(mut self) -> Self {
        self.content = Some(None);
        self
    }

    pub fn embeds(mut self, e: impl IntoIterator<Item = Embed>) -> Self {
        self.embeds = Some(e.into_iter().collect());
        self
    }

    pub fn components(mut self, c: impl IntoIterator<Item = impl Into<Component>>) -> Self {
        self.components = Some(c.into_iter().map(Into::into).collect());
        self
    }

    /// Retire tous les composants (ex. désactiver les boutons après usage).
    pub fn clear_components(mut self) -> Self {
        self.components = Some(Vec::new());
        self
    }

    pub fn allowed_mentions(mut self, a: AllowedMentions) -> Self {
        self.allowed_mentions = Some(a);
        self
    }

    pub fn file(mut self, f: CreateAttachment) -> Self {
        self.files.push(f);
        self
    }
}

impl From<&str> for EditMessage {
    fn from(s: &str) -> Self {
        EditMessage::new().content(s)
    }
}

impl From<String> for EditMessage {
    fn from(s: String) -> Self {
        EditMessage::new().content(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_json() {
        let m = CreateMessage::new().content("yo").ephemeral(true);
        assert_eq!(
            serde_json::to_string(&m).unwrap(),
            r#"{"content":"yo","flags":64}"#
        );
        let e = EditMessage::new().clear_content().clear_components();
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"content":null,"components":[]}"#
        );
    }

    #[test]
    fn too_long() {
        assert!(CreateMessage::from("x".repeat(2001)).validate().is_err());
    }
}
