//! How the strategies that pace a stream describe themselves.
//!
//! There is more than one way to decide how much to send, none is best on every network,
//! and finding a better one is work that people and agents do together. So each is a named
//! thing that says what it does, when to choose it, where it comes from and what can be
//! set on it: enough for someone who has never seen it to pick one and adjust it, the way
//! an agent reads the description of a skill before using it. The default needs no choosing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What a strategy decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layer {
    /// How many bits and frames a second the encoder aims for.
    Pacing,
    /// When packets of the direct connection may leave.
    Transport,
    /// What a client that lost frames is sent on its way with.
    Repair,
}

/// Something that can be set on a strategy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Parameter {
    pub name: String,
    /// What it does, and which way to move it for what.
    pub description: String,
    pub unit: String,
    pub default: f64,
    pub least: f64,
    pub most: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Strategy {
    /// What it is chosen by. Lower case, no spaces.
    pub name: String,
    pub layer: Layer,
    /// One line: what it does.
    pub summary: String,
    /// When to choose it, and what it is known to do badly.
    pub description: String,
    /// Where it comes from: a standard, a paper, an implementation, or this project.
    pub source: String,
    /// The one used when nothing is chosen.
    #[serde(default)]
    pub default: bool,
    /// Not to be relied on: here for measuring and comparing.
    #[serde(default)]
    pub experimental: bool,
    #[serde(default)]
    pub parameters: Vec<Parameter>,
}

/// A strategy picked by name, with what was set on it: `name`, or `name:key=value,key=value`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Choice {
    pub name: String,
    pub settings: BTreeMap<String, f64>,
}

/// As it is chosen: what [`Choice::parse`] reads back.
impl std::fmt::Display for Choice {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.name)?;
        for (index, (key, value)) in self.settings.iter().enumerate() {
            write!(formatter, "{}{key}={value}", if index == 0 { ':' } else { ',' })?;
        }
        Ok(())
    }
}

impl Choice {
    pub fn parse(text: &str) -> Result<Self, String> {
        let (name, settings) = text.split_once(':').unwrap_or((text, ""));
        let name = name.trim();
        if name.is_empty() {
            return Err("a strategy is chosen by name, as in `name` or `name:key=value`".to_string());
        }
        let mut choice = Choice {
            name: name.to_string(),
            settings: BTreeMap::new(),
        };
        for setting in settings.split(',').map(str::trim).filter(|setting| !setting.is_empty()) {
            let (key, value) = setting
                .split_once('=')
                .ok_or_else(|| format!("`{setting}` is not of the form key=value"))?;
            let value = value
                .trim()
                .parse::<f64>()
                .map_err(|_| format!("`{}` is not a number", value.trim()))?;
            choice.settings.insert(key.trim().to_string(), value);
        }
        Ok(choice)
    }
}

impl Strategy {
    /// Every parameter's value under `choice`: what it sets, and the default for the rest.
    /// An error says what is wrong with the choice, in words for whoever made it.
    pub fn settings(&self, choice: &Choice) -> Result<BTreeMap<String, f64>, String> {
        for (key, value) in &choice.settings {
            let Some(parameter) = self.parameters.iter().find(|parameter| &parameter.name == key) else {
                let known: Vec<&str> = self
                    .parameters
                    .iter()
                    .map(|parameter| parameter.name.as_str())
                    .collect();
                return Err(match known.as_slice() {
                    [] => format!("{} has nothing to set, so not `{key}`", self.name),
                    known => format!("{} has no `{key}`; it has {}", self.name, known.join(", ")),
                });
            };
            if !(parameter.least..=parameter.most).contains(value) {
                return Err(format!(
                    "{}'s {key} is {value}, and has to be between {} and {} {}",
                    self.name, parameter.least, parameter.most, parameter.unit
                ));
            }
        }
        Ok(self
            .parameters
            .iter()
            .map(|parameter| {
                (
                    parameter.name.clone(),
                    choice
                        .settings
                        .get(&parameter.name)
                        .copied()
                        .unwrap_or(parameter.default),
                )
            })
            .collect())
    }
}

/// Finds what `choice` names among `strategies` and works out its settings.
pub fn chosen<'a>(
    strategies: &'a [Strategy],
    choice: &Choice,
) -> Result<(&'a Strategy, BTreeMap<String, f64>), String> {
    let strategy = strategies
        .iter()
        .find(|strategy| strategy.name == choice.name)
        .ok_or_else(|| {
            let names: Vec<&str> = strategies.iter().map(|strategy| strategy.name.as_str()).collect();
            format!(
                "there is no strategy called `{}`; there are {}",
                choice.name,
                names.join(", ")
            )
        })?;
    Ok((strategy, strategy.settings(choice)?))
}

