//! PDO-03C — 通用 Secret Exclusion Gate（应用层、纯函数、确定性、零 IO）。
//!
//! 职责（任务书 A / 审计 C3C-A05）：对进入普通 Chat / Planner 上下文的文本做
//! **高置信度**敏感凭据检测，输出三类互斥处置：
//!
//! - **拒绝**（[`reject`]）：ingress 用户内容命中 → 调用方不得持久化、不得调用
//!   意图分类器 / 模型（`send_message`、`append_message`、discovery 用户消息
//!   等写入入口强制执行）；
//! - **遮蔽**（[`redact`]）：egress / prompt 组装命中 → 命中片段替换为
//!   `[REDACTED:<classification>]`，其余安全文本原样保留（历史存量污染行、
//!   REST 读取、`conversation_reply` prompt 组装强制执行）；
//! - **安全文本**：无命中 → 原样通过。
//!
//! 信息边界（硬规则）：检测结果**只含分类码与字符偏移**，任何错误、日志、
//! REST 响应、prompt 都**不得携带命中原文**——本模块所有公开输出（含
//! [`SecretGateError`] 的 `Display`）结构性保证这一点（[`SecretFinding`] 不持有
//! 内容片段；[`redact`] 用定位替换而非保留原文）。
//!
//! 置信度纪律：只做高置信度检测——带强特征前缀的令牌（ghp_/xox-/AKIA/eyJ…）、
//! PEM 块、显式 `password/secret/api_key/...` 赋值（带占位符与代码引用过滤）、
//! 含凭据的连接字符串（`scheme://user:pass@`）。**不做**通用熵检测、不做无上下文
//! 随机串检测——普通 UUID、业务文本、正常代码宁可漏报不误报。
//!
//! 检测规则与过滤位置清单见
//! `docs/audit/pdo-2026-12-03/PDO-03C-IMPLEMENTATION-REPORT.md` §检测规则。

use std::fmt;
use std::sync::OnceLock;

use regex::Regex;

/// 检测分类（稳定分类码：错误 / REST / 测试共用，不承载任何原文）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SecretKind {
    /// PEM 私钥块（`-----BEGIN ... PRIVATE KEY-----` 起，含 OpenSSH/RSA/EC/PGP 等）。
    PrivateKey,
    /// JWT / JWE（三段及以上 base64url，header+payload 以 `eyJ` 开头）。
    Jwt,
    /// `Bearer <token>` 形式的授权头材料。
    BearerToken,
    /// AWS Access Key ID（AKIA/ASIA/ABIA/ACCA 前缀）。
    AwsAccessKeyId,
    /// GitHub 令牌（ghp_/gho_/ghu_/ghs_/ghr_ 与 fine-grained github_pat_）。
    GithubToken,
    /// Slack 令牌（xox?-…）。
    SlackToken,
    /// Google API Key（AIza 前缀）。
    GoogleApiKey,
    /// OpenAI API Key（含 `T3BlbkFJ` 结构特征或 sk-proj- 前缀）。
    OpenAiApiKey,
    /// Anthropic API Key（sk-ant- 前缀）。
    AnthropicApiKey,
    /// Stripe 密钥（sk_live_/rk_live_ 前缀）。
    StripeApiKey,
    /// 显式 password/secret/api_key/…token 赋值（键名白名单 + 值形态校验）。
    PasswordAssignment,
    /// 含用户名密码的连接字符串（`scheme://user:pass@`）。
    ConnectionStringCredentials,
    /// URL query 中的凭据参数（`?token=/api_key=…`，≥16 位非纯数字）。
    QueryToken,
}

impl SecretKind {
    /// 稳定分类码（对外唯一可见的检测信息之一）。
    pub fn as_str(self) -> &'static str {
        match self {
            SecretKind::PrivateKey => "private_key",
            SecretKind::Jwt => "jwt",
            SecretKind::BearerToken => "bearer_token",
            SecretKind::AwsAccessKeyId => "aws_access_key_id",
            SecretKind::GithubToken => "github_token",
            SecretKind::SlackToken => "slack_token",
            SecretKind::GoogleApiKey => "google_api_key",
            SecretKind::OpenAiApiKey => "openai_api_key",
            SecretKind::AnthropicApiKey => "anthropic_api_key",
            SecretKind::StripeApiKey => "stripe_api_key",
            SecretKind::PasswordAssignment => "password_assignment",
            SecretKind::ConnectionStringCredentials => "connection_string_credentials",
            SecretKind::QueryToken => "query_token",
        }
    }
}

