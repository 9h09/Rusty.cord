//! Cache en mémoire, configurable ressource par ressource.
//!
//! Contrairement à discord.js qui met tout en cache par défaut, ici chaque
//! ressource est opt-in et le cache des messages est **désactivé** par défaut :
//! c'est de loin le premier poste de RAM d'un bot.

use std::collections::VecDeque;
use std::sync::RwLock;

use bitflags::bitflags;
use dashmap::{DashMap, DashSet};

use crate::gateway::Event;
use crate::model::*;

bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct CacheFlags: u32 {
        const GUILDS = 1 << 0;
        const CHANNELS = 1 << 1;
        const ROLES = 1 << 2;
        const MEMBERS = 1 << 3;
        const USERS = 1 << 4;
        const MESSAGES = 1 << 5;
        const EMOJIS = 1 << 6;
    }
}

#[derive(Clone, Debug)]
pub struct CacheConfig {
    pub resources: CacheFlags,
    /// Messages gardés par salon si `MESSAGES` est actif (discord.js : 200).
    pub max_messages_per_channel: usize,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            resources: CacheFlags::GUILDS
                | CacheFlags::CHANNELS
                | CacheFlags::ROLES
                | CacheFlags::MEMBERS,
            max_messages_per_channel: 0,
        }
    }
}

impl CacheConfig {
    /// Aucun cache : RAM minimale, tout passe par l'API.
    pub fn none() -> Self {
        Self {
            resources: CacheFlags::empty(),
            max_messages_per_channel: 0,
        }
    }

    /// Tout en cache, comme discord.js (200 messages par salon).
    pub fn all() -> Self {
        Self {
            resources: CacheFlags::all(),
            max_messages_per_channel: 200,
        }
    }

    pub fn messages(mut self, per_channel: usize) -> Self {
        self.max_messages_per_channel = per_channel;
        if per_channel > 0 {
            self.resources |= CacheFlags::MESSAGES;
        } else {
            self.resources -= CacheFlags::MESSAGES;
        }
        self
    }
}

/// Ancienne valeur d'un objet modifié/supprimé (`oldMessage`, `oldMember`…).
#[derive(Debug, Clone)]
pub enum CachedOld {
    Message(Box<Message>),
    Messages(Vec<Message>),
    Member(Box<Member>),
    Guild(Box<Guild>),
    Channel(Box<Channel>),
    Role(Box<Role>),
}

#[derive(Debug, Clone)]
struct CachedRole {
    guild_id: GuildId,
    role: Role,
}

#[derive(Debug)]
pub struct Cache {
    config: CacheConfig,
    current_user: RwLock<Option<User>>,
    guilds: DashMap<GuildId, Guild>,
    unavailable_guilds: DashSet<GuildId>,
    channels: DashMap<ChannelId, Channel>,
    roles: DashMap<RoleId, CachedRole>,
    members: DashMap<(GuildId, UserId), Member>,
    users: DashMap<UserId, User>,
    messages: DashMap<ChannelId, VecDeque<Message>>,
}

impl Cache {
    pub fn new(config: CacheConfig) -> Self {
        Self {
            config,
            current_user: RwLock::new(None),
            guilds: DashMap::new(),
            unavailable_guilds: DashSet::new(),
            channels: DashMap::new(),
            roles: DashMap::new(),
            members: DashMap::new(),
            users: DashMap::new(),
            messages: DashMap::new(),
        }
    }

    #[inline]
    fn on(&self, f: CacheFlags) -> bool {
        self.config.resources.contains(f)
    }

    // ------------------------------------------------------------------
    // Lecture
    // ------------------------------------------------------------------

