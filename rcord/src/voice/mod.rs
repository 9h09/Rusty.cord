//! # Vocal & musique (feature `voice`)
//!
//! - Connexion au gateway vocal v8, UDP, chiffrement `aead_aes256_gcm_rtpsize`
//!   / `aead_xchacha20_poly1305_rtpsize`.
//! - Chiffrement de bout en bout **DAVE** (obligatoire depuis mars 2026).
//! - Lecteur : file d'attente, pause, skip, seek, volume, boucle, mélange,
//!   déconnexion automatique (inactivité / salon vide).
//! - Sources : fichiers locaux, URL directes, et tous les sites gérés par yt-dlp.
//!
//! ```no_run
//! # use rcord::prelude::*;
//! # use rcord::voice::Track;
//! # async fn f(ctx: Context, guild: GuildId, channel: ChannelId) -> Result<(), Box<dyn std::error::Error>> {
//! let call = ctx.voice().join(guild, channel).await?;
//! let tracks = Track::resolve(ctx.voice().config(), "never gonna give you up").await?;
//! call.enqueue_many(tracks);
//! # Ok(()) }
//! ```

mod connection;
pub(crate) mod crypto;
pub(crate) mod dave;
pub(crate) mod ogg;
pub mod player;
pub mod source;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use dashmap::DashMap;
use serde::Deserialize;
use tokio::sync::{broadcast, oneshot};
use tracing::{debug, info};

pub use player::{
    format_duration, progress_bar, Call, DisconnectReason, EndReason, LoopMode, PlayerEvent,
};
pub use source::{SourceError, Track, TrackInfo};

use crate::gateway::{Event, Intents, ShardMessenger};
use crate::model::id::{ChannelId, GuildId, UserId};

/// Réglages du module vocal.
#[derive(Clone, Debug)]
pub struct VoiceConfig {
    /// Chemin de ffmpeg (défaut : `ffmpeg` dans le PATH).
    pub ffmpeg_path: String,
    /// Chemin de yt-dlp (défaut : `yt-dlp` dans le PATH).
    pub ytdlp_path: String,
    /// Débit Opus envoyé (Discord plafonne selon le salon : 64 à 384 kb/s).
    pub bitrate_kbps: u32,
    /// Volume initial des nouvelles connexions.
    pub default_volume: f32,
    /// Quitte le salon après cette durée sans rien jouer (`None` = jamais).
    pub idle_timeout: Option<Duration>,
    /// Quitte le salon après cette durée sans auditeur (`None` = jamais).
    pub alone_timeout: Option<Duration>,
    /// Rejoint en sourdine : Discord n'envoie alors aucun audio au bot (économie réseau/CPU).
    pub self_deaf: bool,
    /// Nombre max de pistes importées d'une playlist.
    pub max_playlist: u32,
    /// Délai max pour obtenir les infos de connexion après une demande de join.
    pub join_timeout: Duration,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            ffmpeg_path: "ffmpeg".into(),
            ytdlp_path: "yt-dlp".into(),
            bitrate_kbps: 96,
            default_volume: 1.0,
            idle_timeout: Some(Duration::from_secs(300)),
            alone_timeout: Some(Duration::from_secs(120)),
            self_deaf: true,
            max_playlist: 200,
            join_timeout: Duration::from_secs(10),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum VoiceError {
    #[error("l'intent GUILD_VOICE_STATES est requis pour le vocal")]
    MissingIntent,
    #[error("aucun shard ne gère ce serveur")]
    NoShard,
    #[error(
        "Discord n'a pas répondu à la demande de connexion (permissions Se connecter / Parler ?)"
    )]
    Timeout,
    #[error("le client n'est pas encore démarré")]
    NotStarted,
}

/// Informations nécessaires pour ouvrir le gateway vocal.
#[derive(Clone, Debug)]
pub(crate) struct ConnectionInfo {
    pub guild_id: GuildId,
    pub channel_id: ChannelId,
    pub user_id: UserId,
    pub session_id: String,
    pub token: String,
    pub endpoint: String,
}

struct Pending {
    channel_id: ChannelId,
    session_id: Option<String>,
    server: Option<(String, String)>,
    tx: Option<oneshot::Sender<ConnectionInfo>>,
}

#[derive(Clone, Copy)]
struct Presence {
    channel: ChannelId,
    bot: bool,
}

struct Attached {
    shards: Vec<ShardMessenger>,
    total: u32,
}

