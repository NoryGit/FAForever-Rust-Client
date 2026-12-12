//! Notification sound synthesis and Windows API audio playback.
//!
//! Ports `ui/src/features/notifications/notificationSound.ts`.
//!
//! Shipped tones (`soft`, `chime`, `ping`, `alert`) are synthesised as 16-bit
//! PCM from sine partials and exponential envelopes matching the web client's
//! exact frequencies, durations, and gains. The shipped `fafMatch` MP3 and
//! user-imported custom files (`wav`, `mp3`, `ogg`, `flac`, `m4a`) are decoded
//! on Windows via Media Foundation (`Win32_Media_MediaFoundation`) and played
//! asynchronously through `waveOut` (`Win32_Media_Audio`) using the `windows`
//! crate already depended on by `faf-gpui`.

#[cfg(windows)]
use std::collections::HashMap;
#[cfg(windows)]
use std::sync::{Arc, Mutex, OnceLock};

use faf_domain::state::{NotificationKind, NotificationSound, NotificationSoundChoices};

#[cfg(any(windows, test))]
mod tones;
#[cfg(windows)]
use tones::{notification_tone_plan, synthesize_tone_pcm};

/// Bundled classic match-found recording, shared with the web frontend.
#[cfg(windows)]
const FAF_MATCH_MP3: &[u8] =
    include_bytes!("../../../ui/src/features/notifications/assets/match-found.mp3");

/// Which sound a notification kind plays, matching `soundForKind`.
pub fn sound_for_kind(
    kind: NotificationKind,
    choices: &NotificationSoundChoices,
) -> NotificationSound {
    match kind {
        NotificationKind::MatchFound => choices.match_found.clone(),
        NotificationKind::PrivateMessage => choices.private_message.clone(),
        NotificationKind::Mention => choices.mention.clone(),
        NotificationKind::FriendOnline => choices.friend_online.clone(),
        NotificationKind::FriendOffline => choices.friend_offline.clone(),
        NotificationKind::FriendPlaying => choices.friend_playing.clone(),
        NotificationKind::FriendJoinedGame => choices.friend_joined_game.clone(),
        NotificationKind::NewCustomGame => choices.new_custom_game.clone(),
        NotificationKind::GameFull => choices.game_full.clone(),
        NotificationKind::GameLaunched => choices.game_launched.clone(),
        NotificationKind::ReviewReminder => choices.review_reminder.clone(),
        NotificationKind::PartyInvite => choices.party_invite.clone(),
        NotificationKind::DraftTurn => choices.draft_turn.clone(),
        _ => choices.other.clone(),
    }
}

/// Decoded 16-bit signed interleaved PCM buffer ready for `waveOut`.
#[cfg(any(windows, test))]
#[derive(Clone)]
struct DecodedPcm {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<i16>,
}

/// Cache of decoded file sounds (`shipped:fafMatch` and `custom:<name>`).
/// Failed decodes are cached as `None` so missing files are not retried every
/// time a notification arrives.
#[cfg(windows)]
fn decoded_cache() -> &'static Mutex<HashMap<String, Option<Arc<DecodedPcm>>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<DecodedPcm>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Drop cached custom sounds when the stored sound list changes.
pub fn forget_custom_sounds() {
    #[cfg(windows)]
    decoded_cache()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .retain(|key, _| !key.starts_with("custom:"));
}

/// Play a notification sound asynchronously at `volume` (0..=100).
///
/// A no-op for `Silent`, volume 0, missing audio device, or non-Windows.
pub fn play_notification_sound(sound: &NotificationSound, volume: u8) {
    if *sound == NotificationSound::Silent || volume == 0 {
        return;
    }
    #[cfg(windows)]
    {
        let sound = sound.clone();
        std::thread::Builder::new()
            .name("faf-gpui-sound".into())
            .spawn(move || {
                play_on_windows(&sound, volume);
            })
            .ok();
    }
    #[cfg(not(windows))]
    {
        let _ = (sound, volume);
    }
}