    /// L'utilisateur du bot (`client.user`).
    pub fn current_user(&self) -> Option<User> {
        self.current_user
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn guild(&self, id: GuildId) -> Option<Guild> {
        self.guilds.get(&id).map(|g| g.clone())
    }

    /// Lecture sans copie : la closure reçoit une référence.
    pub fn with_guild<R>(&self, id: GuildId, f: impl FnOnce(&Guild) -> R) -> Option<R> {
        self.guilds.get(&id).map(|g| f(&g))
    }

    pub fn guild_ids(&self) -> Vec<GuildId> {
        self.guilds.iter().map(|g| *g.key()).collect()
    }

    pub fn guild_count(&self) -> usize {
        self.guilds.len() + self.unavailable_guilds.len()
    }

    pub fn channel(&self, id: ChannelId) -> Option<Channel> {
        self.channels.get(&id).map(|c| c.clone())
    }

    pub fn guild_channels(&self, guild: GuildId) -> Vec<Channel> {
        self.channels
            .iter()
            .filter(|c| c.guild_id == Some(guild))
            .map(|c| c.clone())
            .collect()
    }

    pub fn role(&self, id: RoleId) -> Option<Role> {
        self.roles.get(&id).map(|r| r.role.clone())
    }

    pub fn guild_roles(&self, guild: GuildId) -> Vec<Role> {
        self.roles
            .iter()
            .filter(|r| r.guild_id == guild)
            .map(|r| r.role.clone())
            .collect()
    }

    pub fn member(&self, guild: GuildId, user: UserId) -> Option<Member> {
        self.members.get(&(guild, user)).map(|m| m.clone())
    }

    pub fn user(&self, id: UserId) -> Option<User> {
        if let Some(u) = self.users.get(&id) {
            return Some(u.clone());
        }
        self.members
            .iter()
            .find_map(|m| m.user.as_ref().filter(|u| u.id == id).cloned())
    }

    pub fn message(&self, channel: ChannelId, id: MessageId) -> Option<Message> {
        self.messages
            .get(&channel)?
            .iter()
            .find(|m| m.id == id)
            .cloned()
    }

    /// Messages en cache d'un salon, du plus ancien au plus récent.
    pub fn channel_messages(&self, channel: ChannelId) -> Vec<Message> {
        self.messages
            .get(&channel)
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Calcule les permissions d'un membre dans un serveur (rôles uniquement).
    pub fn member_guild_permissions(&self, guild: GuildId, user: UserId) -> Option<Permissions> {
        let owner = self.with_guild(guild, |g| g.owner_id)?;
        if owner == Some(user) {
            return Some(Permissions::all());
        }
        let member = self.member(guild, user)?;
        let everyone = self
            .roles
            .get(&RoleId(guild.0))
            .map(|r| r.role.permissions)
            .unwrap_or_default();
        let perms = member
            .roles
            .iter()
            .filter_map(|r| self.roles.get(r).map(|r| r.role.permissions))
            .fold(everyone, |acc, p| acc | p);
        Some(if perms.contains(Permissions::ADMINISTRATOR) {
            Permissions::all()
        } else {
            perms
        })
    }

    /// Statistiques pour surveiller la RAM.
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            guilds: self.guilds.len(),
            channels: self.channels.len(),
            roles: self.roles.len(),
            members: self.members.len(),
            users: self.users.len(),
            messages: self.messages.iter().map(|q| q.len()).sum(),
        }
    }

    // ------------------------------------------------------------------
    // Mise à jour depuis le gateway
    // ------------------------------------------------------------------

