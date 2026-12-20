//! Shard : une connexion WebSocket au gateway, avec heartbeat, détection des
//! connexions zombies, RESUME automatique et reconnexion avec backoff.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tracing::{debug, error, info, warn};

use super::event::Event;
use super::intents::Intents;
use super::opcode::{self, close_action, CloseAction};
use crate::error::{Error, Result};
use crate::model::gateway::{PresenceData, Ready};
use crate::model::id::{ChannelId, GuildId, UserId};

type WsStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Limite d'envoi Discord : 120 commandes / 60 s par connexion. On en réserve
/// quelques-unes pour les heartbeats, qui ne doivent jamais être bloqués.
const SEND_LIMIT: u32 = 115;
const SEND_WINDOW: Duration = Duration::from_secs(60);

/// Commandes envoyables à un shard depuis le reste du programme.
#[derive(Debug)]
pub(crate) enum ShardCommand {
    Presence(PresenceData),
    Send(String),
    Shutdown,
}

/// Poignée clonable vers un shard (`client.ws.shards.get(id)`).
#[derive(Clone, Debug)]
pub struct ShardMessenger {
    pub(crate) id: u32,
    pub(crate) tx: mpsc::UnboundedSender<ShardCommand>,
    pub(crate) latency_ms: Arc<AtomicU64>,
}

impl ShardMessenger {
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Dernière latence mesurée (heartbeat → ACK), `client.ws.ping`.
    pub fn latency(&self) -> Option<Duration> {
        match self.latency_ms.load(Ordering::Relaxed) {
            u64::MAX => None,
            ms => Some(Duration::from_millis(ms)),
        }
    }

    /// Met à jour la présence (`client.user.setPresence`).
    pub fn set_presence(&self, presence: PresenceData) {
        let _ = self.tx.send(ShardCommand::Presence(presence));
    }

    /// Demande les membres d'un serveur (réponse en `GUILD_MEMBERS_CHUNK`).
    /// Nécessite l'intent GUILD_MEMBERS. `query = ""` + `limit = 0` = tous.
    pub fn request_guild_members(
        &self,
        guild: GuildId,
        query: &str,
        limit: u32,
        user_ids: &[UserId],
    ) {
        let d = if user_ids.is_empty() {
            serde_json::json!({ "guild_id": guild, "query": query, "limit": limit })
        } else {
            serde_json::json!({ "guild_id": guild, "user_ids": user_ids, "limit": limit })
        };
        self.send_raw(opcode::REQUEST_GUILD_MEMBERS, d);
    }

    /// Rejoint/quitte un salon vocal (op 4). `None` = quitter.
    pub fn update_voice_state(
        &self,
        guild: GuildId,
        channel: Option<ChannelId>,
        self_mute: bool,
        self_deaf: bool,
    ) {
        self.send_raw(
            opcode::VOICE_STATE_UPDATE,
            serde_json::json!({ "guild_id": guild, "channel_id": channel, "self_mute": self_mute, "self_deaf": self_deaf }),
        );
    }

    fn send_raw(&self, op: u8, d: serde_json::Value) {
        let payload = serde_json::json!({ "op": op, "d": d }).to_string();
        let _ = self.tx.send(ShardCommand::Send(payload));
    }

    /// Ferme proprement le shard.
    pub fn shutdown(&self) {
        let _ = self.tx.send(ShardCommand::Shutdown);
    }
}

/// File d'identification partagée : respecte `max_concurrency` et 5 s entre
/// deux IDENTIFY d'un même bucket (sinon Discord ferme la connexion).
pub(crate) struct IdentifyQueue {
    buckets: Vec<tokio::sync::Mutex<Option<Instant>>>,
}

impl IdentifyQueue {
    pub fn new(max_concurrency: u32) -> Self {
        Self {
            buckets: (0..max_concurrency.max(1))
                .map(|_| tokio::sync::Mutex::new(None))
                .collect(),
        }
    }

