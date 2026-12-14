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
//!   REST 读取、`conversation_reply` prompt 组装强制执行）；JSON egress
//!   （[`redact_json`]）对敏感键子树例外：单次调用内整串遮蔽（PDO-03C-FIX4），
//!   仅完整占位符 / 模板引用原样保留；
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
    r#"access[_-]?token|auth[_-]?token|refresh[_-]?token|private[_-]?key|token|credentials?)\b[ \t]*["']?[ \t]*[:=][ \t]*"#,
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

/// 敏感 JSON 键名白名单（与 [`RE_ASSIGNMENT`] 键名白名单同源，全字匹配）。
/// 用于递归遍历 JSON 对象时识别 `{"password": "<secret>"}` 这类键值分离形态，
/// 避免把整棵 JSON 序列化成字符串破坏结构。
fn sensitive_key_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)^(?:pass(?:word|wd)?|pwd|secret(?:_key)?|client_secret|api[_-]?key|api[_-]?secret|",
            r"access[_-]?token|auth[_-]?token|refresh[_-]?token|private[_-]?key|token|credentials?)$",
        ))
        .unwrap()
    })
}

fn is_sensitive_json_key(key: &str) -> bool {
    sensitive_key_regex().is_match(key.trim())
}

// ─────────────────────────────────────────────────────────── 占位符 / 代码引用过滤

/// 赋值值不可当作秘密的形态（高置信度纪律：宁可漏报不误报）。
fn is_placeholder_value(raw_value: &str) -> bool {
    let trimmed = raw_value.trim();
    let quoted = trimmed.starts_with(['"', '\'', '`']);
    // 去掉包裹引号（引号形态的值捕获带引号）。
    let value = trimmed
        .strip_prefix(['"', '\'', '`'])
        .and_then(|v| v.strip_suffix(['"', '\'', '`']))
        .unwrap_or(trimmed)
        .trim();
    is_placeholder_inner(value, quoted)
}

/// 代码取值表达式前缀（变量 / 函数引用，不是字面凭据）。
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

