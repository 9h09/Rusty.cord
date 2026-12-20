//! Driver d'une connexion vocale : **une seule tâche tokio par serveur** gère le
//! gateway vocal, l'UDP, DAVE et l'horloge audio. Pas de verrou sur le chemin
//! critique, aucune allocation par trame hors chiffrement DAVE.

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio::time::{interval, timeout, Interval, MissedTickBehavior};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tracing::{debug, info, warn};

use super::crypto::{ip_discovery_request, parse_ip_discovery, Mode, Transport};
use super::dave::{self, Dave, DaveOutput};
use super::player::{CallInner, Cmd, DisconnectReason, EndReason, LoopMode, PlayerEvent};
use super::source::{produce, ResolvedCache, SourceError, Track};
use super::{ConnectionInfo, VoiceConfig, VoiceManager};

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const FRAME: Duration = Duration::from_millis(20);
const SILENCE: [u8; 3] = [0xF8, 0xFF, 0xFE];
const SILENCE_FRAMES: u8 = 5;
/// ~1 s d'audio d'avance : assez pour absorber un hoquet réseau, peu de RAM.
const BUFFER_FRAMES: usize = 50;
const MAX_FAILURES: u32 = 6;

pub(crate) fn spawn(
    info: ConnectionInfo,
    call: Arc<CallInner>,
    cmds: mpsc::UnboundedReceiver<Cmd>,
    manager: Weak<VoiceManager>,
    config: Arc<VoiceConfig>,
    events: broadcast::Sender<PlayerEvent>,
) -> JoinHandle<()> {
    let driver = Driver {
        info,
        call,
        cmds,
        manager,
        config,
        events,
        net: None,
        seq_ack: -1,
        cur: None,
        speaking: false,
        silence_left: 0,
        tick: None,
        idle_since: None,
        alone_since: None,
        failures: 0,
        stopped: false,
    };
    tokio::spawn(driver.run())
}

enum Outcome {
    Shutdown,
    Resume,
    Reconnect,
    Rejoin,
    Fatal(String),
}

struct Net {
    udp: Arc<UdpSocket>,
    mode: Mode,
    ssrc: u32,
    transport: Option<Transport>,
    dave: Option<Dave>,
    connected: HashSet<u64>,
    ready: bool,
    keepalive: u32,
}

struct Current {
    track: Track,
    rx: mpsc::Receiver<Bytes>,
    task: JoinHandle<Result<(), SourceError>>,
    cache: ResolvedCache,
    offset: Duration,
    frames: u64,
}

impl Current {
    fn position(&self) -> Duration {
        self.offset + FRAME * self.frames as u32
    }
}

struct Driver {
    info: ConnectionInfo,
    call: Arc<CallInner>,
    cmds: mpsc::UnboundedReceiver<Cmd>,
    manager: Weak<VoiceManager>,
    config: Arc<VoiceConfig>,
    events: broadcast::Sender<PlayerEvent>,
    net: Option<Net>,
    seq_ack: i64,
    cur: Option<Current>,
    speaking: bool,
    silence_left: u8,
    tick: Option<Interval>,
    idle_since: Option<Instant>,
    alone_since: Option<Instant>,
    failures: u32,
    /// `true` après un `stop()` explicite : pas d'événement QueueEnd.
    stopped: bool,
}

async fn tick_opt(i: &mut Option<Interval>) {
    match i {
        Some(i) => {
            i.tick().await;
        }
        None => std::future::pending().await,
    }
}

async fn udp_recv(net: &Option<Net>, buf: &mut [u8]) -> std::io::Result<usize> {
    match net {
        Some(n) => n.udp.recv(buf).await,
        None => std::future::pending().await,
    }
}

fn now_ms() -> u64 {
    crate::util::now_ms()
}

impl Driver {
    fn guild(&self) -> crate::model::id::GuildId {
        self.info.guild_id
    }

    fn emit(&self, e: PlayerEvent) {
        let _ = self.events.send(e);
    }

