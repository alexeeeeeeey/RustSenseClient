// SPDX-License-Identifier: GPL-3.0-only
use crate::audio::HAPTIC_SAMPLE_RATE;
use std::f32::consts::TAU;
use std::time::Instant;

const CRANK_RADIUS_M: f32 = 0.043;
const ROD_LENGTH_M: f32 = 0.145;
const RECIPROCATING_MASS_KG: f32 = 0.45;
const REFERENCE_FORCE_N: f32 = 4_000.0;
const REFERENCE_TORQUE_NM: f32 = 350.0;
const MAX_TORQUE_NM: f32 = 2.0 * REFERENCE_TORQUE_NM;
const LOAD_RELEASE_SECS: f32 = 0.12;

#[derive(Clone, Copy)]
pub struct EngineInput {
    pub rpm: f32,
    pub cylinders: u8,
    pub torque: f32,
    pub throttle: f32,
}

#[derive(Default)]
pub struct EngineLoad {
    previous: Option<(Instant, f32)>,
}

impl EngineLoad {
    pub fn update(&mut self, input: EngineInput, now: Instant) {
        if input.rpm <= 0.0 {
            self.previous = None;
            return;
        }
        let target = input.torque.clamp(0.0, MAX_TORQUE_NM);
        let torque = match self.previous {
            Some((at, previous)) => {
                let elapsed = now.saturating_duration_since(at).as_secs_f32();
                let remaining = (-elapsed / LOAD_RELEASE_SECS).exp();
                target + (previous - target).max(0.0) * remaining
            }
            None => target,
        };
        self.previous = Some((now, torque));
    }

    pub fn apply(&self, mut input: EngineInput) -> EngineInput {
        if let Some((_, torque)) = self.previous {
            input.torque = torque;
        }
        input
    }
}

#[derive(Default, Clone, Copy)]
pub struct EngineSignal {
    crank_hz: f32,
    firing_hz: f32,
    inertia: [f32; 2],
    combustion: [f32; 3],
}

impl EngineSignal {
    pub fn new(input: EngineInput, gain: f32) -> Self {
        let crank_hz = input.rpm.clamp(0.0, 20_000.0) / 60.0;
        if crank_hz == 0.0 {
            return Self::default();
        }
        let cylinders = f32::from(input.cylinders.clamp(1, 16));
        let firing_hz = crank_hz * cylinders / 2.0;
        let omega = TAU * crank_hz;
        let load = input.torque.clamp(0.0, MAX_TORQUE_NM) / REFERENCE_TORQUE_NM;
        let throttle = input.throttle.clamp(0.0, 1.0);

        // Transfer to the grips is a generic low-pass. Frequencies at Nyquist
        // and above are excluded before the signal is sampled.
        let response = |hz: f32| {
            let antialias = (1.0 - hz / (HAPTIC_SAMPLE_RATE / 2.0)).clamp(0.0, 1.0);
            antialias / (1.0 + (hz / 170.0).powi(2))
        };
        // Estimate residual forces from slider-crank acceleration.
        let force = cylinders * RECIPROCATING_MASS_KG * CRANK_RADIUS_M * omega.powi(2);
        let inertia_gain = gain * force / REFERENCE_FORCE_N;
        let inertia = [
            inertia_gain * 0.04 * response(crank_hz),
            inertia_gain * 0.12 * (CRANK_RADIUS_M / ROD_LENGTH_M) * response(2.0 * crank_hz),
        ];
        // First three Fourier terms of a repeating, zero-mean firing pulse.
        let combustion_gain = gain * (0.10 + 0.32 * load + 0.12 * throttle);
        let mut combustion = [1.0, 0.50, 0.22];
        for (index, harmonic) in combustion.iter_mut().enumerate() {
            *harmonic *= combustion_gain * response(firing_hz * (index + 1) as f32);
        }
        Self {
            crank_hz,
            firing_hz,
            inertia,
            combustion,
        }
    }

