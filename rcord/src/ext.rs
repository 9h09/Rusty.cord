//! Méthodes pratiques façon discord.js : `message.reply()`, `interaction.reply()`,
//! `channel.send()`, `member.kick()`…
//!
//! Elles acceptent tout ce qui donne accès au client REST : `&ctx`, `&ctx.http`,
//! un `Arc<Http>`…

use std::time::Duration;

use crate::builder::*;
use crate::error::Result;
use crate::http::Http;
use crate::model::*;

// ---------------------------------------------------------------- Message

impl Message {
    /// `message.reply(...)` : répond en citant le message, sans ping de l'auteur.
    pub async fn reply(
        &self,
        http: impl AsRef<Http>,
        msg: impl Into<CreateMessage>,
    ) -> Result<Message> {
        let mut msg = msg.into().reply_to(self.id);
        if msg.allowed_mentions.is_none() {
            msg.allowed_mentions = Some(AllowedMentions {
                parse: vec!["users", "roles"],
                ..Default::default()
            });
        }
        http.as_ref().send_message(self.channel_id, &msg).await
    }

    /// Répond en mentionnant l'auteur (notification).
    pub async fn reply_ping(
        &self,
        http: impl AsRef<Http>,
        msg: impl Into<CreateMessage>,
    ) -> Result<Message> {
        let msg = msg
            .into()
            .reply_to(self.id)
            .allowed_mentions(AllowedMentions::all());
        http.as_ref().send_message(self.channel_id, &msg).await
    }

    pub async fn edit(
        &self,
        http: impl AsRef<Http>,
        edit: impl Into<EditMessage>,
    ) -> Result<Message> {
        http.as_ref()
            .edit_message(self.channel_id, self.id, &edit.into())
            .await
    }

    pub async fn delete(&self, http: impl AsRef<Http>) -> Result<()> {
        http.as_ref()
            .delete_message(self.channel_id, self.id, None)
            .await
    }

    /// `message.react('👍')`
    pub async fn react(&self, http: impl AsRef<Http>, emoji: impl Into<Emoji>) -> Result<()> {
        http.as_ref()
            .create_reaction(self.channel_id, self.id, &emoji.into())
            .await
    }

    pub async fn pin(&self, http: impl AsRef<Http>) -> Result<()> {
        http.as_ref()
            .pin_message(self.channel_id, self.id, None)
            .await
    }

    pub async fn unpin(&self, http: impl AsRef<Http>) -> Result<()> {
        http.as_ref()
            .unpin_message(self.channel_id, self.id, None)
            .await
    }

    pub async fn start_thread(&self, http: impl AsRef<Http>, name: &str) -> Result<Channel> {
        http.as_ref()
            .create_thread_from_message(self.channel_id, self.id, name, None)
            .await
    }
}

impl From<&str> for Emoji {
    fn from(s: &str) -> Self {
        parse_emoji(s).unwrap_or_else(|| Emoji::unicode(s))
    }
}

impl From<char> for Emoji {
    fn from(c: char) -> Self {
        Emoji::unicode(c.to_string())
    }
}

/// Parse `<:nom:id>` / `<a:nom:id>` / `nom:id`.
pub fn parse_emoji(s: &str) -> Option<Emoji> {
    let inner = s
        .strip_prefix('<')
        .and_then(|x| x.strip_suffix('>'))
        .unwrap_or(s);
    let (animated, inner) = match inner.strip_prefix("a:") {
        Some(rest) => (true, rest),
        None => (false, inner.strip_prefix(':').unwrap_or(inner)),
    };
    let (name, id) = inner.rsplit_once(':')?;
    let id: u64 = id.parse().ok()?;
    Some(Emoji::custom(EmojiId(id), name, animated))
}

// ---------------------------------------------------------------- Salons

impl ChannelId {
    /// `channel.send(...)`
    pub async fn send(
        self,
        http: impl AsRef<Http>,
        msg: impl Into<CreateMessage>,
    ) -> Result<Message> {
        http.as_ref().send_message(self, &msg.into()).await
    }

    pub async fn fetch(self, http: impl AsRef<Http>) -> Result<Channel> {
        http.as_ref().get_channel(self).await
    }