    async fn run(mut self) {
        loop {
            let outcome = self.session().await;
            match outcome {
                Outcome::Shutdown => break,
                Outcome::Resume => {
                    self.failures += 1;
                    if !self.net.as_ref().is_some_and(|n| n.ready) {
                        self.net = None;
                    }
                }
                Outcome::Reconnect => {
                    self.failures += 1;
                    self.net = None;
                }
                Outcome::Rejoin => {
                    self.failures += 1;
                    self.net = None;
                    let Some(m) = self.manager.upgrade() else {
                        break;
                    };
                    let channel =
                        crate::model::id::ChannelId(self.call.channel_id.load(Ordering::Relaxed));
                    match m.handshake(self.guild(), channel).await {
                        Ok(info) => self.info = info,
                        Err(e) => {
                            self.fail(e.to_string());
                            break;
                        }
                    }
                }
                Outcome::Fatal(reason) => {
                    self.fail(reason);
                    break;
                }
            }
            if self.failures >= MAX_FAILURES {
                self.fail("trop d'échecs de connexion".into());
                break;
            }
            if self.failures > 1 {
                let wait =
                    Duration::from_millis((500u64 << self.failures.min(5)) + fastrand::u64(0..500));
                tokio::time::sleep(wait).await;
            }
        }
        if let Some(cur) = self.cur.take() {
            cur.task.abort();
        }
        *self.call.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
        debug!(guild = %self.guild(), "driver vocal terminé");
    }

    fn fail(&self, reason: String) {
        warn!(guild = %self.guild(), %reason, "connexion vocale abandonnée");
        if let Some(m) = self.manager.upgrade() {
            if m.get(self.guild())
                .is_some_and(|c| Arc::ptr_eq(&c.inner, &self.call))
            {
                m.forget(self.guild());
                m.emit(PlayerEvent::Disconnected {
                    guild_id: self.guild(),
                    reason: DisconnectReason::Failed(reason),
                });
            }
        }
    }

    // ==================================================================
    // Gateway vocal
    // ==================================================================

    async fn session(&mut self) -> Outcome {
        let ep = self.info.endpoint.trim_end_matches('/');
        let url = if ep.starts_with("ws://") || ep.starts_with("wss://") {
            format!("{ep}/?v=8")
        } else {
            format!("wss://{ep}/?v=8")
        };
        let mut ws = match timeout(
            Duration::from_secs(15),
            tokio_tungstenite::connect_async(url),
        )
        .await
        {
            Ok(Ok((ws, _))) => ws,
            Ok(Err(e)) => {
                warn!(guild = %self.guild(), error = %e, "connexion au gateway vocal impossible");
                return Outcome::Reconnect;
            }
            Err(_) => return Outcome::Reconnect,
        };

        let resuming = self.net.as_ref().is_some_and(|n| n.ready);
        let hello = if resuming {
            json!({ "op": 7, "d": {
                "server_id": self.info.guild_id, "session_id": self.info.session_id,
                "token": self.info.token, "seq_ack": self.seq_ack } })
        } else {
            self.net = None;
            self.seq_ack = -1;
            json!({ "op": 0, "d": {
                "server_id": self.info.guild_id, "user_id": self.info.user_id,
                "session_id": self.info.session_id, "token": self.info.token,
                "max_dave_protocol_version": dave::max_protocol_version() } })
        };
        if ws.send(WsMessage::text(hello.to_string())).await.is_err() {
            return Outcome::Reconnect;
        }

        let mut heartbeat: Option<Interval> = None;
        let mut missed = 0u8;
        let mut last_beat = Instant::now();
        let mut house = interval(Duration::from_secs(5));
        house.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut udp_buf = vec![0u8; 2048];

        loop {
            tokio::select! {
                biased;

                cmd = self.cmds.recv() => {
                    match cmd {
                        None | Some(Cmd::Shutdown) => {
                            close(&mut ws, CloseCode::Normal).await;
                            return Outcome::Shutdown;
                        }
                        Some(Cmd::Reconnect(info)) => {
                            self.info = info;
                            close(&mut ws, CloseCode::Normal).await;
                            self.failures = 0;
                            return Outcome::Reconnect;
                        }
                        Some(Cmd::Rejoin) => {
                            close(&mut ws, CloseCode::Normal).await;
                            self.failures = 0;
                            return Outcome::Rejoin;
                        }
                        Some(c) => self.player_cmd(c),
                    }
                }

                _ = tick_opt(&mut self.tick) => self.on_audio_tick(&mut ws).await,

                _ = tick_opt(&mut heartbeat) => {
                    if missed >= 3 {
                        warn!(guild = %self.guild(), "gateway vocal sans réponse, reprise");
                        return Outcome::Resume;
                    }
                    missed += 1;
                    last_beat = Instant::now();
                    let hb = json!({ "op": 3, "d": { "t": now_ms(), "seq_ack": self.seq_ack } });
                    if ws.send(WsMessage::text(hb.to_string())).await.is_err() {
                        return Outcome::Resume;
                    }
                }

                msg = ws.next() => {
                    let msg = match msg {
                        Some(Ok(m)) => m,
                        _ => return Outcome::Resume,
                    };
                    match msg {
                        WsMessage::Text(t) => {
                            let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                            if let Some(s) = v.get("seq").and_then(Value::as_i64) {
                                self.seq_ack = s;
                            }
                            let op = v.get("op").and_then(Value::as_u64).unwrap_or(u64::MAX) as u8;
                            let d = v.get("d").cloned().unwrap_or(Value::Null);
                            match op {
                                8 => {
                                    let ms = d.get("heartbeat_interval").and_then(Value::as_f64).unwrap_or(13_750.0);
                                    let period = Duration::from_secs_f64((ms / 1000.0).max(1.0));
                                    let mut i = tokio::time::interval_at((Instant::now() + period).into(), period);
                                    i.set_missed_tick_behavior(MissedTickBehavior::Delay);
                                    heartbeat = Some(i);
                                }
                                6 => {
                                    missed = 0;
                                    self.call.latency_ms.store(last_beat.elapsed().as_millis() as u64, Ordering::Relaxed);
                                }
                                _ => {
                                    if let Some(o) = self.on_json(&mut ws, op, &d).await {
                                        return o;
                                    }
                                }
                            }
                        }
                        WsMessage::Binary(b) if b.len() >= 3 => {
                            self.seq_ack = i64::from(u16::from_be_bytes([b[0], b[1]]));
                            let (op, payload) = (b[2], &b[3..]);
                            let out = match self.net.as_mut() {
                                Some(Net { dave: Some(dave), connected, .. }) => dave.handle_binary(op, payload, connected),
                                _ => Vec::new(),
                            };
                            self.send_dave(&mut ws, out).await;
                        }
                        WsMessage::Close(frame) => {
                            let code = frame.map(|f| u16::from(f.code)).unwrap_or(1006);
                            return self.close_outcome(code).await;
                        }
                        _ => {}
                    }
                }

                r = udp_recv(&self.net, &mut udp_buf) => {
                    // Audio des autres participants : non décodé (bot en sourdine par défaut).
                    if r.is_err() {
                        return Outcome::Resume;
                    }
                }

                _ = house.tick() => {
                    if let Some(net) = self.net.as_mut() {
                        net.keepalive = net.keepalive.wrapping_add(1);
                        let mut ka = [0u8; 8];
                        ka[..4].copy_from_slice(&net.keepalive.to_le_bytes());
                        let _ = net.udp.send(&ka).await;
                    }
                    if let Some(o) = self.housekeeping() {
                        close(&mut ws, CloseCode::Normal).await;
                        return o;
                    }
                }
            }
        }
    }

