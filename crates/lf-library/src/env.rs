// Ported from KiCad: common/common.cpp (KIwxExpandEnvVars, ExpandEnvVarSubstitutions), common/env_vars.cpp (ENV_VAR::GetVersionedEnvVarName, ENV_VAR::IsVersionedEnvVar) @ e3efa3e
// Deliberate differences: variables come from a lookup function the caller supplies, which stands for `PROJECT::TextVarResolver` followed by `wxGetEnv`, and the versioned fallback asks that function for the current `KICAD<major>_...` variable, as `getVersionedEnvVar` asks the environment; the `%VAR%` form of Windows is not read; the warning KiCad logs for a missing closing bracket is not logged; the escape flag is always on, as `ExpandEnvVarSubstitutions` defaults it.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeSet;

/// The major version of the KiCad that Leadframe follows (the pinned 11.0).
pub const KICAD_MAJOR: u32 = 11;

/// `ENV_VAR::GetVersionedEnvVarName`: `KICAD<major>_<base>`.
pub fn versioned_env_var_name(base: &str) -> String {
    format!("KICAD{KICAD_MAJOR}_{base}")
}

/// `ENV_VAR::IsVersionedEnvVar`: `KICAD<digits>_<base>`.
pub fn is_versioned_env_var(name: &str, base: &str) -> bool {
    let Some(rest) = name.strip_prefix("KICAD") else {
        return false;
    };
    let suffix = format!("_{base}");
    let Some(version) = rest.strip_suffix(suffix.as_str()) else {
        return false;
    };
    !version.is_empty() && version.chars().all(|c| c.is_ascii_digit())
}

/// `ENV_VAR::GetPredefinedEnvVars` matched against a `KICAD*_<base>` pattern: the one current
/// variable, if the base is a predefined one.
fn current_versioned(base: &str) -> String {
    versioned_env_var_name(base)
}

/// `wxIsalnum` over the characters of a variable name.
fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == ':'
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bracket {
    None,
    Normal,
    Curly,
}

impl Bracket {
    fn closer(self) -> Option<char> {
        match self {
            Bracket::None => None,
            Bracket::Normal => Some(')'),
            Bracket::Curly => Some('}'),
        }
    }
}

/// `lookupVar`: the value of `name`, or of the current variable an older versioned one stands
/// for.
fn lookup(name: &str, vars: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(value) = vars(name) {
        return Some(value);
    }
    let base = if name.contains("KISYS3DMOD") || is_versioned_env_var(name, "3DMODEL_DIR") {
        Some("3DMODEL_DIR")
    } else if name == "KICAD_SYMBOL_DIR" || is_versioned_env_var(name, "SYMBOL_DIR") {
        Some("SYMBOL_DIR")
    } else if is_versioned_env_var(name, "FOOTPRINT_DIR") {
        Some("FOOTPRINT_DIR")
    } else if is_versioned_env_var(name, "3RD_PARTY") {
        Some("3RD_PARTY")
    } else {
        None
    };
    base.and_then(|base| vars(&current_versioned(base)))
}

