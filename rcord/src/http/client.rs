//! Client REST (`REST` + méthodes des managers discord.js).

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use reqwest::{multipart, Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::Serialize;
use tracing::{debug, warn};

use super::ratelimit::{header_parse, RateLimiter};
use super::routes::{bucket_key, encode_component};
use crate::builder::command::CreateCommand;
use crate::builder::interaction::CreateInteractionResponse;
use crate::builder::message::{AttachmentMeta, CreateAttachment, CreateMessage, EditMessage};
use crate::error::{DiscordApiError, Error, Result};
use crate::model::*;

pub const API_BASE: &str = "https://discord.com/api/v10";
const MAX_RETRIES: u32 = 3;

/// Corps d'une requête.
enum Body<'a> {
    None,
    Json(bytes::Bytes),
    /// JSON + fichiers (multipart/form-data).
    Multipart(bytes::Bytes, &'a [CreateAttachment]),
}

/// Requête REST générique.
pub struct Request<'a> {
    method: Method,
    path: String,
    body: Body<'a>,
    reason: Option<&'a str>,
    auth: bool,
}

impl<'a> Request<'a> {
    pub fn new(method: Method, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            body: Body::None,
            reason: None,
            auth: true,
        }
    }

    pub fn json<T: Serialize + ?Sized>(mut self, body: &T) -> Result<Self> {
        self.body = Body::Json(serde_json::to_vec(body)?.into());
        Ok(self)
    }

    fn with_files<T: Serialize + ?Sized>(
        mut self,
        body: &T,
        files: &'a [CreateAttachment],
    ) -> Result<Self> {
        if files.is_empty() {
            return self.json(body);
        }
        // On injecte la liste `attachments` attendue par Discord pour lier files[n].
        let mut v = serde_json::to_value(body)?;
        let metas: Vec<AttachmentMeta<'_>> = files
            .iter()
            .enumerate()
            .map(|(id, f)| AttachmentMeta {
                id,
                filename: &f.filename,
                description: f.description.as_deref(),
            })
            .collect();
        if let serde_json::Value::Object(map) = &mut v {
            map.insert("attachments".into(), serde_json::to_value(metas)?);
        }
        self.body = Body::Multipart(serde_json::to_vec(&v)?.into(), files);
        Ok(self)
    }

    /// Raison affichée dans les logs d'audit (`reason` dans discord.js).
    pub fn reason(mut self, r: Option<&'a str>) -> Self {
        self.reason = r;
        self
    }

    pub fn no_auth(mut self) -> Self {
        self.auth = false;
        self
    }
}

/// Client REST, partagé (`Arc`) entre tous les shards et handlers.
pub struct Http {
    client: reqwest::Client,
    api_base: String,
    token: HeaderValue,
    ratelimiter: RateLimiter,
    application_id: OnceLock<ApplicationId>,
}

impl std::fmt::Debug for Http {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Http")
            .field("application_id", &self.application_id.get())
            .finish_non_exhaustive()
    }
}

impl Http {
    pub fn new(token: impl AsRef<str>) -> Result<Arc<Self>> {
        Self::with_base_url(token, API_BASE)
    }

    /// Client pointant vers une autre URL d'API (proxy REST type nirn-proxy, tests…).
    pub fn with_base_url(token: impl AsRef<str>, api_base: impl Into<String>) -> Result<Arc<Self>> {
        let token = token.as_ref().trim();
        let token = token.strip_prefix("Bot ").unwrap_or(token);
        if token.is_empty() {
            return Err(Error::InvalidToken);
        }
        let mut auth =
            HeaderValue::from_str(&format!("Bot {token}")).map_err(|_| Error::InvalidToken)?;
        auth.set_sensitive(true);

        let mut headers = HeaderMap::new();
        headers.insert(
            USER_AGENT,
            HeaderValue::from_static(concat!(
                "DiscordBot (https://github.com/rcord, ",
                env!("CARGO_PKG_VERSION"),
                ")"
            )),
        );
        let client = reqwest::Client::builder()
            .default_headers(headers)
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(8)
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()?;

        Ok(Arc::new(Self {
            client,
            api_base: api_base.into().trim_end_matches('/').to_owned(),
            token: auth,
            ratelimiter: RateLimiter::new(),
            application_id: OnceLock::new(),
        }))
    }

    /// Fixe l'ID d'application (fait automatiquement au READY).
    pub fn set_application_id(&self, id: ApplicationId) {
        let _ = self.application_id.set(id);
    }

