//! 执行端接入引导（T-080 + Runner 一键安装升级）：把「粘贴提示词给 AI Agent → 自动完成安装」
//! 变成可执行、可校验的端到端指引。
//!
//! 本模块是**纯数据 + 纯渲染**：无状态、不碰库、不读环境变量。平台地址与可下载的预编译
//! `ai-pm-runner` 清单由调用方（`pm-api`）传入。
//!
//! 两处硬规则：
//!
//! 1. **URL 与指引内容不承载真实凭据**——只使用 `<API_KEY>` / `<RUNNER_TOKEN>` 占位符。
//! 2. **Markdown 与 JSON 是同一份事实的两种渲染**——AI Agent 直接拉取 `/install/{tool}`
//!    （Markdown）或 `?format=json` 均能拿到完整安装步骤、下载清单与自检命令。

pub mod catalog;
pub mod render;

use serde::{Deserialize, Serialize};

pub use catalog::{find, is_valid_slug, ConfigFormat, ToolEntry};

/// API Key / 登录令牌在指引里的占位符（出现即为占位，不是真实凭据）。
pub const API_KEY_PLACEHOLDER: &str = "<API_KEY>";

/// Runner 长期设备凭据（`cpk_...`）在 `.env` 模板中的占位符。
pub const RUNNER_TOKEN_PLACEHOLDER: &str = "<RUNNER_TOKEN>";

/// 平台地址的缺省值（本机单机部署）。
pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:8090";

/// 平台地址的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BaseUrlSource {
    /// 来自 `AI_PM_PUBLIC_BASE_URL`。
    Env,
    /// 用了缺省值，部署方可能还没配。
    Default,
}

/// 一个预编译可下载的 `ai-pm-runner` 二进制条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerArtifact {
    /// 规范操作系统：`linux` / `windows` / `macos`。
    pub os: String,
    /// 架构：`x86_64` / `aarch64` 等。
    pub arch: String,
    /// 完整目标标识（如 `linux-x86_64`、`windows-x86_64`）。
    pub target: String,
    /// 下载文件名（如 `ai-pm-runner-windows-x86_64.exe`）。
    pub filename: String,
    /// 同源绝对下载地址。
    pub url: String,
    /// 文件 SHA-256（64 位小写 hex）。
    pub sha256: String,
    /// 文件字节大小。
    pub size_bytes: u64,
}

/// 技能包摘要信息（供 Markdown 与 JSON 共用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillsPackageSummary {
    pub version: String,
    pub package_url: String,
    pub manifest_url: String,
    pub sha256: String,
}

/// `ai-pm-runner` 下载、配置、校验与启动指引。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunnerGuide {
    pub manifest_url: String,
    pub recommended_adapter: String,
    pub install_paths: RunnerInstallPaths,
    pub artifacts: Vec<RunnerArtifact>,
    pub env_template: String,
    pub git_map_template: String,
    pub check_command: RunnerCommands,
    pub start_command: RunnerCommands,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunnerInstallPaths {
    pub windows: String,
    pub unix: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunnerCommands {
    pub windows: String,
    pub unix: String,
}

/// 一个执行端的接入指引（agent 可读的事实源）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Guide {
    pub platform_base_url: String,
    pub base_url_source: BaseUrlSource,
    pub mcp_endpoint: String,
    pub transport: String,
    pub tool: ToolInfo,
    /// 该工具的 MCP 配置片段；key 位置用 `<API_KEY>` 占位。
    pub config_template: serde_json::Value,
    pub skills_package: Option<SkillsPackageSummary>,
    pub runner: RunnerGuide,
    pub requirements: Vec<String>,
    pub steps: Vec<Step>,
    pub verify: Vec<VerifyStep>,
    pub activation: Activation,
    pub next_steps: NextSteps,
    pub lease_hint: LeaseHint,
    pub known_constraints: Vec<String>,
}

/// 工具身份与配置落点。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolInfo {
    pub slug: String,
    pub display_name: String,
    /// 配置片段形状是否已核实；`false` = 通用兜底条目。
    pub verified: bool,
    pub config_target: String,
    pub config_format: String,
}

/// 一个安装步骤（机器可读的枚举，不留自由文本）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Step {
    pub id: String,
    pub title: String,
}