    async fn on_json(&mut self, ws: &mut Ws, op: u8, d: &Value) -> Option<Outcome> {
        match op {
            // READY : SSRC + adresse UDP du serveur vocal.
            2 => {
                let ssrc = d.get("ssrc")?.as_u64()? as u32;
                let ip = d.get("ip")?.as_str()?.to_owned();
                let port = d.get("port")?.as_u64()? as u16;
                let modes: Vec<String> = d
                    .get("modes")
                    .and_then(|m| serde_json::from_value(m.clone()).ok())
                    .unwrap_or_default();
                let Some(mode) = Mode::choose(&modes) else {
                    return Some(Outcome::Fatal(format!(
                        "aucun mode de chiffrement compatible : {modes:?}"
                    )));
                };
                let (udp, (my_ip, my_port)) = match udp_handshake(&ip, port, ssrc).await {
                    Ok(v) => v,
                    Err(e) => {
                        warn!(guild = %self.guild(), error = %e, "échec de la découverte d'IP");
                        return Some(Outcome::Reconnect);
                    }
                };
                debug!(guild = %self.guild(), %my_ip, my_port, mode = mode.name(), "UDP prêt");
                let select = json!({ "op": 1, "d": { "protocol": "udp",
                    "data": { "address": my_ip, "port": my_port, "mode": mode.name() } } });
                if ws.send(WsMessage::text(select.to_string())).await.is_err() {
                    return Some(Outcome::Reconnect);
                }
                self.net = Some(Net {
                    udp: Arc::new(udp),
                    mode,
                    ssrc,
                    transport: None,
                    dave: None,
                    connected: HashSet::new(),
                    ready: false,
                    keepalive: 0,
                });
            }
            // SESSION DESCRIPTION : clé de chiffrement + version DAVE.
            4 => {
                let net = self.net.as_mut()?;
                let key: Vec<u8> = serde_json::from_value(d.get("secret_key")?.clone()).ok()?;
                let mode = d
                    .get("mode")
                    .and_then(Value::as_str)
                    .and_then(Mode::from_name)
                    .unwrap_or(net.mode);
                match Transport::new(mode, &key, net.ssrc) {
                    Ok(t) => net.transport = Some(t),
                    Err(e) => {
                        return Some(Outcome::Fatal(format!("clé de chiffrement invalide : {e}")))
                    }
                }
                let version = d
                    .get("dave_protocol_version")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u16;
                let mut dave = Dave::new(version, self.info.user_id.0, self.info.channel_id.0);
                let out = if version > 0 {
                    dave.reinit()
                } else {
                    Vec::new()
                };
                net.dave = Some(dave);
                net.ready = true;
                self.failures = 0;
                self.speaking = false;
                info!(guild = %self.guild(), mode = mode.name(), dave = version, "connexion vocale prête");
                self.send_dave(ws, out).await;
                if self.cur.is_none() {
                    self.next_after(None, false);
                } else {
                    self.ensure_tick();
                }
            }
            // RESUMED
            9 => {
                self.failures = 0;
                self.speaking = false;
                debug!(guild = %self.guild(), "session vocale reprise");
            }
            // Clients connectés / déconnecté (nécessaire à la validation DAVE).
            11 => {
                if let (Some(net), Some(ids)) = (
                    self.net.as_mut(),
                    d.get("user_ids").and_then(Value::as_array),
                ) {
                    net.connected
                        .extend(ids.iter().filter_map(|i| i.as_str()?.parse::<u64>().ok()));
                }
            }
            13 => {
                if let (Some(net), Some(id)) = (
                    self.net.as_mut(),
                    d.get("user_id")
                        .and_then(Value::as_str)
                        .and_then(|s| s.parse::<u64>().ok()),
                ) {
                    net.connected.remove(&id);
                }
            }
            dave::OP_PREPARE_TRANSITION | dave::OP_EXECUTE_TRANSITION | dave::OP_PREPARE_EPOCH => {
                let out = match self.net.as_mut() {
                    Some(Net {
                        dave: Some(dave), ..
                    }) => dave.handle_json(op, d),
                    _ => Vec::new(),
                };
                self.send_dave(ws, out).await;
            }
            _ => {}
        }
        None
    }

