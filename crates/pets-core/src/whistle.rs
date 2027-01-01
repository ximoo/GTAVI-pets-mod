//! Companion Pets whistle (`cp_whistle.h` / `whistle.cpp`).
//!
//! The player's whistle for the pet. The game has none to play, so the sound is made here as a
//! PCM WAV (two notes, the second sliding up). `PlaySoundW` / `CreateThread` live in
//! `WhistlePlatform`, so this module stays pure.

use crate::log;

pub const K_RATE: i32 = 44100;
pub const K_PI: f32 = 3.14159265;
/// Total length in seconds.
pub const K_LENGTH: f32 = 0.60;
/// `volume` runs 0 (silent) to 100.
pub const K_VOLUME_MAX: i32 = 100;

/// One note: `[start s, length s, from Hz, to Hz]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub at: f32,
    pub length: f32,
    pub from: f32,
    pub to: f32,
}

/// `kNotes`: two notes, the second sliding up.
pub const K_NOTES: [Note; 2] = [
    Note { at: 0.00, length: 0.17, from: 1750.0, to: 1500.0 },
    Note { at: 0.21, length: 0.34, from: 1500.0, to: 2650.0 },
];

/// Sample count of the whole whistle.
pub fn sample_count() -> usize {
    (K_LENGTH * K_RATE as f32) as i32 as usize
}

/// Output gain for a 0..=100 volume: `32000 * 0.6 * volume / 100`.
pub fn gain_for(volume: i32) -> f32 {
    32000.0f32 * 0.6 * volume as f32 / 100.0
}

/// `make_wav`: a 16-bit mono PCM WAV of the whistle at `volume` (clamped to 0..=100).
pub fn make_wav(volume: i32) -> Vec<u8> {
    let volume = volume.clamp(0, K_VOLUME_MAX);
    let n = sample_count();
    let mut s = vec![0.0f32; n];
    let mut seed: u32 = 22222;
    let mut breath = 0.0f32;
    let two_pi = 2.0 * K_PI;
    for note in K_NOTES {
        let first = (note.at * K_RATE as f32) as i32;
        let count = (note.length * K_RATE as f32) as i32;
        let mut phase = 0.0f32;
        let mut i = 0;
        while i < count && first + i < n as i32 {
            let t = i as f32 / count as f32;
            let time = i as f32 / K_RATE as f32;
            let slide = t * t * (3.0 - 2.0 * t);
            let hz = (note.from + (note.to - note.from) * slide)
                * (1.0 + 0.006 * (two_pi * 28.0 * time).sin());
            phase = (phase + two_pi * hz / K_RATE as f32) % two_pi;
            let env = (1.0f32).min(time / 0.02).min((note.length - time) / 0.06);
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            breath += 0.35 * (((seed >> 16) as f32 / 32768.0 - 1.0) - breath);
            s[(first + i) as usize] +=
                env.max(0.0) * (0.85 * phase.sin() + 0.05 * (2.0 * phase).sin() + 0.05 * breath);
            i += 1;
        }
    }
    let bytes = (n * 2) as u32;
    let mut w = Vec::with_capacity(44 + n * 2);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + bytes).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&(K_RATE as u32).to_le_bytes());
    w.extend_from_slice(&((K_RATE * 2) as u32).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&bytes.to_le_bytes());
    let gain = gain_for(volume);
    for &v in &s {
        let frame = (v * gain) as i32 as i16;
        w.extend_from_slice(&(frame as u16).to_le_bytes());
    }
    w
}

/// The host side of the whistle: playing the sound outside the game's own sound.
/// Defaults are silent no-ops.
pub trait WhistlePlatform {
    /// True while the previous whistle is still sounding (C++: the thread has not exited).
    fn still_playing(&mut self) -> bool {
        false
    }

    /// Starts `wav` (a complete PCM WAV) off the game thread; false if it could not be played.
    fn play(&mut self, wav: &[u8]) -> bool {
        let _ = wav;
        true
    }
}

/// `cp::whistle` state: the WAV is built once on the first audible call and kept, and a
/// second call while the first is still sounding is ignored.
#[derive(Clone, Default)]
pub struct WhistleState {
    wav: Option<Vec<u8>>,
    started: bool,
}

impl WhistleState {
    pub fn new() -> Self {
        Self::default()
    }

    /// The WAV built so far, if the whistle has been called with a positive volume.
    pub fn wav(&self) -> Option<&[u8]> {
        self.wav.as_deref()
    }

