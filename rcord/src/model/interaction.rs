use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::channel::Channel;
use super::guild::Role;
use super::id::{
    ApplicationId, AttachmentId, ChannelId, CommandId, GuildId, InteractionId, MessageId, RoleId,
    Snowflake, UserId,
};
use super::macros::int_enum;
use super::message::{Attachment, Message};
use super::permissions::Permissions;
use super::user::{Member, User};

int_enum! {
    pub enum InteractionType: u8 {
        Ping = 1,
        ApplicationCommand = 2,
        MessageComponent = 3,
        Autocomplete = 4,
        ModalSubmit = 5,
    }
}

int_enum! {
    /// Type de commande (`ApplicationCommandType`).
    pub enum CommandType: u8 {
        ChatInput = 1,
        User = 2,
        Message = 3,
        PrimaryEntryPoint = 4,
    }
}

int_enum! {
    /// Type d'option de commande (`ApplicationCommandOptionType`).
    pub enum CommandOptionType: u8 {
        SubCommand = 1,
        SubCommandGroup = 2,
        String = 3,
        Integer = 4,
        Boolean = 5,
        User = 6,
        Channel = 7,
        Role = 8,
        Mentionable = 9,
        Number = 10,
        Attachment = 11,
    }
}

int_enum! {
    pub enum ComponentType: u8 {
        ActionRow = 1,
        Button = 2,
        StringSelect = 3,
        TextInput = 4,
        UserSelect = 5,
        RoleSelect = 6,
        MentionableSelect = 7,
        ChannelSelect = 8,
        Section = 9,
        TextDisplay = 10,
        Thumbnail = 11,
        MediaGallery = 12,
        File = 13,
        Separator = 14,
        Container = 17,
        Label = 18,
        FileUpload = 19,
    }
}

/// Option reçue dans une commande slash.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommandDataOption {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: CommandOptionType,
    #[serde(default)]
    pub value: Option<serde_json::Value>,
    #[serde(default)]
    pub options: Vec<CommandDataOption>,
    #[serde(default)]
    pub focused: bool,
}

/// Objets résolus (utilisateurs, membres, rôles… référencés par les options).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ResolvedData {
    #[serde(default)]
    pub users: HashMap<UserId, User>,
    #[serde(default)]
    pub members: HashMap<UserId, Member>,
    #[serde(default)]
    pub roles: HashMap<RoleId, Role>,
    #[serde(default)]
    pub channels: HashMap<ChannelId, Channel>,
    #[serde(default)]
    pub messages: HashMap<MessageId, Message>,
    #[serde(default)]
    pub attachments: HashMap<AttachmentId, Attachment>,
}

/// Données d'interaction. Discord utilise un objet différent selon le type ;
/// ici tout est réuni dans une structure plate pour rester simple et robuste.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct InteractionData {
    // --- Commandes ---
    #[serde(default)]
    pub id: Option<CommandId>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, rename = "type")]
    pub command_type: Option<CommandType>,
    #[serde(default)]
    pub resolved: Option<ResolvedData>,
    #[serde(default)]
    pub options: Vec<CommandDataOption>,
    #[serde(default)]
    pub target_id: Option<Snowflake>,
    // --- Composants / modals ---
    #[serde(default)]
    pub custom_id: Option<String>,
    #[serde(default)]
    pub component_type: Option<ComponentType>,
    #[serde(default)]
    pub values: Vec<String>,
    /// Composants soumis d'un modal (bruts, pour supporter Label/FileUpload…).
    #[serde(default)]
    pub components: Vec<serde_json::Value>,
}

/// Interaction (`BaseInteraction` + sous-classes discord.js réunies).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Interaction {
    pub id: InteractionId,
    pub application_id: ApplicationId,
    #[serde(rename = "type")]
    pub kind: InteractionType,
    #[serde(default)]
    pub data: Option<InteractionData>,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    #[serde(default)]
    pub channel_id: Option<ChannelId>,
    #[serde(default)]
    pub channel: Option<Channel>,
    #[serde(default)]
    pub member: Option<Member>,
    #[serde(default)]
    pub user: Option<User>,
    pub token: String,
    #[serde(default)]
    pub version: u8,
    #[serde(default)]
    pub message: Option<Message>,
    #[serde(default)]
    pub app_permissions: Option<Permissions>,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub guild_locale: Option<String>,
    #[serde(default)]
    pub context: Option<u8>,
}

impl Interaction {
    /// Auteur de l'interaction, en serveur comme en DM.
    pub fn user(&self) -> Option<&User> {
        self.member
            .as_ref()
            .and_then(|m| m.user.as_ref())
            .or(self.user.as_ref())
    }

