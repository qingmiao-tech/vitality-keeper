//! The on-disk envelope stays compatible with the original settings.json.
use super::{AppConfig, Reminders, APP_CONFIG_KEY, REMINDERS_KEY};
use serde_json::{Map, Value};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};

pub(super) struct SettingsFile {
    path: PathBuf,
    protected: bool,
}

impl SettingsFile {
    pub fn load(path: PathBuf) -> (Self, AppConfig, Reminders) {
        let mut file = Self {
            path,
            protected: false,
        };
        match file.read() {
            Ok((_, config, reminders)) => (file, config, reminders),
            Err(_) => {
                file.protected = true;
                (file, AppConfig::default(), Reminders::default())
            }
        }
    }

    pub fn protected(&self) -> bool {
        self.protected
    }

    fn read(&self) -> io::Result<(Map<String, Value>, AppConfig, Reminders)> {
        let data: Map<String, Value> = match fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Map::new(),
            Err(e) => return Err(e),
        };
        for key in [APP_CONFIG_KEY, REMINDERS_KEY] {
            if data.get(key).is_some_and(|section| !section.is_object()) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Invalid settings section",
                ));
            }
        }
        let config = data
            .get(APP_CONFIG_KEY)
            .map(|value| serde_json::from_value::<AppConfig>(value.clone()))
            .transpose()?
            .unwrap_or_default()
            .normalized();
        let reminders = data
            .get(REMINDERS_KEY)
            .map(|value| serde_json::from_value::<Reminders>(value.clone()))
            .transpose()?
            .unwrap_or_default();
        if !reminders.quiet_hours.valid() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid quiet hours",
            ));
        }
        Ok((data, config, reminders))
    }

    pub fn save(&self, config: &AppConfig, reminders: Reminders) -> Result<(), String> {
        if self.protected {
            return Err("settings.protected".into());
        }
        self.write(config, reminders)
            .map_err(|_| "settings.writeFailed".into())
    }

    fn write(&self, config: &AppConfig, reminders: Reminders) -> io::Result<()> {
        // Recheck before replacing a file that could have been damaged while running.
        let (mut document, old, old_reminders) = self.read()?;
        let mut old = old;
        old.revision = config.revision;
        old.queue_revision = config.queue_revision;
        if old == *config && old_reminders == reminders {
            return Ok(());
        }
        let parent = self
            .path
            .parent()
            .ok_or_else(|| io::Error::other("Missing data directory"))?;
        fs::create_dir_all(parent)?;
        let mut config_json = serde_json::to_value(config)?;
        let obj = config_json
            .as_object_mut()
            .ok_or_else(|| io::Error::other("Invalid config"))?;
        obj.remove("revision");
        obj.remove("queueRevision");
        for (key, fields) in [
            (APP_CONFIG_KEY, config_json),
            (REMINDERS_KEY, serde_json::to_value(reminders)?),
        ] {
            let section = document
                .entry(key)
                .or_insert_with(|| Value::Object(Map::new()));
            let Value::Object(fields) = fields else {
                return Err(io::Error::other("Invalid settings"));
            };
            section
                .as_object_mut()
                .ok_or_else(|| io::Error::other("Invalid section"))?
                .extend(fields);
        }
        let bytes = serde_json::to_vec(&document)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(&self.path).map_err(|error| error.error)?;
        Ok(())
    }
}

/// Only operations with explicit queue intent may replace a playback cursor.
pub(super) enum ConfigChange {
    Patch {
        values: Value,
        expected: Option<u64>,
    },
    Choose {
        path: String,
        expected: u64,
    },
    Advance {
        path: String,
        expected: u64,
    },
    Source {
        path: String,
    },
}

