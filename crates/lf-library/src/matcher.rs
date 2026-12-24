// Ported from KiCad: common/eda_pattern_match.cpp, include/eda_pattern_match.h (SEARCH_TERM, EDA_PATTERN_MATCH_SUBSTR, EDA_PATTERN_MATCH_REGEX, EDA_PATTERN_MATCH_WILDCARD, EDA_PATTERN_MATCH_RELATIONAL, EDA_COMBINED_MATCHER for CTX_LIBITEM, EDA_COMBINED_MATCHER::Find, EDA_COMBINED_MATCHER::ScoreTerms) @ 717864d
// Deliberate differences: regular expressions use Rust's `regex` syntax, not Tcl's advanced one, so a pattern with a back reference or a look-around doesn't compile and its matcher is left out, as KiCad leaves out one wxRegEx can't compile; positions are byte offsets, not character indices, which only matters for whether a match is at the start, where both are 0; a wildcard pattern with no `*` or `?` is matched as the plain text it escapes to, without building a regular expression; `score_terms` takes the terms by reference and normalises a copy of those not yet normalised, where KiCad normalises them in place; `MakeLower` maps each character to its first lower-case character, as `towlower` does
// SPDX-License-Identifier: GPL-3.0-or-later

//! The chooser's search: matching one query term against the search terms of an item, and the
//! score the match earns.

use std::borrow::Cow;

use regex::Regex;

/// The longest text a term is matched over; longer text is cut, so pasting a board into the
/// search box can't hang it.
const MAX_TERM_LENGTH: usize = 1000;

/// `SEARCH_TERM`: a piece of an item's text and the weight of a match in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchTerm {
    pub text: String,
    pub score: i32,
    /// The text is already lower case, trimmed and cut to 1000 characters.
    pub normalised: bool,
    /// The term is the item's own name or library id, which alone can make a match exact.
    pub is_name: bool,
}

impl SearchTerm {
    pub fn new(text: &str, score: i32, is_name: bool) -> SearchTerm {
        SearchTerm {
            text: text.to_string(),
            score,
            normalised: false,
            is_name,
        }
    }

    /// `ScoreTerms`' normalisation: lower case, trimmed of white space at both ends, and at
    /// most 1000 characters.
    pub fn normalise(&mut self) {
        if self.normalised {
            return;
        }
        let mut text = lower(&self.text).trim_matches(is_wx_space).to_string();
        if let Some((cut, _)) = text.char_indices().nth(MAX_TERM_LENGTH) {
            text.truncate(cut);
        }
        self.text = text;
        self.normalised = true;
    }
}

/// `wxString::MakeLower`: each character through `towlower`.
pub(crate) fn lower(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// The characters `wxString::Trim` removes.
fn is_wx_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c')
}

/// One way of matching a pattern: the `EDA_PATTERN_MATCH` subclasses `CTX_LIBITEM` uses.
#[derive(Debug)]
enum PatternMatch {
    /// `EDA_PATTERN_MATCH_SUBSTR`, and `EDA_PATTERN_MATCH_WILDCARD` of a pattern with no
    /// wildcard in it.
    Substr(String),
    /// `EDA_PATTERN_MATCH_REGEX`, and `EDA_PATTERN_MATCH_WILDCARD` of a pattern with one.
    Regex(Regex),
    Relational(Relational),
}

impl PatternMatch {
    /// `EDA_PATTERN_MATCH_REGEX::SetPattern`: `^...$` as it is, or `/...` with an optional
    /// closing `/`; anything else isn't a regular expression.
    fn regex(pattern: &str) -> Option<PatternMatch> {
        let body = if pattern.starts_with('^') && pattern.ends_with('$') {
            pattern
        } else {
            let rest = pattern.strip_prefix('/')?;
            rest.strip_suffix('/').unwrap_or(rest)
        };
        compile(body).map(PatternMatch::Regex)
    }

    /// `EDA_PATTERN_MATCH_WILDCARD::SetPattern`: `?` is any one character, `*` any run of them,
    /// and everything else is itself.
    fn wildcard(pattern: &str) -> Option<PatternMatch> {
        if !pattern.contains(['*', '?']) {
            return Some(PatternMatch::Substr(pattern.to_string()));
        }
        let mut regex = String::with_capacity(2 * pattern.len());
        for c in pattern.chars() {
            match c {
                '?' => regex.push('.'),
                '*' => regex.push_str(".*"),
                c => regex.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
            }
        }
        compile(&regex).map(PatternMatch::Regex)
    }

    /// `FIND_RESULT::start` of the first match in `candidate`.
    fn find(&self, candidate: &str) -> Option<usize> {
        match self {
            PatternMatch::Substr(pattern) => candidate.find(pattern.as_str()),
            PatternMatch::Regex(regex) => regex.find(candidate).map(|m| m.start()),
            PatternMatch::Relational(relational) => relational.find(candidate),
        }
    }
}

/// A regular expression as wxRegEx's advanced syntax reads it: `.` matches a new line too.
fn compile(pattern: &str) -> Option<Regex> {
    Regex::new(&format!("(?s){pattern}")).ok()
}

/// `EDA_PATTERN_MATCH_RELATIONAL::RELATION`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Relation {
    Lt,
    Le,
    Eq,
    Ge,
    Gt,
    Any,
}

/// `EDA_PATTERN_MATCH_RELATIONAL`: a pattern like `pins>=8` or `pitch<1.5m`, which matches a
/// `key=value` or `key:value` in the candidate whose value stands in that relation.
#[derive(Debug)]
struct Relational {
    key: String,
    relation: Relation,
    value: f64,
    /// `(\w+)[=:]([-+]?[\d.]+)(\w*)`, the shape of a value in a candidate.
    description: Regex,
}

