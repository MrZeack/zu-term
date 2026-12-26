//! Hides secrets in a command line before it is stored: sensitive variable
//! assignments, flag values, auth headers, URL credentials, known token
//! formats and long random-looking words. Values are replaced, never hashed.

pub const MASK: &str = "«censurado»";

use std::sync::LazyLock;

use regex::{Captures, Regex};

/// Words that make an assigned name secret (`PWD`/`OLDPWD` excluded).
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
/// Dash-separated parts of a flag name that make its value secret.
const SECRET_FLAG_PARTS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "pass",
    "passin",
    "passout",
    "pwd",
    "secret",
    "token",
    "key",
    "apikey",
    "credential",
    "credentials",
    "auth",
];
/// A flag ending in one of these names where the secret is, not the secret.
const SECRET_FLAG_REFERENCES: &[&str] = &["file", "stdin", "path", "env", "fd", "helper"];
const MIN_RANDOM_WORD: usize = 32;
const MIN_ENTROPY_BITS: f64 = 3.5;

/// A value inside single quotes, also with the `'\''` that `shell_join` writes
/// for an embedded quote.
const SQ: &str = r"[^']*(?:'\\''[^']*)*";
/// A value inside double quotes, with backslash escapes.
const DQ: &str = r#"(?:[^"\\]|\\.)*"#;
/// An unquoted value: it ends at whitespace, a quote or a shell separator.
const BARE: &str = r#"[^\s;&|'"]+"#;
/// What may stand just before a word.
const WORD_START: &str = r"(?:^|[\s;&|(])";

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("valid redaction pattern")
}

