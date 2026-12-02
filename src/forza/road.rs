// SPDX-License-Identifier: GPL-3.0-only
use crate::audio::HAPTIC_SAMPLE_RATE;
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;
use std::time::Instant;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct RoadTuning {
    pub texture_floor: f32,
    pub texture_knee: f32,
    pub texture_gain: f32,
    pub texture_low_hz: f32,
    pub texture_min_band_hz: f32,
    pub micro_rate_hz: f32,
    pub micro_gain: f32,
    pub minimum_speed_mps: f32,
    pub front_weight: f32,
    pub contact_attack_ms: f32,
    pub contact_release_ms: f32,
    pub strip_spacing_m: f32,
    pub strip_gain: f32,
    pub strip_harmonic_mix: f32,
    pub puddle_gain: f32,
    pub puddle_entry_gain: f32,
    pub puddle_full_speed_mps: f32,
    pub overlap: f32,
    pub suspension_gap_ms: f32,
    pub timestamp_resync_ms: f32,
    pub suspension_min_step_ms: f32,
    pub suspension_baseline_ms: f32,
    pub suspension_threshold_mps: f32,
    pub suspension_rise_fraction: f32,
    pub suspension_body_rejection: f32,
    pub suspension_range_mps: f32,
    pub suspension_rearm_ms: f32,
    pub suspension_decay_ms: f32,
    pub suspension_tail_floor: f32,
    pub suspension_hz: f32,
    pub suspension_gain: f32,
    pub mixer_knee: f32,
    pub duck_threshold: f32,
    pub duck_depth: f32,
    pub duck_attack_ms: f32,
    pub duck_release_ms: f32,
}

impl Default for RoadTuning {
    fn default() -> Self {
        Self {
            texture_floor: 0.015,
            texture_knee: 0.25,
            texture_gain: 0.30,
            texture_low_hz: 32.0,
            texture_min_band_hz: 10.0,
            micro_rate_hz: 32.0,
            micro_gain: 2.3,
            minimum_speed_mps: 0.45,
            front_weight: 0.60,
            contact_attack_ms: 24.0,
            contact_release_ms: 65.0,
            strip_spacing_m: 0.30,
            strip_gain: 0.33,
            strip_harmonic_mix: 0.22,
            puddle_gain: 0.12,
            puddle_entry_gain: 0.18,
            puddle_full_speed_mps: 20.0,
            overlap: 0.82,
            suspension_gap_ms: 55.0,
            timestamp_resync_ms: 165.0,
            suspension_min_step_ms: 4.0,
            suspension_baseline_ms: 120.0,
            suspension_threshold_mps: 0.42,
            suspension_rise_fraction: 0.50,
            suspension_body_rejection: 1.0,
            suspension_range_mps: 1.4,
            suspension_rearm_ms: 85.0,
            suspension_decay_ms: 36.0,
            suspension_tail_floor: 0.02,
            suspension_hz: 37.0,
            suspension_gain: 0.53,
            mixer_knee: 0.72,
            duck_threshold: 0.24,
            duck_depth: 0.58,
            duck_attack_ms: 4.0,
            duck_release_ms: 75.0,
        }
    }
}