impl ConfigChange {
    pub fn apply(self, current: &AppConfig) -> Result<AppConfig, String> {
        use super::{
            classify_app_config_changes, normalize_reset_cycle_shortcut, VideoLibrarySnapshot,
        };
        let check_version = |version: u64| {
            if current.queue_revision == version {
                Ok(())
            } else {
                Err("media.staleQueue".to_string())
            }
        };
        let mut next = current.clone();
        match self {
            Self::Advance { path, expected } => {
                check_version(expected)?;
                next.next_video_path = path;
            }
            Self::Choose { path, expected } => {
                check_version(expected)?;
                let snapshot = VideoLibrarySnapshot::scan(current);
                if !snapshot.playable_videos.contains(&path) {
                    return Err("media.unavailable".into());
                }
                next.next_video_path = path;
            }
            Self::Source { path } => {
                next.video_source = path;
                let snapshot = VideoLibrarySnapshot::scan(&next);
                next.next_video_path = snapshot.next_video_path;
            }
            Self::Patch { values, expected } => {
                let Value::Object(mut patch) = values else {
                    return Err("settings.invalid".into());
                };
                let queue_edit =
                    patch.contains_key("customVideoOrder") || patch.contains_key("disabledVideos");
                if queue_edit {
                    check_version(expected.ok_or("media.staleQueue")?)?;
                }
                if patch.contains_key("nextVideoPath") && !patch.contains_key("customVideoOrder") {
                    return Err("settings.invalid".into());
                }
                if let Some(shortcut) = patch.get_mut("resetCycleShortcut") {
                    *shortcut = Value::String(normalize_reset_cycle_shortcut(
                        shortcut.as_str().ok_or("settings.invalid")?,
                    )?);
                }
                let mut merged = serde_json::to_value(current).map_err(|_| "settings.invalid")?;
                for (field, value) in patch {
                    if matches!(field.as_str(), "revision" | "queueRevision" | "videoSource")
                        || merged.get(&field).is_none()
                    {
                        return Err("settings.invalid".into());
                    }
                    merged[field] = value;
                }
                next = serde_json::from_value::<AppConfig>(merged)
                    .map_err(|_| "settings.invalid")?
                    .normalized();
                next.revision = current.revision;
                next.queue_revision = current.queue_revision;
                if queue_edit {
                    let snapshot = VideoLibrarySnapshot::scan(&next);
                    if snapshot.issue == Some(super::library::LibraryIssue::Missing)
                        || snapshot.issue == Some(super::library::LibraryIssue::Unavailable)
                    {
                        return Err("media.unavailable".into());
                    }
                    next.next_video_path = snapshot.next_video_path;
                }
            }
        }
        if &next != current {
            next.revision += 1;
            if classify_app_config_changes(current, &next, false).video_queue
                || next.next_video_path != current.next_video_path
            {
                next.queue_revision += 1;
            }
        }
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_writes_are_explicit_and_background_advances_cannot_be_rolled_back() {
        let mut cfg = AppConfig {
            next_video_path: "b.mp4".into(),
            queue_revision: 1,
            ..Default::default()
        };
        for generation in 1..=1000 {
            let target = format!("{generation}.mp4");
            let next = ConfigChange::Advance {
                expected: cfg.queue_revision,
                path: target.clone(),
            }
            .apply(&cfg)
            .unwrap();
            assert_eq!(next.next_video_path, target);
            let unrelated = ConfigChange::Patch {
                values: serde_json::json!({"strictMode": generation % 2 == 0}),
                expected: None,
            }
            .apply(&next)
            .unwrap();
            assert_eq!(unrelated.next_video_path, target);
            assert_eq!(next.queue_revision, unrelated.queue_revision);
            assert!(ConfigChange::Patch {
                values: serde_json::json!({"nextVideoPath":"other.mp4"}),
                expected: None
            }
            .apply(&unrelated)
            .is_err());
            assert!(ConfigChange::Choose {
                expected: cfg.queue_revision,
                path: "other.mp4".into()
            }
            .apply(&unrelated)
            .is_err());
            cfg = unrelated;
        }
    }

    #[test]
    fn old_config_round_trips_without_losing_extension_fields_or_writing_defaults_on_load() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let input = r#"{"app-config":{"nextVideoPath":"b.mp4","extension":true},"other":42}"#;
        std::fs::write(&path, input).unwrap();
        let (file, cfg, mut reminders) = SettingsFile::load(path.clone());
        assert_eq!(cfg.next_video_path, "b.mp4");
        file.save(&cfg, reminders).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), input);
        reminders.set_away(3, crate::Clock::now()).unwrap();
        file.save(&cfg, reminders).unwrap();
        let (_, after, saved) = SettingsFile::load(path.clone());
        assert_eq!(after, cfg);
        assert_eq!(saved, reminders);
        let json: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(json["other"], 42);
        assert_eq!(json[APP_CONFIG_KEY]["extension"], true);
        assert!(json[APP_CONFIG_KEY].get("revision").is_none());
        std::fs::write(&path, b"{").unwrap();
        assert!(file.save(&cfg, reminders).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"{");
    }

    #[test]
    fn a_broken_settings_file_is_preserved_until_the_user_repairs_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        for input in [
            "{",
            "[]",
            r#"{"app-config":[]}"#,
            r#"{"reminders":[]}"#,
            r#"{"app-config":{"workMinutes":"bad"}}"#,
            r#"{"reminders":{"quietHours":{"enabled":true,"start":1420,"end":1420}}}"#,
        ] {
            std::fs::write(&path, input).unwrap();
            let (store, _, _) = SettingsFile::load(path.clone());
            assert!(store.protected());
            assert!(store
                .save(&AppConfig::default(), Reminders::default())
                .is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), input);
        }
    }
}
