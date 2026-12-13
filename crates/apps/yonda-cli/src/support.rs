use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

/// Writes one line to stdout immediately, so output stays in order when piped to a file.
/// A reader that went away is not an error worth reporting.
pub fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

pub fn warn(text: &str) {
    let _ = writeln!(std::io::stderr().lock(), "yonda: {text}");
}

pub fn fail(text: &str, code: i32) -> ! {
    warn(text);
    std::process::exit(code)
}

pub struct UsageError(pub String);

/// A small argument parser: boolean flags, options that take a value (repeatable), positionals.
pub struct Arguments {
    pub positionals: Vec<String>,
    flags: BTreeSet<String>,
    options: BTreeMap<String, Vec<String>>,
}

impl Arguments {
    pub fn parse(tokens: &[String], flag_names: &[&str], option_names: &[&str]) -> Result<Self, UsageError> {
        let mut parsed = Arguments {
            positionals: Vec::new(),
            flags: BTreeSet::new(),
            options: BTreeMap::new(),
        };
        let mut tokens = tokens.iter();
        while let Some(token) = tokens.next() {
            if flag_names.contains(&token.as_str()) {
                parsed.flags.insert(token.clone());
            } else if option_names.contains(&token.as_str()) {
                let value = tokens
                    .next()
                    .ok_or_else(|| UsageError(format!("{token} needs a value")))?;
                parsed.options.entry(token.clone()).or_default().push(value.clone());
            } else if token.starts_with('-') && token != "-" {
                return Err(UsageError(format!("unknown option {token}")));
            } else {
                parsed.positionals.push(token.clone());
            }
        }
        Ok(parsed)
    }

    pub fn has(&self, flag: &str) -> bool {
        self.flags.contains(flag)
    }

    pub fn values(&self, option: &str) -> &[String] {
        self.options.get(option).map(Vec::as_slice).unwrap_or(&[])
    }

    pub fn value(&self, option: &str) -> Option<&str> {
        self.values(option).last().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn sorts_tokens_into_flags_options_and_positionals() {
        let words = tokens(&[
            "pro",
            "--all",
            "--ssh-arg",
            "-F",
            "--ssh-arg",
            "/tmp/config",
            "--offset",
            "100",
        ]);
        let Ok(args) = Arguments::parse(&words, &["--all"], &["--ssh-arg", "--offset"]) else {
            panic!("should parse");
        };

        assert_eq!(args.positionals, ["pro"]);
        assert!(args.has("--all") && !args.has("--json"));
        // An option's value is taken as is, even when it looks like an option itself.
        assert_eq!(args.values("--ssh-arg"), ["-F", "/tmp/config"]);
        assert_eq!(args.value("--offset"), Some("100"));
        assert_eq!(args.value("--remote-yonda"), None);
    }

    #[test]
    fn rejects_what_it_does_not_know() {
        assert!(Arguments::parse(&tokens(&["--nope"]), &[], &[]).is_err());
        assert!(Arguments::parse(&tokens(&["--offset"]), &[], &["--offset"]).is_err());
        assert!(Arguments::parse(&tokens(&["-"]), &[], &[]).is_ok());
    }
}
