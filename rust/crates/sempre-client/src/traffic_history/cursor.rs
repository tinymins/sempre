use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

use chrono::Utc;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::{Row, TrafficError};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SourceWatermark {
    pub(crate) session_id: String,
    pub(crate) seg_id: u64,
    pub(crate) committed_offset: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cursor {
    pub(super) first: u64,
    pub(super) last: u64,
    pub(super) committed: u64,
    pub(super) floor: i64,
    pub(super) session_id: String,
    pub(super) high_water: u64,
    pub(super) watermark: Option<SourceWatermark>,
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            first: 0,
            last: 0,
            committed: 0,
            floor: i64::MIN,
            session_id: String::new(),
            high_water: 0,
            watermark: None,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum StoredCursor {
    Legacy(u64, u64, u64, i64),
    Extended {
        range: (u64, u64, u64, i64),
        #[serde(default, skip_serializing_if = "String::is_empty")]
        session_id: String,
        #[serde(default)]
        high_water: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        watermark: Option<SourceWatermark>,
    },
}

impl Serialize for Cursor {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.session_id.is_empty() && self.high_water <= self.last && self.watermark.is_none() {
            StoredCursor::Legacy(self.first, self.last, self.committed, self.floor)
                .serialize(serializer)
        } else {
            StoredCursor::Extended {
                range: (self.first, self.last, self.committed, self.floor),
                session_id: self.session_id.clone(),
                high_water: self.high_water.max(self.last),
                watermark: self.watermark.clone(),
            }
            .serialize(serializer)
        }
    }
}

impl<'de> Deserialize<'de> for Cursor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match StoredCursor::deserialize(deserializer)? {
            StoredCursor::Legacy(first, last, committed, floor) => Ok(Self {
                first,
                last,
                committed,
                floor,
                session_id: String::new(),
                high_water: last,
                watermark: None,
            }),
            StoredCursor::Extended {
                range: (first, last, committed, floor),
                session_id,
                high_water,
                watermark,
            } => Ok(Self {
                first,
                last,
                committed,
                floor,
                session_id,
                high_water: high_water.max(last),
                watermark,
            }),
        }
    }
}

pub(super) fn generate_session_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let mut hasher = Sha256::new();
    hasher.update(
        Utc::now()
            .timestamp_nanos_opt()
            .unwrap_or_default()
            .to_le_bytes(),
    );
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(SEQ.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    let digest = format!("{:x}", hasher.finalize());
    format!("ram-{}", &digest[..24])
}

pub(super) fn read_rows_range(
    file: &Path,
    start: u64,
    end: u64,
    mut visitor: impl FnMut(Row),
) -> Result<(), TrafficError> {
    if start >= end {
        return Ok(());
    }
    let mut handle = File::open(file)?;
    if start > 0 {
        handle.seek(SeekFrom::Start(start))?;
    }
    let mut input = BufReader::new(handle.take(end - start));
    let mut line = Vec::new();
    while input.read_until(b'\n', &mut line)? != 0 {
        if line.last() != Some(&b'\n') {
            return Err(TrafficError::Invalid("incomplete committed traffic row"));
        }
        visitor(serde_json::from_slice(&line)?);
        line.clear();
    }
    Ok(())
}