    async fn wait(&self, shard_id: u32) {
        let bucket = &self.buckets[shard_id as usize % self.buckets.len()];
        let mut last = bucket.lock().await;
        if let Some(t) = *last {
            let next = t + Duration::from_secs(5);
            if next > Instant::now() {
                tokio::time::sleep_until(next.into()).await;
            }
        }
        *last = Some(Instant::now());
    }
}

/// Configuration d'un shard.
#[derive(Clone)]
pub(crate) struct ShardConfig {
    pub token: Arc<str>,
    pub intents: Intents,
    pub shard: [u32; 2],
    pub presence: Option<PresenceData>,
    pub large_threshold: u8,
    pub gateway_url: Arc<str>,
    pub compress: bool,
}

#[cfg(feature = "zlib")]
use super::compression::Inflater;

/// Sans la feature `zlib`, pas de décompression.
#[cfg(not(feature = "zlib"))]
struct Inflater;

#[cfg(not(feature = "zlib"))]
impl Inflater {
    fn new() -> Self {
        Inflater
    }
    fn push<'a>(&'a mut self, data: &'a [u8]) -> std::result::Result<Option<&'a [u8]>, String> {
        Ok(Some(data))
    }
}

/// Décode une trame (texte ou zlib) ; `None` si message incomplet ou non-données.
fn decode<'b>(msg: &'b WsMessage, inflater: Option<&'b mut Inflater>) -> Result<Option<&'b [u8]>> {
    match msg {
        WsMessage::Text(t) => Ok(Some(t.as_bytes())),
        WsMessage::Binary(b) => match inflater {
            Some(inf) => inf.push(b).map_err(Error::Decompress),
            None => Ok(Some(b)),
        },
        _ => Ok(None),
    }
}

struct Session {
    id: String,
    resume_url: String,
}

#[derive(Deserialize)]
struct Payload<'a> {
    op: u8,
    #[serde(borrow, default)]
    d: Option<&'a RawValue>,
    #[serde(default)]
    s: Option<u64>,
    #[serde(borrow, default)]
    t: Option<std::borrow::Cow<'a, str>>,
}

#[derive(Deserialize)]
struct Hello {
    heartbeat_interval: u64,
}

enum Outcome {
    Shutdown,
    Reconnect,
}

pub(crate) struct Shard {
    cfg: ShardConfig,
    session: Option<Session>,
    seq: Option<u64>,
    commands: mpsc::UnboundedReceiver<ShardCommand>,
    events: mpsc::Sender<(u32, Event)>,
    identify: Arc<IdentifyQueue>,
    latency_ms: Arc<AtomicU64>,
    send_window: (Instant, u32),
}

impl Shard {
    pub fn new(
        cfg: ShardConfig,
        events: mpsc::Sender<(u32, Event)>,
        identify: Arc<IdentifyQueue>,
    ) -> (Self, ShardMessenger) {
        let (tx, rx) = mpsc::unbounded_channel();
        let latency_ms = Arc::new(AtomicU64::new(u64::MAX));
        let messenger = ShardMessenger {
            id: cfg.shard[0],
            tx,
            latency_ms: latency_ms.clone(),
        };
        let shard = Self {
            cfg,
            session: None,
            seq: None,
            commands: rx,
            events,
            identify,
            latency_ms,
            send_window: (Instant::now(), 0),
        };
        (shard, messenger)
    }

    fn id(&self) -> u32 {
        self.cfg.shard[0]
    }

