//! Pistes audio : fichiers locaux, URL directes, et tout site supporté par yt-dlp.
//!
//! Le décodage et l'encodage Opus sont délégués à **ffmpeg** (un processus par
//! piste en cours). La résolution des liens (YouTube, SoundCloud, Bandcamp…)
//! passe par **yt-dlp**, au moment de la lecture : les URL de flux expirent.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use serde::Deserialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::mpsc;
use tracing::debug;

use super::ogg::OggReader;
use super::VoiceConfig;
use crate::model::id::UserId;

/// Métadonnées d'une piste, affichables dans un embed.
#[derive(Clone, Debug, Default)]
pub struct TrackInfo {
    pub title: String,
    /// Page de la piste (ou chemin du fichier).
    pub url: String,
    pub duration: Option<Duration>,
    pub thumbnail: Option<String>,
    pub author: Option<String>,
    pub requested_by: Option<UserId>,
}

#[derive(Clone, Debug)]
pub(crate) enum Source {
    File(PathBuf),
    /// URL lisible directement par ffmpeg (mp3, flux radio, …).
    Direct(String),
    /// À résoudre avec yt-dlp juste avant la lecture.
    YtDlp(String),
}

/// Une piste à jouer.
#[derive(Clone, Debug)]
pub struct Track {
    pub info: TrackInfo,
    pub(crate) source: Source,
}

impl Track {
    /// Fichier audio local (tout format lisible par ffmpeg).
    pub fn file(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            info: TrackInfo {
                title,
                url: path.display().to_string(),
                ..Default::default()
            },
            source: Source::File(path),
        }
    }

    /// URL directe d'un fichier ou d'un flux (webradio, mp3…).
    pub fn url(url: impl Into<String>, title: impl Into<String>) -> Self {
        let url = url.into();
        Self {
            info: TrackInfo {
                title: title.into(),
                url: url.clone(),
                ..Default::default()
            },
            source: Source::Direct(url),
        }
    }

    pub fn requested_by(mut self, user: UserId) -> Self {
        self.info.requested_by = Some(user);
        self
    }

    /// Lien ou recherche → pistes, via yt-dlp. Une playlist renvoie toutes ses pistes
    /// (jusqu'à `VoiceConfig::max_playlist`). Un texte libre lance une recherche YouTube.
    pub async fn resolve(config: &VoiceConfig, query: &str) -> Result<Vec<Track>, SourceError> {
        let query = query.trim();
        if query.is_empty() {
            return Err(SourceError::NotFound);
        }
        let target = if is_url(query) {
            query.to_owned()
        } else {
            format!("ytsearch1:{query}")
        };
        let mut tracks = ytdlp_flat(config, &target, config.max_playlist).await?;
        if tracks.is_empty() {
            return Err(SourceError::NotFound);
        }
        // Une recherche ne renvoie qu'une piste.
        if !is_url(query) {
            tracks.truncate(1);
        }
        Ok(tracks)
    }

    /// Recherche YouTube (idéal pour l'autocomplétion de `/play`).
    pub async fn search(
        config: &VoiceConfig,
        query: &str,
        limit: u8,
    ) -> Result<Vec<Track>, SourceError> {
        let limit = limit.clamp(1, 25);
        ytdlp_flat(
            config,
            &format!("ytsearch{limit}:{}", query.trim()),
            limit as u32,
        )
        .await
    }
}

fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("aucun résultat")]
    NotFound,
    #[error("impossible de lancer {0} : {1} (est-il installé et dans le PATH ?)")]
    Spawn(&'static str, std::io::Error),
    #[error("yt-dlp : {0}")]
    YtDlp(String),
    #[error("ffmpeg : {0}")]
    Ffmpeg(String),
    #[error("délai dépassé")]
    Timeout,
}

#[derive(Deserialize)]
struct YtEntry {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    webpage_url: Option<String>,
    #[serde(default)]
    original_url: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(default)]
    thumbnails: Vec<YtThumb>,
    #[serde(default)]
    uploader: Option<String>,
    #[serde(default)]
    channel: Option<String>,
    #[serde(default, rename = "_type")]
    kind: Option<String>,
    #[serde(default)]
    entries: Vec<YtEntry>,
    #[serde(default)]
    http_headers: std::collections::HashMap<String, String>,
}

#[derive(Deserialize)]
struct YtThumb {
    url: String,
}

impl YtEntry {
    fn page_url(&self) -> Option<&str> {
        self.webpage_url
            .as_deref()
            .or(self.original_url.as_deref())
            .or(self.url.as_deref())
    }

