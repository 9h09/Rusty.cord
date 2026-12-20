//! Événements du gateway (`Events` de discord.js), typés.

use serde::de::DeserializeOwned;
use serde_json::value::RawValue;
use tracing::warn;

use crate::model::*;

/// Événement reçu du gateway. Les gros payloads sont `Box`és pour que l'enum
/// reste petite (≈ 32 octets) dans les files d'attente.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Event {
    Ready(Box<Ready>),
    Resumed,

    GuildCreate(Box<Guild>),
    GuildUpdate(Box<Guild>),
    GuildDelete(UnavailableGuild),
    GuildBanAdd(Box<GuildBanEvent>),
    GuildBanRemove(Box<GuildBanEvent>),
    GuildEmojisUpdate(Box<GuildEmojisUpdate>),

    GuildMemberAdd(Box<Member>),
    GuildMemberUpdate(Box<GuildMemberUpdate>),
    GuildMemberRemove(Box<GuildMemberRemove>),
    GuildMembersChunk(Box<GuildMembersChunk>),

    GuildRoleCreate(Box<GuildRoleEvent>),
    GuildRoleUpdate(Box<GuildRoleEvent>),
    GuildRoleDelete(GuildRoleDelete),

    ChannelCreate(Box<Channel>),
    ChannelUpdate(Box<Channel>),
    ChannelDelete(Box<Channel>),
    ThreadCreate(Box<Channel>),
    ThreadUpdate(Box<Channel>),
    ThreadDelete(Box<Channel>),
    ThreadListSync(Box<ThreadListSync>),

    MessageCreate(Box<Message>),
    MessageUpdate(Box<MessageUpdate>),
    MessageDelete(MessageDelete),
    MessageDeleteBulk(Box<MessageDeleteBulk>),
    MessageReactionAdd(Box<ReactionEvent>),
    MessageReactionRemove(Box<ReactionEvent>),
    MessageReactionRemoveAll(ReactionRemoveAll),

    InteractionCreate(Box<Interaction>),

    TypingStart(Box<TypingStart>),
    PresenceUpdate(Box<PresenceUpdate>),
    VoiceStateUpdate(Box<VoiceState>),
    VoiceServerUpdate(Box<RawValue>),
    InviteCreate(Box<InviteCreate>),
    InviteDelete(Box<InviteDelete>),
    UserUpdate(Box<User>),

    /// Événement non géré nativement : nom + JSON brut (non parsé = 0 coût CPU).
    Unknown {
        name: Box<str>,
        data: Box<RawValue>,
    },
}

fn parse<T: DeserializeOwned>(name: &str, raw: &RawValue) -> Option<T> {
    match serde_json::from_str(raw.get()) {
        Ok(v) => Some(v),
        Err(e) => {
            // Stabilité : un payload inattendu ne fait jamais tomber le shard.
            warn!(event = name, error = %e, "payload gateway non reconnu, transmis en Unknown");
            None
        }
    }
}

impl Event {
    /// Construit l'événement typé à partir du nom (`t`) et des données brutes (`d`).
    pub fn from_dispatch(name: &str, raw: &RawValue) -> Event {
        macro_rules! ev {
            ($variant:ident, box) => {
                parse(name, raw).map(|v| Event::$variant(Box::new(v)))
            };
            ($variant:ident) => {
                parse(name, raw).map(Event::$variant)
            };
        }
        let parsed = match name {
            "READY" => ev!(Ready, box),
            "RESUMED" => Some(Event::Resumed),
            "GUILD_CREATE" => ev!(GuildCreate, box),
            "GUILD_UPDATE" => ev!(GuildUpdate, box),
            "GUILD_DELETE" => ev!(GuildDelete),
            "GUILD_BAN_ADD" => ev!(GuildBanAdd, box),
            "GUILD_BAN_REMOVE" => ev!(GuildBanRemove, box),
            "GUILD_EMOJIS_UPDATE" => ev!(GuildEmojisUpdate, box),
            "GUILD_MEMBER_ADD" => ev!(GuildMemberAdd, box),
            "GUILD_MEMBER_UPDATE" => ev!(GuildMemberUpdate, box),
            "GUILD_MEMBER_REMOVE" => ev!(GuildMemberRemove, box),
            "GUILD_MEMBERS_CHUNK" => ev!(GuildMembersChunk, box),
            "GUILD_ROLE_CREATE" => ev!(GuildRoleCreate, box),
            "GUILD_ROLE_UPDATE" => ev!(GuildRoleUpdate, box),
            "GUILD_ROLE_DELETE" => ev!(GuildRoleDelete),
            "CHANNEL_CREATE" => ev!(ChannelCreate, box),
            "CHANNEL_UPDATE" => ev!(ChannelUpdate, box),
            "CHANNEL_DELETE" => ev!(ChannelDelete, box),
            "THREAD_CREATE" => ev!(ThreadCreate, box),
            "THREAD_UPDATE" => ev!(ThreadUpdate, box),
            "THREAD_DELETE" => ev!(ThreadDelete, box),
            "THREAD_LIST_SYNC" => ev!(ThreadListSync, box),
            "MESSAGE_CREATE" => ev!(MessageCreate, box),
            "MESSAGE_UPDATE" => ev!(MessageUpdate, box),
            "MESSAGE_DELETE" => ev!(MessageDelete),
            "MESSAGE_DELETE_BULK" => ev!(MessageDeleteBulk, box),
            "MESSAGE_REACTION_ADD" => ev!(MessageReactionAdd, box),
            "MESSAGE_REACTION_REMOVE" => ev!(MessageReactionRemove, box),
            "MESSAGE_REACTION_REMOVE_ALL" => ev!(MessageReactionRemoveAll),
            "INTERACTION_CREATE" => ev!(InteractionCreate, box),
            "TYPING_START" => ev!(TypingStart, box),
            "PRESENCE_UPDATE" => ev!(PresenceUpdate, box),
            "VOICE_STATE_UPDATE" => ev!(VoiceStateUpdate, box),
            "VOICE_SERVER_UPDATE" => Some(Event::VoiceServerUpdate(raw.to_owned())),
            "INVITE_CREATE" => ev!(InviteCreate, box),
            "INVITE_DELETE" => ev!(InviteDelete, box),
            "USER_UPDATE" => ev!(UserUpdate, box),
            _ => None,
        };
        parsed.unwrap_or_else(|| Event::Unknown {
            name: name.into(),
            data: raw.to_owned(),
        })
    }

