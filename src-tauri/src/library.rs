use super::AppConfig;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs::{self, Metadata};
use std::path::Path;
use std::time::UNIX_EPOCH;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum LibraryIssue {
    NoSource,
    Missing,
    Unavailable,
    Empty,
    AllDisabled,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct FileStamp {
    size: u64,
    modified_ms: Option<u64>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct VideoLibrarySnapshot {
    pub source: String,
    pub queue_revision: u64,
    pub videos: Vec<String>,
    pub files: Vec<FileStamp>,
    pub next_video_path: String,
    pub playable_videos: Vec<String>,
    pub issue: Option<LibraryIssue>,
}

pub(super) fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4") || ext.eq_ignore_ascii_case("webm"))
}

fn visit_files(source: &str, mut visit: impl FnMut(&Path, Metadata)) -> Result<(), LibraryIssue> {
    if source.is_empty() {
        return Err(LibraryIssue::NoSource);
    }
    let root = Path::new(source);
    let info = root.metadata().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => LibraryIssue::Missing,
        _ => LibraryIssue::Unavailable,
    })?;
    if info.is_file() && is_video(root) {
        visit(root, info);
    } else if info.is_dir() {
        let mut unreadable = false;
        let mut found = false;
        for entry in fs::read_dir(root).map_err(|_| LibraryIssue::Unavailable)? {
            let Ok(entry) = entry else {
                unreadable = true;
                continue;
            };
            let path = entry.path();
            if !is_video(&path) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                unreadable = true;
                continue;
            };
            if !meta.is_file() || meta.is_symlink() {
                continue;
            }
            visit(&path, meta);
            found = true;
        }
        if !found && unreadable {
            return Err(LibraryIssue::Unavailable);
        }
    } else {
        return Err(LibraryIssue::Unavailable);
    }
    Ok(())
}

pub(super) fn count(source: &str) -> usize {
    let mut count = 0;
    let _ = visit_files(source, |_, _| count += 1);
    count
}

impl VideoLibrarySnapshot {
    pub fn scan(config: &AppConfig) -> Self {
        let mut items = Vec::new();
        let result = visit_files(&config.video_source, |path, meta| {
            if let Some(path) = path.to_str() {
                let modified_ms = meta
                    .modified()
                    .ok()
                    .and_then(|date| date.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as u64);
                items.push((
                    path.to_owned(),
                    FileStamp {
                        size: meta.len(),
                        modified_ms,
                    },
                ));
            }
        });
        Self::ordered(config, items, result.err())
    }

    fn ordered(
        config: &AppConfig,
        mut items: Vec<(String, FileStamp)>,
        issue: Option<LibraryIssue>,
    ) -> Self {
        let order: HashMap<_, _> = config
            .custom_video_order
            .iter()
            .enumerate()
            .map(|(i, p)| (p, i))
            .collect();
        items.sort_unstable_by(|a, b| {
            let rank = |path: &String| order.get(path).copied().unwrap_or(usize::MAX);
            rank(&a.0).cmp(&rank(&b.0)).then_with(|| a.0.cmp(&b.0))
        });
        let (videos, files): (Vec<_>, Vec<_>) = items.into_iter().unzip();
        let disabled: HashSet<_> = config.disabled_videos.iter().collect();
        let playable_videos: Vec<_> = videos
            .iter()
            .filter(|path| !disabled.contains(*path))
            .cloned()
            .collect();
        let next_video_path = playable_videos
            .iter()
            .find(|path| **path == config.next_video_path)
            .or_else(|| playable_videos.first())
            .cloned()
            .unwrap_or_default();
        let issue = issue.or_else(|| {
            if videos.is_empty() {
                Some(LibraryIssue::Empty)
            } else if playable_videos.is_empty() {
                Some(LibraryIssue::AllDisabled)
            } else {
                None
            }
        });
        Self {
            source: config.video_source.clone(),
            queue_revision: config.queue_revision,
            videos,
            files,
            next_video_path,
            playable_videos,
            issue,
        }
    }

    pub fn successor(&self) -> String {
        let list = &self.playable_videos;
        let Some(pos) = list.iter().position(|p| p == &self.next_video_path) else {
            return String::new();
        };
        list[(pos + 1) % list.len()].clone()
    }
}

#[cfg(test)]
pub(super) fn resolve_playable_videos_from(config: &AppConfig, videos: &[String]) -> Vec<String> {
    let rows = videos
        .iter()
        .map(|p| {
            (
                p.clone(),
                FileStamp {
                    size: 0,
                    modified_ms: None,
                },
            )
        })
        .collect();
    VideoLibrarySnapshot::ordered(config, rows, None).playable_videos
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppConfig;

    #[test]
    fn one_order_for_preview_and_playback_including_disabled_entries() {
        let dir = tempfile::tempdir().unwrap();
        let names: Vec<String> = ["a.mp4", "b.webm", "c.MP4"]
            .iter()
            .map(|name| {
                let path = dir.path().join(name);
                std::fs::write(&path, name).unwrap();
                path.to_str().unwrap().to_owned()
            })
            .collect();
        std::fs::create_dir(dir.path().join("fake.mp4")).unwrap();
        let config = AppConfig {
            video_source: dir.path().to_str().unwrap().into(),
            disabled_videos: vec![names[0].clone()],
            custom_video_order: vec![names[2].clone(), names[0].clone()],
            ..AppConfig::default()
        };
        let snapshot = VideoLibrarySnapshot::scan(&config);
        assert_eq!(
            snapshot.videos,
            [&names[2], &names[0], &names[1]].map(String::clone)
        );
        assert_eq!(snapshot.next_video_path, names[2]);
        assert_eq!(snapshot.successor(), names[1]);
        assert_eq!(snapshot.files.len(), 3);
    }
}