    fn into_track(self) -> Option<Track> {
        let url = self.page_url()?.to_owned();
        let thumbnail = self
            .thumbnail
            .clone()
            .or_else(|| self.thumbnails.last().map(|t| t.url.clone()));
        Some(Track {
            info: TrackInfo {
                title: self.title.unwrap_or_else(|| url.clone()),
                url: url.clone(),
                duration: self
                    .duration
                    .filter(|d| *d > 0.0)
                    .map(Duration::from_secs_f64),
                thumbnail,
                author: self.uploader.or(self.channel),
                requested_by: None,
            },
            source: Source::YtDlp(url),
        })
    }
}

async fn run_ytdlp(config: &VoiceConfig, args: &[&str]) -> Result<Vec<u8>, SourceError> {
    let mut cmd = Command::new(&config.ytdlp_path);
    cmd.args(["--no-warnings", "--no-progress", "--ignore-config"])
        .args(args);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(45), cmd.output())
        .await
        .map_err(|_| SourceError::Timeout)?
        .map_err(|e| SourceError::Spawn("yt-dlp", e))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let line = err
            .lines()
            .rev()
            .find(|l| l.contains("ERROR"))
            .unwrap_or(err.trim());
        return Err(SourceError::YtDlp(line.chars().take(300).collect()));
    }
    Ok(out.stdout)
}

/// Métadonnées « à plat » (rapide : pas de résolution des flux).
async fn ytdlp_flat(
    config: &VoiceConfig,
    target: &str,
    max: u32,
) -> Result<Vec<Track>, SourceError> {
    let end = max.max(1).to_string();
    let out = run_ytdlp(
        config,
        &[
            "--flat-playlist",
            "-J",
            "--playlist-end",
            &end,
            "--",
            target,
        ],
    )
    .await?;
    parse_flat(&out)
}

fn parse_flat(json: &[u8]) -> Result<Vec<Track>, SourceError> {
    let root: YtEntry =
        serde_json::from_slice(json).map_err(|e| SourceError::YtDlp(e.to_string()))?;
    if root.kind.as_deref() == Some("playlist") || !root.entries.is_empty() {
        Ok(root
            .entries
            .into_iter()
            .filter_map(YtEntry::into_track)
            .collect())
    } else {
        Ok(root.into_track().into_iter().collect())
    }
}

/// Entrée ffmpeg finale : URL du flux + en-têtes HTTP éventuels.
#[derive(Clone)]
pub(crate) struct Input {
    location: String,
    headers: Option<String>,
    is_network: bool,
}

async fn resolve_input(config: &VoiceConfig, source: &Source) -> Result<Input, SourceError> {
    match source {
        Source::File(p) => Ok(Input {
            location: p.display().to_string(),
            headers: None,
            is_network: false,
        }),
        Source::Direct(u) => Ok(Input {
            location: u.clone(),
            headers: None,
            is_network: is_url(u),
        }),
        Source::YtDlp(page) => {
            let out = run_ytdlp(
                config,
                &["-f", "bestaudio/best", "--no-playlist", "-J", "--", page],
            )
            .await?;
            let e: YtEntry =
                serde_json::from_slice(&out).map_err(|e| SourceError::YtDlp(e.to_string()))?;
            let location = e.url.clone().ok_or(SourceError::NotFound)?;
            let headers = (!e.http_headers.is_empty()).then(|| {
                e.http_headers
                    .iter()
                    .map(|(k, v)| format!("{k}: {v}\r\n"))
                    .collect::<String>()
            });
            let is_network = is_url(&location);
            Ok(Input {
                location,
                headers,
                is_network,
            })
        }
    }
}

pub(crate) type ResolvedCache = Arc<tokio::sync::Mutex<Option<(std::time::Instant, Input)>>>;

