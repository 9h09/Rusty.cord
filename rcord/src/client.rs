//! `Client` : sharding automatique, dispatch des événements vers vos handlers,
//! cache, collecteurs et arrêt propre.

use std::any::Any;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{mpsc, oneshot};
use tracing::{error, info, warn};

use crate::cache::{Cache, CacheConfig, CachedOld};
use crate::error::{Error, Result};
use crate::gateway::shard::{IdentifyQueue, Shard, ShardConfig};
use crate::gateway::{Event, Intents, ShardMessenger};
use crate::http::Http;
use crate::model::gateway::*;
use crate::model::*;

// ======================================================================
// EventHandler
// ======================================================================

/// Vos réactions aux événements (équivalent des `client.on(Events.X, ...)`).
/// Toutes les méthodes sont optionnelles. Chaque événement est traité dans sa
/// propre tâche : un handler lent ne bloque jamais le gateway.
#[allow(unused_variables)]
#[async_trait]
pub trait EventHandler: Send + Sync + 'static {
    /// Appelé pour **chaque** événement, avant le handler typé.
    async fn raw(&self, ctx: &Context, event: &Event) {}

    /// `Events.ClientReady` (une fois par shard).
    async fn ready(&self, ctx: Context, ready: Ready) {}
    async fn resumed(&self, ctx: Context) {}

    /// `is_new` = le bot vient de rejoindre le serveur (pas un simple chargement au démarrage).
    async fn guild_create(&self, ctx: Context, guild: Guild, is_new: bool) {}
    async fn guild_update(&self, ctx: Context, old: Option<Guild>, new: Guild) {}
    async fn guild_delete(&self, ctx: Context, incomplete: UnavailableGuild, old: Option<Guild>) {}
    async fn guild_ban_add(&self, ctx: Context, ban: GuildBanEvent) {}
    async fn guild_ban_remove(&self, ctx: Context, ban: GuildBanEvent) {}

    async fn guild_member_add(&self, ctx: Context, member: Member) {}
    async fn guild_member_update(&self, ctx: Context, old: Option<Member>, new: GuildMemberUpdate) {
    }
    async fn guild_member_remove(
        &self,
        ctx: Context,
        event: GuildMemberRemove,
        old: Option<Member>,
    ) {
    }
    async fn guild_members_chunk(&self, ctx: Context, chunk: GuildMembersChunk) {}

    async fn role_create(&self, ctx: Context, event: GuildRoleEvent) {}
    async fn role_update(&self, ctx: Context, old: Option<Role>, event: GuildRoleEvent) {}
    async fn role_delete(&self, ctx: Context, event: GuildRoleDelete, old: Option<Role>) {}

    async fn channel_create(&self, ctx: Context, channel: Channel) {}
    async fn channel_update(&self, ctx: Context, old: Option<Channel>, new: Channel) {}
    async fn channel_delete(&self, ctx: Context, channel: Channel) {}
    async fn thread_create(&self, ctx: Context, thread: Channel) {}
    async fn thread_update(&self, ctx: Context, old: Option<Channel>, new: Channel) {}
    async fn thread_delete(&self, ctx: Context, thread: Channel) {}

    /// `Events.MessageCreate` (le contenu requiert l'intent MESSAGE_CONTENT).
    async fn message_create(&self, ctx: Context, message: Message) {}
    /// `old` n'est disponible que si le cache des messages est activé.
    async fn message_update(&self, ctx: Context, old: Option<Message>, new: MessageUpdate) {}
    async fn message_delete(&self, ctx: Context, event: MessageDelete, old: Option<Message>) {}
    async fn message_delete_bulk(&self, ctx: Context, event: MessageDeleteBulk, old: Vec<Message>) {
    }
    async fn reaction_add(&self, ctx: Context, reaction: ReactionEvent) {}
    async fn reaction_remove(&self, ctx: Context, reaction: ReactionEvent) {}
    async fn reaction_remove_all(&self, ctx: Context, event: ReactionRemoveAll) {}

    /// `Events.InteractionCreate` : commandes, boutons, menus, modals, autocomplete.
    async fn interaction_create(&self, ctx: Context, interaction: Interaction) {}

    async fn typing_start(&self, ctx: Context, event: TypingStart) {}
    async fn presence_update(&self, ctx: Context, presence: PresenceUpdate) {}
    async fn voice_state_update(&self, ctx: Context, state: VoiceState) {}
    async fn invite_create(&self, ctx: Context, invite: InviteCreate) {}
    async fn invite_delete(&self, ctx: Context, invite: InviteDelete) {}
    async fn user_update(&self, ctx: Context, user: User) {}
}