impl RoadTuning {
    pub fn validate(self) -> Result<(), String> {
        macro_rules! ranges {
            ($($field:ident: $low:literal ..= $high:literal),+ $(,)?) => {
                $(if !($low..=$high).contains(&self.$field) {
                    return Err(format!("{} must be between {} and {}", stringify!($field), $low, $high));
                })+
            };
        }
        ranges! {
            texture_floor: 0.0..=0.25, texture_knee: 0.01..=3.0,
            texture_gain: 0.0..=1.0, texture_low_hz: 12.0..=75.0, texture_min_band_hz: 5.0..=22.0,
            micro_rate_hz: 0.0..=150.0, micro_gain: 0.0..=5.0,
            minimum_speed_mps: 0.0..=3.0, front_weight: 0.0..=1.0,
            contact_attack_ms: 3.0..=150.0, contact_release_ms: 5.0..=350.0,
            strip_spacing_m: 0.08..=1.2, strip_gain: 0.0..=1.0, strip_harmonic_mix: 0.0..=0.5,
            puddle_gain: 0.0..=1.0, puddle_entry_gain: 0.0..=1.0, puddle_full_speed_mps: 2.0..=65.0,
            overlap: 0.0..=1.0, suspension_gap_ms: 20.0..=150.0, timestamp_resync_ms: 50.0..=250.0,
            suspension_min_step_ms: 1.0..=16.0,
            suspension_baseline_ms: 40.0..=500.0, suspension_threshold_mps: 0.05..=3.0,
            suspension_rise_fraction: 0.1..=1.0, suspension_body_rejection: 0.0..=1.0, suspension_range_mps: 0.1..=5.0,
            suspension_rearm_ms: 30.0..=250.0, suspension_decay_ms: 12.0..=120.0, suspension_tail_floor: 0.002..=0.1,
            suspension_hz: 18.0..=90.0, suspension_gain: 0.0..=1.0,
            mixer_knee: 0.35..=0.95, duck_threshold: 0.05..=0.9, duck_depth: 0.0..=0.9,
            duck_attack_ms: 1.0..=30.0, duck_release_ms: 10.0..=350.0,
        }
        if self.timestamp_resync_ms < self.suspension_gap_ms {
            return Err("timestamp_resync_ms must be at least suspension_gap_ms".into());
        }
        Ok(())
    }
}

pub fn smoothing(elapsed_ms: f32, time_ms: f32) -> f32 {
    1.0 - (-elapsed_ms / time_ms).exp()
}

#[derive(Clone, Copy)]
pub struct RoadInput {
    pub timestamp_ms: u32,
    pub rumble: [f32; 4],
    pub strips: [bool; 4],
    pub puddles: [bool; 4],
    pub travel: Option<[f32; 4]>,
    pub compression: Option<[f32; 4]>,
}

impl RoadInput {
    pub fn basic(self, speed: f32) -> ([f32; 2], f32) {
        let texture = std::array::from_fn(|side| {
            self.rumble[side]
                .abs()
                .max(self.rumble[side + 2].abs())
                .min(1.0)
                * (speed / 8.0).clamp(0.0, 1.0)
        });
        let water = self.puddles.into_iter().filter(|wet| *wet).count() as f32 / 4.0;
        (texture, water)
    }
}

#[derive(Clone, Copy, Default)]
struct Contact {
    baseline: f32,
    residual: f32,
    hit: Option<(Instant, f32)>,
    entry: Option<Instant>,
}

#[derive(Default)]
pub struct RoadEffects {
    previous: Option<(RoadInput, Instant)>,
    contacts: [Contact; 4],
}

#[derive(Clone, Copy, Default)]
struct WheelSignal {
    texture: f32,
    strip: f32,
    water: f32,
    hit: Option<(Instant, f32)>,
}

#[derive(Clone, Copy, Default)]
pub struct RoadSignal {
    wheels: [WheelSignal; 4],
    strip_hz: f32,
    upper_hz: f32,
}

