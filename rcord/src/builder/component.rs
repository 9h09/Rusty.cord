//! Composants : boutons, menus de sélection, champs texte, modals.
//! Équivalents de `ButtonBuilder`, `StringSelectMenuBuilder`, `ActionRowBuilder`,
//! `TextInputBuilder`, `ModalBuilder`.

use serde::Serialize;

use crate::model::channel::ChannelType;
use crate::model::guild::Emoji;
use crate::model::id::Snowflake;

/// Composant de premier niveau d'un message.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum Component {
    ActionRow(ActionRow),
    /// Échappatoire pour les Components V2 (container, section, text display…).
    Raw(serde_json::Value),
}

impl From<ActionRow> for Component {
    fn from(r: ActionRow) -> Self {
        Component::ActionRow(r)
    }
}

impl From<serde_json::Value> for Component {
    fn from(v: serde_json::Value) -> Self {
        Component::Raw(v)
    }
}

/// Élément d'une ligne d'actions.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub enum RowComponent {
    Button(Button),
    SelectMenu(SelectMenu),
    TextInput(TextInput),
}

impl From<Button> for RowComponent {
    fn from(b: Button) -> Self {
        RowComponent::Button(b)
    }
}
impl From<SelectMenu> for RowComponent {
    fn from(s: SelectMenu) -> Self {
        RowComponent::SelectMenu(s)
    }
}
impl From<TextInput> for RowComponent {
    fn from(t: TextInput) -> Self {
        RowComponent::TextInput(t)
    }
}

/// `ActionRowBuilder` : max 5 boutons, ou 1 menu, ou 1 champ texte.
#[derive(Clone, Debug, Serialize)]
pub struct ActionRow {
    #[serde(rename = "type")]
    kind: u8,
    pub components: Vec<RowComponent>,
}

impl Default for ActionRow {
    fn default() -> Self {
        Self {
            kind: 1,
            components: Vec::new(),
        }
    }
}

impl ActionRow {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn component(mut self, c: impl Into<RowComponent>) -> Self {
        self.components.push(c.into());
        self
    }

    pub fn buttons(buttons: impl IntoIterator<Item = Button>) -> Self {
        Self {
            kind: 1,
            components: buttons.into_iter().map(RowComponent::Button).collect(),
        }
    }

    pub fn select(menu: SelectMenu) -> Self {
        Self {
            kind: 1,
            components: vec![RowComponent::SelectMenu(menu)],
        }
    }