/// Gestionnaire du vocal (`ctx.voice()`), un par client.
pub struct VoiceManager {
    config: Arc<VoiceConfig>,
    intents: Intents,
    user_id: AtomicU64,
    attached: OnceLock<Attached>,
    calls: DashMap<GuildId, Call>,
    pending: Mutex<HashMap<GuildId, Pending>>,
    sessions: DashMap<GuildId, String>,
    presences: DashMap<GuildId, HashMap<UserId, Presence>>,
    events: broadcast::Sender<PlayerEvent>,
}

impl std::fmt::Debug for VoiceManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceManager")
            .field("calls", &self.calls.len())
            .finish_non_exhaustive()
    }
}

impl VoiceManager {
    pub(crate) fn new(config: VoiceConfig, intents: Intents) -> Arc<Self> {
        let (events, _) = broadcast::channel(256);
        Arc::new(Self {
            config: Arc::new(config),
            intents,
            user_id: AtomicU64::new(0),
            attached: OnceLock::new(),
            calls: DashMap::new(),
            pending: Mutex::new(HashMap::new()),
            sessions: DashMap::new(),
            presences: DashMap::new(),
            events,
        })
    }

    pub(crate) fn attach(&self, shards: Vec<ShardMessenger>, total: u32) {
        let _ = self.attached.set(Attached { shards, total });
    }

    pub fn config(&self) -> &VoiceConfig {
        &self.config
    }

    /// Flux des événements du lecteur (tous serveurs confondus).
    pub fn events(&self) -> broadcast::Receiver<PlayerEvent> {
        self.events.subscribe()
    }

    /// Connexion active d'un serveur.
    pub fn get(&self, guild: GuildId) -> Option<Call> {
        self.calls.get(&guild).map(|c| c.clone())
    }

    /// Nombre de connexions vocales actives.
    pub fn count(&self) -> usize {
        self.calls.len()
    }

    /// Salon vocal où se trouve un utilisateur (suivi via VOICE_STATE_UPDATE).
    pub fn user_channel(&self, guild: GuildId, user: UserId) -> Option<ChannelId> {
        self.presences.get(&guild)?.get(&user).map(|p| p.channel)
    }

    /// Nombre d'auditeurs humains dans un salon (bot exclu).
    pub fn listeners(&self, guild: GuildId, channel: ChannelId) -> usize {
        let me = UserId(self.user_id.load(Ordering::Relaxed));
        self.presences
            .get(&guild)
            .map(|m| {
                m.iter()
                    .filter(|(u, p)| **u != me && p.channel == channel && !p.bot)
                    .count()
            })
            .unwrap_or(0)
    }

    /// Rejoint (ou change de) salon vocal. Renvoie la connexion du serveur.
    pub async fn join(
        self: &Arc<Self>,
        guild: GuildId,
        channel: ChannelId,
    ) -> Result<Call, VoiceError> {
        if !self.intents.contains(Intents::GUILD_VOICE_STATES) {
            return Err(VoiceError::MissingIntent);
        }
        if let Some(call) = self.get(guild) {
            if call.channel_id() == channel {
                return Ok(call);
            }
            let info = self.handshake(guild, channel).await?;
            call.inner.channel_id.store(channel.0, Ordering::Relaxed);
            let _ = call.inner.cmd.send(player::Cmd::Reconnect(info));
            return Ok(call);
        }
        let info = self.handshake(guild, channel).await?;
        let (call, rx) = Call::new(guild, channel, self.config.default_volume);
        self.calls.insert(guild, call.clone());
        connection::spawn(
            info,
            call.inner.clone(),
            rx,
            Arc::downgrade(self),
            self.config.clone(),
            self.events.clone(),
        );
        info!(%guild, %channel, "connexion vocale");
        Ok(call)
    }

    /// Quitte le salon vocal du serveur (la file est perdue).
    pub fn leave(&self, guild: GuildId) {
        self.leave_with(guild, DisconnectReason::Left);
    }

