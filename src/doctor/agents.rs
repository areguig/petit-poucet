use super::report::{Item, Status};
use crate::agent::{Agent, Dirs};
use crate::setup::{self, Outcome, Part};

pub fn wiring(agent: Agent, dirs: &Dirs) -> Item {
    let repair = setup::repair_command(agent);
    let outcomes = setup::report(agent, setup::Mode::Check, dirs, true);
    match failures(&outcomes, &repair) {
        Some(reasons) => Item::new(agent.name(), Status::Error, reasons, Some(repair)),
        None => Item::new(
            agent.name(),
            Status::Ok,
            "wired (configuration and skills)",
            None,
        ),
    }
}

// The item already ends with the repair command, so each reason drops its own copy.
fn failures(outcomes: &[Outcome], repair: &str) -> Option<String> {
    let advice = format!(": run `{repair}`");
    let reasons: Vec<String> = outcomes
        .iter()
        .filter(|outcome| !outcome.ok)
        .map(|outcome| {
            let reason = without_quoted_source(&outcome.text);
            let reason = reason.strip_suffix(&advice).unwrap_or(&reason);
            match outcome.part {
                Part::Wiring => reason.to_string(),
                Part::Skills => format!("skills: {reason}"),
            }
        })
        .collect();
    (!reasons.is_empty()).then(|| reasons.join("; "))
}

// A TOML parse error quotes the file's line behind a `|` gutter, and that line can hold a secret.
fn without_quoted_source(error: &str) -> String {
    error
        .lines()
        .filter(|line| {
            !line
                .trim_start_matches(|c: char| c.is_ascii_digit() || c.is_whitespace())
                .starts_with('|')
        })
        .collect::<Vec<_>>()
        .join("\n")
}