    /// ID d'application ; récupéré via l'API si inconnu.
    pub async fn application_id(&self) -> Result<ApplicationId> {
        if let Some(id) = self.application_id.get() {
            return Ok(*id);
        }
        #[derive(serde::Deserialize)]
        struct App {
            id: ApplicationId,
        }
        let app: App = self
            .request(Request::new(Method::GET, "/applications/@me"))
            .await?;
        self.set_application_id(app.id);
        Ok(app.id)
    }

    // ------------------------------------------------------------------
    // Cœur : exécution avec rate limit et retries
    // ------------------------------------------------------------------

    /// Exécute une requête et désérialise la réponse.
    pub async fn request<T: DeserializeOwned>(&self, req: Request<'_>) -> Result<T> {
        let bytes = self.execute(req).await?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Exécute une requête dont la réponse est ignorée (204 No Content…).
    pub async fn request_empty(&self, req: Request<'_>) -> Result<()> {
        self.execute(req).await.map(|_| ())
    }

    async fn execute(&self, req: Request<'_>) -> Result<bytes::Bytes> {
        let key = bucket_key(req.method.as_str(), &req.path);
        let bucket = self.ratelimiter.bucket(&key);
        // Les callbacks d'interaction ne comptent pas dans la limite globale.
        let exempt = req.path.starts_with("/interactions/");

        // Verrou du bucket tenu pendant toute la requête : file séquentielle par route.
        let mut state = bucket.state.lock().await;
        let mut attempt = 0;
        loop {
            attempt += 1;
            if let Some(wait) = state.wait_time(Instant::now()) {
                debug!(bucket = %key, ?wait, "bucket épuisé, attente");
                tokio::time::sleep(wait).await;
            }
            self.ratelimiter.acquire_global(exempt).await;

            let response = match self.build(&req)?.send().await {
                Ok(r) => r,
                Err(e)
                    if attempt <= MAX_RETRIES
                        && (e.is_timeout() || e.is_connect() || e.is_request()) =>
                {
                    warn!(path = %req.path, attempt, error = %e, "erreur réseau, nouvel essai");
                    tokio::time::sleep(backoff(attempt)).await;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };

            let status = response.status();
            let headers = response.headers().clone();
            state.update(&headers, Instant::now());

            if status == StatusCode::TOO_MANY_REQUESTS {
                let body = response.bytes().await.unwrap_or_default();
                let retry_after = retry_after(&headers, &body);
                let global = headers.get("x-ratelimit-global").is_some()
                    || headers
                        .get("x-ratelimit-scope")
                        .and_then(|v| v.to_str().ok())
                        == Some("global");
                if global {
                    self.ratelimiter.set_global_block(retry_after);
                }
                warn!(path = %req.path, ?retry_after, global, "429 rate limited");
                if attempt <= MAX_RETRIES + 2 {
                    tokio::time::sleep(retry_after).await;
                    continue;
                }
                return Err(api_error(status, &body, &req));
            }

            if status.is_server_error() && attempt <= MAX_RETRIES {
                warn!(path = %req.path, %status, attempt, "erreur serveur Discord, nouvel essai");
                tokio::time::sleep(backoff(attempt)).await;
                continue;
            }

            let body = response.bytes().await?;
            if status.is_success() {
                return Ok(body);
            }
            return Err(api_error(status, &body, &req));
        }
    }

    fn build(&self, req: &Request<'_>) -> Result<reqwest::RequestBuilder> {
        let mut b = self
            .client
            .request(req.method.clone(), format!("{}{}", self.api_base, req.path));
        if req.auth {
            b = b.header(AUTHORIZATION, self.token.clone());
        }
        if let Some(r) = req.reason {
            b = b.header("X-Audit-Log-Reason", encode_component(r));
        }
        Ok(match &req.body {
            Body::None => b,
            Body::Json(bytes) => b
                .header(CONTENT_TYPE, "application/json")
                .body(bytes.clone()),
            Body::Multipart(json, files) => {
                let mut form = multipart::Form::new().part(
                    "payload_json",
                    multipart::Part::stream(reqwest::Body::from(json.clone()))
                        .mime_str("application/json")?,
                );
                for (i, f) in files.iter().enumerate() {
                    // `Bytes` → clone sans copie des données.
                    let part = multipart::Part::stream(reqwest::Body::from(f.data.clone()))
                        .file_name(f.filename.clone());
                    form = form.part(format!("files[{i}]"), part);
                }
                b.multipart(form)
            }
        })
    }

    // ------------------------------------------------------------------
    // Gateway / application
    // ------------------------------------------------------------------

    pub async fn get_gateway_bot(&self) -> Result<GatewayBot> {
        self.request(Request::new(Method::GET, "/gateway/bot"))
            .await
    }

    pub async fn get_current_user(&self) -> Result<User> {
        self.request(Request::new(Method::GET, "/users/@me")).await
    }

    // ------------------------------------------------------------------
    // Utilisateurs
    // ------------------------------------------------------------------

    pub async fn get_user(&self, id: UserId) -> Result<User> {
        self.request(Request::new(Method::GET, format!("/users/{id}")))
            .await
    }

    /// Ouvre (ou récupère) le salon DM avec un utilisateur.
    pub async fn create_dm(&self, user: UserId) -> Result<Channel> {
        #[derive(Serialize)]
        struct Body {
            recipient_id: UserId,
        }
        self.request(
            Request::new(Method::POST, "/users/@me/channels").json(&Body { recipient_id: user })?,
        )
        .await
    }

    // ------------------------------------------------------------------
    // Salons
    // ------------------------------------------------------------------

    pub async fn get_channel(&self, id: ChannelId) -> Result<Channel> {
        self.request(Request::new(Method::GET, format!("/channels/{id}")))
            .await
    }

    /// Modifie un salon (`channel.edit`). `body` : champs JSON Discord (name, topic…).
    pub async fn edit_channel(
        &self,
        id: ChannelId,
        body: &serde_json::Value,
        reason: Option<&str>,
    ) -> Result<Channel> {
        self.request(
            Request::new(Method::PATCH, format!("/channels/{id}"))
                .json(body)?
                .reason(reason),
        )
        .await
    }

    pub async fn delete_channel(&self, id: ChannelId, reason: Option<&str>) -> Result<Channel> {
        self.request(Request::new(Method::DELETE, format!("/channels/{id}")).reason(reason))
            .await
    }

    pub async fn create_guild_channel(
        &self,
        guild: GuildId,
        body: &serde_json::Value,
        reason: Option<&str>,
    ) -> Result<Channel> {
        self.request(
            Request::new(Method::POST, format!("/guilds/{guild}/channels"))
                .json(body)?
                .reason(reason),
        )
        .await
    }

    pub async fn trigger_typing(&self, channel: ChannelId) -> Result<()> {
        self.request_empty(Request::new(
            Method::POST,
            format!("/channels/{channel}/typing"),
        ))
        .await
    }

    /// Crée un fil à partir d'un message.
    pub async fn create_thread_from_message(
        &self,
        channel: ChannelId,
        message: MessageId,
        name: &str,
        auto_archive_minutes: Option<u32>,
    ) -> Result<Channel> {
        let body =
            serde_json::json!({ "name": name, "auto_archive_duration": auto_archive_minutes });
        self.request(
            Request::new(
                Method::POST,
                format!("/channels/{channel}/messages/{message}/threads"),
            )
            .json(&body)?,
        )
        .await
    }

    /// Crée un fil sans message de départ (11 = public, 12 = privé).
    pub async fn create_thread(
        &self,
        channel: ChannelId,
        name: &str,
        private: bool,
    ) -> Result<Channel> {
        let body = serde_json::json!({ "name": name, "type": if private { 12 } else { 11 } });
        self.request(
            Request::new(Method::POST, format!("/channels/{channel}/threads")).json(&body)?,
        )
        .await
    }

    // ------------------------------------------------------------------
    // Messages
    // ------------------------------------------------------------------

    pub async fn get_message(&self, channel: ChannelId, id: MessageId) -> Result<Message> {
        self.request(Request::new(
            Method::GET,
            format!("/channels/{channel}/messages/{id}"),
        ))
        .await
    }

    /// `channel.messages.fetch({ limit, before, after })` (limit ≤ 100).
    pub async fn get_messages(
        &self,
        channel: ChannelId,
        limit: u8,
        before: Option<MessageId>,
        after: Option<MessageId>,
    ) -> Result<Vec<Message>> {
        let mut path = format!("/channels/{channel}/messages?limit={}", limit.clamp(1, 100));
        if let Some(b) = before {
            path.push_str(&format!("&before={b}"));
        }
        if let Some(a) = after {
            path.push_str(&format!("&after={a}"));
        }
        self.request(Request::new(Method::GET, path)).await
    }

    /// `channel.send(...)`
    pub async fn send_message(&self, channel: ChannelId, msg: &CreateMessage) -> Result<Message> {
        msg.validate()?;
        self.request(
            Request::new(Method::POST, format!("/channels/{channel}/messages"))
                .with_files(msg, &msg.files)?,
        )
        .await
    }

    pub async fn edit_message(
        &self,
        channel: ChannelId,
        id: MessageId,
        edit: &EditMessage,
    ) -> Result<Message> {
        self.request(
            Request::new(Method::PATCH, format!("/channels/{channel}/messages/{id}"))
                .with_files(edit, &edit.files)?,
        )
        .await
    }

    pub async fn delete_message(
        &self,
        channel: ChannelId,
        id: MessageId,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_empty(
            Request::new(Method::DELETE, format!("/channels/{channel}/messages/{id}"))
                .reason(reason),
        )
        .await
    }

    /// `channel.bulkDelete(ids)` : 2 à 100 messages de moins de 14 jours.
    /// Gère automatiquement 1 message (route simple) et > 100 (découpage).
    pub async fn bulk_delete(
        &self,
        channel: ChannelId,
        ids: &[MessageId],
        reason: Option<&str>,
    ) -> Result<()> {
        #[derive(Serialize)]
        struct Body<'a> {
            messages: &'a [MessageId],
        }
        for chunk in ids.chunks(100) {
            match chunk {
                [single] => self.delete_message(channel, *single, reason).await?,
                many => {
                    self.request_empty(
                        Request::new(
                            Method::POST,
                            format!("/channels/{channel}/messages/bulk-delete"),
                        )
                        .json(&Body { messages: many })?
                        .reason(reason),
                    )
                    .await?
                }
            }
        }
        Ok(())
    }

    pub async fn pin_message(
        &self,
        channel: ChannelId,
        id: MessageId,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_empty(
            Request::new(Method::PUT, format!("/channels/{channel}/pins/{id}")).reason(reason),
        )
        .await
    }

    pub async fn unpin_message(
        &self,
        channel: ChannelId,
        id: MessageId,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_empty(
            Request::new(Method::DELETE, format!("/channels/{channel}/pins/{id}")).reason(reason),
        )
        .await
    }

    pub async fn crosspost_message(&self, channel: ChannelId, id: MessageId) -> Result<Message> {
        self.request(Request::new(
            Method::POST,
            format!("/channels/{channel}/messages/{id}/crosspost"),
        ))
        .await
    }

    // ------------------------------------------------------------------
    // Réactions
    // ------------------------------------------------------------------

    pub async fn create_reaction(
        &self,
        channel: ChannelId,
        msg: MessageId,
        emoji: &Emoji,
    ) -> Result<()> {
        let e = emoji.reaction_path();
        self.request_empty(Request::new(
            Method::PUT,
            format!("/channels/{channel}/messages/{msg}/reactions/{e}/@me"),
        ))
        .await
    }

    pub async fn delete_own_reaction(
        &self,
        channel: ChannelId,
        msg: MessageId,
        emoji: &Emoji,
    ) -> Result<()> {
        let e = emoji.reaction_path();
        self.request_empty(Request::new(
            Method::DELETE,
            format!("/channels/{channel}/messages/{msg}/reactions/{e}/@me"),
        ))
        .await
    }

    pub async fn delete_user_reaction(
        &self,
        channel: ChannelId,
        msg: MessageId,
        emoji: &Emoji,
        user: UserId,
    ) -> Result<()> {
        let e = emoji.reaction_path();
        self.request_empty(Request::new(
            Method::DELETE,
            format!("/channels/{channel}/messages/{msg}/reactions/{e}/{user}"),
        ))
        .await
    }

    pub async fn delete_all_reactions(&self, channel: ChannelId, msg: MessageId) -> Result<()> {
        self.request_empty(Request::new(
            Method::DELETE,
            format!("/channels/{channel}/messages/{msg}/reactions"),
        ))
        .await
    }

    // ------------------------------------------------------------------
    // Serveurs, membres, rôles
    // ------------------------------------------------------------------

    pub async fn get_guild(&self, id: GuildId, with_counts: bool) -> Result<Guild> {
        self.request(Request::new(
            Method::GET,
            format!("/guilds/{id}?with_counts={with_counts}"),
        ))
        .await
    }

    pub async fn get_guild_channels(&self, id: GuildId) -> Result<Vec<Channel>> {
        self.request(Request::new(Method::GET, format!("/guilds/{id}/channels")))
            .await
    }

    pub async fn get_member(&self, guild: GuildId, user: UserId) -> Result<Member> {
        self.request(Request::new(
            Method::GET,
            format!("/guilds/{guild}/members/{user}"),
        ))
        .await
    }

    /// Liste paginée des membres (`limit` ≤ 1000). Nécessite l'intent GUILD_MEMBERS.
    pub async fn list_members(
        &self,
        guild: GuildId,
        limit: u16,
        after: Option<UserId>,
    ) -> Result<Vec<Member>> {
        let after = after.map_or(0, |u| u.0);
        self.request(Request::new(
            Method::GET,
            format!(
                "/guilds/{guild}/members?limit={}&after={after}",
                limit.clamp(1, 1000)
            ),
        ))
        .await
    }

    /// Recherche de membres par début de pseudo.
    pub async fn search_members(
        &self,
        guild: GuildId,
        query: &str,
        limit: u16,
    ) -> Result<Vec<Member>> {
        self.request(Request::new(
            Method::GET,
            format!(
                "/guilds/{guild}/members/search?query={}&limit={}",
                encode_component(query),
                limit.clamp(1, 1000)
            ),
        ))
        .await
    }

    /// Modifie un membre (`member.edit`) : `nick`, `roles`, `mute`, `deaf`, `channel_id`,
    /// `communication_disabled_until`…
    pub async fn edit_member(
        &self,
        guild: GuildId,
        user: UserId,
        body: &serde_json::Value,
        reason: Option<&str>,
    ) -> Result<Member> {
        self.request(
            Request::new(Method::PATCH, format!("/guilds/{guild}/members/{user}"))
                .json(body)?
                .reason(reason),
        )
        .await
    }

    /// Exclusion temporaire (`member.timeout`). `None` retire le timeout. Max 28 jours.
    pub async fn timeout_member(
        &self,
        guild: GuildId,
        user: UserId,
        duration: Option<Duration>,
        reason: Option<&str>,
    ) -> Result<Member> {
        let until = duration.map(|d| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            crate::util::iso8601_from_unix_ms((now + d).as_millis() as u64)
        });
        self.edit_member(
            guild,
            user,
            &serde_json::json!({ "communication_disabled_until": until }),
            reason,
        )
        .await
    }