    pub async fn message(self, http: impl AsRef<Http>, id: MessageId) -> Result<Message> {
        http.as_ref().get_message(self, id).await
    }

    /// `channel.messages.fetch({ limit })`
    pub async fn messages(self, http: impl AsRef<Http>, limit: u8) -> Result<Vec<Message>> {
        http.as_ref().get_messages(self, limit, None, None).await
    }

    /// `channel.bulkDelete(n)` : supprime les `n` derniers messages de moins de 14 jours.
    /// Renvoie le nombre de messages supprimés.
    pub async fn bulk_delete_last(self, http: impl AsRef<Http>, n: u8) -> Result<usize> {
        let http = http.as_ref();
        let limit_ms = crate::util::now_ms().saturating_sub(14 * 24 * 3600 * 1000 - 60_000);
        let ids: Vec<MessageId> = http
            .get_messages(self, n.clamp(1, 100), None, None)
            .await?
            .into_iter()
            .map(|m| m.id)
            .filter(|id| id.created_at_ms() > limit_ms)
            .collect();
        http.bulk_delete(self, &ids, None).await?;
        Ok(ids.len())
    }

    /// Affiche « X est en train d'écrire… » (~10 s).
    pub async fn typing(self, http: impl AsRef<Http>) -> Result<()> {
        http.as_ref().trigger_typing(self).await
    }
}

// ---------------------------------------------------------------- Utilisateurs

impl UserId {
    pub async fn fetch(self, http: impl AsRef<Http>) -> Result<User> {
        http.as_ref().get_user(self).await
    }

    /// `user.send(...)` : message privé.
    pub async fn dm(
        self,
        http: impl AsRef<Http>,
        msg: impl Into<CreateMessage>,
    ) -> Result<Message> {
        let http = http.as_ref();
        let channel = http.create_dm(self).await?;
        http.send_message(channel.id, &msg.into()).await
    }
}

impl User {
    pub async fn dm(
        &self,
        http: impl AsRef<Http>,
        msg: impl Into<CreateMessage>,
    ) -> Result<Message> {
        self.id.dm(http, msg).await
    }
}

// ---------------------------------------------------------------- Serveurs

impl GuildId {
    pub async fn fetch(self, http: impl AsRef<Http>) -> Result<Guild> {
        http.as_ref().get_guild(self, true).await
    }

    pub async fn member(self, http: impl AsRef<Http>, user: UserId) -> Result<Member> {
        http.as_ref().get_member(self, user).await
    }

    pub async fn kick(
        self,
        http: impl AsRef<Http>,
        user: UserId,
        reason: Option<&str>,
    ) -> Result<()> {
        http.as_ref().kick_member(self, user, reason).await
    }

    pub async fn ban(
        self,
        http: impl AsRef<Http>,
        user: UserId,
        delete_messages: Duration,
        reason: Option<&str>,
    ) -> Result<()> {
        http.as_ref()
            .ban_member(self, user, delete_messages.as_secs() as u32, reason)
            .await
    }

    pub async fn unban(
        self,
        http: impl AsRef<Http>,
        user: UserId,
        reason: Option<&str>,
    ) -> Result<()> {
        http.as_ref().unban_member(self, user, reason).await
    }

    pub async fn timeout(
        self,
        http: impl AsRef<Http>,
        user: UserId,
        d: Duration,
        reason: Option<&str>,
    ) -> Result<Member> {
        http.as_ref()
            .timeout_member(self, user, Some(d), reason)
            .await
    }

    pub async fn add_role(
        self,
        http: impl AsRef<Http>,
        user: UserId,
        role: RoleId,
        reason: Option<&str>,
    ) -> Result<()> {
        http.as_ref()
            .add_member_role(self, user, role, reason)
            .await
    }

    pub async fn remove_role(
        self,
        http: impl AsRef<Http>,
        user: UserId,
        role: RoleId,
        reason: Option<&str>,
    ) -> Result<()> {
        http.as_ref()
            .remove_member_role(self, user, role, reason)
            .await
    }

