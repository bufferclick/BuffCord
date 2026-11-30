//! Native Windows ping notification audio (supports cached official default Discord `message1`
//! WAV + faithful pure-Rust Discord-style marimba pop fallback via Win32 `PlaySoundW`) and
//! Windows 10/11 Toast notifications via WinRT with BuffCord's HKCU AppUserModelID.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const APP_USER_MODEL_ID: &str = "Buffer.BuffCord";
const MAX_CACHED_WAV_BYTES: usize = 512 * 1024;

/// Static immovable buffer holding the captured official Discord default ping WAV (if present).
static DISCORD_PING_WAV_U16: OnceLock<Vec<u16>> = OnceLock::new();
/// Static immovable buffer holding our pure-Rust Discord-style fallback ping WAV.
#[cfg(target_os = "windows")]
static FALLBACK_PING_WAV_U16: OnceLock<Vec<u16>> = OnceLock::new();

const OFFICIAL_DISCORD_PING_URLS: [&str; 3] = [
    "https://discord.com/assets/70ae9d5bc54e4e0954f9.mp3",
    "https://discord.com/assets/dd920c06a01e5bb8b09678581e29d56f.mp3",
    "https://canary.discord.com/assets/70ae9d5bc54e4e0954f9.mp3",
];

pub fn cached_ping_wav_path(data_dir: &Path) -> PathBuf {
    data_dir.join("sounds").join("discord_ping.wav")
}

/// Validates that `bytes` is a plausible RIFF/WAVE audio file within a safe size bound.
pub fn is_valid_wav_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 128
        && bytes.len() <= MAX_CACHED_WAV_BYTES
        && &bytes[0..4] == b"RIFF"
        && &bytes[8..12] == b"WAVE"
}

fn wav_bytes_to_u16(bytes: &[u8]) -> Vec<u16> {
    let mut padded = bytes.to_vec();
    if (padded.len() & 1) != 0 {
        padded.push(0);
    }
    padded
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect()
}

/// Loads previously cached official Discord ping WAV into static memory at startup.
pub fn init_cached_ping_sound(data_dir: &Path) {
    let path = cached_ping_wav_path(data_dir);
    if let Ok(bytes) = std::fs::read(&path) {
        if is_valid_wav_bytes(&bytes) {
            let _ = DISCORD_PING_WAV_U16.set(wav_bytes_to_u16(&bytes));
        }
    }
}

/// Saves the captured official Discord `message1` WAV to disk and loads it for immediate playback.
#[allow(dead_code)]
pub fn save_and_load_discord_ping_wav(data_dir: &Path, wav_bytes: &[u8]) -> bool {
    if !is_valid_wav_bytes(wav_bytes) {
        return false;
    }
    let path = cached_ping_wav_path(data_dir);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::write(&path, wav_bytes).is_err() {
        return false;
    }
    let _ = DISCORD_PING_WAV_U16.set(wav_bytes_to_u16(wav_bytes));
    true
}

/// Returns true if Discord's official `message1` ping sound is already cached in memory.
pub fn has_cached_discord_ping() -> bool {
    DISCORD_PING_WAV_U16.get().is_some()
}

