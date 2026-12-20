//! Local protection against likely credentials and secrets in text, filenames, paths and OCR.
//!
//! This scanner runs strictly locally before search matching, truncation or formatting. It never
//! stores or returns the raw secret value in findings or diagnostics, and never alters the
//! original clip in history.
//!
//! Honest limit: pattern-based detection is imperfect. Screenshots may show secrets visually even
//! when OCR misses them, and unfamiliar secret formats may not be caught.

/// Category of likely credential found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretKind {
    PrivateKey,
    ApiToken,
    Jwt,
    AuthHeader,
    PasswordAssignment,
    ConnectionString,
    SensitiveFile,
}

impl SecretKind {
    /// Human-readable reason shown to the owner or in redacted MCP placeholders (never raw data).
    pub fn reason(self) -> &'static str {
        match self {
            SecretKind::PrivateKey => "contains a private key block",
            SecretKind::ApiToken => "looks like an API token or access key",
            SecretKind::Jwt => "looks like a JSON Web Token (JWT)",
            SecretKind::AuthHeader => "looks like an Authorization / Bearer credential header",
            SecretKind::PasswordAssignment => "looks like a password, token or secret assignment",
            SecretKind::ConnectionString => "looks like a connection string with embedded credentials",
            SecretKind::SensitiveFile => "references a sensitive credential or key file",
        }
    }
}

/// A sanitized finding (never contains the secret text itself).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretFinding {
    pub kind: SecretKind,
    pub reason: &'static str,
}

impl SecretFinding {
    fn new(kind: SecretKind) -> Self {
        SecretFinding { kind, reason: kind.reason() }
    }
}

/// Scans text or OCR output for likely credentials. Returns the first finding, if any.
pub fn scan_text(text: &str) -> Option<SecretFinding> {
    if text.is_empty() {
        return None;
    }
    if has_private_key(text) {
        return Some(SecretFinding::new(SecretKind::PrivateKey));
    }
    if has_jwt(text) {
        return Some(SecretFinding::new(SecretKind::Jwt));
    }
    if has_api_token(text) {
        return Some(SecretFinding::new(SecretKind::ApiToken));
    }
    if has_auth_header(text) {
        return Some(SecretFinding::new(SecretKind::AuthHeader));
    }
    if has_connection_string_secret(text) {
        return Some(SecretFinding::new(SecretKind::ConnectionString));
    }
    if has_password_assignment(text) {
        return Some(SecretFinding::new(SecretKind::PasswordAssignment));
    }
    None
}

/// Scans a single file path or file name for sensitive key/credential files or embedded tokens.
pub fn scan_path(path: &str) -> Option<SecretFinding> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_sensitive_filename(trimmed) {
        return Some(SecretFinding::new(SecretKind::SensitiveFile));
    }
    scan_text(trimmed)
}

/// Scans a list of file paths/names. Returns the first finding, if any.
pub fn scan_paths(paths: &[String]) -> Option<SecretFinding> {
    paths.iter().find_map(|p| scan_path(p))
}

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_b64url_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn is_header_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'+' | b'/' | b'=' | b'~')
}

fn is_word_boundary_before(bytes: &[u8], idx: usize) -> bool {
    idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric() && bytes[idx - 1] != b'_'
}

fn is_word_boundary_after(bytes: &[u8], idx: usize) -> bool {
    idx >= bytes.len() || !bytes[idx].is_ascii_alphanumeric() && bytes[idx] != b'_'
}

fn has_private_key(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    const MARKERS: [&str; 9] = [
        "-----BEGIN PRIVATE KEY-----",
        "-----BEGIN RSA PRIVATE KEY-----",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "-----BEGIN EC PRIVATE KEY-----",
        "-----BEGIN DSA PRIVATE KEY-----",
        "-----BEGIN ENCRYPTED PRIVATE KEY-----",
        "-----BEGIN PGP PRIVATE KEY BLOCK-----",
        "-----BEGIN PUTTY PRIVATE KEY",
        "PUTTY-USER-KEY-FILE-",
    ];
    MARKERS.iter().any(|m| upper.contains(m))
}

fn has_jwt(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + 30 <= bytes.len() {
        if &bytes[i..i + 3] == b"eyJ" && is_word_boundary_before(bytes, i) {
            let mut p = i + 3;
            while p < bytes.len() && is_b64url_char(bytes[p]) {
                p += 1;
            }
            if p - i >= 10 && p < bytes.len() && bytes[p] == b'.' {
                let s2_start = p + 1;
                let mut q = s2_start;
                while q < bytes.len() && is_b64url_char(bytes[q]) {
                    q += 1;
                }
                if q - s2_start >= 10 && q < bytes.len() && bytes[q] == b'.' {
                    let s3_start = q + 1;
                    let mut r = s3_start;
                    while r < bytes.len() && is_b64url_char(bytes[r]) {
                        r += 1;
                    }
                    if r - s3_start >= 10 && is_word_boundary_after(bytes, r) {
                        return true;
                    }
                }
            }
            i = p.max(i + 1);
            continue;
        }
        i += 1;
    }
    false
}

