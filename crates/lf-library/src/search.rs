// Ported from KiCad: common/lib_tree_model_adapter.cpp (LIB_TREE_MODEL_ADAPTER::UpdateSearchString, LIB_TREE_MODEL_ADAPTER::GetChildren), common/lib_tree_model.cpp (LIB_TREE_NODE::AssignIntrinsicRanks, LIB_TREE_NODE::SortNodes, LIB_TREE_NODE::Compare, LIB_TREE_NODE_ITEM::UpdateScore, LIB_TREE_NODE_LIBRARY::UpdateScore), pcbnew/fp_tree_model_adapter.cpp (FP_TREE_MODEL_ADAPTER::AddLibraries), pcbnew/footprint.cpp (FOOTPRINT::GetSearchTerms), common/footprint_info.cpp (FOOTPRINT_INFO::cacheSearchTerms) @ 717864d
// Deliberate differences: the chooser's "Recently Used" and "Already Placed" groups and its pinned libraries aren't built, as Leadframe keeps no placement history or pins, so the order is that of a fresh configuration and an empty board; the sorted tree is flattened into one list of footprints, libraries in their order and each library's footprints in theirs, and cut at `limit`; `library` keeps one library's footprints, which the chooser has no counterpart for; items that tie on everything keep the catalog's order, where KiCad falls back on their addresses; no footprint filter applies, as when the chooser is opened from the board editor
// SPDX-License-Identifier: GPL-3.0-or-later

//! The footprint chooser's search over a catalog: each footprint scored against every term of
//! the query, libraries ranked by their best footprint, and the result in the chooser's order.

use std::cmp::Ordering;
use std::collections::HashMap;

use crate::catalog::{Catalog, CatalogEntry};
use crate::matcher::{CombinedMatcher, SearchTerm, lower};

/// The most terms of a query that count; the rest are dropped, as KiCad drops them.
const MAX_TERMS: usize = 100;

/// One footprint a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// `library:name`.
    pub lib_id: String,
    pub description: String,
    pub keywords: String,
    /// The footprint's numbered pad count, as `CatalogEntry::pad_count`.
    pub pad_count: usize,
}

/// The footprints a search found, best first, up to the limit.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SearchResult {
    pub items: Vec<SearchHit>,
    /// How many footprints matched, the limit aside.
    pub total: usize,
    /// More footprints matched than `items` holds.
    pub truncated: bool,
}

impl CatalogEntry {
    /// `FOOTPRINT::GetSearchTerms`: the library at weight 4, the name at 8 and the library id at
    /// 16 (both names), each keyword at 4, then all the keywords and the description at 1.
    pub fn search_terms(&self) -> Vec<SearchTerm> {
        let mut terms = Vec::with_capacity(6);
        terms.push(SearchTerm::new(&self.library, 4, false));
        terms.push(SearchTerm::new(&self.name, 8, true));
        terms.push(SearchTerm::new(
            &format!("{}:{}", self.library, self.name),
            16,
            true,
        ));
        for keyword in split_tokens(&self.keywords) {
            terms.push(SearchTerm::new(keyword, 4, false));
        }
        terms.push(SearchTerm::new(&self.keywords, 1, false));
        terms.push(SearchTerm::new(&self.description, 1, false));
        terms
    }
}

/// `wxStringTokenizer( text, " \t\r\n", wxTOKEN_STRTOK )`: the runs between spaces, tabs and
/// line breaks, empty runs left out.
fn split_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split([' ', '\t', '\r', '\n'])
        .filter(|t| !t.is_empty())
}

/// `LIB_TREE_MODEL_ADAPTER::UpdateSearchString`'s matchers: a leading `::` dropped, then one
/// matcher for each of the first hundred terms, lower case.
fn matchers(query: &str) -> Vec<CombinedMatcher> {
    let query = query.strip_prefix("::").unwrap_or(query);
    split_tokens(query)
        .take(MAX_TERMS)
        .map(|term| CombinedMatcher::new(&lower(term)))
        .collect()
}

/// A footprint's place in the tree after scoring.
struct Scored {
    /// The entry's index in the catalog.
    entry: usize,
    score: i32,
    exact: bool,
}

