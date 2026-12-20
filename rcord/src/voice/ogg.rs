//! Démultiplexeur Ogg Opus minimal (RFC 3533 / RFC 7845), en streaming.
//!
//! ffmpeg encode l'audio en Opus et le place dans un conteneur Ogg. Ici on se
//! contente d'en extraire les paquets Opus : aucune dépendance à libopus côté Rust.

use tokio::io::{AsyncRead, AsyncReadExt};

const CAPTURE: &[u8; 4] = b"OggS";

pub struct OggReader<R> {
    inner: R,
    /// Paquets complets de la page courante, en attente de lecture.
    ready: std::collections::VecDeque<Vec<u8>>,
    /// Paquet coupé sur plusieurs pages.
    partial: Vec<u8>,
    headers_skipped: u8,
    page: Vec<u8>,
}

impl<R: AsyncRead + Unpin> OggReader<R> {
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            ready: std::collections::VecDeque::with_capacity(64),
            partial: Vec::new(),
            headers_skipped: 0,
            page: Vec::with_capacity(16 * 1024),
        }
    }

    /// Prochain paquet Opus (les en-têtes `OpusHead`/`OpusTags` sont ignorés).
    /// `Ok(None)` à la fin du flux.
    pub async fn next_packet(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        loop {
            if let Some(p) = self.ready.pop_front() {
                if self.headers_skipped < 2 {
                    self.headers_skipped += 1;
                    continue;
                }
                return Ok(Some(p));
            }
            if !self.read_page().await? {
                return Ok(None);
            }
        }
    }

    /// Lit une page et découpe ses paquets. `false` en fin de flux.
    async fn read_page(&mut self) -> std::io::Result<bool> {
        let mut header = [0u8; 27];
        match self.inner.read_exact(&mut header).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(e) => return Err(e),
        }
        if &header[0..4] != CAPTURE {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "page Ogg invalide (pas de OggS)",
            ));
        }
        let n_segments = header[26] as usize;
        let mut table = [0u8; 255];
        self.inner.read_exact(&mut table[..n_segments]).await?;
        let body_len: usize = table[..n_segments].iter().map(|&s| s as usize).sum();

        self.page.clear();
        self.page.resize(body_len, 0);
        self.inner.read_exact(&mut self.page).await?;

        let mut offset = 0;
        for &lacing in &table[..n_segments] {
            let len = lacing as usize;
            self.partial
                .extend_from_slice(&self.page[offset..offset + len]);
            offset += len;
            // Un segment < 255 termine le paquet ; 255 = le paquet continue.
            if lacing < 255 {
                self.ready.push_back(std::mem::take(&mut self.partial));
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Construit une page Ogg à partir de paquets (sans CRC, inutile pour le lecteur).
    fn page(packets: &[&[u8]], continue_last: bool) -> Vec<u8> {
        let mut table = Vec::new();
        let mut body = Vec::new();
        for (i, p) in packets.iter().enumerate() {
            let mut len = p.len();
            while len >= 255 {
                table.push(255);
                len -= 255;
            }
            let last = i == packets.len() - 1;
            if !(last && continue_last && len == 0) {
                table.push(len as u8);
            }
            body.extend_from_slice(p);
        }
        let mut out = b"OggS".to_vec();
        out.extend_from_slice(&[0u8; 22]);
        out.push(table.len() as u8);
        out.extend_from_slice(&table);
        out.extend_from_slice(&body);
        out
    }

    #[tokio::test]
    async fn parses_packets_and_skips_headers() {
        let big = vec![7u8; 600];
        let mut data = page(&[b"OpusHead"], false);
        data.extend(page(&[b"OpusTags"], false));
        data.extend(page(&[b"a", &big, b"bc"], false));
        let mut r = OggReader::new(&data[..]);
        assert_eq!(r.next_packet().await.unwrap().unwrap(), b"a");
        assert_eq!(r.next_packet().await.unwrap().unwrap(), big);
        assert_eq!(r.next_packet().await.unwrap().unwrap(), b"bc");
        assert!(r.next_packet().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn packet_spanning_pages() {
        let p1 = vec![1u8; 510]; // 2 segments de 255 → continue sur la page suivante
        let mut data = page(&[b"H"], false);
        data.extend(page(&[b"T"], false));
        data.extend(page(&[&p1], true));
        data.extend(page(&[b"xyz"], false));
        let mut r = OggReader::new(&data[..]);
        let mut expected = p1.clone();
        expected.extend_from_slice(b"xyz");
        assert_eq!(r.next_packet().await.unwrap().unwrap(), expected);
    }
}