/// A word `<lhs><value>` in its three forms: unquoted (the value may be
/// quoted, or bare without a leading `bare_lead`), and the whole word in
/// single or in double quotes, as `shell_join` and users write it.
fn word_patterns(lhs: &str, sep_bare: &str, bare_lead: &str) -> [Regex; 3] {
    [
        re(&format!(
            r#"(?P<keep>{WORD_START}{lhs}{sep_bare})(?P<value>'{SQ}'|"{DQ}"|[^\s;&|'"{bare_lead}](?:{BARE})?)"#
        )),
        re(&format!(r"(?P<keep>{WORD_START}'{lhs}=)(?P<value>{SQ})(?P<tail>')")),
        re(&format!(r#"(?P<keep>{WORD_START}"{lhs}=)(?P<value>{DQ})(?P<tail>")"#)),
    ]
}

static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
    // An unterminated block (a command cut at the scan limit) is hidden to the end.
    re(
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY[A-Z ]*-----(?:.*?-----END [A-Z ]*PRIVATE KEY[A-Z ]*-----|.*)",
    )
});
static URL_PASSWORD: LazyLock<Regex> = LazyLock::new(|| {
    re(r#"(?P<keep>[a-zA-Z][a-zA-Z0-9+.-]*://[^/\s:@'"]+:)(?P<value>[^/\s@'"]+)(?P<tail>@)"#)
});
static URL_TOKEN_USER: LazyLock<Regex> =
    LazyLock::new(|| re(r#"([a-zA-Z][a-zA-Z0-9+.-]*://)([^/\s:@'"]{16,})@"#));
static QUERY_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r##"(?i)(?P<keep>[?&](?:access_token|refresh_token|id_token|token|api_key|apikey|key|secret|client_secret|sig|signature|password|auth)=)(?P<value>[^&\s'"#]+)"##,
    )
});
static AUTH_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?i)(?P<keep>(?:proxy-)?authorization\s*:\s*(?:bearer\s+|basic\s+|token\s+)?)(?P<value>[^'"\s]+)"#,
    )
});
static KEY_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?i)(?P<keep>(?:x-[a-z0-9-]*(?:key|token|secret|auth)[a-z0-9-]*|api-key|cookie)\s*:\s*)(?P<value>[^'"\s]+)"#,
    )
});
/// `"password": "…"` in a JSON body, also with the quotes escaped.
static JSON_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"(?i)(?P<keep>\\?"[a-z0-9_-]*(?:password|passwd|passphrase|secret|token|api_?key|credential)[a-z0-9_-]*\\?"\s*:\s*\\?")(?P<value>[^"\\]+)"#,
    )
});
static USER_PASSWORD: LazyLock<[Regex; 3]> = LazyLock::new(|| {
    let user = r"(?:\s-u\s*|\s--user[\s=]+)";
    [
        re(&format!(r"(?P<keep>{user}'[^\s:']+:)(?P<value>{SQ})(?P<tail>')")),
        re(&format!(r#"(?P<keep>{user}"[^\s:"]+:)(?P<value>{DQ})(?P<tail>")"#)),
        re(&format!(r#"(?P<keep>{user}[^\s:'"]+:)(?P<value>{BARE})"#)),
    ]
});
static ASSIGNMENT: LazyLock<[Regex; 3]> =
    LazyLock::new(|| word_patterns("(?P<name>[A-Za-z_][A-Za-z0-9_]*)", "=", ""));
static SECRET_FLAG: LazyLock<[Regex; 3]> =
    LazyLock::new(|| word_patterns(r"(?P<name>--?[A-Za-z0-9][A-Za-z0-9_-]*)", r"(?:=|\s+)", "-"));
/// Tools whose short flag takes a password: `(program, flag pattern)`. A
/// mysql `-p` takes it only when attached (`-p db` asks for it).
static PASSWORD_SHORT_FLAGS: LazyLock<Vec<(Regex, Regex)>> = LazyLock::new(|| {
    let flag = |pattern: &str| {
        re(&format!(r#"(?P<keep>\s['"]?{pattern})(?P<value>'{SQ}'|"{DQ}"|{BARE})"#))
    };
    vec![
        (re(r"\b(?:mysql|mariadb|mysqldump|mysqladmin)\b"), flag("-p")),
        (re(r"\bsshpass\b"), flag(r"-p\s*")),
        (re(r"\bredis-cli\b"), flag(r"-a\s*")),
    ]
});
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

/// Replaces the `value` group of every match that `secret` accepts with the
/// mask, keeping the `keep` and `tail` groups.
fn mask_where(
    text: String,
    pattern: &Regex,
    count: &mut usize,
    secret: fn(&Captures) -> bool,
) -> String {
    pattern
        .replace_all(&text, |caps: &Captures| {
            if is_masked(&caps["value"]) || !secret(caps) {
                return caps[0].to_string();
            }
            *count += 1;
            let tail = caps.name("tail").map_or("", |m| m.as_str());
            format!("{}{MASK}{tail}", &caps["keep"])
        })
        .into_owned()
}

fn mask_value(text: String, pattern: &Regex, count: &mut usize) -> String {
    mask_where(text, pattern, count, |_| true)
}

fn sensitive_name(caps: &Captures) -> bool {
    let upper = caps["name"].to_ascii_uppercase();
    if upper == "PWD" || upper == "OLDPWD" {
        return false;
    }
    upper.ends_with("PWD") || SENSITIVE_NAMES.iter().any(|word| upper.contains(word))
}

fn secret_flag(caps: &Captures) -> bool {
    let name = caps["name"].trim_start_matches('-').to_ascii_lowercase();
    let parts: Vec<&str> = name.split(['-', '_']).collect();
    let refers = parts.last().is_some_and(|last| SECRET_FLAG_REFERENCES.contains(last));
    !refers && parts.iter().any(|part| SECRET_FLAG_PARTS.contains(part))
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
    for pattern in [&*QUERY_SECRET, &*AUTH_HEADER, &*KEY_HEADER, &*JSON_SECRET] {
        text = mask_value(text, pattern, &mut count);
    }
    // Quoted forms first: the unquoted form would stop at a space inside them.
    for pattern in USER_PASSWORD.iter() {
        text = mask_value(text, pattern, &mut count);
    }
    for pattern in ASSIGNMENT.iter().rev() {
        text = mask_where(text, pattern, &mut count, sensitive_name);
    }
    for pattern in SECRET_FLAG.iter().rev() {
        text = mask_where(text, pattern, &mut count, secret_flag);
    }
    for (program, pattern) in PASSWORD_SHORT_FLAGS.iter() {
        if program.is_match(&text) {
            text = mask_value(text, pattern, &mut count);
        }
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
        ("MYSQL_PWD=hunter2 mysql -u root", "MYSQL_PWD=«censurado» mysql -u root"),
        ("sshpass -p hunter2 ssh h", "sshpass -p «censurado» ssh h"),
        ("redis-cli -a hunter2 ping", "redis-cli -a «censurado» ping"),
        (
            "openssl pkcs12 -passin pass:hunter2 -in a.p12",
            "openssl pkcs12 -passin «censurado» -in a.p12",
        ),
        ("gpg --passphrase hunter2 -d f", "gpg --passphrase «censurado» -d f"),
        ("app --db-password=hunter2", "app --db-password=«censurado»"),
        (
            "curl -d '{\"password\":\"hunter2\"}' https://x.dev",
            "curl -d '{\"password\":\"«censurado»\"}' https://x.dev",
        ),
        (
            "curl -d \"{\\\"api_key\\\": \\\"k1\\\"}\" https://x.dev",
            "curl -d \"{\\\"api_key\\\": \\\"«censurado»\\\"}\" https://x.dev",
        ),
        (
            "printf '-----BEGIN PGP PRIVATE KEY BLOCK-----\nlQOYBF/a/b/c\n-----END PGP PRIVATE KEY BLOCK-----'",
            "printf '«censurado:private-key»'",
        ),
        ("cat <<< '-----BEGIN RSA PRIVATE KEY-----\nMIIE/a/b", "cat <<< '«censurado:private-key»"),
        (
            "docker run -e 'POSTGRES_PASSWORD=S3cr3t!' img",
            "docker run -e 'POSTGRES_PASSWORD=«censurado»' img",
        ),
        ("env \"API_TOKEN=a b\" node", "env \"API_TOKEN=«censurado»\" node"),
        ("env 'PGPASSWORD=a b'\\''c' psql", "env 'PGPASSWORD=«censurado»' psql"),
        ("app '--password=a b!' run", "app '--password=«censurado»' run"),
        ("mysql -u root -p'S3cr3t!'", "mysql -u root -p«censurado»"),
        ("mysql -u root '-pS3cr3t!'", "mysql -u root '-p«censurado»'"),
        ("curl -u 'ana:p@ss w0rd' https://x.dev", "curl -u 'ana:«censurado»' https://x.dev"),
        ("tool --token abc;rm -rf x", "tool --token «censurado»;rm -rf x"),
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
        "gpg --passphrase-file /tmp/p -d f",
        "git commit --author 'Ana <ana@example.com>' -m x",
        "rsync --bypass-x a b",
        "mysql -u root -p db",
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
