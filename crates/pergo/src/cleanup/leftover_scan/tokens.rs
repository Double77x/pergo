//! Token builder and case-insensitive word-boundary matcher.

use crate::base::model::{CleanupTarget, InstalledProgram};
use crate::cleanup::leftover_data::{self, PUBLISHER_BLACKLIST};
use crate::system::registry::{Root, View};

pub(super) fn normalize_text(text: &str) -> String {
    text.trim().to_lowercase()
}

/// Lowercase `text` with `/` normalized to `\`, for one-pass matching by
/// both [`Tokens::any_word_lower`] and the guard's mention check. The slash
/// swap cannot change word-boundary results: both characters are
/// non-alphabetic, and lowercasing does not affect `/`.
pub(super) fn lower_for_match(text: &str) -> String {
    let mut lower = text.to_lowercase();
    if lower.contains('/') {
        lower = lower.replace('/', "\\");
    }
    lower
}

pub(super) fn compact_alnum(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Case-insensitive substring match, optionally requiring that the match
/// starts at a non-alphabetic boundary.
#[cfg(test)]
pub(super) fn token_matches(text: &str, token: &str, boundary: bool) -> bool {
    if token.is_empty() {
        return false;
    }
    token_matches_lower(&text.to_lowercase(), token, boundary)
}

/// Same as `token_matches` for text that is already lowercase.
pub(super) fn token_matches_lower(lower: &str, token: &str, boundary: bool) -> bool {
    if token.is_empty() {
        return false;
    }
    let mut start = 0usize;
    while let Some(pos) = lower[start..].find(token) {
        let at = start + pos;
        if !boundary || at == 0 {
            return true;
        }
        let before = lower[..at].chars().next_back();
        if before.is_none_or(|c| !c.is_alphabetic()) {
            return true;
        }
        start = at + 1;
        if start >= lower.len() {
            break;
        }
        while start < lower.len() && !lower.is_char_boundary(start) {
            start += 1;
        }
    }
    false
}

fn add_limited(out: &mut Vec<String>, text: &str, blacklist: &[&str], min_len: usize) {
    let trimmed = text.trim();
    if trimmed.chars().count() < min_len {
        return;
    }
    let lower = trimmed.to_lowercase();
    if leftover_data::is_stop_word(&lower) || blacklist.iter().any(|w| *w == lower) {
        return;
    }
    if !out.iter().any(|existing| existing == &lower) {
        out.push(lower);
    }
}

fn add_without_spaces(out: &mut Vec<String>, text: &str) {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    add_limited(out, &compact, PUBLISHER_BLACKLIST, 4);
}

fn strip_trailing_version(name: &str) -> String {
    let mut chars: Vec<char> = name.trim().chars().collect();
    while let Some(&last) = chars.last() {
        if last.is_alphabetic() || last == ' ' {
            break;
        }
        chars.pop();
    }
    chars.into_iter().collect::<String>().trim().to_string()
}

#[derive(Clone, Debug, Default)]
pub struct Tokens {
    /// Name phrases: full name, compact name, trimmed version, exe stems.
    pub phrase: Vec<String>,
    /// Filtered words from the display name.
    pub words: Vec<String>,
    /// Filtered words from the publisher.
    pub publisher: Vec<String>,
}

impl Tokens {
    /// Build tokens from a display name and publisher.
    pub fn for_parts(name: &str, publisher: &str) -> Self {
        let mut phrase = Vec::new();
        let mut words = Vec::new();
        let mut publisher_words = Vec::new();

        let cleaned = name.trim();
        if !cleaned.is_empty() {
            add_limited(&mut phrase, cleaned, PUBLISHER_BLACKLIST, 4);
            add_without_spaces(&mut phrase, cleaned);
            let trimmed = strip_trailing_version(cleaned);
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(cleaned) {
                add_limited(&mut phrase, &trimmed, PUBLISHER_BLACKLIST, 4);
                add_without_spaces(&mut phrase, &trimmed);
            }
            for word in cleaned.split(|c: char| !c.is_alphanumeric()) {
                add_limited(&mut words, word, PUBLISHER_BLACKLIST, 4);
            }
        }

        let publisher = publisher.trim();
        if !publisher.is_empty() {
            let base = publisher
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or(publisher)
                .trim();
            if !base.eq_ignore_ascii_case("adobe") {
                for word in base.split(|c: char| !c.is_alphabetic()) {
                    add_limited(&mut publisher_words, word, PUBLISHER_BLACKLIST, 4);
                }
            }
        }

        Self {
            phrase,
            words,
            publisher: publisher_words,
        }
    }

    /// Build tokens for an installed program, including Store package parts.
    pub fn for_program(p: &InstalledProgram) -> Self {
        let mut tokens = Self::for_parts(&p.name, &p.publisher);
        if p.store_app {
            for part in [p.package_family_name.as_str(), p.package_full_name.as_str()] {
                for piece in part.split(|c: char| !c.is_alphanumeric()) {
                    add_limited(&mut tokens.words, piece, PUBLISHER_BLACKLIST, 4);
                    add_limited(&mut tokens.phrase, piece, PUBLISHER_BLACKLIST, 4);
                }
            }
        }
        tokens
    }

    /// Build tokens for a captured cleanup target.
    pub fn for_target(target: &CleanupTarget) -> Self {
        let program = InstalledProgram {
            name: target.name.clone(),
            publisher: target.publisher.clone(),
            version: target.version.clone(),
            install_date: String::new(),
            size_kb: 0,
            install_location: target
                .install_locations
                .first()
                .map_or_else(String::new, |p| p.to_string_lossy().into_owned()),
            uninstall_string: target
                .uninstall_commands
                .first()
                .cloned()
                .unwrap_or_default(),
            quiet_uninstall_string: String::new(),
            display_icon: String::new(),
            website: String::new(),
            comment: String::new(),
            installer: String::new(),
            store_app: target.store_family.is_some() || target.store_full_name.is_some(),
            package_full_name: target.store_full_name.clone().unwrap_or_default(),
            package_family_name: target.store_family.clone().unwrap_or_default(),
            registry_key: String::new(),
            key_path: String::new(),
            root: Root::Hklm,
            view: View::Bit64,
            scope: "All users",
            arch: "64-bit",
            system_component: false,
            windows_installer: false,
            selected: false,
        };
        Self::for_program(&program)
    }

    pub(super) fn any_word(&self, text: &str, boundary: bool) -> bool {
        let lower = text.to_lowercase();
        self.any_word_lower(&lower, boundary)
    }

    /// [`Self::any_word`] for text already normalized by
    /// [`lower_for_match`], so one lowercase pass serves both the token
    /// match and the guard's mention check.
    pub(super) fn any_word_lower(&self, lower: &str, boundary: bool) -> bool {
        self.phrase
            .iter()
            .chain(self.words.iter())
            .any(|t| token_matches_lower(lower, t, boundary))
    }

    pub(super) fn phrase_matches(&self, text: &str, boundary: bool) -> bool {
        let lower = text.to_lowercase();
        self.phrase
            .iter()
            .any(|t| token_matches_lower(&lower, t, boundary))
    }

    pub(super) fn compact_phrases(&self) -> Vec<String> {
        self.phrase
            .iter()
            .map(|p| compact_alnum(p))
            .filter(|p| p.chars().count() >= 6)
            .collect()
    }

    /// True when there are no phrase, word, or publisher tokens.
    pub fn is_empty(&self) -> bool {
        self.phrase.is_empty() && self.words.is_empty() && self.publisher.is_empty()
    }

    /// All unique tokens, longest first.
    pub fn flattened(&self) -> Vec<String> {
        let mut out = Vec::new();
        for item in self
            .phrase
            .iter()
            .chain(self.words.iter())
            .chain(self.publisher.iter())
        {
            if !out.contains(item) {
                out.push(item.clone());
            }
        }
        out.sort_by_key(|t| std::cmp::Reverse(t.len()));
        out
    }
}

/// Search tokens built from a program name and publisher.
pub fn tokens_for_registry(name: &str, publisher: &str) -> Vec<String> {
    Tokens::for_parts(name, publisher).flattened()
}