/// Lance ffmpeg pour une piste et pousse les trames Opus (20 ms) dans `tx`.
/// La file bornée crée une backpressure : ffmpeg ne décode jamais plus d'environ 1 s d'avance,
/// ce qui garde la RAM et le CPU au minimum.
///
/// `cache` conserve l'URL résolue par yt-dlp : un seek ou un changement de volume
/// relance ffmpeg sans refaire la résolution (plusieurs secondes sur YouTube).
pub(crate) async fn produce(
    config: Arc<VoiceConfig>,
    source: Source,
    cache: ResolvedCache,
    start: Duration,
    volume: f32,
    tx: mpsc::Sender<Bytes>,
) -> Result<(), SourceError> {
    let input = {
        let mut c = cache.lock().await;
        match c.as_ref() {
            Some((at, input)) if at.elapsed() < Duration::from_secs(3600) => input.clone(),
            _ => {
                let input = resolve_input(&config, &source).await?;
                *c = Some((std::time::Instant::now(), input.clone()));
                input
            }
        }
    };

    let mut cmd = Command::new(&config.ffmpeg_path);
    cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    if input.is_network {
        cmd.args([
            "-reconnect",
            "1",
            "-reconnect_streamed",
            "1",
            "-reconnect_delay_max",
            "5",
        ]);
    }
    if let Some(h) = &input.headers {
        cmd.args(["-headers", h]);
    }
    if !start.is_zero() {
        cmd.args(["-ss", &format!("{:.3}", start.as_secs_f64())]);
    }
    cmd.args(["-i", &input.location, "-vn", "-map", "0:a:0"]);
    if (volume - 1.0).abs() > f32::EPSILON {
        cmd.args(["-af", &format!("volume={volume:.3}")]);
    }
    cmd.args([
        "-ac",
        "2",
        "-ar",
        "48000",
        "-c:a",
        "libopus",
        "-b:a",
        &format!("{}k", config.bitrate_kbps),
        "-vbr",
        "on",
        "-frame_duration",
        "20",
        "-application",
        "audio",
        "-f",
        "ogg",
        "-page_duration",
        "20000",
        "pipe:1",
    ]);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|e| SourceError::Spawn("ffmpeg", e))?;
    let stdout = child.stdout.take().expect("stdout pipé");
    let mut stderr = child.stderr.take().expect("stderr pipé");
    let stderr_task = tokio::spawn(async move {
        let mut s = String::new();
        let _ = (&mut stderr).take(4096).read_to_string(&mut s).await;
        s
    });

    let mut reader = OggReader::new(tokio::io::BufReader::with_capacity(32 * 1024, stdout));
    let mut frames = 0u64;
    loop {
        match reader.next_packet().await {
            Ok(Some(p)) => {
                frames += 1;
                if tx.send(Bytes::from(p)).await.is_err() {
                    // Le lecteur a abandonné la piste (skip, stop, seek…).
                    let _ = child.kill().await;
                    return Ok(());
                }
            }
            Ok(None) => break,
            Err(e) => {
                let _ = child.kill().await;
                return Err(SourceError::Ffmpeg(e.to_string()));
            }
        }
    }
    let status = child
        .wait()
        .await
        .map_err(|e| SourceError::Ffmpeg(e.to_string()))?;
    let err = stderr_task.await.unwrap_or_default();
    debug!(frames, ?status, "fin de piste ffmpeg");
    if frames == 0 {
        let msg = err.trim();
        return Err(SourceError::Ffmpeg(if msg.is_empty() {
            format!("aucun audio ({status})")
        } else {
            msg.to_owned()
        }));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_playlist_and_single() {
        let pl = br#"{"_type":"playlist","entries":[
            {"title":"A","url":"https://www.youtube.com/watch?v=a","duration":61.0,"thumbnails":[{"url":"t1"},{"url":"t2"}],"channel":"C"},
            {"title":"B","url":"https://www.youtube.com/watch?v=b"}]}"#;
        let t = parse_flat(pl).unwrap();
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].info.duration, Some(Duration::from_secs(61)));
        assert_eq!(t[0].info.thumbnail.as_deref(), Some("t2"));
        assert_eq!(t[0].info.author.as_deref(), Some("C"));
        let single = br#"{"title":"S","webpage_url":"https://x/y","duration":10}"#;
        assert_eq!(parse_flat(single).unwrap()[0].info.url, "https://x/y");
    }

    /// Nécessite ffmpeg : génère 1 s de sinus et vérifie qu'on obtient ~50 trames Opus.
    #[tokio::test]
    async fn ffmpeg_pipeline_produces_20ms_frames() {
        if std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_err()
        {
            eprintln!("ffmpeg absent, test ignoré");
            return;
        }
        let dir = std::env::temp_dir().join(format!("rcord-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("sine.wav");
        let ok = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
            ])
            .arg(&wav)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let (tx, mut rx) = mpsc::channel(8);
        let cfg = Arc::new(VoiceConfig::default());
        let prod = tokio::spawn(produce(
            cfg,
            Source::File(wav),
            Default::default(),
            Duration::ZERO,
            0.5,
            tx,
        ));
        let mut n = 0;
        while let Some(f) = rx.recv().await {
            assert!(!f.is_empty() && f.len() < 1500);
            n += 1;
        }
        prod.await.unwrap().unwrap();
        assert!((49..=52).contains(&n), "trames : {n}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn missing_file_reports_error() {
        if std::process::Command::new("ffmpeg")
            .arg("-version")
            .output()
            .is_err()
        {
            return;
        }
        let (tx, _rx) = mpsc::channel(8);
        let r = produce(
            Arc::new(VoiceConfig::default()),
            Source::File("/nexiste/pas.mp3".into()),
            Default::default(),
            Duration::ZERO,
            1.0,
            tx,
        )
        .await;
        assert!(matches!(r, Err(SourceError::Ffmpeg(_))), "{r:?}");
    }
}