#[cfg(windows)]
fn play_on_windows(sound: &NotificationSound, volume: u8) {
    if let Some(plan) = notification_tone_plan(sound) {
        if let Some(pcm) = synthesize_tone_pcm(&plan, volume) {
            play_pcm_waveout(&pcm, 1.0);
        }
        return;
    }
    let level = f64::from(volume.min(100)) / 100.0;
    if level <= 0.0 {
        return;
    }
    let (key, source) = match sound {
        NotificationSound::FafMatch => ("shipped:fafMatch".to_string(), FileSource::BundledMatch),
        NotificationSound::Custom(name) => {
            (format!("custom:{name}"), FileSource::Custom(name.clone()))
        }
        _ => return,
    };
    let pcm = load_or_decode_cached(&key, source);
    if let Some(pcm) = pcm {
        play_pcm_waveout(&pcm, level);
    }
}

#[cfg(windows)]
enum FileSource {
    BundledMatch,
    Custom(String),
}

#[cfg(windows)]
fn load_or_decode_cached(key: &str, source: FileSource) -> Option<Arc<DecodedPcm>> {
    {
        let cache = decoded_cache()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(entry) = cache.get(key) {
            return entry.clone();
        }
    }
    let decoded = match source {
        FileSource::BundledMatch => decode_memory_with_mf(FAF_MATCH_MP3).map(Arc::new),
        FileSource::Custom(name) => faf_app::infra::notification_sounds::sound_path(&name)
            .ok()
            .and_then(|path| decode_file_with_mf(&path))
            .map(Arc::new),
    };
    let mut cache = decoded_cache()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    cache.insert(key.to_string(), decoded.clone());
    decoded
}

/// Decode an in-memory audio buffer (MP3/WAV/etc.) to 16-bit PCM using Windows
/// Media Foundation's Source Reader.
#[cfg(windows)]
fn decode_memory_with_mf(bytes: &[u8]) -> Option<DecodedPcm> {
    use windows::Win32::Media::MediaFoundation::{
        MFCreateMFByteStreamOnStream, MFCreateSourceReaderFromByteStream,
    };
    use windows::Win32::UI::Shell::SHCreateMemStream;

    with_media_foundation(|| unsafe {
        let stream = SHCreateMemStream(Some(bytes))?;
        let byte_stream = MFCreateMFByteStreamOnStream(&stream).ok()?;
        let reader = MFCreateSourceReaderFromByteStream(&byte_stream, None).ok()?;
        read_pcm_from_source_reader(&reader)
    })
}

/// Decode a sound file on disk (`wav`, `mp3`, `ogg`, `flac`, `m4a`) to 16-bit
/// PCM using Windows Media Foundation's Source Reader.
#[cfg(windows)]
fn decode_file_with_mf(path: &std::path::Path) -> Option<DecodedPcm> {
    use windows::core::HSTRING;
    use windows::Win32::Media::MediaFoundation::MFCreateSourceReaderFromURL;

    let url = HSTRING::from(path.as_os_str());
    with_media_foundation(|| unsafe {
        let reader = MFCreateSourceReaderFromURL(&url, None).ok()?;
        read_pcm_from_source_reader(&reader)
    })
}

#[cfg(windows)]
fn with_media_foundation<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    use windows::Win32::Media::MediaFoundation::{
        MFShutdown, MFStartup, MFSTARTUP_LITE, MF_VERSION,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    unsafe {
        let com_ok = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let mf_ok = MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok();
        let result = if mf_ok { f() } else { None };
        if mf_ok {
            let _ = MFShutdown();
        }
        if com_ok {
            CoUninitialize();
        }
        result
    }
}