    async fn send_dave(&mut self, ws: &mut Ws, out: Vec<DaveOutput>) {
        for o in out {
            let msg = match o {
                DaveOutput::Json { op, transition_id } => WsMessage::text(
                    json!({ "op": op, "d": { "transition_id": transition_id } }).to_string(),
                ),
                DaveOutput::Binary { op, payload } => {
                    let mut b = Vec::with_capacity(payload.len() + 1);
                    b.push(op);
                    b.extend_from_slice(&payload);
                    WsMessage::binary(b)
                }
            };
            let _ = ws.send(msg).await;
        }
        let code = self
            .net
            .as_ref()
            .and_then(|n| n.dave.as_ref())
            .and_then(Dave::privacy_code);
        *self
            .call
            .privacy_code
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = code;
    }

    async fn close_outcome(&mut self, code: u16) -> Outcome {
        debug!(guild = %self.guild(), code, "gateway vocal fermé");
        match code {
            // Déconnecté (expulsé, salon supprimé ou déplacé) : le gestionnaire
            // nous dit quoi faire via VOICE_STATE_UPDATE.
            4014 => match timeout(Duration::from_secs(3), self.cmds.recv()).await {
                Ok(Some(Cmd::Reconnect(info))) => {
                    self.info = info;
                    Outcome::Reconnect
                }
                Ok(Some(Cmd::Rejoin)) => Outcome::Rejoin,
                Ok(None | Some(Cmd::Shutdown)) => Outcome::Shutdown,
                Ok(Some(_)) | Err(_) => Outcome::Rejoin,
            },
            4006 | 4009 => Outcome::Rejoin,
            4015 => Outcome::Resume,
            c if c < 4000 => Outcome::Resume,
            4004 => Outcome::Fatal("authentification vocale refusée".into()),
            4016 => Outcome::Fatal("mode de chiffrement refusé".into()),
            4017 => Outcome::Fatal("DAVE requis mais non négocié".into()),
            4022 => Outcome::Fatal("appel terminé".into()),
            4021 => {
                tokio::time::sleep(Duration::from_secs(5)).await;
                Outcome::Reconnect
            }
            _ => Outcome::Reconnect,
        }
    }

