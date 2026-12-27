//! Звуки открытия и закрытия вкладки. Синтезируются на лету и играются самой Windows,
//! поэтому слышны и тогда, когда клавиши нажимают на сайте.

use std::cell::RefCell;

use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tab {
    Open,
    Close,
}

const RATE: u32 = 44_100;

thread_local! {
    // Windows читает буфер, пока звук играет, поэтому он живёт до следующего звука.
    static PLAYING: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

pub fn play(sound: Tab, volume: u32) {
    let next = wav(sound, volume);
    PLAYING.with_borrow_mut(|buffer| unsafe {
        // Сначала останавливаем прошлый звук: только после этого его память можно отдать.
        let _ = PlaySoundW(PCWSTR::null(), None, SND_ASYNC);
        *buffer = next;
        let _played = PlaySoundW(PCWSTR(buffer.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
        #[cfg(debug_assertions)]
        eprintln!("звук вкладки {sound:?}, громкость {volume}: {}", _played.as_bool());
    });
}

/// Мягкий «пузырёк»: тон скользит вверх при открытии и вниз при закрытии.
fn wav(sound: Tab, volume: u32) -> Vec<u8> {
    let (from, to, seconds, level) = match sound {
        Tab::Open => (430.0_f32, 860.0_f32, 0.11_f32, 1.0_f32),
        Tab::Close => (540.0, 250.0, 0.13, 0.9),
    };
    let samples = (seconds * RATE as f32) as u32;
    let peak = volume.min(100) as f32 / 100.0 * 0.5 * level * i16::MAX as f32;
    let data = samples * 2;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // моно
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());

    let mut phase = 0.0_f32;
    for i in 0..samples {
        let t = i as f32 / samples as f32;
        let pitch = from * (to / from).powf((t * 1.6).min(1.0));
        phase += std::f32::consts::TAU * pitch / RATE as f32;
        // Плавные начало и конец, чтобы не было щелчков.
        let attack = (i as f32 / (RATE as f32 * 0.004)).min(1.0);
        let fade = (-4.5 * t).exp() * (1.0 - t);
        let value = (phase.sin() + 0.18 * (2.0 * phase).sin()) / 1.18;
        out.extend_from_slice(&((value * attack * fade * peak) as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loudest(wav: &[u8]) -> i32 {
        wav[44..].chunks_exact(2).map(|s| i32::from(i16::from_le_bytes([s[0], s[1]])).abs()).max().unwrap_or(0)
    }

    #[test]
    fn tab_sounds() {
        for sound in [Tab::Open, Tab::Close] {
            let full = wav(sound, 100);
            assert_eq!(u32::from_le_bytes(full[4..8].try_into().unwrap()) as usize, full.len() - 8);
            assert_eq!(u32::from_le_bytes(full[40..44].try_into().unwrap()) as usize, full.len() - 44);
            assert!(loudest(&full) > 5_000, "звук слышен");
            assert!(loudest(&wav(sound, 20)) < loudest(&full) / 3, "тише значит тише");
            assert_eq!(loudest(&wav(sound, 0)), 0);
        }
        assert_ne!(wav(Tab::Open, 40), wav(Tab::Close, 40));
    }
}