impl fmt::Display for SecretKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 一处命中：分类 + 字节偏移区间（**只含位置元数据，永不携带原文**）。
///
/// 偏移是合法 UTF-8 边界（regex 在 `&str` 上产出），调用方可安全切片。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SecretFinding {
    pub kind: SecretKind,
    pub start: usize,
    pub end: usize,
}

/// 拒绝错误：命中清单（分类 + 偏移）。`Display` 只输出分类码与首个偏移。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretGateError {
    pub findings: Vec<SecretFinding>,
}

impl fmt::Display for SecretGateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut kinds: Vec<&str> = self.findings.iter().map(|f| f.kind.as_str()).collect();
        kinds.sort_unstable();
        kinds.dedup();
        let first = self.findings.first().map(|f| f.start).unwrap_or_default();
        write!(
            f,
            "content rejected by secret gate ({}, {} finding(s), first at byte offset {})",
            kinds.join(", "),
            self.findings.len(),
            first
        )
    }
}

impl std::error::Error for SecretGateError {}

// ─────────────────────────────────────────────────────────── 模式表

/// PEM 私钥块（含无 END 截断容错：从 BEGIN 起整段都是秘密）。
const RE_PEM: &str = r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----|$)";

// 强特征令牌模式见 [`token_regexes`]（逐分支独立编译以便回指分类码）。

/// 显式凭据赋值：键名白名单（**非捕获组**——值必须落到 group 1）+ 可选闭合
/// 引号（JSON/YAML `"key":` 形态）+ `[:=]` + 值（引号串 / 裸词 ≥8）。
/// 命中后仍须过 [`is_placeholder_value`] 占位符/代码引用过滤才算数。
const RE_ASSIGNMENT: &str = concat!(
    r#"(?i)\b(?:pass(?:word|wd)?|pwd|secret(?:_key)?|client_secret|api[_-]?key|api[_-]?secret|"#,
    r#"access[_-]?token|auth[_-]?token|refresh[_-]?token|private[_-]?key)\b[ \t]*["']?[ \t]*[:=][ \t]*"#,
    r#"("((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'|`([^`\n]{6,200})`|([^\s"'`<>()\[\]{};]{8,200}))"#,
);

/// 含凭据的连接字符串：已知数据存储/传输协议 + `user:pass@`（或空用户 `:pass@`）。
const RE_DSN: &str = concat!(
    r"(?i)\b(?:postgres(?:ql)?|mysql|mariadb|mongodb(?:\+srv)?|redis|rediss|amqps?|mssql|",
    r"sqlserver|oracle|ftp|sftp|ssh|smtp|webdav|s3)://[^\s:/@]+:[^\s/@]{3,}@[^\s]+",
    r"|\b[a-z][a-z0-9+.-]{1,15}://[^\s:/@]+:[^\s/@]{3,}@[^\s]+", // 任意 scheme 的 user:pass@
    r"|\b[a-z][a-z0-9+.-]{1,15}://:[^\s/@]{3,}@[^\s]+",          // redis://:password@ 形态
);

/// URL query 凭据参数（`?token=…` / `&api_key=…`；值 ≥16 且非纯数字——纯数字
/// 通常是分页游标而非凭据）。
const RE_QUERY: &str = r#"(?i)[?&](?:token|access[_-]?token|auth[_-]?token|api[_-]?key|apikey|secret|password)=([A-Za-z0-9._+-]{16,200})"#;