impl RoadEffects {
    pub fn update(&mut self, input: RoadInput, now: Instant, tuning: RoadTuning) {
        let Some((previous, received)) = self.previous else {
            self.previous = Some((input, now));
            return;
        };
        let dt = input.timestamp_ms.wrapping_sub(previous.timestamp_ms);
        if dt == 0 || dt >= (1 << 31) {
            if age_ms(now, received) > tuning.timestamp_resync_ms {
                self.previous = Some((input, now));
                self.contacts = [Contact::default(); 4];
            }
            return;
        }
        self.previous = Some((input, now));

        // A late packet is a new baseline. Differentiating across a gap
        // confuses a whole chassis movement with a single contact event.
        let travel = input.travel.zip(previous.travel);
        let compression = input.compression.zip(previous.compression);
        let rates = travel
            .filter(|_| {
                (tuning.suspension_min_step_ms..=tuning.suspension_gap_ms).contains(&(dt as f32))
            })
            .map(|(current, prior)| {
                std::array::from_fn::<_, 4, _>(|wheel| {
                    (current[wheel] - prior[wheel]) * 1000.0 / dt as f32
                })
            });
        let baseline = smoothing(dt as f32, tuning.suspension_baseline_ms);
        let mut residual = [0.0; 4];
        if let Some(rates) = rates {
            for (wheel, contact) in self.contacts.iter_mut().enumerate() {
                residual[wheel] = rates[wheel] - contact.baseline;
                contact.baseline += (rates[wheel] - contact.baseline) * baseline;
            }
        }

        // Opposed axle/side motion is predominantly pitch or roll. Subtract
        // only its coherent part, and never manufacture a hit on a quiet wheel.
        let opposed = |a: f32, b: f32| {
            if a * b < 0.0 {
                a.signum() * a.abs().min(b.abs())
            } else {
                0.0
            }
        };
        let pitch = opposed(
            (residual[0] + residual[1]) * 0.5,
            (residual[2] + residual[3]) * 0.5,
        );
        let roll = opposed(
            (residual[0] + residual[2]) * 0.5,
            (residual[1] + residual[3]) * 0.5,
        );
        for (wheel, contact) in self.contacts.iter_mut().enumerate() {
            if dt <= tuning.suspension_gap_ms as u32
                && input.puddles[wheel]
                && !previous.puddles[wheel]
                && contact
                    .entry
                    .is_none_or(|at| age_ms(now, at) >= tuning.contact_release_ms)
            {
                contact.entry = Some(now);
            }
            if rates.is_none() {
                contact.baseline = 0.0;
                contact.residual = 0.0;
                continue;
            }
            let pitch_term = if wheel < 2 { pitch } else { -pitch };
            let roll_term = if wheel % 2 == 0 { roll } else { -roll };
            let raw = residual[wheel];
            let local = raw - tuning.suspension_body_rejection * (pitch_term + roll_term);
            let peak = (raw.signum() * local).clamp(0.0, raw.abs());
            let rising = peak - contact.residual;
            contact.residual = peak;
            let rearmed = contact
                .hit
                .is_none_or(|(at, _)| age_ms(now, at) >= tuning.suspension_rearm_ms);
            let compressing =
                compression.is_none_or(|(current, prior)| current[wheel] >= prior[wheel]);
            if rearmed
                && compressing
                && peak > tuning.suspension_threshold_mps
                && rising > tuning.suspension_threshold_mps * tuning.suspension_rise_fraction
            {
                let strength = ((peak - tuning.suspension_threshold_mps)
                    / tuning.suspension_range_mps)
                    .clamp(0.0, 1.0);
                contact.hit = Some((now, strength));
            }
        }
    }

    pub fn signal(
        &self,
        speed: f32,
        now: Instant,
        upper_hz: f32,
        gain: f32,
        tuning: RoadTuning,
    ) -> RoadSignal {
        let Some((input, _)) = self.previous else {
            return RoadSignal::default();
        };
        let moving = speed >= tuning.minimum_speed_mps && speed > 0.0;
        let wet_speed = (speed / tuning.puddle_full_speed_mps).clamp(0.0, 1.0);
        let wheels = std::array::from_fn(|wheel| {
            let contact = self.contacts[wheel];
            let magnitude = (input.rumble[wheel].abs() - tuning.texture_floor).max(0.0);
            let texture = magnitude / (tuning.texture_knee + magnitude);
            let expiry = -tuning.suspension_decay_ms * tuning.suspension_tail_floor.ln();
            let hit = contact.hit.filter(|(at, _)| age_ms(now, *at) < expiry);
            let hit_level = hit.map_or(0.0, |(at, value)| {
                value * (-age_ms(now, at) / tuning.suspension_decay_ms).exp()
            });
            let headroom = 1.0 - tuning.overlap * (texture + hit_level).min(1.0);
            let splash = contact.entry.map_or(0.0, |at| {
                (-age_ms(now, at) / tuning.contact_release_ms).exp()
            });
            let wet = f32::from(u8::from(input.puddles[wheel]));
            let strip = f32::from(u8::from(input.strips[wheel]));
            let rolling_gain = if moving { gain } else { 0.0 };
            WheelSignal {
                texture: rolling_gain * texture * tuning.texture_gain,
                strip: rolling_gain * strip * tuning.strip_gain * headroom,
                water: rolling_gain
                    * wet_speed
                    * headroom
                    * (wet * tuning.puddle_gain + splash * tuning.puddle_entry_gain),
                hit: hit
                    .filter(|_| moving)
                    .map(|(at, strength)| (at, gain * strength * tuning.suspension_gain)),
            }
        });
        RoadSignal {
            wheels,
            strip_hz: (speed / tuning.strip_spacing_m).min(upper_hz),
            upper_hz,
        }
    }
}

