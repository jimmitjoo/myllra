//! `@handle` in a message's text. SPEC.md, "Messages", gives the rule.

/// The longest handle, in characters.
pub const MAX_HANDLE_CHARS: usize = 32;

/// The handles a text names, lower-cased, each once, in the order they first appear.
///
/// An `@` counts at the start of the text or after whitespace or one of `( [ { " ' , ; :`, so an
/// e-mail address names no one. The handle is the run of letters, digits and hyphens after it,
/// without trailing hyphens. A run that goes on into another letter, a digit of another script,
/// `_` or `@`, or that is longer than a handle can be, is no mention at all.
pub fn parse(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '@' || !may_precede(i.checked_sub(1).map(|j| chars[j])) {
            i += 1;
            continue;
        }
        let start = i + 1;
        let mut end = start;
        while end < chars.len() && (chars[end].is_ascii_alphanumeric() || chars[end] == '-') {
            end += 1;
        }
        i = end.max(start);
        if end == start || !chars[start].is_ascii_alphanumeric() {
            continue;
        }
        if let Some(&next) = chars.get(end)
            && (next.is_alphanumeric() || next == '_' || next == '@')
        {
            continue;
        }
        let handle: String = chars[start..end]
            .iter()
            .collect::<String>()
            .trim_end_matches('-')
            .to_ascii_lowercase();
        if handle.len() > MAX_HANDLE_CHARS {
            continue;
        }
        if !found.contains(&handle) {
            found.push(handle);
        }
    }
    found
}

fn may_precede(before: Option<char>) -> bool {
    match before {
        None => true,
        Some(c) => c.is_whitespace() || matches!(c, '(' | '[' | '{' | '"' | '\'' | ',' | ';' | ':'),
    }
}

/// Splits parsed handles into those that name someone and those that do not, both in text order.
pub fn split_known(
    handles: &[String],
    is_known: impl Fn(&str) -> bool,
) -> (Vec<String>, Vec<String>) {
    handles.iter().cloned().partition(|h| is_known(h))
}

/// Puts the given handles in the order the text names them. Handles the text does not name are
/// left out, so a redacted message, whose text is empty, names no one.
pub fn in_text_order(text: &str, handles: &[String]) -> Vec<String> {
    parse(text)
        .into_iter()
        .filter(|h| handles.contains(h))
        .collect()
}

/// Whether a string has the shape of a handle: `[a-z0-9][a-z0-9-]{0,31}`.
pub fn is_handle(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {}
        _ => return false,
    }
    s.len() <= MAX_HANDLE_CHARS
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(text: &str) -> Vec<String> {
        parse(text)
    }

    #[test]
    fn at_the_start_of_the_text() {
        assert_eq!(p("@fredrik look"), vec!["fredrik"]);
    }

    #[test]
    fn after_whitespace() {
        assert_eq!(
            p("hi @tobias and\n@anna\t@bo"),
            vec!["tobias", "anna", "bo"]
        );
    }

    #[test]
    fn after_each_punctuation_mark() {
        assert_eq!(
            p("(@a [@b {@c \"@d '@e ,@f ;@g :@h"),
            vec!["a", "b", "c", "d", "e", "f", "g", "h"]
        );
    }

    #[test]
    fn not_after_other_characters() {
        assert!(p("x@fredrik").is_empty());
        assert!(p(".@fredrik").is_empty());
        assert!(p("-@fredrik").is_empty());
    }

    #[test]
    fn email_addresses_name_no_one() {
        assert!(p("write to fredrik@sourceful.energy today").is_empty());
        assert!(p("a.b@c.de").is_empty());
        assert_eq!(p("mail fredrik@x.se or ask @fredrik"), vec!["fredrik"]);
    }

    #[test]
    fn case_does_not_matter() {
        assert_eq!(p("@Fredrik and @FREDRIK and @fredrik"), vec!["fredrik"]);
        assert_eq!(p("@Fredrik-Claude"), vec!["fredrik-claude"]);
    }

    #[test]
    fn trailing_hyphens_are_dropped() {
        assert_eq!(p("@fredrik- said"), vec!["fredrik"]);
        assert_eq!(p("@fredrik--"), vec!["fredrik"]);
        assert_eq!(p("@fredrik-claude-"), vec!["fredrik-claude"]);
    }

    #[test]
    fn must_start_with_a_letter_or_digit() {
        assert!(p("@-fredrik").is_empty());
        assert!(p("@ fredrik").is_empty());
        assert!(p("@").is_empty());
        assert_eq!(p("@1password"), vec!["1password"]);
    }

    #[test]
    fn punctuation_after_the_handle_ends_it() {
        assert_eq!(p("@fredrik, @tobias."), vec!["fredrik", "tobias"]);
        assert_eq!(p("@fredrik's agent"), vec!["fredrik"]);
        assert_eq!(p("(@fredrik)"), vec!["fredrik"]);
    }

    #[test]
    fn a_run_into_another_word_is_no_mention() {
        assert!(p("@frédéric").is_empty());
        assert!(p("@fredrik_x").is_empty());
        assert!(p("@fredrik@host").is_empty());
    }

    #[test]
    fn too_long_is_no_mention() {
        let ok = "a".repeat(32);
        let long = "a".repeat(33);
        assert_eq!(p(&format!("@{ok}")), vec![ok]);
        assert!(p(&format!("@{long}")).is_empty());
        // Trailing hyphens do not count toward the length.
        assert_eq!(p(&format!("@{}--", "b".repeat(32))), vec!["b".repeat(32)]);
    }

    #[test]
    fn duplicates_come_once_in_first_order() {
        assert_eq!(p("@b @a @b @A @c"), vec!["b", "a", "c"]);
    }

    #[test]
    fn unknown_handles_are_split_out_in_order() {
        let handles = p("@zed @fredrik @nobody @tobias");
        let (known, unknown) = split_known(&handles, |h| h == "fredrik" || h == "tobias");
        assert_eq!(known, vec!["fredrik", "tobias"]);
        assert_eq!(unknown, vec!["zed", "nobody"]);
    }

    #[test]
    fn text_order_keeps_only_named_handles() {
        let stored = vec!["tobias".to_owned(), "fredrik".to_owned()];
        assert_eq!(
            in_text_order("@fredrik then @tobias", &stored),
            vec!["fredrik", "tobias"]
        );
        assert!(in_text_order("", &stored).is_empty());
    }

    #[test]
    fn handle_shape() {
        assert!(is_handle("fredrik"));
        assert!(is_handle("fredrik-claude"));
        assert!(is_handle("1x"));
        assert!(is_handle(&"a".repeat(32)));
        assert!(!is_handle(&"a".repeat(33)));
        assert!(!is_handle(""));
        assert!(!is_handle("-a"));
        assert!(!is_handle("Fredrik"));
        assert!(!is_handle("a_b"));
    }
}
