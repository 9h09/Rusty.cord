//! Réponses d'interaction (`reply`, `deferReply`, `update`, `showModal`, `respond`).

use serde::ser::SerializeMap;
use serde::Serialize;

use super::command::CommandChoice;
use super::component::Modal;
use super::message::{CreateAttachment, CreateMessage};
use crate::model::message::MessageFlags;

/// Réponse initiale à une interaction (à envoyer sous 3 secondes).
#[derive(Clone, Debug)]
pub enum CreateInteractionResponse {
    /// `interaction.reply(...)`
    Message(CreateMessage),
    /// `interaction.deferReply({ ephemeral })` : « Le bot réfléchit… », 15 min pour répondre.
    Defer { ephemeral: bool },
    /// `interaction.deferUpdate()` (composants) : accuse réception sans rien changer.
    DeferUpdate,
    /// `interaction.update(...)` (composants) : modifie le message d'origine.
    UpdateMessage(CreateMessage),
    /// `interaction.respond(choices)` (autocomplete, max 25).
    Autocomplete(Vec<CommandChoice>),
    /// `interaction.showModal(modal)`.
    Modal(Modal),
    /// Réponse au PING (interactions par HTTP).
    Pong,
}

impl CreateInteractionResponse {
    pub(crate) fn files(&self) -> &[CreateAttachment] {
        match self {
            Self::Message(m) | Self::UpdateMessage(m) => &m.files,
            _ => &[],
        }
    }

    fn type_code(&self) -> u8 {
        match self {
            Self::Pong => 1,
            Self::Message(_) => 4,
            Self::Defer { .. } => 5,
            Self::DeferUpdate => 6,
            Self::UpdateMessage(_) => 7,
            Self::Autocomplete(_) => 8,
            Self::Modal(_) => 9,
        }
    }
}

impl Serialize for CreateInteractionResponse {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Choices<'a> {
            choices: &'a [CommandChoice],
        }
        #[derive(Serialize)]
        struct Flags {
            flags: u64,
        }

        let mut map = s.serialize_map(Some(2))?;
        map.serialize_entry("type", &self.type_code())?;
        match self {
            Self::Message(m) | Self::UpdateMessage(m) => map.serialize_entry("data", m)?,
            Self::Defer { ephemeral: true } => map.serialize_entry(
                "data",
                &Flags {
                    flags: MessageFlags::EPHEMERAL.bits(),
                },
            )?,
            Self::Autocomplete(c) => map.serialize_entry("data", &Choices { choices: c })?,
            Self::Modal(m) => map.serialize_entry("data", m)?,
            Self::Defer { ephemeral: false } | Self::DeferUpdate | Self::Pong => {}
        }
        map.end()
    }
}

impl From<CreateMessage> for CreateInteractionResponse {
    fn from(m: CreateMessage) -> Self {
        Self::Message(m)
    }
}

impl From<&str> for CreateInteractionResponse {
    fn from(s: &str) -> Self {
        Self::Message(CreateMessage::from(s))
    }
}

impl From<String> for CreateInteractionResponse {
    fn from(s: String) -> Self {
        Self::Message(CreateMessage::from(s))
    }
}

impl From<Modal> for CreateInteractionResponse {
    fn from(m: Modal) -> Self {
        Self::Modal(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shapes() {
        let r: CreateInteractionResponse =
            CreateMessage::new().content("hi").ephemeral(true).into();
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            r#"{"type":4,"data":{"content":"hi","flags":64}}"#
        );
        let d = CreateInteractionResponse::Defer { ephemeral: false };
        assert_eq!(serde_json::to_string(&d).unwrap(), r#"{"type":5}"#);
        let d = CreateInteractionResponse::Defer { ephemeral: true };
        assert_eq!(
            serde_json::to_string(&d).unwrap(),
            r#"{"type":5,"data":{"flags":64}}"#
        );
        let a = CreateInteractionResponse::Autocomplete(vec![CommandChoice::string("A", "a")]);
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            r#"{"type":8,"data":{"choices":[{"name":"A","value":"a"}]}}"#
        );
    }
}
