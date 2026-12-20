use super::{RATE, Stereo};
use std::io::{self, Write};

/// Stereo little-endian PCM16, with an optional RIFF smpl forward loop.
pub fn write_wav(mut out: impl Write, audio: &[Stereo], looping: bool) -> io::Result<()> {
    let size = audio
        .len()
        .checked_mul(4)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n > 0 && *n <= u32::MAX - 104)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid WAV size"))?;
    out.write_all(b"RIFF")?;
    out.write_all(&(36 + size + if looping { 68 } else { 0 }).to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    for v in [16u32, 0x00020001, RATE as u32, 4 * RATE as u32, 0x00100004] {
        out.write_all(&v.to_le_bytes())?;
    }
    if looping {
        out.write_all(b"smpl")?;
        for v in [
            60u32,
            0,
            0,
            1_000_000_000 / RATE as u32,
            60,
            0,
            0,
            0,
            1,
            0,
            0,
            0,
            0,
            size / 4 - 1,
            0,
            0,
        ] {
            out.write_all(&v.to_le_bytes())?;
        }
    }
    out.write_all(b"data")?;
    out.write_all(&size.to_le_bytes())?;
    for &v in audio.iter().flatten() {
        out.write_all(&((v.clamp(-1., 1.) * 32767.).round() as i16).to_le_bytes())?;
    }
    out.flush()
}