fn token_regexes() -> &'static Vec<(SecretKind, Regex)> {
    static RE: OnceLock<Vec<(SecretKind, Regex)>> = OnceLock::new();
    RE.get_or_init(|| {
        // RE_TOKENS 按分支顺序与 SecretKind 一一对应（find_iter 只给整段匹配，
        // 无法回指分支——逐分支独立编译以便分类）。
        vec![
            (
                SecretKind::Jwt,
                Regex::new(r"(?i)\beyJ[A-Za-z0-9_-]{6,}\.eyJ[A-Za-z0-9_-]{6,}\.[A-Za-z0-9_-]{10,}")
                    .unwrap(),
            ),
            (
                SecretKind::AwsAccessKeyId,
                Regex::new(r"\b(?:AKIA|ASIA|ABIA|ACCA)[A-Z0-9]{16}\b").unwrap(),
            ),
            (
                SecretKind::GithubToken,
                Regex::new(r"\bgh[pousr]_[A-Za-z0-9]{30,250}\b").unwrap(),
            ),
            (
                SecretKind::GithubToken,
                Regex::new(r"\bgithub_pat_[A-Za-z0-9_]{40,250}\b").unwrap(),
            ),
            (
                SecretKind::SlackToken,
                Regex::new(r"\bxox[a-z]-[A-Za-z0-9-]{10,250}\b").unwrap(),
            ),
            (
                SecretKind::GoogleApiKey,
                Regex::new(r"\bAIza[0-9A-Za-z_-]{35}\b").unwrap(),
            ),
            (
                SecretKind::OpenAiApiKey,
                Regex::new(r"\bsk-[A-Za-z0-9_-]{10,}T3BlbkFJ[A-Za-z0-9_-]{10,}\b").unwrap(),
            ),
            (
                SecretKind::OpenAiApiKey,
                Regex::new(r"\bsk-proj-[A-Za-z0-9_-]{40,250}\b").unwrap(),
            ),
            (
                SecretKind::AnthropicApiKey,
                Regex::new(r"\bsk-ant-[A-Za-z0-9_-]{20,250}").unwrap(),
            ),
            (
                SecretKind::StripeApiKey,
                Regex::new(r"\b[sr]k_live_[A-Za-z0-9]{20,250}\b").unwrap(),
            ),
            (
                SecretKind::BearerToken,
                Regex::new(r"(?i)\b(?:Bearer)[ \t]+[A-Za-z0-9._+/=-]{16,}").unwrap(),
            ),
        ]
    })
}

fn pem_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(RE_PEM).unwrap())
}

fn assignment_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(RE_ASSIGNMENT).unwrap())
}

fn dsn_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(RE_DSN).unwrap())
}

fn query_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(RE_QUERY).unwrap())
}

// ─────────────────────────────────────────────────────────── 占位符 / 代码引用过滤

/// 赋值值不可当作秘密的形态（高置信度纪律：宁可漏报不误报）。
fn is_placeholder_value(raw_value: &str) -> bool {
    let value = raw_value.trim();
    // 去掉包裹引号（引号形态的值捕获带引号）。
    let value = value
        .strip_prefix(['"', '\'', '`'])
        .and_then(|v| v.strip_suffix(['"', '\'', '`']))
        .unwrap_or(value)
        .trim();
    if value.len() < 6 {
        return true;
    }
    let lowered = value.to_lowercase();
    // 模板 / 环境引用 / 插值形态。
    if lowered.contains("${") || lowered.contains("{{") || lowered.starts_with(['$', '<', '%', '@'])
    {
        return true;
    }
    // 代码里的变量 / 函数引用（取值表达式，不是字面凭据）。
    const CODE_PREFIXES: [&str; 16] = [
        "process.env",
        "os.environ",
        "os.getenv",
        "getenv",
        "env[",
        "env.",
        "config.",
        "settings.",
        "variables.",
        "secrets.",
        "dotenv",
        "self.",
        "import ",
        "require ",
        "await ",
        "function ",
    ];
    if CODE_PREFIXES.iter().any(|p| lowered.starts_with(p)) {
        return true;
    }
    // 显式占位词（示例 / 待填 / 哑值）。
    const PLACEHOLDERS: [&str; 24] = [
        "changeme",
        "change_me",
        "change-me",
        "placeholder",
        "example",
        "sample",
        "dummy",
        "fake",
        "todo",
        "fixme",
        "none",
        "null",
        "nil",
        "true",
        "false",
        "undefined",
        "password",
        "secret",
        "apikey",
        "api_key",
        "access_token",
        "test",
        "dev",
        "local",
    ];
    if PLACEHOLDERS.iter().any(|p| lowered == *p) {
        return true;
    }
    // 纯 UUID（任务书明确不误报的对象）。
    if uuid::Uuid::parse_str(value).is_ok() {
        return true;
    }
    // 裸词形态（无引号）：要么含数字，要么 ≥16——否则更像代码标识符/业务词。
    let quoted = raw_value.trim().starts_with(['"', '\'', '`']);
    !quoted && value.chars().all(|c| !c.is_ascii_digit()) && value.chars().count() < 16
}