    /// Nom Discord de l'événement (`MESSAGE_CREATE`…).
    pub fn name(&self) -> &str {
        match self {
            Event::Ready(_) => "READY",
            Event::Resumed => "RESUMED",
            Event::GuildCreate(_) => "GUILD_CREATE",
            Event::GuildUpdate(_) => "GUILD_UPDATE",
            Event::GuildDelete(_) => "GUILD_DELETE",
            Event::GuildBanAdd(_) => "GUILD_BAN_ADD",
            Event::GuildBanRemove(_) => "GUILD_BAN_REMOVE",
            Event::GuildEmojisUpdate(_) => "GUILD_EMOJIS_UPDATE",
            Event::GuildMemberAdd(_) => "GUILD_MEMBER_ADD",
            Event::GuildMemberUpdate(_) => "GUILD_MEMBER_UPDATE",
            Event::GuildMemberRemove(_) => "GUILD_MEMBER_REMOVE",
            Event::GuildMembersChunk(_) => "GUILD_MEMBERS_CHUNK",
            Event::GuildRoleCreate(_) => "GUILD_ROLE_CREATE",
            Event::GuildRoleUpdate(_) => "GUILD_ROLE_UPDATE",
            Event::GuildRoleDelete(_) => "GUILD_ROLE_DELETE",
            Event::ChannelCreate(_) => "CHANNEL_CREATE",
            Event::ChannelUpdate(_) => "CHANNEL_UPDATE",
            Event::ChannelDelete(_) => "CHANNEL_DELETE",
            Event::ThreadCreate(_) => "THREAD_CREATE",
            Event::ThreadUpdate(_) => "THREAD_UPDATE",
            Event::ThreadDelete(_) => "THREAD_DELETE",
            Event::ThreadListSync(_) => "THREAD_LIST_SYNC",
            Event::MessageCreate(_) => "MESSAGE_CREATE",
            Event::MessageUpdate(_) => "MESSAGE_UPDATE",
            Event::MessageDelete(_) => "MESSAGE_DELETE",
            Event::MessageDeleteBulk(_) => "MESSAGE_DELETE_BULK",
            Event::MessageReactionAdd(_) => "MESSAGE_REACTION_ADD",
            Event::MessageReactionRemove(_) => "MESSAGE_REACTION_REMOVE",
            Event::MessageReactionRemoveAll(_) => "MESSAGE_REACTION_REMOVE_ALL",
            Event::InteractionCreate(_) => "INTERACTION_CREATE",
            Event::TypingStart(_) => "TYPING_START",
            Event::PresenceUpdate(_) => "PRESENCE_UPDATE",
            Event::VoiceStateUpdate(_) => "VOICE_STATE_UPDATE",
            Event::VoiceServerUpdate(_) => "VOICE_SERVER_UPDATE",
            Event::InviteCreate(_) => "INVITE_CREATE",
            Event::InviteDelete(_) => "INVITE_DELETE",
            Event::UserUpdate(_) => "USER_UPDATE",
            Event::Unknown { name, .. } => name,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(s: &str) -> Box<RawValue> {
        RawValue::from_string(s.to_owned()).unwrap()
    }

    #[test]
    fn small_enum() {
        assert!(
            std::mem::size_of::<Event>() <= 40,
            "taille = {}",
            std::mem::size_of::<Event>()
        );
    }

    #[test]
    fn message_create() {
        let r = raw(
            r#"{"id":"1","channel_id":"2","author":{"id":"3","username":"a"},"content":"!ping","type":0,"timestamp":"x"}"#,
        );
        match Event::from_dispatch("MESSAGE_CREATE", &r) {
            Event::MessageCreate(m) => assert_eq!(m.content, "!ping"),
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn bad_payload_becomes_unknown() {
        let r = raw(r#"{"pas":"un message"}"#);
        assert!(matches!(
            Event::from_dispatch("MESSAGE_CREATE", &r),
            Event::Unknown { .. }
        ));
        assert!(matches!(
            Event::from_dispatch("NOUVEL_EVENT", &r),
            Event::Unknown { .. }
        ));
    }
}
