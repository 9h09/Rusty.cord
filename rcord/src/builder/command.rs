//! `SlashCommandBuilder`, `ContextMenuCommandBuilder` et options.

use std::collections::HashMap;

use serde::Serialize;

use crate::model::channel::ChannelType;
use crate::model::interaction::{CommandOptionType, CommandType};
use crate::model::permissions::Permissions;

/// Contexte d'installation de l'application.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntegrationType {
    GuildInstall = 0,
    UserInstall = 1,
}

impl Serialize for IntegrationType {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

/// Où la commande peut être utilisée.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InteractionContext {
    Guild = 0,
    BotDm = 1,
    PrivateChannel = 2,
}

impl Serialize for InteractionContext {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct CommandChoice {
    pub name: String,
    pub value: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_localizations: Option<HashMap<String, String>>,
}

impl CommandChoice {
    pub fn string(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: serde_json::Value::String(value.into()),
            name_localizations: None,
        }
    }
    pub fn int(name: impl Into<String>, value: i64) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            name_localizations: None,
        }
    }
    pub fn number(name: impl Into<String>, value: f64) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            name_localizations: None,
        }
    }
}

/// Option de commande slash.
#[derive(Clone, Debug, Serialize)]
pub struct CreateCommandOption {
    #[serde(rename = "type")]
    pub kind: CommandOptionType,
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<CommandChoice>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<CreateCommandOption>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub channel_types: Vec<ChannelType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_value: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_value: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_length: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u16>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub autocomplete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_localizations: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_localizations: Option<HashMap<String, String>>,
}

impl CreateCommandOption {
    pub fn new(
        kind: CommandOptionType,
        name: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            name: name.into(),
            description: description.into(),
            required: false,
            choices: Vec::new(),
            options: Vec::new(),
            channel_types: Vec::new(),
            min_value: None,
            max_value: None,
            min_length: None,
            max_length: None,
            autocomplete: false,
            name_localizations: None,
            description_localizations: None,
        }
    }

    pub fn string(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::String, name, d)
    }
    pub fn integer(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::Integer, name, d)
    }
    pub fn number(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::Number, name, d)
    }
    pub fn boolean(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::Boolean, name, d)
    }
    pub fn user(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::User, name, d)
    }
    pub fn channel(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::Channel, name, d)
    }
    pub fn role(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::Role, name, d)
    }
    pub fn mentionable(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::Mentionable, name, d)
    }
    pub fn attachment(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::Attachment, name, d)
    }
    pub fn subcommand(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::SubCommand, name, d)
    }
    pub fn subcommand_group(name: impl Into<String>, d: impl Into<String>) -> Self {
        Self::new(CommandOptionType::SubCommandGroup, name, d)
    }

    pub fn required(mut self, r: bool) -> Self {
        self.required = r;
        self
    }
    pub fn choice(mut self, c: CommandChoice) -> Self {
        self.choices.push(c);
        self
    }
    pub fn choices(mut self, c: impl IntoIterator<Item = CommandChoice>) -> Self {
        self.choices.extend(c);
        self
    }
    pub fn option(mut self, o: CreateCommandOption) -> Self {
        self.options.push(o);
        self
    }
    pub fn channel_types(mut self, t: impl IntoIterator<Item = ChannelType>) -> Self {
        self.channel_types = t.into_iter().collect();
        self
    }
    pub fn min_value(mut self, v: impl Into<serde_json::Value>) -> Self {
        self.min_value = Some(v.into());
        self
    }
    pub fn max_value(mut self, v: impl Into<serde_json::Value>) -> Self {
        self.max_value = Some(v.into());
        self
    }
    pub fn min_length(mut self, n: u16) -> Self {
        self.min_length = Some(n);
        self
    }
    pub fn max_length(mut self, n: u16) -> Self {
        self.max_length = Some(n);
        self
    }
    pub fn autocomplete(mut self, a: bool) -> Self {
        self.autocomplete = a;
        self
    }
    pub fn name_localized(mut self, locale: impl Into<String>, name: impl Into<String>) -> Self {
        self.name_localizations
            .get_or_insert_with(HashMap::new)
            .insert(locale.into(), name.into());
        self
    }
    pub fn description_localized(
        mut self,
        locale: impl Into<String>,
        d: impl Into<String>,
    ) -> Self {
        self.description_localizations
            .get_or_insert_with(HashMap::new)
            .insert(locale.into(), d.into());
        self
    }
}

/// Commande d'application (slash, menu contextuel utilisateur ou message).
#[derive(Clone, Debug, Serialize)]
pub struct CreateCommand {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: CommandType,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<CreateCommandOption>,
    /// `None` = tout le monde. `Some(Permissions::empty())` = admins uniquement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_member_permissions: Option<Permissions>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub nsfw: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub integration_types: Option<Vec<IntegrationType>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contexts: Option<Vec<InteractionContext>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name_localizations: Option<HashMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_localizations: Option<HashMap<String, String>>,
}

/// Alias discord.js.
pub type SlashCommandBuilder = CreateCommand;

impl CreateCommand {
    /// Commande slash (`/nom`).
    pub fn slash(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self::with_kind(CommandType::ChatInput, name, description.into())
    }

