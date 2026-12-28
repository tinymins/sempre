use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::StorageMediaKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountEntry {
    pub major_minor: String,
    pub mount_point: PathBuf,
    pub fstype: String,
    pub source: String,
}

pub fn parse_mountinfo(content: &str) -> Vec<MountEntry> {
    let mut entries = Vec::new();
    for line in content.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let mut left_fields = left.split_whitespace();
        let _mount_id = left_fields.next();
        let _parent_id = left_fields.next();
        let Some(major_minor) = left_fields.next() else {
            continue;
        };
        let _root = left_fields.next();
        let Some(raw_mount_point) = left_fields.next() else {
            continue;
        };
        let mut right_fields = right.split_whitespace();
        let Some(fstype) = right_fields.next() else {
            continue;
        };
        let source = right_fields.next().unwrap_or_default();
        entries.push(MountEntry {
            major_minor: major_minor.to_owned(),
            mount_point: PathBuf::from(unescape_mount_path(raw_mount_point)),
            fstype: fstype.to_owned(),
            source: source.to_owned(),
        });
    }
    entries
}

pub fn read_system_mounts() -> Option<Vec<MountEntry>> {
    let content = fs::read_to_string("/proc/self/mountinfo").ok()?;
    let parsed = parse_mountinfo(&content);
    (!parsed.is_empty()).then_some(parsed)
}

pub(crate) fn covering_mount<'a>(
    target: &Path,
    mounts: &'a [MountEntry],
) -> Option<&'a MountEntry> {
    mounts
        .iter()
        .filter(|entry| target.starts_with(&entry.mount_point))
        .max_by_key(|entry| entry.mount_point.components().count())
}

pub(crate) fn classify_fstype(fstype: &str) -> StorageMediaKind {
    match fstype {
        "tmpfs" | "ramfs" => StorageMediaKind::Tmpfs,
        "overlay" | "overlayfs" | "squashfs" | "jffs2" | "ubifs" => StorageMediaKind::SystemOverlay,
        "" => StorageMediaKind::Unknown,
        _ => StorageMediaKind::ExternalDisk,
    }
}

fn unescape_mount_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\\'
            && index + 3 < bytes.len()
            && bytes[index + 1..index + 4]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b))
        {
            let value = (bytes[index + 1] - b'0') * 64
                + (bytes[index + 2] - b'0') * 8
                + (bytes[index + 3] - b'0');
            out.push(value);
            index += 4;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