    pub async fn add_member_role(
        &self,
        guild: GuildId,
        user: UserId,
        role: RoleId,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_empty(
            Request::new(
                Method::PUT,
                format!("/guilds/{guild}/members/{user}/roles/{role}"),
            )
            .reason(reason),
        )
        .await
    }

    pub async fn remove_member_role(
        &self,
        guild: GuildId,
        user: UserId,
        role: RoleId,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_empty(
            Request::new(
                Method::DELETE,
                format!("/guilds/{guild}/members/{user}/roles/{role}"),
            )
            .reason(reason),
        )
        .await
    }

    pub async fn kick_member(
        &self,
        guild: GuildId,
        user: UserId,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_empty(
            Request::new(Method::DELETE, format!("/guilds/{guild}/members/{user}")).reason(reason),
        )
        .await
    }

    /// Bannit et supprime les messages des `delete_message_seconds` dernières secondes (max 7 jours).
    pub async fn ban_member(
        &self,
        guild: GuildId,
        user: UserId,
        delete_message_seconds: u32,
        reason: Option<&str>,
    ) -> Result<()> {
        let body =
            serde_json::json!({ "delete_message_seconds": delete_message_seconds.min(604_800) });
        self.request_empty(
            Request::new(Method::PUT, format!("/guilds/{guild}/bans/{user}"))
                .json(&body)?
                .reason(reason),
        )
        .await
    }

