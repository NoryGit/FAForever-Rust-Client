//! Synthesis for the shipped notification tones, shared by Windows playback and tests.

use std::f64::consts::TAU;

use faf_domain::state::NotificationSound;

use super::DecodedPcm;

/// Sample rate for synthesised tones.
pub(super) const SYNTH_SAMPLE_RATE: u32 = 44_100;
/// Exponential ramp floor matching Web Audio's `0.0001`.
const RAMP_FLOOR: f64 = 0.0001;

/// A harmonic above the note's own frequency.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct TonePartial {
    pub ratio: f64,
    pub gain: f64,
}

/// One note of a tone plan, positioned relative to the start of the sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ToneNote {
    pub frequency: f64,
    pub start_seconds: f64,
    pub duration_seconds: f64,
}

/// Synthesis parameters for a shipped tone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct NotificationTonePlan {
    pub notes: &'static [ToneNote],
    pub attack_seconds: f64,
    pub peak_gain: f64,
    pub partials: &'static [TonePartial],
}

const PARTIALS: &[TonePartial] = &[
    TonePartial {
        ratio: 1.0,
        gain: 1.0,
    },
    TonePartial {
        ratio: 2.0,
        gain: 0.2,
    },
    TonePartial {
        ratio: 3.0,
        gain: 0.06,
    },
];

const BRIGHT_PARTIALS: &[TonePartial] = &[
    TonePartial {
        ratio: 1.0,
        gain: 1.0,
    },
    TonePartial {
        ratio: 2.0,
        gain: 0.12,
    },
];

const SOFT_PLAN: NotificationTonePlan = NotificationTonePlan {
    notes: &[ToneNote {
        frequency: 392.0,
        start_seconds: 0.0,
        duration_seconds: 0.16,
    }],
    attack_seconds: 0.02,
    peak_gain: 0.12,
    partials: PARTIALS,
};

const CHIME_PLAN: NotificationTonePlan = NotificationTonePlan {
    notes: &[ToneNote {
        frequency: 523.25,
        start_seconds: 0.0,
        duration_seconds: 0.2,
    }],
    attack_seconds: 0.014,
    peak_gain: 0.22,
    partials: PARTIALS,
};

const PING_PLAN: NotificationTonePlan = NotificationTonePlan {
    notes: &[ToneNote {
        frequency: 880.0,
        start_seconds: 0.0,
        duration_seconds: 0.12,
    }],
    attack_seconds: 0.008,
    peak_gain: 0.18,
    partials: BRIGHT_PARTIALS,
};

const ALERT_PLAN: NotificationTonePlan = NotificationTonePlan {
    notes: &[
        ToneNote {
            frequency: 659.25,
            start_seconds: 0.0,
            duration_seconds: 0.14,
        },
        ToneNote {
            frequency: 987.77,
            start_seconds: 0.13,
            duration_seconds: 0.22,
        },
    ],
    attack_seconds: 0.012,
    peak_gain: 0.3,
    partials: PARTIALS,
};

/// Synthesis plan for a shipped tone, or `None` for `Silent`, `FafMatch`, and
/// custom files.
pub(super) fn notification_tone_plan(sound: &NotificationSound) -> Option<NotificationTonePlan> {
    match sound {
        NotificationSound::Soft => Some(SOFT_PLAN),
        NotificationSound::Chime => Some(CHIME_PLAN),
        NotificationSound::Ping => Some(PING_PLAN),
        NotificationSound::Alert => Some(ALERT_PLAN),
        NotificationSound::Silent | NotificationSound::FafMatch | NotificationSound::Custom(_) => {
            None
        }
    }
}

/// Total duration in seconds of a tone plan.
pub(super) fn tone_plan_duration(plan: &NotificationTonePlan) -> f64 {
    plan.notes
        .iter()
        .map(|n| n.start_seconds + n.duration_seconds)
        .fold(0.0_f64, f64::max)
}

/// Peak linear amplitude for `plan` at `volume` (0..=100).
pub(super) fn tone_peak_gain(plan: &NotificationTonePlan, volume: u8) -> f64 {
    plan.peak_gain * f64::from(volume.min(100)) / 100.0
}

/// Render a tone plan into 16-bit mono PCM at `SYNTH_SAMPLE_RATE`.
pub(super) fn synthesize_tone_pcm(plan: &NotificationTonePlan, volume: u8) -> Option<DecodedPcm> {
    let peak = tone_peak_gain(plan, volume);
    if peak <= 0.0 {
        return None;
    }
    let total_seconds = tone_plan_duration(plan);
    let total_samples = (total_seconds * f64::from(SYNTH_SAMPLE_RATE)).ceil() as usize;
    if total_samples == 0 {
        return None;
    }
    let mut mix = vec![0.0_f64; total_samples];
    for note in plan.notes {
        let start_idx = (note.start_seconds * f64::from(SYNTH_SAMPLE_RATE)).round() as usize;
        let note_len = (note.duration_seconds * f64::from(SYNTH_SAMPLE_RATE)).ceil() as usize;
        let attack = plan.attack_seconds.min(note.duration_seconds).max(1e-6);
        let decay = (note.duration_seconds - attack).max(1e-6);

        for i in 0..note_len {
            let idx = start_idx + i;
            if idx >= total_samples {
                break;
            }
            let t = i as f64 / f64::from(SYNTH_SAMPLE_RATE);
            // Exponential attack and decay matching Web Audio's
            // `exponentialRampToValueAtTime(peak, start + attack)` and
            // `exponentialRampToValueAtTime(0.0001, end)`.
            let env = if t < attack {
                RAMP_FLOOR * (peak / RAMP_FLOOR).powf(t / attack)
            } else {
                let dt = (t - attack).min(decay);
                peak * (RAMP_FLOOR / peak).powf(dt / decay)
            };
            let mut sum = 0.0_f64;
            for partial in plan.partials {
                sum += partial.gain * (TAU * note.frequency * partial.ratio * t).sin();
            }
            mix[idx] += env * sum;
        }
    }
    let samples = mix
        .into_iter()
        .map(|s| (s.clamp(-1.0, 1.0) * f64::from(i16::MAX)).round() as i16)
        .collect();
    Some(DecodedPcm {
        sample_rate: SYNTH_SAMPLE_RATE,
        channels: 1,
        samples,
    })
}
