//! Chiffrement transport RTP (`aead_aes256_gcm_rtpsize` / `aead_xchacha20_poly1305_rtpsize`).
//!
//! Format d'un paquet envoyé : `[en-tête RTP 12 o][Opus chiffré + tag 16 o][compteur 4 o]`.
//! L'en-tête RTP sert de données authentifiées (AAD). Le nonce est le compteur
//! 32 bits big-endian, complété par des zéros. Aucune allocation par paquet :
//! le buffer de sortie est réutilisé.

use aes_gcm::aead::{AeadInPlace, KeyInit};
use aes_gcm::Aes256Gcm;
use chacha20poly1305::XChaCha20Poly1305;

pub const RTP_HEADER_LEN: usize = 12;
const RTP_OPUS_PAYLOAD_TYPE: u8 = 0x78;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Aes256Gcm,
    XChaCha20Poly1305,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Aes256Gcm => "aead_aes256_gcm_rtpsize",
            Mode::XChaCha20Poly1305 => "aead_xchacha20_poly1305_rtpsize",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s {
            "aead_aes256_gcm_rtpsize" => Some(Mode::Aes256Gcm),
            "aead_xchacha20_poly1305_rtpsize" => Some(Mode::XChaCha20Poly1305),
            _ => None,
        }
    }

    /// Choisit le meilleur mode proposé (AES-GCM accéléré matériellement en priorité).
    pub fn choose(offered: &[String]) -> Option<Self> {
        [Mode::Aes256Gcm, Mode::XChaCha20Poly1305]
            .into_iter()
            .find(|m| offered.iter().any(|o| o == m.name()))
    }
}

enum Cipher {
    Aes(Box<Aes256Gcm>),
    XChaCha(Box<XChaCha20Poly1305>),
}

/// État RTP + chiffrement d'une connexion vocale.
pub struct Transport {
    cipher: Cipher,
    ssrc: u32,
    sequence: u16,
    timestamp: u32,
    nonce: u32,
    buf: Vec<u8>,
}

impl Transport {
    pub fn new(mode: Mode, key: &[u8], ssrc: u32) -> Result<Self, String> {
        let cipher = match mode {
            Mode::Aes256Gcm => Cipher::Aes(Box::new(
                Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?,
            )),
            Mode::XChaCha20Poly1305 => Cipher::XChaCha(Box::new(
                XChaCha20Poly1305::new_from_slice(key).map_err(|e| e.to_string())?,
            )),
        };
        Ok(Self {
            cipher,
            ssrc,
            sequence: fastrand::u16(..),
            timestamp: fastrand::u32(..),
            nonce: 0,
            buf: Vec::with_capacity(1500),
        })
    }

    /// Construit le paquet RTP chiffré pour une trame Opus de 20 ms.
    /// Le slice renvoyé reste valide jusqu'au prochain appel.
    pub fn packet(&mut self, opus: &[u8]) -> Result<&[u8], String> {
        self.sequence = self.sequence.wrapping_add(1);
        self.timestamp = self.timestamp.wrapping_add(960); // 48 kHz × 20 ms
        self.nonce = self.nonce.wrapping_add(1);

        let mut header = [0u8; RTP_HEADER_LEN];
        header[0] = 0x80;
        header[1] = RTP_OPUS_PAYLOAD_TYPE;
        header[2..4].copy_from_slice(&self.sequence.to_be_bytes());
        header[4..8].copy_from_slice(&self.timestamp.to_be_bytes());
        header[8..12].copy_from_slice(&self.ssrc.to_be_bytes());

        self.buf.clear();
        self.buf.extend_from_slice(&header);
        self.buf.extend_from_slice(opus);
        let nonce_bytes = self.nonce.to_be_bytes();
        let payload = &mut self.buf[RTP_HEADER_LEN..];
        let tag = match &self.cipher {
            Cipher::Aes(c) => {
                let mut n = [0u8; 12];
                n[..4].copy_from_slice(&nonce_bytes);
                let tag: [u8; 16] = c
                    .encrypt_in_place_detached((&n).into(), &header, payload)
                    .map_err(|e| e.to_string())?
                    .into();
                tag
            }
            Cipher::XChaCha(c) => {
                let mut n = [0u8; 24];
                n[..4].copy_from_slice(&nonce_bytes);
                let tag: [u8; 16] = c
                    .encrypt_in_place_detached((&n).into(), &header, payload)
                    .map_err(|e| e.to_string())?
                    .into();
                tag
            }
        };
        self.buf.extend_from_slice(&tag);
        self.buf.extend_from_slice(&nonce_bytes);
        Ok(&self.buf)
    }