fn age_ms(now: Instant, event: Instant) -> f32 {
    now.saturating_duration_since(event).as_secs_f32() * 1000.0
}

impl RoadSignal {
    pub fn levels(&self, now: Instant, tuning: RoadTuning) -> [[f32; 2]; 4] {
        let mut levels = [[0.0; 2]; 4];
        for (index, wheel) in self.wheels.iter().enumerate() {
            let weight = wheel_weight(index, tuning);
            let hit = wheel.hit.map_or(0.0, |(at, level)| {
                level * (-age_ms(now, at) / tuning.suspension_decay_ms).exp()
            });
            for (layer, value) in [wheel.texture, wheel.strip, wheel.water, hit]
                .into_iter()
                .enumerate()
            {
                levels[layer][index % 2] += value * weight;
            }
        }
        levels
    }
}

fn wheel_weight(index: usize, tuning: RoadTuning) -> f32 {
    if index < 2 {
        tuning.front_weight
    } else {
        1.0 - tuning.front_weight
    }
}

struct WheelRenderer {
    rng: u32,
    fast: f32,
    slow: f32,
    wet_noise: f32,
    phase: f32,
    gain: [f32; 3],
    last_hit: Option<Instant>,
    hit: [f32; 2],
    hit_level: f32,
}

impl WheelRenderer {
    fn noise(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng >> 8) as f32 / 8_388_608.0 - 1.0
    }

    fn sample(&mut self, target: WheelSignal, dsp: RoadDsp) -> ([f32; 4], f32) {
        let noise = self.noise();
        let click = if self.noise() < dsp.click_threshold {
            noise.signum() * dsp.micro_gain
        } else {
            0.0
        };
        self.fast += dsp.high * (noise + click - self.fast);
        self.slow += dsp.low * (self.fast - self.slow);
        self.wet_noise += dsp.low * (noise - self.wet_noise);
        self.phase = (self.phase + dsp.strip_step).fract();
        for (gain, target) in self
            .gain
            .iter_mut()
            .zip([target.texture, target.strip, target.water])
        {
            let alpha = if target > *gain {
                dsp.attack
            } else {
                dsp.release
            };
            *gain += alpha * (target - *gain);
        }

        if let Some((at, strength)) = target.hit {
            if self.last_hit != Some(at) {
                self.hit[1] += strength;
                self.hit_level = self.hit_level.max(strength);
                self.last_hit = Some(at);
            }
        }
        let [x, y] = self.hit;
        let [sine, cosine] = dsp.ring;
        self.hit = [cosine * x + sine * y, cosine * y - sine * x];
        self.hit_level *= dsp.decay;
        let angle = TAU * self.phase;
        let channels = [
            self.gain[0] * (self.fast - self.slow) * 2.4,
            self.gain[1]
                * ((1.0 - dsp.strip_harmonic) * angle.sin()
                    + dsp.strip_harmonic * (2.0 * angle).sin()),
            self.gain[2] * self.wet_noise * 2.8,
            x,
        ];
        (channels, self.hit_level)
    }
}

#[derive(Clone, Copy)]
struct RoadDsp {
    high: f32,
    low: f32,
    click_threshold: f32,
    micro_gain: f32,
    strip_step: f32,
    strip_harmonic: f32,
    attack: f32,
    release: f32,
    ring: [f32; 2],
    decay: f32,
}

pub struct RoadRenderer {
    wheels: [WheelRenderer; 4],
    strip_hz: f32,
    upper_hz: f32,
}

impl Default for RoadRenderer {
    fn default() -> Self {
        Self {
            wheels: std::array::from_fn(|index| WheelRenderer {
                rng: 0x9e37_79b9_u32.wrapping_mul(index as u32 + 1),
                fast: 0.0,
                slow: 0.0,
                wet_noise: 0.0,
                phase: index as f32 * 0.21,
                gain: [0.0; 3],
                last_hit: None,
                hit: [0.0; 2],
                hit_level: 0.0,
            }),
            strip_hz: 0.0,
            upper_hz: 90.0,
        }
    }
}

pub struct RoadSample {
    pub layers: [[f32; 2]; 4],
    pub impact: [f32; 2],
}