    // ==================================================================
    // Lecteur
    // ==================================================================

    fn player_cmd(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Wake => {
                self.stopped = false;
                if self.cur.is_none() {
                    self.next_after(None, false);
                }
            }
            Cmd::Skip => {
                let ended = self.end_current(EndReason::Skipped);
                self.next_after(ended, true);
            }
            Cmd::Stop => {
                self.stopped = true;
                self.end_current(EndReason::Stopped);
                self.idle_since = Some(Instant::now());
            }
            Cmd::Pause(true) => self.begin_silence(),
            Cmd::Pause(false) => self.ensure_tick(),
            Cmd::Seek(pos) => self.restart_current(Some(pos)),
            Cmd::Volume => self.restart_current(None),
            Cmd::Reconnect(_) | Cmd::Rejoin | Cmd::Shutdown => {}
        }
    }

    fn start(&mut self, track: Track, offset: Duration) {
        let (tx, rx) = mpsc::channel(BUFFER_FRAMES);
        let cache = ResolvedCache::default();
        let task = tokio::spawn(produce(
            self.config.clone(),
            track.source.clone(),
            cache.clone(),
            offset,
            self.call.volume(),
            tx,
        ));
        *self.call.now.lock().unwrap_or_else(|e| e.into_inner()) = Some(track.info.clone());
        self.call
            .position_ms
            .store(offset.as_millis() as u64, Ordering::Relaxed);
        self.emit(PlayerEvent::TrackStart {
            guild_id: self.guild(),
            track: track.info.clone(),
        });
        debug!(guild = %self.guild(), title = %track.info.title, "lecture");
        self.cur = Some(Current {
            track,
            rx,
            task,
            cache,
            offset,
            frames: 0,
        });
        self.idle_since = None;
        self.ensure_tick();
    }

    /// Relance ffmpeg à une position donnée (seek) ou à la position actuelle (volume).
    fn restart_current(&mut self, pos: Option<Duration>) {
        let config = self.config.clone();
        let volume = self.call.volume();
        let Some(cur) = self.cur.as_mut() else { return };
        let mut pos = pos.unwrap_or_else(|| cur.position());
        if let Some(d) = cur.track.info.duration {
            pos = pos.min(d.saturating_sub(Duration::from_secs(1)));
        }
        cur.task.abort();
        let (tx, rx) = mpsc::channel(BUFFER_FRAMES);
        cur.task = tokio::spawn(produce(
            config,
            cur.track.source.clone(),
            cur.cache.clone(),
            pos,
            volume,
            tx,
        ));
        cur.rx = rx;
        cur.offset = pos;
        cur.frames = 0;
        self.call
            .position_ms
            .store(pos.as_millis() as u64, Ordering::Relaxed);
    }

    fn end_current(&mut self, reason: EndReason) -> Option<Track> {
        let cur = self.cur.take()?;
        cur.task.abort();
        *self.call.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.call.position_ms.store(0, Ordering::Relaxed);
        self.emit(PlayerEvent::TrackEnd {
            guild_id: self.guild(),
            track: cur.track.info.clone(),
            reason,
        });
        self.begin_silence();
        Some(cur.track)
    }

    /// Choisit la piste suivante selon le mode de boucle.
    fn next_after(&mut self, ended: Option<Track>, skipped: bool) {
        if let Some(t) = ended {
            match self.call.loop_mode() {
                LoopMode::Track if !skipped => return self.start(t, Duration::ZERO),
                LoopMode::Queue => self.call.lock_queue().push_back(t),
                _ => {}
            }
            let next = self.call.lock_queue().pop_front();
            match next {
                Some(n) => self.start(n, Duration::ZERO),
                None => {
                    self.idle_since = Some(Instant::now());
                    if !self.stopped {
                        self.emit(PlayerEvent::QueueEnd {
                            guild_id: self.guild(),
                        });
                    }
                }
            }
        } else {
            let next = self.call.lock_queue().pop_front();
            if let Some(n) = next {
                self.start(n, Duration::ZERO);
            }
        }
    }

    fn begin_silence(&mut self) {
        if self.speaking {
            self.silence_left = SILENCE_FRAMES;
        }
        self.ensure_tick();
    }

    fn ensure_tick(&mut self) {
        if self.tick.is_none() {
            let mut i = interval(FRAME);
            // Si la tâche prend du retard, on rattrape : le débit audio reste exact.
            i.set_missed_tick_behavior(MissedTickBehavior::Burst);
            self.tick = Some(i);
        }
    }

    async fn on_audio_tick(&mut self, ws: &mut Ws) {
        let paused = self.call.paused.load(Ordering::Relaxed);
        if paused || self.cur.is_none() {
            if self.silence_left > 0 {
                self.silence_left -= 1;
                self.send_frame(ws, &SILENCE).await;
            } else {
                if self.speaking {
                    self.set_speaking(ws, false).await;
                }
                if self.cur.is_none() || paused {
                    self.tick = None;
                }
            }
            return;
        }
        if !self.net.as_ref().is_some_and(|n| n.ready) {
            return;
        }
        let cur = self.cur.as_mut().expect("vérifié plus haut");
        match cur.rx.try_recv() {
            Ok(frame) => {
                cur.frames += 1;
                let pos = cur.position();
                self.call
                    .position_ms
                    .store(pos.as_millis() as u64, Ordering::Relaxed);
                self.send_frame(ws, &frame).await;
            }
            // Sous-alimentation (résolution yt-dlp ou réseau lent) : on attend.
            Err(mpsc::error::TryRecvError::Empty) => {}
            Err(mpsc::error::TryRecvError::Disconnected) => {
                let mut cur = self.cur.take().expect("vérifié plus haut");
                let result = (&mut cur.task).await;
                let reason = match result {
                    Ok(Ok(())) => EndReason::Finished,
                    Ok(Err(e)) => EndReason::Error(e.to_string()),
                    Err(e) => EndReason::Error(e.to_string()),
                };
                let errored = matches!(reason, EndReason::Error(_));
                if errored {
                    warn!(guild = %self.guild(), title = %cur.track.info.title, ?reason, "erreur de lecture");
                }
                *self.call.now.lock().unwrap_or_else(|e| e.into_inner()) = None;
                self.emit(PlayerEvent::TrackEnd {
                    guild_id: self.guild(),
                    track: cur.track.info.clone(),
                    reason,
                });
                self.begin_silence();
                // Une piste en erreur n'est jamais rejouée en boucle.
                self.next_after(Some(cur.track), errored);
            }
        }
    }

    async fn send_frame(&mut self, ws: &mut Ws, opus: &[u8]) {
        if !self.speaking {
            self.set_speaking(ws, true).await;
        }
        let Some(net) = self.net.as_mut() else { return };
        let (Some(transport), Some(dave)) = (net.transport.as_mut(), net.dave.as_mut()) else {
            return;
        };
        let e2ee = dave.encrypt(opus);
        match transport.packet(&e2ee) {
            Ok(pkt) => {
                let _ = net.udp.send(pkt).await;
            }
            Err(e) => warn!(error = %e, "chiffrement RTP impossible"),
        }
    }

    async fn set_speaking(&mut self, ws: &mut Ws, on: bool) {
        let Some(ssrc) = self.net.as_ref().map(|n| n.ssrc) else {
            return;
        };
        self.speaking = on;
        let msg = json!({ "op": 5, "d": { "speaking": u8::from(on), "delay": 0, "ssrc": ssrc } });
        let _ = ws.send(WsMessage::text(msg.to_string())).await;
    }

    /// Déconnexion automatique (inactivité, salon vide).
    fn housekeeping(&mut self) -> Option<Outcome> {
        let m = self.manager.upgrade()?;
        let now = Instant::now();
        if let Some(limit) = self.config.idle_timeout {
            let idle = self.cur.is_none() && self.call.lock_queue().is_empty();
            if !idle {
                self.idle_since = None;
            } else if now.duration_since(*self.idle_since.get_or_insert(now)) >= limit {
                info!(guild = %self.guild(), "inactif, départ du salon vocal");
                m.leave_with(self.guild(), DisconnectReason::Idle);
                return Some(Outcome::Shutdown);
            }
        }
        if let Some(limit) = self.config.alone_timeout {
            let channel = crate::model::id::ChannelId(self.call.channel_id.load(Ordering::Relaxed));
            if m.listeners(self.guild(), channel) > 0 {
                self.alone_since = None;
            } else if now.duration_since(*self.alone_since.get_or_insert(now)) >= limit {
                info!(guild = %self.guild(), "plus personne dans le salon, départ");
                m.leave_with(self.guild(), DisconnectReason::Alone);
                return Some(Outcome::Shutdown);
            }
        }
        None
    }
}

