<div align="center">

# rcord

**Bibliothèque Pour des Bots Discord en Rust.**
Stable, légère, et livrée avec un module musique (vocal chiffré DAVE).

![Rust](https://img.shields.io/badge/rust-1.85%2B-orange?logo=rust)
![Discord API](https://img.shields.io/badge/Discord%20API-v10-5865F2?logo=discord&logoColor=white)
![Voice](https://img.shields.io/badge/voice-gateway%20v8%20%2B%20DAVE-5865F2)
![License](https://img.shields.io/badge/license-MIT-green)

</div>

---

```rust
use rcord::prelude::*;

struct Bot;

#[async_trait]
impl EventHandler for Bot {
    async fn message_create(&self, ctx: Context, msg: Message) {
        if msg.content == "!ping" {
            let _ = msg.reply(&ctx, "Pong ! 🏓").await;
        }
    }
}

#[tokio::main]
async fn main() -> rcord::Result<()> {
    let intents = Intents::GUILDS | Intents::GUILD_MESSAGES | Intents::MESSAGE_CONTENT;
    Client::builder(std::env::var("DISCORD_TOKEN").unwrap(), intents)
        .event_handler(Bot)
        .build()?
        .start()
        .await
}
```

## Sommaire

- [Pourquoi rcord ?](#pourquoi-rcord-)
- [Installation](#installation)
- [Démarrage rapide](#démarrage-rapide)
- [Guide](#guide)
  - [Client, intents et événements](#client-intents-et-événements)
  - [Commandes slash](#commandes-slash)
  - [Boutons, menus, modals, autocomplétion](#boutons-menus-modals-autocomplétion)
  - [Collecteurs](#collecteurs)
  - [Embeds et messages](#embeds-et-messages)
  - [API REST](#api-rest)
  - [Cache](#cache)
  - [Sharding, présence, données partagées](#sharding-présence-données-partagées)
- [Musique et vocal](#musique-et-vocal)
- [Correspondance avec discord.js](#correspondance-avec-discordjs)
- [Architecture](#architecture)
- [Bot d'exemple](#bot-dexemple)
- [Tests](#tests)
- [Limitations et feuille de route](#limitations-et-feuille-de-route)
- [Contribuer](#contribuer)
- [Licence](#licence)

## Pourquoi rcord ?

discord.js est excellent, mais un bot Node tourne sur un runtime JavaScript, avec son ramasse-miettes et sa consommation mémoire. rcord reprend son API (noms, logique, builders) dans un binaire Rust natif.

**Stabilité**

- Reconnexion automatique avec **RESUME** : aucun événement perdu.
- Détection des connexions « zombies » : un heartbeat sans réponse déclenche une reconnexion.
- Les codes de fermeture fatals (token invalide, intents refusés…) arrêtent proprement le bot avec un message clair, au lieu de boucler.
- **Rate limits REST** respectés : une file séquentielle par route, la limite globale de 50 req/s, et un nouvel essai automatique sur 429/5xx.
- Les IDENTIFY sont espacés selon `max_concurrency`.
- **Tolérance aux nouveautés de Discord.** Une valeur d'énumération inconnue devient `Unknown(n)`, un champ inconnu est ignoré, et un payload illisible arrive en `Event::Unknown`. Le shard ne tombe jamais.
- Chaque événement est traité dans sa propre tâche : un handler lent ou qui panique ne bloque pas le gateway.
- Arrêt propre sur Ctrl+C / SIGTERM.

**Performances**

- Les IDs sont des `u64` (8 octets, `Copy`), pas des chaînes.
- Parsing **zéro-copie** du gateway : les données ne sont lues qu'une fois, directement dans leur type final.
- **Cache opt-in**, et aucun message mis en cache par défaut (c'est le premier poste de RAM de discord.js).
- Compression **zlib-stream** du gateway.
- Musique : **une seule tâche par serveur** pour le vocal. Aucune allocation par trame hors DAVE, et une file bornée qui limite ffmpeg à environ 1 s d'avance.

## Installation

Prérequis : **Rust 1.85+** ([rustup.rs](https://rustup.rs)).

```toml
[dependencies]
rcord = { git = "https://github.com/TON-PSEUDO/rcord" }
# avec la musique :
# rcord = { git = "https://github.com/TON-PSEUDO/rcord", features = ["voice"] }
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

| Feature | Défaut | Rôle |
|---|---|---|
| `zlib` | ✅ | Compression zlib-stream du gateway |
| `voice` | ❌ | Vocal, chiffrement DAVE, lecteur de musique |

Pour la musique, il faut aussi **[ffmpeg](https://ffmpeg.org/download.html)** et **[yt-dlp](https://github.com/yt-dlp/yt-dlp#installation)** dans le `PATH` (ou leurs chemins dans `VoiceConfig`).

```bash
# Debian / Ubuntu
sudo apt install ffmpeg && pipx install yt-dlp
# Fedora
sudo dnf install ffmpeg yt-dlp
# Windows
winget install Gyan.FFmpeg yt-dlp.yt-dlp
```

## Démarrage rapide

1. Crée une application sur le [portail développeur Discord](https://discord.com/developers/applications) et récupère le token du bot.
2. Si tu en as besoin, active les intents privilégiés (Message Content, Server Members).
3. Invite le bot avec les scopes `bot` et `applications.commands`.

```bash
git clone https://github.com/TON-PSEUDO/rcord && cd rcord
DISCORD_TOKEN=ton_token DEV_GUILD_ID=id_de_ton_serveur cargo run --release -p exemple-bot
```

`DEV_GUILD_ID` enregistre les commandes sur un seul serveur, de façon instantanée. Sans lui, elles sont globales et Discord peut mettre un moment à les afficher.

Logs détaillés : `RUST_LOG=rcord=debug`.

## Guide

### Client, intents et événements

Chaque `client.on(Events.X, …)` de discord.js devient une méthode du trait `EventHandler`. Toutes sont optionnelles.

```rust
#[async_trait]
impl EventHandler for Bot {
    async fn ready(&self, ctx: Context, ready: Ready) {
        println!("Connecté en tant que {}", ready.user.tag());
    }
    async fn guild_member_add(&self, ctx: Context, member: Member) { /* … */ }
    async fn message_update(&self, ctx: Context, old: Option<Message>, new: MessageUpdate) { /* … */ }
    async fn interaction_create(&self, ctx: Context, i: Interaction) { /* … */ }
    // Reçoit TOUS les événements, y compris ceux qui ne sont pas typés :
    async fn raw(&self, ctx: &Context, event: &Event) { /* … */ }
}
```

`old` (ancien message, membre, salon…) vient du cache. Il vaut `None` si la ressource n'y est pas, par exemple les messages quand leur cache est désactivé.

### Commandes slash

```rust
let ban = CreateCommand::slash("ban", "Bannir un membre")
    .default_member_permissions(Permissions::BAN_MEMBERS)
    .option(CreateCommandOption::user("membre", "Qui ?").required(true))
    .option(CreateCommandOption::string("raison", "Pourquoi ?").max_length(400));

// Au démarrage : remplace toutes les commandes (idempotent, un seul appel).
ctx.http.set_global_commands(&[ban]).await?;
```

Les builders vérifient les règles de Discord (noms, longueurs, ordre des options requises…) **avant** l'envoi.

```rust
async fn interaction_create(&self, ctx: Context, i: Interaction) {
    if i.command_name() == Some("ban") {
        let opts = i.options();                       // interaction.options
        let membre = opts.get_user("membre").unwrap(); // getUser
        let raison = opts.get_string("raison");        // getString
        let _ = i.reply_ephemeral(&ctx, format!("{} banni", membre.tag())).await;
    }
}
```

`defer`, `edit_reply`, `follow_up`, `fetch_reply` et `delete_reply` fonctionnent comme dans discord.js.

### Boutons, menus, modals, autocomplétion

```rust
let row = ActionRow::buttons([
    Button::success("ok").label("Valider"),
    Button::link("https://discord.com").label("Site"),
]);
i.reply(&ctx, CreateMessage::new().content("Choisis :").component(row)).await?;

let menu = SelectMenu::string("fruit", [SelectOption::new("Pomme", "pomme")]).placeholder("Un fruit ?");

let modal = Modal::new("avis", "Ton avis")
    .input(TextInput::paragraph("texte", "Message").max_length(1000));
i.show_modal(&ctx, modal).await?;
// à la soumission :
let texte = i.modal_value("texte");

// autocomplétion
if i.is_autocomplete() {
    i.autocomplete(&ctx, vec![CommandChoice::string("Rouge", "rouge")]).await?;
}
```

Pour les **Components V2** (container, section…), passe le JSON directement : `Component::Raw(serde_json::json!({...}))`.

### Collecteurs

```rust
// awaitMessageComponent
if let Some(clic) = ctx.await_component(Duration::from_secs(30), move |c| c.user().map(|u| u.id) == Some(auteur)).await {
    clic.update(&ctx, CreateMessage::new().content("Confirmé !")).await?;
}
// awaitMessages (max 1)
let reponse = ctx.await_message(Duration::from_secs(60), |m| m.content.starts_with("oui")).await;
```

Une interaction captée par un collecteur n'est **pas** transmise à `interaction_create`.

### Embeds et messages

```rust
let embed = EmbedBuilder::new()
    .title("Titre")
    .description("Texte")
    .color(0x5865F2)
    .field("Champ", "Valeur", true)
    .thumbnail(user.avatar_url(256))
    .timestamp_now();

msg.reply(&ctx, embed).await?;                    // réponse sans ping
channel_id.send(&ctx, "Bonjour").await?;          // channel.send
user_id.dm(&ctx, "Message privé").await?;         // user.send
channel_id.send(&ctx, CreateMessage::new()
    .file(CreateAttachment::path("image.png").await?)).await?;
```

### API REST

`ctx.http` expose l'API directement (`guild.members.ban`, `channel.bulkDelete`…). Elle accepte une **raison d'audit log** :

```rust
guild_id.ban(&ctx, user_id, Duration::from_secs(86_400), Some("spam")).await?;
guild_id.timeout(&ctx, user_id, Duration::from_secs(600), Some("calme-toi")).await?;
channel_id.bulk_delete_last(&ctx, 50).await?;
ctx.http.execute_webhook_url("https://discord.com/api/webhooks/…", &"Salut".into()).await?;
```

Les erreurs Discord sont typées. Par exemple, `e.discord_code() == Some(50013)` signale des permissions manquantes.

### Cache

```rust
Client::builder(token, intents)
    .cache(CacheConfig::none())                   // RAM minimale, tout via l'API
    .cache(CacheConfig::default())                // serveurs, salons, rôles, membres (défaut)
    .cache(CacheConfig::default().messages(100))  // + 100 messages/salon (old message dans update/delete)
```

```rust
ctx.cache.guild(guild_id);
ctx.cache.member_guild_permissions(guild_id, user_id);
ctx.cache.stats(); // pour surveiller la RAM
```

### Sharding, présence, données partagées

```rust
Client::builder(token, intents)
    .shards(ShardSpec::Fixed { total: 8, range: 0..4 }) // multi-processus (défaut : automatique)
    .presence(OnlineStatus::Dnd, Some(Activity::watching("les logs")))
    .data(MaConfig { db: pool })                        // ctx.data::<MaConfig>()
```

`ctx.set_presence(...)`, `ctx.ping()` et `ctx.shutdown()` fonctionnent à tout moment.

## Musique et vocal

> Active la feature `voice` et l'intent `GUILD_VOICE_STATES`, et installe ffmpeg et yt-dlp.

```rust
use rcord::voice::Track;

// /play
let user = i.user().unwrap().id;
let channel = ctx.voice().user_channel(guild_id, user).expect("rejoins un salon vocal");
let tracks = Track::resolve(ctx.voice().config(), "daft punk around the world").await?;
let call = ctx.voice().join(guild_id, channel).await?;
call.enqueue_many(tracks.into_iter().map(|t| t.requested_by(user)));
```

`Track::resolve` accepte une recherche texte, un lien (YouTube, SoundCloud, Bandcamp, et [tous les sites gérés par yt-dlp](https://github.com/yt-dlp/yt-dlp/blob/master/supportedsites.md)) ou une playlist. `Track::file("musique.mp3")` et `Track::url(url, titre)` (webradio…) existent aussi.

**Contrôles** (`Call`, clonable) :

| Méthode | Effet |
|---|---|
| `enqueue`, `enqueue_many`, `play_next`, `play_now` | Ajouter à la file |
| `skip`, `stop`, `pause`, `resume` | Contrôle de lecture |
| `set_volume(0.0..=2.0)`, `seek(Duration)` | Volume, position |
| `set_loop(LoopMode::{Off, Track, Queue})`, `shuffle` | Répétition, mélange |
| `queue`, `remove`, `move_track`, `clear_queue` | Gestion de la file |
| `now_playing`, `position`, `latency`, `privacy_code` | Infos |
| `ctx.voice().leave(guild)` | Quitter |

**Événements** du lecteur, pour annoncer les titres :

```rust
let mut events = ctx.voice().events();
tokio::spawn(async move {
    while let Ok(ev) = events.recv().await {
        match ev {
            PlayerEvent::TrackStart { guild_id, track } => { /* « En cours : … » */ }
            PlayerEvent::QueueEnd { guild_id } => { /* … */ }
            PlayerEvent::Disconnected { guild_id, reason } => { /* Idle, Alone, Kicked… */ }
            _ => {}
        }
    }
});
```

**Configuration :**

```rust
Client::builder(token, intents).voice(VoiceConfig {
    bitrate_kbps: 128,
    idle_timeout: Some(Duration::from_secs(300)),  // quitte après 5 min sans musique
    alone_timeout: Some(Duration::from_secs(120)), // quitte si le salon est vide depuis 2 min
    ffmpeg_path: "/usr/bin/ffmpeg".into(),
    ..Default::default()
})
```

**Fonctionnement interne :**

- **Gateway vocal v8** avec reprise de session (`seq_ack`) et UDP.
- Chiffrement transport `aead_aes256_gcm_rtpsize` (accéléré par le processeur), avec `aead_xchacha20_poly1305_rtpsize` en secours.
- **DAVE (chiffrement de bout en bout)** : obligatoire sur Discord depuis le 1er mars 2026. Il est implémenté avec la crate [`davey`](https://github.com/Snazzah/davey) (MLS), et rcord gère tout le protocole : opcodes 21 à 31, transitions, récupération après un commit invalide.
- Les déconnexions sont gérées : bot déplacé, migration de serveur vocal, expulsion.
- Le décodage et l'encodage Opus sont faits par ffmpeg. Il n'y a pas de libopus à compiler.
- Le volume et le seek relancent ffmpeg à la position courante, en réutilisant l'URL déjà résolue. C'est presque gratuit en CPU, avec une très courte coupure.

> ⚖️ Lire du contenu YouTube via yt-dlp peut enfreindre les conditions d'utilisation de YouTube. Tu es responsable des sources que ton bot diffuse.

## Correspondance avec discord.js

| discord.js | rcord |
|---|---|
| `new Client({ intents })` + `login()` | `Client::builder(token, intents).build()?.start().await` |
| `client.on(Events.X, fn)` | méthodes du trait `EventHandler` |
| `message.reply()` / `channel.send()` | `msg.reply(&ctx, …)` / `channel_id.send(&ctx, …)` |
| `user.send()` | `user_id.dm(&ctx, …)` |
| `interaction.reply / deferReply / editReply / followUp` | `reply`, `defer`, `edit_reply`, `follow_up` |
| `interaction.update / deferUpdate / showModal / respond` | `update`, `defer_update`, `show_modal`, `autocomplete` |
| `interaction.options.getString("x")` | `i.options().get_string("x")` |
| `fields.getTextInputValue("x")` | `i.modal_value("x")` |
| `EmbedBuilder`, `ButtonBuilder`, `ActionRowBuilder` | `EmbedBuilder`, `Button`, `ActionRow` |
| `StringSelectMenuBuilder`, `ModalBuilder`, `TextInputBuilder` | `SelectMenu::string`, `Modal`, `TextInput` |
| `SlashCommandBuilder`, `ContextMenuCommandBuilder` | `CreateCommand::slash`, `::user_context`, `::message_context` |
| `application.commands.set([...])` | `ctx.http.set_global_commands(&cmds)` |
| `awaitMessageComponent` / `awaitMessages` | `ctx.await_component` / `ctx.await_message` |
| `member.ban / kick / timeout` | `guild_id.ban / kick / timeout` |
| `PermissionFlagsBits`, `GatewayIntentBits` | `Permissions`, `Intents` |
| `client.ws.ping`, `client.user.setPresence` | `ctx.ping()`, `ctx.set_presence()` |
| `WebhookClient.send` | `http.execute_webhook_url` |
| `time(date, "R")`, `escapeMarkdown` | `timestamp(s, TimestampStyle::Relative)`, `escape_markdown` |
| `@discordjs/voice` `joinVoiceChannel` + `AudioPlayer` | `ctx.voice().join()` + `Call` |

## Architecture

```
rcord/src
├── client.rs        Client, ClientBuilder, Context, EventHandler, dispatch, collecteurs
├── gateway/         shards WebSocket, heartbeat, RESUME, zlib-stream, événements typés
├── http/            client REST, rate limits par bucket + global, routes
├── cache.rs         cache opt-in (DashMap), anciennes valeurs pour les *_update / *_delete
├── model/           modèles API v10 (IDs u64, enums tolérantes)
├── builder/         embeds, composants, modals, commandes, réponses d'interaction
├── ext.rs           méthodes façon discord.js (reply, send, ban, …)
└── voice/           (feature `voice`)
    ├── mod.rs        VoiceManager : join/leave, suivi des salons vocaux
    ├── connection.rs driver : gateway vocal v8 + UDP + horloge 20 ms (1 tâche/serveur)
    ├── crypto.rs     RTP + AES-256-GCM / XChaCha20-Poly1305
    ├── dave.rs       chiffrement de bout en bout DAVE (MLS)
    ├── source.rs     pistes, yt-dlp, ffmpeg
    ├── ogg.rs        démultiplexeur Ogg Opus
    └── player.rs     Call : file, contrôles, événements
```

```
 Discord ──WS──▶ Shard ──(file bornée)──▶ Dispatcher ──▶ cache ──▶ tokio::spawn(handler)
                                              └──▶ VoiceManager ──▶ driver vocal ──UDP──▶ Discord
```

## Bot d'exemple

`exemple-bot/` est un bot complet qui sert de démonstration :

- **Général :** `/ping`, `/userinfo`, `/ban` (avec confirmation par bouton et collecteur), `/couleur` (autocomplétion), `/menu`, `/suggestion` (modal), le menu contextuel « Avatar », `!ping`, `!stats` et un message de bienvenue.
- **Musique :** `/play` (avec autocomplétion de recherche), `/skip`, `/stop`, `/pause`, `/resume`, `/queue`, `/nowplaying`, `/volume`, `/seek`, `/loop`, `/shuffle`, `/remove` et `/leave`, plus l'annonce automatique des titres.

## Tests

```bash
cargo test --workspace --all-features
```

La suite compte 54 tests unitaires (plus les doctests). Les plus importants :

- **Faux gateway Discord** : IDENTIFY, heartbeats, RECONNECT → RESUME, connexion zombie, code fatal 4014.
- **Faux serveur REST** : nouvel essai sur 429, erreurs API typées.
- **Faux serveur vocal complet** (WebSocket + UDP) : handshake, découverte d'IP, déchiffrement de chaque paquet RTP, rythme de 20 ms, numéros de séquence, trames de silence, événements du lecteur.
- **Protocole DAVE de bout en bout** : un faux « external sender » MLS sert d'intermédiaire entre deux participants. Le test déroule les key packages, la proposition, le commit/welcome et la transition, puis vérifie qu'une trame Opus chiffrée par le bot est bien déchiffrée par l'autre participant.
- Pipeline ffmpeg → Ogg → trames Opus de 20 ms (ce test nécessite ffmpeg).

## Limitations et feuille de route

- [ ] Réception audio (enregistrement des utilisateurs)
- [ ] Modèles typés pour les Components V2 (le JSON brut est déjà possible)
- [ ] Événements planifiés, AutoMod, sondages, stickers
- [ ] Binding Node.js (napi-rs) pour écrire ses bots en TypeScript
- [ ] Publication sur crates.io

## Contribuer

Les issues et les pull requests sont les bienvenues. Avant d'envoyer :

```bash
cargo fmt --all && cargo clippy --workspace --all-targets --all-features && cargo test --workspace --all-features
```

## Licence

[MIT](LICENSE). DAVE repose sur [`davey`](https://github.com/Snazzah/davey) (MIT, par Snazzah). Projet non affilié à Discord Inc. ni à discord.js.
