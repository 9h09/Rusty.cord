//! Gestion des rate limits REST, inspirée de `@discordjs/rest` :
//! - une file **séquentielle** par bucket (les requêtes d'une même route partent
//!   dans l'ordre, jamais en parallèle → zéro 429 « évitable ») ;
//! - lecture des en-têtes `X-RateLimit-*` pour attendre avant d'épuiser le bucket ;
//! - limite globale de 50 req/s et blocage global en cas de 429 global ;
//! - nettoyage périodique des buckets inutilisés pour garder la RAM stable.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::header::HeaderMap;
use tokio::sync::Mutex as AsyncMutex;

/// Requêtes globales max par seconde (limite Discord pour un bot).
const GLOBAL_PER_SECOND: u32 = 50;
/// Au-delà de ce nombre de buckets, on purge ceux qui ne servent plus.
const PRUNE_THRESHOLD: usize = 4096;

#[derive(Debug, Default)]
pub(crate) struct BucketState {
    pub remaining: Option<u32>,
    pub reset_at: Option<Instant>,
}

impl BucketState {
    /// Temps à attendre avant de pouvoir envoyer (bucket épuisé).
    pub fn wait_time(&self, now: Instant) -> Option<Duration> {
        match (self.remaining, self.reset_at) {
            (Some(0), Some(reset)) if reset > now => Some(reset - now),
            _ => None,
        }
    }

    pub fn update(&mut self, headers: &HeaderMap, now: Instant) {
        if let Some(rem) = header_parse::<u32>(headers, "x-ratelimit-remaining") {
            self.remaining = Some(rem);
        }
        if let Some(after) = header_parse::<f64>(headers, "x-ratelimit-reset-after") {
            self.reset_at = Some(now + Duration::from_secs_f64(after.max(0.0)));
        }
    }
}

pub(crate) fn header_parse<T: std::str::FromStr>(headers: &HeaderMap, name: &str) -> Option<T> {
    headers.get(name)?.to_str().ok()?.parse().ok()
}

pub(crate) struct Bucket {
    pub state: AsyncMutex<BucketState>,
    last_used: Mutex<Instant>,
}

struct GlobalWindow {
    start: Instant,
    count: u32,
}

pub(crate) struct RateLimiter {
    buckets: Mutex<HashMap<String, Arc<Bucket>>>,
    /// Blocage global suite à un 429 global.
    global_until: Mutex<Option<Instant>>,
    window: Mutex<GlobalWindow>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            buckets: Mutex::new(HashMap::new()),
            global_until: Mutex::new(None),
            window: Mutex::new(GlobalWindow {
                start: Instant::now(),
                count: 0,
            }),
        }
    }

    pub fn bucket(&self, key: &str) -> Arc<Bucket> {
        let now = Instant::now();
        let mut map = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(b) = map.get(key) {
            *b.last_used.lock().unwrap_or_else(|e| e.into_inner()) = now;
            return b.clone();
        }
        if map.len() >= PRUNE_THRESHOLD {
            // On garde les buckets en cours d'utilisation ou utilisés dans les 5 dernières minutes.
            map.retain(|_, b| {
                Arc::strong_count(b) > 1
                    || now.duration_since(*b.last_used.lock().unwrap_or_else(|e| e.into_inner()))
                        < Duration::from_secs(300)
            });
            map.shrink_to_fit();
        }
        let b = Arc::new(Bucket {
            state: AsyncMutex::new(BucketState::default()),
            last_used: Mutex::new(now),
        });
        map.insert(key.to_owned(), b.clone());
        b
    }

    /// Attend que la limite globale autorise une requête.
    pub async fn acquire_global(&self, exempt: bool) {
        loop {
            let now = Instant::now();
            let blocked = *self.global_until.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(until) = blocked {
                if until > now {
                    tokio::time::sleep(until - now).await;
                    continue;
                }
            }
            if exempt {
                return;
            }
            let wait = {
                let mut w = self.window.lock().unwrap_or_else(|e| e.into_inner());
                if now.duration_since(w.start) >= Duration::from_secs(1) {
                    w.start = now;
                    w.count = 0;
                }
                if w.count < GLOBAL_PER_SECOND {
                    w.count += 1;
                    None
                } else {
                    Some(Duration::from_secs(1).saturating_sub(now.duration_since(w.start)))
                }
            };
            match wait {
                None => return,
                Some(d) => tokio::time::sleep(d).await,
            }
        }
    }

    pub fn set_global_block(&self, d: Duration) {
        *self.global_until.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + d);
    }

    #[cfg(test)]
    pub fn bucket_count(&self) -> usize {
        self.buckets.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn state_from_headers() {
        let mut h = HeaderMap::new();
        h.insert("x-ratelimit-remaining", HeaderValue::from_static("0"));
        h.insert("x-ratelimit-reset-after", HeaderValue::from_static("1.5"));
        let now = Instant::now();
        let mut s = BucketState::default();
        s.update(&h, now);
        let w = s.wait_time(now).unwrap();
        assert!(w > Duration::from_millis(1400) && w <= Duration::from_millis(1500));
    }

    #[test]
    fn same_bucket_reused() {
        let r = RateLimiter::new();
        let a = r.bucket("GET /x");
        let b = r.bucket("GET /x");
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(r.bucket_count(), 1);
    }

    #[tokio::test]
    async fn global_window_limits() {
        let r = RateLimiter::new();
        let start = Instant::now();
        for _ in 0..GLOBAL_PER_SECOND {
            r.acquire_global(false).await;
        }
        assert!(start.elapsed() < Duration::from_millis(200));
    }
}
