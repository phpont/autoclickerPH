use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;

use crate::bind::{DEFAULT_TOGGLE_VK, is_supported};

pub fn load_bind() -> u32 {
    let Some(path) = settings_path() else {
        return DEFAULT_TOGGLE_VK;
    };

    let Ok(contents) = fs::read_to_string(path) else {
        return DEFAULT_TOGGLE_VK;
    };

    contents
        .lines()
        .find_map(|line| line.strip_prefix("toggle_vk="))
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|vk| is_supported(*vk))
        .unwrap_or(DEFAULT_TOGGLE_VK)
}

pub fn save_bind(vk: u32) -> io::Result<()> {
    if !is_supported(vk) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported toggle bind",
        ));
    }

    let path = settings_path().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "LOCALAPPDATA is not available for settings storage",
        )
    })?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    fs::write(path, format!("toggle_vk={vk}\n"))
}

fn settings_path() -> Option<PathBuf> {
    let mut path = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    path.push("AutoClicker");
    path.push("settings.ini");
    Some(path)
}
