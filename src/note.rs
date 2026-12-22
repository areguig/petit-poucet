use std::ops::Range;
use std::sync::LazyLock;

use jiff::civil::Date;
use pulldown_cmark::{Event, Options, Parser, Tag};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::vault::{PROJECTS, TOPICS};

pub const REQUIRED_TAG: &str = "agent-memory";
pub const ALL_REPOS: &str = "all repos";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum NoteType {
    User,
    Feedback,
    Project,
    Reference,
}

impl NoteType {
    pub fn name(self) -> &'static str {
        match self {
            NoteType::User => "user",
            NoteType::Feedback => "feedback",
            NoteType::Project => "project",
            NoteType::Reference => "reference",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Frontmatter {
    #[serde(rename = "type")]
    pub note_type: NoteType,
    pub scope: String,
    pub summary: Option<String>,
    pub created: Date,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<Date>,
    #[serde(default)]
    pub tags: Vec<String>,
    // Preferences only: when it applies; absent means always.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub applies_when: Option<String>,
    // Keys petit-poucet doesn't know (Obsidian's aliases, cssclasses, plugin keys): a rewrite keeps them.
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}

// `path` is relative to the vault root, without `.md`, as in `[[links]]`.
#[derive(Debug)]
pub struct Note {
    pub path: String,
    pub frontmatter: Result<Frontmatter, String>,
    pub body: String,
}

impl Note {
    pub fn parse(path: String, text: &str) -> Note {
        let (frontmatter, body) = match split_frontmatter(text) {
            Some((yaml, body)) => (parse_yaml(yaml), body),
            None => (Err("no frontmatter".to_string()), text),
        };
        Note {
            path,
            frontmatter,
            body: body.to_string(),
        }
    }

    pub fn place(&self) -> Place<'_> {
        Place::of(&self.path)
    }

    pub fn title(&self) -> &str {
        self.body
            .lines()
            .find_map(|line| line.strip_prefix("# "))
            .map(str::trim)
            .unwrap_or_else(|| self.path.rsplit('/').next().unwrap_or_default())
    }

    pub fn summary(&self) -> Option<&str> {
        let summary = self.frontmatter.as_ref().ok()?.summary.as_deref()?.trim();
        (!summary.is_empty()).then_some(summary)
    }

    pub fn applies_when(&self) -> Option<&str> {
        let when = self
            .frontmatter
            .as_ref()
            .ok()?
            .applies_when
            .as_deref()?
            .trim();
        (!when.is_empty()).then_some(when)
    }
}

// Where a note lives; its folder decides its scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place<'a> {
    Preferences,
    Project(&'a str),
    Topic(&'a str),
}

impl<'a> Place<'a> {
    pub fn of(path: &'a str) -> Place<'a> {
        match path.split('/').collect::<Vec<_>>()[..] {
            [PROJECTS, key, _] => Place::Project(key),
            [TOPICS, key, _] => Place::Topic(key),
            _ => Place::Preferences,
        }
    }

    pub fn scope(self) -> &'a str {
        match self {
            Place::Preferences => ALL_REPOS,
            Place::Project(key) | Place::Topic(key) => key,
        }
    }
}

// The shape memory_save gives names and topic keys: anything else could write lines into the Index or a path outside the vault.
pub fn is_slug(name: &str) -> bool {
    !name.is_empty() && slug::slugify(name) == name
}

pub fn render(frontmatter: &impl Serialize, body: &str) -> Result<String, String> {
    // One line per value: folded `>-` blocks are hard to edit by hand in Obsidian.
    let mut options = serde_saphyr::SerializerOptions::default();
    options.prefer_block_scalars = false;
    let yaml =
        serde_saphyr::to_string_with_options(frontmatter, options).map_err(|e| e.to_string())?;
    Ok(format!("---\n{yaml}---\n\n{body}"))
}

pub fn split_frontmatter(text: &str) -> Option<(&str, &str)> {
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let end = rest
        .match_indices("\n---")
        .find(|(i, _)| matches!(rest[i + 4..].chars().next(), None | Some('\n' | '\r')))?
        .0;
    let body = rest[end + 4..].trim_start_matches(['\r', '\n']);
    Some((&rest[..=end], body))
}

pub fn parse_yaml<'a, T: Deserialize<'a>>(yaml: &'a str) -> Result<T, String> {
    serde_saphyr::from_str(yaml).map_err(yaml_error)
}

// serde-saphyr renders a multi-line snippet; the first line holds the message.
pub fn yaml_error(error: serde_saphyr::Error) -> String {
    let text = error.to_string();
    let first = text.lines().next().unwrap_or_default();
    first.strip_prefix("error: ").unwrap_or(first).to_string()
}

// Between its brackets a link may wrap to the next line, but another `[[`, a blank line or a masked code block (NUL)
// means that the opening ones were never closed. An escaped `\[` in an alias is text.
static LINK: LazyLock<Regex> = LazyLock::new(|| {
    let char_except = |stops: &str| format!(r"(?:(?:\r?\n)?\[?[^\[\]\r\n\x00{stops}])");
    let (target, suffix) = (char_except("|#"), char_except(""));
    Regex::new(&format!(
        r"\[\[({target}+\[?)([#|](?:{suffix}|\\\[)*\[?)?\]\]"
    ))
    .unwrap()
});

// A `[[wikilink]]` outside code: the bytes it spans, its target and its `#heading`/`|alias` suffix.
struct WikiLink<'a> {
    range: Range<usize>,
    target: &'a str,
    suffix: &'a str,
}

// Every `[[ ]]` of `text` that is prose: in a code span or a code block it is an example, not a link (#276).
fn wikilinks(text: &str) -> Vec<WikiLink<'_>> {
    LINK.captures_iter(&mask_code(text))
        .map(|captures| WikiLink {
            range: captures.get(0).unwrap().range(),
            target: text[captures.get(1).unwrap().range()].trim(),
            suffix: captures.get(2).map_or("", |m| &text[m.range()]),
        })
        .collect()
}