    pub async fn unban_member(
        &self,
        guild: GuildId,
        user: UserId,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_empty(
            Request::new(Method::DELETE, format!("/guilds/{guild}/bans/{user}")).reason(reason),
        )
        .await
    }

    pub async fn get_bans(
        &self,
        guild: GuildId,
        limit: u16,
        after: Option<UserId>,
    ) -> Result<Vec<Ban>> {
        let after = after.map_or(0, |u| u.0);
        self.request(Request::new(
            Method::GET,
            format!(
                "/guilds/{guild}/bans?limit={}&after={after}",
                limit.clamp(1, 1000)
            ),
        ))
        .await
    }

    pub async fn get_roles(&self, guild: GuildId) -> Result<Vec<Role>> {
        self.request(Request::new(Method::GET, format!("/guilds/{guild}/roles")))
            .await
    }

    /// `guild.roles.create({ name, color, permissions, hoist, mentionable })`.
    pub async fn create_role(
        &self,
        guild: GuildId,
        body: &serde_json::Value,
        reason: Option<&str>,
    ) -> Result<Role> {
        self.request(
            Request::new(Method::POST, format!("/guilds/{guild}/roles"))
                .json(body)?
                .reason(reason),
        )
        .await
    }

    pub async fn edit_role(
        &self,
        guild: GuildId,
        role: RoleId,
        body: &serde_json::Value,
        reason: Option<&str>,
    ) -> Result<Role> {
        self.request(
            Request::new(Method::PATCH, format!("/guilds/{guild}/roles/{role}"))
                .json(body)?
                .reason(reason),
        )
        .await
    }