    /// Enregistre les commandes de ce serveur (instantané, idéal en développement).
    pub async fn set_commands(
        self,
        http: impl AsRef<Http>,
        cmds: &[CreateCommand],
    ) -> Result<Vec<Command>> {
        http.as_ref().set_guild_commands(self, cmds).await
    }
}

// ---------------------------------------------------------------- Interactions

impl Interaction {
    /// Réponse initiale générique.
    pub async fn respond_with(
        &self,
        http: impl AsRef<Http>,
        r: CreateInteractionResponse,
    ) -> Result<()> {
        http.as_ref()
            .create_interaction_response(self.id, &self.token, &r)
            .await
    }

    /// `interaction.reply(...)`
    pub async fn reply(&self, http: impl AsRef<Http>, msg: impl Into<CreateMessage>) -> Result<()> {
        self.respond_with(http, CreateInteractionResponse::Message(msg.into()))
            .await
    }

    /// `interaction.reply({ content, ephemeral: true })`
    pub async fn reply_ephemeral(
        &self,
        http: impl AsRef<Http>,
        msg: impl Into<CreateMessage>,
    ) -> Result<()> {
        self.reply(http, msg.into().ephemeral(true)).await
    }

    /// `interaction.deferReply({ ephemeral })` — à utiliser si le traitement dépasse 3 s.
    pub async fn defer(&self, http: impl AsRef<Http>, ephemeral: bool) -> Result<()> {
        self.respond_with(http, CreateInteractionResponse::Defer { ephemeral })
            .await
    }

    /// `interaction.deferUpdate()` (boutons / menus).
    pub async fn defer_update(&self, http: impl AsRef<Http>) -> Result<()> {
        self.respond_with(http, CreateInteractionResponse::DeferUpdate)
            .await
    }

    /// `interaction.update(...)` (boutons / menus) : modifie le message d'origine.
    pub async fn update(
        &self,
        http: impl AsRef<Http>,
        msg: impl Into<CreateMessage>,
    ) -> Result<()> {
        self.respond_with(http, CreateInteractionResponse::UpdateMessage(msg.into()))
            .await
    }

    /// `interaction.showModal(modal)`
    pub async fn show_modal(&self, http: impl AsRef<Http>, modal: Modal) -> Result<()> {
        self.respond_with(http, CreateInteractionResponse::Modal(modal))
            .await
    }

    /// `interaction.respond(choices)` (autocomplete). Tronqué à 25 choix.
    pub async fn autocomplete(
        &self,
        http: impl AsRef<Http>,
        mut choices: Vec<CommandChoice>,
    ) -> Result<()> {
        choices.truncate(25);
        self.respond_with(http, CreateInteractionResponse::Autocomplete(choices))
            .await
    }

    /// `interaction.editReply(...)`
    pub async fn edit_reply(
        &self,
        http: impl AsRef<Http>,
        edit: impl Into<EditMessage>,
    ) -> Result<Message> {
        http.as_ref()
            .edit_original_response(self.application_id, &self.token, &edit.into())
            .await
    }

    /// `interaction.fetchReply()`
    pub async fn fetch_reply(&self, http: impl AsRef<Http>) -> Result<Message> {
        http.as_ref()
            .get_original_response(self.application_id, &self.token)
            .await
    }

    /// `interaction.deleteReply()`
    pub async fn delete_reply(&self, http: impl AsRef<Http>) -> Result<()> {
        http.as_ref()
            .delete_original_response(self.application_id, &self.token)
            .await
    }

    /// `interaction.followUp(...)`
    pub async fn follow_up(
        &self,
        http: impl AsRef<Http>,
        msg: impl Into<CreateMessage>,
    ) -> Result<Message> {
        http.as_ref()
            .create_followup(self.application_id, &self.token, &msg.into())
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_parsing() {
        let e: Emoji = "<a:dance:123>".into();
        assert_eq!(e.id, Some(EmojiId(123)));
        assert!(e.animated);
        assert_eq!(e.reaction_path(), "dance%3A123");
        let e: Emoji = "👍".into();
        assert_eq!(e.id, None);
        assert_eq!(e.to_string(), "👍");
    }
}
