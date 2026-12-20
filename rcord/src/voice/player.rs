//! `Call` : poignée sur la connexion vocale d'un serveur et son lecteur de musique.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc;

use super::source::{Track, TrackInfo};
use super::ConnectionInfo;
use crate::model::id::{ChannelId, GuildId};

/// Mode de répétition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LoopMode {
    #[default]
    Off,
    /// Répète la piste en cours.
    Track,
    /// Remet chaque piste terminée en fin de file.
    Queue,
}

/// Pourquoi une piste s'est arrêtée.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EndReason {
    Finished,
    Skipped,
    Stopped,
    Error(String),
}

/// Pourquoi le bot a quitté le salon vocal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisconnectReason {
    /// `leave()` appelé.
    Left,
    /// Déconnecté par un modérateur ou salon supprimé.
    Kicked,
    /// Rien à jouer pendant `idle_timeout`.
    Idle,
    /// Seul dans le salon pendant `alone_timeout`.
    Alone,
    /// Connexion impossible après plusieurs tentatives.
    Failed(String),
}

/// Événements du lecteur, à écouter avec `ctx.voice().events()`.
#[derive(Clone, Debug)]
pub enum PlayerEvent {
    TrackStart {
        guild_id: GuildId,
        track: TrackInfo,
    },
    TrackEnd {
        guild_id: GuildId,
        track: TrackInfo,
        reason: EndReason,
    },
    QueueEnd {
        guild_id: GuildId,
    },
    Disconnected {
        guild_id: GuildId,
        reason: DisconnectReason,
    },
}

impl PlayerEvent {
    pub fn guild_id(&self) -> GuildId {
        match self {
            PlayerEvent::TrackStart { guild_id, .. }
            | PlayerEvent::TrackEnd { guild_id, .. }
            | PlayerEvent::QueueEnd { guild_id }
            | PlayerEvent::Disconnected { guild_id, .. } => *guild_id,
        }
    }
}

#[derive(Debug)]
pub(crate) enum Cmd {
    /// La file a changé : démarrer la lecture si rien ne joue.
    Wake,
    Skip,
    Stop,
    Pause(bool),
    Seek(Duration),
    /// Applique le volume courant (redémarre ffmpeg à la position actuelle).
    Volume,
    Reconnect(ConnectionInfo),
    Rejoin,
    Shutdown,
}

pub(crate) struct CallInner {
    pub guild_id: GuildId,
    pub channel_id: AtomicU64,
    pub queue: Mutex<VecDeque<Track>>,
    pub now: Mutex<Option<TrackInfo>>,
    pub position_ms: AtomicU64,
    pub paused: AtomicBool,
    pub volume_bits: AtomicU32,
    pub loop_mode: AtomicU8,
    pub latency_ms: AtomicU64,
    pub privacy_code: Mutex<Option<String>>,
    pub cmd: mpsc::UnboundedSender<Cmd>,
}

impl CallInner {
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    pub fn loop_mode(&self) -> LoopMode {
        match self.loop_mode.load(Ordering::Relaxed) {
            1 => LoopMode::Track,
            2 => LoopMode::Queue,
            _ => LoopMode::Off,
        }
    }

    pub fn lock_queue(&self) -> std::sync::MutexGuard<'_, VecDeque<Track>> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Connexion vocale d'un serveur + son lecteur. Clonable à volonté.
#[derive(Clone)]
pub struct Call {
    pub(crate) inner: Arc<CallInner>,
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Call")
            .field("guild_id", &self.inner.guild_id)
            .field("channel_id", &self.channel_id())
            .finish()
    }
}