    pub async fn delete_role(
        &self,
        guild: GuildId,
        role: RoleId,
        reason: Option<&str>,
    ) -> Result<()> {
        self.request_empty(
            Request::new(Method::DELETE, format!("/guilds/{guild}/roles/{role}")).reason(reason),
        )
        .await
    }

    pub async fn leave_guild(&self, guild: GuildId) -> Result<()> {
        self.request_empty(Request::new(
            Method::DELETE,
            format!("/users/@me/guilds/{guild}"),
        ))
        .await
    }

    // ------------------------------------------------------------------
    // Commandes d'application
    // ------------------------------------------------------------------

    pub async fn get_global_commands(&self) -> Result<Vec<Command>> {
        let app = self.application_id().await?;
        self.request(Request::new(
            Method::GET,
            format!("/applications/{app}/commands"),
        ))
        .await
    }

    /// Remplace **toutes** les commandes globales (`application.commands.set([...])`).
    /// C'est la méthode recommandée au démarrage : idempotente et un seul appel.
    pub async fn set_global_commands(&self, cmds: &[CreateCommand]) -> Result<Vec<Command>> {
        for c in cmds {
            c.validate()?;
        }
        let app = self.application_id().await?;
        self.request(Request::new(Method::PUT, format!("/applications/{app}/commands")).json(cmds)?)
            .await
    }