// ─────────────────────────────────────────────────────────── 扫描 / 拒绝 / 遮蔽

/// 扫描文本，返回按起点排序、去重叠后的命中清单（永不包含原文）。
pub fn scan(content: &str) -> Vec<SecretFinding> {
    let mut findings: Vec<SecretFinding> = Vec::new();
    for m in pem_regex().find_iter(content) {
        findings.push(SecretFinding {
            kind: SecretKind::PrivateKey,
            start: m.start(),
            end: m.end(),
        });
    }
    for (kind, re) in token_regexes() {
        for m in re.find_iter(content) {
            findings.push(SecretFinding {
                kind: *kind,
                start: m.start(),
                end: m.end(),
            });
        }
    }
    for caps in assignment_regex().captures_iter(content) {
        let Some(value) = caps.get(1) else { continue };
        if is_placeholder_value(value.as_str()) {
            continue;
        }
        findings.push(SecretFinding {
            kind: SecretKind::PasswordAssignment,
            start: value.start(),
            end: value.end(),
        });
    }
    for m in dsn_regex().find_iter(content) {
        findings.push(SecretFinding {
            kind: SecretKind::ConnectionStringCredentials,
            start: m.start(),
            end: m.end(),
        });
    }
    for caps in query_regex().captures_iter(content) {
        let Some(value) = caps.get(1) else { continue };
        // 纯数字长串更像分页游标 / 订单号，不是凭据；纯 UUID（SSO 回跳等
        // 常见形态）同样不误报（高置信度纪律）。
        if value.as_str().chars().all(|c| c.is_ascii_digit())
            || uuid::Uuid::parse_str(value.as_str()).is_ok()
        {
            continue;
        }
        findings.push(SecretFinding {
            kind: SecretKind::QueryToken,
            start: value.start(),
            end: value.end(),
        });
    }
    // 稳定排序 + 去重叠：同起点取最长（PEM 等大块优先吞并内部小命中）。
    findings.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let mut out: Vec<SecretFinding> = Vec::with_capacity(findings.len());
    let mut last_end = 0usize;
    for f in findings {
        if f.start >= last_end {
            last_end = f.end;
            out.push(f);
        }
    }
    out
}

/// ingress 拒绝判定：无命中 → Ok；命中 → [`SecretGateError`]（只含分类/偏移）。
pub fn reject(content: &str) -> Result<(), SecretGateError> {
    let findings = scan(content);
    if findings.is_empty() {
        Ok(())
    } else {
        Err(SecretGateError { findings })
    }
}