/// A library node: its footprints that matched and the best of them.
struct LibraryNode<'a> {
    name: &'a str,
    items: Vec<Scored>,
    score: i32,
    exact: bool,
    /// `m_IntrinsicRank`'s order: the library's place in name order.
    rank: usize,
}

/// `LIB_TREE_NODE_ITEM::UpdateScore`: one plus the score of each matcher, or zero, and not
/// exact, when any matcher scores nothing.
fn score_entry(entry: &CatalogEntry, matchers: &[CombinedMatcher]) -> (i32, bool) {
    if matchers.is_empty() {
        return (1, false);
    }
    let mut terms = entry.search_terms();
    for term in &mut terms {
        term.normalise();
    }
    let mut score = 1;
    let mut exact = false;
    for matcher in matchers {
        let (s, e) = matcher.score_terms(&terms);
        if s == 0 {
            return (0, false);
        }
        score += s;
        exact |= e;
    }
    (score, exact)
}

/// `LIB_TREE_NODE::Compare` with scores, for nodes of one type outside the synthetic groups:
/// exact matches first, then the higher score, then the intrinsic rank.
fn compare(a: (bool, i32, usize), b: (bool, i32, usize)) -> Ordering {
    b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2))
}

/// The chooser's search for `query` over `catalog`, or over its library `library` only: the
/// footprints every term matches, in the order the chooser shows them, up to `limit`.
pub fn search(catalog: &Catalog, query: &str, library: Option<&str>, limit: usize) -> SearchResult {
    let matchers = matchers(query);

    // The tree: a library node per library, its footprints in the catalog's order, which is
    // the order `FootprintEnumerate` gives them (`presorted` in `DoAddLibrary`).
    let mut libraries: Vec<LibraryNode<'_>> = Vec::new();
    let mut by_name: HashMap<&str, usize> = HashMap::new();
    for (index, entry) in catalog.entries.iter().enumerate() {
        if library.is_some_and(|l| l != entry.library) {
            continue;
        }
        let at = *by_name.entry(entry.library.as_str()).or_insert_with(|| {
            libraries.push(LibraryNode {
                name: &entry.library,
                items: Vec::new(),
                score: 0,
                exact: false,
                rank: 0,
            });
            libraries.len() - 1
        });
        let (score, exact) = score_entry(entry, &matchers);
        let node = &mut libraries[at];
        // `LIB_TREE_NODE_LIBRARY::UpdateScore`: the best of its footprints.
        node.score = node.score.max(score);
        node.exact |= exact;
        // `GetChildren` shows only the nodes that scored.
        if score > 0 {
            node.items.push(Scored {
                entry: index,
                score,
                exact,
            });
        }
    }

    // `AssignIntrinsicRanks` on the root: libraries by name, numbers as numbers, ignoring case.
    let mut order: Vec<usize> = (0..libraries.len()).collect();
    order.sort_by(|&a, &b| str_num_cmp_no_case(libraries[a].name, libraries[b].name));
    for (rank, &at) in order.iter().enumerate() {
        libraries[at].rank = rank;
    }

    // `SortNodes`.
    libraries.retain(|l| l.score > 0);
    libraries.sort_by(|a, b| compare((a.exact, a.score, a.rank), (b.exact, b.score, b.rank)));
    for node in &mut libraries {
        node.items
            .sort_by(|a, b| compare((a.exact, a.score, a.entry), (b.exact, b.score, b.entry)));
    }

    let total = libraries.iter().map(|l| l.items.len()).sum();
    let items = libraries
        .iter()
        .flat_map(|l| &l.items)
        .take(limit)
        .map(|scored| {
            let entry = &catalog.entries[scored.entry];
            SearchHit {
                lib_id: format!("{}:{}", entry.library, entry.name),
                description: entry.description.clone(),
                keywords: entry.keywords.clone(),
                pad_count: entry.pad_count,
            }
        })
        .collect::<Vec<_>>();
    SearchResult {
        truncated: total > items.len(),
        items,
        total,
    }
}

/// `StrNumCmp` with `CMP_T::IGNORE_CASE`.
fn str_num_cmp_no_case(a: &str, b: &str) -> Ordering {
    lf_pcb_io::str_num_cmp(&a.to_uppercase(), &b.to_uppercase())
}