    pub async fn create_global_command(&self, cmd: &CreateCommand) -> Result<Command> {
        cmd.validate()?;
        let app = self.application_id().await?;
        self.request(Request::new(Method::POST, format!("/applications/{app}/commands")).json(cmd)?)
            .await
    }

    pub async fn delete_global_command(&self, id: CommandId) -> Result<()> {
        let app = self.application_id().await?;
        self.request_empty(Request::new(
            Method::DELETE,
            format!("/applications/{app}/commands/{id}"),
        ))
        .await
    }

    pub async fn get_guild_commands(&self, guild: GuildId) -> Result<Vec<Command>> {
        let app = self.application_id().await?;
        self.request(Request::new(
            Method::GET,
            format!("/applications/{app}/guilds/{guild}/commands"),
        ))
        .await
    }

    /// Remplace les commandes d'un serveur (mise à jour instantanée, idéal en dev).
    pub async fn set_guild_commands(
        &self,
        guild: GuildId,
        cmds: &[CreateCommand],
    ) -> Result<Vec<Command>> {
        for c in cmds {
            c.validate()?;
        }
        let app = self.application_id().await?;
        self.request(
            Request::new(
                Method::PUT,
                format!("/applications/{app}/guilds/{guild}/commands"),
            )
            .json(cmds)?,
        )
        .await
    }

    pub async fn delete_guild_command(&self, guild: GuildId, id: CommandId) -> Result<()> {
        let app = self.application_id().await?;
        self.request_empty(Request::new(
            Method::DELETE,
            format!("/applications/{app}/guilds/{guild}/commands/{id}"),
        ))
        .await
    }

    // ------------------------------------------------------------------
    // Interactions
    // ------------------------------------------------------------------

    pub async fn create_interaction_response(
        &self,
        id: InteractionId,
        token: &str,
        resp: &CreateInteractionResponse,
    ) -> Result<()> {
        if let CreateInteractionResponse::Message(m) | CreateInteractionResponse::UpdateMessage(m) =
            resp
        {
            m.validate()?;
        }
        self.request_empty(
            Request::new(Method::POST, format!("/interactions/{id}/{token}/callback"))
                .with_files(resp, resp.files())?
                .no_auth(),
        )
        .await
    }

