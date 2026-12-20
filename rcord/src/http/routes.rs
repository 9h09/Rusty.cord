//! Outils de routes : clé de bucket de rate limit et encodage d'URL.

/// Encode un segment d'URL (pour les emojis de réaction, les raisons d'audit log…).
pub fn encode_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for &b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0xF) as usize] as char);
            }
        }
    }
    out
}

/// Calcule la clé de rate limit d'une requête.
///
/// Discord rate-limite par route **et** par « paramètre majeur » (`channel_id`,
/// `guild_id`, `webhook_id`+token). Les autres IDs sont remplacés par `:id` pour
/// que `/channels/1/messages/2` et `/channels/1/messages/3` partagent un bucket.
pub fn bucket_key(method: &str, path: &str) -> String {
    let path = path.split('?').next().unwrap_or(path);
    let mut key = String::with_capacity(path.len() + 8);
    key.push_str(method);
    key.push(' ');

    let mut prev: &str = "";
    let mut prev_prev: &str = "";
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        key.push('/');
        let is_id = seg.bytes().all(|b| b.is_ascii_digit());
        let major = matches!(prev, "channels" | "guilds" | "webhooks");
        if prev == "reactions" {
            // Tout ce qui suit /reactions partage un même bucket.
            key.push_str(":r");
            break;
        } else if prev_prev == "webhooks" || prev_prev == "interactions" {
            // Token de webhook (paramètre majeur) / token d'interaction (on regroupe).
            if prev_prev == "webhooks" {
                key.push_str(seg);
            } else {
                key.push_str(":token");
            }
        } else if is_id && !major {
            key.push_str(":id");
        } else {
            key.push_str(seg);
        }
        prev_prev = prev;
        prev = seg;
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn majors_kept_minors_collapsed() {
        assert_eq!(
            bucket_key("GET", "/channels/11/messages/22"),
            "GET /channels/11/messages/:id"
        );
        assert_eq!(
            bucket_key("GET", "/channels/11/messages/33"),
            "GET /channels/11/messages/:id"
        );
        assert_eq!(
            bucket_key("PUT", "/guilds/5/members/9/roles/7"),
            "PUT /guilds/5/members/:id/roles/:id"
        );
        assert_eq!(
            bucket_key("PUT", "/channels/1/messages/2/reactions/%F0%9F%91%8D/@me"),
            "PUT /channels/1/messages/:id/reactions/:r"
        );
        assert_eq!(
            bucket_key("POST", "/interactions/123/aW50ZXJhY3Rpb24/callback"),
            "POST /interactions/:id/:token/callback"
        );
        assert_eq!(
            bucket_key("POST", "/webhooks/4/tok?wait=true"),
            "POST /webhooks/4/tok"
        );
    }

    #[test]
    fn encode() {
        assert_eq!(encode_component("👍"), "%F0%9F%91%8D");
        assert_eq!(encode_component("name:123"), "name%3A123");
    }
}