    /// Met à jour le cache et renvoie l'ancienne valeur quand elle existe.
    pub fn update(&self, event: &Event) -> Option<CachedOld> {
        match event {
            Event::Ready(r) => {
                *self.current_user.write().unwrap_or_else(|e| e.into_inner()) =
                    Some(r.user.clone());
                if self.on(CacheFlags::GUILDS) {
                    for g in &r.guilds {
                        self.unavailable_guilds.insert(g.id);
                    }
                }
                None
            }
            Event::UserUpdate(u) => {
                *self.current_user.write().unwrap_or_else(|e| e.into_inner()) = Some((**u).clone());
                None
            }
            Event::GuildCreate(g) | Event::GuildUpdate(g) => self.upsert_guild(g),
            Event::GuildDelete(g) => {
                if g.unavailable {
                    self.unavailable_guilds.insert(g.id);
                    return None;
                }
                self.unavailable_guilds.remove(&g.id);
                self.channels.retain(|_, c| c.guild_id != Some(g.id));
                self.roles.retain(|_, r| r.guild_id != g.id);
                self.members.retain(|k, _| k.0 != g.id);
                self.guilds
                    .remove(&g.id)
                    .map(|(_, old)| CachedOld::Guild(Box::new(old)))
            }
            Event::GuildEmojisUpdate(e) if self.on(CacheFlags::EMOJIS) => {
                if let Some(mut g) = self.guilds.get_mut(&e.guild_id) {
                    g.emojis = e.emojis.clone();
                }
                None
            }
            Event::ChannelCreate(c)
            | Event::ChannelUpdate(c)
            | Event::ThreadCreate(c)
            | Event::ThreadUpdate(c) => {
                if !self.on(CacheFlags::CHANNELS) {
                    return None;
                }
                self.channels
                    .insert(c.id, (**c).clone())
                    .map(|o| CachedOld::Channel(Box::new(o)))
            }
            Event::ChannelDelete(c) | Event::ThreadDelete(c) => {
                self.messages.remove(&c.id);
                self.channels
                    .remove(&c.id)
                    .map(|(_, o)| CachedOld::Channel(Box::new(o)))
            }
            Event::ThreadListSync(t) if self.on(CacheFlags::CHANNELS) => {
                for th in &t.threads {
                    self.channels.insert(th.id, th.clone());
                }
                None
            }
            Event::GuildRoleCreate(r) | Event::GuildRoleUpdate(r) => {
                if !self.on(CacheFlags::ROLES) {
                    return None;
                }
                self.roles
                    .insert(
                        r.role.id,
                        CachedRole {
                            guild_id: r.guild_id,
                            role: r.role.clone(),
                        },
                    )
                    .map(|o| CachedOld::Role(Box::new(o.role)))
            }
            Event::GuildRoleDelete(r) => self
                .roles
                .remove(&r.role_id)
                .map(|(_, o)| CachedOld::Role(Box::new(o.role))),
            Event::GuildMemberAdd(m) => {
                if let (Some(g), Some(u)) = (m.guild_id, m.user.as_ref()) {
                    self.store_member(g, (**m).clone(), u);
                    if let Some(mut guild) = self.guilds.get_mut(&g) {
                        guild.member_count = guild.member_count.map(|c| c + 1);
                    }
                }
                None
            }
            Event::GuildMemberUpdate(u) => {
                if !self.on(CacheFlags::MEMBERS) {
                    return None;
                }
                let key = (u.guild_id, u.user.id);
                let mut entry = self.members.entry(key).or_insert_with(|| Member {
                    user: Some(u.user.clone()),
                    nick: None,
                    avatar: None,
                    roles: Vec::new(),
                    joined_at: None,
                    premium_since: None,
                    deaf: false,
                    mute: false,
                    pending: false,
                    flags: 0,
                    permissions: None,
                    communication_disabled_until: None,
                    guild_id: Some(u.guild_id),
                });
                let old = entry.clone();
                entry.user = Some(u.user.clone());
                entry.nick = u.nick.clone();
                entry.avatar = u.avatar.clone();
                entry.roles = u.roles.clone();
                entry.premium_since = u.premium_since.clone();
                entry.pending = u.pending;
                entry.communication_disabled_until = u.communication_disabled_until.clone();
                if u.joined_at.is_some() {
                    entry.joined_at = u.joined_at.clone();
                }
                Some(CachedOld::Member(Box::new(old)))
            }
            Event::GuildMemberRemove(r) => {
                if let Some(mut guild) = self.guilds.get_mut(&r.guild_id) {
                    guild.member_count = guild.member_count.map(|c| c.saturating_sub(1));
                }
                self.members
                    .remove(&(r.guild_id, r.user.id))
                    .map(|(_, o)| CachedOld::Member(Box::new(o)))
            }
            Event::GuildMembersChunk(c) => {
                for m in &c.members {
                    if let Some(u) = m.user.as_ref() {
                        self.store_member(c.guild_id, m.clone(), u);
                    }
                }
                None
            }
            Event::MessageCreate(m) => {
                if let Some(mut ch) = self.channels.get_mut(&m.channel_id) {
                    ch.last_message_id = Some(m.id);
                }
                if self.on(CacheFlags::USERS) {
                    self.users.insert(m.author.id, m.author.clone());
                }
                let max = self.config.max_messages_per_channel;
                if self.on(CacheFlags::MESSAGES) && max > 0 {
                    let mut q = self.messages.entry(m.channel_id).or_default();
                    if q.len() >= max {
                        q.pop_front();
                    }
                    q.push_back((**m).clone());
                }
                None
            }
            Event::MessageUpdate(u) => {
                let mut q = self.messages.get_mut(&u.channel_id)?;
                let msg = q.iter_mut().find(|m| m.id == u.id)?;
                let old = msg.clone();
                if let Some(c) = &u.content {
                    msg.content = c.clone();
                }
                if let Some(e) = &u.embeds {
                    msg.embeds = e.clone();
                }
                if let Some(p) = u.pinned {
                    msg.pinned = p;
                }
                if let Some(c) = &u.components {
                    msg.components = c.clone();
                }
                if u.edited_timestamp.is_some() {
                    msg.edited_timestamp = u.edited_timestamp.clone();
                }
                Some(CachedOld::Message(Box::new(old)))
            }
            Event::MessageDelete(d) => {
                let mut q = self.messages.get_mut(&d.channel_id)?;
                let pos = q.iter().position(|m| m.id == d.id)?;
                q.remove(pos).map(|m| CachedOld::Message(Box::new(m)))
            }
            Event::MessageDeleteBulk(d) => {
                let mut q = self.messages.get_mut(&d.channel_id)?;
                let mut removed = Vec::new();
                q.retain(|m| {
                    if d.ids.contains(&m.id) {
                        removed.push(m.clone());
                        false
                    } else {
                        true
                    }
                });
                (!removed.is_empty()).then_some(CachedOld::Messages(removed))
            }
            _ => None,
        }
    }

