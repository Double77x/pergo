//! Version-scoped matching for targets whose display name includes a version,
//! for example `Python 3.12.10`.
//!
//! Versioned programs can share one folder or registry key between versions
//! (`Programs\Python`, `Python\PythonCore`, `Python.File` file associations).
//! When the target name has an explicit version, a match that carries another
//! version is rejected, and matches that carry no version (shared items) are
//! held back as neutral until the scan proves that no other version exists.
//! Programs without a version in the name keep the plain token rules.

use crate::base::model::CleanupTarget;
use crate::cleanup::leftover_data;
use crate::cleanup::leftover_scan::tokens::lower_for_match;

/// Result of matching a text against the version scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    /// The text carries the target version (or shares its version series).
    Same,
    /// The text carries a different version of the same family.
    Other,
    /// The text mentions the family with no version (shared item).
    Neutral,
    /// The text does not mention the family in a scoped way.
    NoMatch,
}

#[derive(Clone, Debug)]
pub(super) struct VersionScope {
    /// Base words from the display name without the version token.
    family: Vec<String>,
    /// Target version parts, for example `[3, 12, 10]`.
    version: Vec<u64>,
}

fn parse_dotted(text: &str) -> Option<(Vec<u64>, usize)> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() {
        return None;
    }
    let mut parts = Vec::new();
    let mut index = 0usize;
    loop {
        let start = index;
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index == start {
            break;
        }
        let part = text[start..index].parse::<u64>().ok()?;
        parts.push(part);
        if index + 1 < bytes.len() && bytes[index] == b'.' && bytes[index + 1].is_ascii_digit() {
            index += 1;
        } else {
            break;
        }
    }
    (parts.len() >= 2).then_some((parts, index))
}

fn digit_width(value: u64) -> usize {
    value.to_string().len()
}

fn same_series(candidate: &[u64], target: &[u64]) -> bool {
    let count = candidate.len().min(target.len());
    count > 0 && candidate[..count] == target[..count]
}

/// Parse a standalone dotted version used as a folder or key name, for example
/// `3.12` or `3.12-32`. Compact names (no dot) return `None`.
pub(super) fn parse_standalone_version(name: &str) -> Option<Vec<u64>> {
    let trimmed = name.trim();
    let trimmed = trimmed
        .strip_prefix(['v', 'V'])
        .unwrap_or(trimmed)
        .trim_start_matches(['(', ' ', '-']);
    let end = trimmed
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(trimmed.len());
    let core = trimmed[..end].trim_end_matches('.');
    let (parts, consumed) = parse_dotted(core)?;
    (consumed == core.len()).then_some(parts)
}

impl VersionScope {
    /// Build a scope when the display name carries an explicit dotted version.
    /// Returns `None` for unversioned names so single-install behavior stays
    /// unchanged.
    pub(super) fn for_target(target: &CleanupTarget) -> Option<Self> {
        let name = target.name.trim();
        let bytes = name.as_bytes();
        let mut found: Option<(Vec<u64>, usize, usize)> = None;
        let mut index = 0usize;
        while index < bytes.len() {
            if bytes[index].is_ascii_digit() {
                let start = index;
                if let Some((parts, consumed)) = parse_dotted(&name[start..]) {
                    found = Some((parts, start, start + consumed));
                    break;
                }
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
            } else {
                index += 1;
            }
        }
        let (version, start, end) = found?;
        let mut rest = String::with_capacity(name.len());
        rest.push_str(&name[..start]);
        rest.push(' ');
        rest.push_str(&name[end..]);
        let mut family = Vec::new();
        for word in rest.split(|c: char| !c.is_alphanumeric()) {
            if word.chars().count() < 4 || word.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let lower = word.to_lowercase();
            if leftover_data::is_stop_word(&lower) || family.contains(&lower) {
                continue;
            }
            family.push(lower);
        }
        if family.is_empty() {
            return None;
        }
        Some(Self { family, version })
    }

    /// Classify already parsed version parts against the target.
    pub(super) fn classify_parts(&self, parts: &[u64]) -> Class {
        self.compare(parts)
    }

    pub(super) fn mentions_family_loose(&self, text: &str) -> bool {
        let lower = lower_for_match(text);
        self.family.iter().any(|word| lower.contains(word.as_str()))
    }

