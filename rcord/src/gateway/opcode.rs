//! Opcodes et codes de fermeture du gateway.

pub const DISPATCH: u8 = 0;
pub const HEARTBEAT: u8 = 1;
pub const IDENTIFY: u8 = 2;
pub const PRESENCE_UPDATE: u8 = 3;
pub const VOICE_STATE_UPDATE: u8 = 4;
pub const RESUME: u8 = 6;
pub const RECONNECT: u8 = 7;
pub const REQUEST_GUILD_MEMBERS: u8 = 8;
pub const INVALID_SESSION: u8 = 9;
pub const HELLO: u8 = 10;
pub const HEARTBEAT_ACK: u8 = 11;

/// Ce qu'il faut faire après une fermeture avec ce code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseAction {
    /// Reprendre la session (RESUME).
    Resume,
    /// Nouvelle session (IDENTIFY).
    Reidentify,
    /// Erreur de configuration : ne pas reconnecter.
    Fatal(&'static str),
}

pub fn close_action(code: u16) -> CloseAction {
    match code {
        4004 => CloseAction::Fatal("authentification échouée : token invalide"),
        4010 => CloseAction::Fatal("shard invalide"),
        4011 => CloseAction::Fatal("sharding requis : trop de serveurs pour un seul shard"),
        4012 => CloseAction::Fatal("version d'API invalide"),
        4013 => CloseAction::Fatal("intents invalides"),
        4014 => CloseAction::Fatal(
            "intents non autorisés : activez les intents privilégiés dans le portail développeur",
        ),
        // Séquence invalide / session expirée / rate limit : nouvelle session.
        4007 | 4009 => CloseAction::Reidentify,
        // 1000/1001 invalident la session côté Discord.
        1000 | 1001 => CloseAction::Reidentify,
        _ => CloseAction::Resume,
    }
}
