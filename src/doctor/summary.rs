use super::report::{Item, Status};
use crate::context::counted;
use crate::update;

// What `doctor` prints: every item when verbose, else a summary and the problems, errors first.
pub fn shown(items: &[Item], verbose: bool) -> Vec<String> {
    if verbose {
        return items.iter().map(Item::to_string).collect();
    }
    let errors = with_status(items, Status::Error);
    let warnings = with_status(items, Status::Warning);
    let summary = summary(
        errors.len(),
        warnings.len(),
        with_status(items, Status::Ok).len(),
    );
    std::iter::once(summary)
        .chain(errors.into_iter().chain(warnings).map(Item::to_string))
        .collect()
}

fn with_status(items: &[Item], status: Status) -> Vec<&Item> {
    items.iter().filter(|item| item.status == status).collect()
}

fn summary(errors: usize, warnings: usize, ok: usize) -> String {
    let mut counts: Vec<String> = [
        (errors, "error", "errors"),
        (warnings, "warning", "warnings"),
    ]
    .into_iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(n, one, many)| counted(n, one, many))
    .collect();
    if counts.is_empty() {
        counts.push("all good".into());
    }
    counts.push(counted(ok, "check ok", "checks ok"));
    format!(
        "petit-poucet {}: {} (`petit-poucet doctor --verbose` lists every check)",
        update::CURRENT,
        counts.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(statuses: &[Status]) -> Vec<Item> {
        statuses
            .iter()
            .enumerate()
            .map(|(n, status)| Item::new(format!("item {n}"), *status, "x", None))
            .collect()
    }

    #[test]
    fn only_problems_are_chosen_with_errors_first() {
        use Status::{Error, Info, Ok, Warning};
        let lines = shown(
            &items(&[Ok, Warning, Info, Error, Warning, Error, Ok]),
            false,
        );
        assert!(
            lines[0].contains(": 2 errors, 2 warnings, 2 checks ok ("),
            "{}",
            lines[0]
        );
        assert_eq!(
            lines[1..],
            [
                "item 3: error: x",
                "item 5: error: x",
                "item 1: warning: x",
                "item 4: warning: x"
            ]
        );
    }

    #[test]
    fn information_is_neither_a_problem_nor_ok_and_counts_are_singular_or_plural() {
        let lines = shown(&items(&[Status::Ok, Status::Info]), false);
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].contains(": all good, 1 check ok ("),
            "{}",
            lines[0]
        );
        let lines = shown(&items(&[Status::Error, Status::Ok, Status::Ok]), false);
        assert!(
            lines[0].contains(": 1 error, 2 checks ok ("),
            "{}",
            lines[0]
        );
    }

    #[test]
    fn verbose_chooses_every_item_in_order() {
        let items = items(&[Status::Ok, Status::Error, Status::Info]);
        assert_eq!(
            shown(&items, true),
            ["item 0: ok: x", "item 1: error: x", "item 2: info: x"]
        );
    }
}
