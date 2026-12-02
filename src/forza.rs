// SPDX-License-Identifier: GPL-3.0-only
mod effects;
mod profile;

use effects::Effects;
pub use effects::{Feedback, HapticRenderer};
pub use profile::Profile;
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
                    current.effects = Effects::default();
                    current.last = None;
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
                        self.effects.update(data, now);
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
    rpm: f32,
    speed: f32,
    road: [f32; 2],
    gas: f32,
    gear: u8,
    water: f32,
    slip: f32,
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
        preview.effects.update(initial, now);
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
        Driving {
            rpm,
            speed: 20.0,
            road: [0.85, 0.65],
            gas: 0.8,
            gear,
            water: 0.15,
            slip: 0.9,
        }
    }

    pub fn feedback(&mut self, now: Instant) -> Option<Feedback> {
        let elapsed = now.duration_since(self.started).as_secs_f32();
        if elapsed >= 1.6 {
            return None;
        }
        let data = self.sample(elapsed / 1.6);
        self.effects.update(data, now);
        Some(self.effects.feedback(data, &self.profile, now))
    }
}

// Horizon's Dash layout starts at byte 244. The Sled fields start at byte 0.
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
    let [fl, fr, rl, rr] = wheels(148)?.map(f32::abs);
    let road = [fl.max(rl), fr.max(rr)].map(|level| level.min(1.0) * (speed / 8.0).clamp(0.0, 1.0));
    let water = [132, 136, 140, 144]
        .into_iter()
        .filter(|&offset| word(offset) != 0)
        .count() as f32
        / 4.0;
    Ok(Some(Driving {
        rpm: (read(16)? / read(8)?.max(1.0)).clamp(0.0, 1.0),
        speed,
        road,
        gas: f32::from(packet[315]) / 255.0,
        gear: packet[319],
        water,
        slip: peak(wheels(180)?),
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
        ] {
            packet[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        packet[315] = 240;
        packet[316] = 200;
        packet
    }

    #[test]
    fn loopback_driving_packets_produce_feedback_and_expire() {
        let mut receiver = Receiver::bind(
            Network {
                udp_port: 0,
                ..Network::default()
            },
            Profile::default(),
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
        let output = feedback.output(false);
        assert_eq!(output[0], 0x0f);
        assert_eq!(output[10], 0x05);
        assert_eq!(output[21], 0x21);
        assert_ne!(&output[44..47], &[0; 3]);
        assert!(output[3] > output[2]);
        let mut frame = AudioFrame::default();
        HapticRenderer::default().render(feedback, &mut frame);
        assert!(frame.haptics.chunks_exact(2).any(|pair| pair[0] != pair[1]));
        assert!(receiver
            .poll(now + Duration::from_millis(250))
            .unwrap()
            .is_none());

        sender.send_to(&packet, address).unwrap();
        assert!(receiver.poll(now).unwrap().is_some());
        packet[0] = 0;
        sender.send_to(&packet, address).unwrap();
        assert!(receiver.poll(now).unwrap().is_none());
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
        assert_eq!(effects.feedback(data, &profile, now).output(false)[21], 0x05);
    }

    #[test]
    fn preview_uses_selected_effect_settings_and_expires() {
        let now = Instant::now();
        let profile = Profile {
            enable_engine_haptics: false,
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
            ..Profile::default()
        };
        let mut brighter_engine = Preview::new(PreviewEffect::Engine, profile, now);
        let mut low_frequency = AudioFrame::default();
        let mut high_frequency = AudioFrame::default();
        HapticRenderer::default().render(feedback, &mut low_frequency);
        HapticRenderer::default().render(brighter_engine.feedback(at).unwrap(), &mut high_frequency);
        assert_ne!(low_frequency.haptics, high_frequency.haptics);

        let mut brake = Preview::new(PreviewEffect::Brake, Profile::default(), now);
        let output = brake.feedback(now).unwrap().output(false);
        assert_eq!(output[2..4], [0, 0]);
        assert_eq!((output[10], output[21]), (0x05, 0x21));
    }

    #[test]
    fn road_slip_and_gear_previews_use_their_own_frequency() {
        let now = Instant::now();
        for effect in [PreviewEffect::Road, PreviewEffect::Slip, PreviewEffect::GearShift] {
            let profile = |hz| Profile {
                road_haptics_max_hz: hz,
                slip_haptics_hz: hz,
                gear_shift_haptics_hz: hz,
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
        effects.update(high_rpm, now);
        let accented = effects.feedback(high_rpm, &profile, now).output(false);

        profile.enable_grip_redline_haptics = false;
        let regular = effects.feedback(high_rpm, &profile, now).output(false);
        assert!(accented[2] > regular[2] && accented[3] > regular[3]);
        assert_eq!(accented[10..32], regular[10..32]);

        packet[16..20].copy_from_slice(&6_400.0_f32.to_le_bytes());
        let low_rpm = decode(&packet).unwrap().unwrap();
        effects.update(low_rpm, now);
        let regular = effects.feedback(low_rpm, &profile, now).output(false);
        profile.enable_grip_redline_haptics = true;
        assert_eq!(effects.feedback(low_rpm, &profile, now).output(false), regular);
    }

    #[test]
    fn gear_feedback_plays_only_after_an_actual_change() {
        let mut profile = Profile {
            engine_haptics_intensity: 0.0,
            road_haptics_intensity: 0.0,
            slip_haptics_intensity: 0.0,
            enable_gear_player_leds: true,
            ..Profile::default()
        };
        let mut packet = [0; PACKET_BYTES + 1];
        packet[..PACKET_BYTES].copy_from_slice(&driving_packet());
        packet[319] = 2;
        let now = Instant::now();
        let mut effects = Effects::default();
        let second = decode(&packet).unwrap().unwrap();
        effects.update(second, now);
        let before = effects.feedback(second, &profile, now).output(false);
        assert_eq!(before[2..4], [0, 0]);

        packet[319] = 3;
        let third = decode(&packet).unwrap().unwrap();
        effects.update(third, now);
        let after = effects.feedback(third, &profile, now).output(false);
        assert!(after[2] > 0 && after[2] == after[3]);
        assert_eq!(after[43], 21);
        profile.enable_grip_gear_shift_haptics = false;
        assert_eq!(effects.feedback(third, &profile, now).output(false)[2..4], [0, 0]);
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