/// egress 遮蔽：命中片段 → `[REDACTED:<classification>]`，其余原样保留。
pub fn redact(content: &str) -> String {
    let findings = scan(content);
    if findings.is_empty() {
        return content.to_string();
    }
    let mut out = String::with_capacity(content.len());
    let mut last = 0usize;
    for f in &findings {
        out.push_str(&content[last..f.start]);
        out.push_str(&format!("[REDACTED:{}]", f.kind.as_str()));
        last = f.end;
    }
    out.push_str(&content[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANARY_PEM: &str =
        "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAK\n-----END RSA PRIVATE KEY-----";
    const CANARY_JWT: &str =
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJVadQssw5c";
    const CANARY_BEARER: &str = "Bearer AbCdEf12345678901234567890";
    const CANARY_GITHUB: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyzABCD";
    const CANARY_SLACK: &str = "xoxb-123456789012-AbCdEfGhIjKl";
    const CANARY_AWS: &str = "AKIAIOSFODNN7EXAMPLE";
    const CANARY_GOOGLE: &str = "AIzaSyA1234567890abcdefghijklmnopqrstuv";
    // OpenAI/Stripe canary 为**运行期拼接的假密钥**：GitHub push protection 按
    // 源码文本扫描，会把「sk-…T3BlbkFJ…」真格式测试夹具误当真秘密拒推——
    // 分段常量在运行时组装出完整形态命中本项目正则，源码文本不出现完整令牌。
    // OpenAI 段长取本项目下限（前后段 ≥10），Stripe 后缀取本项目下限 20 位
    // （均低于厂商真实密钥长度，不构成可用密钥形态）。
    const CANARY_OPENAI: &str = concat!("sk-", "abcd1234efgh", "T3BlbkFJ", "ijkl9012mnop");
    const CANARY_ANTHROPIC: &str = "sk-ant-api03-1234567890abcdefgh";
    const CANARY_STRIPE: &str = concat!("sk_live_", "0123456789abcdefghij");
    const CANARY_DSN: &str = "postgres://aipm:s3cret-pw@127.0.0.1:16433/aipm";

    fn kinds(content: &str) -> Vec<SecretKind> {
        scan(content).into_iter().map(|f| f.kind).collect()
    }

    fn error_text(err: &SecretGateError) -> String {
        err.to_string()
    }

    #[test]
    fn high_confidence_secrets_are_detected() {
        assert!(kinds(CANARY_PEM).contains(&SecretKind::PrivateKey));
        assert!(kinds(CANARY_JWT).contains(&SecretKind::Jwt));
        assert!(kinds(CANARY_BEARER).contains(&SecretKind::BearerToken));
        assert!(kinds(CANARY_GITHUB).contains(&SecretKind::GithubToken));
        assert!(kinds(CANARY_SLACK).contains(&SecretKind::SlackToken));
        assert!(kinds(CANARY_AWS).contains(&SecretKind::AwsAccessKeyId));
        assert!(kinds(CANARY_GOOGLE).contains(&SecretKind::GoogleApiKey));
        assert!(kinds(CANARY_OPENAI).contains(&SecretKind::OpenAiApiKey));
        assert!(kinds(CANARY_ANTHROPIC).contains(&SecretKind::AnthropicApiKey));
        assert!(kinds(CANARY_STRIPE).contains(&SecretKind::StripeApiKey));
        assert!(kinds(CANARY_DSN).contains(&SecretKind::ConnectionStringCredentials));
    }

    #[test]
    fn explicit_assignments_are_detected_across_syntaxes() {
        let cases = [
            r#"password = "hunter2secret""#,
            r#"password: 'correct horse battery'"#,
            "PASSWORD=Hunter2SecretValue",
            r#"{"api_key": "abcd1234efgh5678"}"#,
            "client_secret: p4ssw0rd-value1",
            "access_token = tok9value8secret7",
        ];
        for case in cases {
            assert!(
                kinds(case).contains(&SecretKind::PasswordAssignment),
                "should detect: {case}"
            );
        }
    }

    #[test]
    fn ordinary_text_does_not_trigger() {
        let clean = [
            // 普通 UUID（任务书明确不误报）。
            "550e8400-e29b-41d4-a716-446655440000 和 6ba7b810-9dad-11d1-80b4-00c04fd430c8",
            // 普通业务文本。
            "本项目需要支持手机号登录，密码策略要支持至少 12 位。这个功能什么时候上线？",
            "Please update the password policy document and review the secret rotation plan.",
            // 正常代码（键名/标识符形态，值是引用或占位）。
            "const password = process.env.PASSWORD;",
            "password: String,",
            "let secret = config.secret_key.clone();",
            r#"os.environ["PASSWORD"]"#,
            r#"password = os.getenv("DB_PASSWORD")"#,
            r#"{"password": null}"#,
            r#"password: <your-password-here>"#,
            "password_hash = sha256(...)",
            // 无凭据 URL（含端口冒号）。
            "postgres://127.0.0.1:16433/aipm 与 https://example.com/path?q=1",
            "http://user@host.example.com/repo.git",
            // 纯数字 query 游标。
            "https://api.example.com/items?token=12345678901234567890&page=2",
            // 正常代码片段。
            "fn main() { let x = \"hello world\"; println!(\"{x}\"); }",
            // 随机 UUID 作 token 值的 query（纯 UUID 值不误报）。
            "https://sso.example.com/cb?token=6ba7b810-9dad-11d1-80b4-00c04fd430c8",
        ];
        for case in clean {
            assert!(scan(case).is_empty(), "false positive on: {case}");
        }
    }

    #[test]
    fn placeholder_assignments_do_not_trigger() {
        let weak = [
            r#"password = "changeme""#,
            r#"api_key: "${API_KEY}""#,
            "password=TODO",
            r#"{ "secret": "test" }"#,
            "access_token: your-token-here",
            "password = 550e8400-e29b-41d4-a716-446655440000",
        ];
        for case in weak {
            assert!(scan(case).is_empty(), "false positive on: {case}");
        }
    }

    #[test]
    fn pem_block_span_covers_full_block_even_without_end_marker() {
        let truncated = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA";
        let findings = scan(truncated);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, SecretKind::PrivateKey);
        assert_eq!(findings[0].end, truncated.len());
    }

    #[test]
    fn redact_removes_canary_and_keeps_safe_text() {
        let text = format!("请看这个配置 {CANARY_DSN} 后面的部分是安全文本。");
        let redacted = redact(&text);
        assert!(!redacted.contains("s3cret-pw"), "{redacted}");
        assert!(
            redacted.contains("[REDACTED:connection_string_credentials]"),
            "{redacted}"
        );
        assert!(redacted.contains("后面的部分是安全文本"), "{redacted}");
        assert!(scan(&redacted).is_empty(), "redacted output must be clean");
    }

    #[test]
    fn redact_pem_replaces_whole_block() {
        let text = format!("key:\n{CANARY_PEM}\nend");
        let redacted = redact(&text);
        assert!(!redacted.contains("MIIBOgIBAAJBAK"), "{redacted}");
        assert!(redacted.contains("[REDACTED:private_key]"), "{redacted}");
        assert!(redacted.contains("end"), "{redacted}");
    }

    #[test]
    fn clean_text_passes_through_unchanged() {
        let text = "普通业务文本，含 UUID 550e8400-e29b-41d4-a716-446655440000。";
        assert!(scan(text).is_empty());
        assert_eq!(redact(text), text);
    }

    #[test]
    fn reject_error_never_carries_matched_text() {
        let text = format!("oops {CANARY_GITHUB} and {CANARY_JWT}");
        let err = reject(&text).unwrap_err();
        let rendered = error_text(&err);
        assert!(!rendered.contains("ghp_"), "{rendered}");
        assert!(!rendered.contains("eyJ"), "{rendered}");
        assert!(rendered.contains("github_token"), "{rendered}");
        assert!(rendered.contains("jwt"), "{rendered}");
        // findings 结构本身也只含分类与偏移。
        for f in &err.findings {
            let slice = &text[f.start..f.end];
            // 偏移可定位（合法边界），但错误通道不使用它。
            assert!(!slice.is_empty());
        }
    }

    #[test]
    fn overlapping_spans_are_deduped_largest_first() {
        // Bearer 值本身就是 JWT：JWT 分支与 Bearer 分支同段命中，去重叠后只留一处。
        let text = format!("Bearer {CANARY_JWT}");
        let findings = scan(&text);
        assert_eq!(findings.len(), 1, "{findings:?}");
    }

    #[test]
    fn multiple_findings_are_all_reported() {
        let text = format!("{CANARY_SLACK}\n{CANARY_AWS}");
        let found = kinds(&text);
        assert!(found.contains(&SecretKind::SlackToken));
        assert!(found.contains(&SecretKind::AwsAccessKeyId));
    }
}