#[cfg(windows)]
unsafe fn read_pcm_from_source_reader(
    reader: &windows::Win32::Media::MediaFoundation::IMFSourceReader,
) -> Option<DecodedPcm> {
    use windows::Win32::Media::MediaFoundation::{
        IMFMediaType, IMFSample, MFAudioFormat_PCM, MFCreateMediaType, MFMediaType_Audio,
        MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
        MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READERF_ENDOFSTREAM,
        MF_SOURCE_READER_FIRST_AUDIO_STREAM,
    };

    let stream_idx = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    let partial: IMFMediaType = MFCreateMediaType().ok()?;
    partial
        .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
        .ok()?;
    partial.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).ok()?;
    partial.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).ok()?;
    reader
        .SetCurrentMediaType(stream_idx, None, &partial)
        .ok()?;

    let actual = reader.GetCurrentMediaType(stream_idx).ok()?;
    let channels = actual.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS).ok()? as u16;
    let sample_rate = actual.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND).ok()?;
    if channels == 0 || sample_rate == 0 {
        return None;
    }

    // Cap decoded notification audio at 30 seconds so a corrupt or huge file
    // cannot exhaust memory.
    let max_samples = (sample_rate as usize)
        .saturating_mul(channels as usize)
        .saturating_mul(30);
    let mut samples: Vec<i16> = Vec::new();
    loop {
        let mut flags: u32 = 0;
        let mut sample: Option<IMFSample> = None;
        if reader
            .ReadSample(
                stream_idx,
                0,
                None,
                Some(&mut flags),
                None,
                Some(&mut sample),
            )
            .is_err()
        {
            break;
        }
        if let Some(sample) = sample {
            if let Ok(buffer) = sample.ConvertToContiguousBuffer() {
                let mut ptr: *mut u8 = std::ptr::null_mut();
                let mut len: u32 = 0;
                if buffer.Lock(&mut ptr, None, Some(&mut len)).is_ok() {
                    let bytes = std::slice::from_raw_parts(ptr, len as usize);
                    for &pair in bytes.as_chunks::<2>().0 {
                        if samples.len() >= max_samples {
                            break;
                        }
                        samples.push(i16::from_le_bytes(pair));
                    }
                    let _ = buffer.Unlock();
                }
            }
        }
        if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 || samples.len() >= max_samples {
            break;
        }
    }
    (!samples.is_empty()).then_some(DecodedPcm {
        sample_rate,
        channels,
        samples,
    })
}

/// Play 16-bit signed interleaved PCM through the Windows `waveOut` API with
/// linear gain `scale` (0.0..=1.0). Runs on the caller's background audio
/// thread and waits for playback completion before closing the handle.
#[cfg(windows)]
fn play_pcm_waveout(pcm: &DecodedPcm, scale: f64) {
    use std::time::Duration;
    use windows::Win32::Media::Audio::{
        waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutUnprepareHeader, waveOutWrite,
        CALLBACK_NULL, HWAVEOUT, WAVEFORMATEX, WAVEHDR, WAVE_FORMAT_PCM, WAVE_MAPPER, WHDR_DONE,
    };

    if pcm.samples.is_empty() || pcm.channels == 0 || pcm.sample_rate == 0 {
        return;
    }
    let scale = scale.clamp(0.0, 1.0);
    let mut bytes = Vec::with_capacity(pcm.samples.len() * 2);
    for &sample in &pcm.samples {
        let scaled = if (scale - 1.0).abs() < f64::EPSILON {
            sample
        } else {
            (f64::from(sample) * scale)
                .round()
                .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16
        };
        bytes.extend_from_slice(&scaled.to_le_bytes());
    }

    let block_align = pcm.channels.saturating_mul(2);
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: pcm.channels,
        nSamplesPerSec: pcm.sample_rate,
        nAvgBytesPerSec: pcm.sample_rate.saturating_mul(u32::from(block_align)),
        nBlockAlign: block_align,
        wBitsPerSample: 16,
        cbSize: 0,
    };

    // Safety: `bytes` and `hdr` stay pinned on this stack frame until
    // `waveOutUnprepareHeader` and `waveOutClose` return.
    unsafe {
        let mut handle = HWAVEOUT::default();
        if waveOutOpen(
            Some(&mut handle),
            WAVE_MAPPER,
            &format,
            None,
            None,
            CALLBACK_NULL,
        ) != 0
        {
            return;
        }
        let mut hdr = WAVEHDR {
            lpData: windows::core::PSTR(bytes.as_mut_ptr()),
            dwBufferLength: bytes.len() as u32,
            ..Default::default()
        };
        let hdr_size = std::mem::size_of::<WAVEHDR>() as u32;
        if waveOutPrepareHeader(handle, &mut hdr, hdr_size) == 0 {
            if waveOutWrite(handle, &mut hdr, hdr_size) == 0 {
                // Poll until the driver sets WHDR_DONE, bounded by expected
                // playback length plus a small margin.
                let expected_ms = (pcm.samples.len() as u64 * 1000)
                    / (u64::from(pcm.sample_rate) * u64::from(pcm.channels)).max(1);
                let deadline =
                    std::time::Instant::now() + Duration::from_millis(expected_ms + 1500);
                while (hdr.dwFlags & WHDR_DONE) == 0 && std::time::Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(15));
                }
            }
            let _ = waveOutUnprepareHeader(handle, &mut hdr, hdr_size);
        }
        let _ = waveOutClose(handle);
    }
}