    pub async fn get_original_response(&self, app: ApplicationId, token: &str) -> Result<Message> {
        self.request(
            Request::new(
                Method::GET,
                format!("/webhooks/{app}/{token}/messages/@original"),
            )
            .no_auth(),
        )
        .await
    }

    /// `interaction.editReply(...)`
    pub async fn edit_original_response(
        &self,
        app: ApplicationId,
        token: &str,
        edit: &EditMessage,
    ) -> Result<Message> {
        self.request(
            Request::new(
                Method::PATCH,
                format!("/webhooks/{app}/{token}/messages/@original"),
            )
            .with_files(edit, &edit.files)?
            .no_auth(),
        )
        .await
    }

    pub async fn delete_original_response(&self, app: ApplicationId, token: &str) -> Result<()> {
        self.request_empty(
            Request::new(
                Method::DELETE,
                format!("/webhooks/{app}/{token}/messages/@original"),
            )
            .no_auth(),
        )
        .await
    }

    /// `interaction.followUp(...)`
    pub async fn create_followup(
        &self,
        app: ApplicationId,
        token: &str,
        msg: &CreateMessage,
    ) -> Result<Message> {
        msg.validate()?;
        self.request(
            Request::new(Method::POST, format!("/webhooks/{app}/{token}"))
                .with_files(msg, &msg.files)?
                .no_auth(),
        )
        .await
    }

    pub async fn edit_followup(
        &self,
        app: ApplicationId,
        token: &str,
        id: MessageId,
        edit: &EditMessage,
    ) -> Result<Message> {
        self.request(
            Request::new(
                Method::PATCH,
                format!("/webhooks/{app}/{token}/messages/{id}"),
            )
            .with_files(edit, &edit.files)?
            .no_auth(),
        )
        .await
    }

    pub async fn delete_followup(
        &self,
        app: ApplicationId,
        token: &str,
        id: MessageId,
    ) -> Result<()> {
        self.request_empty(
            Request::new(
                Method::DELETE,
                format!("/webhooks/{app}/{token}/messages/{id}"),
            )
            .no_auth(),
        )
        .await
    }

    // ------------------------------------------------------------------
    // Webhooks
    // ------------------------------------------------------------------

    /// Exécute un webhook (`WebhookClient.send`) et renvoie le message créé.
    pub async fn execute_webhook(
        &self,
        id: WebhookId,
        token: &str,
        msg: &CreateMessage,
    ) -> Result<Message> {
        msg.validate()?;
        self.request(
            Request::new(Method::POST, format!("/webhooks/{id}/{token}?wait=true"))
                .with_files(msg, &msg.files)?
                .no_auth(),
        )
        .await
    }

    /// Exécute un webhook à partir de son URL complète.
    pub async fn execute_webhook_url(&self, url: &str, msg: &CreateMessage) -> Result<Message> {
        let (id, token) = parse_webhook_url(url)
            .ok_or_else(|| Error::Validation(format!("URL de webhook invalide : {url}")))?;
        self.execute_webhook(id, token, msg).await
    }
}

/// Extrait `(id, token)` d'une URL `https://discord.com/api/webhooks/<id>/<token>`.
pub fn parse_webhook_url(url: &str) -> Option<(WebhookId, &str)> {
    let rest = url.split("/webhooks/").nth(1)?;
    let mut it = rest.split('/');
    let id = it.next()?.parse().ok()?;
    let token = it.next()?.split('?').next()?;
    (!token.is_empty()).then_some((id, token))
}

fn backoff(attempt: u32) -> Duration {
    // 0.5 s, 1 s, 2 s… + jitter pour éviter les rafales synchronisées.
    Duration::from_millis(500 * 2u64.pow(attempt.saturating_sub(1).min(5)) + fastrand::u64(0..250))
}

fn retry_after(headers: &HeaderMap, body: &[u8]) -> Duration {
    #[derive(serde::Deserialize)]
    struct Rl {
        retry_after: f64,
    }
    let secs = serde_json::from_slice::<Rl>(body)
        .map(|r| r.retry_after)
        .ok()
        .or_else(|| header_parse::<f64>(headers, "retry-after"))
        .unwrap_or(1.0);
    Duration::from_secs_f64(secs.clamp(0.0, 3600.0)) + Duration::from_millis(50)
}