    /// `cp::whistle(volume)`. Returns true when a new sound was started; false for a silent
    /// volume (<= 0) or while the previous whistle still plays.
    pub fn whistle(&mut self, volume: i32, platform: &mut dyn WhistlePlatform) -> bool {
        if volume <= 0 {
            return false;
        }
        if self.wav.is_none() {
            self.wav = Some(make_wav(volume.min(K_VOLUME_MAX)));
        }
        if self.started && platform.still_playing() {
            return false;
        }
        self.started = true;
        let played = match self.wav.as_deref() {
            Some(w) => platform.play(w),
            None => false,
        };
        if !played {
            log("whistle: could not be played");
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        playing: bool,
        accept: bool,
        plays: Vec<usize>,
        probes: usize,
    }

    impl WhistlePlatform for Fake {
        fn still_playing(&mut self) -> bool {
            self.probes += 1;
            self.playing
        }
        fn play(&mut self, wav: &[u8]) -> bool {
            self.plays.push(wav.len());
            self.playing = true;
            self.accept
        }
    }

    fn u16_at(w: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([w[at], w[at + 1]])
    }

    fn u32_at(w: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([w[at], w[at + 1], w[at + 2], w[at + 3]])
    }

    #[test]
    fn wav_is_valid_pcm_header() {
        let wav = make_wav(50);
        let n = sample_count();
        assert_eq!(n, 26460);
        assert_eq!(wav.len(), 44 + n * 2);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(u32_at(&wav, 4), 36 + n as u32 * 2);
        assert_eq!(&wav[8..16], b"WAVEfmt ");
        assert_eq!(u32_at(&wav, 16), 16);
        assert_eq!(u16_at(&wav, 20), 1);
        assert_eq!(u16_at(&wav, 22), 1);
        assert_eq!(u32_at(&wav, 24), 44100);
        assert_eq!(u32_at(&wav, 28), 88200);
        assert_eq!(u16_at(&wav, 32), 2);
        assert_eq!(u16_at(&wav, 34), 16);
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32_at(&wav, 40), n as u32 * 2);
    }

    #[test]
    fn wav_is_deterministic_and_scales_with_volume() {
        assert_eq!(make_wav(50), make_wav(50));
        assert_ne!(make_wav(50), make_wav(100));
        assert_eq!(make_wav(150), make_wav(100), "volume clamps at 100");
        assert_eq!(make_wav(-5), make_wav(0));
        assert_eq!(gain_for(100), 19200.0);
        assert_eq!(gain_for(50), 9600.0);

        let peak = |wav: &[u8]| -> i32 {
            wav[44..]
                .chunks_exact(2)
                .map(|c| (i16::from_le_bytes([c[0], c[1]]) as i32).abs())
                .max()
                .unwrap_or(0)
        };
        let p100 = peak(&make_wav(100));
        let p50 = peak(&make_wav(50));
        assert!(p100 > 10000 && p100 < 19200, "peak {p100}");
        assert!((p100 - 2 * p50).abs() <= 2, "peak {p100} vs {p50}");
        assert_eq!(peak(&make_wav(0)), 0);
    }

    #[test]
    fn whistle_thresholds_and_caching() {
        let mut st = WhistleState::new();
        let mut f = Fake { accept: true, ..Default::default() };

        for v in [0, -1, -100] {
            assert!(!st.whistle(v, &mut f));
            assert!(st.wav().is_none());
            assert!(f.plays.is_empty(), "silent volume never plays");
        }
        assert_eq!(f.probes, 0);

        assert!(st.whistle(30, &mut f));
        assert_eq!(f.plays, vec![44 + 26460 * 2]);
        // The WAV is built once from the first audible call; later volumes reuse it.
        let first = st.wav().unwrap().to_vec();
        assert_eq!(first, make_wav(30));
        f.playing = false;
        assert!(st.whistle(100, &mut f));
        assert_eq!(st.wav().unwrap(), &first[..]);
        assert_eq!(f.plays.len(), 2);
        assert!(!st.whistle(0, &mut f), "silent volume starts nothing");
        assert_eq!(f.plays.len(), 2);
    }

    #[test]
    fn still_playing_blocks_until_finished() {
        let mut st = WhistleState::new();
        let mut f = Fake { accept: true, ..Default::default() };
        assert!(st.whistle(50, &mut f));
        assert!(f.playing);
        // Still whistling: ignored, no second play.
        assert!(!st.whistle(50, &mut f));
        assert_eq!(f.plays.len(), 1);
        // Finished: plays again.
        f.playing = false;
        assert!(st.whistle(50, &mut f));
        assert_eq!(f.plays.len(), 2);
        // First call never probes; every later one does.
        assert_eq!(f.probes, 2);

        // A platform that refuses to play still counts as started and logs.
        let mut st2 = WhistleState::new();
        let mut refuse = Fake { accept: false, ..Default::default() };
        assert!(st2.whistle(50, &mut refuse));
        assert_eq!(refuse.plays.len(), 1);
    }
}