/// The list as text, for a person or an agent to read through.
pub fn describe(strategies: &[Strategy]) -> String {
    let mut text = String::new();
    for (layer, title) in [
        (
            Layer::Pacing,
            "Pacing: how many bits and frames a second the encoder aims for",
        ),
        (
            Layer::Transport,
            "Transport: when packets of the direct connection may leave",
        ),
        (
            Layer::Repair,
            "Repair: what a client that lost frames is sent on its way with",
        ),
    ] {
        let of_layer: Vec<&Strategy> = strategies.iter().filter(|strategy| strategy.layer == layer).collect();
        if of_layer.is_empty() {
            continue;
        }
        text.push_str(&format!("{title}\n"));
        for strategy in of_layer {
            let marks = match (strategy.default, strategy.experimental) {
                (true, _) => "  (default)",
                (_, true) => "  (experimental)",
                _ => "",
            };
            text.push_str(&format!("\n  {}{marks}\n", strategy.name));
            text.push_str(&wrapped("    ", &strategy.summary));
            text.push_str(&wrapped("    ", &strategy.description));
            text.push_str(&wrapped("    Source: ", &strategy.source));
            for parameter in &strategy.parameters {
                text.push_str(&format!(
                    "    {}={} ({} to {} {})\n",
                    parameter.name, parameter.default, parameter.least, parameter.most, parameter.unit
                ));
                text.push_str(&wrapped("        ", &parameter.description));
            }
        }
        text.push('\n');
    }
    text
}

/// `text` in lines of some ninety columns, the first after `lead` and the rest under it.
fn wrapped(lead: &str, text: &str) -> String {
    let indent = " ".repeat(lead.chars().count());
    let mut lines = String::new();
    let mut line = lead.to_string();
    for word in text.split_whitespace() {
        if line.chars().count() + word.chars().count() + 1 > 92 && line.trim() != lead.trim() {
            lines.push_str(line.trim_end());
            lines.push('\n');
            line = indent.clone();
        }
        line.push_str(word);
        line.push(' ');
    }
    lines.push_str(line.trim_end());
    lines.push('\n');
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Strategy {
        Strategy {
            name: "steady".into(),
            layer: Layer::Pacing,
            summary: "Sends the same whatever happens.".into(),
            description: "For finding out what a connection does to a known stream.".into(),
            source: "This test.".into(),
            default: false,
            experimental: true,
            parameters: vec![Parameter {
                name: "rate".into(),
                description: "Bits a second.".into(),
                unit: "bit/s".into(),
                default: 2_000_000.0,
                least: 250_000.0,
                most: 100_000_000.0,
            }],
        }
    }

    #[test]
    fn a_choice_is_a_name_and_what_is_set_on_it() {
        assert_eq!(
            Choice::parse("steady"),
            Ok(Choice {
                name: "steady".into(),
                settings: BTreeMap::new()
            })
        );
        let choice = Choice::parse(" steady: rate = 5e6 , ").unwrap();
        assert_eq!(choice.settings, BTreeMap::from([("rate".to_string(), 5_000_000.0)]));
        assert!(Choice::parse("").is_err());
        assert!(Choice::parse("steady:rate").unwrap_err().contains("key=value"));
        assert!(Choice::parse("steady:rate=fast").unwrap_err().contains("not a number"));
        // And is written as it is read.
        for text in ["steps", "steps:least-per-pixel=0.05,start=500000", "fixed:rate=3000000"] {
            assert_eq!(Choice::parse(text).unwrap().to_string(), text);
        }
    }

    #[test]
    fn what_is_not_set_takes_its_default_and_what_cannot_be_set_is_refused_in_words() {
        let strategies = [example()];
        let (strategy, settings) = chosen(&strategies, &Choice::parse("steady").unwrap()).unwrap();
        assert_eq!((strategy.name.as_str(), settings["rate"]), ("steady", 2_000_000.0));
        assert_eq!(
            chosen(&strategies, &Choice::parse("steady:rate=3000000").unwrap())
                .unwrap()
                .1["rate"],
            3_000_000.0
        );

        let refused = |text: &str| chosen(&strategies, &Choice::parse(text).unwrap()).unwrap_err();
        assert_eq!(
            refused("swift"),
            "there is no strategy called `swift`; there are steady"
        );
        assert_eq!(refused("steady:speed=1"), "steady has no `speed`; it has rate");
        assert_eq!(
            refused("steady:rate=1"),
            "steady's rate is 1, and has to be between 250000 and 100000000 bit/s"
        );
    }

    #[test]
    fn the_list_reads_as_text_and_survives_json() {
        let text = describe(&[example()]);
        assert!(
            text.contains("\n  steady  (experimental)\n    Sends the same whatever happens.\n"),
            "{text}"
        );
        assert!(text.contains("    Source: This test.\n"), "{text}");
        assert!(
            text.contains("    rate=2000000 (250000 to 100000000 bit/s)\n        Bits a second.\n"),
            "{text}"
        );
        let json = serde_json::to_string(&[example()]).unwrap();
        assert_eq!(serde_json::from_str::<Vec<Strategy>>(&json).unwrap(), [example()]);
    }
}
