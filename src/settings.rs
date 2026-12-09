use std::env;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

use crate::config::{Action, Config, MAX_ACTIONS, Mode};
use crate::input::{Input, Role};

pub const SCHEMA_VERSION: u32 = 2;
pub const MAX_FILE_BYTES: u64 = 16 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LoadIssue {
    NoLocation,
    Unreadable(String),
    TooLarge,
    Invalid(String),
    FutureVersion(u32),
}

impl fmt::Display for LoadIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoLocation => {
                write!(f, "LOCALAPPDATA is not available; settings can't be saved.")
            }
            Self::Unreadable(error) => write!(f, "Settings file can't be read ({error})."),
            Self::TooLarge => write!(f, "Settings file is larger than 16 KiB."),
            Self::Invalid(reason) => write!(f, "Settings file is invalid: {reason}"),
            Self::FutureVersion(version) => write!(
                f,
                "Settings were saved by a newer AutoClicker (schema {version})."
            ),
        }
    }
}

#[derive(Debug)]
pub struct Loaded {
    pub config: Config,
    pub notice: Option<String>,
    pub issue: Option<LoadIssue>,
    pub needs_save: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Parsed {
    Current(Config),
    Legacy { config: Config, notice: String },
}

pub fn settings_path() -> Option<PathBuf> {
    let mut path = PathBuf::from(env::var_os("LOCALAPPDATA")?);
    path.push("AutoClicker");
    path.push("settings.ini");
    Some(path)
}

pub fn load(path: Option<&Path>) -> Loaded {
    let defaults = |issue: Option<LoadIssue>| Loaded {
        config: Config::default(),
        notice: None,
        issue,
        needs_save: false,
    };
    let Some(path) = path else {
        return defaults(Some(LoadIssue::NoLocation));
    };
    let bytes = match read_limited(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return defaults(None),
        Err(issue) => return defaults(Some(issue)),
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return defaults(Some(LoadIssue::Invalid("not UTF-8".to_owned())));
    };
    match parse(&text) {
        Ok(Parsed::Current(config)) => Loaded {
            config,
            notice: None,
            issue: None,
            needs_save: false,
        },
        Ok(Parsed::Legacy { config, notice }) => Loaded {
            config,
            notice: Some(notice),
            issue: None,
            needs_save: true,
        },
        Err(issue) => defaults(Some(issue)),
    }
}

fn read_limited(path: &Path) -> Result<Option<Vec<u8>>, LoadIssue> {
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(LoadIssue::Unreadable(error.to_string())),
    };
    if metadata.len() > MAX_FILE_BYTES {
        return Err(LoadIssue::TooLarge);
    }
    match fs::read(path) {
        Ok(bytes) if bytes.len() as u64 > MAX_FILE_BYTES => Err(LoadIssue::TooLarge),
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(LoadIssue::Unreadable(error.to_string())),
    }
}

pub fn parse(text: &str) -> Result<Parsed, LoadIssue> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut entries = Vec::new();
    for (index, raw) in text.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.is_empty() {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(invalid(format!("line {} is not key=value", index + 1)));
        };
        entries.push((index + 1, key, value));
    }

    if entries.iter().any(|(_, key, _)| *key == "schema_version") {
        parse_current(&entries).map(Parsed::Current)
    } else {
        parse_legacy(&entries)
    }
}