// The text with its code blanked out byte for byte, so that positions in it hold in the original: a link may
// have a code span in its name or alias, but never runs across a code block, which becomes NULs.
fn mask_code(text: &str) -> String {
    let mut masked = text.as_bytes().to_vec();
    // Without these, a table reads as one paragraph and a footnote's second paragraph as an indented code block.
    let options = Options::ENABLE_TABLES | Options::ENABLE_FOOTNOTES;
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        match event {
            Event::Code(_) => masked[range].fill(b'x'),
            Event::Start(Tag::CodeBlock(_)) => masked[range].fill(0),
            _ => {}
        }
    }
    String::from_utf8(masked).expect("code ranges fall on character boundaries")
}

// Rebuilds the body from its own bytes, replacing the ranges `replace` returns text for: never a re-render.
fn replace_links(body: &str, replace: impl Fn(&WikiLink) -> Option<String>) -> String {
    let mut out = String::with_capacity(body.len());
    let mut cursor = 0;
    for link in wikilinks(body) {
        out.push_str(&body[cursor..link.range.start]);
        match replace(&link) {
            Some(text) => out.push_str(&text),
            None => out.push_str(&body[link.range.clone()]),
        }
        cursor = link.range.end;
    }
    out.push_str(&body[cursor..]);
    out
}

// The header, blank lines after it included, and the body of a file. `links`, `map_links` and `unlink` take the
// body alone: a header is YAML, and a body may itself start with a `---` rule (#276).
fn split_header(text: &str) -> (&str, &str) {
    let body = split_frontmatter(text).map_or(text, |(_, body)| body);
    text.split_at(text.len() - body.len())
}

// Rewrites the body of a note file; the header goes back exactly as it came.
pub fn rewrite_body(text: &str, rewrite: impl Fn(&str) -> String) -> String {
    let (header, body) = split_header(text);
    format!("{header}{}", rewrite(body))
}

pub fn links(body: &str) -> impl Iterator<Item = &str> {
    wikilinks(body).into_iter().map(|link| link.target)
}

// Replaces each link target for which `new_target` returns Some, keeping `#heading` and `|alias`.
pub fn map_links(body: &str, new_target: impl Fn(&str) -> Option<String>) -> String {
    replace_links(body, |link| {
        new_target(link.target).map(|target| format!("[[{target}{}]]", link.suffix))
    })
}

