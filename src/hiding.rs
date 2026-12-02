// SPDX-License-Identifier: GPL-3.0-only
#[cfg(target_os = "linux")]
pub struct Grab(Vec<evdev::Device>);

#[cfg(target_os = "linux")]
impl Grab {
    pub fn acquire(hidraw: &str) -> Result<Self, String> {
        use std::{fs, path::Path};
        let name = Path::new(hidraw).file_name().ok_or("Invalid hidraw path")?;
        let parent = fs::canonicalize(Path::new("/sys/class/hidraw").join(name).join("device"))
            .map_err(|error| error.to_string())?;
        let mut grabbed = Vec::new();
        for entry in fs::read_dir("/sys/class/input").map_err(|error| error.to_string())? {
            let entry = entry.map_err(|error| error.to_string())?;
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with("event") {
                continue;
            }
            if !fs::canonicalize(entry.path()).is_ok_and(|path| path.starts_with(&parent)) {
                continue;
            }
            let path = Path::new("/dev/input").join(name);
            let mut device =
                evdev::Device::open(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            device
                .grab()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            grabbed.push(device);
        }
        if grabbed.is_empty() {
            return Err(
                "No evdev nodes for this controller. Check hid-playstation and udev.".into(),
            );
        }
        Ok(Self(grabbed))
    }
}

#[cfg(target_os = "linux")]
impl Drop for Grab {
    fn drop(&mut self) {
        for device in &mut self.0 {
            let _ = device.ungrab();
        }
    }
}

#[cfg(windows)]
pub fn instance_id(path: &str) -> Result<String, String> {
    let path = path
        .strip_prefix(r"\\?\")
        .ok_or("Unsupported Windows HID path")?;
    let fields: Vec<_> = path.split('#').collect();
    if fields.len() != 4 || !fields[0].eq_ignore_ascii_case("hid") || !fields[3].starts_with('{') {
        return Err("Unsupported Windows HID path".into());
    }
    Ok(fields[..3].join("\\").to_ascii_uppercase())
}
