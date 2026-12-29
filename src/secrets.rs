//! Find credentials in text before it is saved or synced.
//!
//! This is a safety net, not a guarantee: it knows common token formats and
//! values assigned to names such as `password` or `api_key`. A match never
//! leaves this module, only its kind and place.

use regex::Regex;
use std::{ops::Range, sync::LazyLock};

pub const MASK: &str = "[secret removed]";
const MIN_ASSIGNED: usize = 8;

pub struct Secret {
    pub kind: &'static str,
    pub range: Range<usize>,
}

struct Rule {
    kind: &'static str,
    /// The first group holds the secret.
    pattern: Regex,
    accept: fn(&str) -> bool,
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let rule = |kind, pattern: &str, accept| Rule {
        kind,
        pattern: Regex::new(pattern).expect("valid secret pattern"),
        accept,
    };
    let any = |_: &str| true;
    vec![
        rule(
            "private key",
            r"(-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----(?:[A-Za-z0-9+/=\s\\:,.()-]{40,}?-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----|(?:\s+[A-Za-z0-9+/=]{40,})+))",
            any,
        ),
        rule("AWS access key", r"\b((?:AKIA|ASIA)[0-9A-Z]{16})\b", real),
        rule(
            "GitHub token",
            r"\b(gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{50,})",
            real,
        ),
        rule("GitLab token", r"\b(glpat-[A-Za-z0-9_.-]{20,})", real),
        rule(
            "API key",
            r"\b((?:sk|rk)[-_][A-Za-z0-9_-]{20,}|whsec_[A-Za-z0-9+/=]{20,}|npm_[A-Za-z0-9]{36,}|hf_[A-Za-z0-9]{30,}|pypi-[A-Za-z0-9_-]{50,})",
            |v| real(v) && has_digit(v),
        ),
        rule(
            "Slack token",
            r"\b(xox[abeoprs]-[A-Za-z0-9-]{10,}|xapp-[A-Za-z0-9-]{10,})",
            |v| real(v) && has_digit(v),
        ),
        rule(
            "Slack webhook",
            r"hooks\.slack\.com/services/([A-Za-z0-9/]{20,})",
            real,
        ),
        rule(
            "Google key",
            r"\b(AIza[A-Za-z0-9_-]{35}|GOCSPX-[A-Za-z0-9_-]{20,})",
            real,
        ),
        rule(
            "JSON web token",
            r"\b(eyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,})",
            any,
        ),
        rule(
            "password in a URL",
            r"\b[A-Za-z][A-Za-z0-9+.-]*://[^\s/:@]*:([^\s/@]{3,})@",
            |v| {
                let stand_in = ["password", "pass", "passwd", "pwd", "secret", "token"];
                real(v) && !is_reference(v) && !stand_in.contains(&v.to_lowercase().as_str())
            },
        ),
        rule(
            "authorization header",
            r"(?i)\b(?:bearer|basic)\s+([A-Za-z0-9_.~+/=-]{16,})",
            |v| real(v) && has_digit(v),
        ),
        rule(
            "password or token",
            r#"(?i)(?:api[_ -]?key|access[_ -]?key(?:[_ -]?id)?|account[_ -]?key|private[_ -]?key|encryption[_ -]?key|signing[_ -]?key|secret(?:[_ -]?access)?(?:[_ -]?key)?|token|password|passwd|passphrase|pwd|parola(?:s[ıi])?|[şs]ifre(?:s[ıi])?)["'`*]*[ \t]*(?:=>|[:=])[ \t"'`*]*([^\s"'`,;]+)"#,
            assigned,
        ),
        rule(
            "password or token",
            r#"(?i)--[a-z-]*(?:key|token|secret|password|passphrase)[ \t]+["']?([^\s"'`,;]+)"#,
            assigned,
        ),
    ]
});

fn has_digit(value: &str) -> bool {
    value.bytes().any(|b| b.is_ascii_digit())
}

/// Documentation stand-ins are not secrets.
fn real(value: &str) -> bool {
    let lower = value.to_lowercase();
    !["example", "placeholder", "xxxx", "your", "changeme", "***"]
        .iter()
        .any(|word| lower.contains(word))
}

/// `$TOKEN`, `<token>`, `{{ token }}` and calls name a secret without holding it.
fn is_reference(value: &str) -> bool {
    value.starts_with(['$', '<', '{', '%', '&', '[']) || value.contains(['(', '<'])
}

