// Ported from KiCad: common/project/net_settings.cpp (NET_SETTINGS::ParseBusVector, NET_SETTINGS::ParseBusGroup, NET_SETTINGS::ForEachBusMember, isSuperSubOverbar, isEscaped), common/string_utils.cpp (EscapeString for CTX_NETNAME, ConvertToNewOverbarNotation) @ 717864d
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Bus patterns as a net class pattern expands them, and as a net name names a bus.

fn is_super_sub_overbar(c: char) -> bool {
    c == '_' || c == '^' || c == '~'
}

/// Whether the character at `pos` follows an odd run of backslashes.
fn is_escaped(s: &[char], pos: usize) -> bool {
    let mut count = 0;
    let mut p = pos;
    while p > 0 && s[p - 1] == '\\' {
        count += 1;
        p -= 1;
    }
    count % 2 == 1
}

/// `ParseBusVector`: the members of a vector bus such as `D[0..7]`, or `None`.
pub fn parse_bus_vector(bus: &str) -> Option<Vec<String>> {
    let s: Vec<char> = bus.chars().collect();
    let len = s.len();
    let mut i = 0;
    let mut prefix: Vec<char> = Vec::new();
    let mut suffix = String::new();
    let mut brace_nesting = 0i32;
    let mut fmt_wraps_name = false;
    let mut in_quotes = false;

    while i < len {
        if s[i] == '"' && !is_escaped(&s, i) {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if in_quotes {
            if s[i] == '\\' && i + 1 < len {
                i += 1;
            }
            prefix.push(s[i]);
            i += 1;
            continue;
        }
        if s[i] == '{' {
            if i > 0 && is_super_sub_overbar(s[i - 1]) {
                brace_nesting += 1;
                prefix.push('{');
                i += 1;
                continue;
            }
            return None;
        } else if s[i] == '}' {
            brace_nesting -= 1;
            prefix.push('}');
            i += 1;
            continue;
        }
        if s[i] == '\\' && i + 1 < len && s[i + 1] == ' ' {
            i += 1;
            prefix.push(s[i]);
            i += 1;
            continue;
        }
        if s[i] == ' ' || s[i] == ']' {
            return None;
        }
        if s[i] == '[' {
            if brace_nesting > 0
                && let Some(fmt_start) = prefix.iter().rposition(|&c| c == '{')
                && fmt_start > 0
                && is_super_sub_overbar(prefix[fmt_start - 1])
            {
                if fmt_start == prefix.len() - 1 {
                    prefix.truncate(fmt_start - 1);
                } else {
                    fmt_wraps_name = true;
                }
            }
            break;
        }
        prefix.push(s[i]);
        i += 1;
    }

    // The start number.
    i += 1;
    if i >= len {
        return None;
    }
    let mut tmp = String::new();
    let mut begin: i64;
    let mut width;
    let mut padded;
    loop {
        if i >= len {
            return None;
        }
        if s[i] == '.' && i + 1 < len && s[i + 1] == '.' {
            begin = tmp.parse().ok().filter(|_| !tmp.is_empty())?;
            width = tmp.chars().count();
            padded = width > 1 && tmp.starts_with('0');
            i += 2;
            break;
        }
        if !s[i].is_ascii_digit() {
            return None;
        }
        tmp.push(s[i]);
        i += 1;
    }

    // The end number.
    tmp.clear();
    if i >= len {
        return None;
    }
    let mut end: i64 = 0;
    let mut parsed_end = false;
    while i < len {
        if s[i] == ']' {
            end = tmp.parse().ok().filter(|_| !tmp.is_empty())?;
            padded |= tmp.chars().count() > 1 && tmp.starts_with('0');
            width = width.max(tmp.chars().count());
            parsed_end = true;
            i += 1;
            break;
        }
        if !s[i].is_ascii_digit() {
            return None;
        }
        tmp.push(s[i]);
        i += 1;
    }
    if !parsed_end {
        return None;
    }

    // The suffix.
    while i < len {
        match s[i] {
            '}' => {
                brace_nesting -= 1;
                if fmt_wraps_name {
                    suffix.push('}');
                }
            }
            c @ ('+' | '-' | 'P' | 'N') => suffix.push(c),
            _ => return None,
        }
        i += 1;
    }
    if brace_nesting != 0 || begin == end {
        return None;
    }
    if begin > end {
        std::mem::swap(&mut begin, &mut end);
    }
    let prefix: String = prefix.into_iter().collect();
    let mut members = Vec::new();
    for idx in begin..=end {
        let number = idx.to_string();
        let mut member = prefix.clone();
        if padded && number.len() < width {
            member.push_str(&"0".repeat(width - number.len()));
        }
        member.push_str(&number);
        member.push_str(&suffix);
        members.push(member);
    }
    Some(members)
}

/// `EscapeString( aSource, CTX_NETNAME )`.
fn escape_net_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '/' => out.push_str("{slash}"),
            '\n' | '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// `ParseBusGroup`'s member escaping: spaces become `\ ` so a recursive parse keeps them.
fn escape_spaces(member: &str) -> String {
    member.replace(' ', "\\ ")
}

/// `ParseBusGroup`: the members of a bus group such as `USB{D+ D-}`, or `None`.
pub fn parse_bus_group(group: &str) -> Option<Vec<String>> {
    parse_bus_group_with_prefix(group).map(|(members, _)| members)
}

/// `ParseBusGroup` with `aPrefixEnd`: the members, and how many characters of `group` come
/// before its `{` as the source spells them.
pub fn parse_bus_group_with_prefix(group: &str) -> Option<(Vec<String>, usize)> {
    let s: Vec<char> = group.chars().collect();
    let len = s.len();
    let mut i = 0;
    let mut brace_nesting = 0i32;
    let mut in_quotes = false;

    while i < len {
        if s[i] == '"' && !is_escaped(&s, i) {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if in_quotes {
            if s[i] == '\\' && i + 1 < len {
                i += 1;
            }
            i += 1;
            continue;
        }
        if s[i] == '{' {
            if i > 0 && is_super_sub_overbar(s[i - 1]) {
                brace_nesting += 1;
                i += 1;
                continue;
            }
            break;
        } else if s[i] == '}' {
            brace_nesting -= 1;
            i += 1;
            continue;
        }
        if s[i] == '\\' && i + 1 < len && s[i + 1] == ' ' {
            i += 2;
            continue;
        }
        if s[i] == ' ' || s[i] == '[' || s[i] == ']' {
            return None;
        }
        i += 1;
    }
    if brace_nesting != 0 {
        return None;
    }
    let prefix_end = i;

    // The members.
    i += 1;
    if i >= len {
        return None;
    }
    in_quotes = false;
    let mut tmp = String::new();
    let mut members = Vec::new();
    while i < len {
        if s[i] == '"' && !is_escaped(&s, i) {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if in_quotes {
            if s[i] == '\\' && i + 1 < len {
                i += 1;
            }
            tmp.push(s[i]);
            i += 1;
            continue;
        }
        if s[i] == '{' {
            if i > 0 && is_super_sub_overbar(s[i - 1]) {
                brace_nesting += 1;
                tmp.push('{');
                i += 1;
                continue;
            }
            return None;
        } else if s[i] == '}' {
            if brace_nesting > 0 {
                brace_nesting -= 1;
                tmp.push('}');
                i += 1;
                continue;
            }
            if !tmp.is_empty() {
                members.push(escape_net_name(&escape_spaces(&tmp)));
            }
            return Some((members, prefix_end));
        }
        if s[i] == '\\' && i + 1 < len && s[i + 1] == ' ' {
            i += 1;
            tmp.push(s[i]);
            i += 1;
            continue;
        }
        if s[i] == ' ' || s[i] == ',' {
            if !tmp.is_empty() {
                members.push(escape_net_name(&escape_spaces(&tmp)));
            }
            tmp.clear();
            i += 1;
            continue;
        }
        tmp.push(s[i]);
        i += 1;
    }
    None
}

/// `ForEachBusMember`: a vector bus's members, a group's members expanded in turn, or the
/// pattern itself.
pub fn for_each_bus_member(pattern: &str, f: &mut dyn FnMut(&str)) {
    if let Some(members) = parse_bus_vector(pattern) {
        for m in &members {
            f(m);
        }
    } else if let Some(members) = parse_bus_group(pattern) {
        for m in &members {
            for_each_bus_member(m, f);
        }
    } else {
        f(pattern);
    }
}

/// `ConvertToNewOverbarNotation`: `~NAME~` becomes `~{NAME}`.
pub fn convert_to_new_overbar_notation(old: &str) -> String {
    // The legacy empty-string token.
    if old == "~" {
        return old.to_string();
    }
    let chars: Vec<char> = old.chars().collect();
    let mut out = String::new();
    let mut in_overbar = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '~' {
            if chars.get(i + 1) == Some(&'~') {
                if chars.get(i + 2) == Some(&'{') {
                    // The following opening brace must not start an overbar.
                    out.push_str("~~{}");
                    i += 1;
                    continue;
                }
                // Two tildes mean a tilde.
                out.push('~');
                i += 2;
                continue;
            } else if chars.get(i + 1) == Some(&'{') {
                // Probably converted already. Bail out.
                return old.to_string();
            }
            if in_overbar {
                out.push('}');
                in_overbar = false;
            } else {
                out.push_str("~{");
                in_overbar = true;
            }
            i += 1;
            continue;
        } else if (c == ' ' || c == '}' || c == ')') && in_overbar {
            // Overbars don't carry over a space or a closing brace.
            out.push('}');
            in_overbar = false;
        }
        out.push(c);
        i += 1;
    }
    if in_overbar {
        out.push('}');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand(p: &str) -> Vec<String> {
        let mut out = Vec::new();
        for_each_bus_member(p, &mut |m| out.push(m.to_string()));
        out
    }

    #[test]
    fn vectors_groups_and_plain_patterns_expand() {
        assert_eq!(expand("D[0..2]"), ["D0", "D1", "D2"]);
        assert_eq!(expand("A[08..10]"), ["A08", "A09", "A10"]);
        assert_eq!(expand("USB{DP DM}"), ["DP", "DM"]);
        assert_eq!(expand("/SIG_{1}"), ["/SIG_{1}"]);
        assert_eq!(expand(".*_[PN]"), [".*_[PN]"]);
        assert_eq!(expand("G{A,B}"), ["A", "B"]);
    }
}