    fn store_member(&self, guild: GuildId, mut member: Member, user: &User) {
        if self.on(CacheFlags::USERS) {
            self.users.insert(user.id, user.clone());
        }
        if self.on(CacheFlags::MEMBERS) {
            member.guild_id = Some(guild);
            self.members.insert((guild, user.id), member);
        }
    }

    fn upsert_guild(&self, g: &Guild) -> Option<CachedOld> {
        self.unavailable_guilds.remove(&g.id);
        if self.on(CacheFlags::CHANNELS) {
            for c in g.channels.iter().chain(&g.threads) {
                let mut c = c.clone();
                c.guild_id = Some(g.id);
                self.channels.insert(c.id, c);
            }
        }
        if self.on(CacheFlags::ROLES) {
            for r in &g.roles {
                self.roles.insert(
                    r.id,
                    CachedRole {
                        guild_id: g.id,
                        role: r.clone(),
                    },
                );
            }
        }
        for m in &g.members {
            if let Some(u) = m.user.as_ref() {
                self.store_member(g.id, m.clone(), u);
            }
        }
        if !self.on(CacheFlags::GUILDS) {
            return None;
        }
        // On stocke le serveur « allégé » : salons/rôles/membres sont indexés à part.
        let mut slim = Guild {
            roles: Vec::new(),
            channels: Vec::new(),
            threads: Vec::new(),
            members: Vec::new(),
            emojis: if self.on(CacheFlags::EMOJIS) {
                g.emojis.clone()
            } else {
                Vec::new()
            },
            ..g.clone_shallow()
        };
        if let Some(old) = self.guilds.get(&g.id) {
            // GUILD_UPDATE ne renvoie pas ces champs : on les conserve.
            slim.member_count = slim.member_count.or(old.member_count);
            slim.joined_at = slim.joined_at.clone().or_else(|| old.joined_at.clone());
            if slim.emojis.is_empty() {
                slim.emojis = old.emojis.clone();
            }
        }
        self.guilds
            .insert(g.id, slim)
            .map(|o| CachedOld::Guild(Box::new(o)))
    }
}