/// Decodes MP3 bytes into 16-bit stereo PCM WAV bytes using pure-Rust `puremp3`.
pub fn decode_mp3_to_wav(mp3_bytes: &[u8]) -> Option<Vec<u8>> {
    let (header, samples) = puremp3::read_mp3(mp3_bytes).ok()?;
    let sample_rate = header.sample_rate.hz();
    let mut pcm: Vec<u8> = Vec::with_capacity(64 * 1024);
    for (left, right) in samples {
        let l = (left.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        let r = (right.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        pcm.extend_from_slice(&l.to_le_bytes());
        pcm.extend_from_slice(&r.to_le_bytes());
        if pcm.len() > MAX_CACHED_WAV_BYTES - 64 {
            break;
        }
    }
    if pcm.len() < 128 {
        return None;
    }
    let data_bytes = pcm.len() as u32;
    let num_channels: u16 = 2;
    let block_align: u16 = num_channels * 2;
    let byte_rate: u32 = sample_rate * block_align as u32;

    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&num_channels.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&block_align.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    wav.extend_from_slice(&pcm);
    Some(wav)
}

/// Fetches and caches Discord's real official default `message1` notification sound once in the
/// background so all pings use the authentic Discord sound with <0.1 ms playback latency.
pub fn spawn_fetch_official_discord_ping(rt: &tokio::runtime::Handle, data_dir: PathBuf) {
    if has_cached_discord_ping() {
        return;
    }
    rt.spawn(async move {
        let client = crate::discord::api::client();
        for url in OFFICIAL_DISCORD_PING_URLS {
            let Ok(resp) = client.get(url).send().await else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(bytes) = resp.bytes().await else {
                continue;
            };
            // Discord's current hashed message1 asset is substantially larger than the legacy
            // short MP3, so leave a 2 MiB ceiling while keeping fetches bounded.
            if bytes.is_empty() || bytes.len() > 2 * 1024 * 1024 {
                continue;
            }
            if let Some(wav) = decode_mp3_to_wav(&bytes) {
                if save_and_load_discord_ping_wav(&data_dir, &wav) {
                    return;
                }
            }
        }
    });
}

/// Synthesizes a faithful warm woody two-tap marimba/kalimba notification pop matching
/// Discord's iconic default `message1` ping timbre (PCM 16-bit mono, 44.1 kHz).
/// Used as an instant zero-dependency fallback until Discord's `message1` asset is cached.
pub fn synthesize_ping_wav_bytes() -> Vec<u8> {
    const SAMPLE_RATE: u32 = 44_100;
    const DURATION_MS: u32 = 290;
    let total_samples = (SAMPLE_RATE * DURATION_MS / 1000) as usize;
    let data_bytes = (total_samples * 2) as u32;

    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    // Two overlapping percussive marimba taps (~105ms apart):
    // Tap 1: warm D#5 / E5 woody pop (~622 Hz) with pitch drop transient
    // Tap 2: crisp A#5 / B5 woody pop (~932 Hz) with warm resonant tail
    let tap2_offset = (SAMPLE_RATE * 105 / 1000) as usize;
    let tau = std::f32::consts::TAU;

    let marimba_tap = |local_t: f32, base_hz: f32, decay_rate: f32, gain: f32| -> f32 {
        if local_t < 0.0 {
            return 0.0;
        }
        let attack = (local_t / 0.0028).min(1.0);
        let body_env = (-local_t * decay_rate).exp();
        let woody_env = (-local_t * 68.0).exp();
        // Subtle pitch bend on initial mallet strike
        let strike_pitch = base_hz * (1.0 + 0.035 * (-local_t * 95.0).exp());
        let fundamental = (tau * strike_pitch * local_t).sin();
        // Marimba overtone (~3.98x fundamental) gives the authentic hollow wood-pop character
        let overtone = (tau * (base_hz * 3.98) * local_t).sin() * 0.24 * woody_env;
        let warm_second = (tau * (base_hz * 2.0) * local_t).sin() * 0.10 * (-local_t * 36.0).exp();
        (fundamental * 0.82 * body_env + overtone + warm_second) * attack * gain
    };

    for i in 0..total_samples {
        let t1 = i as f32 / SAMPLE_RATE as f32;
        let t2 = if i >= tap2_offset {
            (i - tap2_offset) as f32 / SAMPLE_RATE as f32
        } else {
            -1.0
        };

        let s1 = marimba_tap(t1, 622.25, 22.0, 0.56);
        let s2 = marimba_tap(t2, 932.33, 16.5, 0.68);
        let sample = (s1 + s2).clamp(-1.0, 1.0);
        let pcm = (sample * i16::MAX as f32) as i16;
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
            let _ = key.set_string("IconBackgroundColor", "FF1E1F22");
            if let Some(icon_str) = icon_path.to_str() {
                let _ = key.set_string("IconUri", icon_str);
            }
        }
    }
}

/// Removes BuffCord's HKCU AppUserModelID registry key during a full factory reset.
pub fn remove_windows_toast_aumid() {
    #[cfg(target_os = "windows")]
    {
        let reg_path = format!("Software\\Classes\\AppUserModelId\\{APP_USER_MODEL_ID}");
        let _ = windows_registry::CURRENT_USER.remove_tree(&reg_path);
    }
}

/// Plays the cached official Discord default ping sound (or fallback synthesis) asynchronously
/// via Win32 `PlaySoundW`.
#[cfg(target_os = "windows")]
pub fn play_ping_sound() {
    use windows::core::PCWSTR;
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};

    let wav_u16: &[u16] = if let Some(cached) = DISCORD_PING_WAV_U16.get() {
        cached
    } else {
        FALLBACK_PING_WAV_U16.get_or_init(|| wav_bytes_to_u16(&synthesize_ping_wav_bytes()))
    };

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
/// Uses silent toast mode because BuffCord plays the Discord ping sound via `play_ping_sound`.
#[cfg(target_os = "windows")]
pub fn show_ping_toast(title: &str, body: &str, data_dir: &Path) {
    use tauri_winrt_notification::{Duration, IconCrop, Toast};

    let icon_path = data_dir.join("buffcord.ico");
    let mut toast = Toast::new(APP_USER_MODEL_ID)
        .title(title)
        .text1(body)
        .text2("Click BuffCord to jump straight to this message")
        .sound(None)
        .duration(Duration::Short);

    if icon_path.exists() {
        toast = toast.icon(&icon_path, IconCrop::Square, "BuffCord");
    }

    if toast.show().is_err() {
        let _ = Toast::new(Toast::POWERSHELL_APP_ID)
            .title(&format!("BuffCord - {title}"))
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
        assert!(is_valid_wav_bytes(&wav));
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        assert!(wav[44..].iter().any(|&b| b != 0));
    }
}