/// 一个自检项。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyStep {
    pub name: String,
    pub method: String,
    pub url: String,
    pub headers: serde_json::Value,
    pub expect_status: u16,
    /// 期望读到的响应字段（可空）。
    pub expect_field: Option<String>,
}

/// 未激活路径（`is_active == false`）的下一步指引。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Activation {
    pub when: String,
    pub next_step: String,
    pub endpoint: String,
}

/// 安装完成之后怎么开始干活。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NextSteps {
    pub claim: String,
}

/// 租约/心跳建议值（**不改服务端默认值**）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LeaseHint {
    /// 服务端当前默认值（秒）。
    pub lease_secs: u64,
    /// 给人工档的建议（秒）。
    pub recommended_lease_secs: u64,
    pub recommendation: String,
}

/// 工具清单条目（`/install` 的返回）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogItem {
    pub slug: String,
    pub display_name: String,
    pub verified: bool,
    pub config_target: String,
    pub config_format: String,
}

/// 工具清单。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Catalog {
    pub platform_base_url: String,
    pub base_url_source: BaseUrlSource,
    pub runner_manifest_url: String,
    pub tools: Vec<CatalogItem>,
}

/// 工具清单（`/install`）。
pub fn tool_catalog(base_url: &str, source: BaseUrlSource) -> Catalog {
    let base = base_url.trim_end_matches('/');
    Catalog {
        platform_base_url: base.to_string(),
        base_url_source: source,
        runner_manifest_url: format!("{base}/install/runners/manifest.json"),
        tools: catalog::TOOLS
            .iter()
            .map(|entry| CatalogItem {
                slug: entry.slug.to_string(),
                display_name: entry.display_name.to_string(),
                verified: entry.verified,
                config_target: entry.config_target.to_string(),
                config_format: entry.config_format.as_str().to_string(),
            })
            .collect(),
    }
}

/// 构造某个工具的接入指引（无运行时产物列表时的便捷入口）。
pub fn install_guide(slug: &str, base_url: &str, source: BaseUrlSource) -> Guide {
    install_guide_with_artifacts(slug, base_url, source, None, Vec::new())
}