#[cfg(test)]
mod tests {
    use super::tones::*;
    use super::*;

    const AUDIBLE: [NotificationSound; 4] = [
        NotificationSound::Soft,
        NotificationSound::Chime,
        NotificationSound::Ping,
        NotificationSound::Alert,
    ];

    #[test]
    fn shipped_tone_plans_match_web_specification() {
        assert!(notification_tone_plan(&NotificationSound::Silent).is_none());
        assert!(notification_tone_plan(&NotificationSound::FafMatch).is_none());
        assert!(notification_tone_plan(&NotificationSound::Custom("horn.wav".into())).is_none());

        for sound in &AUDIBLE {
            let plan = notification_tone_plan(sound).expect("audible tone plan");
            assert!(plan.attack_seconds > 0.0 && plan.attack_seconds < 0.03);
            assert!(plan.peak_gain >= 0.1 && plan.peak_gain <= 0.35);
            assert!(tone_plan_duration(&plan) <= 0.4);
            assert!(!plan.notes.is_empty());
        }

        let chime = notification_tone_plan(&NotificationSound::Chime).unwrap();
        assert_eq!(chime.notes[0].frequency, 523.25);
        assert_eq!(chime.notes[0].duration_seconds, 0.2);
        assert!((tone_peak_gain(&chime, 100) - chime.peak_gain).abs() < 1e-9);
        assert!((tone_peak_gain(&chime, 50) - chime.peak_gain / 2.0).abs() < 1e-9);
        assert_eq!(tone_peak_gain(&chime, 0), 0.0);
    }

    #[test]
    fn synthesizes_non_silent_pcm_for_every_tone_and_none_at_zero_volume() {
        for sound in &AUDIBLE {
            let plan = notification_tone_plan(sound).unwrap();
            assert!(synthesize_tone_pcm(&plan, 0).is_none());
            let pcm = synthesize_tone_pcm(&plan, 70).expect("pcm");
            assert_eq!(pcm.sample_rate, SYNTH_SAMPLE_RATE);
            assert_eq!(pcm.channels, 1);
            assert!(pcm.samples.iter().any(|&s| s.abs() > 100));
        }
    }

    #[test]
    fn sound_for_kind_maps_each_event_and_falls_back_to_other() {
        let choices = NotificationSoundChoices {
            match_found: NotificationSound::Alert,
            private_message: NotificationSound::Ping,
            mention: NotificationSound::Ping,
            friend_online: NotificationSound::Soft,
            friend_offline: NotificationSound::Soft,
            friend_playing: NotificationSound::Soft,
            friend_joined_game: NotificationSound::Ping,
            new_custom_game: NotificationSound::Soft,
            game_full: NotificationSound::Alert,
            game_launched: NotificationSound::Chime,
            review_reminder: NotificationSound::Soft,
            party_invite: NotificationSound::Alert,
            draft_turn: NotificationSound::Alert,
            other: NotificationSound::Silent,
        };
        assert_eq!(
            sound_for_kind(NotificationKind::MatchFound, &choices),
            NotificationSound::Alert
        );
        assert_eq!(
            sound_for_kind(NotificationKind::FriendOnline, &choices),
            NotificationSound::Soft
        );
        assert_eq!(
            sound_for_kind(NotificationKind::Error, &choices),
            NotificationSound::Silent
        );
        assert_eq!(
            sound_for_kind(NotificationKind::ServerNotice, &choices),
            NotificationSound::Silent
        );
    }

    #[cfg(windows)]
    #[test]
    fn bundled_match_found_mp3_decodes_to_pcm() {
        let pcm = decode_memory_with_mf(FAF_MATCH_MP3).expect("Media Foundation decodes MP3");
        assert!(pcm.sample_rate > 0);
        assert!(pcm.channels > 0);
        assert!(!pcm.samples.is_empty());
    }
}
