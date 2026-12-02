// SPDX-License-Identifier: GPL-3.0-only
use crate::usbip::BUS_ID;
use std::fs;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::time::Duration;

const VHCI: &str = "/sys/devices/platform/vhci_hcd.0";

pub fn attach(tcp_port: u16) -> io::Result<u16> {
    let controller = Path::new(VHCI);
    let status = fs::read_to_string(controller.join("status")).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("{VHCI}: {error}. Load vhci_hcd with modprobe."),
        )
    })?;
    let port = status
        .lines()
        .skip(1)
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            let hub = fields.next()?;
            let port = fields.next()?.parse::<u16>().ok()?;
            let state = fields.next()?.parse::<u8>().ok()?;
            (hub == "hs" && state == 4).then_some(port)
        })
        .ok_or_else(|| io::Error::other("No free USB 2.0 VHCI port"))?;

    let timeout = Duration::from_secs(3);
    let mut socket = TcpStream::connect_timeout(&([127, 0, 0, 1], tcp_port).into(), timeout)?;
    socket.set_read_timeout(Some(timeout))?;
    socket.set_write_timeout(Some(timeout))?;
    let mut request = [0; 40];
    request[..4].copy_from_slice(&[1, 17, 0x80, 3]);
    request[8..8 + BUS_ID.len()].copy_from_slice(BUS_ID.as_bytes());
    socket.write_all(&request)?;
    let mut header = [0; 8];
    socket.read_exact(&mut header)?;
    if header != [1, 17, 0, 3, 0, 0, 0, 0] {
        return Err(io::Error::other("USB/IP import rejected"));
    }
    let mut device = [0; 312];
    socket.read_exact(&mut device)?;
    let bus = u32::from_be_bytes(device[288..292].try_into().unwrap());
    let dev = u32::from_be_bytes(device[292..296].try_into().unwrap());
    let speed = u32::from_be_bytes(device[296..300].try_into().unwrap());
    if bus != 1
        || dev != 1
        || speed != 2
        || !matches!(
            &device[300..304],
            [4, 0x5e, 2, 0x8e] | [5, 0x4c, 9, 0xcc] | [5, 0x4c, 0x0c, 0xe6]
        )
    {
        return Err(io::Error::other("Unexpected USB/IP device identity"));
    }
    let devid = (bus << 16) | dev;
    socket.set_read_timeout(None)?;
    socket.set_write_timeout(None)?;
    fs::write(
        controller.join("attach"),
        format!("{port} {} {devid} {speed}", socket.as_raw_fd()),
    )?;
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{persona::Persona, report::Input, usbip::Server};
    use std::{thread, time::Instant};

    #[test]
    #[ignore = "requires root and a loaded vhci_hcd"]
    fn linux_kernel_enumerates_virtual_controller() {
        for (persona, product) in [
            (Persona::Xbox, "028e"),
            (Persona::DualShock4, "09cc"),
            (Persona::DualSense, "0ce6"),
        ] {
            enumerate(persona, product);
        }
    }

    #[test]
    #[ignore = "requires root, vhci_hcd, snd_usb_audio and aplay"]
    fn linux_kernel_plays_quad_pcm() {
        use crate::audio::GameAudio;
        use std::process::{Command, Stdio};
        use std::sync::Arc;

        let audio = Arc::new(GameAudio::default());
        audio.enable(true, true);
        let server = Server::start(
            Persona::DualSense,
            Some(audio.clone()),
            || (Input::default(), None),
            |_| {},
        )
        .unwrap();
        attach(server.port).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let device = loop {
            let playback = fs::read_dir("/sys/class/sound")
                .ok()
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .find_map(|entry| {
                    let name = entry.file_name();
                    let card = name.to_str()?.strip_prefix("pcmC")?.strip_suffix("D0p")?;
                    let path = entry.path().canonicalize().ok()?;
                    path.ancestors()
                        .any(|parent| {
                            fs::read_to_string(parent.join("serial")).is_ok_and(|value| {
                                value.trim() == crate::persona::DUALSENSE_AUDIO_SERIAL
                            })
                        })
                        .then(|| format!("hw:{card},0"))
                });
            if let Some(device) = playback {
                break device;
            }
            assert!(
                Instant::now() < deadline,
                "ALSA did not create a playback endpoint"
            );
            thread::sleep(Duration::from_millis(30));
        };
        let mut player = Command::new("aplay")
            .args([
                "-D", &device, "-t", "raw", "-f", "S16_LE", "-c", "4", "-r", "48000", "-q",
            ])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = player.stdin.take().unwrap();
        let feeder =
            thread::spawn(move || stdin.write_all(&[0, 32, 0, 224, 0, 64, 0, 192].repeat(24_000)));
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut received = false;
        while Instant::now() < deadline {
            if audio.pop().is_some_and(|frame| {
                frame
                    .speaker
                    .chunks_exact(2)
                    .any(|pair| pair == [8192, -8192])
                    && frame.haptics.chunks_exact(2).any(|pair| pair == [64, 192])
            }) {
                received = true;
                break;
            }
            thread::sleep(Duration::from_millis(4));
        }
        if !received {
            let _ = player.kill();
        }
        let status = player.wait().unwrap();
        assert!(
            received,
            "The USB/IP server did not receive both stereo pairs from ALSA"
        );
        assert!(
            feeder.join().unwrap().is_ok() && status.success(),
            "ALSA playback did not finish"
        );
    }

    fn enumerate(persona: Persona, product: &str) {
        let audio = (persona == Persona::DualSense)
            .then(|| std::sync::Arc::new(crate::audio::GameAudio::default()));
        let server = Server::start(persona, audio, || (Input::default(), None), |_| {}).unwrap();
        let port = attach(server.port).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let status = Path::new(VHCI).join("status");
        while Instant::now() < deadline {
            let state = fs::read_to_string(&status).unwrap();
            let row = state.lines().find(|line| {
                line.split_whitespace()
                    .nth(1)
                    .and_then(|v| v.parse::<u16>().ok())
                    == Some(port)
            });
            if let Some(bus) = row
                .filter(|line| line.split_whitespace().nth(2) == Some("006"))
                .and_then(|line| line.split_whitespace().nth(6))
            {
                let device = Path::new("/sys/bus/usb/devices").join(bus);
                if fs::read_to_string(device.join("idProduct"))
                    .is_ok_and(|value| value.trim() == product)
                {
                    drop(server);
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while Instant::now() < deadline {
                        if !device.exists() {
                            return;
                        }
                        thread::sleep(Duration::from_millis(25));
                    }
                    panic!("VHCI kept {product} after server close");
                }
            }
            thread::sleep(Duration::from_millis(25));
        }
        panic!(
            "VHCI did not enumerate {product}: {}",
            fs::read_to_string(status).unwrap()
        );
    }
}