    /// Déchiffre un paquet produit par [`Transport::packet`] (tests).
    #[cfg(test)]
    pub fn open(mode: Mode, key: &[u8], packet: &[u8]) -> Result<Vec<u8>, String> {
        if packet.len() < RTP_HEADER_LEN + 16 + 4 {
            return Err("paquet trop court".into());
        }
        let (header, rest) = packet.split_at(RTP_HEADER_LEN);
        let (body, nonce_bytes) = rest.split_at(rest.len() - 4);
        let (cipher_text, tag) = body.split_at(body.len() - 16);
        let mut out = cipher_text.to_vec();
        match mode {
            Mode::Aes256Gcm => {
                let c = Aes256Gcm::new_from_slice(key).map_err(|e| e.to_string())?;
                let mut n = [0u8; 12];
                n[..4].copy_from_slice(nonce_bytes);
                c.decrypt_in_place_detached((&n).into(), header, &mut out, tag.into())
                    .map_err(|e| e.to_string())?;
            }
            Mode::XChaCha20Poly1305 => {
                let c = XChaCha20Poly1305::new_from_slice(key).map_err(|e| e.to_string())?;
                let mut n = [0u8; 24];
                n[..4].copy_from_slice(nonce_bytes);
                c.decrypt_in_place_detached((&n).into(), header, &mut out, tag.into())
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(out)
    }
}

/// Paquet de découverte d'IP (74 octets).
pub fn ip_discovery_request(ssrc: u32) -> [u8; 74] {
    let mut b = [0u8; 74];
    b[0..2].copy_from_slice(&1u16.to_be_bytes());
    b[2..4].copy_from_slice(&70u16.to_be_bytes());
    b[4..8].copy_from_slice(&ssrc.to_be_bytes());
    b
}

/// Lit la réponse de découverte : (IP publique, port).
pub fn parse_ip_discovery(b: &[u8]) -> Option<(String, u16)> {
    if b.len() < 74 || u16::from_be_bytes([b[0], b[1]]) != 2 {
        return None;
    }
    let addr = &b[8..72];
    let end = addr.iter().position(|&c| c == 0).unwrap_or(addr.len());
    let ip = std::str::from_utf8(&addr[..end]).ok()?.to_owned();
    let port = u16::from_be_bytes([b[72], b[73]]);
    Some((ip, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_both_modes() {
        let key = [42u8; 32];
        for mode in [Mode::Aes256Gcm, Mode::XChaCha20Poly1305] {
            let mut t = Transport::new(mode, &key, 1234).unwrap();
            let p1 = t.packet(b"opus-frame-1").unwrap().to_vec();
            let p2 = t.packet(b"opus-frame-2").unwrap().to_vec();
            assert_eq!(&p1[8..12], &1234u32.to_be_bytes());
            let seq1 = u16::from_be_bytes([p1[2], p1[3]]);
            let seq2 = u16::from_be_bytes([p2[2], p2[3]]);
            assert_eq!(seq2, seq1.wrapping_add(1));
            let ts1 = u32::from_be_bytes(p1[4..8].try_into().unwrap());
            let ts2 = u32::from_be_bytes(p2[4..8].try_into().unwrap());
            assert_eq!(ts2, ts1.wrapping_add(960));
            assert_eq!(Transport::open(mode, &key, &p2).unwrap(), b"opus-frame-2");
            // Toute altération de l'en-tête (AAD) doit être rejetée.
            let mut bad = p2.clone();
            bad[2] ^= 1;
            assert!(Transport::open(mode, &key, &bad).is_err());
        }
    }

    #[test]
    fn mode_choice() {
        let offered = vec![
            "aead_xchacha20_poly1305_rtpsize".to_string(),
            "aead_aes256_gcm_rtpsize".to_string(),
        ];
        assert_eq!(Mode::choose(&offered), Some(Mode::Aes256Gcm));
        assert_eq!(Mode::choose(&["xsalsa20_poly1305".to_string()]), None);
    }

    #[test]
    fn ip_discovery() {
        let mut resp = ip_discovery_request(5);
        resp[0..2].copy_from_slice(&2u16.to_be_bytes());
        resp[8..17].copy_from_slice(b"1.2.3.4\0\0");
        resp[72..74].copy_from_slice(&50000u16.to_be_bytes());
        assert_eq!(parse_ip_discovery(&resp), Some(("1.2.3.4".into(), 50000)));
    }
}