    pub fn is_command(&self) -> bool {
        self.kind == InteractionType::ApplicationCommand
    }

    pub fn is_chat_input_command(&self) -> bool {
        self.is_command()
            && self.data.as_ref().and_then(|d| d.command_type) == Some(CommandType::ChatInput)
    }

    pub fn is_context_menu_command(&self) -> bool {
        self.is_command()
            && matches!(
                self.data.as_ref().and_then(|d| d.command_type),
                Some(CommandType::User | CommandType::Message)
            )
    }

    pub fn is_autocomplete(&self) -> bool {
        self.kind == InteractionType::Autocomplete
    }

    pub fn is_message_component(&self) -> bool {
        self.kind == InteractionType::MessageComponent
    }

    pub fn is_button(&self) -> bool {
        self.is_message_component() && self.component_type() == Some(ComponentType::Button)
    }

    pub fn is_select_menu(&self) -> bool {
        self.is_message_component()
            && matches!(
                self.component_type(),
                Some(
                    ComponentType::StringSelect
                        | ComponentType::UserSelect
                        | ComponentType::RoleSelect
                        | ComponentType::MentionableSelect
                        | ComponentType::ChannelSelect
                )
            )
    }

    pub fn is_modal_submit(&self) -> bool {
        self.kind == InteractionType::ModalSubmit
    }

    pub fn in_guild(&self) -> bool {
        self.guild_id.is_some()
    }

    fn component_type(&self) -> Option<ComponentType> {
        self.data.as_ref().and_then(|d| d.component_type)
    }

    /// Nom de la commande (`commandName`).
    pub fn command_name(&self) -> Option<&str> {
        self.data.as_ref().and_then(|d| d.name.as_deref())
    }

    /// `customId` du bouton / menu / modal.
    pub fn custom_id(&self) -> Option<&str> {
        self.data.as_ref().and_then(|d| d.custom_id.as_deref())
    }

    /// Valeurs sélectionnées d'un menu.
    pub fn values(&self) -> &[String] {
        self.data
            .as_ref()
            .map(|d| d.values.as_slice())
            .unwrap_or(&[])
    }

    /// Accès aux options, façon `interaction.options` de discord.js.
    pub fn options(&self) -> CommandOptions<'_> {
        CommandOptions::new(self.data.as_ref())
    }

    /// Valeur d'un champ texte de modal (`fields.getTextInputValue`).
    pub fn modal_value(&self, custom_id: &str) -> Option<&str> {
        fn walk<'a>(v: &'a serde_json::Value, id: &str) -> Option<&'a str> {
            if v.get("custom_id").and_then(|c| c.as_str()) == Some(id) {
                if let Some(s) = v.get("value").and_then(|x| x.as_str()) {
                    return Some(s);
                }
            }
            if let Some(c) = v.get("component") {
                if let Some(r) = walk(c, id) {
                    return Some(r);
                }
            }
            v.get("components")?
                .as_array()?
                .iter()
                .find_map(|c| walk(c, id))
        }
        self.data
            .as_ref()?
            .components
            .iter()
            .find_map(|c| walk(c, custom_id))
    }
}

/// Lecture typée des options (`interaction.options.getString("nom")`…).
///
/// Les sous-commandes sont « aplaties » automatiquement : on lit directement les
/// options de la sous-commande active, comme discord.js.
#[derive(Clone, Copy)]
pub struct CommandOptions<'a> {
    data: Option<&'a InteractionData>,
    leaf: &'a [CommandDataOption],
    subcommand: Option<&'a str>,
    group: Option<&'a str>,
}

impl<'a> CommandOptions<'a> {
    fn new(data: Option<&'a InteractionData>) -> Self {
        let mut leaf: &[CommandDataOption] = data.map(|d| d.options.as_slice()).unwrap_or(&[]);
        let mut subcommand = None;
        let mut group = None;
        if let Some(first) = leaf.first() {
            if first.kind == CommandOptionType::SubCommandGroup {
                group = Some(first.name.as_str());
                leaf = &first.options;
            }
        }
        if let Some(first) = leaf.first() {
            if first.kind == CommandOptionType::SubCommand {
                subcommand = Some(first.name.as_str());
                leaf = &first.options;
            }
        }
        Self {
            data,
            leaf,
            subcommand,
            group,
        }
    }