    pub fn text_input(input: TextInput) -> Self {
        Self {
            kind: 1,
            components: vec![RowComponent::TextInput(input)],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonStyle {
    Primary = 1,
    Secondary = 2,
    Success = 3,
    Danger = 4,
    Link = 5,
    Premium = 6,
}

impl Serialize for ButtonStyle {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

/// `ButtonBuilder`.
#[derive(Clone, Debug, Serialize)]
pub struct Button {
    #[serde(rename = "type")]
    kind: u8,
    pub style: ButtonStyle,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji: Option<Emoji>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sku_id: Option<Snowflake>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
}

impl Button {
    pub fn new(style: ButtonStyle, custom_id: impl Into<String>) -> Self {
        Self {
            kind: 2,
            style,
            label: None,
            emoji: None,
            custom_id: Some(custom_id.into()),
            url: None,
            sku_id: None,
            disabled: false,
        }
    }

    pub fn primary(custom_id: impl Into<String>) -> Self {
        Self::new(ButtonStyle::Primary, custom_id)
    }
    pub fn secondary(custom_id: impl Into<String>) -> Self {
        Self::new(ButtonStyle::Secondary, custom_id)
    }
    pub fn success(custom_id: impl Into<String>) -> Self {
        Self::new(ButtonStyle::Success, custom_id)
    }
    pub fn danger(custom_id: impl Into<String>) -> Self {
        Self::new(ButtonStyle::Danger, custom_id)
    }

    pub fn link(url: impl Into<String>) -> Self {
        Self {
            kind: 2,
            style: ButtonStyle::Link,
            label: None,
            emoji: None,
            custom_id: None,
            url: Some(url.into()),
            sku_id: None,
            disabled: false,
        }
    }

    pub fn label(mut self, l: impl Into<String>) -> Self {
        self.label = Some(l.into());
        self
    }

    pub fn emoji(mut self, e: Emoji) -> Self {
        self.emoji = Some(e);
        self
    }

    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SelectOption {
    pub label: String,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji: Option<Emoji>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
}

impl SelectOption {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            description: None,
            emoji: None,
            default: false,
        }
    }
    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = Some(d.into());
        self
    }
    pub fn emoji(mut self, e: Emoji) -> Self {
        self.emoji = Some(e);
        self
    }
    pub fn default_selected(mut self, d: bool) -> Self {
        self.default = d;
        self
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SelectDefaultValue {
    pub id: Snowflake,
    /// `"user"`, `"role"` ou `"channel"`.
    #[serde(rename = "type")]
    pub kind: &'static str,
}

/// Menu de sélection (string, user, role, mentionable, channel).
#[derive(Clone, Debug, Serialize)]
pub struct SelectMenu {
    #[serde(rename = "type")]
    kind: u8,
    pub custom_id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<SelectOption>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub channel_types: Vec<ChannelType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub default_values: Vec<SelectDefaultValue>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_values: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_values: Option<u8>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
}

impl SelectMenu {
    fn with_kind(kind: u8, custom_id: impl Into<String>) -> Self {
        Self {
            kind,
            custom_id: custom_id.into(),
            options: Vec::new(),
            channel_types: Vec::new(),
            placeholder: None,
            default_values: Vec::new(),
            min_values: None,
            max_values: None,
            disabled: false,
        }
    }

    /// `StringSelectMenuBuilder`.
    pub fn string(
        custom_id: impl Into<String>,
        options: impl IntoIterator<Item = SelectOption>,
    ) -> Self {
        let mut s = Self::with_kind(3, custom_id);
        s.options = options.into_iter().collect();
        s
    }
    pub fn user(custom_id: impl Into<String>) -> Self {
        Self::with_kind(5, custom_id)
    }
    pub fn role(custom_id: impl Into<String>) -> Self {
        Self::with_kind(6, custom_id)
    }
    pub fn mentionable(custom_id: impl Into<String>) -> Self {
        Self::with_kind(7, custom_id)
    }
    pub fn channel(custom_id: impl Into<String>) -> Self {
        Self::with_kind(8, custom_id)
    }

    pub fn placeholder(mut self, p: impl Into<String>) -> Self {
        self.placeholder = Some(p.into());
        self
    }
    pub fn min_values(mut self, n: u8) -> Self {
        self.min_values = Some(n);
        self
    }
    pub fn max_values(mut self, n: u8) -> Self {
        self.max_values = Some(n);
        self
    }
    pub fn channel_types(mut self, t: impl IntoIterator<Item = ChannelType>) -> Self {
        self.channel_types = t.into_iter().collect();
        self
    }
    pub fn disabled(mut self, d: bool) -> Self {
        self.disabled = d;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextInputStyle {
    Short = 1,
    Paragraph = 2,
}

impl Serialize for TextInputStyle {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

/// `TextInputBuilder` (dans un modal).
#[derive(Clone, Debug, Serialize)]
pub struct TextInput {
    #[serde(rename = "type")]
    kind: u8,
    pub custom_id: String,
    pub style: TextInputStyle,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_length: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u16>,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

impl TextInput {
    pub fn new(
        custom_id: impl Into<String>,
        label: impl Into<String>,
        style: TextInputStyle,
    ) -> Self {
        Self {
            kind: 4,
            custom_id: custom_id.into(),
            style,
            label: label.into(),
            min_length: None,
            max_length: None,
            required: true,
            value: None,
            placeholder: None,
        }
    }
    pub fn short(custom_id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(custom_id, label, TextInputStyle::Short)
    }
    pub fn paragraph(custom_id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(custom_id, label, TextInputStyle::Paragraph)
    }
    pub fn required(mut self, r: bool) -> Self {
        self.required = r;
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
    pub fn value(mut self, v: impl Into<String>) -> Self {
        self.value = Some(v.into());
        self
    }
    pub fn placeholder(mut self, p: impl Into<String>) -> Self {
        self.placeholder = Some(p.into());
        self
    }
}

/// `ModalBuilder`.
#[derive(Clone, Debug, Serialize)]
pub struct Modal {
    pub custom_id: String,
    pub title: String,
    pub components: Vec<Component>,
}

impl Modal {
    pub fn new(custom_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            custom_id: custom_id.into(),
            title: title.into(),
            components: Vec::new(),
        }
    }

    /// Ajoute un champ texte (chacun dans sa propre ligne d'actions).
    pub fn input(mut self, input: TextInput) -> Self {
        self.components
            .push(Component::ActionRow(ActionRow::text_input(input)));
        self
    }

    pub fn component(mut self, c: impl Into<Component>) -> Self {
        self.components.push(c.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_json() {
        let row = ActionRow::new()
            .component(Button::primary("ok").label("Valider"))
            .component(Button::link("https://discord.com").label("Site"));
        let v = serde_json::to_value(&row).unwrap();
        assert_eq!(v["type"], 1);
        assert_eq!(v["components"][0]["type"], 2);
        assert_eq!(v["components"][0]["style"], 1);
        assert_eq!(v["components"][0]["custom_id"], "ok");
        assert!(v["components"][1].get("custom_id").is_none());
        assert_eq!(v["components"][1]["style"], 5);
    }

    #[test]
    fn modal_json() {
        let m = Modal::new("m", "Titre").input(TextInput::short("nom", "Nom").max_length(32));
        let v = serde_json::to_value(&m).unwrap();
        assert_eq!(v["components"][0]["components"][0]["type"], 4);
        assert_eq!(v["components"][0]["components"][0]["max_length"], 32);
    }
}