/// 构造某个工具的完整接入指引（含实时可下载 `ai-pm-runner` 清单与技能包摘要）。
/// `slug` 命中不了清单时落通用兜底条目（**不 404**）。
pub fn install_guide_with_artifacts(
    slug: &str,
    base_url: &str,
    source: BaseUrlSource,
    skills_package: Option<SkillsPackageSummary>,
    runner_artifacts: Vec<RunnerArtifact>,
) -> Guide {
    let entry = catalog::find(slug);
    let base_url = base_url.trim_end_matches('/');
    let mcp_endpoint = format!("{base_url}/mcp");
    let host_header = host_header_for(base_url);
    let adapter = recommended_adapter(entry.slug);
    let runner_manifest_url = format!("{base_url}/install/runners/manifest.json");

    let env_template = format!(
        "AI_PM_PLATFORM_URL={mcp_endpoint}\n\
         AI_PM_RUNNER_TOKEN={RUNNER_TOKEN_PLACEHOLDER}\n\
         AI_PM_RUNNER_PROJECT_ID=<PROJECT_ID>\n\
         AI_PM_RUNNER_CLIENT_NAME=<DEVICE_NAME>\n\
         AI_PM_RUNNER_WORKSPACE_ROOT=<WORKSPACE_DIR>\n\
         AI_PM_RUNNER_ADAPTER={adapter}\n\
         # 若 AI_PM_RUNNER_ADAPTER=custom，请取消注释并填写本地代理 CLI 启动命令：\n\
         # AI_PM_RUNNER_AGENT_CMD=<AGENT_CMD>\n\
         AI_PM_RUNNER_GIT_MAP=<GIT_MAP_JSON_PATH>\n\
         AI_PM_RUNNER_LOG_DIR=<LOG_DIR>\n"
    );

    let git_map_template = serde_json::to_string_pretty(&serde_json::json!({
        "<REPOSITORY_ID_OR_NAME>": {
            "local_path": "<LOCAL_REPO_PATH>",
            "url": "<GIT_CLONE_URL>"
        }
    }))
    .unwrap_or_else(|_| "{}".to_string());

    Guide {
        platform_base_url: base_url.to_string(),
        base_url_source: source,
        mcp_endpoint: mcp_endpoint.clone(),
        transport: "streamable-http".to_string(),
        tool: ToolInfo {
            slug: entry.slug.to_string(),
            display_name: entry.display_name.to_string(),
            verified: entry.verified,
            config_target: entry.config_target.to_string(),
            config_format: entry.config_format.as_str().to_string(),
        },
        config_template: config_template(&entry, &mcp_endpoint, &host_header),
        skills_package,
        runner: RunnerGuide {
            manifest_url: runner_manifest_url.clone(),
            recommended_adapter: adapter.to_string(),
            install_paths: RunnerInstallPaths {
                windows: r"%LOCALAPPDATA%\aipm-runner\ai-pm-runner.exe".to_string(),
                unix: "$HOME/.local/bin/ai-pm-runner".to_string(),
            },
            artifacts: runner_artifacts,
            env_template,
            git_map_template,
            check_command: RunnerCommands {
                windows: r#"& "$env:LOCALAPPDATA\aipm-runner\ai-pm-runner.exe" --check"#.to_string(),
                unix: r#""$HOME/.local/bin/ai-pm-runner" --check"#.to_string(),
            },
            start_command: RunnerCommands {
                windows: r#"& "$env:LOCALAPPDATA\aipm-runner\ai-pm-runner.exe""#.to_string(),
                unix: r#""$HOME/.local/bin/ai-pm-runner""#.to_string(),
            },
        },
        requirements: vec![
            "一个支持 MCP（Streamable HTTP）的本地 AI 编程工具（如 Codex / ZCode / Trae / DSH）"
                .to_string(),
            "本机已安装 git 且能访问目标代码仓库（使用本机已有 ssh-agent / credential helper）"
                .to_string(),
            "平台有效用户账号或已签发的个人访问令牌（仅用于首次登记设备与签发长期 Runner 凭据 cpk_；不要臆造，不要写入 URL/日志）"
                .to_string(),
        ],
        steps: vec![
            Step {
                id: "read_guide".to_string(),
                title: "读取本指引与预编译 Runner/技能包清单".to_string(),
            },
            Step {
                id: "download_runner".to_string(),
                title: "按本机 OS/Arch 下载预编译 ai-pm-runner 并校验 SHA-256 后落盘".to_string(),
            },
            Step {
                id: "install_skills".to_string(),
                title: "下载 pm-ai-skills 技能包，校验 SHA-256 并解压到本工具技能目录".to_string(),
            },
            Step {
                id: "ask_api_key".to_string(),
                title: "向用户当面索取个人访问令牌（或通过 /v1/iam/auth/login 登录获取短期 JWT），并用 /v1/pm/me 确认 is_active=true".to_string(),
            },
            Step {
                id: "register_device".to_string(),
                title: "调用 POST /v1/pm/devices（is_runner: true）登记设备并写入本地 device.json，随后绑定项目与仓库（POST .../bindings）".to_string(),
            },
            Step {
                id: "issue_credential".to_string(),
                title: "调用 POST /v1/pm/devices/{device_id}/credential 签发长期设备凭据 cpk_（明文仅返回一次，妥善落盘）".to_string(),
            },
            Step {
                id: "write_config".to_string(),
                title: "在 ai-pm-runner 同目录写入 .env 与 git-map.json，并把 config_template 写入本工具 MCP 配置（可用 cpk_ 替代 <API_KEY>）".to_string(),
            },
            Step {
                id: "verify".to_string(),
                title: "运行 ai-pm-runner --check 验证 MCP 与凭据，上报 POST /v1/pm/devices/{device_id}/checks 至 ready，并启动 ai-pm-runner".to_string(),
            },
        ],
        verify: vec![
            VerifyStep {
                name: "health".to_string(),
                method: "GET".to_string(),
                url: format!("{base_url}/health"),
                headers: serde_json::json!({}),
                expect_status: 200,
                expect_field: None,
            },
            VerifyStep {
                name: "runner_manifest".to_string(),
                method: "GET".to_string(),
                url: runner_manifest_url,
                headers: serde_json::json!({}),
                expect_status: 200,
                expect_field: Some("artifacts".to_string()),
            },
            VerifyStep {
                name: "identity".to_string(),
                method: "GET".to_string(),
                url: format!("{base_url}/v1/pm/me"),
                headers: serde_json::json!({ "Authorization": format!("Bearer {API_KEY_PLACEHOLDER}") }),
                expect_status: 200,
                expect_field: Some("is_active".to_string()),
            },
        ],
        activation: Activation {
            when: "identity 响应中 is_active == false".to_string(),
            next_step: "请平台管理员执行 PATCH /v1/pm/principals/{principal_id}，body {\"is_active\": true}，然后重试 identity 步骤。".to_string(),
            endpoint: "PATCH /v1/pm/principals/{principal_id}".to_string(),
        },
        next_steps: NextSteps {
            claim: "启动 ai-pm-runner 后会自动轮询绑定项目的 ready 任务、准备工作区并拉起本地 Agent；也可在支持 MCP 的会话中直接调用 pm_list_tasks / pm_claim_task 协作执行。".to_string(),
        },
        lease_hint: LeaseHint {
            lease_secs: 300,
            recommended_lease_secs: 7200,
            recommendation: "Runner 自动模式默认租约 300s、心跳 60s（须满足 heartbeat*2 < lease_secs）；人工 MCP 交互档建议租约 ≥ 7200s（需运维调整 AI_PM_RUN_LEASE_SECS）。".to_string(),
        },
        known_constraints: vec![
            "/mcp 默认只接受回环 Host；跨机接入需服务端设置 AI_PM_MCP_ALLOWED_HOSTS 放行本平台地址（T-081）。".to_string(),
            "cpk_ 设备凭据仅允许访问 /mcp，不可用于调用 /v1/pm/* REST 管理接口；登记设备/绑定项目/上报自检需使用用户个人访问令牌（JWT）。".to_string(),
            // DEV-TASK-084（OD-07）：无人值守 Harness 用团队凭据路径；个人 cpk_ 保留并冻结。
            "无人值守的 Harness 应使用团队凭据：由团队 Owner 在登记设备时传入 owner_team_id（团队名下设备，is_runner 必须缺省/false），签发的 cpk_ 归团队名下、不依赖任何个人账号；个人归属设备不建议用于无人值守 Harness（保留并冻结，仅限有个人在场的场景）。".to_string(),
            "ai-pm-runner 会自动读取可执行文件同目录（或当前目录）的 .env，且进程环境变量优先级高于 .env；无需额外包装脚本。".to_string(),
        ],
    }
}