// ======================================================================
// Context
// ======================================================================

/// Contexte passé à chaque handler. Clonage très bon marché (4 `Arc`).
#[derive(Clone)]
pub struct Context {
    pub http: Arc<Http>,
    pub cache: Arc<Cache>,
    /// Shard qui a reçu l'événement.
    pub shard: ShardMessenger,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("shard", &self.shard.id())
            .finish_non_exhaustive()
    }
}

impl AsRef<Http> for Context {
    fn as_ref(&self) -> &Http {
        &self.http
    }
}

impl Context {
    /// Données partagées enregistrées via [`ClientBuilder::data`] (pool SQL, config…).
    pub fn data<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.shared.data.as_ref()?.downcast_ref::<T>()
    }

    /// Gestionnaire vocal / musique (feature `voice`).
    #[cfg(feature = "voice")]
    pub fn voice(&self) -> &Arc<crate::voice::VoiceManager> {
        &self.shared.voice
    }

    /// Tous les shards de ce client.
    pub fn shards(&self) -> &[ShardMessenger] {
        &self.shared.shards
    }

    /// Change la présence sur tous les shards (`client.user.setPresence`).
    pub fn set_presence(&self, status: OnlineStatus, activity: Option<Activity>) {
        let p = PresenceData::new(status, activity);
        for s in self.shared.shards.iter() {
            s.set_presence(p.clone());
        }
    }

    /// Latence moyenne des shards (`client.ws.ping`).
    pub fn ping(&self) -> Option<Duration> {
        let l: Vec<Duration> = self
            .shared
            .shards
            .iter()
            .filter_map(ShardMessenger::latency)
            .collect();
        (!l.is_empty()).then(|| l.iter().sum::<Duration>() / l.len() as u32)
    }

    /// Arrête proprement le client (`client.destroy()`).
    pub fn shutdown(&self) {
        for s in self.shared.shards.iter() {
            s.shutdown();
        }
    }

    /// Attend la prochaine interaction de composant satisfaisant `filter`
    /// (`message.awaitMessageComponent`). L'interaction capturée n'est **pas**
    /// transmise à `interaction_create`.
    pub async fn await_component<F>(&self, timeout: Duration, filter: F) -> Option<Interaction>
    where
        F: Fn(&Interaction) -> bool + Send + Sync + 'static,
    {
        let ev = self
            .collect(timeout, move |e| match e {
                Event::InteractionCreate(i) => {
                    (i.is_message_component() || i.is_modal_submit()) && filter(i)
                }
                _ => false,
            })
            .await?;
        match ev {
            Event::InteractionCreate(i) => Some(*i),
            _ => None,
        }
    }

    /// Attend le prochain message satisfaisant `filter` (`channel.awaitMessages` avec max 1).
    /// Le message est aussi transmis normalement à `message_create`.
    pub async fn await_message<F>(&self, timeout: Duration, filter: F) -> Option<Message>
    where
        F: Fn(&Message) -> bool + Send + Sync + 'static,
    {
        let ev = self
            .collect(
                timeout,
                move |e| matches!(e, Event::MessageCreate(m) if filter(m)),
            )
            .await?;
        match ev {
            Event::MessageCreate(m) => Some(*m),
            _ => None,
        }
    }

    async fn collect<F>(&self, timeout: Duration, filter: F) -> Option<Event>
    where
        F: Fn(&Event) -> bool + Send + Sync + 'static,
    {
        let (tx, rx) = oneshot::channel();
        {
            let mut c = self
                .shared
                .collectors
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            c.retain(|c| !c.tx.is_closed());
            c.push(Collector {
                filter: Box::new(filter),
                tx,
            });
        }
        tokio::time::timeout(timeout, rx).await.ok()?.ok()
    }
}

