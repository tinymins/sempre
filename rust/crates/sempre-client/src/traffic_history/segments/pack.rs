use std::collections::{BTreeSet, VecDeque};

use super::{Row, TrafficError};

const SEGMENT_BYTES: u64 = 128 * 1024;
const BLOCK: u64 = 4096;
const DAY: i64 = 86_400_000;

#[derive(Clone)]
pub(super) struct Segment {
    pub(super) id: u64,
    pub(super) len: u64,
    pub(super) from: i64,
    pub(super) until: i64,
    pub(super) minutes: BTreeSet<i64>,
}

pub(super) struct Block {
    pub(super) segment: Segment,
    pub(super) bytes: Vec<u8>,
}

pub(super) fn segment_target(limit: Option<u64>) -> u64 {
    limit.map_or(SEGMENT_BYTES, |n| (n / 32).clamp(BLOCK, SEGMENT_BYTES))
}

pub(super) fn pack(
    rows: &[Row],
    tail: Option<&Segment>,
    mut next: u64,
    target: u64,
) -> Result<VecDeque<Block>, TrafficError> {
    let mut result = VecDeque::<Block>::new();
    let mut line = Vec::new();
    for row in rows {
        line.clear();
        serde_json::to_writer(&mut line, row)?;
        line.push(b'\n');
        let len = line.len() as u64;
        let active = result.back().map(|b| &b.segment).or(tail);
        let fits = active.is_some_and(|s| {
            s.len + len <= target && s.from.div_euclid(DAY) == row.0.div_euclid(DAY)
        });
        if result.is_empty() || !fits {
            let segment = if fits {
                tail.expect("existing active segment").clone()
            } else {
                let id = next;
                next += 1;
                Segment {
                    id,
                    len: 0,
                    from: row.0,
                    until: row.0,
                    minutes: BTreeSet::new(),
                }
            };
            result.push_back(Block {
                segment,
                bytes: Vec::new(),
            });
        }
        let b = result.back_mut().expect("active segment");
        b.segment.minutes.insert(row.0);
        b.segment.len += len;
        b.segment.from = b.segment.from.min(row.0);
        b.segment.until = b.segment.until.max(row.0);
        b.bytes.extend_from_slice(&line);
    }
    Ok(result)
}