/// 显式占位词（示例 / 待填 / 哑值）。
const PLACEHOLDER_WORDS: [&str; 24] = [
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

/// 敏感子树完整占位符判定接受的命名占位词（PDO-03C-FIX6）。
///
/// 与普通文本扫描的 [`PLACEHOLDER_WORDS`] 的唯一差异：**移除 `password` /
/// `secret` 两个凭据命名词**。它们在普通文本里作为赋值值（`password =
/// password`）表示哑默认，故保留在宽松词表中；但在敏感 JSON 子树里作为
/// **值本身**出现时就是待审字面值（`{"password": "secret"}` 正是 P1-8 的
/// 绕过形态），不得借占位词豁免。其余词义与 FIX4/FIX5 历史行为一致。
const SENSITIVE_SUBTREE_PLACEHOLDER_WORDS: [&str; 22] = [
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
    "apikey",
    "api_key",
    "access_token",
    "test",
    "dev",
    "local",
];

/// 赋值值是否可按占位符放行（普通文本扫描的「宁可漏报」纪律）。
///
/// 注意：`contains("${")` / `contains("{{")` 只作为**子串**判定，属宽松过滤，
/// **不得**用于敏感 JSON 子树的 ingress 判定（PDO-03C-FIX5 根因就是误用）；
/// 该场景用 [`is_sensitive_subtree_placeholder_exempt`]。
fn is_placeholder_inner(value: &str, quoted: bool) -> bool {
    if value.len() < 6 {
        return true;
    }
    // 已遮蔽占位符（保证 redact / redact_json 二次扫描幂等干净）。
    if value.starts_with("[REDACTED:") && value.ends_with(']') {
        return true;
    }
    let lowered = value.to_lowercase();
    // 模板 / 环境引用 / 插值形态。
    if lowered.contains("${") || lowered.contains("{{") || lowered.starts_with(['$', '<', '%', '@'])
    {
        return true;
    }
    // 代码里的变量 / 函数引用（取值表达式，不是字面凭据）。
    if CODE_PREFIXES.iter().any(|p| lowered.starts_with(p)) {
        return true;
    }
    // 显式占位词（整串全等）。
    if PLACEHOLDER_WORDS.iter().any(|p| lowered == *p) {
        return true;
    }
    // 纯 UUID（任务书明确不误报的对象）。
    if uuid::Uuid::parse_str(value).is_ok() {
        return true;
    }
    // 裸词形态（无引号）：要么含数字，要么 ≥16——否则更像代码标识符/业务词。
    !quoted && value.chars().all(|c| !c.is_ascii_digit()) && value.chars().count() < 16
}

/// 敏感子树占位符例外的**结构判定**（PDO-03C-FIX4，FIX5 起作为窄化判定的
/// 基础谓词）：整个字符串必须是**完整**的已遮蔽占位符 / 模板 / 环境引用 /
/// 代码取值表达式形态才可原样保留；「占位符标记 + 其他明文」的混合串不构成
/// 例外（一律整串遮蔽）。
///
/// 与 [`is_placeholder_inner`] 的差异：后者服务于普通文本扫描的「宁可漏报」
/// 纪律，允许 `${` / `{{` 作为**子串**出现即豁免——混合串会借此绕过遮蔽。
/// 本函数只接受整串恰为一个引用形态：
///
/// - 整串 `[REDACTED:<classification>]`（分类码为小写字母+下划线）；
/// - 整串 `${...}` / `{{...}}` 模板引用，内部不含花括号（排除拼接混合）；
/// - 整串单 token 引用（`$VAR` / `<your-password-here>` / `%s` / `@ref`，
///   无空白且不含花括号，标记与明文无法共存）；
/// - 整串代码取值表达式：代码前缀起头且关键词之外无空白；
/// - 整串显式占位词（[`SENSITIVE_SUBTREE_PLACEHOLDER_WORDS`]，FIX6 起不含
///   `password` / `secret` 凭据命名词）/ 纯 UUID；
/// - 空串 / 纯空白（trim 后为空）——沿用既有规则。
///
/// PDO-03C-FIX6（P1-8）：**删除长度型豁免**（原 `trimmed.len() < 6`）。字符串
/// 长度短不代表它是占位符——敏感子树中的短字面值（如 `"abcde"`）不得借此绕过
/// Ingress Secret Gate 并在 Egress 原样保留。
///
/// 调用约定：调用方须先确认 [`scan`] 对该字符串无命中——含可检测秘密材料
/// （令牌 / PEM / 赋值 / DSN / query 凭据）的字符串不走本豁免。
fn is_complete_placeholder(value: &str) -> bool {
    let trimmed = value.trim();
    // 空串 / 纯空白沿用既有规则（FIX5 A' 断言不因收窄改为拒绝）。
    if trimmed.is_empty() {
        return true;
    }
    // 完整 [REDACTED:<classification>] 占位符：分类码恰为小写字母+下划线，
    // 排除「占位符标记 + 其他内容」混合串（如 "[REDACTED:x] tail]"）。
    if let Some(code) = trimmed
        .strip_prefix("[REDACTED:")
        .and_then(|rest| rest.strip_suffix(']'))
    {
        return !code.is_empty() && code.chars().all(|c| c.is_ascii_lowercase() || c == '_');
    }
    // 完整模板 / 环境引用：整个串恰为一个 ${...} / {{...}} 引用且内部不含
    // 花括号；"${X} 明文" / "{{a}} {{b}}" 等拼接混合形态不豁免。
    if let Some(inner) = trimmed
        .strip_prefix("${")
        .and_then(|rest| rest.strip_suffix('}'))
    {
        return !inner.is_empty() && !inner.contains(['{', '}']);
    }
    if let Some(inner) = trimmed
        .strip_prefix("{{")
        .and_then(|rest| rest.strip_suffix("}}"))
    {
        return !inner.contains(['{', '}']);
    }
    // 单 token 引用形态：整串无空白且不含花括号。
    if trimmed.starts_with(['$', '<', '%', '@'])
        && !trimmed.contains(char::is_whitespace)
        && !trimmed.contains(['{', '}'])
    {
        return true;
    }
    // 完整代码取值表达式：代码前缀起头且关键词之外无空白
    // （"process.env.PASSWORD" 豁免，"process.env.X 明文" 不豁免）。
    let lowered = trimmed.to_lowercase();
    for prefix in CODE_PREFIXES {
        if let Some(rest) = lowered.strip_prefix(prefix) {
            return !rest.contains(char::is_whitespace);
        }
    }
    // 显式占位词（整串全等，FIX6 敏感子树词表不含 password/secret）与
    // 纯 UUID（整串解析）。JSON 字符串叶视为已引用形态（quoted=true 语义），
    // 不适用裸词短串规则。
    if SENSITIVE_SUBTREE_PLACEHOLDER_WORDS
        .iter()
        .any(|p| lowered == *p)
    {
        return true;
    }
    uuid::Uuid::parse_str(trimmed).is_ok()
}

/// URL query 语义上下文下允许豁免的非凭据值形态（纯数字游标/订单号或纯 UUID）。
/// 仅用于 URL query 参数值，绝不用于普通文本赋值或 JSON 敏感字段。
fn is_url_query_exempt_value(value: &str) -> bool {
    !value.is_empty()
        && (value.bytes().all(|b| b.is_ascii_digit()) || uuid::Uuid::parse_str(value).is_ok())
}

/// 判定 `?` 之前的部分是否为合理的 URL 基底（`scheme://authority` 或以 `/` 开头的路径）。
fn is_url_base(base: &str) -> bool {
    if let Some((before_sep, rest)) = base.split_once("://") {
        let scheme = before_sep.rsplit_once('=').map_or(before_sep, |(_, s)| s);
        let mut chars = scheme.chars();
        let valid_scheme = matches!(chars.next(), Some(c) if c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        return valid_scheme && !rest.is_empty() && !rest.contains('#');
    }
    base.starts_with('/') && !base.contains('#') && !base.contains('=')
}

/// 判定 [`RE_ASSIGNMENT`] 的某次命中是否处于 URL query 参数的语义上下文中
/// （如 `https://api.example.com/items?token=…&page=2` 或 `/items?page=2&token=…`）。
///
/// 命中时返回参数键名切片；普通文本赋值 / JSON / 非 URL 语境一律返回 `None`。
fn url_query_assignment_key<'a>(
    content: &'a str,
    match_start: usize,
    value_start: usize,
    raw_value: &str,
) -> Option<&'a str> {
    if raw_value.starts_with(['"', '\'', '`']) {
        return None;
    }
    let key = content[match_start..value_start].strip_suffix('=')?;
    if key.is_empty()
        || key
            .bytes()
            .any(|b| b.is_ascii_whitespace() || matches!(b, b':' | b'"' | b'\'' | b'`'))
    {
        return None;
    }

    let before = &content[..match_start];
    let prev_byte = *before.as_bytes().last()?;
    if prev_byte != b'?' && prev_byte != b'&' {
        return None;
    }
    if prev_byte == b'&' && before.ends_with("&&") {
        return None;
    }

    let token_start = before
        .char_indices()
        .rev()
        .find(|&(_, c)| {
            !c.is_ascii_graphic()
                || matches!(
                    c,
                    '"' | '\'' | '`' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}' | ';' | ','
                )
        })
        .map_or(0, |(idx, c)| idx + c.len_utf8());
    let prefix = &content[token_start..match_start];

    let q_pos = prefix.find('?')?;
    let url_base = &prefix[..q_pos];
    let prior_query = &prefix[q_pos + 1..];
    if prior_query.contains('#') {
        return None;
    }

    is_url_base(url_base).then_some(key)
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
    for caps in query_regex().captures_iter(content) {
        let Some(value) = caps.get(1) else { continue };
        // 纯数字长串更像分页游标 / 订单号，不是凭据；纯 UUID（SSO 回跳等
        // 常见形态）同样不误报（高置信度纪律）。
        if is_url_query_exempt_value(value.as_str()) {
            continue;
        }
        findings.push(SecretFinding {
            kind: SecretKind::QueryToken,
            start: value.start(),
            end: value.end(),
        });
    }
    let assignment_re = assignment_regex();
    let mut pos = 0usize;
    while pos < content.len() {
        let Some(caps) = assignment_re.captures_at(content, pos) else {
            break;
        };
        let Some(full) = caps.get(0) else { break };
        let Some(value) = caps.get(1) else {
            pos = full.end();
            continue;
        };
        if let Some(key) =
            url_query_assignment_key(content, full.start(), value.start(), value.as_str())
        {
            // 在 URL query 语义上下文中，参数值以 `&` 或 `#` 结束，避免吞并后续参数；
            // cursor 仅推进到当前参数末尾，确保同一 URL 内后续参数仍被逐一检查。
            let rel_end = value.as_str().find(['&', '#']).unwrap_or(value.len());
            let param_end = value.start() + rel_end;
            let param_val = &content[value.start()..param_end];
            pos = param_end;

            if param_val.len() < 8 {
                continue;
            }
            // 仅对 URL query 中的 `token` 参数继承原 query 路径的纯数字/UUID 豁免
            // （分页游标 / SSO 回跳）；不放宽 `?password=` / `?secret=` / `?credential=`
            // 等既有赋值检测强度。UUID 仍由下方 `is_placeholder_value` 统一放行。
            if key.eq_ignore_ascii_case("token") && is_url_query_exempt_value(param_val) {
                continue;
            }
            if is_placeholder_value(param_val) {
                continue;
            }
            findings.push(SecretFinding {
                kind: SecretKind::PasswordAssignment,
                start: value.start(),
                end: param_end,
            });
        } else {
            pos = full.end();
            if is_placeholder_value(value.as_str()) {
                continue;
            }
            findings.push(SecretFinding {
                kind: SecretKind::PasswordAssignment,
                start: value.start(),
                end: value.end(),
            });
        }
    }
    for m in dsn_regex().find_iter(content) {
        findings.push(SecretFinding {
            kind: SecretKind::ConnectionStringCredentials,
            start: m.start(),
            end: m.end(),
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

/// 模板引用形态的**内部**内容（整串恰为一个 `${...}` / `{{...}}` 时）。
fn template_inner(trimmed: &str) -> Option<&str> {
    if let Some(inner) = trimmed
        .strip_prefix("${")
        .and_then(|rest| rest.strip_suffix('}'))
    {
        return Some(inner);
    }
    trimmed
        .strip_prefix("{{")
        .and_then(|rest| rest.strip_suffix("}}"))
}

/// 敏感子树模板体内的凭据赋值模式（PDO-03C-FIX6）：与 [`RE_ASSIGNMENT`]
/// 同键名白名单、同值形态，但**裸词与反引号值下限降到 1**——全局扫描器的
/// `{8,200}` 下限会让 `{{password=abc}}` 这类短字面值赋值根本匹配不到
/// （P1-8 绕过面之一）。本模式只服务于 [`has_literal_credential_assignment`]
/// 的敏感子树豁免判定，**不参与普通文本扫描**（全局阈值不变）。
///
/// SEC-01：键名白名单补齐通用 `token` 与 `credentials?`——此前仅
/// [`RE_ASSIGNMENT`] 与敏感 JSON 键白名单收录两者，`{{token=abc}}` /
/// `{{credentials=abc}}` 会借「完整模板」豁免同时逃逸 ingress 拒绝与
/// egress 遮蔽（裸值低于全局扫描 ≥8 下限，直接扫描也不命中）。
const RE_SENSITIVE_TEMPLATE_ASSIGNMENT: &str = concat!(
    r#"(?i)\b(?:pass(?:word|wd)?|pwd|secret(?:_key)?|client_secret|api[_-]?key|api[_-]?secret|"#,
    r#"access[_-]?token|auth[_-]?token|refresh[_-]?token|private[_-]?key|token|credentials?)\b[ \t]*["']?[ \t]*[:=][ \t]*"#,
    r#"("((?:[^"\\\n]|\\.)*)"|'((?:[^'\\\n]|\\.)*)'|`([^`\n]{1,200})`|([^\s"'`<>()\[\]{};]{1,200}))"#,
);

fn sensitive_template_assignment_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(RE_SENSITIVE_TEMPLATE_ASSIGNMENT).unwrap())
}

/// 文本中是否存在「显式凭据赋值 + 非占位符字面值」（PDO-03C-FIX5 / FIX6）。
///
/// 使用敏感子树专用模式（[`RE_SENSITIVE_TEMPLATE_ASSIGNMENT`]）而非扫描器
/// 赋值正则：值必须收窄为完整占位符才豁免——`{{password=actual-secret}}`
/// 这类把赋值伪装成模板的形态不算引用；`{{password=$DB_PASSWORD}}` 的赋值值
/// 仍是完整引用，不误判；`{{password=abc}}` 的**短字面值**赋值（FIX6）不因
/// 全局扫描器 ≥8 裸词下限而漏检。SEC-01 起 `{{token=abc}}` /
/// `{{credentials=abc}}` 的通用键名赋值同样命中。
fn has_literal_credential_assignment(text: &str) -> bool {
    for caps in sensitive_template_assignment_regex().captures_iter(text) {
        let Some(value) = caps.get(1) else { continue };
        let raw = value.as_str().trim();
        let inner = raw.trim_matches(['"', '\'', '`']).trim();
        if !is_complete_placeholder(inner) {
            return true;
        }
    }
    false
}

/// 敏感子树占位符豁免（PDO-03C-FIX5，ingress 与 egress 共用同一判定）。
///
/// 比 [`is_complete_placeholder`] 更窄：整串必须是完整占位符，**且**模板体内
/// 不得内嵌「显式凭据赋值 + 字面值」。后者不是引用而是伪装成模板的明文赋值
/// （`{{password=actual-secret}}`），不得借「完整模板」既逃逸 ingress 拒绝、
/// 又在 egress 原样保留。
///
/// FIX4 已验证的全部占位符形态（`${ENV_SECRET}` / `{{secret}}` /
/// `{{ secrets.db_password }}` / `[REDACTED:x]` / 代码取值表达式 / 占位词 /
/// UUID）判定结果不变；PDO-03C-FIX6 起短字面值**不再**属于占位符形态。
fn is_sensitive_subtree_placeholder_exempt(value: &str) -> bool {
    if !is_complete_placeholder(value) {
        return false;
    }
    match template_inner(value.trim()) {
        Some(inner) => !has_literal_credential_assignment(inner),
        None => true,
    }
}

/// 递归扫描 JSON 值中的所有字符串节点（含敏感键名对应的字面值及对象键名），
/// 返回命中清单（只含分类与节点内安全偏移，永不包含原文）。
///
/// 敏感键上下文沿 JSON 子树递归继承：祖先路径出现敏感键后，其下所有后代
/// 字符串叶（无论隔着数组、嵌套对象还是多层混合结构）均按敏感值检查。
/// 布尔值、数值、null 与 JSON 结构本身保持不变。
///
/// 敏感子树内无扫描命中的字符串叶只接受**完整占位符**豁免
/// （[`is_sensitive_subtree_placeholder_exempt`]，PDO-03C-FIX5）：模板标记
/// 作为子串出现（`"prefix ${X} 明文"`）不再豁免；完整引用内含可检测秘密
/// 仍由 [`scan`] 先行拒绝。
pub fn scan_json(value: &serde_json::Value) -> Vec<SecretFinding> {
    let mut findings = Vec::new();
    collect_json_findings(value, false, &mut findings);
    findings
}

/// 递归遍历的继承状态：`in_sensitive_subtree` 表示当前节点的祖先路径中
/// 已出现敏感键名（PDO-03C-FIX3）。显式状态而非直接父键名，
/// 避免数组/嵌套对象穿层丢失上下文。
fn collect_json_findings(
    value: &serde_json::Value,
    in_sensitive_subtree: bool,
    out: &mut Vec<SecretFinding>,
) {
    match value {
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
        serde_json::Value::String(s) => {
            let direct = scan(s);
            if !direct.is_empty() {
                out.extend(direct);
            } else if in_sensitive_subtree && !is_sensitive_subtree_placeholder_exempt(s) {
                out.push(SecretFinding {
                    kind: SecretKind::PasswordAssignment,
                    start: 0,
                    end: s.len(),
                });
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_json_findings(item, in_sensitive_subtree, out);
            }
        }
        serde_json::Value::Object(map) => {
            for (k, v) in map {
                out.extend(scan(k));
                let child_sensitive = in_sensitive_subtree || is_sensitive_json_key(k);
                collect_json_findings(v, child_sensitive, out);
            }
        }
    }
}

/// JSON ingress 拒绝判定：递归检查所有字符串值，命中即拒绝（只含分类码与安全偏移）。
pub fn reject_json(value: &serde_json::Value) -> Result<(), SecretGateError> {
    let findings = scan_json(value);
    if findings.is_empty() {
        Ok(())
    } else {
        Err(SecretGateError { findings })
    }
}

/// JSON egress 安全投影：递归遮蔽所有字符串值，严格保留对象结构、数组结构、数值与布尔值。
///
/// 敏感键上下文沿 JSON 子树递归继承（与 ingress `scan_json` 同一套语义）：
/// 祖先路径出现敏感键后，其下所有后代字符串叶在**单次调用内**整串遮蔽
/// （PDO-03C-FIX4）——含可检测令牌的混合串不再「只遮令牌、保留周边明文」，
/// 也不需要二次调用收敛；仅完整占位符 / 模板 / 引用形态
/// （[`is_sensitive_subtree_placeholder_exempt`]，PDO-03C-FIX5 收窄）原样保留。
/// 普通子树维持既有局部令牌遮蔽。
pub fn redact_json(value: &serde_json::Value) -> serde_json::Value {
    redact_json_value(value, false)
}

fn redact_json_value(value: &serde_json::Value, in_sensitive_subtree: bool) -> serde_json::Value {
    match value {
        serde_json::Value::Null => serde_json::Value::Null,
        serde_json::Value::Bool(b) => serde_json::Value::Bool(*b),
        serde_json::Value::Number(n) => serde_json::Value::Number(n.clone()),
        serde_json::Value::String(s) => {
            if in_sensitive_subtree {
                // PDO-03C-FIX4：敏感子树优先、单次完成——除完整占位符 /
                // 模板 / 引用形态外一律整串遮蔽（含 scan 命中的混合串，
                // 分类码采用稳定通用的 password_assignment，不按片段推断）。
                // PDO-03C-FIX5：豁免判定收窄为
                // [`is_sensitive_subtree_placeholder_exempt`]——模板体内含
                // 字面凭据赋值的「伪模板」同样整串遮蔽（FIX4 已断言的全部
                // 合法占位符形态不变）。
                if scan(s).is_empty() && is_sensitive_subtree_placeholder_exempt(s) {
                    serde_json::Value::String(s.clone())
                } else {
                    serde_json::Value::String(format!(
                        "[REDACTED:{}]",
                        SecretKind::PasswordAssignment.as_str()
                    ))
                }
            } else {
                // 普通子树维持既有局部令牌遮蔽（不做全局整串遮蔽）。
                let direct = scan(s);
                if !direct.is_empty() {
                    serde_json::Value::String(redact(s))
                } else {
                    serde_json::Value::String(s.clone())
                }
            }
        }
        serde_json::Value::Array(items) => serde_json::Value::Array(
            items
                .iter()
                .map(|item| redact_json_value(item, in_sensitive_subtree))
                .collect(),
        ),
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::with_capacity(map.len());
            for (k, v) in map {
                let safe_key = redact(k);
                let child_sensitive = in_sensitive_subtree || is_sensitive_json_key(k);
                out.insert(safe_key, redact_json_value(v, child_sensitive));
            }
            serde_json::Value::Object(out)
        }
    }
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
    fn generic_token_and_credential_assignments_detect_opaque_values() {
        // Opaque canaries deliberately have no vendor prefix or JWT structure.
        // Cover both a relatively short value and a longer value.
        let cases = [
            r#"token = "opaqueShort9""#,
            r#"credential: "opaqueCredentialCanaryValue123456789""#,
            r#"credentials = "opaquePluralCredentialCanary987654321""#,
        ];
        for case in cases {
            assert!(
                kinds(case).contains(&SecretKind::PasswordAssignment),
                "generic credential field must be detected: {case}"
            );
            let redacted = redact(case);
            assert!(
                !redacted.contains("opaque"),
                "redaction leaked canary: {redacted}"
            );
            assert!(
                redacted.contains("[REDACTED:password_assignment]"),
                "{redacted}"
            );
        }

        let short = serde_json::json!({"token": "opaqueShort9"});
        let long = serde_json::json!({"credential": "opaqueCredentialCanaryValue123456789"});
        for payload in [short, long] {
            assert!(
                reject_json(&payload).is_err(),
                "opaque credential JSON must be rejected"
            );
            let redacted = redact_json(&payload);
            assert!(!redacted.to_string().contains("opaque"), "{redacted}");
        }
    }

    #[test]
    fn url_query_numeric_and_uuid_exemptions_stay_scoped_to_url_query_context() {
        // 1 & 2: 纯数字分页游标 URL — ingress 放行、egress 不误脱敏。
        let cursor_urls = [
            "https://api.example.com/items?token=12345678901234567890&page=2",
            "https://api.example.com/items?page=2&token=12345678901234567890",
            "https://api.example.com/items?token=12345678901234567890",
            "/api/items?token=12345678901234567890&page=2",
        ];
        for url in cursor_urls {
            assert!(
                scan(url).is_empty(),
                "numeric cursor URL false positive: {url}"
            );
            assert!(
                reject(url).is_ok(),
                "numeric cursor URL must pass ingress: {url}"
            );
            assert_eq!(
                redact(url),
                url,
                "numeric cursor URL must not be redacted: {url}"
            );
        }

        // 3: URL query 中 UUID 值继续遵循原有豁免（含后续 query 参数形态）。
        let uuid_urls = [
            "https://sso.example.com/cb?token=6ba7b810-9dad-11d1-80b4-00c04fd430c8",
            "https://sso.example.com/cb?token=6ba7b810-9dad-11d1-80b4-00c04fd430c8&next=home",
            "https://sso.example.com/cb?state=ok&token=6ba7b810-9dad-11d1-80b4-00c04fd430c8",
        ];
        for url in uuid_urls {
            assert!(scan(url).is_empty(), "UUID query URL false positive: {url}");
            assert!(
                reject(url).is_ok(),
                "UUID query URL must pass ingress: {url}"
            );
            assert_eq!(
                redact(url),
                url,
                "UUID query URL must not be redacted: {url}"
            );
        }

        // 4: URL query 中非纯数字、非 UUID 的真实 token 仍被识别，且仅脱敏值不破坏后续参数。
        let real_long_query = "https://api.example.com/items?token=AbCdEfGh1234567890XyZ&page=2";
        assert!(
            kinds(real_long_query).contains(&SecretKind::QueryToken),
            "real query token must be detected as QueryToken"
        );
        assert!(reject(real_long_query).is_err());
        assert_eq!(
            redact(real_long_query),
            "https://api.example.com/items?token=[REDACTED:query_token]&page=2"
        );

        let real_short_query = "https://api.example.com/items?token=opaqueShort9&page=2";
        assert!(
            kinds(real_short_query).contains(&SecretKind::PasswordAssignment),
            "real shorter query token must still be detected"
        );
        assert!(reject(real_short_query).is_err());
        assert_eq!(
            redact(real_short_query),
            "https://api.example.com/items?token=[REDACTED:password_assignment]&page=2"
        );

        // 同一 URL 中前置豁免游标不得遮蔽后续真实凭据参数；非 `token` 凭据键（如
        // `password` / `credential`）即便在 URL query 中使用纯数字亦不放宽检测。
        let mixed_query =
            "https://api.example.com/items?token=12345678901234567890&credential=opaqueShort9&page=2";
        assert!(reject(mixed_query).is_err());
        assert_eq!(
            redact(mixed_query),
            "https://api.example.com/items?token=12345678901234567890&credential=[REDACTED:password_assignment]&page=2"
        );
        for non_cursor_query in [
            "https://api.example.com/items?password=12345678901234567890&page=2",
            "https://api.example.com/items?credential=12345678901234567890&page=2",
        ] {
            assert!(
                reject(non_cursor_query).is_err(),
                "non-token numeric query param must remain rejected: {non_cursor_query}"
            );
            let redacted = redact(non_cursor_query);
            assert!(
                !redacted.contains("12345678901234567890") && redacted.ends_with("&page=2"),
                "unexpected redaction for {non_cursor_query}: {redacted}"
            );
        }

        // 5: 普通文本中的 `token=12345678901234567890`（以及非 URL 伪造 `?`/`&` 前缀）
        //    仍按凭据赋值规则检测，不得享受 URL query 豁免。
        let plain_cases = [
            "token=12345678901234567890",
            "a=1&token=12345678901234567890",
            "what?token=12345678901234567890",
            "?token=12345678901234567890",
        ];
        for case in plain_cases {
            assert!(
                kinds(case).contains(&SecretKind::PasswordAssignment),
                "non-URL numeric token assignment must be detected: {case}"
            );
            assert!(reject(case).is_err(), "must reject non-URL token: {case}");
            let redacted = redact(case);
            assert!(
                !redacted.contains("12345678901234567890"),
                "redaction leaked numeric token: {redacted}"
            );
            assert!(
                redacted.contains("[REDACTED:password_assignment]"),
                "{redacted}"
            );
        }

        // 6 & 7: JSON 敏感字段中的纯数字 token / credential 不得获得豁免（结构化 JSON 与原始 JSON 文本均如此）。
        let json_token = serde_json::json!({"token": "12345678901234567890"});
        assert!(
            reject_json(&json_token).is_err(),
            "JSON numeric token must be rejected"
        );
        let redacted_json_token = redact_json(&json_token);
        assert!(
            !redacted_json_token
                .to_string()
                .contains("12345678901234567890"),
            "{redacted_json_token}"
        );
        assert_eq!(
            redacted_json_token["token"],
            serde_json::json!("[REDACTED:password_assignment]")
        );

        let json_cred = serde_json::json!({"credential": "12345678901234567890"});
        assert!(
            reject_json(&json_cred).is_err(),
            "JSON numeric credential must be rejected"
        );
        let redacted_json_cred = redact_json(&json_cred);
        assert!(
            !redacted_json_cred
                .to_string()
                .contains("12345678901234567890"),
            "{redacted_json_cred}"
        );
        assert_eq!(
            redacted_json_cred["credential"],
            serde_json::json!("[REDACTED:password_assignment]")
        );

        for raw_json in [
            r#"{"token":"12345678901234567890"}"#,
            r#"{"credential":"12345678901234567890"}"#,
        ] {
            assert!(
                reject(raw_json).is_err(),
                "raw JSON text numeric secret must be rejected: {raw_json}"
            );
            let redacted = redact(raw_json);
            assert!(
                !redacted.contains("12345678901234567890"),
                "raw JSON redaction leaked numeric secret: {redacted}"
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

    #[test]
    fn json_recursive_reject_and_redact_preserve_structure_and_types() {
        let gh_token = format!("{}{}", "ghp_", "JsonUnitCanary0123456789abcdefghIJ");
        let payload = serde_json::json!({
            "confirmed": true,
            "count": 42,
            "ratio": 3.5,
            "empty": null,
            "tags": [
                "普通标签",
                format!("prefix {CANARY_BEARER} suffix"),
                99,
                false
            ],
            "nested": {
                "deep": {
                    "note": format!("业务说明 {CANARY_JWT} 与 {gh_token} 与 {CANARY_DSN} 结束"),
                    "password": "JsonUnitCanaryPass99",
                    "flag": false
                }
            }
        });

        let err = reject_json(&payload).expect_err("contaminated JSON must be rejected");
        let rendered = error_text(&err);
        for needle in [
            "AbCdEf12345678901234567890",
            "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJVadQssw5c",
            "JsonUnitCanary0123456789abcdefghIJ",
            "s3cret-pw",
            "JsonUnitCanaryPass99",
        ] {
            assert!(!rendered.contains(needle), "error leaks secret: {rendered}");
        }
        assert!(rendered.contains("bearer_token"), "{rendered}");
        assert!(rendered.contains("jwt"), "{rendered}");
        assert!(rendered.contains("github_token"), "{rendered}");
        assert!(
            rendered.contains("connection_string_credentials"),
            "{rendered}"
        );
        assert!(rendered.contains("password_assignment"), "{rendered}");

        let redacted = redact_json(&payload);
        let serialized = redacted.to_string();
        for needle in [
            "AbCdEf12345678901234567890",
            "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJVadQssw5c",
            "JsonUnitCanary0123456789abcdefghIJ",
            "s3cret-pw",
            "JsonUnitCanaryPass99",
        ] {
            assert!(
                !serialized.contains(needle),
                "redacted JSON leaks secret: {serialized}"
            );
        }
        assert_eq!(redacted["confirmed"], serde_json::json!(true));
        assert_eq!(redacted["count"], serde_json::json!(42));
        assert_eq!(redacted["ratio"], serde_json::json!(3.5));
        assert_eq!(redacted["empty"], serde_json::Value::Null);
        assert_eq!(redacted["tags"][0], serde_json::json!("普通标签"));
        assert_eq!(
            redacted["tags"][1],
            serde_json::json!("prefix [REDACTED:bearer_token] suffix")
        );
        assert_eq!(redacted["tags"][2], serde_json::json!(99));
        assert_eq!(redacted["tags"][3], serde_json::json!(false));
        assert_eq!(redacted["nested"]["deep"]["flag"], serde_json::json!(false));
        assert_eq!(
            redacted["nested"]["deep"]["password"],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        let note = redacted["nested"]["deep"]["note"].as_str().unwrap();
        assert!(note.contains("业务说明"), "{note}");
        assert!(note.contains("结束"), "{note}");
        assert!(note.contains("[REDACTED:jwt]"), "{note}");
        assert!(note.contains("[REDACTED:github_token]"), "{note}");
        assert!(
            note.contains("[REDACTED:connection_string_credentials]"),
            "{note}"
        );
        assert!(
            scan_json(&redacted).is_empty(),
            "redacted JSON must be clean"
        );
    }

    #[test]
    fn json_ordinary_payload_does_not_false_positive() {
        let clean = serde_json::json!({
            "confirmed": true,
            "comment": "按方案 A 执行，引用 550e8400-e29b-41d4-a716-446655440000",
            "password": "changeme",
            "api_key": "${API_KEY}",
            "password_policy": "至少 12 位混合字符",
            "items": ["safe", 1, false, null]
        });
        assert!(reject_json(&clean).is_ok());
        assert_eq!(redact_json(&clean), clean);
    }

    // ── PDO-03C-FIX3（P1-5）：敏感键上下文沿 JSON 子树递归继承 ─────────────────

    /// A：敏感键下的数组——数组元素不得丢失敏感上下文。
    #[test]
    fn json_sensitive_key_array_strings_are_inherited_sensitive() {
        let first = "OrdinarySubtreeValue01";
        let second = "AnotherSubtreeValue02";
        let payload = serde_json::json!({
            "password": [first, second]
        });

        // ingress：数组元素继承敏感键上下文 → 整体拒绝，错误零原文。
        let err = reject_json(&payload).expect_err("array under sensitive key must be rejected");
        let rendered = error_text(&err);
        assert!(rendered.contains("password_assignment"), "{rendered}");
        assert!(!rendered.contains(first), "error leaks canary: {rendered}");
        assert!(!rendered.contains(second), "error leaks canary: {rendered}");

        // egress：两个字符串均整串遮蔽，数组结构与元素数量不变。
        let redacted = redact_json(&payload);
        let items = redacted["password"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(
            items[1],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert!(scan_json(&redacted).is_empty());
    }

    /// B：敏感键下的嵌套对象——多层后代字符串全部遮蔽，嵌套结构保留。
    #[test]
    fn json_sensitive_key_nested_objects_are_inherited_sensitive() {
        let value_secret = "NestedSubtreeSecret03";
        let deep_secret = "DeepSubtreeSecret004";
        let payload = serde_json::json!({
            "api_key": {
                "value": value_secret,
                "metadata": {
                    "description": deep_secret
                }
            }
        });

        let err =
            reject_json(&payload).expect_err("nested object under sensitive key must be rejected");
        let rendered = error_text(&err);
        assert!(
            !rendered.contains(value_secret),
            "error leaks canary: {rendered}"
        );
        assert!(
            !rendered.contains(deep_secret),
            "error leaks canary: {rendered}"
        );

        let redacted = redact_json(&payload);
        assert_eq!(
            redacted["api_key"]["value"],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(
            redacted["api_key"]["metadata"]["description"],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        // 嵌套结构保留。
        assert!(redacted["api_key"]["metadata"].is_object());
        assert!(scan_json(&redacted).is_empty());
    }

    /// C：混合数组与对象 ≥ 三层嵌套——继承入口只用白名单敏感键 `password`
    /// （`credentials` 不在白名单，仅作普通容器）；非敏感业务字段与 JSON 类型不动。
    #[test]
    fn json_sensitive_key_mixed_arrays_and_objects_inherit_deeply() {
        let secret_one = "MixedSubtreeSecret10";
        let secret_two = "MixedSubtreeSecret20";
        let payload = serde_json::json!({
            "credentials": {
                "password": [
                    {
                        "items": [
                            secret_one,
                            {"value": secret_two}
                        ]
                    }
                ]
            },
            "business_note": "ordinary business text",
            "confirmed": true,
            "count": 42,
            "empty": null
        });

        let err = reject_json(&payload).expect_err("deep mixed subtree must be rejected");
        let rendered = error_text(&err);
        assert!(
            !rendered.contains(secret_one) && !rendered.contains(secret_two),
            "error leaks canary: {rendered}"
        );

        let redacted = redact_json(&payload);
        let items = redacted["credentials"]["password"][0]["items"]
            .as_array()
            .unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(
            items[1]["value"],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        // 非敏感业务字段与 JSON 类型原样保留。
        assert_eq!(
            redacted["business_note"],
            serde_json::json!("ordinary business text")
        );
        assert_eq!(redacted["confirmed"], serde_json::json!(true));
        assert_eq!(redacted["count"], serde_json::json!(42));
        assert_eq!(redacted["empty"], serde_json::Value::Null);
        assert!(scan_json(&redacted).is_empty());
    }

    /// D：普通非敏感数组不误报——UUID / 普通文本 / 占位符 / 模板变量保持现有行为；
    /// 敏感键下的数组元素中占位符与模板变量同样保持既有误报过滤规则。
    #[test]
    fn json_ordinary_arrays_and_placeholder_leaves_stay_clean() {
        let payload = serde_json::json!({
            "records": [
                "550e8400-e29b-41d4-a716-446655440000",
                "ordinary business note with no secret",
                "${ENV_TEMPLATE_VAR}",
                "changeme",
                7,
                false,
                null
            ],
            "password": ["${DB_PASSWORD}", "{{ secrets.db_password }}"]
        });
        assert!(reject_json(&payload).is_ok());
        assert_eq!(redact_json(&payload), payload);
    }

    /// E：幂等性——redact_json 输出再执行结果不变、无重复遮蔽标记、
    /// scan_json 对已遮蔽结果不再报告命中；敏感键下混合文本首轮即整串收敛
    /// 为零原文（PDO-03C-FIX4 重新定义，原「首轮局部遮蔽令牌、二轮收敛」
    /// 行为废止，见报告 §12）。
    #[test]
    fn json_redact_is_idempotent_and_scan_clean_on_output() {
        // ghp 令牌为运行期拼接的假密钥（GitHub push protection 纪律）。
        let token_body = "RedactE2eCanary0123456789abcdefghIJ";
        let token = format!("{}{}", "ghp_", token_body);
        let pass_one = "IdempotentSubtreePass01";
        let pass_two = "IdempotentSubtreePass02";
        let payload = serde_json::json!({
            "password": [
                pass_one,
                {"access_token": token}
            ],
            "api_key": {"metadata": {"note": pass_two}}
        });

        let once = redact_json(&payload);
        let once_text = once.to_string();
        assert!(
            !once_text.contains(token_body)
                && !once_text.contains(pass_one)
                && !once_text.contains(pass_two),
            "redacted JSON leaks canary: {once_text}"
        );
        // 整串遮蔽恰为单个占位符（无嵌套/重复标记）；敏感子树内纯令牌串
        // 同样整串遮蔽为通用 password_assignment 占位符（FIX4）。
        assert_eq!(
            once["password"][0],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(
            once["password"][1]["access_token"],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(
            once["api_key"]["metadata"]["note"],
            serde_json::json!("[REDACTED:password_assignment]")
        );

        // 二次执行结果不变，scan 对输出不再报告原有秘密。
        let twice = redact_json(&once);
        assert_eq!(twice, once, "redact_json must be idempotent");
        assert!(
            scan_json(&once).is_empty(),
            "redacted output must scan clean"
        );
        assert!(scan_json(&twice).is_empty());

        // 敏感键下长字符串内嵌令牌（PDO-03C-FIX4）：首轮即整串遮蔽为单个
        // password_assignment 占位符，不再保留周边业务文本，此后稳定——
        // 绝不残留原文、绝不产生嵌套标记。
        let mixed = serde_json::json!({
            "password": format!("前缀 {token} 后缀")
        });
        let m1 = redact_json(&mixed);
        let m1_text = m1.to_string();
        assert!(!m1_text.contains(token_body), "{m1_text}");
        assert!(!m1_text.contains("前缀"), "{m1_text}");
        assert!(!m1_text.contains("后缀"), "{m1_text}");
        assert_eq!(
            m1["password"],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        let m2 = redact_json(&m1);
        assert_eq!(m2, m1, "second pass must be stable");
        let m3 = redact_json(&m2);
        assert_eq!(m3, m2, "second pass must be stable");
        assert!(!m3.to_string().contains(token_body));
        assert!(scan_json(&m3).is_empty());
    }

    // ── PDO-03C-FIX4（P1）：敏感子树单次 egress 完整遮蔽 ─────────────────────

    /// canary 零残留断言助手：序列化文本中不得出现任何 canary 片段。
    #[track_caller]
    fn assert_canaries_absent(text: &str, canaries: &[&str]) {
        for canary in canaries {
            assert!(
                !text.contains(canary),
                "redacted output leaked `{canary}`: {text}"
            );
        }
    }

    /// A：敏感子树混合字符串——第一次 redact_json 后整串替换，任何原始
    /// 片段（秘密 / 令牌 / 业务文本）都不残留。
    #[test]
    fn fix4_sensitive_subtree_mixed_string_fully_redacted_on_first_pass() {
        let payload = serde_json::json!({
            "password": "private-canary-A ghp_TOKEN business-note-canary-B"
        });

        let once = redact_json(&payload);
        let once_text = once.to_string();
        assert_canaries_absent(
            &once_text,
            &["private-canary-A", "ghp_TOKEN", "business-note-canary-B"],
        );
        assert_eq!(
            once["password"],
            serde_json::json!("[REDACTED:password_assignment]")
        );

        // G（单次安全 + 幂等分别断言）：第一次调用本身已安全，二次结果不变。
        let twice = redact_json(&once);
        assert_eq!(once, twice, "redact_json must be idempotent");
        assert!(scan_json(&once).is_empty());
        assert!(scan_json(&twice).is_empty());
    }

    /// B：敏感子树多令牌混合——两种以上可识别令牌且前后均有普通文本，
    /// 首轮后不留任何原始片段（令牌为运行期拼接的假密钥）。
    #[test]
    fn fix4_sensitive_subtree_multi_token_mixed_string_fully_redacted() {
        let gh = format!("{}{}", "ghp_", "Fix4MultiCanary0123456789abcdefghIJ");
        let payload = serde_json::json!({
            "api_key": format!("前缀 {gh} 中段 {CANARY_AWS} 尾段 {CANARY_BEARER} 结束")
        });

        let once = redact_json(&payload);
        let once_text = once.to_string();
        assert_canaries_absent(
            &once_text,
            &[
                "Fix4MultiCanary",
                CANARY_AWS,
                "AbCdEf12345678901234567890",
                "ghp_",
                "前缀",
                "中段",
                "尾段",
                "结束",
            ],
        );
        assert_eq!(
            once["api_key"],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        let twice = redact_json(&once);
        assert_eq!(once, twice);
        assert!(scan_json(&once).is_empty());
    }

    /// C：敏感键下数组混合字符串——数组元素与嵌套对象后代的混合串首轮
    /// 全部整串遮蔽，数组长度、元素类型与结构保留。
    #[test]
    fn fix4_sensitive_subtree_array_mixed_strings_fully_redacted() {
        let payload = serde_json::json!({
            "password": [
                "private-canary-A ghp_TOKEN suffix-canary-B",
                {"memo": "nested-canary-C Bearer TOKEN"}
            ]
        });

        let once = redact_json(&payload);
        let once_text = once.to_string();
        assert_canaries_absent(
            &once_text,
            &[
                "private-canary-A",
                "ghp_TOKEN",
                "suffix-canary-B",
                "nested-canary-C",
                "Bearer TOKEN",
            ],
        );
        let items = once["password"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(
            items[1]["memo"],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        // H：结构保留——嵌套对象键名与键数不变。
        assert!(items[1].is_object());
        assert_eq!(items[1].as_object().unwrap().len(), 1);
        let twice = redact_json(&once);
        assert_eq!(once, twice);
        assert!(scan_json(&once).is_empty());
    }

    /// D：敏感子树下的占位符——完整已遮蔽占位符 / `${...}` / `{{...}}`
    /// 单独出现保持稳定；占位符标记与其他明文混合（含首尾混合与尾部
    /// `]` 陷阱形态）不得绕过整串遮蔽。
    #[test]
    fn fix4_sensitive_subtree_complete_placeholders_kept_and_mixtures_redacted() {
        let payload = serde_json::json!({
            "password": [
                "[REDACTED:password_assignment]",
                "[REDACTED:github_token]",
                "${ENV_SECRET}",
                "{{secret}}",
                "[REDACTED:password_assignment] mixed-canary-M1",
                "${ENV_SECRET} mixed-canary-M2",
                "{{secret}} mixed-canary-M3",
                "mixed-canary-M4 [REDACTED:password_assignment]",
                "[REDACTED:password_assignment] tail]"
            ]
        });

        let once = redact_json(&payload);
        let items = once["password"].as_array().unwrap();
        assert_eq!(items.len(), 9);
        // 完整占位符 / 模板引用按现有规则原样保留。
        assert_eq!(
            items[0],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(items[1], serde_json::json!("[REDACTED:github_token]"));
        assert_eq!(items[2], serde_json::json!("${ENV_SECRET}"));
        assert_eq!(items[3], serde_json::json!("{{secret}}"));
        // 混合串（标记 + 明文，含尾部 `]` 陷阱）全部整串遮蔽。
        for item in items.iter().skip(4) {
            assert_eq!(
                item,
                &serde_json::json!("[REDACTED:password_assignment]"),
                "{item}"
            );
        }
        let once_text = once.to_string();
        assert_canaries_absent(
            &once_text,
            &[
                "mixed-canary-M1",
                "mixed-canary-M2",
                "mixed-canary-M3",
                "mixed-canary-M4",
                "tail]",
            ],
        );
        let twice = redact_json(&once);
        assert_eq!(once, twice);
        assert!(scan_json(&once).is_empty());
    }

    /// E：普通字段行为不回退——普通字段仍局部遮蔽令牌、普通文本保留；
    /// 无可识别令牌的普通混合文本原样通过（不全局整串遮蔽）。
    #[test]
    fn fix4_ordinary_fields_keep_local_token_redaction() {
        let gh = format!("{}{}", "ghp_", "Fix4OrdCanary0123456789abcdefghIJ");
        let payload = serde_json::json!({
            "business_note": format!("normal-before {gh} normal-after")
        });

        let once = redact_json(&payload);
        assert_eq!(
            once["business_note"],
            serde_json::json!("normal-before [REDACTED:github_token] normal-after")
        );
        let twice = redact_json(&once);
        assert_eq!(once, twice);

        // 无可识别令牌的普通字段文本原样保留。
        let plain = serde_json::json!({
            "business_note": "normal text ghp_TOKEN normal suffix"
        });
        assert_eq!(redact_json(&plain), plain);
    }

    /// F：多层继承（对象→数组→对象→数组→字符串）——全部敏感后代混合串
    /// 首轮整串遮蔽，深层结构与数字/布尔/null 类型保留。
    #[test]
    fn fix4_sensitive_subtree_deeply_nested_mixed_leaves_fully_redacted() {
        let payload = serde_json::json!({
            "password": {
                "level1": [
                    {
                        "level2": [
                            "leaf-canary-F1 ghp_TOKEN leaf-canary-F2",
                            {"deep": ["leaf-canary-F3", 7, true, null]}
                        ]
                    }
                ]
            },
            "business_note": "保留普通业务说明"
        });

        let once = redact_json(&payload);
        let once_text = once.to_string();
        assert_canaries_absent(
            &once_text,
            &[
                "leaf-canary-F1",
                "leaf-canary-F2",
                "leaf-canary-F3",
                "ghp_TOKEN",
            ],
        );
        assert_eq!(once["business_note"], serde_json::json!("保留普通业务说明"));
        let level2 = once["password"]["level1"][0]["level2"].as_array().unwrap();
        assert_eq!(level2.len(), 2);
        assert_eq!(
            level2[0],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(
            level2[1]["deep"][0],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(level2[1]["deep"][1], serde_json::json!(7));
        assert_eq!(level2[1]["deep"][2], serde_json::json!(true));
        assert_eq!(level2[1]["deep"][3], serde_json::Value::Null);
        let twice = redact_json(&once);
        assert_eq!(once, twice);
        assert!(scan_json(&once).is_empty());
    }

    /// G：单次安全性与幂等性分别断言——第一次调用的输出本身必须零 canary
    /// （不得依赖二次调用兜底），且 redact_json(&redact_json(v)) == redact_json(v)。
    #[test]
    fn fix4_single_pass_security_and_idempotence_are_separately_asserted() {
        let gh = format!("{}{}", "ghp_", "Fix4OnceCanary0123456789abcdefghIJ");
        let input = serde_json::json!({
            "password": [
                format!("once-canary {gh} twice-canary"),
                {"api_key": {"nested": "deep-canary"}}
            ]
        });
        let canaries = [
            "once-canary",
            "twice-canary",
            "deep-canary",
            "Fix4OnceCanary",
        ];

        // 第一次调用即安全（AC-1/AC-2）。
        let once = redact_json(&input);
        let once_text = once.to_string();
        assert_canaries_absent(&once_text, &canaries);
        assert_eq!(
            once["password"][0],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(
            once["password"][1]["api_key"]["nested"],
            serde_json::json!("[REDACTED:password_assignment]")
        );

        // 幂等是独立断言（AC-6），不替代第一次调用的安全性。
        let twice = redact_json(&once);
        assert_eq!(once, twice, "redact_json must be idempotent");
        assert!(scan_json(&once).is_empty());
        assert!(scan_json(&twice).is_empty());
    }

    /// H：结构与类型保留——对象键名、数组长度与顺序、Number / Bool / Null
    /// 全部不变；仅敏感子树内的字符串叶被整串替换。
    #[test]
    fn fix4_structure_and_types_preserved_under_sensitive_subtrees() {
        let payload = serde_json::json!({
            "password": [
                {"keep-key": 1, "b": false},
                [2.5, null, true, "sensitive-canary-H"]
            ],
            "count": 42,
            "flag": true,
            "empty": null
        });

        let once = redact_json(&payload);
        let arr = once["password"].as_array().unwrap();
        assert_eq!(arr.len(), 2);
        let obj = arr[0].as_object().unwrap();
        assert_eq!(obj.len(), 2);
        assert!(obj.contains_key("keep-key") && obj.contains_key("b"));
        assert_eq!(arr[0]["keep-key"], serde_json::json!(1));
        assert_eq!(arr[0]["b"], serde_json::json!(false));
        let inner = arr[1].as_array().unwrap();
        assert_eq!(inner.len(), 4);
        assert_eq!(inner[0], serde_json::json!(2.5));
        assert_eq!(inner[1], serde_json::Value::Null);
        assert_eq!(inner[2], serde_json::json!(true));
        assert_eq!(
            inner[3],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(once["count"], serde_json::json!(42));
        assert_eq!(once["flag"], serde_json::json!(true));
        assert_eq!(once["empty"], serde_json::Value::Null);
        let once_text = once.to_string();
        assert_canaries_absent(&once_text, &["sensitive-canary-H"]);
        let twice = redact_json(&once);
        assert_eq!(once, twice);
        assert!(scan_json(&once).is_empty());
    }

    // ── PDO-03C-FIX5（P1）：Ingress 完整占位符校验与混合模板拒绝 ─────────────

    /// 敏感子树单叶拒绝的固定错误文案：只有稳定分类码 + 计数 + 首个安全偏移，
    /// 结构上不可能携带命中原文。
    const SENSITIVE_LEAF_ERROR: &str =
        "content rejected by secret gate (password_assignment, 1 finding(s), first at byte offset 0)";

    /// 断言敏感子树字符串被 ingress 拒绝，且错误通道（Display / Debug）零原文。
    #[track_caller]
    fn assert_sensitive_leaf_rejected(label: &str, payload: serde_json::Value, canaries: &[&str]) {
        let err = reject_json(&payload).expect_err(label);
        assert_eq!(
            err.findings.len(),
            1,
            "{label}: exactly one sensitive-leaf finding expected"
        );
        let rendered = err.to_string();
        assert_eq!(rendered, SENSITIVE_LEAF_ERROR, "{label}");
        let debug = format!("{err:?}");
        for canary in canaries {
            assert!(
                !rendered.contains(canary),
                "{label}: error leaked `{canary}`"
            );
            assert!(!debug.contains(canary), "{label}: debug leaked `{canary}`");
        }
    }

    /// A：完整占位符（以代码既有语法为准）在敏感键下仍通过 ingress，
    /// 且 egress 原样保留（FIX4 保证不回退）。
    #[test]
    fn fix5_complete_placeholders_under_sensitive_keys_still_pass() {
        let payload = serde_json::json!({
            "password": [
                "${ENV_SECRET}",
                "{{secret}}",
                "${ DB_PASSWORD }",
                "{{ secrets.db_password }}",
                "[REDACTED:password_assignment]",
                "[REDACTED:github_token]",
                "process.env.PASSWORD",
                "os.environ[\"DB_PASSWORD\"]",
                "changeme",
                "550e8400-e29b-41d4-a716-446655440000",
                "",
                "   "
            ],
            "api_key": "${API_KEY}"
        });

        // 完整占位符不因 FIX5 被误拒。
        assert!(
            reject_json(&payload).is_ok(),
            "complete placeholders must still pass"
        );
        // egress：完整占位符 / 模板 / 引用保持原样（FIX4 D 的既有断言）。
        assert_eq!(redact_json(&payload), payload);
    }

    /// A'：空串 / 纯空白叶沿用既有规则（不因 FIX5 改为拒绝）。
    #[test]
    fn fix5_empty_and_whitespace_leaves_follow_existing_rules() {
        let payload = serde_json::json!({ "password": ["", "   ", "\n\t"] });
        assert!(reject_json(&payload).is_ok());
        assert_eq!(redact_json(&payload), payload);
    }

    /// B：模板标记 + 普通文本混合——不再借 `contains("${")` / `contains("{{")`
    /// 授予豁免；空白、前后缀、换行、多引用拼接同样不豁免。
    #[test]
    fn fix5_mixed_template_and_plaintext_under_sensitive_key_rejected() {
        let cases: [(&str, &str); 15] = [
            ("prefix_suffix", "prefix ${ENV_SECRET} suffix"),
            ("prefix_plain_tail", "${ENV_SECRET} actual-secret-tail"),
            ("mustache_prefix", "prefix {{secret}} suffix"),
            ("mustache_plain_tail", "{{secret}} actual-secret-tail"),
            (
                "redacted_marker_tail",
                "[REDACTED:password_assignment] actual-secret",
            ),
            (
                "redacted_marker_prefix",
                "prefix [REDACTED:password_assignment]",
            ),
            ("two_env_refs", "${ENV_SECRET}${OTHER_SECRET}"),
            ("mixed_two_forms", "${ENV_SECRET} and {{secret}}"),
            ("padded_spaces", "  ${ENV_SECRET}  actual-secret  "),
            ("newlines", "\n${ENV_SECRET}\nactual-secret\n"),
            ("tab_separated", "${ENV_SECRET}\tactual-secret"),
            (
                "code_prefix_plus_text",
                "process.env.DB_PASSWORD actual-secret-tail",
            ),
            ("var_plus_text", "$DB_PASSWORD actual-secret-tail"),
            ("angle_plus_text", "<your-password-here> actual-secret-tail"),
            ("mustache_trailing_tail", "{{secret}} suffix-canary-B7"),
        ];

        for (label, value) in cases {
            let payload = serde_json::json!({ "password": value });
            assert_sensitive_leaf_rejected(label, payload, &[value, "actual-secret"]);
        }
    }

    /// C：模板内部含可检测秘密——完整占位符形态不构成豁免理由。
    /// 令牌 / DSN / 赋值均为安全测试假值（运行期拼接，避免 push protection）。
    #[test]
    fn fix5_templates_containing_detectable_secrets_are_rejected() {
        let bearer_body = "AbCdEf12345678901234567890";
        let dsn_pw = "Fix5DsnPwCanary77";
        let gh = format!("{}{}", "ghp_", "Fix5InTemplate0123456789abcdefg");

        let cases: Vec<(&str, String, &str)> = vec![
            (
                "dsn_inside_template",
                format!("${{postgres://svc:{dsn_pw}@127.0.0.1:5432/app}}"),
                "connection_string_credentials",
            ),
            (
                "bearer_inside_template",
                format!("${{Bearer {bearer_body}}}"),
                "bearer_token",
            ),
            (
                "github_token_inside_template",
                format!("{{{{{gh}}}}}"),
                "github_token",
            ),
            (
                "assignment_inside_template_literal",
                "{{password=actual-secret}}".to_string(),
                "password_assignment",
            ),
            (
                "assignment_inside_template_digits",
                "{{password=actual-secret-9f8e7d6c5b4a}}".to_string(),
                "password_assignment",
            ),
        ];

        for (label, value, expected_kind) in cases {
            let payload = serde_json::json!({ "password": value });
            let err = reject_json(&payload).expect_err(label);
            let rendered = err.to_string();
            assert!(
                rendered.contains(expected_kind),
                "{label}: missing classification {expected_kind} in {rendered}"
            );
            let debug = format!("{err:?}");
            for canary in [bearer_body, dsn_pw, "actual-secret", "Fix5InTemplate"] {
                assert!(
                    !rendered.contains(canary),
                    "{label}: error leaked `{canary}`"
                );
                assert!(!debug.contains(canary), "{label}: debug leaked `{canary}`");
            }
        }
    }

    /// D：敏感上下文递归传播——敏感键 → 字符串 / 数组 / 对象 /
    /// 数组→对象→数组 / 后代普通字段，混合模板内容一律拒绝。
    #[test]
    fn fix5_sensitive_context_inherits_through_arrays_and_objects() {
        let mixed = "prefix ${ENV_SECRET} actual-secret-tail";
        let cases: [(&str, serde_json::Value); 6] = [
            ("direct_string", serde_json::json!({ "password": mixed })),
            ("array_string", serde_json::json!({ "password": [mixed] })),
            (
                "object_string",
                serde_json::json!({ "password": { "memo": mixed } }),
            ),
            (
                "array_object_array",
                serde_json::json!({ "password": [ { "level": [mixed] } ] }),
            ),
            (
                "descendant_ordinary_field",
                serde_json::json!({ "password": { "metadata": { "comment": mixed } } }),
            ),
            (
                "nested_sensitive_key",
                serde_json::json!({ "wrapper": { "password": [ { "note": mixed } ] } }),
            ),
        ];

        for (label, payload) in cases {
            assert_sensitive_leaf_rejected(label, payload, &["actual-secret-tail", "ENV_SECRET"]);
        }
    }

    /// E：普通非敏感字段行为不回退——模板文本不禁用、令牌仍局部遮蔽、
    /// 业务文本原样通过。
    #[test]
    fn fix5_ordinary_fields_keep_existing_behavior() {
        // 合法模板 / 代码引用 / 业务文本：ingress 通过、egress 原样。
        let ordinary = serde_json::json!({
            "template": "Hello ${NAME}, welcome to {{project}}",
            "note": "${ENV_SECRET} 与普通说明文本共存",
            "code": "const password = process.env.PASSWORD;",
            "policy": "密码策略至少 12 位",
        });
        assert!(reject_json(&ordinary).is_ok());
        assert_eq!(redact_json(&ordinary), ordinary);

        // 普通字段中的令牌：ingress 仍按既有规则拒绝，egress 仍局部遮蔽。
        let gh = format!("{}{}", "ghp_", "Fix5OrdCanary0123456789abcdefg");
        let note = serde_json::json!({ "business_note": format!("before {gh} after") });
        let err = reject_json(&note).expect_err("ordinary-field token still rejected");
        assert!(err.to_string().contains("github_token"), "{err}");
        let once = redact_json(&note);
        assert_eq!(
            once["business_note"],
            serde_json::json!("before [REDACTED:github_token] after")
        );
        let twice = redact_json(&once);
        assert_eq!(once, twice);
    }

    /// F：egress 回归——FIX4 全部保证保持：混合模板串首轮整串遮蔽、
    /// 完整占位符保留、普通字段局部遮蔽、JSON 结构保持、幂等。
    #[test]
    fn fix5_egress_fix4_guarantees_are_unchanged() {
        let gh = format!("{}{}", "ghp_", "Fix5EgressCanary0123456789abcdefg");
        let payload = serde_json::json!({
            "password": [
                "prefix ${ENV_SECRET} actual-secret-tail",
                "${ENV_SECRET}",
                "{{secret}}",
                "[REDACTED:password_assignment]",
                format!("token {gh} tail")
            ],
            "business_note": format!("before {gh} after"),
            "count": 3,
            "flag": false,
            "empty": null
        });

        let once = redact_json(&payload);
        let items = once["password"].as_array().unwrap();
        assert_eq!(items.len(), 5);
        // 混合模板串首轮整串遮蔽（含普通文本，零残留）。
        assert_eq!(
            items[0],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        // 完整占位符 / 模板 / 已遮蔽标记原样保留。
        assert_eq!(items[1], serde_json::json!("${ENV_SECRET}"));
        assert_eq!(items[2], serde_json::json!("{{secret}}"));
        assert_eq!(
            items[3],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(
            items[4],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        // 普通字段局部令牌遮蔽不变。
        assert_eq!(
            once["business_note"],
            serde_json::json!("before [REDACTED:github_token] after")
        );
        // 类型与结构保持。
        assert_eq!(once["count"], serde_json::json!(3));
        assert_eq!(once["flag"], serde_json::json!(false));
        assert_eq!(once["empty"], serde_json::Value::Null);
        let once_text = once.to_string();
        for canary in ["actual-secret-tail", "Fix5EgressCanary", "prefix "] {
            assert!(
                !once_text.contains(canary),
                "leaked `{canary}`: {once_text}"
            );
        }
        // 幂等 + 输出 scan 干净。
        assert_eq!(redact_json(&once), once, "redact_json must be idempotent");
        assert!(scan_json(&once).is_empty());
    }

    /// F'：egress 对「伪模板 + 字面凭据赋值」不再原样保留（与 ingress 同源判定；
    /// FIX4 已断言的全部合法占位符形态保持不变）。
    #[test]
    fn fix5_egress_masks_disguised_assignment_template() {
        let payload = serde_json::json!({
            "password": [
                "{{password=actual-secret}}",
                "{{password=actual-secret-9f8e7d6c5b4a}}"
            ]
        });
        let once = redact_json(&payload);
        let items = once["password"].as_array().unwrap();
        assert_eq!(
            items[0],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(
            items[1],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert!(!once.to_string().contains("actual-secret"));
        assert_eq!(redact_json(&once), once);
    }

    /// G：错误安全——拒绝错误只含分类码与偏移，Display / Debug 均零原文，
    /// findings 结构无内容字段。
    #[test]
    fn fix5_rejection_error_carries_no_original_content() {
        let canary = "mixcanaryA9z8y7";
        let value = format!("prefix ${{ENV_SECRET}} {canary}");
        let payload = serde_json::json!({ "password": value });

        let err = reject_json(&payload).expect_err("mixed template must be rejected");
        assert_eq!(err.to_string(), SENSITIVE_LEAF_ERROR);
        assert_eq!(err.findings.len(), 1);
        assert_eq!(err.findings[0].kind, SecretKind::PasswordAssignment);
        assert_eq!(err.findings[0].start, 0);
        assert_eq!(
            err.findings[0].end,
            payload["password"].as_str().unwrap().len()
        );

        let debug = format!("{err:?}");
        for text in [err.to_string(), debug] {
            for needle in [canary, "prefix", "ENV_SECRET", "password="] {
                assert!(!text.contains(needle), "error leaks `{needle}`: {text}");
            }
        }
        // 错误文本长度固定，不含请求体 / 字段值回显。
        assert!(err.to_string().len() < 160, "error must stay compact");
    }

    // ── PDO-03C-FIX6（P1-8）：敏感子树短字面值不再豁免 ─────────────────────

    /// A：短字面值在敏感键下一律拒绝——字符串长度短不代表它是占位符
    /// （含恰好落在占位词表中的 `secret` / `password` 凭据命名词）。
    /// Egress 整串遮蔽、幂等、输出扫描干净。
    #[test]
    fn fix6_short_literals_under_sensitive_key_are_rejected() {
        let cases = [
            "abc", "abcde", "12345", "admin", "secret", "abc123", "password",
        ];
        for value in cases {
            let payload = serde_json::json!({ "password": value });
            // `password` / `secret` 是稳定错误文案（"...secret gate..." /
            // "...password_assignment..."）的子串，泄漏断言会与之碰撞；
            // Display 恰等 SENSITIVE_LEAF_ERROR 已结构性保证零原文，
            // 故这两个值不传子串 canary。
            let canaries: &[&str] = if matches!(value, "password" | "secret") {
                &[]
            } else {
                &[value]
            };
            assert_sensitive_leaf_rejected(
                &format!("short_literal:{value}"),
                payload.clone(),
                canaries,
            );

            // Egress：整串遮蔽恰为单个占位符，此后幂等、扫描干净。
            let once = redact_json(&payload);
            assert_eq!(
                once["password"],
                serde_json::json!("[REDACTED:password_assignment]"),
                "{value}"
            );
            assert_eq!(redact_json(&once), once, "{value}: must be idempotent");
            assert!(scan_json(&once).is_empty(), "{value}");
        }
    }

    /// B：模板包装的短字面值凭据赋值——模板形态不构成豁免。由敏感子树
    /// 专用的低下限赋值解析拒绝，全局扫描器的裸词 ≥8 阈值不变。
    #[test]
    fn fix6_short_credential_assignment_templates_are_rejected() {
        let cases = [
            "{{password=abc}}",
            "{{secret=123}}",
            "${password=abc}",
            "${api_key=xyz}",
        ];
        for value in cases {
            let payload = serde_json::json!({ "password": value });
            assert_sensitive_leaf_rejected(
                &format!("template_assignment:{value}"),
                payload.clone(),
                &[value],
            );
            let once = redact_json(&payload);
            assert_eq!(
                once["password"],
                serde_json::json!("[REDACTED:password_assignment]"),
                "{value}"
            );
            assert_eq!(redact_json(&once), once, "{value}: must be idempotent");
            assert!(scan_json(&once).is_empty(), "{value}");
        }
    }

    /// C：合法占位符回归——FIX4/FIX5 已支持的完整占位符语法（以现有实现与
    /// 历史测试为依据）继续通过 ingress 且 egress 原样保留；空串 / 纯空白
    /// 沿用既有规则。语法未扩大。
    #[test]
    fn fix6_legal_placeholders_still_pass() {
        let payload = serde_json::json!({
            "password": [
                "${ENV_SECRET}",
                "{{secret}}",
                "{{ secrets.db_password }}",
                "[REDACTED:password_assignment]",
                "process.env.PASSWORD",
                "os.environ[\"DB_PASSWORD\"]",
                "changeme",
                "${DB_PASSWORD}",
                "{{password=$DB_PASSWORD}}",
                "550e8400-e29b-41d4-a716-446655440000",
                "",
                "   "
            ]
        });
        assert!(
            reject_json(&payload).is_ok(),
            "legal placeholders must still pass"
        );
        assert_eq!(redact_json(&payload), payload);
    }

    /// D：递归回归——短字面值在敏感子树的所有结构位置（直接字符串 /
    /// 数组 / 嵌套对象 / 数组→对象→数组 / 后代普通字段 / 嵌套敏感键）
    /// 都被拒绝。
    #[test]
    fn fix6_short_literal_rejected_in_every_sensitive_subtree_shape() {
        let short = "abcde";
        let shapes: [(&str, serde_json::Value); 6] = [
            ("direct_string", serde_json::json!({ "password": short })),
            ("array_string", serde_json::json!({ "password": [short] })),
            (
                "object_string",
                serde_json::json!({ "password": { "memo": short } }),
            ),
            (
                "array_object_array",
                serde_json::json!({ "password": [ { "level": [short] } ] }),
            ),
            (
                "descendant_ordinary_field",
                serde_json::json!({ "password": { "metadata": { "comment": short } } }),
            ),
            (
                "nested_sensitive_key",
                serde_json::json!({ "wrapper": { "password": [ { "note": short } ] } }),
            ),
        ];
        for (label, payload) in shapes {
            assert_sensitive_leaf_rejected(label, payload, &[short]);
        }
    }

    /// E：普通字段回归——短字面值在普通字段不拒绝、不整串遮蔽（不扩大到
    /// 全局误报策略）；普通字段既有局部令牌遮蔽行为不变。
    #[test]
    fn fix6_ordinary_fields_keep_existing_behavior() {
        let gh = format!("{}{}", "ghp_", "Fix6OrdCanary0123456789abcdefghIJ");
        let ordinary = serde_json::json!({
            "note": "abc",
            "title": "12345",
            "business_note": "admin 用户手册，secret 章节待补",
            "records": ["abcde", "changeme", "${ENV_SECRET}"]
        });
        assert!(reject_json(&ordinary).is_ok(), "ordinary short text passes");
        assert_eq!(redact_json(&ordinary), ordinary);

        // 普通字段的令牌仍走既有局部遮蔽。
        let note = serde_json::json!({ "business_note": format!("before {gh} after") });
        let err = reject_json(&note).expect_err("ordinary-field token still rejected");
        assert!(err.to_string().contains("github_token"), "{err}");
        let once = redact_json(&note);
        assert_eq!(
            once["business_note"],
            serde_json::json!("before [REDACTED:github_token] after")
        );
        assert_eq!(redact_json(&once), once);
    }

    /// F：egress 回归——合法占位符原样保留、短字面值整串遮蔽、短凭据赋值
    /// 模板整串遮蔽、FIX5 混合模板仍整串遮蔽；幂等、输出扫描干净、
    /// JSON 结构与类型保持。
    #[test]
    fn fix6_egress_masking_guarantees() {
        let payload = serde_json::json!({
            "password": [
                "${ENV_SECRET}",
                "{{secret}}",
                "[REDACTED:password_assignment]",
                "abcde",
                "{{password=abc}}",
                "prefix ${ENV_SECRET} actual-secret-tail"
            ],
            "count": 6,
            "flag": false,
            "empty": null
        });
        let once = redact_json(&payload);
        let items = once["password"].as_array().unwrap();
        assert_eq!(items.len(), 6);
        // 合法完整占位符 / 已遮蔽标记原样保留。
        assert_eq!(items[0], serde_json::json!("${ENV_SECRET}"));
        assert_eq!(items[1], serde_json::json!("{{secret}}"));
        assert_eq!(
            items[2],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        // 短字面值 / 短凭据赋值模板 / FIX5 混合模板：整串遮蔽。
        for item in items.iter().skip(3) {
            assert_eq!(
                item,
                &serde_json::json!("[REDACTED:password_assignment]"),
                "{item}"
            );
        }
        let once_text = once.to_string();
        assert_canaries_absent(
            &once_text,
            &["abcde", "abc", "actual-secret-tail", "prefix "],
        );
        // 类型与结构保持；幂等；输出扫描干净。
        assert_eq!(once["count"], serde_json::json!(6));
        assert_eq!(once["flag"], serde_json::json!(false));
        assert_eq!(once["empty"], serde_json::Value::Null);
        assert_eq!(redact_json(&once), once, "redact_json must be idempotent");
        assert!(scan_json(&once).is_empty());
    }

    /// G：错误安全——短字面值拒绝的错误通道（Display / Debug / findings）
    /// 均零原文；findings 只含分类码与偏移（`SecretFinding` 无内容字段，
    /// 结构性保证）；REST 文案由既有 `SecretRejected` 通道承载（集成测试）。
    #[test]
    fn fix6_short_literal_error_carries_no_original_content() {
        for value in ["abcde", "secret", "abc123"] {
            let payload = serde_json::json!({ "password": value });
            let err = reject_json(&payload).expect_err("must be rejected");
            assert_eq!(err.findings.len(), 1, "{value}");
            assert_eq!(err.findings[0].kind, SecretKind::PasswordAssignment);
            assert_eq!(err.findings[0].start, 0);
            assert_eq!(err.findings[0].end, value.len());

            let rendered = err.to_string();
            assert_eq!(rendered, SENSITIVE_LEAF_ERROR, "{value}");
            let debug = format!("{err:?}");
            // `secret` 与固定文案 "secret gate" 碰撞，不作子串 canary
            // （Display 恰等 SENSITIVE_LEAF_ERROR 已覆盖）。
            for text in [&rendered, debug.as_str()] {
                for needle in ["abcde", "abc123"] {
                    assert!(!text.contains(needle), "{value}: error leaks `{needle}`");
                }
            }
        }
    }

    // ── SEC-01：模板内部通用 `token` / `credentials?` 赋值检测 ────────────────
    //
    // [`RE_SENSITIVE_TEMPLATE_ASSIGNMENT`] 键名白名单此前缺通用 `token` /
    // `credentials?`，而 [`RE_ASSIGNMENT`] 与敏感 JSON 键白名单均已收录——
    // `{"token":"{{token=abc}}"}` 借「完整模板」豁免同时逃逸 ingress 拒绝与
    // egress 遮蔽（裸值 `abc` 低于全局扫描 ≥8 下限，直接扫描也不命中）。

    /// A：伪装成模板的通用凭据赋值——`{{token=abc}}` / `${token=abc}` /
    /// `{{credentials=abc}}` 等不得借「完整模板」豁免：ingress 拒绝（固定
    /// 错误文案 + 零原文）、egress 整串遮蔽、幂等、输出扫描干净。
    #[test]
    fn sec01_disguised_generic_credential_assignment_templates_are_rejected() {
        let cases = [
            "{{token=abc}}",
            "${token=abc}",
            "{{credentials=abc}}",
            "{{credential=abc}}",
            "{{Token=abc}}",
            "{{credentials = abc}}",
            "{{token=\"abc\"}}",
        ];
        for value in cases {
            let payload = serde_json::json!({ "token": value });
            assert_sensitive_leaf_rejected(
                &format!("template_assignment:{value}"),
                payload.clone(),
                &[value],
            );
            let once = redact_json(&payload);
            assert_eq!(
                once["token"],
                serde_json::json!("[REDACTED:password_assignment]"),
                "{value}"
            );
            assert_eq!(redact_json(&once), once, "{value}: must be idempotent");
            assert!(scan_json(&once).is_empty(), "{value}");
        }

        // `credentials` 键同样进入敏感子树并拒绝。
        let payload = serde_json::json!({ "credentials": "{{credentials=abc}}" });
        assert_sensitive_leaf_rejected(
            "credentials_key_template_assignment",
            payload.clone(),
            &["{{credentials=abc}}"],
        );
        let once = redact_json(&payload);
        assert_eq!(
            once["credentials"],
            serde_json::json!("[REDACTED:password_assignment]")
        );
        assert_eq!(redact_json(&once), once, "must be idempotent");
        assert!(scan_json(&once).is_empty());
    }

    /// B：合法环境变量引用模板与普通占位符——`{{token=$DB_TOKEN}}` 的赋值值
    /// 仍是完整引用，不误判为字面凭据；普通非敏感字段模板行为不变。
    #[test]
    fn sec01_token_env_reference_templates_and_ordinary_placeholders_still_pass() {
        let payload = serde_json::json!({
            "token": [
                "{{token=$DB_TOKEN}}",
                "${token=$DB_TOKEN}",
                "{{credentials=$DB_CREDENTIALS}}"
            ],
            "credentials": "{{credentials=$ENV_CREDENTIALS}}",
            "note": "Hello {{project}}, deploy ${ENV}"
        });
        assert!(
            reject_json(&payload).is_ok(),
            "legal env-reference templates must still pass"
        );
        assert_eq!(redact_json(&payload), payload);
    }
}
