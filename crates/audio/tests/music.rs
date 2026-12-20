use astrae_music::{Draft, RATE, Style, render, write_wav};
use rodio::{Decoder, Source};
use std::io::Cursor;

#[test]
fn generated_pcm_repeats_in_the_game_decoder() {
    let score = Draft {
        style: Style::NightRoom,
        bars: Some(1),
        bpm: Some(120.),
        root: None,
        seed: 21,
    }
    .compose()
    .unwrap();
    let mut bytes = Vec::new();
    write_wav(&mut bytes, &render(&score).unwrap(), true).unwrap();
    let decoder = Decoder::new(Cursor::new(bytes)).unwrap();
    assert_eq!(decoder.channels().get(), 2);
    assert_eq!(decoder.sample_rate().get() as usize, RATE);
    let len = score.frames() * 2;
    let audio: Vec<_> = decoder.repeat_infinite().take(len + 64).collect();
    assert_eq!(audio.len(), len + 64);
    assert_eq!(audio[..64], audio[len..]);
}
