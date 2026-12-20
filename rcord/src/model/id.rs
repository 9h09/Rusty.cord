//! Identifiants Discord (snowflakes).
//!
//! Chaque type d'ID est un `u64` (8 octets, `Copy`) : aucune allocation,
//! contrairement aux `string` de discord.js. Discord les envoie sous forme de
//! chaîne JSON ; on les (dé)sérialise sans passer par une `String` intermédiaire.

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Epoch Discord (1er janvier 2015) en millisecondes.
pub const DISCORD_EPOCH: u64 = 1_420_070_400_000;

macro_rules! id_types {
    ($($(#[$doc:meta])* $name:ident;)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
        #[repr(transparent)]
        pub struct $name(pub u64);

        impl $name {
            #[inline]
            pub const fn new(id: u64) -> Self { Self(id) }

            #[inline]
            pub const fn get(self) -> u64 { self.0 }

            /// Date de création encodée dans le snowflake (ms depuis l'epoch Unix).
            #[inline]
            pub const fn created_at_ms(self) -> u64 { (self.0 >> 22) + DISCORD_EPOCH }

            /// Mention Discord brute (`<@id>`, `<#id>`, …) quand elle existe.
            #[inline]
            pub fn mention(self) -> String { mention_for(stringify!($name), self.0) }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({})"), self.0)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
        }

        impl From<u64> for $name {
            #[inline]
            fn from(v: u64) -> Self { Self(v) }
        }

        impl From<$name> for u64 {
            #[inline]
            fn from(v: $name) -> u64 { v.0 }
        }

        impl std::str::FromStr for $name {
            type Err = std::num::ParseIntError;
            fn from_str(s: &str) -> Result<Self, Self::Err> { s.parse().map(Self) }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                // Discord attend une chaîne ; `itoa`-like sans allocation via un buffer pile.
                let mut buf = [0u8; 20];
                s.serialize_str(fmt_u64(self.0, &mut buf))
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                d.deserialize_any(SnowflakeVisitor).map(Self)
            }
        }
    )*};
}

id_types! {
    /// ID générique (quand le type exact n'est pas connu).
    Snowflake;
    UserId;
    GuildId;
    ChannelId;
    MessageId;
    RoleId;
    EmojiId;
    ApplicationId;
    CommandId;
    InteractionId;
    WebhookId;
    AttachmentId;
    StickerId;
}

fn mention_for(kind: &str, id: u64) -> String {
    match kind {
        "UserId" => format!("<@{id}>"),
        "ChannelId" => format!("<#{id}>"),
        "RoleId" => format!("<@&{id}>"),
        _ => id.to_string(),
    }
}

/// Formatte un u64 dans un buffer sur la pile (évite une allocation par ID sérialisé).
#[inline]
fn fmt_u64(mut n: u64, buf: &mut [u8; 20]) -> &str {
    let mut i = buf.len();
    if n == 0 {
        i -= 1;
        buf[i] = b'0';
    }
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    // SAFETY: uniquement des chiffres ASCII.
    unsafe { std::str::from_utf8_unchecked(&buf[i..]) }
}

struct SnowflakeVisitor;

impl<'de> Visitor<'de> for SnowflakeVisitor {
    type Value = u64;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("un snowflake (chaîne ou entier)")
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> Result<u64, E> {
        Ok(v)
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> Result<u64, E> {
        u64::try_from(v).map_err(|_| E::custom("snowflake négatif"))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> Result<u64, E> {
        v.parse()
            .map_err(|_| E::custom(format_args!("snowflake invalide: {v:?}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let id: UserId = serde_json::from_str("\"80351110224678912\"").unwrap();
        assert_eq!(id.get(), 80351110224678912);
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"80351110224678912\"");
        let id: GuildId = serde_json::from_str("42").unwrap();
        assert_eq!(id.0, 42);
        assert_eq!(serde_json::to_string(&GuildId(0)).unwrap(), "\"0\"");
    }

    #[test]
    fn timestamp_and_mention() {
        let id = UserId(175928847299117063);
        assert_eq!(id.created_at_ms(), 1462015105796);
        assert_eq!(id.mention(), "<@175928847299117063>");
        assert_eq!(RoleId(1).mention(), "<@&1>");
    }
}