/// 将工具 slug 映射为 `ai-pm-runner` 的 `AI_PM_RUNNER_ADAPTER` 推荐值。
pub fn recommended_adapter(slug: &str) -> &'static str {
    match slug {
        "codex" => "codex",
        "z-code" => "zcode",
        "dsh" | "deepseek-harness" => "dsh",
        _ => "custom",
    }
}

/// 平台地址里的 host（带非默认端口），用作显式 `Host` 头。
///
/// 依据：rmcp 的 `parse_host_header` 优先读客户端自带的 `Host`，其源码注释明确
/// 写着 `axum::Router::nest` 可能丢掉 hyper 合成的 `Host`——pm-api 恰恰是
/// `nest("/mcp", …)`，所以显式带上更稳；rmcp 默认白名单含 `127.0.0.1` 且不限端口。
fn host_header_for(base_url: &str) -> String {
    let rest = base_url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(base_url);
    let authority = rest.split('/').next().unwrap_or(rest);
    if authority.is_empty() {
        "127.0.0.1".to_string()
    } else {
        authority.to_string()
    }
}

/// 该工具的配置片段。`Host` 头的值从部署地址推导，不写死回环地址。
fn config_template(entry: &ToolEntry, mcp_endpoint: &str, host_header: &str) -> serde_json::Value {
    let authorization = format!("Bearer {API_KEY_PLACEHOLDER}");
    match entry.config_format {
        ConfigFormat::Json => serde_json::json!({
            "mcpServers": {
                entry.server_name: {
                    "url": mcp_endpoint,
                    "headers": {
                        "Authorization": authorization,
                        "Host": host_header,
                    }
                }
            }
        }),
        ConfigFormat::Toml => {
            // TOML 片段不是 JSON——按 Codex 的 `mcp_servers` 形状给出一段文本。
            serde_json::json!({
                "format": "toml",
                "content": format!(
                    "[mcp_servers.{name}]\nurl = \"{url}\"\nhttp_headers = {{ Authorization = \"{auth}\", Host = \"{host}\" }}\n",
                    name = entry.server_name,
                    url = mcp_endpoint,
                    auth = authorization,
                    host = host_header,
                )
            })
        }
    }
}
