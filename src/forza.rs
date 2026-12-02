// SPDX-License-Identifier: GPL-3.0-only
mod dynamics;
mod effects;
mod engine;
mod profile;
mod road;

use dynamics::DynamicsInput;
use effects::Effects;
pub use effects::{Feedback, HapticRenderer};
use engine::EngineInput;
pub use profile::Profile;
use road::RoadInput;
use serde::{Deserialize, Serialize};
use std::io::{self, ErrorKind};
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const PACKET_BYTES: usize = 324;
const TELEMETRY_TIMEOUT: Duration = Duration::from_millis(250);

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Network {
    udp_host: IpAddr,
    udp_port: u16,
}

impl Default for Network {
    fn default() -> Self {
        Self {
            udp_host: "127.0.0.1".parse().unwrap(),
            udp_port: 5310,
        }
    }
}

impl Network {
    pub fn validate(&self) -> Result<(), String> {
        if self.udp_port == 0 {
            return Err("The telemetry port must be between 1 and 65535".into());
        }
        Ok(())
    }

    fn address(&self) -> SocketAddr {
        SocketAddr::new(self.udp_host, self.udp_port)
    }
}

pub struct Receiver {
    socket: UdpSocket,
    network: Network,
    profile: Profile,
    last: Option<(Instant, Driving)>,
    effects: Effects,
}

impl Receiver {
    pub fn bind(network: Network, profile: Profile) -> Result<Self, String> {
        let address = network.address();
        let socket = UdpSocket::bind(address)
            .map_err(|error| format!("Forza Data Out UDP {address}: {error}"))?;
        socket
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            socket,
            network,
            profile,
            last: None,
            effects: Effects::default(),
        })
    }

    pub fn configure(
        slot: &mut Option<Self>,
        config: Option<(Network, Profile)>,
    ) -> Result<(), String> {
        match config {
            Some((network, profile)) => {
                if let Some(current) = slot
                    .as_mut()
                    .filter(|current| current.network.address() == network.address())
                {
                    current.network = network;
                    current.profile = profile;
                } else {
                    *slot = Some(Self::bind(network, profile)?);
                }
            }
            None => *slot = None,
        }
        Ok(())
    }

    pub fn poll(&mut self, now: Instant) -> io::Result<Option<Feedback>> {
        // The extra byte lets us detect truncation on Unix.
        let mut packet = [0; PACKET_BYTES + 1];
        for _ in 0..32 {
            match self.socket.recv(&mut packet) {
                Ok(323 | PACKET_BYTES) => {
                    let Ok(driving) = decode(&packet) else {
                        continue;
                    };
                    if let Some(data) = driving {
                        self.effects.update(data, now, self.profile.road_tuning);
                        self.last = Some((now, data));
                    } else if self.last.take().is_some() {
                        self.effects = Effects::default();
                    }
                }
                Ok(_) => continue,
                Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                #[cfg(windows)]
                Err(error) if error.raw_os_error() == Some(10040) => continue,
                Err(error) => return Err(error),
            }
        }
        if let Some((received, data)) = self.last {
            if now.duration_since(received) < TELEMETRY_TIMEOUT {
                return Ok(Some(self.effects.feedback(data, &self.profile, now)));
            }
            self.last = None;
            self.effects = Effects::default();
        }
        Ok(None)
    }
}

#[derive(Clone, Copy)]
struct Driving {
    engine: EngineInput,
    rpm: f32,
    speed: f32,
    road: RoadInput,
    gear: u8,
    slip: f32,
    dynamics: DynamicsInput,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewEffect {
    Grips,
    Engine,
    Redline,
    Road,
    Slip,
    GearShift,
    Brake,
    Lightbar,
    GearLeds,
}

pub struct Preview {
    effect: PreviewEffect,
    profile: Profile,
    effects: Effects,
    started: Instant,
}

impl Preview {
    pub fn new(effect: PreviewEffect, mut profile: Profile, now: Instant) -> Self {
        use PreviewEffect::*;
        profile.enable_body_haptics =
            matches!(effect, Grips | Engine | Redline | Road | Slip | GearShift);
        if effect != Grips {
            profile.enable_engine_haptics = effect == Engine;
            profile.enable_grip_redline_haptics = effect == Redline;
            profile.enable_road_haptics = effect == Road;
            profile.enable_slip_haptics = effect == Slip;
            profile.enable_grip_gear_shift_haptics = effect == GearShift;
        }
        profile.enable_brake_resistance = effect == Brake;
        profile.enable_tachometer_lightbar = effect == Lightbar;
        profile.enable_gear_player_leds = effect == GearLeds;
        let mut preview = Self {
            effect,
            profile,
            effects: Effects::default(),
            started: now,
        };
        let mut initial = preview.sample(0.0);
        initial.gear = 1;
        preview
            .effects
            .update(initial, now, preview.profile.road_tuning);
        preview
    }