    pub fn subcommand(&self) -> Option<&'a str> {
        self.subcommand
    }

    pub fn subcommand_group(&self) -> Option<&'a str> {
        self.group
    }

    pub fn get(&self, name: &str) -> Option<&'a CommandDataOption> {
        self.leaf.iter().find(|o| o.name == name)
    }

    pub fn all(&self) -> &'a [CommandDataOption] {
        self.leaf
    }

    /// Option en cours de saisie (autocomplete).
    pub fn focused(&self) -> Option<&'a CommandDataOption> {
        self.leaf.iter().find(|o| o.focused)
    }

    pub fn get_string(&self, name: &str) -> Option<&'a str> {
        self.get(name)?.value.as_ref()?.as_str()
    }

    pub fn get_integer(&self, name: &str) -> Option<i64> {
        self.get(name)?.value.as_ref()?.as_i64()
    }

    pub fn get_number(&self, name: &str) -> Option<f64> {
        self.get(name)?.value.as_ref()?.as_f64()
    }

    pub fn get_boolean(&self, name: &str) -> Option<bool> {
        self.get(name)?.value.as_ref()?.as_bool()
    }

    fn get_id(&self, name: &str) -> Option<u64> {
        self.get(name)?.value.as_ref()?.as_str()?.parse().ok()
    }

    fn resolved(&self) -> Option<&'a ResolvedData> {
        self.data?.resolved.as_ref()
    }

    pub fn get_user(&self, name: &str) -> Option<&'a User> {
        let id = UserId(self.get_id(name)?);
        self.resolved()?.users.get(&id)
    }

    pub fn get_member(&self, name: &str) -> Option<&'a Member> {
        let id = UserId(self.get_id(name)?);
        self.resolved()?.members.get(&id)
    }

    pub fn get_role(&self, name: &str) -> Option<&'a Role> {
        let id = RoleId(self.get_id(name)?);
        self.resolved()?.roles.get(&id)
    }

    pub fn get_channel(&self, name: &str) -> Option<&'a Channel> {
        let id = ChannelId(self.get_id(name)?);
        self.resolved()?.channels.get(&id)
    }

    pub fn get_attachment(&self, name: &str) -> Option<&'a Attachment> {
        let id = AttachmentId(self.get_id(name)?);
        self.resolved()?.attachments.get(&id)
    }

    /// ID brut d'une option user/role/channel/mentionable.
    pub fn get_snowflake(&self, name: &str) -> Option<Snowflake> {
        self.get_id(name).map(Snowflake)
    }
}

/// Commande enregistrée (réponse de l'API).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Command {
    pub id: CommandId,
    pub application_id: ApplicationId,
    #[serde(default)]
    pub guild_id: Option<GuildId>,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "type", default)]
    pub kind: Option<CommandType>,
    #[serde(default)]
    pub options: Vec<serde_json::Value>,
    #[serde(default)]
    pub default_member_permissions: Option<Permissions>,
    #[serde(default)]
    pub version: Option<Snowflake>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_flatten_subcommand() {
        let json = r#"{
            "id":"1","application_id":"2","type":2,"token":"t","version":1,
            "data":{"id":"3","name":"admin","type":1,
              "options":[{"name":"ban","type":1,"options":[
                {"name":"cible","type":6,"value":"10"},
                {"name":"raison","type":3,"value":"spam"},
                {"name":"jours","type":4,"value":7}
              ]}],
              "resolved":{"users":{"10":{"id":"10","username":"bob"}}}
            }
        }"#;
        let i: Interaction = serde_json::from_str(json).unwrap();
        assert!(i.is_chat_input_command());
        let o = i.options();
        assert_eq!(o.subcommand(), Some("ban"));
        assert_eq!(o.get_string("raison"), Some("spam"));
        assert_eq!(o.get_integer("jours"), Some(7));
        assert_eq!(o.get_user("cible").unwrap().username, "bob");
    }

    #[test]
    fn modal_values() {
        let json = r#"{
            "id":"1","application_id":"2","type":5,"token":"t",
            "data":{"custom_id":"m","components":[
                {"type":1,"components":[{"type":4,"custom_id":"a","value":"x"}]},
                {"type":18,"component":{"type":4,"custom_id":"b","value":"y"}}
            ]}
        }"#;
        let i: Interaction = serde_json::from_str(json).unwrap();
        assert_eq!(i.modal_value("a"), Some("x"));
        assert_eq!(i.modal_value("b"), Some("y"));
        assert_eq!(i.modal_value("c"), None);
    }

    #[test]
    fn unknown_enum_values_do_not_fail() {
        let t: InteractionType = serde_json::from_str("99").unwrap();
        assert_eq!(t, InteractionType::Unknown(99));
    }
}
