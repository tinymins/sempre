use std::{
    collections::{BTreeSet, VecDeque},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

use sempre_state::sync_directory;

use super::{
    Row, TrafficError,
    cursor::{Cursor, SourceWatermark, generate_session_id, read_rows_range},
};

mod pack;
mod watermark;
use pack::{Block, Segment, pack, segment_target};

const MAX_CURSOR_BYTES: u64 = 96;

pub(crate) struct Segments {
    root: PathBuf,
    granularity: u64,
    files: VecDeque<Segment>,
    cursor: Cursor,
    cursor_len: u64,
    needs_cleanup: bool,
    unsynced: bool,
}

fn path(root: &Path, id: u64) -> PathBuf {
    root.join(format!("{id:016x}.jsonl"))
}

fn charged(size: u64, unit: u64) -> u64 {
    size.div_ceil(unit) * unit
}

fn metadata_budget(settings: u64, files: usize, unit: u64) -> u64 {
    // Settings, cursor, a replacement file and the segment directory entries.
    charged(settings, unit)
        + unit
        + charged(settings.max(MAX_CURSOR_BYTES), unit)
        + charged((files as u64 + 3) * 128, unit).max(unit)
}

impl Segments {
    pub(crate) fn open(root: &Path) -> Result<Self, TrafficError> {
        fs::create_dir_all(root)?;
        Self::open_existing(root)
    }

    pub(crate) fn open_existing(root: &Path) -> Result<Self, TrafficError> {
        if !root.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!(
                    "traffic segment directory {} does not exist",
                    root.display()
                ),
            )
            .into());
        }
        let mut store = Self::inspect(root)?;
        store.cleanup()?;
        Ok(store)
    }

    pub(super) fn inspect(root: &Path) -> Result<Self, TrafficError> {
        let (cursor, cursor_len) = match fs::read(root.join("cursor")) {
            Ok(data) => (serde_json::from_slice::<Cursor>(&data)?, data.len() as u64),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Cursor::default(), 0),
            Err(e) => return Err(e.into()),
        };
        if (cursor.first == 0 && (cursor.last != 0 || cursor.committed != 0))
            || (cursor.first != 0 && (cursor.first > cursor.last || cursor.committed == 0))
        {
            return Err(TrafficError::Invalid("invalid segment cursor"));
        }
        let mut store = Self {
            root: root.to_owned(),
            granularity: fs2::allocation_granularity(root)?.max(1),
            files: VecDeque::new(),
            cursor,
            cursor_len,
            needs_cleanup: true,
            unsynced: false,
        };
        if store.cursor.first != 0 {
            for id in store.cursor.first..=store.cursor.last {
                let filename = path(root, id);
                let actual = fs::metadata(&filename)?.len();
                let len = if id == store.cursor.last {
                    store.cursor.committed
                } else {
                    actual
                };
                if actual < len {
                    return Err(TrafficError::Invalid(
                        "committed traffic segment is truncated",
                    ));
                }
                let mut segment = Segment {
                    id,
                    len,
                    from: i64::MAX,
                    until: i64::MIN,
                    minutes: BTreeSet::new(),
                };
                read_rows_range(&filename, 0, len, |row| {
                    segment.minutes.insert(row.0);
                    segment.from = segment.from.min(row.0);
                    segment.until = segment.until.max(row.0);
                })?;
                store.files.push_back(segment);
            }
        }
        Ok(store)
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    pub(super) fn storage_bytes(&self) -> u64 {
        self.files.iter().map(|s| s.len).sum::<u64>() + self.cursor_len
    }

    pub(super) fn budget_bytes(&self, settings: u64) -> u64 {
        let unit = self.granularity;
        self.files.iter().map(|s| charged(s.len, unit)).sum::<u64>()
            + metadata_budget(settings, self.files.len(), unit)
    }

    pub(crate) fn visit(
        &self,
        since: i64,
        until: i64,
        mut visitor: impl FnMut(Row),
    ) -> Result<(), TrafficError> {
        let since = since.max(self.cursor.floor);
        for s in &self.files {
            if s.until >= since && s.from <= until {
                read_rows_range(&path(&self.root, s.id), 0, s.len, |row| {
                    if (since..=until).contains(&row.0) {
                        visitor(row);
                    }
                })?;
            }
        }
        Ok(())
    }

    pub(crate) fn empty(&self) -> bool {
        self.files.is_empty()
    }

    pub(crate) fn clear(&mut self) -> Result<(), TrafficError> {
        self.cleanup()?;
        let rotate_session = !self.cursor.session_id.is_empty();
        let count = self.files.len();
        let next = Cursor {
            first: 0,
            last: 0,
            committed: 0,
            floor: i64::MIN,
            session_id: if rotate_session {
                generate_session_id()
            } else {
                String::new()
            },
            high_water: 0,
            watermark: None,
        };
        if self.cursor == next && count == 0 {
            return Ok(());
        }
        self.publish(next)?;
        if count == 0 {
            return self.sync_publication();
        }
        let removed = self.files.drain(..count).collect::<Vec<_>>();
        self.needs_cleanup = true;
        self.sync_publication()?;
        for s in removed {
            fs::remove_file(path(&self.root, s.id))?;
        }
        sync_directory(&self.root)?;
        self.needs_cleanup = false;
        Ok(())
    }

    fn cleanup(&mut self) -> Result<(), TrafficError> {
        self.sync_publication()?;
        if !self.needs_cleanup {
            return Ok(());
        }
        let (first, last, committed) = (self.cursor.first, self.cursor.last, self.cursor.committed);
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(".sempre-write-") {
                fs::remove_file(entry.path())?;
                continue;
            }
            let Some(id) = name
                .strip_suffix(".jsonl")
                .filter(|v| v.len() == 16)
                .and_then(|v| u64::from_str_radix(v, 16).ok())
            else {
                continue;
            };
            if first == 0 || id < first || id > last {
                fs::remove_file(entry.path())?;
            } else if id == last {
                match entry.metadata()?.len().cmp(&committed) {
                    std::cmp::Ordering::Less => {
                        return Err(TrafficError::Invalid(
                            "committed traffic segment is truncated",
                        ));
                    }
                    std::cmp::Ordering::Greater => {
                        let file = OpenOptions::new().write(true).open(entry.path())?;
                        file.set_len(committed)?;
                        file.sync_all()?;
                    }
                    std::cmp::Ordering::Equal => (),
                }
            }
        }
        sync_directory(&self.root)?;
        self.needs_cleanup = false;
        Ok(())
    }

    fn publish(&mut self, next: Cursor) -> Result<(), TrafficError> {
        let data = serde_json::to_vec(&next)?;
        super::replace_metadata(&self.root, "cursor", &data)?;
        self.cursor = next;
        self.cursor_len = data.len() as u64;
        self.unsynced = true;
        Ok(())
    }

    pub(crate) fn sync_publication(&mut self) -> Result<(), TrafficError> {
        if self.unsynced {
            sync_directory(&self.root)?;
            self.unsynced = false;
        }
        Ok(())
    }

    pub(super) fn settings_replaced(&mut self) -> Result<(), TrafficError> {
        self.unsynced = true;
        self.sync_publication()
    }

    pub(super) fn visible_since(&self, time: i64) -> i64 {
        time.max(self.cursor.floor)
    }

    fn next_segment_id(&self) -> u64 {
        self.cursor.last.max(self.cursor.high_water) + 1
    }

    fn retire(&mut self, count: usize, floor: i64) -> Result<(), TrafficError> {
        let (first, last, committed) = self.files.get(count).map_or((0, 0, 0), |f| {
            (f.id, self.cursor.last, self.cursor.committed)
        });
        let next = Cursor {
            first,
            last,
            committed,
            floor,
            session_id: self.cursor.session_id.clone(),
            high_water: self.cursor.high_water.max(self.cursor.last),
            watermark: self.cursor.watermark.clone(),
        };
        if self.cursor == next {
            return Ok(());
        }
        self.publish(next)?;
        if count == 0 {
            return self.sync_publication();
        }
        let removed = self.files.drain(..count).collect::<Vec<_>>();
        self.needs_cleanup = true;
        self.sync_publication()?;
        for s in removed {
            fs::remove_file(path(&self.root, s.id))?;
        }
        sync_directory(&self.root)?;
        self.needs_cleanup = false;
        Ok(())
    }

    pub(super) fn append_import(
        &mut self,
        rows: &[Row],
        settings: u64,
        limit: Option<u64>,
    ) -> Result<(), TrafficError> {
        self.cleanup()?;
        let unit = self.granularity;
        let target = segment_target(limit);
        let tail = self.files.back();
        let blocks = pack(rows, tail, self.next_segment_id(), target)?;
        let extends = blocks
            .front()
            .is_some_and(|b| Some(b.segment.id) == tail.map(|s| s.id));
        let old_count = self.files.len() - usize::from(extends);
        let required = self
            .files
            .iter()
            .take(old_count)
            .map(|s| charged(s.len, unit))
            .sum::<u64>()
            + blocks
                .iter()
                .map(|b| charged(b.segment.len, unit))
                .sum::<u64>()
            + metadata_budget(settings, old_count + blocks.len(), unit);
        if let Some(limit) = limit
            && required > limit
        {
            return Err(TrafficError::ImportBudget { required, limit });
        }
        self.write_blocks(blocks, None)?;
        self.sync_publication()
    }

    pub(crate) fn persist(
        &mut self,
        rows: &[Row],
        cutoff: i64,
        limit: Option<u64>,
        settings: u64,
    ) -> Result<(), TrafficError> {
        self.persist_with_watermark(rows, cutoff, limit, settings, None)
    }

    pub(crate) fn persist_with_watermark(
        &mut self,
        rows: &[Row],
        cutoff: i64,
        limit: Option<u64>,
        settings: u64,
        next_watermark: Option<SourceWatermark>,
    ) -> Result<(), TrafficError> {
        self.cleanup()?;
        let unit = self.granularity;
        let cutoff = self.visible_since(cutoff);
        let expired = self.files.iter().take_while(|s| s.until < cutoff).count();
        let target = segment_target(limit);
        let next = self.next_segment_id();
        let tail = self.files.back().filter(|_| expired < self.files.len());
        let mut blocks = pack(rows, tail, next, target)?;
        let mut remove = expired;
        let mut quota_floor = self.cursor.floor;
        if let Some(limit) = limit {
            let extends = blocks
                .front()
                .is_some_and(|b| Some(b.segment.id) == tail.map(|s| s.id));
            let old_count = self.files.len() - usize::from(extends);
            let mut size = self
                .files
                .iter()
                .take(old_count)
                .skip(remove)
                .map(|s| charged(s.len, unit))
                .sum::<u64>()
                + blocks
                    .iter()
                    .map(|b| charged(b.segment.len, unit))
                    .sum::<u64>();
            while remove < old_count
                && size + metadata_budget(settings, old_count - remove + blocks.len(), unit) > limit
            {
                size -= charged(self.files[remove].len, unit);
                remove += 1;
            }
            if size + metadata_budget(settings, old_count - remove + blocks.len(), unit) > limit {
                remove = self.files.len();
                if extends {
                    blocks = pack(rows, None, next, target)?;
                }
                size = blocks.iter().map(|b| charged(b.segment.len, unit)).sum();
                while size + metadata_budget(settings, blocks.len(), unit) > limit {
                    let Some(old) = blocks.pop_front() else {
                        return Err(TrafficError::Invalid(
                            "traffic storage limit below metadata size",
                        ));
                    };
                    quota_floor = quota_floor.max(old.segment.until.saturating_add(1));
                    size -= charged(old.segment.len, unit);
                }
            }
        }
        for s in self.files.iter().take(remove).skip(expired) {
            quota_floor = quota_floor.max(s.until.saturating_add(1));
        }
        let floor = self
            .files
            .iter()
            .skip(remove)
            .filter(|s| s.from < cutoff)
            .filter_map(|s| {
                s.minutes
                    .range(self.cursor.floor..cutoff)
                    .next_back()
                    .copied()
            })
            .max()
            .map_or(quota_floor, |time| quota_floor.max(time.saturating_add(1)));
        if remove == self.files.len() {
            while blocks.front().is_some_and(|b| b.segment.until < floor) {
                blocks.pop_front();
            }
        }
        // `retire` preserves the previous watermark; `write_blocks` atomically commits the new watermark.
        self.retire(remove, floor)?;
        self.write_blocks(blocks, next_watermark)
    }

    fn write_blocks(
        &mut self,
        blocks: VecDeque<Block>,
        next_watermark: Option<SourceWatermark>,
    ) -> Result<(), TrafficError> {
        if blocks.is_empty() {
            if let Some(wm) = next_watermark
                && self.cursor.watermark.as_ref() != Some(&wm)
            {
                let mut next = self.cursor.clone();
                next.watermark = Some(wm);
                self.publish(next)?;
            }
            return Ok(());
        }
        self.needs_cleanup = true;
        let first = self.files.front().map_or(blocks[0].segment.id, |s| s.id);
        let mut created = false;
        for block in &blocks {
            let existing = self.files.back().is_some_and(|s| s.id == block.segment.id);
            let mut options = OpenOptions::new();
            options.write(true).append(true).create_new(!existing);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(path(&self.root, block.segment.id))?;
            file.write_all(&block.bytes)?;
            file.sync_all()?;
            created |= !existing;
        }
        if created {
            sync_directory(&self.root)?;
        }
        let last = &blocks.back().expect("nonempty batch").segment;
        let high_water = self.cursor.high_water.max(last.id);
        let watermark = next_watermark.or_else(|| self.cursor.watermark.clone());
        self.publish(Cursor {
            first,
            last: last.id,
            committed: last.len,
            floor: self.cursor.floor,
            session_id: self.cursor.session_id.clone(),
            high_water,
            watermark,
        })?;
        for b in blocks {
            if self.files.back().is_some_and(|s| s.id == b.segment.id) {
                self.files.pop_back();
            }
            self.files.push_back(b.segment);
        }
        self.needs_cleanup = false;
        Ok(())
    }
}