fn has_api_token(text: &str) -> bool {
    let bytes = text.as_bytes();
    // (prefix, min_suffix_len, strict_aws_upper_alnum)
    const PREFIXES: [(&[u8], usize, bool); 24] = [
        (b"sk-proj-", 20, false),
        (b"sk-svcacct-", 20, false),
        (b"sk-admin-", 20, false),
        (b"sk-ant-", 16, false),
        (b"sk_live_", 16, false),
        (b"rk_live_", 16, false),
        (b"whsec_", 16, false),
        (b"github_pat_", 20, false),
        (b"ghp_", 20, false),
        (b"gho_", 20, false),
        (b"ghu_", 20, false),
        (b"ghs_", 20, false),
        (b"ghr_", 20, false),
        (b"AIza", 32, false),
        (b"xoxb-", 12, false),
        (b"xoxp-", 12, false),
        (b"xoxa-", 12, false),
        (b"xoxr-", 12, false),
        (b"xoxs-", 12, false),
        (b"xapp-", 12, false),
        (b"hf_", 20, false),
        (b"npm_", 20, false),
        (b"pypi-", 20, false),
        (b"sbp_", 20, false),
    ];

    for i in 0..bytes.len() {
        if !is_word_boundary_before(bytes, i) {
            continue;
        }
        // Standard OpenAI legacy sk-<20+>
        if bytes[i..].starts_with(b"sk-") && !bytes[i..].starts_with(b"sk-test-") {
            let mut end = i + 3;
            while end < bytes.len() && is_token_char(bytes[end]) {
                end += 1;
            }
            let suffix = &bytes[i + 3..end];
            if suffix.len() >= 20
                && suffix.iter().any(|b| b.is_ascii_digit())
                && suffix.iter().any(|b| b.is_ascii_alphabetic())
                && !looks_like_placeholder_bytes(suffix)
            {
                return true;
            }
        }
        // AWS access key IDs: AKIA/ASIA/AIDA/AROA + 16 uppercase alnum
        if bytes.len() >= i + 20
            && matches!(&bytes[i..i + 4], b"AKIA" | b"ASIA" | b"AIDA" | b"AROA")
            && bytes[i + 4..i + 20].iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && is_word_boundary_after(bytes, i + 20)
        {
            return true;
        }
        // SendGrid: SG.<16+>.<16+>
        if bytes[i..].starts_with(b"SG.") {
            let mut p = i + 3;
            while p < bytes.len() && is_token_char(bytes[p]) {
                p += 1;
            }
            if p - (i + 3) >= 16 && p < bytes.len() && bytes[p] == b'.' {
                let s2 = p + 1;
                let mut q = s2;
                while q < bytes.len() && is_token_char(bytes[q]) {
                    q += 1;
                }
                if q - s2 >= 16 && is_word_boundary_after(bytes, q) {
                    return true;
                }
            }
        }
        for &(prefix, min_len, _) in &PREFIXES {
            if bytes[i..].starts_with(prefix) {
                let start = i + prefix.len();
                let mut end = start;
                while end < bytes.len() && is_token_char(bytes[end]) {
                    end += 1;
                }
                let suffix = &bytes[start..end];
                if suffix.len() >= min_len && !looks_like_placeholder_bytes(suffix) {
                    return true;
                }
            }
        }
    }
    false
}

fn has_auth_header(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let orig = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        // Bearer <token>
        if bytes[i..].starts_with(b"bearer ") && is_word_boundary_before(bytes, i) {
            let mut p = i + 7;
            while p < bytes.len() && bytes[p] == b' ' {
                p += 1;
            }
            let start = p;
            while p < orig.len() && is_header_token_char(orig[p]) {
                p += 1;
            }
            let tok = &orig[start..p];
            if tok.len() >= 16 && !looks_like_placeholder_bytes(tok) {
                return true;
            }
            i = p.max(i + 1);
            continue;
        }
        // Authorization: Basic <base64> or Token <token>
        if bytes[i..].starts_with(b"authorization:") && is_word_boundary_before(bytes, i) {
            let mut p = i + "authorization:".len();
            while p < bytes.len() && matches!(bytes[p], b' ' | b'\t') {
                p += 1;
            }
            for scheme in [b"basic ".as_slice(), b"token ".as_slice(), b"apikey ".as_slice()] {
                if bytes[p..].starts_with(scheme) {
                    let mut s = p + scheme.len();
                    while s < bytes.len() && bytes[s] == b' ' {
                        s += 1;
                    }
                    let start = s;
                    while s < orig.len() && is_header_token_char(orig[s]) {
                        s += 1;
                    }
                    let tok = &orig[start..s];
                    if tok.len() >= 12 && !looks_like_placeholder_bytes(tok) {
                        return true;
                    }
                }
            }
        }
        i += 1;
    }
    false
}

