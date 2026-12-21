<div align="center">

# Rusty.Cord

**A Discord library for Rust, with discord.js's API.**
Stable, lightweight, and shipped with a music module (DAVE-encrypted voice).

![Stars](https://img.shields.io/github/stars/9h09/Rusty.cord?style=for-the-badge&logo=github&label=Stars&cacheSeconds=3600&v=2)
![Rust](https://img.shields.io/badge/rust-1.85%2B-orange?style=for-the-badge&logo=rust)
![Discord API](https://img.shields.io/badge/Discord%20API-v10-5865F2?style=for-the-badge&logo=discord&logoColor=white)
![Voice](https://img.shields.io/badge/voice-gateway%20v8%20%2B%20DAVE-5865F2?style=for-the-badge)
![License](https://img.shields.io/badge/license-MIT-green?style=for-the-badge)

**🇬🇧 English** · 🇫🇷 [Français](README.fr.md)

</div>

---

```rust
use rcord::prelude::*;

struct Bot;

#[async_trait]
impl EventHandler for Bot {
    async fn message_create(&self, ctx: Context, msg: Message) {
        if msg.content == "!ping" {
            let _ = msg.reply(&ctx, "Pong! 🏓").await;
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

> 📚 **Full documentation:** [🔗• Documentation Link](https://docs-rustcord.vercel.app/en/)

## Table of contents

- [Why Rusty.cord?](#why-rustcord)
- [Installation](#installation)
- [Quick start](#quick-start)
- [Guide](#guide)
  - [Client, intents and events](#client-intents-and-events)
  - [Slash commands](#slash-commands)
  - [Buttons, menus, modals, autocomplete](#buttons-menus-modals-autocomplete)
  - [Collectors](#collectors)
  - [Embeds and messages](#embeds-and-messages)
  - [REST API](#rest-api)
  - [Cache](#cache)
  - [Sharding, presence, shared data](#sharding-presence-shared-data)
- [Music and voice](#music-and-voice)
- [discord.js mapping](#discordjs-mapping)
- [Architecture](#architecture)
- [Tests](#tests)
- [Limitations and roadmap](#limitations-and-roadmap)
- [Contributing](#contributing)
- [License](#license)

## Why Rusty.Cord?

discord.js is excellent, but a Node bot runs on a JavaScript runtime, with its garbage collector and memory footprint. Rusty.cord brings its API (names, logic, builders) to a native Rust binary.

**Stability**

- Automatic reconnection with **RESUME**: no lost events.
- "Zombie" connection detection: a heartbeat without a reply triggers a reconnection.
- Fatal close codes (invalid token, disallowed intents…) stop the bot cleanly with a clear message instead of looping.
- **REST rate limits** respected: one sequential queue per route, the global 50 req/s limit, and automatic retries on 429/5xx.
- IDENTIFY calls are spaced out according to `max_concurrency`.
- **Tolerant of new Discord features.** An unknown enum value becomes `Unknown(n)`, an unknown field is ignored, and an unreadable payload arrives as `Event::Unknown`. A shard never goes down.
- Every event runs in its own task: a slow or panicking handler never blocks the gateway.
- Clean shutdown on Ctrl+C / SIGTERM.

**Performance**

- IDs are `u64` (8 bytes, `Copy`), not strings.
- **Zero-copy** gateway parsing: data is read once, straight into its final type.
- **Opt-in cache**, with no messages cached by default (the biggest RAM consumer in discord.js).
- **zlib-stream** gateway compression.
- Music: **a single task per guild** for voice. No per-frame allocation outside DAVE, and a bounded queue keeping ffmpeg about 1 s ahead.

## Installation

Requirements: **Rust 1.85+** ([rustup.rs](https://rustup.rs)).

> The project is called **Rusty.cord**. In code, the crate keeps the short name **`rcord`** (`use rcord::prelude::*`).

```toml
[dependencies]
rcord = { git = "https://github.com/9h09/Rusty.cord" }
# with music:
# rcord = { git = "https://github.com/9h09/Rusty.cord", features = ["voice"] }
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

| Feature | Default | Purpose |
|---|---|---|
| `zlib` | ✅ | zlib-stream gateway compression |
| `voice` | ❌ | Voice, DAVE encryption, music player |

Music also needs **[ffmpeg](https://ffmpeg.org/download.html)** and **[yt-dlp](https://github.com/yt-dlp/yt-dlp#installation)** in your `PATH` (or their paths set in `VoiceConfig`).

```bash
# Debian / Ubuntu
sudo apt install ffmpeg && pipx install yt-dlp
# Fedora
sudo dnf install ffmpeg yt-dlp
# Windows
winget install Gyan.FFmpeg yt-dlp.yt-dlp
```

## Quick start

1. Create an application on the [Discord developer portal](https://discord.com/developers/applications) and grab the bot token.
2. If you need them, enable the privileged intents (Message Content, Server Members).
3. Invite the bot with the `bot` and `applications.commands` scopes.

```bash
git clone https://github.com/9h09/Rusty.cord && cd Rusty.cord
DISCORD_TOKEN=your_token DEV_GUILD_ID=your_server_id cargo run --release -p exemple-bot
```

`DEV_GUILD_ID` registers the commands on a single server, instantly. Without it they are global, and Discord can take a while to show them.

Detailed logs: `RUST_LOG=rcord=debug`.

## Guide

### Client, intents and events

Every discord.js `client.on(Events.X, …)` becomes a method of the `EventHandler` trait. All of them are optional.

```rust
#[async_trait]
impl EventHandler for Bot {
    async fn ready(&self, ctx: Context, ready: Ready) {
        println!("Logged in as {}", ready.user.tag());
    }
    async fn guild_member_add(&self, ctx: Context, member: Member) { /* … */ }
    async fn message_update(&self, ctx: Context, old: Option<Message>, new: MessageUpdate) { /* … */ }
    async fn interaction_create(&self, ctx: Context, i: Interaction) { /* … */ }
    // Receives EVERY event, including untyped ones:
    async fn raw(&self, ctx: &Context, event: &Event) { /* … */ }
}
```

`old` (previous message, member, channel…) comes from the cache. It is `None` when the resource is not cached, for example messages when their cache is off.

### Slash commands

```rust
let ban = CreateCommand::slash("ban", "Ban a member")
    .default_member_permissions(Permissions::BAN_MEMBERS)
    .option(CreateCommandOption::user("member", "Who?").required(true))
    .option(CreateCommandOption::string("reason", "Why?").max_length(400));

// On startup: replaces every command (idempotent, a single call).
ctx.http.set_global_commands(&[ban]).await?;
```

Builders check Discord's rules (names, lengths, required options order…) **before** sending.

```rust
async fn interaction_create(&self, ctx: Context, i: Interaction) {
    if i.command_name() == Some("ban") {
        let opts = i.options();                        // interaction.options
        let member = opts.get_user("member").unwrap(); // getUser
        let reason = opts.get_string("reason");        // getString
        let _ = i.reply_ephemeral(&ctx, format!("{} banned", member.tag())).await;
    }
}
```

`defer`, `edit_reply`, `follow_up`, `fetch_reply` and `delete_reply` work like in discord.js.

### Buttons, menus, modals, autocomplete

```rust
let row = ActionRow::buttons([
    Button::success("ok").label("Confirm"),
    Button::link("https://discord.com").label("Website"),
]);
i.reply(&ctx, CreateMessage::new().content("Pick one:").component(row)).await?;

let menu = SelectMenu::string("fruit", [SelectOption::new("Apple", "apple")]).placeholder("A fruit?");

let modal = Modal::new("feedback", "Your feedback")
    .input(TextInput::paragraph("text", "Message").max_length(1000));
i.show_modal(&ctx, modal).await?;
// on submit:
let text = i.modal_value("text");

// autocomplete
if i.is_autocomplete() {
    i.autocomplete(&ctx, vec![CommandChoice::string("Red", "red")]).await?;
}
```

For **Components V2** (container, section…), pass the JSON directly: `Component::Raw(serde_json::json!({...}))`.

### Collectors

```rust
// awaitMessageComponent
if let Some(click) = ctx.await_component(Duration::from_secs(30), move |c| c.user().map(|u| u.id) == Some(author)).await {
    click.update(&ctx, CreateMessage::new().content("Confirmed!")).await?;
}
// awaitMessages (max 1)
let answer = ctx.await_message(Duration::from_secs(60), |m| m.content.starts_with("yes")).await;
```

An interaction caught by a collector is **not** passed to `interaction_create`.

### Embeds and messages

```rust
let embed = EmbedBuilder::new()
    .title("Title")
    .description("Text")
    .color(0x5865F2)
    .field("Field", "Value", true)
    .thumbnail(user.avatar_url(256))
    .timestamp_now();

msg.reply(&ctx, embed).await?;                    // reply without ping
channel_id.send(&ctx, "Hello").await?;            // channel.send
user_id.dm(&ctx, "Private message").await?;       // user.send
channel_id.send(&ctx, CreateMessage::new()
    .file(CreateAttachment::path("image.png").await?)).await?;
```

### REST API

`ctx.http` exposes the API directly (`guild.members.ban`, `channel.bulkDelete`…). It accepts an **audit log reason**:

```rust
guild_id.ban(&ctx, user_id, Duration::from_secs(86_400), Some("spam")).await?;
guild_id.timeout(&ctx, user_id, Duration::from_secs(600), Some("calm down")).await?;
channel_id.bulk_delete_last(&ctx, 50).await?;
ctx.http.execute_webhook_url("https://discord.com/api/webhooks/…", &"Hi".into()).await?;
```

Discord errors are typed. For example, `e.discord_code() == Some(50013)` means missing permissions.

### Cache

```rust
Client::builder(token, intents)
    .cache(CacheConfig::none())                   // minimal RAM, everything through the API
    .cache(CacheConfig::default())                // guilds, channels, roles, members (default)
    .cache(CacheConfig::default().messages(100))  // + 100 messages per channel (old message in update/delete)
```

```rust
ctx.cache.guild(guild_id);
ctx.cache.member_guild_permissions(guild_id, user_id);
ctx.cache.stats(); // to monitor RAM
```

### Sharding, presence, shared data

```rust
Client::builder(token, intents)
    .shards(ShardSpec::Fixed { total: 8, range: 0..4 }) // multi-process (default: automatic)
    .presence(OnlineStatus::Dnd, Some(Activity::watching("the logs")))
    .data(MyConfig { db: pool })                        // ctx.data::<MyConfig>()
```

`ctx.set_presence(...)`, `ctx.ping()` and `ctx.shutdown()` work at any time.

## Music and voice

> Enable the `voice` feature and the `GUILD_VOICE_STATES` intent, and install ffmpeg and yt-dlp.

```rust
use rcord::voice::Track;

// /play
let user = i.user().unwrap().id;
let channel = ctx.voice().user_channel(guild_id, user).expect("join a voice channel");
let tracks = Track::resolve(ctx.voice().config(), "daft punk around the world").await?;
let call = ctx.voice().join(guild_id, channel).await?;
call.enqueue_many(tracks.into_iter().map(|t| t.requested_by(user)));
```

`Track::resolve` accepts a text search, a link (YouTube, SoundCloud, Bandcamp, and [every site supported by yt-dlp](https://github.com/yt-dlp/yt-dlp/blob/master/supportedsites.md)) or a playlist. `Track::file("music.mp3")` and `Track::url(url, title)` (web radio…) exist too.

**Controls** (`Call`, cloneable):

| Method | Effect |
|---|---|
| `enqueue`, `enqueue_many`, `play_next`, `play_now` | Add to the queue |
| `skip`, `stop`, `pause`, `resume` | Playback control |
| `set_volume(0.0..=2.0)`, `seek(Duration)` | Volume, position |
| `set_loop(LoopMode::{Off, Track, Queue})`, `shuffle` | Repeat, shuffle |
| `queue`, `remove`, `move_track`, `clear_queue` | Queue management |
| `now_playing`, `position`, `latency`, `privacy_code` | Info |
| `ctx.voice().leave(guild)` | Leave |

Player **events**, to announce tracks:

```rust
let mut events = ctx.voice().events();
tokio::spawn(async move {
    while let Ok(ev) = events.recv().await {
        match ev {
            PlayerEvent::TrackStart { guild_id, track } => { /* "Now playing: …" */ }
            PlayerEvent::QueueEnd { guild_id } => { /* … */ }
            PlayerEvent::Disconnected { guild_id, reason } => { /* Idle, Alone, Kicked… */ }
            _ => {}
        }
    }
});
```

**Configuration:**

```rust
Client::builder(token, intents).voice(VoiceConfig {
    bitrate_kbps: 128,
    idle_timeout: Some(Duration::from_secs(300)),  // leaves after 5 min without music
    alone_timeout: Some(Duration::from_secs(120)), // leaves if the channel has been empty for 2 min
    ffmpeg_path: "/usr/bin/ffmpeg".into(),
    ..Default::default()
})
```

**Under the hood:**

- **Voice gateway v8** with session resuming (`seq_ack`) and UDP.
- `aead_aes256_gcm_rtpsize` transport encryption (hardware-accelerated), with `aead_xchacha20_poly1305_rtpsize` as a fallback.
- **DAVE (end-to-end encryption)**: required by Discord since March 1, 2026. It is implemented with the [`davey`](https://github.com/Snazzah/davey) crate (MLS), and Rusty.cord handles the whole protocol: opcodes 21 to 31, transitions, recovery after an invalid commit.
- Disconnections are handled: bot moved, voice server migration, kick.
- Opus decoding and encoding is done by ffmpeg. There is no libopus to compile.
- Volume and seek restart ffmpeg at the current position, reusing the already resolved URL. It costs almost no CPU, with a very short gap.

> ⚖️ Playing YouTube content through yt-dlp may break YouTube's terms of service. You are responsible for the sources your bot plays.

## discord.js mapping

| discord.js | Rusty.cord |
|---|---|
| `new Client({ intents })` + `login()` | `Client::builder(token, intents).build()?.start().await` |
| `client.on(Events.X, fn)` | `EventHandler` trait methods |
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
├── client.rs        Client, ClientBuilder, Context, EventHandler, dispatch, collectors
├── gateway/         WebSocket shards, heartbeat, RESUME, zlib-stream, typed events
├── http/            REST client, per-bucket + global rate limits, routes
├── cache.rs         opt-in cache (DashMap), old values for *_update / *_delete
├── model/           API v10 models (u64 IDs, tolerant enums)
├── builder/         embeds, components, modals, commands, interaction responses
├── ext.rs           discord.js-style methods (reply, send, ban, …)
└── voice/           (`voice` feature)
    ├── mod.rs        VoiceManager: join/leave, voice channel tracking
    ├── connection.rs driver: voice gateway v8 + UDP + 20 ms clock (1 task per guild)
    ├── crypto.rs     RTP + AES-256-GCM / XChaCha20-Poly1305
    ├── dave.rs       DAVE end-to-end encryption (MLS)
    ├── source.rs     tracks, yt-dlp, ffmpeg
    ├── ogg.rs        Ogg Opus demuxer
    └── player.rs     Call: queue, controls, events
```

```
 Discord ──WS──▶ Shard ──(bounded queue)──▶ Dispatcher ──▶ cache ──▶ tokio::spawn(handler)
                                                └──▶ VoiceManager ──▶ voice driver ──UDP──▶ Discord
```

## Tests

```bash
cargo test --workspace --all-features
```

The suite has 54 unit tests (plus doctests). The most important ones:

- **Fake Discord gateway**: IDENTIFY, heartbeats, RECONNECT → RESUME, zombie connection, fatal code 4014.
- **Fake REST server**: retry on 429, typed API errors.
- **Full fake voice server** (WebSocket + UDP): handshake, IP discovery, decryption of every RTP packet, 20 ms pacing, sequence numbers, silence frames, player events.
- **End-to-end DAVE protocol**: a fake MLS "external sender" sits between two participants. The test runs through key packages, the proposal, commit/welcome and the transition, then checks that an Opus frame encrypted by the bot is decrypted by the other participant.
- ffmpeg → Ogg → 20 ms Opus frames pipeline (this test needs ffmpeg).

## Limitations and roadmap

- [ ] Audio receive (recording users)
- [ ] Typed models for Components V2 (raw JSON already works)
- [ ] Scheduled events, AutoMod, polls, stickers
- [ ] Node.js binding (napi-rs) to write bots in TypeScript
- [ ] Publishing on crates.io

## Contributing

Issues and pull requests are welcome. Before submitting:

```bash
cargo fmt --all && cargo clippy --workspace --all-targets --all-features && cargo test --workspace --all-features
```

## License

[MIT](LICENSE). DAVE relies on [`davey`](https://github.com/Snazzah/davey) (MIT, by Snazzah). Not affiliated with Discord Inc. or discord.js.