impl RoadRenderer {
    pub fn samples(
        &mut self,
        signal: RoadSignal,
        tuning: RoadTuning,
        count: usize,
    ) -> impl Iterator<Item = RoadSample> + '_ {
        let per_sample_ms = 1000.0 / HAPTIC_SAMPLE_RATE;
        let attack = smoothing(per_sample_ms, tuning.contact_attack_ms);
        let release = smoothing(per_sample_ms, tuning.contact_release_ms);
        if signal.upper_hz > 0.0 {
            self.upper_hz = signal.upper_hz;
        }
        let decay = 1.0 - smoothing(per_sample_ms, tuning.suspension_decay_ms);
        let (sine, cosine) = (TAU * tuning.suspension_hz / HAPTIC_SAMPLE_RATE).sin_cos();
        let pole = |hz: f32| 1.0 - (-TAU * hz / HAPTIC_SAMPLE_RATE).exp();
        let mut dsp = RoadDsp {
            high: pole(self.upper_hz),
            low: pole(
                tuning
                    .texture_low_hz
                    .min(self.upper_hz - tuning.texture_min_band_hz),
            ),
            click_threshold: 2.0 * tuning.micro_rate_hz / HAPTIC_SAMPLE_RATE - 1.0,
            micro_gain: tuning.micro_gain,
            strip_step: 0.0,
            strip_harmonic: tuning.strip_harmonic_mix,
            attack,
            release,
            ring: [decay * sine, decay * cosine],
            decay,
        };
        (0..count).map(move |_| {
            self.strip_hz += attack * (signal.strip_hz - self.strip_hz);
            dsp.strip_step = self.strip_hz / HAPTIC_SAMPLE_RATE;
            let mut sample = RoadSample {
                layers: [[0.0; 2]; 4],
                impact: [0.0; 2],
            };
            for (index, (wheel, target)) in self.wheels.iter_mut().zip(signal.wheels).enumerate() {
                let (layers, impact) = wheel.sample(target, dsp);
                let side = index % 2;
                let weight = wheel_weight(index, tuning);
                for (sum, value) in sample.layers.iter_mut().zip(layers) {
                    sum[side] += value * weight;
                }
                sample.impact[side] += impact * weight;
            }
            sample
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn suspension_ignores_chassis_transfer_stale_and_reordered_samples() {
        let start = Instant::now();
        let tuning = RoadTuning::default();
        let mut effects = RoadEffects::default();
        let mut submit = |timestamp_ms, received_ms, travel| {
            let now = start + Duration::from_millis(received_ms);
            effects.update(
                RoadInput {
                    timestamp_ms,
                    rumble: [0.0; 4],
                    strips: [false; 4],
                    puddles: [false; 4],
                    travel: Some(travel),
                    compression: None,
                },
                now,
                tuning,
            );
            effects
                .signal(20.0, now, 90.0, 1.0, tuning)
                .levels(now, tuning)[3]
        };
        assert_eq!(submit(0, 0, [0.1; 4]), [0.0; 2]);
        assert_eq!(submit(17, 17, [0.103, 0.103, 0.097, 0.097]), [0.0; 2]);
        assert_eq!(submit(34, 34, [0.125, 0.125, 0.075, 0.075]), [0.0; 2]);
        assert_eq!(submit(30, 40, [0.3, 0.075, 0.075, 0.075]), [0.0; 2]);
        assert_eq!(submit(150, 150, [0.1, 0.1, 0.02, 0.1]), [0.0; 2]);
        let hit = submit(167, 167, [0.1, 0.1, 0.08, 0.1]);
        assert!(hit[0] > 0.0);
        assert_eq!(hit[1], 0.0);
    }

    #[test]
    fn surface_rumble_controls_texture_without_another_speed_gain() {
        let now = Instant::now();
        let tuning = RoadTuning::default();
        let mut effects = RoadEffects::default();
        effects.update(
            RoadInput {
                timestamp_ms: 0,
                rumble: [0.5, 0.0, 0.0, 0.0],
                strips: [false; 4],
                puddles: [false; 4],
                travel: None,
                compression: None,
            },
            now,
            tuning,
        );
        let levels = |speed| {
            effects
                .signal(speed, now, 90.0, 1.0, tuning)
                .levels(now, tuning)[0]
        };
        assert_eq!(levels(0.0), [0.0; 2]);
        assert!(levels(2.0)[0] > 0.0);
        assert_eq!(levels(2.0), levels(55.0));
    }
}
