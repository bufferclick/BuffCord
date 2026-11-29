//! Native Windows ping notification sound (synthesized PCM WAV in pure Rust via Win32 PlaySoundW)
//! and Windows 10/11 Toast notification via WinRT with BuffCord's HKCU AppUserModelID.

use std::path::Path;
#[cfg(target_os = "windows")]
use std::sync::OnceLock;

pub const APP_USER_MODEL_ID: &str = "Buffer.BuffCord";

/// Synthesizes a crisp, pleasant, Discord-inspired two-tone notification chime (PCM 16-bit mono, 44.1 kHz).
/// Zero external audio files and zero heavy audio decoder dependencies.
pub fn synthesize_ping_wav_bytes() -> Vec<u8> {
    const SAMPLE_RATE: u32 = 44_100;
    const DURATION_MS: u32 = 240;
    let total_samples = (SAMPLE_RATE * DURATION_MS / 1000) as usize;
    let data_bytes = (total_samples * 2) as u32;

    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    // RIFF header
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    // fmt chunk
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block align
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    // data chunk
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    let split_sample = (SAMPLE_RATE * 95 / 1000) as usize; // Note 1 -> Note 2 at 95ms
    let two_pi = std::f32::consts::TAU;

    for i in 0..total_samples {
        let t = i as f32 / SAMPLE_RATE as f32;
        let sample = if i < split_sample {
            // Warm G5 (783.99 Hz) + subtle octave harmonic
            let local_t = i as f32 / SAMPLE_RATE as f32;
            let attack = (local_t / 0.006).min(1.0);
            let decay = (-local_t * 18.0).exp();
            let tone = (two_pi * 783.99 * t).sin() * 0.72 + (two_pi * 1567.98 * t).sin() * 0.16;
            tone * attack * decay * 0.55
        } else {
            // Crisp C6 (1046.50 Hz) + harmonic shimmer
            let local_t = (i - split_sample) as f32 / SAMPLE_RATE as f32;
            let attack = (local_t / 0.005).min(1.0);
            let decay = (-local_t * 15.0).exp();
            let tone = (two_pi * 1046.50 * t).sin() * 0.75 + (two_pi * 2093.0 * t).sin() * 0.14;
            tone * attack * decay * 0.62
        };

        let pcm = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        wav.extend_from_slice(&pcm.to_le_bytes());
    }

    wav
}

/// Ensures BuffCord's AppUserModelID and `.ico` icon are registered under HKCU (no admin required)
/// so Windows 10/11 Toast notifications display "BuffCord" cleanly.
pub fn register_windows_toast_aumid(data_dir: &Path) {
    let _ = std::fs::create_dir_all(data_dir);
    let icon_path = data_dir.join("buffcord.ico");
    if !icon_path.exists() {
        let _ = std::fs::write(&icon_path, crate::icon::encode_ico(64));
    }

    #[cfg(target_os = "windows")]
    {
        let reg_path = format!("Software\\Classes\\AppUserModelId\\{APP_USER_MODEL_ID}");
        if let Ok(key) = windows_registry::CURRENT_USER.create(&reg_path) {
            let _ = key.set_string("DisplayName", "BuffCord");
            let _ = key.set_string("IconBackgroundColor", "FF111214");
            if let Some(icon_str) = icon_path.to_str() {
                let _ = key.set_string("IconUri", icon_str);
            }
        }
    }
}

/// Plays the built-in BuffCord ping chime asynchronously using Win32 `PlaySoundW`.
#[cfg(target_os = "windows")]
pub fn play_ping_sound() {
    use windows::core::PCWSTR;
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

    static PING_WAV_U16: OnceLock<Vec<u16>> = OnceLock::new();
    let wav_u16 = PING_WAV_U16.get_or_init(|| {
        let mut bytes = synthesize_ping_wav_bytes();
        if (bytes.len() & 1) != 0 {
            bytes.push(0);
        }
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect()
    });

    unsafe {
        let _ = PlaySoundW(
            PCWSTR(wav_u16.as_ptr()),
            None,
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(not(target_os = "windows"))]
pub fn play_ping_sound() {}

/// Displays a native Windows Toast notification for an incoming Discord ping.
/// Uses silent toast mode because BuffCord plays its own instant chime via `play_ping_sound`.
#[cfg(target_os = "windows")]
pub fn show_ping_toast(title: &str, body: &str, data_dir: &Path) {
    use tauri_winrt_notification::{Duration, IconCrop, Toast};

    let icon_path = data_dir.join("buffcord.ico");
    let mut toast = Toast::new(APP_USER_MODEL_ID)
        .title(title)
        .text1(body)
        .text2("Click BuffCord to jump right back in")
        .sound(None)
        .duration(Duration::Short);

    if icon_path.exists() {
        toast = toast.icon(&icon_path, IconCrop::Square, "BuffCord");
    }

    if toast.show().is_err() {
        // Fallback to standard PowerShell AppID if AUMID registration is restricted
        let _ = Toast::new(Toast::POWERSHELL_APP_ID)
            .title(&format!("BuffCord — {title}"))
            .text1(body)
            .sound(None)
            .duration(Duration::Short)
            .show();
    }
}

#[cfg(not(target_os = "windows"))]
pub fn show_ping_toast(_title: &str, _body: &str, _data_dir: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_pcm_wav_header() {
        let wav = synthesize_ping_wav_bytes();
        assert!(wav.len() > 1000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        // Verify non-silent waveform
        let has_nonzero_pcm = wav[44..].iter().any(|&b| b != 0);
        assert!(has_nonzero_pcm);
    }
}