fn api_error(status: StatusCode, body: &[u8], req: &Request<'_>) -> Error {
    #[derive(serde::Deserialize)]
    struct ApiErr {
        #[serde(default)]
        code: Option<u64>,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        errors: Option<serde_json::Value>,
    }
    let parsed: Option<ApiErr> = serde_json::from_slice(body).ok();
    let (code, message, errors) = match parsed {
        Some(e) => (e.code, e.message.unwrap_or_default(), e.errors),
        None => (
            None,
            String::from_utf8_lossy(body).chars().take(300).collect(),
            None,
        ),
    };
    Error::Api(Box::new(DiscordApiError {
        status: status.as_u16(),
        code,
        message,
        errors,
        method: method_str(&req.method),
        path: redact(&req.path),
    }))
}

fn method_str(m: &Method) -> &'static str {
    match *m {
        Method::GET => "GET",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::PATCH => "PATCH",
        Method::DELETE => "DELETE",
        _ => "OTHER",
    }
}

/// Masque les tokens d'interaction/webhook dans les messages d'erreur (logs).
fn redact(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut prev = "";
    let mut prev_prev = "";
    for (i, seg) in path.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        if prev_prev == "webhooks" || prev_prev == "interactions" {
            out.push_str("***");
        } else {
            out.push_str(seg);
        }
        prev_prev = prev;
        prev = seg;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webhook_url() {
        let (id, tok) =
            parse_webhook_url("https://discord.com/api/webhooks/123/abc-DEF?wait=1").unwrap();
        assert_eq!(id.0, 123);
        assert_eq!(tok, "abc-DEF");
        assert!(parse_webhook_url("https://example.com").is_none());
    }

    #[test]
    fn redaction() {
        assert_eq!(
            redact("/webhooks/1/secret/messages/@original"),
            "/webhooks/1/***/messages/@original"
        );
        assert_eq!(
            redact("/interactions/1/secret/callback"),
            "/interactions/1/***/callback"
        );
    }

    #[test]
    fn multipart_attachments_injected() {
        let msg = CreateMessage::new()
            .content("x")
            .file(CreateAttachment::bytes(&b"abc"[..], "a.txt"));
        let req = Request::new(Method::POST, "/x")
            .with_files(&msg, &msg.files)
            .unwrap();
        match req.body {
            Body::Multipart(json, files) => {
                let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
                assert_eq!(v["attachments"][0]["filename"], "a.txt");
                assert_eq!(files.len(), 1);
            }
            _ => panic!("multipart attendu"),
        }
    }

    /// Mini serveur HTTP : renvoie les réponses prévues dans l'ordre et compte les requêtes.
    async fn mock(responses: Vec<&'static str>) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = count.clone();
        tokio::spawn(async move {
            for resp in responses {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let _ = sock.read(&mut buf).await;
                c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                sock.write_all(resp.as_bytes()).await.unwrap();
                let _ = sock.shutdown().await;
            }
        });
        (format!("http://{addr}"), count)
    }

    #[tokio::test]
    async fn retries_after_429_then_succeeds() {
        let (base, count) = mock(vec![
            "HTTP/1.1 429 Too Many Requests\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: 40\r\n\r\n{\"retry_after\":0.1,\"global\":false,\"m\":1}",
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nX-RateLimit-Remaining: 4\r\nX-RateLimit-Reset-After: 1\r\nConnection: close\r\nContent-Length: 30\r\n\r\n{\"id\":\"42\",\"username\":\"robot\"}",
        ])
        .await;
        let http = Http::with_base_url("tok", base).unwrap();
        let start = Instant::now();
        let user = http.get_user(UserId(42)).await.unwrap();
        assert_eq!(user.username, "robot");
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(
            start.elapsed() >= Duration::from_millis(100),
            "doit attendre retry_after"
        );
    }

    #[tokio::test]
    async fn api_error_is_parsed() {
        let (base, _) = mock(vec![
            "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: 46\r\n\r\n{\"code\":50013,\"message\":\"Missing Permissions\"}",
        ])
        .await;
        let http = Http::with_base_url("tok", base).unwrap();
        let err = http
            .kick_member(GuildId(1), UserId(2), Some("test"))
            .await
            .unwrap_err();
        assert_eq!(err.discord_code(), Some(50013));
        assert_eq!(err.status(), Some(403));
    }

    #[test]
    fn empty_token_rejected() {
        assert!(matches!(Http::new("  "), Err(Error::InvalidToken)));
    }
}