    fn parse_compact(&self, digits: &str) -> Option<Vec<u64>> {
        if digits.is_empty() {
            return None;
        }
        let mut rest = digits;
        let mut parts = Vec::new();
        let widths: Vec<usize> = self
            .version
            .iter()
            .take(3)
            .map(|part| digit_width(*part))
            .collect();
        let major_width = widths.first().copied().unwrap_or(1).max(1);
        if rest.len() <= major_width {
            parts.push(rest.parse::<u64>().ok()?);
            return Some(parts);
        }
        parts.push(rest[..major_width].parse::<u64>().ok()?);
        rest = &rest[major_width..];
        let mut part_index = 1usize;
        while !rest.is_empty() && parts.len() < 3 {
            let width = widths.get(part_index).copied().unwrap_or(rest.len()).max(1);
            let take = width.min(rest.len());
            parts.push(rest[..take].parse::<u64>().ok()?);
            rest = &rest[take..];
            part_index += 1;
        }
        Some(parts)
    }

    fn compare(&self, parts: &[u64]) -> Class {
        if parts.len() == 1 && parts[0] == self.version[0] {
            // A major-only name such as `python3` is shared by the series.
            return Class::Neutral;
        }
        if same_series(parts, &self.version) {
            Class::Same
        } else {
            Class::Other
        }
    }

    /// Find a version written after the family word: dotted (`3.12.10`),
    /// compact (`312`, `31210`), or later in the same name component
    /// (`pythoncore-3.15-64`).
    fn version_after(&self, rest: &str) -> Option<Vec<u64>> {
        let trimmed = rest.trim_start_matches([' ', '\t', '-', '_', '.', '(']);
        let trimmed = if let Some(after_v) = trimmed.strip_prefix('v')
            && after_v.as_bytes().first().is_some_and(u8::is_ascii_digit)
        {
            after_v
        } else {
            trimmed
        };
        if let Some((parts, _)) = parse_dotted(trimmed) {
            return Some(parts);
        }
        let digit_len = trimmed.bytes().take_while(u8::is_ascii_digit).count();
        if digit_len >= 1 {
            let digits = &trimmed[..digit_len];
            let next = trimmed[digit_len..].chars().next();
            if next.is_none_or(|c| !c.is_ascii_alphanumeric()) || digit_len >= 2 {
                return self.parse_compact(digits);
            }
        }
        let segment = trimmed
            .split(['\\', '/', ' ', '\t'])
            .next()
            .unwrap_or(trimmed);
        let bytes = segment.as_bytes();
        let mut index = 0usize;
        while index < bytes.len() {
            if bytes[index].is_ascii_digit() {
                if let Some((parts, _)) = parse_dotted(&segment[index..]) {
                    return Some(parts);
                }
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
            } else {
                index += 1;
            }
        }
        None
    }

    fn is_family_boundary(lower: &str, position: usize) -> bool {
        position == 0
            || lower[..position]
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphabetic())
    }

    fn classify_occurrences(&self, lower: &str, boundary: bool) -> Class {
        let mut saw_same = false;
        let mut saw_other = false;
        let mut saw_neutral = false;
        for word in &self.family {
            let mut start = 0usize;
            while let Some(found) = lower[start..].find(word.as_str()) {
                let at = start + found;
                let end = at + word.len();
                start = at + 1;
                if boundary && !Self::is_family_boundary(lower, at) {
                    continue;
                }
                match self.version_after(&lower[end..]) {
                    Some(parts) => match self.compare(&parts) {
                        Class::Same => saw_same = true,
                        Class::Other => saw_other = true,
                        Class::Neutral | Class::NoMatch => saw_neutral = true,
                    },
                    None => saw_neutral = true,
                }
            }
        }
        if saw_same {
            Class::Same
        } else if saw_other {
            Class::Other
        } else if saw_neutral {
            Class::Neutral
        } else {
            Class::NoMatch
        }
    }

    /// Classify a text whose family occurrence must start a word.
    pub(super) fn classify_lower(&self, lower: &str) -> Class {
        self.classify_occurrences(lower, true)
    }

    /// Classify a child name for shared-container evidence; family may appear
    /// inside another word, for example `cpython-3.14.11` or
    /// `pythoncore-3.15-64`. Returns `None` when the child has no version.
    pub(super) fn classify_loose(&self, text: &str) -> Option<Class> {
        let lower = lower_for_match(text);
        let class = self.classify_occurrences(&lower, false);
        matches!(class, Class::Same | Class::Other).then_some(class)
    }

    /// True when an installed program name (lowercase) belongs to another
    /// version or another shared installation of the same family.
    pub(super) fn other_installed(&self, lower_name: &str) -> bool {
        matches!(
            self.classify_lower(lower_name),
            Class::Other | Class::Neutral
        )
    }
}
