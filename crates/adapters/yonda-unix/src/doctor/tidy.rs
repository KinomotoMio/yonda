//! What is printed may be pasted into an issue: it does not name the person's home, and
//! holds nothing a terminal would obey.

use yonda_protocol::doctor::Report;

/// `report` with every sentence and word in it made fit to print. `homes` are the ways the
/// home directory is written.
pub fn report(mut report: Report, homes: &[String]) -> Report {
    let fit = |word: &mut String| *word = text(word, homes);
    fit(&mut report.version);
    for finding in &mut report.findings {
        for word in [&mut finding.check, &mut finding.fact, &mut finding.says] {
            fit(word);
        }
        for word in [&mut finding.r#do, &mut finding.because_of].into_iter().flatten() {
            fit(word);
        }
    }
    report.there = report.there.map(|there| Box::new(self::report(*there, homes)));
    report
}

pub fn text(text: &str, homes: &[String]) -> String {
    let mut text: String = text.chars().filter(|&character| !is_obeyed(character)).collect();
    for home in homes {
        let mut rest = text.as_str();
        let mut done = String::new();
        while let Some(at) = rest.find(home.as_str()) {
            let after = &rest[at + home.len()..];
            // `/Users/ann` is not the beginning of `/Users/anna`.
            let is_whole = !after.starts_with(|next: char| next.is_alphanumeric() || matches!(next, '-' | '_'));
            done.push_str(&rest[..at]);
            done.push_str(if is_whole { "~" } else { home });
            rest = after;
        }
        done.push_str(rest);
        text = done;
    }
    text
}

/// Whether a terminal may do something else with it than show it: begin a line, or write one
/// backwards.
fn is_obeyed(character: char) -> bool {
    character.is_control()
        || matches!(character, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_home_directory_is_not_named() {
        let homes = ["/System/Volumes/Data/Users/ann".to_string(), "/Users/ann".to_string()];
        assert_eq!(
            text(
                "It is at /Users/ann/x, not /Users/anna/x or /System/Volumes/Data/Users/ann.",
                &homes
            ),
            "It is at ~/x, not /Users/anna/x or ~."
        );
    }

    #[test]
    fn a_terminal_is_told_nothing_but_text() {
        assert_eq!(text("a\u{1b}[31mb\r\nc\u{9b}d 好", &[]), "a[31mbcd 好");
        assert_eq!(text("a\u{202e}b\u{2066}c\u{2028}d\u{200f}e\u{61c}f", &[]), "abcdef");
    }
}
