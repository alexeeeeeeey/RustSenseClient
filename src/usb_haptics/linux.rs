// SPDX-License-Identifier: GPL-3.0-only
use super::{FRAMES, PCM_RATE};
use alsa::pcm::{Access, Format, HwParams, State, PCM};
use alsa::{Direction, ValueOr};
use std::path::{Path, PathBuf};

pub struct Endpoint(PCM);

impl Endpoint {
    pub fn open(path: &str) -> Result<Self, String> {
        let name = Path::new(path)
            .file_name()
            .ok_or("Missing hidraw device name")?;
        let hid = Path::new("/sys/class/hidraw").join(name).join("device");
        let parent = usb_device(&hid).ok_or("DualSense USB device unavailable")?;
        let cards = std::fs::read_dir("/sys/class/sound").map_err(|e| e.to_string())?;
        let card = cards
            .flatten()
            .find_map(|card| {
                let name = card.file_name().into_string().ok()?;
                let number: u32 = name.strip_prefix("card")?.parse().ok()?;
                (usb_device(&card.path().join("device"))? == parent).then_some(number)
            })
            .ok_or("DualSense USB audio card unavailable")?;
        Self::open_pcm(card).map_err(|e| e.to_string())
    }

    fn open_pcm(card: u32) -> Result<Self, alsa::Error> {
        let pcm = PCM::new(&format!("hw:{card},0"), Direction::Playback, true)?;
        {
            let hw = HwParams::any(&pcm)?;
            hw.set_access(Access::RWInterleaved)?;
            hw.set_format(Format::s16())?;
            hw.set_channels(4)?;
            hw.set_rate(PCM_RATE, ValueOr::Nearest)?;
            hw.set_buffer_time_near(32_000, ValueOr::Nearest)?;
            hw.set_period_size_near(FRAMES as i64, ValueOr::Nearest)?;
            pcm.hw_params(&hw)?;
        }
        let params = pcm.sw_params_current()?;
        // Keep one block of margin for the HID worker's scheduling jitter.
        params.set_start_threshold((FRAMES * 2) as i64)?;
        pcm.sw_params(&params)?;
        drop(params);
        pcm.prepare()?;
        Ok(Self(pcm))
    }

    pub fn push(&mut self, block: &[i16; FRAMES * 4]) -> Result<(), String> {
        let pcm = &self.0;
        if pcm.state() == State::XRun {
            pcm.prepare().map_err(|e| e.to_string())?;
        }
        if pcm.avail_update().map_err(|e| e.to_string())? < FRAMES as i64 {
            return Ok(());
        }
        pcm.io_i16()
            .and_then(|io| io.writei(block))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

fn usb_device(path: &Path) -> Option<PathBuf> {
    let resolved = path.canonicalize().ok()?;
    resolved
        .ancestors()
        .find(|ancestor| {
            ancestor.join("idVendor").is_file() && ancestor.join("idProduct").is_file()
        })
        .map(Path::to_path_buf)
}
