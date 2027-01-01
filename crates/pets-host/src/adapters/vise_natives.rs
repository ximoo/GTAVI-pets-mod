//! VISE host adapter: equivalent migration from `pet_host.rs` (§12.5 S2).

use super::*;

// ---------------------------------------------------------------------------

impl whistle::WhistlePlatform for K9Host {
    fn still_playing(&mut self) -> bool {
        self.whistle_thread.as_ref().is_some_and(|h| !h.is_finished())
    }

    fn play(&mut self, wav: &[u8]) -> bool {
        if let Some(h) = self.whistle_thread.take() {
            if h.is_finished() {
                let _ = h.join();
            }
        }
        let owned = wav.to_vec();
        match std::thread::Builder::new()
            .name("k9-whistle".to_string())
            .spawn(move || play_wav_sync(&owned))
        {
            Ok(h) => {
                self.whistle_thread = Some(h);
                true
            }
            Err(_) => false,
        }
    }
}

// ---------------------------------------------------------------------------
// natives::Host (raw bridge + the out-pointer native hooks)
