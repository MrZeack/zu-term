//! Hides secrets in a command line before it is stored: sensitive variable
//! assignments, flag values, auth headers, URL credentials, known token
//! formats and long random-looking words. Values are replaced, never hashed.

pub const MASK: &str = "«censurado»";

use std::sync::LazyLock;

use regex::{Captures, Regex};

/// Names whose assigned value is treated as a secret (`PWD`/`OLDPWD` excluded).
const SENSITIVE_NAMES: &[&str] = &[
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "PASS",
    "KEY",
    "CREDENTIAL",
    "AUTH",
    "PRIVATE",
    "SESSION",
    "COOKIE",
];
const MIN_RANDOM_WORD: usize = 32;
const MIN_ENTROPY_BITS: f64 = 3.5;

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid redaction pattern")
}

static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----")
});
static URL_PASSWORD: LazyLock<Regex> =
    LazyLock::new(|| re(r#"([a-zA-Z][a-zA-Z0-9+.-]*://[^/\s:@'"]+:)([^/\s@'"]+)(@)"#));
static URL_TOKEN_USER: LazyLock<Regex> =
    LazyLock::new(|| re(r#"([a-zA-Z][a-zA-Z0-9+.-]*://)([^/\s:@'"]{16,})@"#));
static QUERY_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r##"(?i)([?&](?:access_token|refresh_token|id_token|token|api_key|apikey|key|secret|client_secret|sig|signature|password|auth)=)([^&\s'"#]+)"##,
    )
});
static AUTH_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    re(r#"(?i)((?:proxy-)?authorization\s*:\s*(?:bearer\s+|basic\s+|token\s+)?)([^'"\s]+)"#)
});
static KEY_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?i)((?:x-[a-z0-9-]*(?:key|token|secret|auth)[a-z0-9-]*|api-key|cookie)\s*:\s*)([^'"\s]+)"#,
    )
});
static USER_PASSWORD: LazyLock<Regex> =
    LazyLock::new(|| re(r#"((?:\s-u\s*|\s--user[\s=]+)['"]?[^\s:'"]+:)([^\s'"]+)"#));
static ASSIGNMENT: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(^|[\s;&|(])([A-Za-z_][A-Za-z0-9_]*=)('[^']*'|"[^"]*"|[^\s;&|'"]+)"#));
static SECRET_FLAG: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(--(?:client-secret|secret-key|access-key|auth-token|api-key|apikey|password|passwd|pass|token|secret|key)(?:=|\s+))('[^']*'|"[^"]*"|[^\s'"]+)"#,
    )
});
static MYSQL: LazyLock<Regex> = LazyLock::new(|| re(r"\b(?:mysql|mariadb|mysqldump|mysqladmin)\b"));
static MYSQL_PASSWORD: LazyLock<Regex> = LazyLock::new(|| re(r#"(\s-p)([^\s'"]+)"#));
static KNOWN_TOKENS: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    vec![
        ("github", re(r"\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{22,})")),
        ("anthropic", re(r"\bsk-ant-[A-Za-z0-9_-]{16,}")),
        ("openai", re(r"\bsk-(?:proj-)?[A-Za-z0-9_-]{16,}")),
        ("aws", re(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b")),
        ("slack", re(r"\bxox[abprs]-[A-Za-z0-9-]{10,}")),
        ("google", re(r"\bAIza[0-9A-Za-z_-]{30,}")),
        ("stripe", re(r"\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}")),
        ("jwt", re(r"\beyJ[A-Za-z0-9_-]{5,}\.eyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}")),
    ]
});
static RANDOM_WORD: LazyLock<Regex> = LazyLock::new(|| re(r"[A-Za-z0-9+/_=-]{32,}"));

fn is_masked(value: &str) -> bool {
    value.contains('«')
}

/// Replaces group 2 of every match with the mask, keeping groups 1 and 3.
fn mask_value(text: String, pattern: &Regex, count: &mut usize) -> String {
    pattern
        .replace_all(&text, |caps: &Captures| {
            if is_masked(&caps[2]) {
                return caps[0].to_string();
            }
            *count += 1;
            let tail = caps.get(3).map_or("", |m| m.as_str());
            format!("{}{MASK}{tail}", &caps[1])
        })
        .into_owned()
}

fn sensitive_name(name: &str) -> bool {
    let upper = name.trim_end_matches('=').to_ascii_uppercase();
    upper != "PWD" && upper != "OLDPWD" && SENSITIVE_NAMES.iter().any(|word| upper.contains(word))
}

fn looks_random(word: &str) -> bool {
    if word.len() < MIN_RANDOM_WORD || word.matches('/').count() > 1 {
        return false;
    }
    let lower = word.bytes().any(|b| b.is_ascii_lowercase());
    let upper = word.bytes().any(|b| b.is_ascii_uppercase());
    let digit = word.bytes().any(|b| b.is_ascii_digit());
    if !(lower && upper && digit) {
        return false; // hex hashes, UUIDs, plain words and paths
    }
    let mut counts = [0usize; 256];
    for byte in word.bytes() {
        counts[byte as usize] += 1;
    }
    let len = word.len() as f64;
    let entropy: f64 = counts
        .iter()
        .filter(|&&n| n > 0)
        .map(|&n| {
            let p = n as f64 / len;
            -p * p.log2()
        })
        .sum();
    entropy >= MIN_ENTROPY_BITS
}

/// Returns the command with secrets masked and how many values were hidden.
pub fn redact(command: &str) -> (String, usize) {
    let mut count = 0;
    let mut text = PRIVATE_KEY
        .replace_all(command, |_: &Captures| {
            count += 1;
            "«censurado:private-key»"
        })
        .into_owned();
    text = mask_value(text, &URL_PASSWORD, &mut count);
    text = URL_TOKEN_USER
        .replace_all(&text, |caps: &Captures| {
            count += 1;
            format!("{}{MASK}@", &caps[1])
        })
        .into_owned();
    for pattern in [&*QUERY_SECRET, &*AUTH_HEADER, &*KEY_HEADER, &*USER_PASSWORD] {
        text = mask_value(text, pattern, &mut count);
    }
    text = ASSIGNMENT
        .replace_all(&text, |caps: &Captures| {
            if !sensitive_name(&caps[2]) || is_masked(&caps[3]) {
                return caps[0].to_string();
            }
            count += 1;
            format!("{}{}{MASK}", &caps[1], &caps[2])
        })
        .into_owned();
    text = mask_value(text, &SECRET_FLAG, &mut count);
    if MYSQL.is_match(&text) {
        text = mask_value(text, &MYSQL_PASSWORD, &mut count);
    }
    for (label, pattern) in KNOWN_TOKENS.iter() {
        text = pattern
            .replace_all(&text, |_: &Captures| {
                count += 1;
                format!("«censurado:{label}»")
            })
            .into_owned();
    }
    text = RANDOM_WORD
        .replace_all(&text, |caps: &Captures| {
            if !looks_random(&caps[0]) {
                return caps[0].to_string();
            }
            count += 1;
            "«censurado:entropía»".to_string()
        })
        .into_owned();
    (text, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fake values only: never real credentials in fixtures.
    const CASES: &[(&str, &str)] = &[
        ("PGPASSWORD=hunter2 psql -h db", "PGPASSWORD=«censurado» psql -h db"),
        ("export GITHUB_TOKEN='abc def'", "export GITHUB_TOKEN=«censurado»"),
        (
            "API_KEY=\"x y\" AWS_SECRET_ACCESS_KEY=zz node a.js",
            "API_KEY=«censurado» AWS_SECRET_ACCESS_KEY=«censurado» node a.js",
        ),
        ("mysql -u root --password=s3cr3t db", "mysql -u root --password=«censurado» db"),
        ("tool --token abc123 --verbose", "tool --token «censurado» --verbose"),
        (
            "cli --api-key=k1 --client-secret k2",
            "cli --api-key=«censurado» --client-secret «censurado»",
        ),
        ("mysql -uroot -pS3cret db", "mysql -uroot -p«censurado» db"),
        (
            "curl -H 'Authorization: Bearer abc.def' https://x.dev",
            "curl -H 'Authorization: Bearer «censurado»' https://x.dev",
        ),
        (
            "curl -H \"X-Api-Key: k123\" https://x.dev",
            "curl -H \"X-Api-Key: «censurado»\" https://x.dev",
        ),
        ("curl -u ana:clave https://x.dev", "curl -u ana:«censurado» https://x.dev"),
        ("psql postgres://app:clave@db:5432/x", "psql postgres://app:«censurado»@db:5432/x"),
        (
            "curl 'https://x.dev/a?token=t1&page=2&access_token=t2'",
            "curl 'https://x.dev/a?token=«censurado»&page=2&access_token=«censurado»'",
        ),
        (
            "git push https://ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa@github.com/a/b",
            "git push https://«censurado»@github.com/a/b",
        ),
        ("echo ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "echo «censurado:github»"),
        (
            "echo github_pat_11AAAAAAA0aaaaaaaaaaaa_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "echo «censurado:github»",
        ),
        ("x sk-ant-api03-aaaaaaaaaaaaaaaaaaaa", "x «censurado:anthropic»"),
        ("x sk-proj-aaaaaaaaaaaaaaaaaaaa", "x «censurado:openai»"),
        ("x AKIAABCDEFGHIJKLMNOP", "x «censurado:aws»"),
        ("x xoxb-1234-5678-abcdef", "x «censurado:slack»"),
        ("x AIzaSyA-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "x «censurado:google»"),
        ("x sk_live_aaaaaaaaaaaaaaaa", "x «censurado:stripe»"),
        ("x eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl", "x «censurado:jwt»"),
        (
            "printf '-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----'",
            "printf '«censurado:private-key»'",
        ),
        ("deploy --key Zx9Qw3Er7Ty1Ui5Op2As8Df4Gh6Jk0LzXcVb", "deploy --key «censurado»"),
        ("echo Zx9Qw3Er7Ty1Ui5Op2As8Df4Gh6Jk0LzXcVb", "echo «censurado:entropía»"),
    ];

    const UNCHANGED: &[&str] = &[
        "git log --oneline -5",
        "git show 85b506c6d1a2b3c4d5e6f708192a3b4c5d6e7f80",
        "sha256sum -c a8f5cf80fc4c37e1f359c4401aa0a0a6ba8f178c89a6d8af5b00afa3abe69b75",
        "cd /Users/ana/personal/zu-term/apps/desktop/src-tauri/src/command_log",
        "PWD=/tmp OLDPWD=/var ls",
        "docker login --password-stdin -u ana registry.dev",
        "grep -rn password src/",
        "npm run test -- --grep 'token refresh'",
        "cargo test --quiet command_log::redact",
        "ls node_modules/@tauri-apps/plugin-clipboard-manager",
        "curl https://example.com/docs?page=2",
    ];

    #[test]
    fn masks_every_known_secret_shape() {
        for (input, expected) in CASES {
            let (output, count) = redact(input);
            assert_eq!(&output, expected, "input: {input}");
            assert!(count > 0, "no count for: {input}");
        }
    }

    #[test]
    fn counts_each_masked_value() {
        assert_eq!(redact("A_TOKEN=1 B_SECRET=2 cmd --password 3").1, 3);
    }

    #[test]
    fn leaves_ordinary_commands_untouched() {
        for input in UNCHANGED {
            assert_eq!(redact(input), ((*input).to_string(), 0), "input: {input}");
        }
    }
}
