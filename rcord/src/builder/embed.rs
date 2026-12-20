//! `EmbedBuilder` façon discord.js, avec validation des limites Discord.

use crate::error::{Error, Result};
use crate::model::embed::*;

/// Alias pour retrouver le nom discord.js.
pub type EmbedBuilder = Embed;

pub mod limits {
    pub const TITLE: usize = 256;
    pub const DESCRIPTION: usize = 4096;
    pub const FIELDS: usize = 25;
    pub const FIELD_NAME: usize = 256;
    pub const FIELD_VALUE: usize = 1024;
    pub const FOOTER: usize = 2048;
    pub const AUTHOR: usize = 256;
    pub const TOTAL: usize = 6000;
}

impl Embed {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn title(mut self, t: impl Into<String>) -> Self {
        self.title = Some(t.into());
        self
    }

    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = Some(d.into());
        self
    }

    pub fn url(mut self, u: impl Into<String>) -> Self {
        self.url = Some(u.into());
        self
    }

    /// Couleur RGB, ex. `0x5865F2`.
    pub fn color(mut self, c: u32) -> Self {
        self.color = Some(c & 0xFF_FF_FF);
        self
    }

    /// Horodatage ISO 8601 (ex. `"2026-12-20T12:00:00Z"`).
    pub fn timestamp(mut self, iso8601: impl Into<String>) -> Self {
        self.timestamp = Some(iso8601.into());
        self
    }

    /// Horodatage = maintenant (`setTimestamp()` sans argument).
    pub fn timestamp_now(mut self) -> Self {
        self.timestamp = Some(crate::util::now_iso8601());
        self
    }

    pub fn footer(mut self, text: impl Into<String>, icon_url: Option<String>) -> Self {
        self.footer = Some(EmbedFooter {
            text: text.into(),
            icon_url,
        });
        self
    }

    pub fn image(mut self, url: impl Into<String>) -> Self {
        self.image = Some(EmbedMedia {
            url: url.into(),
            ..Default::default()
        });
        self
    }

    pub fn thumbnail(mut self, url: impl Into<String>) -> Self {
        self.thumbnail = Some(EmbedMedia {
            url: url.into(),
            ..Default::default()
        });
        self
    }

    pub fn author(
        mut self,
        name: impl Into<String>,
        icon_url: Option<String>,
        url: Option<String>,
    ) -> Self {
        self.author = Some(EmbedAuthor {
            name: name.into(),
            icon_url,
            url,
        });
        self
    }

    pub fn field(
        mut self,
        name: impl Into<String>,
        value: impl Into<String>,
        inline: bool,
    ) -> Self {
        self.fields.push(EmbedField {
            name: name.into(),
            value: value.into(),
            inline,
        });
        self
    }

    pub fn fields<I, N, V>(mut self, it: I) -> Self
    where
        I: IntoIterator<Item = (N, V, bool)>,
        N: Into<String>,
        V: Into<String>,
    {
        self.fields
            .extend(it.into_iter().map(|(n, v, i)| EmbedField {
                name: n.into(),
                value: v.into(),
                inline: i,
            }));
        self
    }

    /// Nombre total de caractères comptés par Discord pour la limite de 6000.
    pub fn length(&self) -> usize {
        let c = |s: &Option<String>| s.as_deref().map_or(0, |s| s.chars().count());
        c(&self.title)
            + c(&self.description)
            + self.footer.as_ref().map_or(0, |f| f.text.chars().count())
            + self.author.as_ref().map_or(0, |a| a.name.chars().count())
            + self
                .fields
                .iter()
                .map(|f| f.name.chars().count() + f.value.chars().count())
                .sum::<usize>()
    }

    /// Vérifie les limites Discord avant l'envoi (évite un aller-retour 400).
    pub fn validate(&self) -> Result<()> {
        fn check(what: &str, s: Option<&str>, max: usize) -> Result<()> {
            match s {
                Some(s) if s.chars().count() > max => Err(Error::Validation(format!(
                    "embed {what} > {max} caractères"
                ))),
                _ => Ok(()),
            }
        }
        check("title", self.title.as_deref(), limits::TITLE)?;
        check(
            "description",
            self.description.as_deref(),
            limits::DESCRIPTION,
        )?;
        check(
            "footer",
            self.footer.as_ref().map(|f| f.text.as_str()),
            limits::FOOTER,
        )?;
        check(
            "author",
            self.author.as_ref().map(|a| a.name.as_str()),
            limits::AUTHOR,
        )?;
        if self.fields.len() > limits::FIELDS {
            return Err(Error::Validation(format!(
                "embed : plus de {} fields",
                limits::FIELDS
            )));
        }
        for f in &self.fields {
            if f.name.is_empty() || f.value.is_empty() {
                return Err(Error::Validation(
                    "embed : field avec nom ou valeur vide".into(),
                ));
            }
            check("field.name", Some(&f.name), limits::FIELD_NAME)?;
            check("field.value", Some(&f.value), limits::FIELD_VALUE)?;
        }
        if self.length() > limits::TOTAL {
            return Err(Error::Validation(format!(
                "embed : total > {} caractères",
                limits::TOTAL
            )));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_and_serialize() {
        let e = EmbedBuilder::new()
            .title("Salut")
            .color(0x5865F2)
            .field("A", "B", true);
        e.validate().unwrap();
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["title"], "Salut");
        assert_eq!(v["color"], 0x5865F2);
        assert!(
            v.get("image").is_none(),
            "les champs vides ne doivent pas être envoyés"
        );
    }

    #[test]
    fn validation() {
        assert!(Embed::new().title("x".repeat(257)).validate().is_err());
        assert!(Embed::new().field("", "v", false).validate().is_err());
    }
}
