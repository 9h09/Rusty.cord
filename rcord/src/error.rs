use std::fmt;

/// Erreur renvoyée par l'API REST de Discord.
#[derive(Debug, Clone)]
pub struct DiscordApiError {
    pub status: u16,
    /// Code d'erreur JSON Discord (ex. 50013 = permissions manquantes).
    pub code: Option<u64>,
    pub message: String,
    /// Détails des erreurs de validation (`errors`), bruts.
    pub errors: Option<serde_json::Value>,
    pub method: &'static str,
    pub path: String,
}

impl fmt::Display for DiscordApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} -> HTTP {}", self.method, self.path, self.status)?;
        if let Some(c) = self.code {
            write!(f, " (code {c})")?;
        }
        write!(f, ": {}", self.message)?;
        if let Some(e) = &self.errors {
            write!(f, " | {e}")?;
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("erreur API Discord : {0}")]
    Api(Box<DiscordApiError>),

    #[error("erreur réseau HTTP : {0}")]
    Http(#[from] reqwest::Error),

    #[error("erreur WebSocket : {0}")]
    WebSocket(#[from] Box<tokio_tungstenite::tungstenite::Error>),

    #[error("erreur JSON : {0}")]
    Json(#[from] serde_json::Error),

    #[error("gateway fermé définitivement (code {code}) : {reason}")]
    GatewayClosed { code: u16, reason: &'static str },

    #[error("token invalide ou manquant")]
    InvalidToken,

    #[error("validation : {0}")]
    Validation(String),

    #[error("décompression zlib : {0}")]
    Decompress(String),

    #[error("le client a été arrêté")]
    Shutdown,

    #[error("E/S : {0}")]
    Io(#[from] std::io::Error),
}

impl From<tokio_tungstenite::tungstenite::Error> for Error {
    fn from(e: tokio_tungstenite::tungstenite::Error) -> Self {
        Error::WebSocket(Box::new(e))
    }
}

impl Error {
    /// Code d'erreur Discord, s'il s'agit d'une erreur API.
    pub fn discord_code(&self) -> Option<u64> {
        match self {
            Error::Api(e) => e.code,
            _ => None,
        }
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            Error::Api(e) => Some(e.status),
            _ => None,
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