fn has_connection_string_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const SCHEMES: [&str; 8] = [
        "postgres://",
        "postgresql://",
        "mysql://",
        "mariadb://",
        "mongodb://",
        "mongodb+srv://",
        "redis://",
        "amqp://",
    ];
    for scheme in SCHEMES {
        let mut search = lower.as_str();
        while let Some(pos) = search.find(scheme) {
            let after = &search[pos + scheme.len()..];
            let authority_end = after
                .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\''))
                .unwrap_or(after.len());
            let authority = &after[..authority_end];
            if let Some(at) = authority.rfind('@') {
                let userinfo = &authority[..at];
                if let Some(colon) = userinfo.find(':') {
                    let pass = &userinfo[colon + 1..];
                    if pass.len() >= 4 && !looks_like_placeholder(pass) {
                        return true;
                    }
                }
            }
            search = &search[pos + scheme.len()..];
        }
    }
    false
}

fn has_password_assignment(text: &str) -> bool {
    const KEYS: [&str; 17] = [
        "password",
        "passwd",
        "pwd",
        "api_key",
        "apikey",
        "api-key",
        "access_token",
        "refresh_token",
        "auth_token",
        "client_secret",
        "private_key",
        "secret_key",
        "signing_secret",
        "webhook_secret",
        "aws_secret_access_key",
        "openai_api_key",
        "anthropic_api_key",
    ];
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Check each '=' or ':' assignment on the line (handles env files, TOML, JSON, YAML, query params).
        let lower = trimmed.to_ascii_lowercase();
        let bytes = lower.as_bytes();
        let orig = trimmed.as_bytes();
        for (idx, &b) in bytes.iter().enumerate() {
            if b != b'=' && b != b':' {
                continue;
            }
            // Extract identifier just before '=' or ':' (ignoring optional closing quote / spaces).
            let mut end = idx;
            while end > 0 && matches!(bytes[end - 1], b' ' | b'\t' | b'"' | b'\'') {
                end -= 1;
            }
            let mut start = end;
            while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || matches!(bytes[start - 1], b'_' | b'-')) {
                start -= 1;
            }
            if start == end {
                continue;
            }
            let key = &lower[start..end];
            let key_hit = KEYS.iter().any(|k| key == *k || key.ends_with(&format!("_{k}")) || key.ends_with(&format!("-{k}")));
            if !key_hit {
                continue;
            }
            // Extract value after '=' or ':'.
            let mut v = idx + 1;
            while v < orig.len() && matches!(orig[v], b' ' | b'\t') {
                v += 1;
            }
            if v >= orig.len() {
                continue;
            }
            let quote = if matches!(orig[v], b'"' | b'\'') {
                let q = orig[v];
                v += 1;
                Some(q)
            } else {
                None
            };
            let v_start = v;
            while v < orig.len() {
                let ch = orig[v];
                if let Some(q) = quote {
                    if ch == q {
                        break;
                    }
                } else if ch.is_ascii_whitespace() || matches!(ch, b',' | b';' | b'&' | b'}' | b']' | b')') {
                    break;
                }
                v += 1;
            }
            let raw_val = &trimmed[v_start..v];
            if raw_val.len() >= 6 && !looks_like_placeholder(raw_val) && !is_variable_ref(raw_val) {
                return true;
            }
        }
    }
    false
}

fn is_variable_ref(val: &str) -> bool {
    val.starts_with('$')
        || val.starts_with("env.")
        || val.starts_with("process.env.")
        || val.starts_with("os.environ")
        || (val.starts_with("{{") && val.ends_with("}}"))
        || (val.starts_with('<') && val.ends_with('>'))
}

fn looks_like_placeholder(val: &str) -> bool {
    let lower = val.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    if matches!(
        lower.as_str(),
        "true" | "false" | "null" | "none" | "nil" | "empty" | "changeme" | "password" | "secret"
            | "token" | "redacted" | "placeholder" | "example" | "string" | "optional" | "required"
    ) {
        return true;
    }
    if lower.starts_with("your_")
        || lower.starts_with("your-")
        || lower.starts_with("<your")
        || lower.starts_with("replace_")
        || lower.starts_with("insert_")
        || lower.starts_with("put_")
    {
        return true;
    }
    // Repeated mask characters like "********" or "xxxxxxxx"
    let first = lower.as_bytes()[0];
    if matches!(first, b'*' | b'x' | b'X' | b'0' | b'.' | b'-' | b'_')
        && lower.as_bytes().iter().all(|&b| b == first)
    {
        return true;
    }
    false
}