    /// Boucle principale : se reconnecte indéfiniment sauf erreur fatale ou arrêt.
    pub async fn run(mut self) -> Result<()> {
        let mut failures: u32 = 0;
        loop {
            let started = Instant::now();
            match self.connect_and_run().await {
                Ok(Outcome::Shutdown) => {
                    info!(shard = self.id(), "shard arrêté");
                    return Ok(());
                }
                Ok(Outcome::Reconnect) => {
                    failures = 0;
                    debug!(
                        shard = self.id(),
                        resume = self.session.is_some(),
                        "reconnexion"
                    );
                }
                Err(e @ (Error::GatewayClosed { .. } | Error::InvalidToken)) => {
                    error!(shard = self.id(), error = %e, "erreur fatale du gateway");
                    return Err(e);
                }
                Err(e) => {
                    // Une connexion qui a tenu plusieurs minutes remet le compteur à zéro.
                    if started.elapsed() > Duration::from_secs(120) {
                        failures = 0;
                    }
                    failures += 1;
                    let wait = Duration::from_millis(
                        (1000u64 << failures.min(6)).min(60_000) + fastrand::u64(0..1000),
                    );
                    warn!(shard = self.id(), error = %e, ?wait, "connexion perdue, nouvelle tentative");
                    sleep(wait).await;
                }
            }
            if self.events.is_closed() {
                return Ok(());
            }
        }
    }

    async fn connect(&mut self) -> Result<(WsStream, Option<Inflater>)> {
        let base = self
            .session
            .as_ref()
            .map(|s| s.resume_url.as_str())
            .unwrap_or(&self.cfg.gateway_url);
        let mut url = format!("{}/?v=10&encoding=json", base.trim_end_matches('/'));
        let inflater = if self.cfg.compress && cfg!(feature = "zlib") {
            url.push_str("&compress=zlib-stream");
            Some(Inflater::new())
        } else {
            None
        };
        let mut config = WebSocketConfig::default();
        config.max_message_size = Some(128 << 20);
        config.max_frame_size = Some(32 << 20);
        let (ws, _) = timeout(
            Duration::from_secs(30),
            tokio_tungstenite::connect_async_with_config(url, Some(config), true),
        )
        .await
        .map_err(|_| Error::Validation("délai de connexion au gateway dépassé".into()))??;
        Ok((ws, inflater))
    }