// Turns links to `target` into plain text: their alias, or `plain` when they have none.
pub fn unlink(body: &str, target: &str, plain: &str) -> String {
    replace_links(body, |link| {
        (link.target == target).then(|| match link.suffix.split_once('|') {
            Some((_, alias)) => alias.to_string(),
            None => plain.to_string(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "---\ntype: feedback\nscope: all repos\nsummary: commit locally\ncreated: 2026-09-14\ntags: [agent-memory, git]\n---\n\n# Commit rules\n\nBody.\n";

    #[test]
    fn parses_a_note() {
        let note = Note::parse("Preferences/commit".into(), GOOD);
        let fm = note.frontmatter.as_ref().unwrap();
        assert_eq!(fm.note_type, NoteType::Feedback);
        assert_eq!(fm.scope, ALL_REPOS);
        assert_eq!(fm.created, jiff::civil::date(2026, 9, 14));
        assert_eq!(note.summary(), Some("commit locally"));
        assert!(note.body.starts_with("# Commit rules"));
    }

    // Notes edited on Windows may have CRLF line endings.
    #[test]
    fn parses_a_note_with_crlf_line_endings() {
        let note = Note::parse("Preferences/commit".into(), &GOOD.replace('\n', "\r\n"));
        let fm = note.frontmatter.as_ref().unwrap();
        assert_eq!(fm.created, jiff::civil::date(2026, 9, 14));
        assert_eq!(note.summary(), Some("commit locally"));
        assert_eq!(note.title(), "Commit rules");
    }

    #[test]
    fn reports_bad_frontmatter_on_one_line() {
        let note = Note::parse("x".into(), &GOOD.replace("feedback", "opinion"));
        let err = note.frontmatter.unwrap_err();
        assert!(err.contains("opinion") && !err.contains('\n'), "{err}");
        assert!(
            Note::parse("x".into(), "# no frontmatter")
                .frontmatter
                .is_err()
        );
    }

    #[test]
    fn render_round_trips_and_quotes_what_yaml_needs() {
        let note = Note::parse("Preferences/commit".into(), GOOD);
        let mut fm = note.frontmatter.unwrap();
        fm.summary = Some("plugin + MCP server: 3 tools".into());
        let text = render(&fm, "# Title\n\nBody\n").unwrap();
        let again = Note::parse("Preferences/commit".into(), &text);
        let parsed = again.frontmatter.as_ref().unwrap();
        assert_eq!(parsed.summary, fm.summary);
        assert_eq!(parsed.created, fm.created);
        assert_eq!(parsed.tags, fm.tags);
        assert_eq!(again.title(), "Title");
        assert!(!text.contains("updated"), "{text}");

        fm.summary = Some("a long summary ".repeat(10).trim().to_string());
        let text = render(&fm, "").unwrap();
        assert!(
            text.contains(&format!("summary: {}\n", fm.summary.as_ref().unwrap())),
            "{text}"
        );
    }

    #[test]
    fn render_keeps_the_keys_it_does_not_know_after_its_own() {
        let yaml = "aliases: [seven, \"007\"]\ntype: user\nscope: all repos\ncssclasses: wide\nsummary: s\ncreated: 2026-09-14\ntags: [agent-memory]\nplugin:\n  depth: 2\n  enabled: true\n";
        let fm: Frontmatter = parse_yaml(yaml).unwrap();
        let text = render(&fm, "").unwrap();
        assert!(
            text.ends_with(
                "tags:\n- agent-memory\naliases:\n- seven\n- \"007\"\ncssclasses: wide\nplugin:\n  depth: 2\n  enabled: true\n---\n\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn a_notes_folder_decides_its_place_and_scope() {
        assert_eq!(Place::of("Preferences/a"), Place::Preferences);
        assert_eq!(Place::of("Projects/app/a"), Place::Project("app"));
        assert_eq!(Place::of("Topics/homelab/a").scope(), "homelab");
        assert_eq!(Place::Preferences.scope(), ALL_REPOS);
    }

    #[test]
    fn title_falls_back_to_the_file_name() {
        assert_eq!(
            Note::parse("Preferences/commit".into(), "no heading").title(),
            "commit"
        );
    }

    #[test]
    fn maps_links_keeping_heading_and_alias() {
        let body = "[[a]], [[b|alias]], [[a#Heading]] and [[c]]";
        let mapped = map_links(body, |t| (t != "c").then(|| format!("Preferences/{t}")));
        assert_eq!(
            mapped,
            "[[Preferences/a]], [[Preferences/b|alias]], [[Preferences/a#Heading]] and [[c]]"
        );
    }

    #[test]
    fn unlinks_only_the_target_keeping_aliases() {
        let body = "[[a]], [[a|the rule]], [[a#H]] and [[b]]";
        assert_eq!(
            unlink(body, "a", "Commit rules"),
            "Commit rules, the rule, Commit rules and [[b]]"
        );
    }

    #[test]
    fn finds_links() {
        let body = "See [[Preferences/a]], [[Projects/p/b|alias]] and [[Projects/p/c#Heading]].";
        assert_eq!(
            links(body).collect::<Vec<_>>(),
            ["Preferences/a", "Projects/p/b", "Projects/p/c"]
        );
    }

    // The same link in prose, a code span, a fence and an indented block (#276).
    const CODE_AND_PROSE: &str = r#"In prose [[Preferences/old#Heading|alias]] is a link.

Inline `[[Preferences/old#Heading|alias]]` is not.

```sh
[[Preferences/old#Heading|alias]]
```

    [[Preferences/old#Heading|alias]]

Ends with prose [[Preferences/old]] and [[Preferences/old|plain]].
"#;

    #[test]
    fn reports_no_link_inside_code() {
        // The prose link on the first line, then the two the last line ends with.
        assert_eq!(
            links(CODE_AND_PROSE).collect::<Vec<_>>(),
            ["Preferences/old", "Preferences/old", "Preferences/old"]
        );
    }

    #[test]
    fn maps_links_only_outside_code_keeping_heading_and_alias() {
        assert_eq!(
            map_links(CODE_AND_PROSE, |t| Some(format!("Preferences/new/{t}"))),
            CODE_AND_PROSE
                .replacen(
                    "In prose [[Preferences/old#Heading|alias]]",
                    "In prose [[Preferences/new/Preferences/old#Heading|alias]]",
                    1
                )
                .replacen(
                    "Ends with prose [[Preferences/old]] and [[Preferences/old|plain]].",
                    "Ends with prose [[Preferences/new/Preferences/old]] and [[Preferences/new/Preferences/old|plain]].",
                    1
                )
        );
    }

    #[test]
    fn unlinks_only_outside_code_keeping_aliases() {
        let expected = CODE_AND_PROSE
            .replacen(
                "In prose [[Preferences/old#Heading|alias]]",
                "In prose alias",
                1,
            )
            .replacen(
                "Ends with prose [[Preferences/old]] and [[Preferences/old|plain]].",
                "Ends with prose Old rules and plain.",
                1,
            );
        assert_eq!(
            unlink(CODE_AND_PROSE, "Preferences/old", "Old rules"),
            expected
        );
    }

    #[test]
    fn adjacent_prose_links_are_both_rewritten() {
        let body = "[[a]][[b]] and `[[a]]`";
        assert_eq!(
            map_links(body, |t| Some(format!("P/{t}"))),
            "[[P/a]][[P/b]] and `[[a]]`"
        );
        assert_eq!(unlink(body, "a", "A"), "A[[b]] and `[[a]]`");
    }

    // Nothing outside the matched ranges moves: rewrites never re-render Markdown.
    #[test]
    fn a_rewrite_leaves_every_other_byte_alone() {
        let body = "# T\n\n[[a]] in `[[a]]` and:\n\n```\n[[a]]\n```\n";
        let mapped = map_links(body, |t| Some(format!("P/{t}")));
        assert_eq!(mapped, body.replacen("[[a]] in", "[[P/a]] in", 1));
        assert_eq!(unlink(body, "a", "A"), body.replacen("[[a]] in", "A in", 1));
    }

    // A code span that opens `[[` must not swallow the prose link after it (#276).
    const CROSS_BOUNDARY: &str =
        "Use `[[` then [[Preferences/old]], and `[[` again [[Preferences/old|alias]].";

    #[test]
    fn finds_the_prose_link_a_code_span_opening_a_bracket_could_swallow() {
        assert_eq!(
            links(CROSS_BOUNDARY).collect::<Vec<_>>(),
            ["Preferences/old", "Preferences/old"]
        );
    }

    #[test]
    fn rewrites_that_prose_link_and_leaves_the_code_spans_as_they_are() {
        assert_eq!(
            map_links(CROSS_BOUNDARY, |t| Some(format!("Preferences/new/{t}"))),
            CROSS_BOUNDARY
                .replacen(
                    "then [[Preferences/old]],",
                    "then [[Preferences/new/Preferences/old]],",
                    1
                )
                .replacen(
                    "again [[Preferences/old|alias]].",
                    "again [[Preferences/new/Preferences/old|alias]].",
                    1
                )
        );
        assert_eq!(
            unlink(CROSS_BOUNDARY, "Preferences/old", "Old rules"),
            CROSS_BOUNDARY
                .replacen("then [[Preferences/old]],", "then Old rules,", 1)
                .replacen("again [[Preferences/old|alias]].", "again alias.", 1)
        );
    }

    // Code in an alias is part of the link; a link in code is an example (#276).
    #[test]
    fn a_link_with_code_in_its_alias_is_still_a_link() {
        let body =
            "See [[a|run `cargo test`]], not `[[a|run]]` or `[[` then [[a#`x`|`y` and `z`]].\n";
        assert_eq!(links(body).collect::<Vec<_>>(), ["a", "a"]);
        assert_eq!(
            map_links(body, |_| Some("b".into())),
            "See [[b|run `cargo test`]], not `[[a|run]]` or `[[` then [[b#`x`|`y` and `z`]].\n"
        );
        assert_eq!(
            unlink(body, "a", "A"),
            "See run `cargo test`, not `[[a|run]]` or `[[` then `y` and `z`.\n"
        );
    }

    #[test]
    fn a_link_with_code_in_its_target_is_still_a_link() {
        let body = "See [[Run `cargo test`]], not ``[[Run `cargo test`]]``.\n";
        assert_eq!(links(body).collect::<Vec<_>>(), ["Run `cargo test`"]);
    }

    #[test]
    fn an_alias_may_hold_closing_brackets_in_code() {
        let body = "See [[a|write `]]` literally]] and [[b]].\n";
        assert_eq!(links(body).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(
            unlink(body, "a", "A"),
            "See write `]]` literally and [[b]].\n"
        );
    }

    #[test]
    fn an_unfinished_opener_swallows_no_link_and_ends_with_its_paragraph() {
        for body in [
            "Opens with [[ and closes with `]]`.\n\nSee [[a]].",
            "Opens with [[ and closes with `]]`. See [[a]].",
            "An unfinished [[b|alias `]]`, then [[a]].",
            "Opens with [[ here.\n\nCloses ]] there, see [[a]].",
            "Opens with [[ here.\r\n\r\nCloses ]] there, see [[a]].",
        ] {
            assert_eq!(links(body).collect::<Vec<_>>(), ["a"], "{body}");
        }
    }

    #[test]
    fn a_link_may_wrap_and_hold_a_single_bracket() {
        assert_eq!(
            links(
                "[[a|a long\nalias]], [[b|the [ command]], [[c|a\r\n[ b]], [[d|the \\[[ operator]]"
            )
            .collect::<Vec<_>>(),
            ["a", "b", "c", "d"]
        );
    }

    #[test]
    fn code_ends_with_its_table_cell_and_a_footnote_paragraph_is_no_code() {
        let table = "| Key | Notes |\n|---|---|\n| ` | See [[a]] |\n| ~ | `$HOME`, not `[[b]]` |\n";
        assert_eq!(links(table).collect::<Vec<_>>(), ["a"]);
        let footnote = "Text[^1].\n\n[^1]: First.\n\n    See [[a]].\n";
        assert_eq!(links(footnote).collect::<Vec<_>>(), ["a"]);
    }

    #[test]
    fn a_bracket_in_code_or_a_block_between_them_makes_no_link() {
        for body in ["[[a|b `]]`", "`[[`a]]", "[[a|b\n\n```\nx\n```\n\n]]"] {
            assert_eq!(links(body).count(), 0, "{body}");
        }
    }

    // The header is YAML, not Markdown: parsed as Markdown its block scalar would open an HTML comment
    // over the whole file, and the code span of the body would read as prose (#276).
    #[test]
    fn a_header_never_decides_how_the_body_parses() {
        let text = concat!(
            "---\ntype: reference\nscope: all repos\n",
            "summary: |\n  shell samples\n\n  <!-- example\n",
            "created: 2026-12-21\ntags: [agent-memory]\n---\n\n",
            "# Bash tests\n\n",
            "Use `[[Preferences/old]]` in bash.\n\n",
            "See [[Preferences/old|the suite]].\n"
        );
        assert_eq!(
            rewrite_body(text, |body| map_links(body, |t| Some(format!(
                "Preferences/new/{t}"
            )))),
            text.replacen(
                "See [[Preferences/old|the suite]].",
                "See [[Preferences/new/Preferences/old|the suite]].",
                1
            )
        );
        assert_eq!(
            rewrite_body(text, |body| unlink(body, "Preferences/old", "Old rules")),
            text.replacen("See [[Preferences/old|the suite]].", "See the suite.", 1)
        );
    }

    // A body may start with a thematic break: two of them are not a header (#276).
    #[test]
    fn a_link_between_two_rules_opening_a_body_is_found_and_rewritten() {
        let body = "---\n\nSee [[a]].\n\n---\n\nEnd.\n";
        assert_eq!(links(body).collect::<Vec<_>>(), ["a"]);
        assert_eq!(
            map_links(body, |_| Some("b".into())),
            body.replace("[[a]]", "[[b]]")
        );
        assert_eq!(unlink(body, "a", "A"), body.replace("[[a]]", "A"));
    }

    // A fence the parser never closed is still code.
    #[test]
    fn an_unclosed_fence_is_still_code() {
        let body = "prose [[a]]\n\n```sh\n[[a]]\n";
        assert_eq!(links(body).collect::<Vec<_>>(), ["a"]);
    }
}