    fn sample(&self, progress: f32) -> Driving {
        let rpm = match self.effect {
            PreviewEffect::Redline => 0.96,
            PreviewEffect::Lightbar => progress,
            PreviewEffect::Grips => 0.35 + progress * 0.60,
            _ => 0.35 + progress * 0.45,
        };
        let gear = if self.effect == PreviewEffect::GearLeds {
            let max_gear = self.profile.gear_leds_max_gear.clamp(1.0, 5.0).round() as u8;
            (1 + (progress * f32::from(max_gear)) as u8).min(max_gear)
        } else {
            2 + (progress * 3.0) as u8
        };
        let strips = [progress > 0.2 && progress < 0.5, false, false, false];
        let puddles = [false, progress > 0.55 && progress < 0.85, false, false];
        let travel = |start: f32| {
            let position = (progress - start) / 0.015;
            0.055 * (1.0 - (position - 1.0).abs()).max(0.0)
        };
        let suspension = matches!(self.effect, PreviewEffect::Road | PreviewEffect::Grips)
            .then(|| [travel(0.23), travel(0.63), 0.0, 0.0]);
        let mut dynamics = DynamicsInput::default();
        let mut torque = 0.0;
        if matches!(self.effect, PreviewEffect::Slip | PreviewEffect::Grips) {
            let slip = if progress < 0.66 {
                (progress * 5.0).min(1.7)
            } else {
                0.0
            };
            dynamics.drivetrain = Some(1);
            dynamics.slip_angle = [0.0, 0.0, slip, slip * 0.64];
            dynamics.combined = dynamics.slip_angle;
            dynamics.wheel_speed = [61.0, 61.0, 80.0, 75.0];
        }
        if matches!(self.effect, PreviewEffect::GearShift | PreviewEffect::Grips) {
            let shift = (progress * 3.0).fract();
            torque = if shift < 0.17 && progress > 0.17 {
                10.0
            } else {
                440.0
            };
            dynamics.clutch = if torque < 100.0 { 0.9 } else { 0.0 };
        }
        Driving {
            engine: EngineInput {
                rpm: rpm * 8_000.0,
                cylinders: 4,
                torque,
                throttle: 0.8,
            },
            rpm,
            speed: 20.0,
            road: RoadInput {
                timestamp_ms: (progress * 1600.0) as u32,
                rumble: [0.75, 0.45, 0.55, 0.35],
                strips,
                puddles,
                travel: suspension,
                compression: None,
            },
            gear,
            slip: 0.9,
            dynamics,
        }
    }