    pub(crate) fn leave_with(&self, guild: GuildId, reason: DisconnectReason) {
        if let Some((_, call)) = self.calls.remove(&guild) {
            let _ = call.inner.cmd.send(player::Cmd::Shutdown);
            let _ = self.events.send(PlayerEvent::Disconnected {
                guild_id: guild,
                reason,
            });
        }
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&guild);
        if let Some(shard) = self.shard_for(guild) {
            shard.update_voice_state(guild, None, false, false);
        }
    }

    fn shard_for(&self, guild: GuildId) -> Option<&ShardMessenger> {
        let a = self.attached.get()?;
        let id = ((guild.0 >> 22) % a.total.max(1) as u64) as u32;
        a.shards.iter().find(|s| s.id() == id)
    }

    /// Op 4 puis attente de VOICE_STATE_UPDATE + VOICE_SERVER_UPDATE.
    pub(crate) async fn handshake(
        &self,
        guild: GuildId,
        channel: ChannelId,
    ) -> Result<ConnectionInfo, VoiceError> {
        if self.attached.get().is_none() {
            return Err(VoiceError::NotStarted);
        }
        let shard = self.shard_for(guild).ok_or(VoiceError::NoShard)?.clone();
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                guild,
                Pending {
                    channel_id: channel,
                    session_id: None,
                    server: None,
                    tx: Some(tx),
                },
            );
        shard.update_voice_state(guild, Some(channel), false, self.config.self_deaf);
        match tokio::time::timeout(self.config.join_timeout, rx).await {
            Ok(Ok(info)) => Ok(info),
            _ => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&guild);
                Err(VoiceError::Timeout)
            }
        }
    }

    /// Alimente le gestionnaire avec les événements du gateway (appelé par le dispatcher).
    pub(crate) fn handle_event(&self, event: &Event) {
        match event {
            Event::Ready(r) => self.user_id.store(r.user.id.0, Ordering::Relaxed),
            Event::GuildCreate(g) => {
                let bots: std::collections::HashSet<UserId> = g
                    .members
                    .iter()
                    .filter_map(|m| m.user.as_ref().filter(|u| u.bot).map(|u| u.id))
                    .collect();
                let map = g
                    .voice_states
                    .iter()
                    .filter_map(|v| {
                        Some((
                            v.user_id,
                            Presence {
                                channel: v.channel_id?,
                                bot: bots.contains(&v.user_id),
                            },
                        ))
                    })
                    .collect();
                self.presences.insert(g.id, map);
            }
            Event::GuildDelete(g) if !g.unavailable => {
                self.presences.remove(&g.id);
                self.leave_with(g.id, DisconnectReason::Kicked);
            }
            Event::VoiceStateUpdate(v) => {
                let Some(guild) = v.guild_id else { return };
                let bot = v
                    .member
                    .as_ref()
                    .and_then(|m| m.user.as_ref())
                    .is_some_and(|u| u.bot);
                {
                    let mut entry = self.presences.entry(guild).or_default();
                    match v.channel_id {
                        Some(c) => {
                            entry.insert(v.user_id, Presence { channel: c, bot });
                        }
                        None => {
                            entry.remove(&v.user_id);
                        }
                    }
                }
                if v.user_id.0 != self.user_id.load(Ordering::Relaxed) {
                    return;
                }
                self.sessions.insert(guild, v.session_id.clone());
                if self.fill_pending(guild, |p| p.session_id = Some(v.session_id.clone())) {
                    return;
                }
                let Some(call) = self.get(guild) else { return };
                match v.channel_id {
                    None => {
                        debug!(%guild, "bot déconnecté du vocal");
                        self.calls.remove(&guild);
                        let _ = call.inner.cmd.send(player::Cmd::Shutdown);
                        let _ = self.events.send(PlayerEvent::Disconnected {
                            guild_id: guild,
                            reason: DisconnectReason::Kicked,
                        });
                    }
                    Some(c) if c != call.channel_id() => {
                        debug!(%guild, channel = %c, "bot déplacé dans un autre salon");
                        call.inner.channel_id.store(c.0, Ordering::Relaxed);
                        let _ = call.inner.cmd.send(player::Cmd::Rejoin);
                    }
                    _ => {}
                }
            }
            Event::VoiceServerUpdate(raw) => {
                #[derive(Deserialize)]
                struct Vsu {
                    guild_id: GuildId,
                    token: String,
                    endpoint: Option<String>,
                }
                let Ok(vsu) = serde_json::from_str::<Vsu>(raw.get()) else {
                    return;
                };
                let Some(endpoint) = vsu.endpoint else { return };
                let (guild, token) = (vsu.guild_id, vsu.token);
                if self.fill_pending(guild, |p| {
                    p.server = Some((token.clone(), endpoint.clone()))
                }) {
                    return;
                }
                // Migration de serveur vocal pendant une connexion.
                if let (Some(call), Some(session)) = (self.get(guild), self.sessions.get(&guild)) {
                    let info = ConnectionInfo {
                        guild_id: guild,
                        channel_id: call.channel_id(),
                        user_id: UserId(self.user_id.load(Ordering::Relaxed)),
                        session_id: session.clone(),
                        token,
                        endpoint,
                    };
                    let _ = call.inner.cmd.send(player::Cmd::Reconnect(info));
                }
            }
            _ => {}
        }
    }

    /// Met à jour une demande en attente ; la complète si tout est reçu. `true` si une demande existait.
    fn fill_pending(&self, guild: GuildId, f: impl FnOnce(&mut Pending)) -> bool {
        let mut map = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let Some(p) = map.get_mut(&guild) else {
            return false;
        };
        f(p);
        if let (Some(session_id), Some((token, endpoint))) = (&p.session_id, &p.server) {
            let info = ConnectionInfo {
                guild_id: guild,
                channel_id: p.channel_id,
                user_id: UserId(self.user_id.load(Ordering::Relaxed)),
                session_id: session_id.clone(),
                token: token.clone(),
                endpoint: endpoint.clone(),
            };
            if let Some(tx) = p.tx.take() {
                let _ = tx.send(info);
            }
            map.remove(&guild);
        }
        true
    }

    pub(crate) fn emit(&self, e: PlayerEvent) {
        let _ = self.events.send(e);
    }

    /// Retire la connexion sans émettre d'événement (le driver l'a déjà fait).
    pub(crate) fn forget(&self, guild: GuildId) {
        self.calls.remove(&guild);
        if let Some(shard) = self.shard_for(guild) {
            shard.update_voice_state(guild, None, false, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::shard::ShardCommand;
    use serde_json::value::RawValue;
    use std::sync::atomic::AtomicU64 as A64;

    fn ev(name: &str, json: String) -> Event {
        Event::from_dispatch(name, &RawValue::from_string(json).unwrap())
    }

    #[tokio::test]
    async fn join_handshake_kick_and_presence() {
        let m = VoiceManager::new(
            VoiceConfig {
                idle_timeout: None,
                alone_timeout: None,
                ..Default::default()
            },
            Intents::GUILD_VOICE_STATES,
        );
        let (tx, mut shard_rx) = tokio::sync::mpsc::unbounded_channel();
        m.attach(
            vec![ShardMessenger {
                id: 0,
                tx,
                latency_ms: Arc::new(A64::new(0)),
            }],
            1,
        );
        m.handle_event(&ev(
            "READY",
            r#"{"v":10,"user":{"id":"5","username":"bot"},"guilds":[],"session_id":"s","resume_gateway_url":"x","application":{"id":"9"}}"#.into(),
        ));

        let m2 = m.clone();
        let join = tokio::spawn(async move { m2.join(GuildId(1), ChannelId(2)).await });

        // Le manager envoie l'op 4 au bon shard.
        let ShardCommand::Send(op4) = shard_rx.recv().await.unwrap() else {
            panic!()
        };
        let v: serde_json::Value = serde_json::from_str(&op4).unwrap();
        assert_eq!(v["op"], 4);
        assert_eq!(v["d"]["channel_id"], "2");
        assert_eq!(v["d"]["self_deaf"], true);

        // Un autre utilisateur entre dans le salon.
        m.handle_event(&ev(
            "VOICE_STATE_UPDATE",
            r#"{"guild_id":"1","channel_id":"2","user_id":"8","session_id":"z"}"#.into(),
        ));
        // Réponses de Discord pour le bot.
        m.handle_event(&ev(
            "VOICE_STATE_UPDATE",
            r#"{"guild_id":"1","channel_id":"2","user_id":"5","session_id":"sess"}"#.into(),
        ));
        m.handle_event(&ev(
            "VOICE_SERVER_UPDATE",
            r#"{"guild_id":"1","token":"tok","endpoint":"ws://127.0.0.1:1"}"#.into(),
        ));
        let call = join.await.unwrap().unwrap();
        assert_eq!(call.channel_id(), ChannelId(2));
        assert_eq!(
            m.listeners(GuildId(1), ChannelId(2)),
            1,
            "le bot ne compte pas comme auditeur"
        );
        assert_eq!(m.user_channel(GuildId(1), UserId(8)), Some(ChannelId(2)));

        // Expulsion du bot → événement Disconnected { Kicked }.
        let mut events = m.events();
        m.handle_event(&ev(
            "VOICE_STATE_UPDATE",
            r#"{"guild_id":"1","channel_id":null,"user_id":"5","session_id":"sess"}"#.into(),
        ));
        match events.recv().await.unwrap() {
            PlayerEvent::Disconnected { reason, .. } => {
                assert_eq!(reason, DisconnectReason::Kicked)
            }
            e => panic!("{e:?}"),
        }
        assert!(m.get(GuildId(1)).is_none());
    }

    #[tokio::test]
    async fn join_requires_voice_intent() {
        let m = VoiceManager::new(VoiceConfig::default(), Intents::GUILDS);
        assert!(matches!(
            m.join(GuildId(1), ChannelId(2)).await,
            Err(VoiceError::MissingIntent)
        ));
    }
}
