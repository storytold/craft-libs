//! Collect range membership before revision interning by name loses that distinction.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::DocxError;

pub(super) type Membership = [Option<(usize, u32)>; 2];

#[derive(Default)]
pub(super) struct StoryRanges {
    pub(super) id: Option<usize>,
    pub(super) open: [Vec<Open>; 2],
    pub(super) closed_here: [Option<Open>; 2],
    pub(super) in_wrapper: [bool; 2],
    pub(super) membership: Membership,
}

pub(super) struct Open {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) range: Option<usize>,
}

struct Range {
    story: usize,
    side: usize,
    name: String,
    stamp: Option<String>,
    revision: Option<u32>,
    closed: bool,
    invalid: bool,
}

#[derive(Default)]
pub(super) struct Stamps {
    ranges: Vec<Range>,
    keys: HashMap<(usize, usize, String), Option<usize>>,
    stories: usize,
    overflow: bool,
    saw_stamp: bool,
}

impl Stamps {
    pub(super) fn new_story(&mut self) -> usize {
        let story = self.stories;
        self.stories += 1;
        story
    }

    pub(super) fn start(&mut self, story: usize, side: usize, id: &str, name: &str, stamp: Option<&str>) -> Option<usize> {
        let stamp = stamp.filter(|s| !s.is_empty() && s.len() <= 128);
        self.saw_stamp |= stamp.is_some();
        if self.ranges.len() >= super::MAX_MOVES {
            self.overflow = true;
            return None;
        }
        let index = self.ranges.len();
        let previous = self.keys.insert((story, side, id.to_owned()), Some(index));
        if let Some(Some(previous)) = previous {
            self.ranges[previous].invalid = true;
        }
        self.ranges.push(Range {
            story,
            side,
            name: name.to_owned(),
            stamp: stamp.map(str::to_owned),
            revision: None,
            closed: false,
            invalid: name.is_empty() || id.parse::<i64>().is_err() || previous.is_some(),
        });
        Some(index)
    }

    pub(super) fn close(&mut self, index: Option<usize>, valid_boundary: bool) {
        if let Some(range) = index.and_then(|i| self.ranges.get_mut(i)) {
            range.closed = true;
            range.invalid |= !valid_boundary;
        }
    }

    pub(super) fn overlap(&mut self, new: Option<usize>, open: &[Open]) {
        for i in new.into_iter().chain(open.iter().filter_map(|r| r.range)) {
            self.ranges[i].invalid = true;
        }
    }

    pub(super) fn unmatched_end(&mut self, story: usize, side: usize, id: &str) {
        if self.keys.len() >= super::MAX_MOVES {
            self.overflow = true;
        } else if let Some(Some(i)) = self.keys.insert((story, side, id.to_owned()), None) {
            self.ranges[i].invalid = true;
        }
    }

    /// Credit a range selected when the content was read, even if a field emits it after the range closes.
    pub(super) fn member(&mut self, index: Option<usize>, revision: u32) {
        if let Some(range) = index.and_then(|i| self.ranges.get_mut(i)) {
            range.invalid |= *range.revision.get_or_insert(revision) != revision;
        }
    }

    pub(super) fn is_stamped(&self, index: usize) -> bool {
        self.ranges.get(index).is_some_and(|r| r.stamp.is_some())
    }

    pub(super) fn verified(&self, linked: &HashSet<String>, package: &crate::package::Package) -> Result<BTreeMap<u32, String>, DocxError> {
        if !self.saw_stamp {
            return Ok(BTreeMap::new());
        }
        // Without a complete index we can't distinguish valid pairs from ambiguous ones.
        // Returning an empty map would let a subsequent save discard even unrelated valid stamps.
        if self.overflow {
            return Err(DocxError::Limit("move pair index: too many story move ranges".into()));
        }
        let counts = package.move_stamp_counts()?;
        let mut pairs = HashMap::<&str, Vec<&Range>>::new();
        let mut names = HashMap::<&str, usize>::new();
        for range in &self.ranges {
            *names.entry(&range.name).or_default() += 1;
            if let Some(stamp) = &range.stamp {
                pairs.entry(stamp).or_default().push(range);
            }
        }
        let mut verified = BTreeMap::new();
        for (stamp, ranges) in pairs {
            let first = ranges[0];
            let mut ends = [None; 2];
            let complete =
                linked.contains(&first.name) && names.get(first.name.as_str()) == Some(&ranges.len()) && counts.get(stamp) == Some(&ranges.len());
            if complete
                && ranges.iter().all(|r| {
                    r.name == first.name
                        && r.story == first.story
                        && r.closed
                        && !r.invalid
                        && r.revision.is_some_and(|rev| *ends[r.side].get_or_insert(rev) == rev)
                })
                && let [Some(from), Some(to)] = ends
            {
                verified.insert(from, stamp.to_owned());
                verified.insert(to, stamp.to_owned());
            } else {
                log::warn!("docx: ignoring incomplete or ambiguous move pair stamp");
            }
        }
        Ok(verified)
    }
}
