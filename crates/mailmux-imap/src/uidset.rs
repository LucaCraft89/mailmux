//! Compact sorted set of UIDs stored as inclusive ranges; serialises as an IMAP
//! sequence-set string such as `"1:500,502,510:900"`.

use std::fmt;
use std::ops::RangeInclusive;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UidSet {
    /// Sorted, non-overlapping, non-adjacent inclusive ranges.
    ranges: Vec<(u32, u32)>,
}

impl UidSet {
    pub fn from_uids(mut uids: Vec<u32>) -> Self {
        uids.sort_unstable();
        uids.dedup();
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for u in uids {
            match ranges.last_mut() {
                Some((_, hi)) if u == *hi + 1 => *hi = u,
                _ => ranges.push((u, u)),
            }
        }
        UidSet { ranges }
    }

    fn from_ranges(mut rs: Vec<(u32, u32)>) -> Self {
        rs.sort_unstable();
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for (lo, hi) in rs {
            match ranges.last_mut() {
                Some((_, phi)) if lo <= phi.saturating_add(1) => *phi = (*phi).max(hi),
                _ => ranges.push((lo, hi)),
            }
        }
        UidSet { ranges }
    }

    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn len(&self) -> u64 {
        self.ranges.iter().map(|(a, b)| u64::from(b - a) + 1).sum()
    }

    pub fn contains(&self, uid: u32) -> bool {
        self.ranges
            .binary_search_by(|&(lo, hi)| {
                if hi < uid {
                    std::cmp::Ordering::Less
                } else if lo > uid {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok()
    }

    pub fn iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.ranges.iter().flat_map(|&(a, b)| a..=b)
    }

    pub fn insert_all(&mut self, uids: impl IntoIterator<Item = u32>) {
        let mut rs = std::mem::take(&mut self.ranges);
        rs.extend(uids.into_iter().map(|u| (u, u)));
        *self = UidSet::from_ranges(rs);
    }

    pub fn intersect(&self, other: &UidSet) -> UidSet {
        let (mut i, mut j) = (0, 0);
        let mut out = Vec::new();
        while i < self.ranges.len() && j < other.ranges.len() {
            let (a1, b1) = self.ranges[i];
            let (a2, b2) = other.ranges[j];
            let lo = a1.max(a2);
            let hi = b1.min(b2);
            if lo <= hi {
                out.push((lo, hi));
            }
            if b1 < b2 {
                i += 1;
            } else {
                j += 1;
            }
        }
        UidSet { ranges: out }
    }

    pub fn difference(&self, other: &UidSet) -> UidSet {
        let mut out = Vec::new();
        let mut j = 0;
        for &(lo, hi) in &self.ranges {
            let mut cur = lo;
            while j < other.ranges.len() && other.ranges[j].1 < cur {
                j += 1;
            }
            let mut k = j;
            let mut done = false;
            while k < other.ranges.len() && other.ranges[k].0 <= hi {
                let (olo, ohi) = other.ranges[k];
                if olo > cur {
                    out.push((cur, olo - 1));
                }
                if ohi >= hi {
                    done = true;
                    break;
                }
                cur = cur.max(ohi + 1);
                k += 1;
            }
            if !done && cur <= hi {
                out.push((cur, hi));
            }
        }
        UidSet { ranges: out }
    }

    pub fn from_inclusive(ranges: &[RangeInclusive<u32>]) -> Self {
        UidSet::from_ranges(ranges.iter().map(|r| (*r.start(), *r.end())).collect())
    }
}

/// Format sorted UIDs as an IMAP sequence set.
pub(crate) fn seq_set(uids: &[u32]) -> String {
    UidSet::from_uids(uids.to_vec()).to_string()
}

impl fmt::Display for UidSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, (a, b)) in self.ranges.iter().enumerate() {
            if i > 0 {
                f.write_str(",")?;
            }
            if a == b {
                write!(f, "{a}")?;
            } else {
                write!(f, "{a}:{b}")?;
            }
        }
        Ok(())
    }
}

impl std::str::FromStr for UidSet {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        let mut rs = Vec::new();
        for part in s.split(',').filter(|p| !p.is_empty()) {
            let (a, b) = match part.split_once(':') {
                Some((a, b)) => (a, b),
                None => (part, part),
            };
            let a: u32 = a.parse().map_err(|_| format!("bad uid set {s:?}"))?;
            let b: u32 = b.parse().map_err(|_| format!("bad uid set {s:?}"))?;
            rs.push((a.min(b), a.max(b)));
        }
        Ok(UidSet::from_ranges(rs))
    }
}

impl Serialize for UidSet {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for UidSet {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops() {
        let a = UidSet::from_uids(vec![1, 2, 3, 5, 7, 8, 9, 20]);
        assert_eq!(a.to_string(), "1:3,5,7:9,20");
        assert_eq!(a.len(), 8);
        assert!(a.contains(8) && !a.contains(6));
        let b = UidSet::from_uids(vec![2, 7, 8, 9, 10, 20]);
        assert_eq!(a.difference(&b).to_string(), "1,3,5");
        assert_eq!(a.intersect(&b).to_string(), "2,7:9,20");
        let big = UidSet::from_inclusive(std::slice::from_ref(&(1..=1_000_000)));
        assert_eq!(a.intersect(&big), a);
        assert!(a.difference(&big).is_empty());
        let parsed: UidSet = "20,1:3,5,7:9".parse().unwrap();
        assert_eq!(parsed, a);
        let mut c = a.clone();
        c.insert_all([4, 6]);
        assert_eq!(c.to_string(), "1:9,20");
        assert_eq!(serde_json::to_string(&a).unwrap(), "\"1:3,5,7:9,20\"");
        assert_eq!(seq_set(&[9, 3, 4]), "3:4,9");
    }
}