impl Call {
    pub(crate) fn new(
        guild_id: GuildId,
        channel_id: ChannelId,
        volume: f32,
    ) -> (Self, mpsc::UnboundedReceiver<Cmd>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let inner = CallInner {
            guild_id,
            channel_id: AtomicU64::new(channel_id.0),
            queue: Mutex::new(VecDeque::new()),
            now: Mutex::new(None),
            position_ms: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            volume_bits: AtomicU32::new(volume.to_bits()),
            loop_mode: AtomicU8::new(0),
            latency_ms: AtomicU64::new(u64::MAX),
            privacy_code: Mutex::new(None),
            cmd: tx,
        };
        (
            Self {
                inner: Arc::new(inner),
            },
            rx,
        )
    }

    fn send(&self, c: Cmd) {
        let _ = self.inner.cmd.send(c);
    }

    pub fn guild_id(&self) -> GuildId {
        self.inner.guild_id
    }

    pub fn channel_id(&self) -> ChannelId {
        ChannelId(self.inner.channel_id.load(Ordering::Relaxed))
    }

    /// Ajoute une piste en fin de file. Renvoie sa position (1 = prochaine).
    pub fn enqueue(&self, track: Track) -> usize {
        let pos = {
            let mut q = self.inner.lock_queue();
            q.push_back(track);
            q.len()
        };
        self.send(Cmd::Wake);
        pos
    }

    pub fn enqueue_many(&self, tracks: impl IntoIterator<Item = Track>) -> usize {
        let len = {
            let mut q = self.inner.lock_queue();
            q.extend(tracks);
            q.len()
        };
        self.send(Cmd::Wake);
        len
    }

    /// Joue immédiatement (la piste en cours est passée).
    pub fn play_now(&self, track: Track) {
        self.inner.lock_queue().push_front(track);
        if self.now_playing().is_some() {
            self.send(Cmd::Skip);
        } else {
            self.send(Cmd::Wake);
        }
    }

    /// Ajoute en tête de file (prochaine piste).
    pub fn play_next(&self, track: Track) {
        self.inner.lock_queue().push_front(track);
        self.send(Cmd::Wake);
    }

    pub fn skip(&self) {
        self.send(Cmd::Skip);
    }

    /// Vide la file et arrête la lecture (le bot reste connecté).
    pub fn stop(&self) {
        self.inner.lock_queue().clear();
        self.send(Cmd::Stop);
    }

    pub fn pause(&self) {
        self.inner.paused.store(true, Ordering::Relaxed);
        self.send(Cmd::Pause(true));
    }

    pub fn resume(&self) {
        self.inner.paused.store(false, Ordering::Relaxed);
        self.send(Cmd::Pause(false));
    }

    pub fn is_paused(&self) -> bool {
        self.inner.paused.load(Ordering::Relaxed)
    }

    /// Volume de 0.0 à 2.0 (1.0 = original).
    pub fn set_volume(&self, volume: f32) {
        let v = if volume.is_finite() {
            volume.clamp(0.0, 2.0)
        } else {
            1.0
        };
        self.inner.volume_bits.store(v.to_bits(), Ordering::Relaxed);
        self.send(Cmd::Volume);
    }

    pub fn volume(&self) -> f32 {
        self.inner.volume()
    }

    pub fn seek(&self, position: Duration) {
        self.send(Cmd::Seek(position));
    }

    pub fn set_loop(&self, mode: LoopMode) {
        let v = match mode {
            LoopMode::Off => 0,
            LoopMode::Track => 1,
            LoopMode::Queue => 2,
        };
        self.inner.loop_mode.store(v, Ordering::Relaxed);
    }

    pub fn loop_mode(&self) -> LoopMode {
        self.inner.loop_mode()
    }

    pub fn shuffle(&self) {
        let mut q = self.inner.lock_queue();
        q.make_contiguous();
        fastrand::shuffle(q.as_mut_slices().0);
    }

    /// Retire la piste à l'index donné (0 = prochaine).
    pub fn remove(&self, index: usize) -> Option<Track> {
        self.inner.lock_queue().remove(index)
    }