/// `EDA_PATTERN_MATCH_RELATIONAL::m_units`.
fn unit_factor(unit: &str) -> Option<f64> {
    Some(match unit {
        "p" => 1e-12,
        "n" => 1e-9,
        "u" => 1e-6,
        "m" => 1e-3,
        "" => 1.,
        "k" => 1e3,
        "meg" => 1e6,
        "g" => 1e9,
        "t" => 1e12,
        "ki" => 1024.,
        "mi" => 1_048_576.,
        "gi" => 1_073_741_824.,
        "ti" => 1_099_511_627_776.,
        _ => return None,
    })
}

/// `wxString::ToCDouble`: the whole text as a number.
fn to_c_double(text: &str) -> Option<f64> {
    text.parse::<f64>().ok()
}

impl Relational {
    /// `EDA_PATTERN_MATCH_RELATIONAL::SetPattern`.
    fn new(pattern: &str) -> Option<Relational> {
        let search = Regex::new(r"^(\w+)(<|<=|=|>=|>)([-+]?[\d.]*)(\w*)$").ok()?;
        let captures = search.captures(pattern)?;
        let group = |i: usize| captures.get(i).map_or("", |m| m.as_str());
        let relation = match group(2) {
            "<" => Relation::Lt,
            "<=" => Relation::Le,
            "=" => Relation::Eq,
            ">=" => Relation::Ge,
            ">" => Relation::Gt,
            _ => return None,
        };
        let (relation, mut value) = match group(3) {
            // An empty value matches any value, so the list doesn't empty while the operator
            // is typed.
            "" => (Relation::Any, 0.0),
            val => (relation, to_c_double(val)?),
        };
        value *= unit_factor(&lower(group(4)))?;
        Some(Relational {
            key: lower(group(1)),
            relation,
            value,
            description: Regex::new(r"(\w+)[=:]([-+]?[\d.]+)(\w*)").ok()?,
        })
    }

    /// `EDA_PATTERN_MATCH_RELATIONAL::Find`: the first word of the candidate that matches.
    fn find(&self, candidate: &str) -> Option<usize> {
        let mut at = 0;
        for token in candidate.split([' ', '\t', '\r', '\n']) {
            if !token.is_empty()
                && let Some(found) = self.find_one(token)
            {
                return Some(at + found);
            }
            at += token.len() + 1;
        }
        None
    }

    /// `EDA_PATTERN_MATCH_RELATIONAL::FindOne`.
    fn find_one(&self, candidate: &str) -> Option<usize> {
        let captures = self.description.captures(candidate)?;
        let start = captures.get(0)?.start();
        let group = |i: usize| captures.get(i).map_or("", |m| m.as_str());
        if lower(group(1)) != self.key {
            return None;
        }
        let mut parsed = to_c_double(group(2))?;
        if let Some(factor) = unit_factor(&lower(group(3))) {
            parsed *= factor;
        }
        let holds = match self.relation {
            Relation::Lt => parsed < self.value,
            Relation::Le => parsed <= self.value,
            Relation::Eq => parsed == self.value,
            Relation::Ge => parsed >= self.value,
            Relation::Gt => parsed > self.value,
            Relation::Any => true,
        };
        holds.then_some(start)
    }
}

/// `EDA_COMBINED_MATCHER` for `CTX_LIBITEM`: one term of a search, matched by every syntax a
/// user might type it in.
#[derive(Debug)]
pub struct CombinedMatcher {
    pattern: String,
    matchers: Vec<PatternMatch>,
}

impl CombinedMatcher {
    /// The matchers `CTX_LIBITEM` builds for `pattern`: a regular expression, a wildcard and a
    /// relation where the pattern reads as one, and always a substring.
    pub fn new(pattern: &str) -> CombinedMatcher {
        let matchers = [
            PatternMatch::regex(pattern),
            PatternMatch::wildcard(pattern),
            Relational::new(pattern).map(PatternMatch::Relational),
            Some(PatternMatch::Substr(pattern.to_string())),
        ]
        .into_iter()
        .flatten()
        .collect();
        CombinedMatcher {
            pattern: pattern.to_string(),
            matchers,
        }
    }

    pub fn pattern(&self) -> &str {
        &self.pattern
    }

    /// `EDA_COMBINED_MATCHER::Find`: the earliest place any matcher finds the pattern in
    /// `term`.
    pub fn find(&self, term: &str) -> Option<usize> {
        self.matchers.iter().filter_map(|m| m.find(term)).min()
    }

    /// `EDA_COMBINED_MATCHER::ScoreTerms`: the sum over the terms of eight times a term's weight
    /// when its text is the pattern, twice it when the text starts with a match, and once when a
    /// match is elsewhere; and whether a name term was the pattern.
    pub fn score_terms(&self, terms: &[SearchTerm]) -> (i32, bool) {
        let mut score = 0;
        let mut exact = false;
        for term in terms {
            let term: Cow<'_, SearchTerm> = if term.normalised {
                Cow::Borrowed(term)
            } else {
                let mut copy = term.clone();
                copy.normalise();
                Cow::Owned(copy)
            };
            if self.pattern == term.text {
                score += 8 * term.score;
                // Only the item's own name or id puts it in the exact tier; a keyword or
                // description equal to the query doesn't tie with an item named so.
                exact |= term.is_name;
            } else if let Some(at) = self.find(&term.text) {
                score += if at == 0 { 2 * term.score } else { term.score };
            }
        }
        (score, exact)
    }
}