/// One pass of `KIwxExpandEnvVars`. `lineages[i]` is a set of the names expanded to make the
/// characters whose lineage is `i`; a name already in its own token's lineage stays literal, so a
/// cycle stops at its first repeat.
fn expand_once(
    text: &[char],
    vars: &dyn Fn(&str) -> Option<String>,
    lineages: &mut Vec<BTreeSet<String>>,
    char_lineage: &mut Vec<usize>,
) -> (Vec<char>, bool) {
    let len = text.len();
    let mut result: Vec<char> = Vec::with_capacity(len);
    let mut result_lineage: Vec<usize> = Vec::with_capacity(len);
    let mut any_expanded = false;

    let mut n = 0;
    while n < len {
        let c = text[n];
        let mut lineage = char_lineage[n];
        let token_start = n;

        match c {
            '$' => {
                let mut bracket = Bracket::None;
                let mut name_open = c;
                if n != len - 1 {
                    match text[n + 1] {
                        '(' => {
                            bracket = Bracket::Normal;
                            n += 1;
                            name_open = text[n];
                        }
                        '{' => {
                            bracket = Bracket::Curly;
                            n += 1;
                            name_open = text[n];
                        }
                        _ => {}
                    }
                }

                let mut m = n + 1;
                if m >= len {
                    // The token runs to the end of the text, which is copied as it is.
                    result.extend(&text[token_start..]);
                    n += 1;
                    result_lineage.resize(result.len(), lineage);
                    continue;
                }

                let mut str_m = text[m];
                while is_name_char(str_m) {
                    m += 1;
                    if m == len {
                        str_m = '\0';
                        break;
                    }
                    str_m = text[m];
                }

                let name: String = text[n + 1..m].iter().collect();
                let closed = m < len && bracket != Bracket::None && Some(str_m) == bracket.closer();

                lineage = span_lineage(
                    lineages,
                    char_lineage,
                    token_start,
                    (m + usize::from(closed)).min(len),
                );

                if bracket == Bracket::Curly
                    && matches!(
                        name.as_str(),
                        "DRC_WARNING" | "DRC_ERROR" | "ERC_WARNING" | "ERC_ERROR"
                    )
                {
                    // Not environment variables: passed through unchanged.
                    result.extend(&text[token_start..(m + 1).min(len)]);
                    n = m;
                    result_lineage.resize(result.len(), lineage);
                    n += 1;
                    continue;
                }

                let value = if lineages[lineage].contains(&name) {
                    None
                } else {
                    lookup(&name, vars)
                };
                let expanded = value.is_some();

                if let Some(value) = value {
                    let mut names = lineages[lineage].clone();
                    names.insert(name.clone());
                    lineages.push(names);
                    lineage = lineages.len() - 1;
                    result.extend(value.chars());
                    any_expanded = true;
                } else {
                    // The variable doesn't exist: nothing changes.
                    if bracket != Bracket::None {
                        result.push(text[n - 1]);
                    }
                    result.push(name_open);
                    result.extend(name.chars());
                }

                if let Some(closer) = bracket.closer() {
                    if m == len || str_m != closer {
                        // KiCad logs a warning here and carries on.
                    } else {
                        if !expanded {
                            result.push(closer);
                        }
                        m += 1;
                    }
                }

                n = m - 1;
            }
            '\\' => {
                // A backslash suppresses the special meaning of `$` and `%`.
                if n + 1 < len && (text[n + 1] == '%' || text[n + 1] == '$') {
                    result.push(c);
                    n += 1;
                    result.push(text[n]);
                } else {
                    result.push(c);
                }
            }
            _ => result.push(c),
        }

        result_lineage.resize(result.len(), lineage);
        n += 1;
    }

    *char_lineage = result_lineage;
    (result, any_expanded)
}

/// `spanLineage`: the lineage of a token, a new one holding every name in the span's characters
/// when they differ.
fn span_lineage(
    lineages: &mut Vec<BTreeSet<String>>,
    char_lineage: &[usize],
    first: usize,
    end: usize,
) -> usize {
    let head = char_lineage[first];
    if char_lineage[first..end].iter().all(|&l| l == head) {
        return head;
    }
    let mut names = BTreeSet::new();
    for &l in &char_lineage[first..end] {
        names.extend(lineages[l].iter().cloned());
    }
    lineages.push(names);
    lineages.len() - 1
}

/// `ExpandEnvVarSubstitutions`: expands `${NAME}`, `$(NAME)` and `$NAME`, repeatedly while a pass
/// expanded something and the result may still hold a reference. `vars` gives a variable's value:
/// the project's text variables first, then the environment. A `KICAD<n>_FOOTPRINT_DIR` (and the
/// like) it doesn't know falls back to the current version's.
pub fn expand(uri: &str, vars: &dyn Fn(&str) -> Option<String>) -> String {
    let mut lineages: Vec<BTreeSet<String>> = vec![BTreeSet::new()];
    let mut char_lineage: Vec<usize> = vec![0; uri.chars().count()];
    let mut result: Vec<char> = uri.chars().collect();
    loop {
        let (next, expanded) = expand_once(&result, vars, &mut lineages, &mut char_lineage);
        result = next;
        if !(expanded && may_hold_reference(&result)) {
            break;
        }
    }
    result.into_iter().collect()
}