    /// Déplace une piste dans la file.
    pub fn move_track(&self, from: usize, to: usize) -> bool {
        let mut q = self.inner.lock_queue();
        match q.remove(from) {
            Some(t) => {
                let to = to.min(q.len());
                q.insert(to, t);
                true
            }
            None => false,
        }
    }

    pub fn clear_queue(&self) {
        self.inner.lock_queue().clear();
    }

    /// Copie des métadonnées de la file (sans la piste en cours).
    pub fn queue(&self) -> Vec<TrackInfo> {
        self.inner
            .lock_queue()
            .iter()
            .map(|t| t.info.clone())
            .collect()
    }

    pub fn queue_len(&self) -> usize {
        self.inner.lock_queue().len()
    }

    /// Durée totale connue de la file.
    pub fn queue_duration(&self) -> Duration {
        self.inner
            .lock_queue()
            .iter()
            .filter_map(|t| t.info.duration)
            .sum()
    }

    /// Piste en cours.
    pub fn now_playing(&self) -> Option<TrackInfo> {
        self.inner
            .now
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Position dans la piste en cours.
    pub fn position(&self) -> Duration {
        Duration::from_millis(self.inner.position_ms.load(Ordering::Relaxed))
    }

    /// Latence du gateway vocal.
    pub fn latency(&self) -> Option<Duration> {
        match self.inner.latency_ms.load(Ordering::Relaxed) {
            u64::MAX => None,
            ms => Some(Duration::from_millis(ms)),
        }
    }

    /// Code de confidentialité DAVE (le même pour tous les participants du salon).
    pub fn privacy_code(&self) -> Option<String> {
        self.inner
            .privacy_code
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// Barre de progression texte : `▬▬▬🔘▬▬▬▬ 1:23 / 3:45`.
pub fn progress_bar(position: Duration, total: Option<Duration>, width: usize) -> String {
    let fmt = |d: Duration| {
        let s = d.as_secs();
        if s >= 3600 {
            format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
        } else {
            format!("{}:{:02}", s / 60, s % 60)
        }
    };
    match total {
        Some(t) if !t.is_zero() => {
            let ratio = (position.as_secs_f64() / t.as_secs_f64()).clamp(0.0, 1.0);
            let knob = ((width.saturating_sub(1)) as f64 * ratio).round() as usize;
            let bar: String = (0..width)
                .map(|i| if i == knob { '🔘' } else { '▬' })
                .collect();
            format!("{bar} {} / {}", fmt(position), fmt(t))
        }
        _ => format!("🔴 {} (direct)", fmt(position)),
    }
}

/// Formate une durée `m:ss` / `h:mm:ss`.
pub fn format_duration(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_ops() {
        let (call, mut rx) = Call::new(GuildId(1), ChannelId(2), 1.0);
        for i in 0..5 {
            call.enqueue(Track::url(format!("http://x/{i}"), format!("t{i}")));
        }
        assert_eq!(call.queue_len(), 5);
        assert!(call.move_track(4, 0));
        assert_eq!(call.queue()[0].title, "t4");
        assert_eq!(call.remove(0).unwrap().info.title, "t4");
        call.shuffle();
        assert_eq!(call.queue_len(), 4);
        call.set_volume(9.0);
        assert_eq!(call.volume(), 2.0);
        call.set_loop(LoopMode::Queue);
        assert_eq!(call.loop_mode(), LoopMode::Queue);
        call.stop();
        assert_eq!(call.queue_len(), 0);
        let mut n = 0;
        while rx.try_recv().is_ok() {
            n += 1;
        }
        assert!(n >= 6);
    }

    #[test]
    fn bars() {
        assert_eq!(format_duration(Duration::from_secs(3725)), "1:02:05");
        let b = progress_bar(Duration::from_secs(30), Some(Duration::from_secs(60)), 11);
        assert!(b.starts_with("▬▬▬▬▬🔘"), "{b}");
        assert!(progress_bar(Duration::from_secs(5), None, 10).contains("direct"));
    }
}