fn looks_like_placeholder_bytes(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).map(looks_like_placeholder).unwrap_or(false)
}

fn is_sensitive_filename(path: &str) -> bool {
    let name = path
        .rsplit(['\\', '/'])
        .find(|s| !s.is_empty())
        .unwrap_or(path)
        .to_ascii_lowercase();
    if name == ".env" || name.starts_with(".env.") {
        // Allow .env.example / .env.sample / .env.template
        if matches!(
            name.as_str(),
            ".env.example" | ".env.sample" | ".env.template" | ".env.dist"
        ) {
            return false;
        }
        return true;
    }
    const EXACT: [&str; 15] = [
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "id_dsa",
        ".npmrc",
        ".netrc",
        "_netrc",
        ".pypirc",
        "credentials.json",
        "credentials",
        "history.key",
        "primary.key.enc",
        "master.key",
        "secrets.yaml",
        "secrets.yml",
    ];
    if EXACT.contains(&name.as_str()) {
        return true;
    }
    if name.starts_with("secrets.") && (name.ends_with(".json") || name.ends_with(".toml") || name.ends_with(".env")) {
        return true;
    }
    if name.starts_with("service-account") && name.ends_with(".json") {
        return true;
    }
    const EXTS: [&str; 6] = [".pem", ".key", ".p12", ".pfx", ".kdbx", ".ppk"];
    EXTS.iter().any(|ext| name.ends_with(ext))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_api_tokens_jwts_private_keys_bearer_and_passwords() {
        assert_eq!(
            scan_text("-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----").map(|f| f.kind),
            Some(SecretKind::PrivateKey)
        );
        assert_eq!(
            scan_text("key = sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz123456").map(|f| f.kind),
            Some(SecretKind::ApiToken)
        );
        assert_eq!(
            scan_text("ghp_1234567890abcdefghij1234567890abcd").map(|f| f.kind),
            Some(SecretKind::ApiToken)
        );
        assert_eq!(
            scan_text("AKIAIOSFODNN7EXAMPLE").map(|f| f.kind),
            Some(SecretKind::ApiToken)
        );
        assert_eq!(
            scan_text("eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U").map(|f| f.kind),
            Some(SecretKind::Jwt)
        );
        assert_eq!(
            scan_text("Authorization: Bearer abcdef1234567890abcdef1234567890").map(|f| f.kind),
            Some(SecretKind::AuthHeader)
        );
        assert_eq!(
            scan_text("DB_PASSWORD=super_secret_value_99").map(|f| f.kind),
            Some(SecretKind::PasswordAssignment)
        );
        assert_eq!(
            scan_text("postgres://admin:mySecretPass@db.internal:5432/prod").map(|f| f.kind),
            Some(SecretKind::ConnectionString)
        );
    }

    #[test]
    fn detects_sensitive_filenames_and_allows_ordinary_files() {
        assert_eq!(scan_path(r"C:\Users\dev\app\.env").map(|f| f.kind), Some(SecretKind::SensitiveFile));
        assert_eq!(scan_path(r"C:\Users\dev\.ssh\id_ed25519").map(|f| f.kind), Some(SecretKind::SensitiveFile));
        assert_eq!(scan_path("/home/dev/certs/prod.pem").map(|f| f.kind), Some(SecretKind::SensitiveFile));
        assert_eq!(scan_path(r"C:\Users\dev\app\.env.example"), None);
        assert_eq!(scan_path(r"C:\Users\dev\logs\server.log"), None);
        assert_eq!(scan_path(r"C:\Users\dev\docs\brief.pdf"), None);
    }

    #[test]
    fn avoids_false_positives_on_placeholders_and_ordinary_code() {
        assert_eq!(scan_text("error[E0382]: borrow of moved value: `req`"), None);
        assert_eq!(scan_text("API_KEY=$MY_API_KEY"), None);
        assert_eq!(scan_text("password = \"<your_password>\""), None);
        assert_eq!(scan_text("password = \"********\""), None);
        assert_eq!(scan_text("Authorization: Bearer <token>"), None);
        assert_eq!(scan_text("task-description-for-the-worker-pool-2026"), None);
    }

    #[test]
    fn findings_never_echo_raw_secret_material() {
        let secret = "ghp_ZZZSuperSecretToken9876543210123456";
        let finding = scan_text(secret).unwrap();
        assert!(!finding.reason.contains("ZZZSuperSecret"));
        assert!(!format!("{finding:?}").contains("ZZZSuperSecret"));
    }
}