    /// Menu contextuel sur un utilisateur (clic droit → Applications).
    pub fn user_context(name: impl Into<String>) -> Self {
        Self::with_kind(CommandType::User, name, String::new())
    }

    /// Menu contextuel sur un message.
    pub fn message_context(name: impl Into<String>) -> Self {
        Self::with_kind(CommandType::Message, name, String::new())
    }

    fn with_kind(kind: CommandType, name: impl Into<String>, description: String) -> Self {
        Self {
            name: name.into(),
            kind,
            description,
            options: Vec::new(),
            default_member_permissions: None,
            nsfw: false,
            integration_types: None,
            contexts: None,
            name_localizations: None,
            description_localizations: None,
        }
    }

    pub fn option(mut self, o: CreateCommandOption) -> Self {
        self.options.push(o);
        self
    }

    pub fn default_member_permissions(mut self, p: Permissions) -> Self {
        self.default_member_permissions = Some(p);
        self
    }

    pub fn nsfw(mut self, n: bool) -> Self {
        self.nsfw = n;
        self
    }

    pub fn integration_types(mut self, t: impl IntoIterator<Item = IntegrationType>) -> Self {
        self.integration_types = Some(t.into_iter().collect());
        self
    }

    pub fn contexts(mut self, c: impl IntoIterator<Item = InteractionContext>) -> Self {
        self.contexts = Some(c.into_iter().collect());
        self
    }

    pub fn name_localized(mut self, locale: impl Into<String>, name: impl Into<String>) -> Self {
        self.name_localizations
            .get_or_insert_with(HashMap::new)
            .insert(locale.into(), name.into());
        self
    }

    pub fn description_localized(
        mut self,
        locale: impl Into<String>,
        d: impl Into<String>,
    ) -> Self {
        self.description_localizations
            .get_or_insert_with(HashMap::new)
            .insert(locale.into(), d.into());
        self
    }

    /// Vérifie les règles de nommage et de taille de Discord.
    pub fn validate(&self) -> crate::Result<()> {
        use crate::Error::Validation;
        fn valid_name(n: &str) -> bool {
            let len = n.chars().count();
            (1..=32).contains(&len)
                && n.chars()
                    .all(|c| c == '-' || c == '_' || c.is_alphanumeric())
                && !n.chars().any(char::is_uppercase)
        }
        fn check_opts(opts: &[CreateCommandOption], depth: u8) -> crate::Result<()> {
            if opts.len() > 25 {
                return Err(Validation("plus de 25 options".into()));
            }
            let mut seen_optional = false;
            for o in opts {
                if !valid_name(&o.name) {
                    return Err(Validation(format!("nom d'option invalide : {:?}", o.name)));
                }
                if o.description.is_empty() || o.description.chars().count() > 100 {
                    return Err(Validation(format!(
                        "description de l'option {:?} : 1 à 100 caractères",
                        o.name
                    )));
                }
                if o.required && seen_optional {
                    return Err(Validation(format!(
                        "l'option requise {:?} doit précéder les options facultatives",
                        o.name
                    )));
                }
                seen_optional |= !o.required;
                if o.choices.len() > 25 {
                    return Err(Validation("plus de 25 choix".into()));
                }
                if o.autocomplete && !o.choices.is_empty() {
                    return Err(Validation(
                        "autocomplete et choices sont incompatibles".into(),
                    ));
                }
                if !o.options.is_empty() {
                    if depth >= 2 {
                        return Err(Validation(
                            "imbrication de sous-commandes trop profonde".into(),
                        ));
                    }
                    check_opts(&o.options, depth + 1)?;
                }
            }
            Ok(())
        }
        if self.kind == CommandType::ChatInput {
            if !valid_name(&self.name) {
                return Err(Validation(format!(
                    "nom de commande invalide : {:?}",
                    self.name
                )));
            }
            let d = self.description.chars().count();
            if !(1..=100).contains(&d) {
                return Err(Validation(
                    "description de commande : 1 à 100 caractères".into(),
                ));
            }
        } else if self.name.is_empty() || self.name.chars().count() > 32 {
            return Err(Validation(
                "nom de menu contextuel : 1 à 32 caractères".into(),
            ));
        }
        check_opts(&self.options, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_json_and_validation() {
        let c = CreateCommand::slash("ban", "Bannir un membre")
            .default_member_permissions(Permissions::BAN_MEMBERS)
            .option(CreateCommandOption::user("cible", "Le membre").required(true))
            .option(CreateCommandOption::string("raison", "Pourquoi").max_length(512));
        c.validate().unwrap();
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v["type"], 1);
        assert_eq!(v["default_member_permissions"], "4");
        assert_eq!(v["options"][0]["type"], 6);
        assert_eq!(v["options"][0]["required"], true);
    }

    #[test]
    fn invalid() {
        assert!(CreateCommand::slash("Majuscule", "x").validate().is_err());
        assert!(CreateCommand::slash("ok", "x")
            .option(CreateCommandOption::string("a", "a"))
            .option(CreateCommandOption::string("b", "b").required(true))
            .validate()
            .is_err());
    }
}