/// Whether the text after a name such as `password` reads as a value, not prose or code.
fn assigned(value: &str) -> bool {
    let environment_name = value.contains('_') && !value.chars().any(char::is_lowercase);
    let path = value.starts_with(['/', '~', '.']) || value.contains("://");
    // config.db2.password, token-cache2.json
    let dotted = value.contains('.')
        && value.split(['.', '/']).all(|part| {
            part.len() <= 20
                && part.starts_with(|c: char| c.is_ascii_alphabetic())
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        });
    value.chars().count() >= MIN_ASSIGNED
        && has_digit(value)
        && value.chars().any(char::is_alphabetic)
        && real(value)
        && !is_reference(value)
        && !(environment_name || path || dotted)
}

/// Every likely secret, in order and without overlaps.
pub fn find(text: &str) -> Vec<Secret> {
    let mut found: Vec<Secret> = Vec::new();
    for rule in RULES.iter() {
        for captures in rule.pattern.captures_iter(text) {
            let Some(group) = captures.get(1) else {
                continue;
            };
            let value = group.as_str().trim_end_matches(['.', ')', ']', '*', ':']);
            let range = group.start()..group.start() + value.len();
            let known = |s: &Secret| s.range.start < range.end && range.start < s.range.end;
            if (rule.accept)(value) && !found.iter().any(known) {
                found.push(Secret {
                    kind: rule.kind,
                    range,
                });
            }
        }
    }
    found.sort_by_key(|secret| secret.range.start);
    found
}

/// Replace likely secrets in place and return how many there were.
pub fn mask(text: &mut String) -> usize {
    let found = find(text);
    for secret in found.iter().rev() {
        text.replace_range(secret.range.clone(), MASK);
    }
    found.len()
}

/// The kind and 1-based line of each likely secret.
pub fn lines(text: &str) -> Vec<(usize, &'static str)> {
    find(text)
        .iter()
        .map(|secret| {
            let before = &text.as_bytes()[..secret.range.start];
            let line = before.iter().filter(|b| **b == b'\n').count() + 1;
            (line, secret.kind)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Assembled at run time, so scanners do not report this file.
    fn random(length: usize) -> String {
        "a1B2c3D4e5F6g7H8".chars().cycle().take(length).collect()
    }

    #[test]
    fn masks_known_formats_and_assigned_values() {
        let key = format!(
            "-----BEGIN {0}-----\n{1}\n{1}\n-----END {0}-----",
            "RSA PRIVATE KEY",
            random(64)
        );
        for (before, secret, after) in [
            ("Key: ", format!("{}_{}", "ghp", random(36)), " worked."),
            ("", format!("{}-{}", "sk-ant", random(40)), ""),
            ("id ", format!("{}{}", "AKIA", "A1B2C3D4E5F6G7H8"), "."),
            ("Kept.\n\n", key, "\n\nAlso kept."),
            ("postgres://app:", "s3cretpw".into(), "@db/app"),
            ("curl -H 'Authorization: Bearer ", random(24), "' x"),
            ("DB_PASSWORD=", "hunter2-hunter2".into(), " make test"),
            ("\"clientSecret\": \"", "abcd1234efgh".into(), "\","),
            ("login --password ", "hunter2-hunter2".into(), " --yes"),
            ("**Şifre:** `", "deniz-1923!".into(), "`"),
        ] {
            let mut text = format!("{before}{secret}{after}");
            assert_eq!(mask(&mut text), 1, "{before}");
            assert_eq!(text, format!("{before}{MASK}{after}"));
            assert_eq!(mask(&mut text), 0, "masking twice changed {text}");
        }
    }

    #[test]
    fn leaves_ordinary_project_notes_alone() {
        for text in [
            "Rotate the token every 30 days; password: stored in 1Password.",
            "API_KEY=$OPENAI_API_KEY and `secret: <your-secret-1>`",
            "token = read_token2(config)",
            "password: config.db2.password",
            "Token: tokens/cache-2026.json, max_tokens: 100000",
            "secret_name: OPENAI_API_KEY_2",
            "private_key = ~/.ssh/id_ed25519",
            "Start with -----BEGIN PRIVATE KEY----- on its own line.",
            "The token a1b2c3d4e5 expired; --token-file keys2.txt",
            "postgres://user:password@localhost and AKIAIOSFODNN7EXAMPLE",
            "commit 3f2a9c81d4 on task-sk-refactor-the-long-module-name",
            "Basic authentication, bearer tokens and secret handling in v2.0.1",
        ] {
            let found: Vec<_> = find(text).iter().map(|s| &text[s.range.clone()]).collect();
            assert!(found.is_empty(), "{found:?} in {text}");
        }
    }
}