/// `mayHoldReference`: a `{`, `(` or `%` before a `}`, `)` or `%` that isn't the same character.
fn may_hold_reference(text: &[char]) -> bool {
    let first = text.iter().position(|c| matches!(c, '{' | '(' | '%'));
    let last = text.iter().rposition(|c| matches!(c, '}' | ')' | '%'));
    matches!((first, last), (Some(f), Some(l)) if f != l)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn with<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        let map: BTreeMap<&str, &str> = pairs.iter().copied().collect();
        move |name| map.get(name).map(|v| (*v).to_string())
    }

    #[test]
    fn curly_and_round_brackets_expand() {
        let vars = with(&[("A", "x"), ("B", "y")]);
        assert_eq!(expand("${A}/$(B)/$A.z", &vars), "x/y/x.z");
    }

    #[test]
    fn an_undefined_variable_stays_as_written() {
        let vars = with(&[]);
        assert_eq!(expand("${NOPE}/a", &vars), "${NOPE}/a");
        assert_eq!(expand("$(NOPE)/a", &vars), "$(NOPE)/a");
    }

    #[test]
    fn values_expand_again_and_a_cycle_stops() {
        let vars = with(&[("A", "${B}/a"), ("B", "b"), ("C", "${D}"), ("D", "${C}")]);
        assert_eq!(expand("${A}", &vars), "b/a");
        assert_eq!(expand("${C}", &vars), "${C}");
    }

    #[test]
    fn a_backslash_keeps_a_dollar_literal() {
        let vars = with(&[("A", "x")]);
        assert_eq!(expand("\\${A}", &vars), "\\${A}");
    }

    #[test]
    fn an_older_versioned_name_takes_the_current_one() {
        let vars = with(&[("KICAD11_FOOTPRINT_DIR", "/fp")]);
        assert_eq!(
            expand("${KICAD10_FOOTPRINT_DIR}/R.pretty", &vars),
            "/fp/R.pretty"
        );
        assert_eq!(
            expand("${KICAD8_3RD_PARTY}/x", &vars),
            "${KICAD8_3RD_PARTY}/x"
        );
    }

    #[test]
    fn an_unresolved_token_at_the_end_stays_as_written() {
        let vars = with(&[]);
        assert_eq!(expand("\\\\fileserver\\c$", &vars), "\\\\fileserver\\c$");
        assert_eq!(
            expand("/usr/share/kicad/symbols/${", &vars),
            "/usr/share/kicad/symbols/${"
        );
        assert_eq!(
            expand("$KICAD_SYMBOL_DIR/Device.kicad_sym", &vars),
            "$KICAD_SYMBOL_DIR/Device.kicad_sym"
        );
    }

    #[test]
    fn a_rule_marker_passes_through() {
        let vars = with(&[]);
        assert_eq!(
            expand("prefix ${DRC_WARNING embedded_warning} suffix", &vars),
            "prefix ${DRC_WARNING embedded_warning} suffix"
        );
        assert_eq!(
            expand("Fill in: ${DRC_ERROR", &vars),
            "Fill in: ${DRC_ERROR"
        );
    }

    #[test]
    fn a_name_that_is_defined_beats_the_fallback() {
        let vars = with(&[
            ("KICAD11_FOOTPRINT_DIR", "/fp"),
            ("KICAD10_FOOTPRINT_DIR", "/old"),
        ]);
        assert_eq!(expand("${KICAD10_FOOTPRINT_DIR}", &vars), "/old");
    }

    #[test]
    fn versioned_names() {
        assert!(is_versioned_env_var(
            "KICAD9_FOOTPRINT_DIR",
            "FOOTPRINT_DIR"
        ));
        assert!(!is_versioned_env_var(
            "KICAD_FOOTPRINT_DIR",
            "FOOTPRINT_DIR"
        ));
        assert!(!is_versioned_env_var(
            "KICADX_FOOTPRINT_DIR",
            "FOOTPRINT_DIR"
        ));
        assert_eq!(
            versioned_env_var_name("TEMPLATE_DIR"),
            "KICAD11_TEMPLATE_DIR"
        );
    }
}
