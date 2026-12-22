use std::collections::BTreeSet;

use crate::{fillers, note::Note};

const MAX_RESULTS: usize = 10;

// English words that say nothing about a note in any query language, even in capitals like the TO of an SQL statement.
const ALWAYS_FILLERS: [&str; 20] = [
    "am", "an", "as", "at", "be", "by", "do", "he", "if", "in", "is", "it", "me", "my", "of", "on",
    "or", "so", "to", "we",
];

pub fn words(text: &str, min_chars: usize) -> BTreeSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= min_chars)
        .map(str::to_string)
        .collect()
}

// A term matches the start of a word, so "commit" finds "commits" but "omp" not "compile"; two-letter terms
// match whole words only, or "db" would find every "dbt".
fn contains(text: &str, term: &str) -> bool {
    match term.chars().count() {
        ..3 => words(text, 2).contains(term),
        _ => text
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.starts_with(term)),
    }
}

// The all-caps words of a text (CI, DB, OMP), lower-cased for case-insensitive search.
fn uppercase_tokens(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| {
            word.chars().count() >= 2
                && word.chars().any(|c| c.is_uppercase())
                && !word.chars().any(|c| c.is_lowercase())
        })
        .map(str::to_lowercase)
        .collect()
}

// Notes matching the most terms come first, and fewer than half of them is noise unless no note matches more;
// then rare terms beat common ones, and the title weighs most, then the summary and `applies_when`.
pub fn search<'a>(notes: impl Iterator<Item = &'a Note>, query: &str) -> Vec<&'a Note> {
    let stop_words = fillers::of(query);
    let (filler_words, terms): (Vec<String>, Vec<String>) = words(query, 2)
        .into_iter()
        .filter(|word| !ALWAYS_FILLERS.contains(&word.as_str()))
        .partition(|word| stop_words.contains(&word.as_str()));
    let query_capitals = uppercase_tokens(query);
    // CI is a filler in Italian: it counts only where a note has it in capitals too.
    let acronyms: Vec<String> = filler_words
        .into_iter()
        .filter(|word| query_capitals.contains(word))
        .collect();
    let weighed: Vec<(Vec<usize>, &Note)> = notes
        .map(|note| {
            let summary = format!(
                "{} {}",
                note.summary().unwrap_or_default(),
                note.applies_when().unwrap_or_default()
            );
            let fields = [(3, note.title()), (2, &summary), (1, &note.body)]
                .map(|(weight, text)| (weight, text.to_lowercase(), uppercase_tokens(text)));
            let weight = |t: &String| -> usize {
                let matching = fields.iter().filter(|(_, text, _)| contains(text, t));
                matching.map(|(weight, ..)| weight).sum()
            };
            let acronym_weight = |t: &String| -> usize {
                let matching = fields.iter().filter(|(.., capitals)| capitals.contains(t));
                matching.map(|(weight, ..)| weight).sum()
            };
            let weights = terms
                .iter()
                .map(weight)
                .chain(acronyms.iter().map(acronym_weight))
                .collect();
            (weights, note)
        })
        .collect();
    // Without the acronyms: one would raise the bar for notes it can't match.
    let best = weighed
        .iter()
        .map(|(weights, _)| weights[..terms.len()].iter().filter(|&&w| w > 0).count())
        .max()
        .unwrap_or(0);
    let min_matched = terms.len().div_ceil(2).min(best).max(1);
    let total = weighed.len() as f64;
    let rarity: Vec<f64> = (0..terms.len() + acronyms.len())
        .map(|i| {
            let matching = weighed.iter().filter(|(w, _)| w[i] > 0).count() as f64;
            (1.0 + total / matching.max(1.0)).ln()
        })
        .collect();
    let mut scored: Vec<(usize, f64, &Note)> = weighed
        .into_iter()
        .map(|(weights, note)| {
            let matched = weights.iter().filter(|&&w| w > 0).count();
            let score = weights
                .iter()
                .zip(&rarity)
                .map(|(&w, r)| w as f64 * r)
                .sum();
            (matched, score, note)
        })
        .collect();
    scored.retain(|s| s.0 >= min_matched);
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| a.2.path.cmp(&b.2.path))
    });
    scored
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, _, n)| n)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(path: &str, title: &str, summary: &str, body: &str) -> Note {
        Note::parse(
            path.into(),
            &format!(
                "---\ntype: user\nscope: x\nsummary: {summary}\ncreated: 2026-09-24\n---\n# {title}\n\n{body}\n"
            ),
        )
    }

    fn found<'a>(notes: &'a [Note], query: &str) -> Vec<&'a str> {
        search(notes.iter(), query)
            .iter()
            .map(|n| n.path.as_str())
            .collect()
    }

    #[test]
    fn ranks_title_over_summary_over_body() {
        let notes = [
            note("a", "Other", "other", "mentions commits"),
            note("b", "Commit rules", "local only", "x"),
            note("c", "Other", "commit locally", "x"),
            note("d", "Unrelated", "nothing", "x"),
        ];
        let found: Vec<&str> = search(notes.iter(), "commit")
            .iter()
            .map(|n| n.path.as_str())
            .collect();
        assert_eq!(found, ["b", "c", "a"]);
    }

    #[test]
    fn two_letter_terms_match_whole_words_and_fillers_are_ignored() {
        let notes = [
            note("a", "CI runners", "self-hosted", "x"),
            note("b", "Feedback", "reply to feedback", "x"),
            note("c", "Go version", "pin Go 1.24", "uses the DB"),
            note("d", "CICD pipelines", "x", "x"),
            note("e", "Golang", "x", "x"),
            note("f", "dbt", "x", "x"),
            note(
                "g",
                "Permissions",
                "x",
                "GRANT SELECT ON reports TO analyst",
            ),
        ];
        assert_eq!(found(&notes, "ci"), ["a"], "not CICD");
        assert_eq!(found(&notes, "DB"), ["c"], "not dbt");
        assert_eq!(found(&notes, "Go"), ["c"], "not Golang");
        assert_eq!(found(&notes, "go"), ["c"], "not Golang");
        assert_eq!(
            found(&notes, "how to upgrade go"),
            ["c"],
            "`to` matches nothing"
        );
        assert!(found(&notes, "to").is_empty());
        assert!(
            found(&notes, "TO").is_empty(),
            "no acronym, even next to SQL keywords"
        );
        let who = [
            note("who", "World Health Organization (WHO)", "x", "x"),
            note("filler", "Contacts", "who to call", "x"),
        ];
        assert_eq!(found(&who, "WHO"), ["who"]);
        let no = [
            note("no", "Nitric oxide (NO)", "x", "x"),
            note("filler", "Contacts", "no phone", "x"),
        ];
        assert_eq!(found(&no, "NO"), ["no"]);
    }

    #[test]
    fn language_specific_fillers_are_ignored() {
        let french = [
            note("match", "Serveur", "x", "x"),
            note("filler", "Autre", "x", "le de est sur la"),
            note(
                "sql",
                "Reporting permissions",
                "x",
                "GRANT SELECT ON reports TO analyst",
            ),
        ];
        assert_eq!(
            found(
                &french,
                "Le serveur de recette est mis à jour à chaque fusion sur la branche principale."
            ),
            ["match"]
        );
        assert_eq!(
            found(
                &french,
                "Le serveur de recette est mis à jour à chaque fusion sur la branche principale. TO"
            ),
            ["match"],
            "TO is no filler in French"
        );
        let spanish = [
            note("match", "Servidor", "x", "x"),
            note("filler", "Outro", "x", "el de se en la"),
        ];
        assert_eq!(
            found(
                &spanish,
                "El servidor de pruebas se actualiza en cada fusión de la rama principal."
            ),
            ["match"]
        );
    }

    #[test]
    fn a_filler_in_capitals_counts_only_where_a_note_has_it_in_capitals() {
        let query =
            "La pipeline di CI della build non passa e il deploy è lento nel progetto ogni volta.";
        let acronym = note("acronym", "CI runners", "x", "x");
        let filler = note("filler", "Ci siamo", "ci la di", "ci");
        let in_summary = note("in-summary", "Runner setup", "CI", "x");
        let in_body = note("in-body", "Runner setup", "x", "CI");
        assert_eq!(
            found(&[in_body, filler, in_summary, acronym], query),
            ["acronym", "in-summary", "in-body"]
        );

        let acronym = note("acronym", "CI runners", "pipeline build deploy lento", "x");
        let half = note("half", "Pipeline build deploy lento", "x", "x");
        assert_eq!(
            found(&[acronym, half], query),
            ["acronym", "half"],
            "the acronym in one title doesn't raise the bar for other notes"
        );

        let acronym = note("acronym", "CI pipeline", "x", "x");
        let one_term = note("one-term", "Build", "x", "x");
        assert_eq!(
            found(&[acronym, one_term], query),
            ["acronym", "one-term"],
            "nor when neither note matches half the terms"
        );

        let query = "يتم تحديث خادم الاختبار في كل مرة يندمج فيها تعديل جديد مع الفرع الرئيسي";
        assert!(
            found(&[note("filler", "في المنزل", "x", "x")], query).is_empty(),
            "a script without capitals has no acronyms"
        );
    }

    #[test]
    fn terms_match_at_the_start_of_a_word() {
        let notes = [
            note("a", "Commits", "x", "x"),
            note("b", "Compile flags", "x", "x"),
        ];
        assert_eq!(found(&notes, "commit"), ["a"]);
        assert!(found(&notes, "omp").is_empty(), "not the omp in compile");
    }

    #[test]
    fn notes_matching_under_half_the_terms_are_dropped_and_rare_terms_rank_first() {
        let notes = [
            note("config", "Session config", "x", "x"),
            note("jsonb", "Jsonb filters", "x", "x"),
            note("both", "Jsonb config", "x", "x"),
            note("other-1", "Session timeout", "x", "x"),
            note("other-2", "Session cookies", "x", "x"),
        ];
        let found: Vec<&str> = search(notes.iter(), "jsonb config hibernate refactor")
            .iter()
            .map(|n| n.path.as_str())
            .collect();
        assert_eq!(found, ["both"], "the only note matching 2 of 4 terms");
        let found: Vec<&str> = search(notes.iter(), "jsonb session")
            .iter()
            .map(|n| n.path.as_str())
            .collect();
        assert_eq!(
            found,
            ["both", "jsonb", "config", "other-1", "other-2"],
            "jsonb is in 2 notes, session in 3"
        );
    }
}
