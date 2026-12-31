use std::sync::LazyLock;

use regex::Regex;

const CREDENTIAL_ASSIGNMENT: &str = "credential assignment";

static PATTERNS: LazyLock<Vec<(&str, Regex)>> = LazyLock::new(|| {
    [
        ("AWS access key", r"\b(AKIA|ASIA)[0-9A-Z]{16}\b"),
        (
            "GitHub token",
            r"\b(gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{22,})",
        ),
        ("GitLab token", r"\bglpat-[A-Za-z0-9_-]{20,}"),
        ("Slack token", r"\bxox[abprs]-[A-Za-z0-9-]{10,}"),
        ("API key", r"\bsk-(ant-)?[A-Za-z0-9_-]{20,}"),
        ("Google API key", r"\bAIza[0-9A-Za-z_-]{35}"),
        ("private key", r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
        (
            "JWT",
            r"\beyJ[A-Za-z0-9_-]+\.eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]{16,}(?:$|[^A-Za-z0-9_-])",
        ),
        (
            CREDENTIAL_ASSIGNMENT,
            r#"(?i)\b(password|passwd|secret|token|api[_-]?key)\s*[:=]\s*["']?[^\s"'`]{8,}"#,
        ),
    ]
    .into_iter()
    .map(|(kind, pattern)| (kind, Regex::new(pattern).unwrap()))
    .collect()
});

static CREDENTIAL_CONTEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)(?:\b|_)(?:(?P<secret_access_key>secret[ _-]*access[ _-]*key)|edit[ _-]*key|",
        r"(?:api|access|auth|private)[ _-]*(?:key|token)|",
        r#"client[ _-]*secret|password|passwd|token|secret)\b\*{0,2}["'`]?"#,
        r#"(?:[ \t]*[:=][ \t]*\*{0,2}[ \t]*["'`]?|[ \t]+is[ \t]+["'`]?|[ \t]+["'`])"#,
        r#"(?P<value>[^\s"'`]+)"#,
    ))
    .unwrap()
});

// Returns only the kind, so the secret itself never reaches a log or a reply.
pub fn find(text: &str) -> Option<&'static str> {
    PATTERNS
        .iter()
        .find(|(_, re)| re.is_match(text))
        .map(|(kind, _)| *kind)
        .or_else(|| {
            CREDENTIAL_CONTEXT
                .captures_iter(text)
                .any(|capture| {
                    is_opaque_value(
                        &capture["value"],
                        capture.name("secret_access_key").is_some(),
                    )
                })
                .then_some(CREDENTIAL_ASSIGNMENT)
        })
}

fn is_opaque_value(value: &str, secret_access_key_label: bool) -> bool {
    let value = value.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '*']);
    if value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return value
            .split(['-', '_'])
            .any(|segment| segment.len() >= 10 && mixes_letters_and_digits(segment));
    }

    if value.contains('/') {
        return is_base64_shaped(value, secret_access_key_label);
    }
    if is_reference_value(value) {
        return false;
    }
    value
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|run| run.len() >= 10 && mixes_letters_and_digits(run))
}

fn is_reference_value(value: &str) -> bool {
    value.starts_with(['~', '.', '$', '<', '{']) || value.contains('@') || has_file_extension(value)
}

fn has_file_extension(value: &str) -> bool {
    value.rsplit_once('.').is_some_and(|(_, extension)| {
        (1..=5).contains(&extension.len()) && extension.bytes().all(|b| b.is_ascii_alphabetic())
    })
}

fn is_base64_shaped(value: &str, secret_access_key_label: bool) -> bool {
    let body = value.trim_end_matches('=');
    let padding = value.len() - body.len();
    // A slash alone can be a path separator, including in extensionless relative paths.
    value.len() >= 12
        && value.len().is_multiple_of(4)
        && padding <= 2
        && !body.starts_with('/')
        && (padding > 0
            || body.contains('+')
            || (secret_access_key_label
                && body.len() == 40
                && body.bytes().any(|b| b.is_ascii_uppercase())
                && body.bytes().any(|b| b.is_ascii_lowercase())))
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
        && mixes_letters_and_digits(body)
}

fn mixes_letters_and_digits(value: &str) -> bool {
    value.bytes().any(|b| b.is_ascii_alphabetic()) && value.bytes().any(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::find;

    #[test]
    fn flags_secrets() {
        assert_eq!(
            find("key AKIAIOSFODNN7EXAMPLE here"),
            Some("AWS access key")
        );
        assert_eq!(find("-----BEGIN RSA PRIVATE KEY-----"), Some("private key"));
        assert_eq!(
            find("password: hunter22hunter"),
            Some("credential assignment")
        );
    }

    #[test]
    fn ignores_prose_about_secrets() {
        assert_eq!(find("use the git credential as PRIVATE-TOKEN"), None);
        assert_eq!(find("never print a token, pipe it"), None);
    }
}