fn parse_current(entries: &[(usize, &str, &str)]) -> Result<Config, LoadIssue> {
    let mut version = None;
    let mut toggle = None;
    let mut emergency = None;
    let mut actions = Vec::new();

    for &(line, key, value) in entries {
        match key {
            "schema_version" => set_once(&mut version, parse_number(value, line)?, key)?,
            "toggle" => set_once(&mut toggle, parse_input(value, line)?, key)?,
            "emergency" => set_once(&mut emergency, parse_input(value, line)?, key)?,
            "action" => {
                if actions.len() == MAX_ACTIONS {
                    return Err(invalid(format!("more than {MAX_ACTIONS} actions")));
                }
                actions.push(parse_action(value, line)?);
            }
            _ => return Err(invalid(format!("unknown key '{key}' on line {line}"))),
        }
    }

    match version {
        Some(SCHEMA_VERSION) => {}
        Some(version) if version > SCHEMA_VERSION => {
            return Err(LoadIssue::FutureVersion(version));
        }
        _ => return Err(invalid("unsupported schema_version".to_owned())),
    }
    let config = Config {
        actions,
        toggle: toggle.ok_or_else(|| invalid("missing toggle".to_owned()))?,
        emergency: emergency.ok_or_else(|| invalid("missing emergency".to_owned()))?,
    };
    config
        .validate()
        .map_err(|error| invalid(error.to_string()))?;
    Ok(config)
}

fn parse_legacy(entries: &[(usize, &str, &str)]) -> Result<Parsed, LoadIssue> {
    let [(line, "toggle_vk", value)] = entries else {
        return Err(invalid("missing schema_version".to_owned()));
    };
    let vk = parse_number(value, *line)?;
    let mut config = Config::default();
    let mut notice = "Settings were upgraded to the new format.".to_owned();
    match Input::from_vk(vk).filter(|input| input.allowed_for(Role::Control)) {
        Some(input) => config.toggle = input,
        None => {
            notice = format!(
                "The saved toggle bind (VK {vk}) is no longer supported; it was reset to V."
            )
        }
    }
    if config.toggle == config.emergency {
        config.emergency = Input::KEY_F11;
    }
    config
        .validate()
        .map_err(|error| invalid(error.to_string()))?;
    Ok(Parsed::Legacy { config, notice })
}

fn parse_action(value: &str, line: usize) -> Result<Action, LoadIssue> {
    let mut parts = value.split(',');
    let (Some(input), Some(mode), Some(rate), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid(format!(
            "line {line}: action must be input,mode,rate"
        )));
    };
    Ok(Action {
        input: parse_input(input, line)?,
        mode: Mode::from_token(mode)
            .ok_or_else(|| invalid(format!("line {line}: unknown mode '{mode}'")))?,
        rate: parse_number(rate, line)?,
    })
}

fn parse_input(value: &str, line: usize) -> Result<Input, LoadIssue> {
    Input::from_token(value).ok_or_else(|| invalid(format!("line {line}: unknown input '{value}'")))
}

fn parse_number(value: &str, line: usize) -> Result<u32, LoadIssue> {
    if value.is_empty() || value.len() > 9 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid(format!("line {line}: '{value}' is not a number")));
    }
    value
        .parse()
        .map_err(|_| invalid(format!("line {line}: '{value}' is not a number")))
}

fn set_once<T>(slot: &mut Option<T>, value: T, key: &str) -> Result<(), LoadIssue> {
    if slot.replace(value).is_some() {
        return Err(invalid(format!("'{key}' appears more than once")));
    }
    Ok(())
}

fn invalid(reason: String) -> LoadIssue {
    LoadIssue::Invalid(reason)
}

pub fn serialize(config: &Config) -> String {
    let mut text = format!(
        "schema_version={SCHEMA_VERSION}\ntoggle={}\nemergency={}\n",
        config.toggle.token(),
        config.emergency.token()
    );
    for action in &config.actions {
        text.push_str(&format!(
            "action={},{},{}\n",
            action.input.token(),
            action.mode.token(),
            action.rate
        ));
    }
    text
}

pub fn save(path: &Path, config: &Config) -> io::Result<()> {
    if let Err(error) = config.validate() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            error.to_string(),
        ));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    write_atomic(path, serialize(config).as_bytes())
}

pub fn reset(path: &Path, config: &Config) -> io::Result<()> {
    if fs::symlink_metadata(path).is_ok() {
        replace_file(path, &path.with_extension("ini.bak"))?;
    }
    save(path, config)
}

pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "missing file name"))?;
    let mut temp_name = name.to_os_string();
    temp_name.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let temp = path.with_file_name(temp_name);

    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        replace_file(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    let from = wide(from.as_os_str());
    let to = wide(to.as_os_str());
    let moved = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let path = env::temp_dir().join(format!(
                "autoclicker-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self) -> PathBuf {
            self.0.join("settings.ini")
        }

        fn entries(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            for entry in fs::read_dir(&self.0).into_iter().flatten().flatten() {
                let path = entry.path();
                if let Ok(metadata) = fs::metadata(&path) {
                    let mut permissions = metadata.permissions();
                    #[allow(clippy::permissions_set_readonly_false)]
                    permissions.set_readonly(false);
                    let _ = fs::set_permissions(&path, permissions);
                }
            }
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn key(token: &str) -> Input {
        Input::from_token(token).unwrap()
    }

    fn rfc_config() -> Config {
        Config {
            actions: vec![
                Action {
                    input: Input::LEFT_MOUSE,
                    mode: Mode::Hold,
                    rate: 20,
                },
                Action {
                    input: Input::RIGHT_MOUSE,
                    mode: Mode::Continuous,
                    rate: 10,
                },
                Action {
                    input: key("keyboard.space"),
                    mode: Mode::Continuous,
                    rate: 5,
                },
            ],
            toggle: key("keyboard.f8"),
            emergency: Input::KEY_F12,
        }
    }

    fn assert_invalid(text: &str) {
        assert!(
            matches!(parse(text), Err(LoadIssue::Invalid(_))),
            "{text:?} -> {:?}",
            parse(text)
        );
    }

    #[test]
    fn round_trip_with_lf_crlf_and_bom() {
        let config = rfc_config();
        let text = serialize(&config);
        assert_eq!(
            text,
            "schema_version=2\ntoggle=keyboard.f8\nemergency=keyboard.f12\n\
             action=mouse.left,hold,20\naction=mouse.right,continuous,10\n\
             action=keyboard.space,continuous,5\n"
        );
        assert_eq!(parse(&text), Ok(Parsed::Current(config.clone())));
        let crlf = text.replace('\n', "\r\n");
        assert_eq!(parse(&crlf), Ok(Parsed::Current(config.clone())));
        let bom = format!("\u{FEFF}{crlf}");
        assert_eq!(parse(&bom), Ok(Parsed::Current(config)));
    }

    #[test]
    fn legacy_toggle_migrates_with_defaults() {
        let Ok(Parsed::Legacy { config, .. }) = parse("toggle_vk=70\n") else {
            panic!("legacy not recognised");
        };
        assert_eq!(config.toggle, key("keyboard.f"));
        assert_eq!(config.emergency, Input::KEY_F12);
        assert_eq!(config.actions, Config::default().actions);

        let Ok(Parsed::Legacy { config, .. }) = parse("toggle_vk=123") else {
            panic!("legacy not recognised");
        };
        assert_eq!(config.toggle, Input::KEY_F12);
        assert_eq!(config.emergency, Input::KEY_F11);

        for unsupported in ["toggle_vk=16", "toggle_vk=20", "toggle_vk=200"] {
            let Ok(Parsed::Legacy { config, notice }) = parse(unsupported) else {
                panic!("legacy not recognised");
            };
            assert_eq!(config.toggle, Input::KEY_V, "{unsupported}");
            assert!(notice.contains("reset to V"));
        }
        assert_invalid("toggle_vk=abc");
        assert_invalid("toggle_vk=86\ntoggle_vk=87");
        assert_invalid("toggle_vk=86\nfoo=1");
    }

    #[test]
    fn malformed_files_are_rejected_whole() {
        let good = serialize(&rfc_config());
        assert_invalid(&good.replace("schema_version=2", "schema_version=1"));
        assert_eq!(
            parse(&good.replace("schema_version=2", "schema_version=3")),
            Err(LoadIssue::FutureVersion(3))
        );
        assert_invalid(&format!("{good}toggle=keyboard.f9\n"));
        assert_invalid(&format!("{good}schema_version=2\n"));
        assert_invalid(&good.replace("toggle=keyboard.f8\n", ""));
        assert_invalid(&good.replace("mouse.right", "mouse.wheel"));
        assert_invalid(&good.replace("continuous,10", "turbo,10"));
        assert_invalid(&good.replace(",10", ",0"));
        assert_invalid(&good.replace(",10", ",101"));
        assert_invalid(&good.replace(",10", ",+10"));
        assert_invalid(&good.replace(",10", ",99999999999999999999"));
        assert_invalid(&good.replace(",10", ",10,extra"));
        assert_invalid(&format!("{good}action=mouse.left,hold,5\n"));
        assert_invalid(&format!("{good}color=purple\n"));
        assert_invalid(&format!("{good}garbage\n"));
        assert_invalid(&good[..good.len() - 25]);
        assert_invalid(" schema_version=2");
        let mut many = "schema_version=2\ntoggle=keyboard.f8\nemergency=keyboard.f12\n".to_owned();
        for vk in 0x41..0x52 {
            many.push_str(&format!(
                "action={},hold,5\n",
                Input::from_vk(vk).unwrap().token()
            ));
        }
        assert_invalid(&many);
    }

    #[test]
    fn load_handles_missing_large_invalid_and_future_files() {
        let dir = TempDir::new();
        let path = dir.file();

        let loaded = load(Some(&path));
        assert_eq!(loaded.config, Config::default());
        assert!(loaded.issue.is_none() && !loaded.needs_save);

        assert_eq!(load(None).issue, Some(LoadIssue::NoLocation));

        fs::write(&path, "toggle_vk=123\r\n").unwrap();
        let loaded = load(Some(&path));
        assert!(loaded.needs_save && loaded.notice.is_some());
        assert_eq!(loaded.config.emergency, Input::KEY_F11);

        fs::write(&path, vec![b'a'; MAX_FILE_BYTES as usize + 1]).unwrap();
        assert_eq!(load(Some(&path)).issue, Some(LoadIssue::TooLarge));

        fs::write(&path, [0xFF, 0xFE, 0x00]).unwrap();
        assert!(matches!(
            load(Some(&path)).issue,
            Some(LoadIssue::Invalid(_))
        ));

        let future = "schema_version=9\ntoggle=keyboard.v\nemergency=keyboard.f12\n";
        fs::write(&path, future).unwrap();
        let loaded = load(Some(&path));
        assert_eq!(loaded.issue, Some(LoadIssue::FutureVersion(9)));
        assert_eq!(loaded.config, Config::default());
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            future,
            "never rewritten"
        );
    }

    #[test]
    fn atomic_save_replaces_and_cleans_up() {
        let dir = TempDir::new();
        let path = dir.0.join("nested").join("settings.ini");
        save(&path, &Config::default()).unwrap();
        save(&path, &rfc_config()).unwrap();
        assert_eq!(load(Some(&path)).config, rfc_config());
        assert_eq!(
            fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1,
            "no temporary files left"
        );

        let mut invalid = rfc_config();
        invalid.actions.clear();
        assert!(save(&path, &invalid).is_err());
        assert_eq!(load(Some(&path)).config, rfc_config());
    }

    #[test]
    fn failed_replacement_preserves_original() {
        let dir = TempDir::new();
        let path = dir.file();
        save(&path, &rfc_config()).unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions).unwrap();

        assert!(save(&path, &Config::default()).is_err());
        assert_eq!(load(Some(&path)).config, rfc_config());
        assert_eq!(dir.entries(), vec!["settings.ini".to_owned()]);
    }

    #[test]
    fn reset_backs_up_the_rejected_file() {
        let dir = TempDir::new();
        let path = dir.file();
        fs::write(&path, "schema_version=9\n").unwrap();
        reset(&path, &Config::default()).unwrap();
        assert_eq!(load(Some(&path)).config, Config::default());
        assert_eq!(
            fs::read_to_string(dir.0.join("settings.ini.bak")).unwrap(),
            "schema_version=9\n"
        );
    }
}