    fn sample(self, crank: f32, firing: f32) -> f32 {
        let mut value = self.inertia[0] * crank.cos() + self.inertia[1] * (2.0 * crank).cos();
        for (index, gain) in self.combustion.into_iter().enumerate() {
            value += gain * (firing * (index + 1) as f32).cos();
        }
        value
    }

    pub fn with_frequency_scale(mut self, percent: f32) -> Self {
        let scale = percent.clamp(40.0, 100.0) / 100.0;
        self.crank_hz *= scale;
        self.firing_hz *= scale;
        self
    }

    pub fn rumble_strength(self) -> f32 {
        self.inertia
            .into_iter()
            .chain(self.combustion)
            .map(|amplitude| amplitude.powi(2))
            .sum::<f32>()
            .sqrt()
    }
}

#[derive(Default)]
pub struct EngineRenderer {
    crank: f32,
    firing: f32,
    previous: Option<EngineSignal>,
}

impl EngineRenderer {
    pub fn samples(
        &mut self,
        signal: EngineSignal,
        samples: usize,
    ) -> impl Iterator<Item = f32> + '_ {
        let last = self.previous.replace(signal).unwrap_or(signal);
        let step = TAU / HAPTIC_SAMPLE_RATE;
        (0..samples).map(move |index| {
            let mix = (index + 1) as f32 / samples as f32;
            let blend = |from: f32, to: f32| from + (to - from) * mix;
            let level = blend(
                last.sample(self.crank, self.firing),
                signal.sample(self.crank, self.firing),
            );
            self.crank = (self.crank + step * blend(last.crank_hz, signal.crank_hz)) % TAU;
            self.firing = (self.firing + step * blend(last.firing_hz, signal.firing_hz)) % TAU;
            level
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_stroke_frequency_and_combustion_follow_cylinders_and_load() {
        let input = EngineInput {
            rpm: 3_000.0,
            cylinders: 4,
            torque: 0.0,
            throttle: 0.0,
        };
        let idle_load = EngineSignal::new(input, 1.0);
        let loaded = EngineSignal::new(
            EngineInput {
                torque: 350.0,
                ..input
            },
            1.0,
        );
        let six_cylinders = EngineSignal::new(
            EngineInput {
                cylinders: 6,
                ..input
            },
            1.0,
        );
        assert_eq!((loaded.crank_hz, loaded.firing_hz), (50.0, 100.0));
        assert_eq!(six_cylinders.firing_hz, 150.0);
        assert!(loaded.combustion[0] > 4.0 * idle_load.combustion[0]);
        assert_eq!(loaded.inertia, idle_load.inertia);
    }

    #[test]
    fn frequency_scale_preserves_harmonic_ratios_and_strength() {
        let input = EngineInput {
            rpm: 3_000.0,
            cylinders: 4,
            torque: 350.0,
            throttle: 0.6,
        };
        let base = EngineSignal::new(input, 1.0);
        let lowered = base.with_frequency_scale(75.0);
        assert_eq!((lowered.crank_hz, lowered.firing_hz), (37.5, 75.0));
        assert_eq!(lowered.inertia, base.inertia);
        assert_eq!(lowered.combustion, base.combustion);
        assert_eq!(base.with_frequency_scale(100.0).firing_hz, base.firing_hz);
    }

    #[test]
    fn pcm_keeps_phase_between_reports_and_stops_at_zero_rpm() {
        let input = EngineInput {
            rpm: 900.0,
            cylinders: 4,
            torque: 0.0,
            throttle: 0.0,
        };
        let mut renderer = EngineRenderer::default();
        let signal = EngineSignal::new(input, 1.0);
        let first: Vec<_> = renderer.samples(signal, 32).collect();
        let second: Vec<_> = renderer.samples(signal, 32).collect();
        assert_ne!(first, second);
        assert!(first.iter().any(|&sample| sample != 0.0));
        let stopped = EngineSignal::new(EngineInput { rpm: 0.0, ..input }, 1.0);
        assert_eq!(renderer.samples(stopped, 32).last(), Some(0.0));
        assert!(renderer.samples(stopped, 32).all(|sample| sample == 0.0));
    }
}