    async fn connect_and_run(&mut self) -> Result<Outcome> {
        let (mut ws, mut inflater) = self.connect().await?;

        // 1) HELLO
        let interval = loop {
            let msg = timeout(Duration::from_secs(20), ws.next())
                .await
                .map_err(|_| Error::Validation("HELLO non reçu".into()))?
                .ok_or_else(|| Error::Validation("connexion fermée avant HELLO".into()))??;
            if let WsMessage::Close(frame) = &msg {
                return self.handle_close(frame.as_ref().map(|f| u16::from(f.code)));
            }
            let Some(bytes) = decode(&msg, inflater.as_mut())? else {
                continue;
            };
            let p: Payload<'_> = serde_json::from_slice(bytes)?;
            if p.op == opcode::HELLO {
                let hello: Hello = serde_json::from_str(p.d.map(RawValue::get).unwrap_or("{}"))?;
                break Duration::from_millis(hello.heartbeat_interval);
            }
        };

        // 2) IDENTIFY ou RESUME
        if let Some(session) = &self.session {
            info!(shard = self.id(), seq = ?self.seq, "reprise de session (RESUME)");
            let payload = serde_json::json!({
                "op": opcode::RESUME,
                "d": { "token": &*self.cfg.token, "session_id": session.id, "seq": self.seq }
            });
            ws.send(WsMessage::text(payload.to_string())).await?;
        } else {
            self.identify.wait(self.id()).await;
            self.send_identify(&mut ws).await?;
        }

        // 3) Boucle d'événements
        let jitter = interval.mul_f64(fastrand::f64());
        let mut heartbeat = tokio::time::interval_at((Instant::now() + jitter).into(), interval);
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut acked = true;
        let mut last_beat = Instant::now();

        loop {
            tokio::select! {
                biased;

                cmd = self.commands.recv() => {
                    match cmd {
                        None | Some(ShardCommand::Shutdown) => {
                            let _ = ws.close(Some(CloseFrame { code: CloseCode::Normal, reason: "".into() })).await;
                            return Ok(Outcome::Shutdown);
                        }
                        Some(ShardCommand::Presence(p)) => {
                            let payload = serde_json::json!({ "op": opcode::PRESENCE_UPDATE, "d": p }).to_string();
                            self.send_limited(&mut ws, payload).await?;
                        }
                        Some(ShardCommand::Send(payload)) => self.send_limited(&mut ws, payload).await?,
                    }
                }

                _ = heartbeat.tick() => {
                    if !acked {
                        // Pas d'ACK depuis le dernier heartbeat : connexion zombie.
                        warn!(shard = self.id(), "heartbeat sans ACK, connexion zombie → RESUME");
                        return self.close_for_resume(ws).await;
                    }
                    self.send_heartbeat(&mut ws).await?;
                    acked = false;
                    last_beat = Instant::now();
                }

                msg = ws.next() => {
                    let msg = match msg {
                        Some(Ok(m)) => m,
                        Some(Err(e)) => {
                            warn!(shard = self.id(), error = %e, "erreur WebSocket");
                            return Ok(Outcome::Reconnect);
                        }
                        None => return Ok(Outcome::Reconnect),
                    };
                    if let WsMessage::Close(frame) = &msg {
                        return self.handle_close(frame.as_ref().map(|f| u16::from(f.code)));
                    }
                    let Some(bytes) = decode(&msg, inflater.as_mut())? else { continue };
                    let p: Payload<'_> = match serde_json::from_slice(bytes) {
                        Ok(p) => p,
                        Err(e) => {
                            warn!(shard = self.id(), error = %e, "payload illisible ignoré");
                            continue;
                        }
                    };
                    match p.op {
                        opcode::DISPATCH => {
                            if let Some(s) = p.s {
                                self.seq = Some(s);
                            }
                            // Zéro copie : `d` pointe directement dans le buffer reçu.
                            if let (Some(name), Some(raw)) = (p.t.as_deref(), p.d) {
                                self.dispatch(name, raw).await?;
                            }
                        }
                        opcode::HEARTBEAT => self.send_heartbeat(&mut ws).await?,
                        opcode::HEARTBEAT_ACK => {
                            acked = true;
                            self.latency_ms.store(last_beat.elapsed().as_millis() as u64, Ordering::Relaxed);
                        }
                        opcode::RECONNECT => {
                            info!(shard = self.id(), "Discord demande une reconnexion");
                            return self.close_for_resume(ws).await;
                        }
                        opcode::INVALID_SESSION => {
                            let resumable = p.d.map(RawValue::get) == Some("true");
                            warn!(shard = self.id(), resumable, "session invalide");
                            if !resumable {
                                self.reset_session();
                            }
                            sleep(Duration::from_millis(1000 + fastrand::u64(0..4000))).await;
                            return self.close_for_resume(ws).await;
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    async fn dispatch(&mut self, name: &str, raw: &RawValue) -> Result<()> {
        let event = Event::from_dispatch(name, raw);
        match &event {
            Event::Ready(ready) => self.on_ready(ready),
            Event::Resumed => info!(shard = self.id(), "session reprise"),
            _ => {}
        }
        // Backpressure : si les handlers sont saturés, on ralentit la lecture
        // au lieu d'empiler les événements en RAM.
        self.events
            .send((self.id(), event))
            .await
            .map_err(|_| Error::Shutdown)
    }

    fn on_ready(&mut self, ready: &Ready) {
        info!(
            shard = self.id(),
            user = %ready.user.username,
            guilds = ready.guilds.len(),
            "connecté (READY)"
        );
        self.session = Some(Session {
            id: ready.session_id.clone(),
            resume_url: ready.resume_gateway_url.clone(),
        });
    }

    fn reset_session(&mut self) {
        self.session = None;
        self.seq = None;
    }

    fn handle_close(&mut self, code: Option<u16>) -> Result<Outcome> {
        let code = code.unwrap_or(1006);
        match close_action(code) {
            CloseAction::Fatal(reason) => Err(Error::GatewayClosed { code, reason }),
            CloseAction::Reidentify => {
                warn!(shard = self.id(), code, "gateway fermé, nouvelle session");
                self.reset_session();
                Ok(Outcome::Reconnect)
            }
            CloseAction::Resume => {
                warn!(shard = self.id(), code, "gateway fermé, reprise");
                Ok(Outcome::Reconnect)
            }
        }
    }

    /// Ferme avec un code ≠ 1000 pour conserver la session côté Discord.
    async fn close_for_resume(&mut self, mut ws: WsStream) -> Result<Outcome> {
        let frame = CloseFrame {
            code: CloseCode::Library(4000),
            reason: "reconnect".into(),
        };
        let _ = timeout(Duration::from_secs(5), ws.close(Some(frame))).await;
        Ok(Outcome::Reconnect)
    }

    async fn send_heartbeat(&mut self, ws: &mut WsStream) -> Result<()> {
        let payload = match self.seq {
            Some(s) => format!(r#"{{"op":1,"d":{s}}}"#),
            None => r#"{"op":1,"d":null}"#.to_owned(),
        };
        ws.send(WsMessage::text(payload)).await?;
        Ok(())
    }

    async fn send_identify(&mut self, ws: &mut WsStream) -> Result<()> {
        #[derive(Serialize)]
        struct Props {
            os: &'static str,
            browser: &'static str,
            device: &'static str,
        }
        #[derive(Serialize)]
        struct Identify<'a> {
            token: &'a str,
            intents: Intents,
            properties: Props,
            large_threshold: u8,
            shard: [u32; 2],
            #[serde(skip_serializing_if = "Option::is_none")]
            presence: Option<&'a PresenceData>,
        }
        let d = Identify {
            token: &self.cfg.token,
            intents: self.cfg.intents,
            properties: Props {
                os: std::env::consts::OS,
                browser: "rcord",
                device: "rcord",
            },
            large_threshold: self.cfg.large_threshold,
            shard: self.cfg.shard,
            presence: self.cfg.presence.as_ref(),
        };
        let payload = serde_json::json!({ "op": opcode::IDENTIFY, "d": d });
        info!(
            shard = self.id(),
            total = self.cfg.shard[1],
            "identification (IDENTIFY)"
        );
        ws.send(WsMessage::text(payload.to_string())).await?;
        Ok(())
    }

    async fn send_limited(&mut self, ws: &mut WsStream, payload: String) -> Result<()> {
        let now = Instant::now();
        if now.duration_since(self.send_window.0) >= SEND_WINDOW {
            self.send_window = (now, 0);
        }
        if self.send_window.1 >= SEND_LIMIT {
            let wait = SEND_WINDOW - now.duration_since(self.send_window.0);
            warn!(
                shard = self.id(),
                ?wait,
                "limite d'envoi gateway atteinte, commande retardée"
            );
            sleep(wait).await;
            self.send_window = (Instant::now(), 0);
        }
        self.send_window.1 += 1;
        ws.send(WsMessage::text(payload)).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    async fn next_json(
        ws: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    ) -> serde_json::Value {
        loop {
            match ws.next().await.expect("fin du flux").expect("erreur ws") {
                WsMessage::Text(t) => {
                    let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                    if v["op"] == 1 {
                        // Répond aux heartbeats et continue.
                        ws.send(WsMessage::text(r#"{"op":11}"#)).await.unwrap();
                        continue;
                    }
                    return v;
                }
                WsMessage::Close(_) => panic!("fermeture inattendue"),
                _ => continue,
            }
        }
    }

    /// Faux gateway : IDENTIFY → READY → MESSAGE_CREATE → RECONNECT → RESUME → RESUMED.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn identify_dispatch_reconnect_resume() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let resume_url = url.clone();

        let server = tokio::spawn(async move {
            // --- Connexion 1 ---
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            ws.send(WsMessage::text(
                r#"{"op":10,"d":{"heartbeat_interval":150}}"#,
            ))
            .await
            .unwrap();
            let identify = next_json(&mut ws).await;
            assert_eq!(identify["op"], 2);
            assert_eq!(identify["d"]["token"], "tok");
            assert_eq!(identify["d"]["intents"], 513);
            assert_eq!(identify["d"]["shard"], serde_json::json!([0, 1]));
            let ready = serde_json::json!({
                "op": 0, "s": 1, "t": "READY",
                "d": { "v": 10, "user": {"id":"1","username":"bot","bot":true}, "guilds": [{"id":"5","unavailable":true}],
                       "session_id": "sess", "resume_gateway_url": resume_url, "application": {"id":"9"} }
            });
            ws.send(WsMessage::text(ready.to_string())).await.unwrap();
            ws.send(WsMessage::text(
                r#"{"op":0,"s":2,"t":"MESSAGE_CREATE","d":{"id":"3","channel_id":"4","author":{"id":"2","username":"u"},"content":"salut"}}"#,
            ))
            .await
            .unwrap();
            // On laisse passer plusieurs heartbeats (avec ACK) avant de demander une reconnexion.
            let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
            let mut beats = 0;
            let mut last_seq = serde_json::Value::Null;
            while let Ok(Some(Ok(m))) = tokio::time::timeout_at(deadline, ws.next()).await {
                if let WsMessage::Text(t) = m {
                    let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                    assert_eq!(v["op"], 1, "seuls des heartbeats sont attendus ici");
                    last_seq = v["d"].clone();
                    beats += 1;
                    ws.send(WsMessage::text(r#"{"op":11}"#)).await.unwrap();
                }
            }
            assert!(beats >= 2, "heartbeats reçus : {beats}");
            assert_eq!(last_seq, 2, "le heartbeat doit porter la dernière séquence");
            ws.send(WsMessage::text(r#"{"op":7,"d":null}"#))
                .await
                .unwrap();
            // Le client ferme avec un code ≠ 1000 pour garder la session.
            while let Some(Ok(m)) = ws.next().await {
                if let WsMessage::Close(Some(f)) = m {
                    assert_ne!(u16::from(f.code), 1000);
                    break;
                }
            }

            // --- Connexion 2 : RESUME ---
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            ws.send(WsMessage::text(
                r#"{"op":10,"d":{"heartbeat_interval":150}}"#,
            ))
            .await
            .unwrap();
            let resume = next_json(&mut ws).await;
            assert_eq!(resume["op"], 6);
            assert_eq!(resume["d"]["session_id"], "sess");
            assert_eq!(resume["d"]["seq"], 2);
            ws.send(WsMessage::text(r#"{"op":0,"s":3,"t":"RESUMED","d":{}}"#))
                .await
                .unwrap();
            // Attend la fermeture propre (1000) demandée par le test.
            while let Some(Ok(m)) = ws.next().await {
                if let WsMessage::Close(Some(f)) = m {
                    assert_eq!(u16::from(f.code), 1000);
                    break;
                }
            }
        });

        let (tx, mut rx) = mpsc::channel(16);
        let cfg = ShardConfig {
            token: "tok".into(),
            intents: Intents::GUILDS | Intents::GUILD_MESSAGES,
            shard: [0, 1],
            presence: None,
            large_threshold: 50,
            gateway_url: url.into(),
            compress: false,
        };
        let (shard, messenger) = Shard::new(cfg, tx, Arc::new(IdentifyQueue::new(1)));
        let task = tokio::spawn(shard.run());

        let mut names = Vec::new();
        while names.len() < 3 {
            let (_, ev) = tokio::time::timeout(Duration::from_secs(10), rx.recv())
                .await
                .expect("timeout")
                .unwrap();
            if names.len() == 2 {
                // Avant RESUMED, au moins un heartbeat a été acquitté.
                assert!(
                    messenger.latency().is_some(),
                    "la latence doit être mesurée après un ACK"
                );
            }
            names.push(ev.name().to_owned());
        }
        assert_eq!(names, ["READY", "MESSAGE_CREATE", "RESUMED"]);

        messenger.shutdown();
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        server.await.unwrap();
    }

    /// Un code de fermeture fatal (4014) arrête le shard avec une erreur claire.
    #[tokio::test]
    async fn fatal_close_code_stops_shard() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            ws.send(WsMessage::text(
                r#"{"op":10,"d":{"heartbeat_interval":45000}}"#,
            ))
            .await
            .unwrap();
            let _ = next_json(&mut ws).await;
            let _ = ws
                .close(Some(CloseFrame {
                    code: CloseCode::Library(4014),
                    reason: "Disallowed intent(s)".into(),
                }))
                .await;
        });
        let (tx, _rx) = mpsc::channel(4);
        let cfg = ShardConfig {
            token: "tok".into(),
            intents: Intents::MESSAGE_CONTENT,
            shard: [0, 1],
            presence: None,
            large_threshold: 50,
            gateway_url: url.into(),
            compress: false,
        };
        let (shard, _m) = Shard::new(cfg, tx, Arc::new(IdentifyQueue::new(1)));
        let err = tokio::time::timeout(Duration::from_secs(10), shard.run())
            .await
            .unwrap()
            .unwrap_err();
        assert!(
            matches!(err, Error::GatewayClosed { code: 4014, .. }),
            "{err}"
        );
    }

    /// Heartbeats jamais acquittés → connexion zombie → reconnexion + RESUME.
    #[tokio::test]
    async fn zombie_connection_triggers_resume() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("ws://{}", listener.local_addr().unwrap());
        let resume_url = url.clone();
        let server = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            ws.send(WsMessage::text(
                r#"{"op":10,"d":{"heartbeat_interval":100}}"#,
            ))
            .await
            .unwrap();
            let _identify = next_json(&mut ws).await;
            let ready = serde_json::json!({
                "op": 0, "s": 1, "t": "READY",
                "d": { "v": 10, "user": {"id":"1","username":"bot"}, "guilds": [],
                       "session_id": "z", "resume_gateway_url": resume_url, "application": {"id":"9"} }
            });
            ws.send(WsMessage::text(ready.to_string())).await.unwrap();
            // On lit sans jamais répondre aux heartbeats.
            while let Some(Ok(m)) = ws.next().await {
                if matches!(m, WsMessage::Close(_)) {
                    break;
                }
            }
            let (tcp, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            ws.send(WsMessage::text(
                r#"{"op":10,"d":{"heartbeat_interval":45000}}"#,
            ))
            .await
            .unwrap();
            let resume = next_json(&mut ws).await;
            assert_eq!(resume["op"], 6);
            assert_eq!(resume["d"]["session_id"], "z");
            ws.send(WsMessage::text(r#"{"op":0,"s":2,"t":"RESUMED","d":{}}"#))
                .await
                .unwrap();
            let _ = ws.next().await;
        });
        let (tx, mut rx) = mpsc::channel(4);
        let cfg = ShardConfig {
            token: "tok".into(),
            intents: Intents::GUILDS,
            shard: [0, 1],
            presence: None,
            large_threshold: 50,
            gateway_url: url.into(),
            compress: false,
        };
        let (shard, m) = Shard::new(cfg, tx, Arc::new(IdentifyQueue::new(1)));
        let task = tokio::spawn(shard.run());
        let mut names = Vec::new();
        while names.len() < 2 {
            let (_, ev) = tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .expect("timeout")
                .unwrap();
            names.push(ev.name().to_owned());
        }
        assert_eq!(names, ["READY", "RESUMED"]);
        m.shutdown();
        let _ = tokio::time::timeout(Duration::from_secs(5), task).await;
        server.abort();
    }
}
