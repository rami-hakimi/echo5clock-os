//! Reads and writes the one kind of WAV file used here: 16-bit, one channel, 16 kHz.

/// Reads a file's content. Anything unexpected is refused.
pub fn read(data: &[u8]) -> Result<Vec<f32>, &'static str> {
    if data.get(..4) != Some(b"RIFF") || data.get(8..12) != Some(b"WAVE") {
        return Err("not a WAV file");
    }
    let (mut at, mut known) = (12, false);
    while let Some(head) = data.get(at..at + 8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let start = at + 8;
        let end = start.checked_add(size).ok_or("damaged WAV file")?;
        match &head[..4] {
            b"fmt " => {
                let f = data.get(start..start + 16).ok_or("damaged WAV file")?;
                // PCM, one channel, 16000 a second, 16 bits.
                known = f[..4] == [1, 0, 1, 0] && f[4..8] == 16_000u32.to_le_bytes() && f[14..16] == [16, 0];
            }
            b"data" => {
                if !known {
                    return Err("needs 16-bit samples, one channel, 16 kHz");
                }
                let samples = &data[start..end.min(data.len())];
                return Ok(samples
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|s| f32::from(i16::from_le_bytes(*s)) / 32768.0)
                    .collect());
            }
            _ => {}
        }
        at = end + size % 2;
    }
    Err("no sound in the WAV file")
}

/// Turns a sample into 16 bits.
pub fn to_i16(v: f32) -> i16 {
    (v * 32768.0).round().clamp(-32768.0, 32767.0) as i16
}

/// Makes a file's content.
pub fn write(samples: &[f32]) -> Vec<u8> {
    let size = samples.len() as u32 * 2;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend(b"RIFF");
    out.extend((36 + size).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(16_000u32.to_le_bytes());
    out.extend(32_000u32.to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend(size.to_le_bytes());
    samples.iter().for_each(|v| out.extend(to_i16(*v).to_le_bytes()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let samples = [0.0, 0.5, -1.0, 0.25];
        let file = write(&samples);
        assert_eq!(read(&file).unwrap(), samples);
        for n in 0..44 {
            assert!(read(&file[..n]).is_err(), "{n}");
        }
        for (at, value) in [(20, 3), (22, 2), (24, 1), (34, 8)] {
            let mut bad = file.clone();
            bad[at] = value;
            assert!(read(&bad).is_err(), "byte {at}");
        }
        assert!(read(&[&b"RIFF____WAVEjunk"[..], &[0xff; 4]].concat()).is_err());
    }
}