    pub fn feedback(&mut self, now: Instant) -> Option<Feedback> {
        let elapsed = now.duration_since(self.started).as_secs_f32();
        if elapsed >= 1.6 {
            return None;
        }
        let data = self.sample(elapsed / 1.6);
        self.effects.update(data, now, self.profile.road_tuning);
        Some(self.effects.feedback(data, &self.profile, now))
    }
}

// FH6 inserts 12 bytes after NumCylinders. PositionX starts at byte 244.
fn decode(packet: &[u8; PACKET_BYTES + 1]) -> Result<Option<Driving>, ()> {
    let read = |offset| {
        let value = f32::from_le_bytes(packet[offset..offset + 4].try_into().unwrap());
        value
            .is_finite()
            .then_some(value.clamp(-100_000.0, 100_000.0))
            .ok_or(())
    };
    let word = |offset| u32::from_le_bytes(packet[offset..offset + 4].try_into().unwrap());
    let wheels = |offset| -> Result<[f32; 4], ()> {
        Ok([
            read(offset)?,
            read(offset + 4)?,
            read(offset + 8)?,
            read(offset + 12)?,
        ])
    };
    let peak = |values: [f32; 4]| values.into_iter().map(f32::abs).fold(0.0, f32::max);
    match word(0) {
        0 => return Ok(None),
        1 => {}
        _ => return Err(()),
    }
    let speed = read(256)?.clamp(0.0, 150.0);
    let wheel_flags = |offset| std::array::from_fn(|wheel| word(offset + wheel * 4) != 0);
    let rpm = read(16)?;
    let combined = wheels(180)?;
    let pedal = |offset: usize| f32::from(packet[offset]) / 255.0;
    let drivetrain = word(224);
    let cylinders = match word(228) {
        count @ 1..=16 => count as u8,
        _ => 4,
    };
    Ok(Some(Driving {
        engine: EngineInput {
            rpm,
            cylinders,
            torque: read(264).unwrap_or(0.0),
            throttle: pedal(315),
        },
        rpm: (rpm / read(8)?.max(1.0)).clamp(0.0, 1.0),
        speed,
        road: RoadInput {
            timestamp_ms: word(4),
            rumble: wheels(148)?,
            strips: wheel_flags(116),
            puddles: wheel_flags(132),
            travel: wheels(196).ok(),
            compression: wheels(68).ok(),
        },
        gear: packet[319],
        slip: peak(combined),
        dynamics: DynamicsInput {
            combined,
            slip_ratio: wheels(84).unwrap_or_default(),
            slip_angle: wheels(164).unwrap_or_default(),
            wheel_speed: wheels(100).unwrap_or_default(),
            drivetrain: (drivetrain <= 2).then_some(drivetrain),
            brake: pedal(316).max(pedal(318)),
            clutch: pedal(317),
            steer: (f32::from(packet[320] as i8) / 127.0).clamp(-1.0, 1.0),
            acceleration_z: read(28).unwrap_or_default(),
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::AudioFrame;

    fn driving_packet() -> [u8; PACKET_BYTES] {
        let mut packet = [0; PACKET_BYTES];
        packet[0] = 1;
        for (offset, value) in [
            (8, 8_000.0f32),
            (16, 5_000.0),
            (180, 1.2),
            (148, 0.8),
            (256, 20.0),
            (264, 325.0),
        ] {
            packet[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        packet[315] = 240;
        packet[316] = 200;
        packet[228] = 6;
        packet
    }

    #[test]
    fn loopback_driving_packets_produce_feedback_and_expire() {
        let mut receiver = Receiver::bind(
            Network {
                udp_port: 0,
                ..Network::default()
            },
            Profile {
                engine_haptics_simulation: false,
                road_haptics_simulation: false,
                ..Profile::default()
            },
        )
        .unwrap();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = receiver.socket.local_addr().unwrap();
        let now = Instant::now();
        let mut packet = driving_packet();
        sender.send_to(&packet[..311], address).unwrap();
        assert!(receiver.poll(now).unwrap().is_none());
        sender.send_to(&packet, address).unwrap();
        let feedback = receiver.poll(now).unwrap().unwrap();
        let engine = receiver.last.unwrap().1.engine;
        assert_eq!(
            (engine.rpm, engine.cylinders, engine.torque),
            (5_000.0, 6, 325.0)
        );
        assert_eq!(engine.throttle, 240.0 / 255.0);
        let output = feedback.output(false);
        assert_eq!(output[0], 0x0f);
        assert_eq!(output[10], 0x05);
        assert_eq!(output[21], 0x21);
        assert_ne!(&output[44..47], &[0; 3]);
        assert!(output[3] > output[2]);
        let mut frame = AudioFrame::default();
        HapticRenderer::default().render(feedback, &mut frame);
        assert!(frame.haptics.chunks_exact(2).any(|pair| pair[0] != pair[1]));

        receiver.profile.engine_haptics_simulation = true;
        let simulation = receiver.poll(now).unwrap().unwrap();
        let mut simulated = AudioFrame::default();
        HapticRenderer::default().render(simulation, &mut simulated);
        assert_ne!(simulated.haptics, frame.haptics);
        assert!(simulated
            .haptics
            .chunks_exact(2)
            .any(|pair| pair[0] != pair[1]));
        packet[264..268].copy_from_slice(&0.0_f32.to_le_bytes());
        sender.send_to(&packet, address).unwrap();
        let unloaded = receiver
            .poll(now + Duration::from_millis(100))
            .unwrap()
            .unwrap();
        assert!(simulation.output(false)[2] > unloaded.output(false)[2]);

        let expired = now + Duration::from_millis(100) + TELEMETRY_TIMEOUT;
        assert!(receiver.poll(expired).unwrap().is_none());

        sender.send_to(&packet, address).unwrap();
        assert!(receiver.poll(expired).unwrap().is_some());
        packet[0] = 0;
        sender.send_to(&packet, address).unwrap();
        assert!(receiver.poll(expired).unwrap().is_none());
    }

    #[test]
    fn engine_simulation_rides_through_a_brief_torque_cut() {
        let profile = Profile {
            enable_road_haptics: false,
            enable_slip_haptics: false,
            enable_grip_gear_shift_haptics: false,
            enable_grip_redline_haptics: false,
            ..Profile::default()
        };
        let mut packet = [0; PACKET_BYTES + 1];
        packet[..PACKET_BYTES].copy_from_slice(&driving_packet());
        let mut driving = decode(&packet).unwrap().unwrap();
        driving.speed = 0.0;
        driving.engine.rpm = 3_000.0;
        driving.engine.cylinders = 4;
        let start = Instant::now();
        let mut effects = Effects::default();
        let mut strength = |data, millis| {
            let now = start + Duration::from_millis(millis);
            effects.update(data, now, profile.road_tuning);
            let feedback = effects.feedback(data, &profile, now);
            let mut frame = AudioFrame::default();
            let mut renderer = HapticRenderer::default();
            let energy: f32 = (0..10)
                .flat_map(|_| renderer.mix(Some(feedback), &mut frame))
                .map(|pair| pair[0].powi(2))
                .sum();
            (energy.sqrt(), f32::from(feedback.output(false)[2]))
        };

        let loaded = strength(driving, 0);
        driving.engine.torque = 0.0;
        let brief_cut = strength(driving, 17);
        let sustained_cut = strength(driving, 500);
        assert!(brief_cut.0 > 0.85 * loaded.0 && brief_cut.1 > 0.85 * loaded.1);
        assert!(sustained_cut.0 < 0.75 * loaded.0 && sustained_cut.1 < 0.75 * loaded.1);

        driving.engine.rpm = 0.0;
        assert_eq!(strength(driving, 517), (0.0, 0.0));
    }

    #[test]
    fn held_engine_rpm_keeps_bluetooth_pcm_non_silent() {
        let profile = Profile {
            enable_grip_redline_haptics: false,
            ..Profile::default()
        };
        let mut packet = [0; PACKET_BYTES + 1];
        packet[..PACKET_BYTES].copy_from_slice(&driving_packet());
        let mut driving = decode(&packet).unwrap().unwrap();
        driving.speed = 0.0;
        driving.engine.torque = 0.0;
        driving.engine.throttle = 0.25;
        let now = Instant::now();
        let mut effects = Effects::default();
        for rpm in [1_000.0, 3_000.0, 6_500.0] {
            for cylinders in [4, 8, 12] {
                driving.engine.rpm = rpm;
                driving.engine.cylinders = cylinders;
                driving.rpm = rpm / 8_000.0;
                effects.update(driving, now, profile.road_tuning);
                let feedback = effects.feedback(driving, &profile, now);
                let mut renderer = HapticRenderer::default();
                for block in 0..300 {
                    let mut frame = AudioFrame::default();
                    renderer.render(feedback, &mut frame);
                    assert!(
                        frame.haptics.iter().any(|&sample| sample != 0),
                        "silent block {block} at {rpm} RPM with {cylinders} cylinders"
                    );
                }
            }
        }
    }

    #[test]
    fn surface_simulation_preserves_wheel_side_and_decays_transients() {
        let profile = Profile {
            road_haptics_simulation: true,
            enable_engine_haptics: false,
            enable_grip_redline_haptics: false,
            enable_grip_gear_shift_haptics: false,
            enable_slip_haptics: false,
            ..Profile::default()
        };
        let mut receiver = Receiver::bind(
            Network {
                udp_port: 0,
                ..Network::default()
            },
            profile,
        )
        .unwrap();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = receiver.socket.local_addr().unwrap();
        let start = Instant::now();
        let mut packet = driving_packet();
        packet[148..152].fill(0);
        let mut sample = |packet: &mut [u8; PACKET_BYTES], ms: u32| {
            packet[4..8].copy_from_slice(&ms.to_le_bytes());
            sender.send_to(packet, address).unwrap();
            receiver
                .poll(start + Duration::from_millis(u64::from(ms)))
                .unwrap()
                .unwrap()
        };
        assert_eq!(sample(&mut packet, 0).output(false)[2..4], [0, 0]);

        packet[116] = 1;
        let strip = sample(&mut packet, 17);
        let wired = strip.output(false);
        assert_eq!(wired[2], 0);
        assert!(wired[3] > 0);
        let mut frame = AudioFrame::default();
        HapticRenderer::default().render(strip, &mut frame);
        assert!(frame.haptics.chunks_exact(2).all(|pair| pair[1] == 0));
        assert!(frame.haptics.iter().any(|&value| value != 0));

        packet[116] = 0;
        packet[136] = 1;
        let splash = sample(&mut packet, 34).output(false);
        assert_eq!(splash[3], 0);
        assert!(splash[2] > sample(&mut packet, 154).output(false)[2]);

        packet[136] = 0;
        packet[204..208].copy_from_slice(&0.06_f32.to_le_bytes());
        let bump = sample(&mut packet, 171).output(false);
        assert!(bump[3] > sample(&mut packet, 255).output(false)[3]);

        packet[256..260].fill(0);
        packet[116] = 1;
        packet[136] = 1;
        assert_eq!(sample(&mut packet, 272).output(false)[2..4], [0, 0]);
    }

    #[test]
    fn l2_has_a_fixed_resistance_ramp_and_r2_is_released() {
        let mut profile = Profile::default();
        let now = Instant::now();
        let effects = Effects::default();
        let mut packet = [0; PACKET_BYTES + 1];
        packet[..PACKET_BYTES].copy_from_slice(&driving_packet());
        let ramp = crate::report::trigger_resistance([1, 1, 2, 2, 2, 3, 3, 3, 4, 4]);
        for pedal in [0, 40, 128, 255] {
            packet[315] = pedal;
            packet[316] = pedal;
            let data = decode(&packet).unwrap().unwrap();
            let output = effects.feedback(data, &profile, now).output(false);
            assert_eq!(output[10], 0x05);
            assert_eq!(output[21..32], ramp);
        }

        profile.enable_brake_resistance = false;
        let data = decode(&packet).unwrap().unwrap();
        assert_eq!(
            effects.feedback(data, &profile, now).output(false)[21],
            0x05
        );
    }

    #[test]
    fn preview_uses_selected_effect_settings_and_expires() {
        let now = Instant::now();
        let profile = Profile {
            enable_engine_haptics: false,
            engine_haptics_simulation: false,
            engine_haptics_max_hz: 40.0,
            ..Profile::default()
        };
        let mut engine = Preview::new(PreviewEffect::Engine, profile, now);
        let at = now + Duration::from_millis(800);
        let feedback = engine.feedback(at).unwrap();
        let output = feedback.output(false);
        assert!(output[2] > 0 && output[2] == output[3]);
        assert_eq!(output[1], 0);
        assert_eq!((output[10], output[21]), (0x05, 0x05));
        assert!(engine.feedback(now + Duration::from_secs(2)).is_none());

        let profile = Profile {
            engine_haptics_max_hz: 90.0,
            engine_haptics_simulation: false,
            ..Profile::default()
        };
        let mut brighter_engine = Preview::new(PreviewEffect::Engine, profile, now);
        let mut low_frequency = AudioFrame::default();
        let mut high_frequency = AudioFrame::default();
        HapticRenderer::default().render(feedback, &mut low_frequency);
        HapticRenderer::default()
            .render(brighter_engine.feedback(at).unwrap(), &mut high_frequency);
        assert_ne!(low_frequency.haptics, high_frequency.haptics);

        let mut brake = Preview::new(PreviewEffect::Brake, Profile::default(), now);
        let output = brake.feedback(now).unwrap().output(false);
        assert_eq!(output[2..4], [0, 0]);
        assert_eq!((output[10], output[21]), (0x05, 0x21));
    }

    #[test]
    fn road_slip_and_gear_previews_use_their_own_frequency() {
        let now = Instant::now();
        for effect in [
            PreviewEffect::Road,
            PreviewEffect::Slip,
            PreviewEffect::GearShift,
        ] {
            let profile = |hz| Profile {
                road_haptics_max_hz: hz,
                road_haptics_simulation: false,
                slip_haptics_hz: hz,
                tire_simulation: false,
                gear_shift_haptics_hz: hz,
                transmission_simulation: false,
                ..Profile::default()
            };
            let mut low = Preview::new(effect, profile(45.0), now);
            let mut high = Preview::new(effect, profile(110.0), now);
            let mut low_frame = AudioFrame::default();
            let mut high_frame = AudioFrame::default();
            HapticRenderer::default().render(low.feedback(now).unwrap(), &mut low_frame);
            HapticRenderer::default().render(high.feedback(now).unwrap(), &mut high_frame);
            assert_ne!(low_frame.haptics, high_frame.haptics);
        }
    }

    #[test]
    fn high_rpm_adds_grip_vibration_without_changing_triggers() {
        let mut profile = Profile::default();
        let mut packet = [0; PACKET_BYTES + 1];
        packet[..PACKET_BYTES].copy_from_slice(&driving_packet());
        packet[16..20].copy_from_slice(&7_200.0_f32.to_le_bytes());
        let high_rpm = decode(&packet).unwrap().unwrap();
        let now = Instant::now();
        let mut effects = Effects::default();
        effects.update(high_rpm, now, profile.road_tuning);
        let accented = effects.feedback(high_rpm, &profile, now).output(false);

        profile.enable_grip_redline_haptics = false;
        let regular = effects.feedback(high_rpm, &profile, now).output(false);
        assert!(accented[2] > regular[2] && accented[3] > regular[3]);
        assert_eq!(accented[10..32], regular[10..32]);

        packet[16..20].copy_from_slice(&6_400.0_f32.to_le_bytes());
        let low_rpm = decode(&packet).unwrap().unwrap();
        effects.update(low_rpm, now, profile.road_tuning);
        let regular = effects.feedback(low_rpm, &profile, now).output(false);
        profile.enable_grip_redline_haptics = true;
        assert_eq!(
            effects.feedback(low_rpm, &profile, now).output(false),
            regular
        );
    }

    #[test]
    fn gear_feedback_plays_only_after_an_actual_change() {
        let mut profile = Profile {
            engine_haptics_intensity: 0.0,
            road_haptics_intensity: 0.0,
            slip_haptics_intensity: 0.0,
            enable_gear_player_leds: true,
            transmission_simulation: false,
            ..Profile::default()
        };
        let mut packet = [0; PACKET_BYTES + 1];
        packet[..PACKET_BYTES].copy_from_slice(&driving_packet());
        packet[319] = 2;
        let now = Instant::now();
        let mut effects = Effects::default();
        let second = decode(&packet).unwrap().unwrap();
        effects.update(second, now, profile.road_tuning);
        let before = effects.feedback(second, &profile, now).output(false);
        assert_eq!(before[2..4], [0, 0]);

        packet[319] = 3;
        let third = decode(&packet).unwrap().unwrap();
        effects.update(third, now, profile.road_tuning);
        let after = effects.feedback(third, &profile, now).output(false);
        assert!(after[2] > 0 && after[2] == after[3]);
        assert_eq!(after[43], 21);
        profile.enable_grip_gear_shift_haptics = false;
        assert_eq!(
            effects.feedback(third, &profile, now).output(false)[2..4],
            [0, 0]
        );
    }

    #[test]
    fn saved_network_options_round_trip() {
        let value = serde_json::to_value(Network::default()).unwrap();
        assert_eq!(value["udp_port"], 5310);
        let mut old = value.clone();
        old["legacy_control"] = serde_json::json!(true);
        let decoded: Network = serde_json::from_value(old).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), value);
    }
}