struct Collector {
    filter: Box<dyn Fn(&Event) -> bool + Send + Sync>,
    tx: oneshot::Sender<Event>,
}

struct Shared {
    shards: Vec<ShardMessenger>,
    #[cfg(feature = "voice")]
    voice: Arc<crate::voice::VoiceManager>,
    data: Option<Box<dyn Any + Send + Sync>>,
    collectors: Mutex<Vec<Collector>>,
}

impl Shared {
    /// Remet l'événement au premier collecteur intéressé. Renvoie `true` si
    /// l'événement a été « consommé » (interactions uniquement).
    fn offer(&self, event: &Event) -> bool {
        let mut c = self.collectors.lock().unwrap_or_else(|e| e.into_inner());
        if c.is_empty() {
            return false;
        }
        c.retain(|c| !c.tx.is_closed());
        if let Some(pos) = c.iter().position(|col| (col.filter)(event)) {
            let col = c.swap_remove(pos);
            let consumed = matches!(event, Event::InteractionCreate(_));
            let _ = col.tx.send(event.clone());
            return consumed;
        }
        false
    }
}

// ======================================================================
// ClientBuilder / Client
// ======================================================================

/// Nombre de shards.
#[derive(Clone, Debug)]
pub enum ShardSpec {
    /// Nombre recommandé par Discord (`shards: 'auto'`).
    Auto,
    /// `total` shards, dont ce processus lance la plage `range`.
    Fixed { total: u32, range: Range<u32> },
}

pub struct ClientBuilder {
    token: String,
    intents: Intents,
    handler: Option<Arc<dyn EventHandler>>,
    cache: CacheConfig,
    presence: Option<PresenceData>,
    shards: ShardSpec,
    compress: bool,
    large_threshold: u8,
    event_buffer: usize,
    data: Option<Box<dyn Any + Send + Sync>>,
    handle_ctrl_c: bool,
    #[cfg(feature = "voice")]
    voice: crate::voice::VoiceConfig,
}

impl ClientBuilder {
    /// Réglages du module vocal (ffmpeg, yt-dlp, débit, déconnexion auto…).
    #[cfg(feature = "voice")]
    pub fn voice(mut self, config: crate::voice::VoiceConfig) -> Self {
        self.voice = config;
        self
    }

    pub fn event_handler(mut self, h: impl EventHandler) -> Self {
        self.handler = Some(Arc::new(h));
        self
    }

    pub fn cache(mut self, c: CacheConfig) -> Self {
        self.cache = c;
        self
    }

    pub fn presence(mut self, status: OnlineStatus, activity: Option<Activity>) -> Self {
        self.presence = Some(PresenceData::new(status, activity));
        self
    }

    pub fn shards(mut self, spec: ShardSpec) -> Self {
        self.shards = spec;
        self
    }

    /// Compression zlib-stream (feature `zlib`, activée par défaut).
    pub fn compress(mut self, c: bool) -> Self {
        self.compress = c;
        self
    }

    /// 50 à 250 : au-delà, Discord n'envoie pas la liste des membres hors-ligne.
    pub fn large_threshold(mut self, n: u8) -> Self {
        self.large_threshold = n.clamp(50, 250);
        self
    }