async fn close(ws: &mut Ws, code: CloseCode) {
    let _ = timeout(
        Duration::from_secs(2),
        ws.close(Some(CloseFrame {
            code,
            reason: "".into(),
        })),
    )
    .await;
}

/// Ouvre l'UDP vers le serveur vocal et découvre notre IP/port publics.
async fn udp_handshake(
    ip: &str,
    port: u16,
    ssrc: u32,
) -> std::io::Result<(UdpSocket, (String, u16))> {
    let udp = UdpSocket::bind("0.0.0.0:0").await?;
    udp.connect((ip, port)).await?;
    let req = ip_discovery_request(ssrc);
    let mut buf = [0u8; 128];
    for _ in 0..3 {
        udp.send(&req).await?;
        let deadline = Instant::now() + Duration::from_secs(2);
        while let Ok(Ok(n)) = tokio::time::timeout_at(deadline.into(), udp.recv(&mut buf)).await {
            if let Some(addr) = parse_ip_discovery(&buf[..n]) {
                return Ok((udp, addr));
            }
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        "pas de réponse à la découverte d'IP",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::Intents;
    use crate::model::id::{ChannelId, GuildId, UserId};
    use crate::voice::player::Call;
    use tokio::net::TcpListener;

    fn sine_wav(secs: u32) -> Option<std::path::PathBuf> {
        let dir = std::env::temp_dir().join(format!(
            "rcord-voice-{}-{}",
            std::process::id(),
            fastrand::u32(..)
        ));
        std::fs::create_dir_all(&dir).ok()?;
        let wav = dir.join("sine.wav");
        let ok = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                &format!("sine=frequency=440:duration={secs}"),
            ])
            .arg(&wav)
            .status()
            .ok()?
            .success();
        ok.then_some(wav)
    }

    /// Faux serveur vocal complet (WebSocket + UDP) : vérifie le handshake,
    /// la découverte d'IP, le chiffrement RTP, le rythme 20 ms et les événements.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn plays_track_through_mock_voice_server() {
        let Some(wav) = sine_wav(1) else {
            eprintln!("ffmpeg absent, test ignoré");
            return;
        };
        let key: Vec<u8> = (1..=32).collect();
        let ws_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_addr = ws_listener.local_addr().unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let udp_port = udp.local_addr().unwrap().port();

        // --- UDP : découverte d'IP puis collecte des paquets RTP ---
        let udp_key = key.clone();
        let udp_task = tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            let mut frames: Vec<(Instant, Vec<u8>, u16)> = Vec::new();
            loop {
                let Ok(Ok((n, from))) =
                    timeout(Duration::from_secs(4), udp.recv_from(&mut buf)).await
                else {
                    break;
                };
                let p = &buf[..n];
                if n == 74 && u16::from_be_bytes([p[0], p[1]]) == 1 {
                    let mut resp = [0u8; 74];
                    resp[0..2].copy_from_slice(&2u16.to_be_bytes());
                    resp[2..4].copy_from_slice(&70u16.to_be_bytes());
                    resp[4..8].copy_from_slice(&p[4..8]);
                    resp[8..17].copy_from_slice(b"127.0.0.1");
                    resp[72..74].copy_from_slice(&from.port().to_be_bytes());
                    udp.send_to(&resp, from).await.unwrap();
                } else if n > 12 && p[0] == 0x80 {
                    assert_eq!(p[1], 0x78, "payload type Opus");
                    assert_eq!(&p[8..12], &77u32.to_be_bytes(), "SSRC");
                    let seq = u16::from_be_bytes([p[2], p[3]]);
                    let opus =
                        Transport::open(Mode::Aes256Gcm, &udp_key, p).expect("déchiffrement RTP");
                    frames.push((Instant::now(), opus, seq));
                }
            }
            frames
        });

        // --- WebSocket : gateway vocal v8 ---
        let ws_key = key.clone();
        let ws_task = tokio::spawn(async move {
            let (tcp, _) = ws_listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
            let mut ops = Vec::new();
            let mut seq = 0;
            while let Ok(Some(Ok(m))) = timeout(Duration::from_secs(6), ws.next()).await {
                let WsMessage::Text(t) = m else {
                    if matches!(m, WsMessage::Close(_)) {
                        break;
                    }
                    continue;
                };
                let v: Value = serde_json::from_str(&t).unwrap();
                let op = v["op"].as_u64().unwrap();
                ops.push(v.clone());
                seq += 1;
                match op {
                    0 => {
                        assert_eq!(v["d"]["server_id"], "1");
                        assert_eq!(v["d"]["user_id"], "5");
                        assert_eq!(
                            v["d"]["max_dave_protocol_version"],
                            dave::max_protocol_version()
                        );
                        let hello = json!({"op": 8, "d": {"heartbeat_interval": 150.0, "v": 8}});
                        ws.send(WsMessage::text(hello.to_string())).await.unwrap();
                        let ready = json!({"op": 2, "seq": seq, "d": {"ssrc": 77, "ip": "127.0.0.1", "port": udp_port,
                            "modes": ["aead_xchacha20_poly1305_rtpsize", "aead_aes256_gcm_rtpsize"]}});
                        ws.send(WsMessage::text(ready.to_string())).await.unwrap();
                    }
                    1 => {
                        assert_eq!(v["d"]["data"]["mode"], "aead_aes256_gcm_rtpsize");
                        assert_eq!(v["d"]["data"]["address"], "127.0.0.1");
                        let sd = json!({"op": 4, "seq": seq, "d": {"mode": "aead_aes256_gcm_rtpsize",
                            "secret_key": ws_key, "dave_protocol_version": 0}});
                        ws.send(WsMessage::text(sd.to_string())).await.unwrap();
                    }
                    3 => {
                        assert!(
                            v["d"]["seq_ack"].as_i64().unwrap() >= 1,
                            "seq_ack doit être transmis"
                        );
                        let ack = json!({"op": 6, "d": {"t": v["d"]["t"]}});
                        ws.send(WsMessage::text(ack.to_string())).await.unwrap();
                    }
                    _ => {}
                }
            }
            ops
        });

        let manager = VoiceManager::new(
            VoiceConfig {
                idle_timeout: None,
                alone_timeout: None,
                ..Default::default()
            },
            Intents::GUILD_VOICE_STATES,
        );
        let mut events = manager.events();
        let (call, rx) = Call::new(GuildId(1), ChannelId(2), 1.0);
        call.enqueue(Track::file(&wav));
        let info = ConnectionInfo {
            guild_id: GuildId(1),
            channel_id: ChannelId(2),
            user_id: UserId(5),
            session_id: "sess".into(),
            token: "tok".into(),
            endpoint: format!("ws://{ws_addr}"),
        };
        let driver = spawn(
            info,
            call.inner.clone(),
            rx,
            Arc::downgrade(&manager),
            manager.config.clone(),
            manager.events.clone(),
        );

        let mut names = Vec::new();
        while let Ok(Ok(e)) = timeout(Duration::from_secs(8), events.recv()).await {
            match &e {
                PlayerEvent::TrackStart { track, .. } => {
                    assert_eq!(track.title, "sine");
                    names.push("start");
                }
                PlayerEvent::TrackEnd { reason, .. } => {
                    assert_eq!(*reason, EndReason::Finished);
                    names.push("end");
                }
                PlayerEvent::QueueEnd { .. } => {
                    names.push("queue_end");
                    break;
                }
                PlayerEvent::Disconnected { reason, .. } => panic!("déconnecté : {reason:?}"),
            }
        }
        assert_eq!(names, ["start", "end", "queue_end"]);
        assert!(call.latency().is_some(), "latence vocale mesurée");

        // Laisse partir les trames de silence, puis arrêt propre.
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = call.inner.cmd.send(Cmd::Shutdown);
        timeout(Duration::from_secs(5), driver)
            .await
            .unwrap()
            .unwrap();

        let ops = ws_task.await.unwrap();
        let speaking: Vec<u64> = ops
            .iter()
            .filter(|o| o["op"] == 5)
            .map(|o| o["d"]["speaking"].as_u64().unwrap())
            .collect();
        assert_eq!(speaking, [1, 0], "speaking activé puis désactivé");

        let frames = udp_task.await.unwrap();
        let audio: Vec<_> = frames.iter().filter(|f| f.1 != SILENCE).collect();
        let silence = frames.iter().filter(|f| f.1 == SILENCE).count();
        assert!(
            (48..=52).contains(&audio.len()),
            "trames audio : {}",
            audio.len()
        );
        assert_eq!(
            silence, SILENCE_FRAMES as usize,
            "5 trames de silence en fin de lecture"
        );
        for w in frames.windows(2) {
            assert_eq!(
                w[1].2,
                w[0].2.wrapping_add(1),
                "numéros de séquence RTP consécutifs"
            );
        }
        let span = audio.last().unwrap().0 - audio.first().unwrap().0;
        assert!(
            span >= Duration::from_millis(850) && span <= Duration::from_millis(1300),
            "rythme : {span:?}"
        );
        let _ = std::fs::remove_dir_all(wav.parent().unwrap());
    }
}
