//! Décompression `zlib-stream` du gateway (un seul contexte zlib par connexion).

use flate2::{Decompress, FlushDecompress, Status};

const ZLIB_SUFFIX: [u8; 4] = [0x00, 0x00, 0xFF, 0xFF];
/// Au-delà, on libère la mémoire après usage (ex. gros GUILD_CREATE au démarrage).
const SHRINK_ABOVE: usize = 1 << 20;
const KEEP: usize = 64 * 1024;

pub struct Inflater {
    ctx: Decompress,
    input: Vec<u8>,
    output: Vec<u8>,
}

impl Default for Inflater {
    fn default() -> Self {
        Self::new()
    }
}

impl Inflater {
    pub fn new() -> Self {
        Self {
            ctx: Decompress::new(true),
            input: Vec::with_capacity(8 * 1024),
            output: Vec::with_capacity(32 * 1024),
        }
    }

    /// Ajoute un fragment ; renvoie le message complet décompressé quand il est terminé.
    pub fn push(&mut self, data: &[u8]) -> Result<Option<&[u8]>, String> {
        if self.output.capacity() > SHRINK_ABOVE {
            self.output = Vec::with_capacity(KEEP);
        }
        if self.input.capacity() > SHRINK_ABOVE && self.input.is_empty() {
            self.input = Vec::with_capacity(KEEP / 8);
        }

        self.input.extend_from_slice(data);
        if self.input.len() < 4 || self.input[self.input.len() - 4..] != ZLIB_SUFFIX {
            return Ok(None);
        }

        self.output.clear();
        let mut consumed = 0usize;
        loop {
            if self.output.len() == self.output.capacity() {
                let extra = self.output.capacity().max(16 * 1024);
                self.output.reserve(extra);
            }
            let in_before = self.ctx.total_in();
            let out_before = self.ctx.total_out();
            let status = self
                .ctx
                .decompress_vec(
                    &self.input[consumed..],
                    &mut self.output,
                    FlushDecompress::Sync,
                )
                .map_err(|e| e.to_string())?;
            consumed += (self.ctx.total_in() - in_before) as usize;
            let produced = self.ctx.total_out() - out_before;

            let input_done = consumed >= self.input.len();
            let output_full = self.output.len() == self.output.capacity();
            if matches!(status, Status::StreamEnd) || (input_done && !output_full) {
                break;
            }
            if produced == 0 && !output_full && self.ctx.total_in() == in_before {
                return Err("flux zlib bloqué".into());
            }
        }
        self.input.clear();
        Ok(Some(&self.output))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compress, Compression, FlushCompress};

    #[test]
    fn stream_roundtrip_multiple_messages() {
        let mut comp = Compress::new(Compression::default(), true);
        let mut inf = Inflater::new();
        for msg in [
            r#"{"op":10}"#.to_string(),
            "x".repeat(200_000),
            r#"{"op":11}"#.to_string(),
        ] {
            let mut out = Vec::with_capacity(msg.len() + 1024);
            comp.compress_vec(msg.as_bytes(), &mut out, FlushCompress::Sync)
                .unwrap();
            assert!(out.ends_with(&ZLIB_SUFFIX));
            // Fragmentation volontaire en deux morceaux.
            let mid = out.len() / 2;
            assert!(inf.push(&out[..mid]).unwrap().is_none());
            let got = inf.push(&out[mid..]).unwrap().unwrap();
            assert_eq!(got, msg.as_bytes());
        }
    }
}