    /// Taille de la file d'événements entre shards et handlers (backpressure).
    pub fn event_buffer(mut self, n: usize) -> Self {
        self.event_buffer = n.max(16);
        self
    }

    /// Données partagées accessibles via `ctx.data::<T>()`.
    pub fn data<T: Any + Send + Sync>(mut self, data: T) -> Self {
        self.data = Some(Box::new(data));
        self
    }

    /// Arrêt propre sur Ctrl+C / SIGTERM (activé par défaut).
    pub fn handle_signals(mut self, on: bool) -> Self {
        self.handle_ctrl_c = on;
        self
    }

    pub fn build(self) -> Result<Client> {
        let http = Http::new(&self.token)?;
        Ok(Client {
            token: self.token.trim().trim_start_matches("Bot ").into(),
            http,
            cache: Arc::new(Cache::new(self.cache)),
            intents: self.intents,
            handler: self.handler,
            presence: self.presence,
            shards: self.shards,
            compress: self.compress,
            large_threshold: self.large_threshold,
            event_buffer: self.event_buffer,
            data: self.data,
            handle_ctrl_c: self.handle_ctrl_c,
            #[cfg(feature = "voice")]
            voice: crate::voice::VoiceManager::new(self.voice, self.intents),
        })
    }
}

/// Le client Discord.
pub struct Client {
    token: Arc<str>,
    http: Arc<Http>,
    cache: Arc<Cache>,
    intents: Intents,
    handler: Option<Arc<dyn EventHandler>>,
    presence: Option<PresenceData>,
    shards: ShardSpec,
    compress: bool,
    large_threshold: u8,
    event_buffer: usize,
    data: Option<Box<dyn Any + Send + Sync>>,
    handle_ctrl_c: bool,
    #[cfg(feature = "voice")]
    voice: Arc<crate::voice::VoiceManager>,
}

impl Client {
    /// `new Client({ intents })`
    pub fn builder(token: impl Into<String>, intents: Intents) -> ClientBuilder {
        ClientBuilder {
            token: token.into(),
            intents,
            handler: None,
            cache: CacheConfig::default(),
            presence: None,
            shards: ShardSpec::Auto,
            compress: true,
            large_threshold: 50,
            event_buffer: 1024,
            data: None,
            handle_ctrl_c: true,
            #[cfg(feature = "voice")]
            voice: crate::voice::VoiceConfig::default(),
        }
    }

    /// Gestionnaire vocal (feature `voice`).
    #[cfg(feature = "voice")]
    pub fn voice(&self) -> &Arc<crate::voice::VoiceManager> {
        &self.voice
    }

    pub fn http(&self) -> &Arc<Http> {
        &self.http
    }

    pub fn cache(&self) -> &Arc<Cache> {
        &self.cache
    }

