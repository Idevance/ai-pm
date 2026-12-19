//! 指引渲染：Markdown（人 & AI Agent 默认直读）与 JSON（`?format=json`）——
//! **同一份 `Guide` 的两种形态**。
//!
//! 不存在两套内容源：Markdown 的每一句都能在 JSON 里找到对应字段。
//! 凭据安全硬约束：任何含 `Bearer ` 的行只允许出现 `<API_KEY>` 或 `在此填入你的 API Key`。

use super::{Catalog, Guide, API_KEY_PLACEHOLDER, RUNNER_TOKEN_PLACEHOLDER};

/// 渲染成完整可执行 Markdown（给 AI Agent 直接按步执行，也便于人工核对）。
pub fn to_markdown(guide: &Guide) -> String {
    let mut out = String::new();
    let base = &guide.platform_base_url;

    out.push_str(&format!(
        "# AI-PM 执行端与 Runner 安装引导：{}\n\n",
        guide.tool.display_name
    ));
    out.push_str(&format!(
        "- **平台基址**：`{base}`\n\
         - **MCP 端点**：`{}`（传输：`{}`）\n\
         - **机器可读 JSON**：`{base}/install/{}?format=json`\n\
         - **预编译 Runner 清单**：`{}`\n",
        guide.mcp_endpoint, guide.transport, guide.tool.slug, guide.runner.manifest_url
    ));
    if let Some(pkg) = &guide.skills_package {
        out.push_str(&format!(
            "- **技能包下载**：`{}`（v{}，SHA-256: `{}`）\n",
            pkg.package_url, pkg.version, pkg.sha256
        ));
    }
    out.push('\n');

    if guide.base_url_source == super::BaseUrlSource::Default {
        out.push_str(
            "> ⚠️ 平台未配置 `AI_PM_PUBLIC_BASE_URL`，以上是缺省地址。若平台不在本机，请让管理员设置该环境变量后重新拉取本指引。\n\n",
        );
    }
    if !guide.tool.verified {
        out.push_str(
            "> ℹ️ 这个工具的 MCP 配置格式未经核实，下面给的是通用 `mcpServers` 形状。写入前请先确认该工具的 MCP 配置文件位置与字段名。\n\n",
        );
    }

    out.push_str("## AI Agent 执行纪律（先读）\n\n");
    out.push_str(
        "1. **不要臆造凭据**：用户登录令牌 / 账号密码只向用户当面索取；不写入 URL、提交记录或公开日志。\n\
         2. **强制校验 SHA-256**：下载预编译 `ai-pm-runner` 与 `pm-ai-skills` 后必须核对摘要，不符即中止并重试一次，仍不符停止并报错。\n\
         3. **区分两类凭据**：用户登录 JWT 用于调用 `/v1/pm/*` REST 管理接口（登记设备、绑定项目、签发凭据、上报自检）；签发出的长期 `cpk_` 设备凭据专用于 `/mcp` 与 `ai-pm-runner`。\n\
         4. **就绪以服务端计算为准**：完成安装与 `ai-pm-runner --check` 后，必须调用 `POST /v1/pm/devices/{device_id}/checks` 上报，服务端返回 `readiness = ready` 才算完成。\n",
    );

    out.push_str("\n## 1. 前置条件\n\n");
    for item in &guide.requirements {
        out.push_str(&format!("- {item}\n"));
    }

    out.push_str("\n## 2. 下载并安装预编译 `ai-pm-runner`\n\n");
    out.push_str(&format!(
        "清单地址：`GET {}`\n\n",
        guide.runner.manifest_url
    ));
    if guide.runner.artifacts.is_empty() {
        out.push_str(
            "> 当前服务端分发目录尚无预编译 Runner 二进制。请联系管理员在服务端构建并放入 `AI_PM_RUNNER_DIST_DIR`，或按本仓源码执行 `cargo build --release -p ai-pm-runner`。\n\n",
        );
    } else {
        out.push_str("| 目标平台 | 文件名 | 下载地址 | 大小 (bytes) | SHA-256 |\n");
        out.push_str("| --- | --- | --- | ---: | --- |\n");
        for art in &guide.runner.artifacts {
            out.push_str(&format!(
                "| `{}` | `{}` | `{}` | {} | `{}` |\n",
                art.target, art.filename, art.url, art.size_bytes, art.sha256
            ));
        }
        out.push('\n');
    }
    out.push_str(&format!(
        "建议安装位置：\n\
         - **Windows**：`{}`\n\
         - **Linux / macOS**：`{}`（`chmod +x`）\n\n",
        guide.runner.install_paths.windows, guide.runner.install_paths.unix
    ));
    out.push_str("下载与 SHA-256 校验示例（从清单取对应平台的 `url` 与 `sha256`）：\n\n");
    out.push_str("```powershell\n");
    out.push_str("# Windows (PowerShell)\n");
    out.push_str("$dir = Join-Path $env:LOCALAPPDATA \"aipm-runner\"\n");
    out.push_str("New-Item -ItemType Directory -Force -Path $dir | Out-Null\n");
    out.push_str("$dst = Join-Path $dir \"ai-pm-runner.exe\"\n");
    out.push_str(&format!(
        "$m = Invoke-RestMethod \"{}\" | Select-Object -ExpandProperty artifacts | Where-Object {{ $_.target -eq \"windows-x86_64\" }}\n",
        guide.runner.manifest_url
    ));
    out.push_str("Invoke-WebRequest -Uri $m.url -OutFile $dst\n");
    out.push_str("if ((Get-FileHash $dst -Algorithm SHA256).Hash.ToLower() -ne $m.sha256) { throw \"SHA256 mismatch\" }\n");
    out.push_str("& $dst --version\n");
    out.push_str("```\n\n");
    out.push_str("```bash\n");
    out.push_str("# Linux (bash)\n");
    out.push_str("mkdir -p \"$HOME/.local/bin\"\n");
    out.push_str(&format!(
        "curl -fsSL \"{base}/install/runners/ai-pm-runner-linux-x86_64\" -o \"$HOME/.local/bin/ai-pm-runner\"\n"
    ));
    out.push_str("sha256sum \"$HOME/.local/bin/ai-pm-runner\"   # 与 manifest.json 中 linux-x86_64.sha256 比对\n");
    out.push_str("chmod +x \"$HOME/.local/bin/ai-pm-runner\"\n");
    out.push_str("\"$HOME/.local/bin/ai-pm-runner\" --version\n");
    out.push_str("```\n");

    if let Some(pkg) = &guide.skills_package {
        out.push_str("\n## 3. 下载并安装技能包（`pm-ai-skills`）\n\n");
        out.push_str(&format!(
            "- 下载地址：`{}`\n\
             - 清单地址：`{}`\n\
             - 期望 SHA-256：`{}`\n\
             - 下载并校验 SHA-256 一致后，将压缩包内 `skills/` 目录解压至本工具的技能目录（如 `~/.codex/skills/` 或 `~/.agents/skills/`）。\n",
            pkg.package_url, pkg.manifest_url, pkg.sha256
        ));
    }

    out.push_str("\n## 4. 获取身份、登记设备并签发 Runner 凭据（`cpk_`）\n\n");
    out.push_str(&format!(
        "向用户当面索取个人访问令牌（若用户仅有账号密码，可让用户或代理调用 `POST {base}/v1/iam/auth/login` 获取 `access_token`），然后按顺序调用以下 REST 接口（请求头带 `\"Authorization\": \"Bearer {API_KEY_PLACEHOLDER}\"`）：\n\n"
    ));
    // DEV-TASK-084（设计 §4.10 / OD-07）：团队凭据路径指引——无人值守 Harness
    // 登记团队名下设备；个人流程保留给有个人在场的场景。
    out.push_str(
        "> **无人值守 Harness（团队凭据路径，推荐）**：若该执行端将由团队长期无人值守使用，请让**团队 Owner** 在第 3 步登记设备的请求体中增加 `\"owner_team_id\": \"<TEAM_ID>\"`（并**不要**传 `is_runner`，团队设备不接受 true）——签发出的 `cpk_` 凭据归团队名下，不依赖任何个人账号（成员停用/移除不影响凭据），可见范围 = 该团队的项目；后续个人设备登记请省略 `owner_team_id`。\n\n",
    );
    out.push_str(&format!(
        "1. **校验身份**：`GET {base}/v1/pm/me` → 确认 `is_active == true`。\n\
         2. **查询目标项目与仓库**：`GET {base}/v1/pm/projects` 与 `GET {base}/v1/pm/projects/{{project_id}}/repositories`，确定要绑定的 `project_id` 与仓库 ID 列表。\n\
         3. **登记 Runner 设备**：`POST {base}/v1/pm/devices`，Body：\n\
            ```json\n\
            {{\n\
              \"name\": \"<DEVICE_NAME>\",\n\
              \"platform\": \"windows|linux|macos\",\n\
              \"os_version\": \"<OS_VERSION>\",\n\
              \"executor_kind\": \"{}\",\n\
              \"executor_version\": \"<CLI_VERSION>\",\n\
              \"is_runner\": true\n\
            }}\n\
            ```\n\
            将响应中的 `id` 持久化到本地 `device.json`（与 `ai-pm-runner` 同目录，重复安装时在请求体传 `device_id` 即可幂等复用）。\n\
         4. **绑定项目与仓库**：`POST {base}/v1/pm/devices/{{device_id}}/bindings`，Body：\n\
            ```json\n\
            {{\n\
              \"project_id\": \"<PROJECT_ID>\",\n\
              \"declared_repository_ids\": [\"<REPO_ID>\"]\n\
            }}\n\
            ```\n\
         5. **签发长期设备凭据（`cpk_`）**：`POST {base}/v1/pm/devices/{{device_id}}/credential`（无请求体）。响应返回一次性明文 `key`（`cpk_...`），**立即写入 `.env` 与 MCP 配置，勿打印到共享日志**。\n",
        guide.tool.slug
    ));

    out.push_str("\n## 5. 写入 `ai-pm-runner` 配置与工具 MCP 配置\n\n");
    out.push_str("### 5.1 Runner `.env`（与 `ai-pm-runner` 可执行文件放同目录，启动自动加载）\n\n");
    out.push_str(&format!(
        "将 `{RUNNER_TOKEN_PLACEHOLDER}` 替换为第 4 步签发的 `cpk_...` 凭据（Linux/macOS 请执行 `chmod 600 .env`）：\n\n"
    ));
    out.push_str("```env\n");
    out.push_str(&guide.runner.env_template);
    out.push_str("```\n\n");

    out.push_str("### 5.2 本地仓库映射 `git-map.json`（可选，推荐配置本地已有仓库路径）\n\n");
    out.push_str("```json\n");
    out.push_str(&guide.runner.git_map_template);
    out.push_str("\n```\n\n");

    out.push_str("### 5.3 配置工具 MCP\n\n");
    out.push_str(&format!("写入位置：{}\n\n", guide.tool.config_target));
    out.push_str(&format!(
        "配置片段（`{API_KEY_PLACEHOLDER}` 处填入第 4 步签发的长期 `cpk_` 凭据，或填入你的 API Key）：\n\n"
    ));
    match guide.tool.config_format.as_str() {
        "toml" => {
            let content = guide
                .config_template
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            out.push_str("```toml\n");
            out.push_str(content);
            out.push_str("```\n");
        }
        _ => {
            let mut value = guide.config_template.clone();
            if let Some(servers) = value.get_mut("mcpServers").and_then(|v| v.as_object_mut()) {
                for server in servers.values_mut() {
                    if let Some(headers) = server.get_mut("headers").and_then(|v| v.as_object_mut())
                    {
                        for header in headers.values_mut() {
                            if let Some(text) = header.as_str() {
                                *header = serde_json::Value::String(
                                    text.replace(API_KEY_PLACEHOLDER, "在此填入你的 API Key"),
                                );
                            }
                        }
                    }
                }
            }
            out.push_str("```json\n");
            out.push_str(
                &serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string()),
            );
            out.push_str("\n```\n");
        }
    }

    out.push_str("\n## 6. 自检、上报就绪并启动 Runner\n\n");
    out.push_str("1. **本地 Runner 连通与凭据自检**（输出 `\"ok\": true` 且退出码为 0）：\n");
    out.push_str(&format!(
        "   - Windows：`{}`\n\
            - Linux / macOS：`{}`\n",
        guide.runner.check_command.windows, guide.runner.check_command.unix
    ));
    out.push_str("2. **基础端点自检**：\n");
    for step in &guide.verify {
        out.push_str(&format!(
            "   - **{}**：`{} {}`（期望 {}{}）\n",
            step.name,
            step.method,
            step.url,
            step.expect_status,
            step.expect_field
                .as_ref()
                .map(|f| format!("，并读到字段 `{f}`"))
                .unwrap_or_default()
        ));
    }
    out.push_str(&format!(
        "3. **向平台上报自检**（使用用户个人令牌调用 `POST {base}/v1/pm/devices/{{device_id}}/checks`）：\n\
         ```json\n\
         {{\n\
           \"installed\": true,\n\
           \"connected\": true,\n\
           \"tool\": true,\n\
           \"accessible_repositories\": [\"<本机实测 git 可访问的仓库 ID>\"],\n\
           \"evidence\": {{ \"runner_check\": \"passed\" }}\n\
         }}\n\
         ```\n\
         确认响应 `readiness == \"ready\"`。\n\
         4. **启动 Runner**（直接运行即可自动读取同目录 `.env`）：\n\
            - Windows：`{}`（常驻建议配置 Windows 计划任务「用户登录时启动 + 失败重启」，保留用户 git/CLI 会话凭据）\n\
            - Linux：`{}`（常驻建议配置 `systemd --user` 服务）\n",
        guide.runner.start_command.windows, guide.runner.start_command.unix
    ));

    out.push_str(&format!(
        "\n### 如果身份未激活（{}）\n\n{}\n\n接口：`{}`\n",
        guide.activation.when, guide.activation.next_step, guide.activation.endpoint
    ));

    out.push_str("\n## 7. 开始干活\n\n");
    out.push_str(&format!("{}\n", guide.next_steps.claim));

    out.push_str("\n## 8. 租约与心跳\n\n");
    out.push_str(&format!("{}\n", guide.lease_hint.recommendation));

    out.push_str("\n## 9. 已知约束\n\n");
    for item in &guide.known_constraints {
        out.push_str(&format!("- {item}\n"));
    }
    out
}

/// 渲染工具清单（`/install`）为 Markdown。
pub fn catalog_to_markdown(catalog: &Catalog) -> String {
    let mut out = String::new();
    out.push_str("# AI-PM 执行端接入工具清单\n\n");
    out.push_str(&format!(
        "平台地址：`{}`　MCP 端点：`{}/mcp`　Runner 清单：`{}`\n\n",
        catalog.platform_base_url, catalog.platform_base_url, catalog.runner_manifest_url
    ));
    out.push_str("把 `平台地址/install/<slug>` 粘给执行端 AI Agent，并说「请按该安装引导完成执行端与 ai-pm-runner 的安装和自检」。\n\n");
    out.push_str("| slug | 工具 | 配置格式 | 写入位置 | 格式已核实 |\n");
    out.push_str("| --- | --- | --- | --- | --- |\n");
    for tool in &catalog.tools {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} |\n",
            tool.slug,
            tool.display_name,
            tool.config_format,
            tool.config_target,
            if tool.verified {
                "是"
            } else {
                "否（通用条目）"
            }
        ));
    }
    out.push_str(
        "\n任何支持 MCP（Streamable HTTP）的工具都能接入：清单里没有的 slug 会落到通用条目。\n",
    );
    out
}
