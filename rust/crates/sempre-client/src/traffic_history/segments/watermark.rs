use super::{Row, Segments, TrafficError, charged, metadata_budget, path};
use crate::traffic_history::cursor::{SourceWatermark, generate_session_id, read_rows_range};

impl Segments {
    pub(crate) fn ensure_session_id(&mut self) -> Result<String, TrafficError> {
        if self.cursor.session_id.is_empty() {
            let mut next = self.cursor.clone();
            next.session_id = generate_session_id();
            self.publish(next)?;
            self.sync_publication()?;
        }
        Ok(self.cursor.session_id.clone())
    }

    #[cfg(test)]
    pub(crate) fn session_id(&self) -> &str {
        &self.cursor.session_id
    }

    pub(crate) fn source_watermark(&self) -> Option<&SourceWatermark> {
        self.cursor.watermark.as_ref()
    }

    pub(in crate::traffic_history) fn current_tail_watermark(&self) -> Option<SourceWatermark> {
        if self.cursor.session_id.is_empty() {
            return None;
        }
        let tail = self.files.back()?;
        Some(SourceWatermark {
            session_id: self.cursor.session_id.clone(),
            seg_id: tail.id,
            committed_offset: tail.len,
        })
    }

    pub(in crate::traffic_history) fn visit_after_watermark(
        &self,
        watermark: Option<&SourceWatermark>,
        since: i64,
        until: i64,
        mut visitor: impl FnMut(Row),
    ) -> Result<(), TrafficError> {
        let since = since.max(self.cursor.floor);
        let matching_wm = watermark.filter(|wm| wm.session_id == self.cursor.session_id);
        for s in &self.files {
            let start = match matching_wm {
                Some(wm) if s.id < wm.seg_id => continue,
                Some(wm) if s.id == wm.seg_id => wm.committed_offset.min(s.len),
                _ => 0,
            };
            if start < s.len && s.until >= since && s.from <= until {
                read_rows_range(&path(&self.root, s.id), start, s.len, |row| {
                    if (since..=until).contains(&row.0) {
                        visitor(row);
                    }
                })?;
            }
        }
        Ok(())
    }

    pub(crate) fn read_unsynced_since(
        &self,
        watermark: Option<&SourceWatermark>,
    ) -> Result<(Vec<Row>, Option<SourceWatermark>), TrafficError> {
        let Some(next_wm) = self.current_tail_watermark() else {
            return Ok((Vec::new(), None));
        };
        if watermark == Some(&next_wm) {
            return Ok((Vec::new(), None));
        }
        let mut rows = Vec::new();
        self.visit_after_watermark(watermark, i64::MIN, i64::MAX, |row| rows.push(row))?;
        Ok((rows, Some(next_wm)))
    }

    pub(in crate::traffic_history) fn unsynced_bytes(
        &self,
        watermark: Option<&SourceWatermark>,
    ) -> u64 {
        let matching_wm = watermark.filter(|wm| wm.session_id == self.cursor.session_id);
        self.files
            .iter()
            .map(|s| match matching_wm {
                Some(wm) if s.id < wm.seg_id => 0,
                Some(wm) if s.id == wm.seg_id => s.len.saturating_sub(wm.committed_offset),
                _ => s.len,
            })
            .sum()
    }

    /// Evicts oldest RAM segments when above `memory_limit`: synced segments first (0 loss),
    /// then oldest unsynced segments if still above `memory_limit` (returning dropped time spans).
    pub(crate) fn evict_for_ram_budget(
        &mut self,
        memory_limit: u64,
        settings_len: u64,
        watermark: Option<&SourceWatermark>,
    ) -> Result<Vec<(i64, i64)>, TrafficError> {
        self.cleanup()?;
        if self.budget_bytes(settings_len) <= memory_limit || self.files.is_empty() {
            return Ok(Vec::new());
        }
        let unit = self.granularity;
        let matching_wm = watermark.filter(|wm| wm.session_id == self.cursor.session_id);
        let mut total_charged: u64 = self.files.iter().map(|s| charged(s.len, unit)).sum();
        let mut remove = 0;
        let mut dropped_unsynced = Vec::new();
        let mut floor = self.cursor.floor;

        while remove < self.files.len()
            && total_charged + metadata_budget(settings_len, self.files.len() - remove, unit)
                > memory_limit
        {
            let seg = &self.files[remove];
            let unsynced_start = match matching_wm {
                Some(wm) if seg.id < wm.seg_id => seg.len,
                Some(wm) if seg.id == wm.seg_id => wm.committed_offset.min(seg.len),
                _ => 0,
            };
            if unsynced_start < seg.len {
                let mut min_t = i64::MAX;
                let mut max_t = i64::MIN;
                read_rows_range(&path(&self.root, seg.id), unsynced_start, seg.len, |row| {
                    min_t = min_t.min(row.0);
                    max_t = max_t.max(row.0);
                })?;
                if min_t <= max_t {
                    dropped_unsynced.push((min_t, max_t));
                }
                floor = floor.max(seg.until.saturating_add(1));
            }
            total_charged -= charged(seg.len, unit);
            remove += 1;
        }
        if remove > 0 {
            self.retire(remove, floor)?;
        }
        Ok(dropped_unsynced)
    }
}
