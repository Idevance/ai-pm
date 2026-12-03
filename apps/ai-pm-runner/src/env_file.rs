//! 零依赖 `.env` 加载器：让 `ai-pm-runner` 可直接读取同目录（或指定路径）`.env`，
//! 免去 Windows 计划任务 / Linux systemd / AI Agent 额外拼装壳环境变量脚本。
//!
//! 优先级：**进程已存在的环境变量优先于 `.env`**（不覆盖外部注入值）。

use std::path::{Path, PathBuf};

/// 解析 `.env` 文本为有序 `(key, value)` 列表。
///
/// 支持：
/// - UTF-8 BOM、空行、`#` 注释行
/// - 可选 `export ` 前缀
/// - 单引号（原样保留）与双引号（支持 `\n` / `\r` / `\t` / `\"` / `\\`）
/// - 无引号值尾部去除 ` # ...` 行内注释与首尾空白
pub fn parse_dotenv(content: &str) -> Vec<(String, String)> {
    let text = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut out = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line
            .strip_prefix("export ")
            .or_else(|| line.strip_prefix("export\t"))
            .map(str::trim_start)
            .unwrap_or(line);
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            continue;
        }
        let value = parse_value(raw_val.trim());
        out.push((key.to_string(), value));
    }
    out
}

fn parse_value(raw: &str) -> String {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
            } else {
                out.push(c);
            }
        }
        return out;
    }
    if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        return raw[1..raw.len() - 1].to_string();
    }
    // 无引号值：遇到空白后紧跟 `#` 视为行内注释（保留 URL 里的 `#` 如 `foo#bar`）。
    let mut end = raw.len();
    let bytes = raw.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'#' && i > 0 && bytes[i - 1].is_ascii_whitespace() {
            end = i;
            break;
        }
    }
    raw[..end].trim_end().to_string()
}

/// 从给定路径加载 `.env`，只写入当前进程尚未设置的变量。返回实际写入数量。
pub fn load_dotenv_path(path: &Path) -> std::io::Result<usize> {
    let content = std::fs::read_to_string(path)?;
    let mut loaded = 0usize;
    for (key, value) in parse_dotenv(&content) {
        if std::env::var_os(&key).is_none() {
            std::env::set_var(&key, &value);
            loaded += 1;
        }
    }
    Ok(loaded)
}

/// 自动发现并加载 `.env`：
/// - 显式传 `--env-file <path>`：文件不存在或不可读直接报错（fail-fast）。
/// - 未显式指定：依次探测 `<可执行文件所在目录>/.env`、`<当前工作目录>/.env`，命中首个即加载。
pub fn auto_load_dotenv(explicit: Option<&Path>) -> Result<Option<PathBuf>, String> {
    if let Some(path) = explicit {
        load_dotenv_path(path)
            .map_err(|e| format!("failed to load env file {}: {e}", path.display()))?;
        return Ok(Some(path.to_path_buf()));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(".env"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        let cwd_env = cwd.join(".env");
        if !candidates.iter().any(|p| p == &cwd_env) {
            candidates.push(cwd_env);
        }
    }
    for path in candidates {
        if path.is_file() {
            load_dotenv_path(&path)
                .map_err(|e| format!("failed to load env file {}: {e}", path.display()))?;
            return Ok(Some(path));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_dotenv_handles_comments_quotes_and_exports() {
        let raw = "\u{feff}\
            # comment\n\
            AI_PM_PLATFORM_URL=http://192.168.2.145:8092/api/mcp # inline note\n\
            export AI_PM_RUNNER_TOKEN=\"cpk_test_token\"\n\
            AI_PM_RUNNER_CLIENT_NAME='win-dev-01'\n\
            AI_PM_RUNNER_WORKSPACE_ROOT=C:\\aipm\\workspaces\n\
            EMPTY=\n\
            BAD-KEY=ignored\n\
            ESCAPED=\"line1\\nline2\\\"q\\\"\"\n";
        let pairs = parse_dotenv(raw);
        let map: std::collections::HashMap<_, _> = pairs.into_iter().collect();
        assert_eq!(
            map.get("AI_PM_PLATFORM_URL").map(String::as_str),
            Some("http://192.168.2.145:8092/api/mcp")
        );
        assert_eq!(
            map.get("AI_PM_RUNNER_TOKEN").map(String::as_str),
            Some("cpk_test_token")
        );
        assert_eq!(
            map.get("AI_PM_RUNNER_CLIENT_NAME").map(String::as_str),
            Some("win-dev-01")
        );
        assert_eq!(
            map.get("AI_PM_RUNNER_WORKSPACE_ROOT").map(String::as_str),
            Some("C:\\aipm\\workspaces")
        );
        assert_eq!(map.get("EMPTY").map(String::as_str), Some(""));
        assert!(!map.contains_key("BAD-KEY"));
        assert_eq!(
            map.get("ESCAPED").map(String::as_str),
            Some("line1\nline2\"q\"")
        );
    }

    #[test]
    fn load_dotenv_does_not_override_existing_env() {
        let key_existing = "AIPM_TEST_DOTENV_EXISTING_KEY_901";
        let key_fresh = "AIPM_TEST_DOTENV_FRESH_KEY_901";
        std::env::set_var(key_existing, "from_process");
        std::env::remove_var(key_fresh);

        let dir = std::env::temp_dir().join(format!("aipm-dotenv-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(".env");
        std::fs::write(
            &file,
            format!("{key_existing}=from_file\n{key_fresh}=from_file\n"),
        )
        .unwrap();

        let count = load_dotenv_path(&file).unwrap();
        assert_eq!(count, 1);
        assert_eq!(std::env::var(key_existing).unwrap(), "from_process");
        assert_eq!(std::env::var(key_fresh).unwrap(), "from_file");

        std::env::remove_var(key_existing);
        std::env::remove_var(key_fresh);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