impl Guild {
    /// Copie du serveur sans les gros vecteurs (évite de cloner salons et membres).
    fn clone_shallow(&self) -> Guild {
        Guild {
            id: self.id,
            name: self.name.clone(),
            icon: self.icon.clone(),
            splash: self.splash.clone(),
            banner: self.banner.clone(),
            description: self.description.clone(),
            owner_id: self.owner_id,
            afk_channel_id: self.afk_channel_id,
            afk_timeout: self.afk_timeout,
            verification_level: self.verification_level,
            explicit_content_filter: self.explicit_content_filter,
            mfa_level: self.mfa_level,
            features: self.features.clone(),
            system_channel_id: self.system_channel_id,
            rules_channel_id: self.rules_channel_id,
            vanity_url_code: self.vanity_url_code.clone(),
            premium_tier: self.premium_tier,
            premium_subscription_count: self.premium_subscription_count,
            preferred_locale: self.preferred_locale.clone(),
            member_count: self.member_count,
            approximate_member_count: self.approximate_member_count,
            approximate_presence_count: self.approximate_presence_count,
            unavailable: self.unavailable,
            large: self.large,
            joined_at: self.joined_at.clone(),
            roles: Vec::new(),
            emojis: Vec::new(),
            channels: Vec::new(),
            threads: Vec::new(),
            members: Vec::new(),
            voice_states: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CacheStats {
    pub guilds: usize,
    pub channels: usize,
    pub roles: usize,
    pub members: usize,
    pub users: usize,
    pub messages: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::value::RawValue;

    fn ev(name: &str, json: &str) -> Event {
        Event::from_dispatch(name, &RawValue::from_string(json.into()).unwrap())
    }

    #[test]
    fn guild_create_splits_resources() {
        let c = Cache::new(CacheConfig::default());
        c.update(&ev(
            "GUILD_CREATE",
            r#"{"id":"1","name":"S","owner_id":"9",
                "channels":[{"id":"2","type":0,"name":"général"}],
                "roles":[{"id":"1","name":"@everyone","permissions":"1024"},{"id":"3","name":"Mod","permissions":"4"}],
                "members":[{"user":{"id":"5","username":"bob"},"roles":["3"]}]}"#,
        ));
        let g = c.guild(GuildId(1)).unwrap();
        assert!(
            g.channels.is_empty() && g.members.is_empty(),
            "le serveur doit être stocké allégé"
        );
        assert_eq!(c.channel(ChannelId(2)).unwrap().guild_id, Some(GuildId(1)));
        assert_eq!(c.guild_roles(GuildId(1)).len(), 2);
        let p = c.member_guild_permissions(GuildId(1), UserId(5)).unwrap();
        assert!(p.contains(Permissions::BAN_MEMBERS | Permissions::VIEW_CHANNEL));
        assert_eq!(
            c.member_guild_permissions(GuildId(1), UserId(9)),
            Some(Permissions::all())
        );
    }

    #[test]
    fn message_cache_bounded_and_old_values() {
        let c = Cache::new(CacheConfig::default().messages(2));
        for i in 1..=3 {
            c.update(&ev(
                "MESSAGE_CREATE",
                &format!(r#"{{"id":"{i}","channel_id":"7","author":{{"id":"1","username":"a"}},"content":"m{i}"}}"#),
            ));
        }
        assert_eq!(c.channel_messages(ChannelId(7)).len(), 2);
        let old = c.update(&ev(
            "MESSAGE_UPDATE",
            r#"{"id":"3","channel_id":"7","content":"édité"}"#,
        ));
        assert!(matches!(old, Some(CachedOld::Message(m)) if m.content == "m3"));
        assert_eq!(
            c.message(ChannelId(7), MessageId(3)).unwrap().content,
            "édité"
        );
        let old = c.update(&ev("MESSAGE_DELETE", r#"{"id":"2","channel_id":"7"}"#));
        assert!(matches!(old, Some(CachedOld::Message(m)) if m.content == "m2"));
    }

    #[test]
    fn disabled_cache_stores_nothing() {
        let c = Cache::new(CacheConfig::none());
        c.update(&ev(
            "GUILD_CREATE",
            r#"{"id":"1","channels":[{"id":"2","type":0}]}"#,
        ));
        let s = c.stats();
        assert_eq!(s.guilds + s.channels, 0);
    }
}