    /// Connecte le bot (`client.login(token)`) et tourne jusqu'à l'arrêt.
    pub async fn start(self) -> Result<()> {
        let gw = self
            .http
            .get_gateway_bot()
            .await
            .map_err(|e| match e.status() {
                Some(401) => Error::InvalidToken,
                _ => e,
            })?;
        let limit = &gw.session_start_limit;
        info!(
            recommended_shards = gw.shards,
            identify_remaining = limit.remaining,
            max_concurrency = limit.max_concurrency,
            "gateway récupéré"
        );
        if limit.remaining < 10 {
            warn!(
                remaining = limit.remaining,
                reset_after_ms = limit.reset_after,
                "peu d'identifications restantes"
            );
        }

        let (total, range) = match &self.shards {
            ShardSpec::Auto => (gw.shards.max(1), 0..gw.shards.max(1)),
            ShardSpec::Fixed { total, range } => (*total, range.clone()),
        };
        if range.end > total || range.is_empty() {
            return Err(Error::Validation(format!(
                "plage de shards invalide {range:?} pour {total} shards"
            )));
        }

        let identify = Arc::new(IdentifyQueue::new(limit.max_concurrency));
        let (tx, mut rx) = mpsc::channel::<(u32, Event)>(self.event_buffer);
        let (fatal_tx, mut fatal_rx) = mpsc::unbounded_channel::<Error>();

        let mut messengers = Vec::with_capacity(range.len());
        let mut tasks = Vec::with_capacity(range.len());
        let gateway_url: Arc<str> = gw.url.into();
        for id in range {
            let cfg = ShardConfig {
                token: self.token.clone(),
                intents: self.intents,
                shard: [id, total],
                presence: self.presence.clone(),
                large_threshold: self.large_threshold,
                gateway_url: gateway_url.clone(),
                compress: self.compress,
            };
            let (shard, messenger) = Shard::new(cfg, tx.clone(), identify.clone());
            messengers.push(messenger);
            let fatal_tx = fatal_tx.clone();
            tasks.push(tokio::spawn(async move {
                if let Err(e) = shard.run().await {
                    let _ = fatal_tx.send(e);
                }
            }));
        }
        drop(tx);
        drop(fatal_tx);

        #[cfg(feature = "voice")]
        self.voice.attach(messengers.clone(), total);
        let shared = Arc::new(Shared {
            shards: messengers,
            #[cfg(feature = "voice")]
            voice: self.voice.clone(),
            data: self.data,
            collectors: Mutex::new(Vec::new()),
        });
        let dispatcher = Dispatcher {
            http: self.http.clone(),
            cache: self.cache.clone(),
            handler: self.handler,
            shared: shared.clone(),
            initial_guilds: Mutex::new(HashSet::new()),
        };

        let shutdown_all = |shared: &Shared| {
            for s in shared.shards.iter() {
                s.shutdown();
            }
        };

        let mut result = Ok(());
        let ctrl_c = async {
            if self.handle_ctrl_c {
                wait_for_signal().await
            } else {
                std::future::pending::<()>().await
            }
        };
        tokio::pin!(ctrl_c);
        let mut stopping = false;

        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    Some((shard, event)) => dispatcher.dispatch(shard, event),
                    None => break, // tous les shards sont arrêtés
                },
                Some(e) = fatal_rx.recv() => {
                    error!(error = %e, "arrêt du client suite à une erreur fatale");
                    shutdown_all(&shared);
                    result = Err(e);
                }
                _ = &mut ctrl_c, if !stopping => {
                    stopping = true;
                    info!("signal d'arrêt reçu, fermeture des shards…");
                    shutdown_all(&shared);
                }
            }
        }

        for t in tasks {
            let _ = t.await;
        }
        info!("client arrêté");
        result
    }
}

async fn wait_for_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

// ======================================================================
// Dispatcher
// ======================================================================

struct Dispatcher {
    http: Arc<Http>,
    cache: Arc<Cache>,
    handler: Option<Arc<dyn EventHandler>>,
    shared: Arc<Shared>,
    /// Serveurs annoncés au READY (leur GUILD_CREATE n'est pas un « nouveau » serveur).
    initial_guilds: Mutex<HashSet<GuildId>>,
}

impl Dispatcher {
    /// Appelé dans l'ordre de réception : le cache est donc toujours cohérent.
    fn dispatch(&self, shard_id: u32, event: Event) {
        if let Event::Ready(r) = &event {
            self.http.set_application_id(r.application.id);
            self.initial_guilds
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .extend(r.guilds.iter().map(|g| g.id));
        }
        let is_new_guild = match &event {
            Event::GuildCreate(g) => !self
                .initial_guilds
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&g.id),
            _ => false,
        };

        #[cfg(feature = "voice")]
        self.shared.voice.handle_event(&event);

        let old = self.cache.update(&event);

        if self.shared.offer(&event) {
            return;
        }
        let Some(handler) = self.handler.clone() else {
            return;
        };
        let Some(shard) = self
            .shared
            .shards
            .iter()
            .find(|s| s.id() == shard_id)
            .cloned()
        else {
            return;
        };
        let ctx = Context {
            http: self.http.clone(),
            cache: self.cache.clone(),
            shard,
            shared: self.shared.clone(),
        };

