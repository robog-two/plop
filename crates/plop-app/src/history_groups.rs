//! Presentation only: consolidates a history list by age. The stored history
//! is never changed.

/// How many of the newest edits are always listed one by one.
pub const INDIVIDUAL: usize = 5;
const MINUTE: i64 = 60;
const TEN_MINUTES: i64 = 10 * MINUTE;
const HOUR: i64 = 6 * TEN_MINUTES;

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Entry {
    Edit(i64),
    /// Two or more edits that share a time window, newest first.
    Group {
        ids: Vec<i64>,
        newest: i64,
        oldest: i64,
    },
}

/// The window length used for an edit of this age: one minute for the first
/// ten minutes, ten minutes for the first hour, then one hour.
fn window(age: i64) -> i64 {
    if age < TEN_MINUTES {
        MINUTE
    } else if age < HOUR {
        TEN_MINUTES
    } else {
        HOUR
    }
}

/// Takes `(timestamp, id)` pairs and returns entries newest first. The newest
/// five edits stay single. Older edits that fall in the same window join one
/// group. Every id appears exactly once.
pub fn consolidate(edits: &[(i64, i64)], now: i64) -> Vec<Entry> {
    let mut sorted = edits.to_vec();
    sorted.sort_by(|a, b| b.cmp(a));
    let mut out: Vec<Entry> = Vec::new();
    let mut open: Option<(i64, i64)> = None; // (window length, window index)
    let mut times: Vec<(i64, i64)> = Vec::new(); // members of the open run
    fn flush(out: &mut Vec<Entry>, times: &mut Vec<(i64, i64)>) {
        match times.len() {
            0 => {}
            1 => out.push(Entry::Edit(times[0].1)),
            _ => out.push(Entry::Group {
                ids: times.iter().map(|(_, id)| *id).collect(),
                newest: times[0].0,
                oldest: times[times.len() - 1].0,
            }),
        }
        times.clear();
    }
    for (position, (stamp, id)) in sorted.into_iter().enumerate() {
        if position < INDIVIDUAL {
            out.push(Entry::Edit(id));
            continue;
        }
        let length = window(now - stamp);
        let key = (length, stamp.div_euclid(length));
        if open != Some(key) {
            flush(&mut out, &mut times);
            open = Some(key);
        }
        times.push((stamp, id));
    }
    flush(&mut out, &mut times);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000_000;

    fn ids(entries: &[Entry]) -> Vec<i64> {
        entries
            .iter()
            .flat_map(|entry| match entry {
                Entry::Edit(id) => vec![*id],
                Entry::Group { ids, .. } => ids.clone(),
            })
            .collect()
    }

    /// Edits `back` seconds old, ids counting up with the timestamp.
    fn aged(back: &[i64]) -> Vec<(i64, i64)> {
        let mut sorted = back.to_vec();
        sorted.sort_by(|a, b| b.cmp(a));
        sorted
            .iter()
            .enumerate()
            .map(|(i, age)| (NOW - age, i as i64 + 1))
            .collect()
    }

    #[test]
    fn empty_history_has_no_entries() {
        assert!(consolidate(&[], NOW).is_empty());
    }

    #[test]
    fn fewer_than_six_edits_stay_single() {
        let edits = aged(&[5000, 4000, 3000, 2000, 1000]);
        let out = consolidate(&edits, NOW);
        assert_eq!(out.len(), 5);
        assert!(out.iter().all(|entry| matches!(entry, Entry::Edit(_))));
    }

    #[test]
    fn newest_five_are_single_even_when_close_together() {
        let edits: Vec<_> = (0..8).map(|i| (NOW - i, 100 - i)).collect();
        let out = consolidate(&edits, NOW);
        assert!(out[..5].iter().all(|entry| matches!(entry, Entry::Edit(_))));
        assert_eq!(out[0], Entry::Edit(100));
        assert_eq!(out.len(), 6);
    }

    #[test]
    fn same_minute_edits_beyond_five_group_together() {
        let base = (NOW / 60) * 60 - 120; // start of a minute two minutes back
        let mut edits = vec![(NOW, 20), (NOW - 1, 19), (NOW - 2, 18), (NOW - 3, 17), (NOW - 4, 16)];
        edits.extend([(base + 40, 3), (base + 20, 2), (base + 5, 1)]);
        let out = consolidate(&edits, NOW);
        assert_eq!(
            out[5],
            Entry::Group { ids: vec![3, 2, 1], newest: base + 40, oldest: base + 5 }
        );
        assert_eq!(out.len(), 6);
    }

    #[test]
    fn different_minutes_do_not_merge_and_lone_edits_stay_single() {
        let base = (NOW / 60) * 60 - 600 + 60; // inside the minute tier
        let mut edits: Vec<(i64, i64)> = (0..5).map(|i| (NOW - i, 50 - i)).collect();
        edits.extend([(base + 130, 3), (base + 10, 2), (base + 5, 1)]);
        let out = consolidate(&edits, NOW);
        assert_eq!(out[5], Entry::Edit(3));
        assert!(matches!(&out[6], Entry::Group { ids, .. } if ids == &vec![2, 1]));
    }

    #[test]
    fn tiers_change_at_ten_minutes_and_one_hour() {
        assert_eq!(window(0), 60);
        assert_eq!(window(599), 60);
        assert_eq!(window(600), 600);
        assert_eq!(window(3599), 600);
        assert_eq!(window(3600), 3600);
        assert_eq!(window(10 * 86400), 3600);
    }

    #[test]
    fn ten_minute_tier_groups_by_ten_minute_window() {
        let now = 36_000; // aligned to an hour
        let mut edits: Vec<(i64, i64)> = (0..5).map(|i| (now - i, 50 - i)).collect();
        // ages 20 to 30 minutes: windows [now-1800, now-1200) and below
        edits.extend([(now - 1300, 3), (now - 1500, 2), (now - 1700, 1)]);
        let out = consolidate(&edits, now);
        assert_eq!(out.len(), 6);
        assert!(matches!(&out[5], Entry::Group { ids, .. } if ids == &vec![3, 2, 1]));
    }

    #[test]
    fn hour_tier_groups_per_hour_across_hours() {
        let now = 100 * 3600;
        let mut edits: Vec<(i64, i64)> = (0..5).map(|i| (now - i, 90 - i)).collect();
        // two edits in hour 97 (ids 5,4) and two in hour 96 (ids 3, 2), one in 95
        edits.extend([
            (97 * 3600 + 3000, 5),
            (97 * 3600 + 10, 4),
            (96 * 3600 + 900, 3),
            (96 * 3600 + 100, 2),
            (95 * 3600, 1),
        ]);
        let out = consolidate(&edits, now);
        assert_eq!(out.len(), 8);
        assert!(matches!(&out[5], Entry::Group { ids, .. } if ids == &vec![5, 4]));
        assert!(matches!(&out[6], Entry::Group { ids, .. } if ids == &vec![3, 2]));
        assert_eq!(out[7], Entry::Edit(1));
    }

    #[test]
    fn order_is_newest_first_whatever_the_input_order() {
        let mut edits = aged(&[9000, 8000, 7000, 6000, 5000, 4000, 3000, 2000, 1000]);
        edits.reverse();
        let out = consolidate(&edits, NOW);
        let stamps: Vec<i64> = ids(&out)
            .iter()
            .map(|id| edits.iter().find(|(_, i)| i == id).unwrap().0)
            .collect();
        assert!(stamps.windows(2).all(|pair| pair[0] >= pair[1]));
    }

    #[test]
    fn every_edit_appears_exactly_once() {
        let edits: Vec<(i64, i64)> = (0..300).map(|i| (NOW - i * 97, 1000 - i)).collect();
        let out = consolidate(&edits, NOW);
        let mut seen = ids(&out);
        assert_eq!(seen.len(), edits.len());
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), edits.len());
    }

    #[test]
    fn expanding_a_group_lists_all_members() {
        let now = 100 * 3600;
        let mut edits: Vec<(i64, i64)> = (0..5).map(|i| (now - i, 90 - i)).collect();
        edits.extend((0..4).map(|i| (96 * 3600 + i * 60, 10 + i)));
        let out = consolidate(&edits, now);
        match &out[5] {
            Entry::Group { ids, .. } => {
                let mut members = ids.clone();
                members.sort();
                assert_eq!(members, vec![10, 11, 12, 13]);
            }
            other => panic!("expected group, got {other:?}"),
        }
    }
}