        tokio::spawn(async move {
            handler.raw(&ctx, &event).await;
            route(handler.as_ref(), ctx, event, old, is_new_guild).await;
        });
    }
}

async fn route(
    h: &dyn EventHandler,
    ctx: Context,
    event: Event,
    old: Option<CachedOld>,
    is_new: bool,
) {
    macro_rules! old {
        ($v:ident) => {
            match old {
                Some(CachedOld::$v(o)) => Some(*o),
                _ => None,
            }
        };
    }
    match event {
        Event::Ready(r) => h.ready(ctx, *r).await,
        Event::Resumed => h.resumed(ctx).await,
        Event::GuildCreate(g) => h.guild_create(ctx, *g, is_new).await,
        Event::GuildUpdate(g) => h.guild_update(ctx, old!(Guild), *g).await,
        Event::GuildDelete(g) => h.guild_delete(ctx, g, old!(Guild)).await,
        Event::GuildBanAdd(b) => h.guild_ban_add(ctx, *b).await,
        Event::GuildBanRemove(b) => h.guild_ban_remove(ctx, *b).await,
        Event::GuildMemberAdd(m) => h.guild_member_add(ctx, *m).await,
        Event::GuildMemberUpdate(m) => h.guild_member_update(ctx, old!(Member), *m).await,
        Event::GuildMemberRemove(m) => h.guild_member_remove(ctx, *m, old!(Member)).await,
        Event::GuildMembersChunk(c) => h.guild_members_chunk(ctx, *c).await,
        Event::GuildRoleCreate(r) => h.role_create(ctx, *r).await,
        Event::GuildRoleUpdate(r) => h.role_update(ctx, old!(Role), *r).await,
        Event::GuildRoleDelete(r) => h.role_delete(ctx, r, old!(Role)).await,
        Event::ChannelCreate(c) => h.channel_create(ctx, *c).await,
        Event::ChannelUpdate(c) => h.channel_update(ctx, old!(Channel), *c).await,
        Event::ChannelDelete(c) => h.channel_delete(ctx, *c).await,
        Event::ThreadCreate(c) => h.thread_create(ctx, *c).await,
        Event::ThreadUpdate(c) => h.thread_update(ctx, old!(Channel), *c).await,
        Event::ThreadDelete(c) => h.thread_delete(ctx, *c).await,
        Event::MessageCreate(m) => h.message_create(ctx, *m).await,
        Event::MessageUpdate(m) => h.message_update(ctx, old!(Message), *m).await,
        Event::MessageDelete(d) => h.message_delete(ctx, d, old!(Message)).await,
        Event::MessageDeleteBulk(d) => {
            let old = match old {
                Some(CachedOld::Messages(v)) => v,
                _ => Vec::new(),
            };
            h.message_delete_bulk(ctx, *d, old).await
        }
        Event::MessageReactionAdd(r) => h.reaction_add(ctx, *r).await,
        Event::MessageReactionRemove(r) => h.reaction_remove(ctx, *r).await,
        Event::MessageReactionRemoveAll(r) => h.reaction_remove_all(ctx, r).await,
        Event::InteractionCreate(i) => h.interaction_create(ctx, *i).await,
        Event::TypingStart(t) => h.typing_start(ctx, *t).await,
        Event::PresenceUpdate(p) => h.presence_update(ctx, *p).await,
        Event::VoiceStateUpdate(v) => h.voice_state_update(ctx, *v).await,
        Event::InviteCreate(i) => h.invite_create(ctx, *i).await,
        Event::InviteDelete(i) => h.invite_delete(ctx, *i).await,
        Event::UserUpdate(u) => h.user_update(ctx, *u).await,
        _ => {}
    }
}
