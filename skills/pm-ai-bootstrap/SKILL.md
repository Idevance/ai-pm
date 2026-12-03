---
name: pm-ai-bootstrap
description: PM-AI 开发环境与 ai-pm-runner 自动初始化——读取平台安装引导，下载并校验预编译 Runner 与技能包，完成设备登记、cpk_ 凭据签发、MCP 与 .env 配置、自检上报与启动，直到 Ready。
---

# PM-AI Bootstrap

把当前开发环境初始化为 PM-AI 的已登记执行环境：预编译 `ai-pm-runner` 就位、技能包安装、
设备登记（`is_runner: true`）、长期设备凭据 `cpk_` 签发、`.env` 与 Remote MCP 配置写入、
本地 `--check` 校验、项目绑定与自检上报，直到服务端判定 Ready。**全程不手工编辑配置文件**；
个人访问令牌只由用户当面提供。

## 硬约束（先读）

1. **凭据只能向用户当面索取**：个人登录 JWT 仅用于 `/v1/pm/*` REST 管理调用；长期 `cpk_`
   凭据写入本机 `.env` 与 MCP 配置，**任何真实凭据不得进入安装提示词、URL、日志或本包任何文件**。
2. **强制校验 SHA-256**：下载预编译 `ai-pm-runner` 二进制与 `pm-ai-skills` 压缩包后必须核对
   manifest 摘要；不符即中止并重试一次，仍不符停止并报告用户（绝不降级跳过校验）。
3. 不绕过执行端自身的权限审批（写配置文件、执行脚本、创建计划任务/服务都要走本工具确认机制）。
4. Skill 不绕过 MCP 工具直写平台；所有状态变更由平台后端统一处理。
5. **就绪（Ready）是服务端状态**，不是安装程序的最后一步成功信号。

## 七步生命周期

### 第 1 步：读安装说明与预编译清单

`GET {base_url}/install/{tool}`——本工具是 Codex 时路径为 `/install/codex`。
- 默认 Markdown 与 `?format=json` 同源，均包含完整步骤、技能包地址及预编译 Runner 清单。
- 拉取 `GET {base_url}/install/runners/manifest.json`，记下匹配本机 OS/Arch 的 `url` 与 `sha256`；
  同时记下 `bootstrap.package_url` 与 `release_manifest.sha256`。

### 第 2 步：识别环境

确认：操作系统与架构（`windows-x86_64` / `linux-x86_64` / `darwin-arm64`）、本工具种类与版本、
本机 `git` 访问能力，以及是否已存在本地 `device.json`（见第 5 步）。

### 第 3 步：安装预编译 `ai-pm-runner` 与技能包

1. **下载预编译 `ai-pm-runner`**：从 manifest 对应 `url` 下载，**校验 SHA-256** 一致后落盘：
   - Windows：`%LOCALAPPDATA%\aipm-runner\ai-pm-runner.exe`
   - Linux / macOS：`~/.local/bin/ai-pm-runner` 并执行 `chmod +x`
   - 执行 `ai-pm-runner --version` 确认可执行。
2. **下载技能包**：下载 `bootstrap.package_url`，**校验 SHA-256** 与 manifest 一致后解包到本工具技能目录。

### 第 4 步：验证用户身份

1. `GET {base_url}/health` → 200。
2. 向用户当面索取个人访问令牌（如用户仅有账号密码，可先通过 `POST {base_url}/v1/iam/auth/login`
   获取短期 `access_token`）。
3. `GET {base_url}/v1/pm/me`（Bearer = 用户令牌）→ 200；若 `is_active=false`，指引用户联系管理员
   激活后重试（不要继续后续步骤）。

### 第 5 步：登记设备、绑定项目并签发 `cpk_` 凭据

1. **登记设备**（`POST {base_url}/v1/pm/devices`）：
   - 本地已有有效 `device.json` → 请求体带上该 `device_id`（幂等复用；已撤销设备服务端会发新 id）。
   - 请求体：`{name, platform, os_version, executor_kind, executor_version, is_runner: true}`。
   - 把返回的 `id` 持久化到本地 `device.json`（与 `ai-pm-runner` 同目录）。
2. **绑定项目与声明仓库**：
   - 查询 `GET {base_url}/v1/pm/projects` 与 `GET {base_url}/v1/pm/projects/{project_id}/repositories`
     向用户确认目标项目与仓库；调用 `POST {base_url}/v1/pm/devices/{id}/bindings`，载荷
     `{project_id, declared_repository_ids}`。
   - 解绑是显式动作：`DELETE /v1/pm/devices/{id}/bindings/{binding_id}`。
3. **签发长期 Runner 凭据（`cpk_`）**：
   - 调用 `POST {base_url}/v1/pm/devices/{id}/credential`（若已有未撤销凭据返回 409，须先询问用户是否
     `DELETE .../credential` 轮换）。
   - 响应中的 `key`（`cpk_...`）仅返回一次，直接落盘到下一步配置，不打印到日志。

### 第 6 步：写入 Runner `.env` 与工具 MCP 配置

1. 在 `ai-pm-runner` 同目录写入 `.env`（Linux/macOS 设 `chmod 600 .env`；`ai-pm-runner` 启动会自动加载，
   且进程环境变量优先级更高）：
   - `AI_PM_PLATFORM_URL={base_url}/mcp`
   - `AI_PM_RUNNER_TOKEN=<第 5 步签发的 cpk_>`
   - `AI_PM_RUNNER_PROJECT_ID=<绑定的 project_id>`
   - `AI_PM_RUNNER_CLIENT_NAME=<device.name>`
   - `AI_PM_RUNNER_WORKSPACE_ROOT=<工作区目录>`
   - `AI_PM_RUNNER_ADAPTER=<codex|zcode|dsh|custom>`
   - `AI_PM_RUNNER_GIT_MAP=<git-map.json 路径>`（映射本地已有仓库目录，可选）
   - `AI_PM_RUNNER_LOG_DIR=<日志目录>`
2. 按 `config_template` 写入本工具 Remote MCP 配置（`{base_url}/mcp`，Bearer 认证可使用长期 `cpk_`）；
   写前备份原配置，失败回滚。

### 第 7 步：自检上报 → Ready 并启动 Runner

1. 运行 `ai-pm-runner --check`，确认返回 `"ok": true`（退出码 0，证明配置、工作区、git-map、`/mcp` 与
   `cpk_` 全部通过）。
2. 实测声明仓库的本机 `git` 可达性，使用用户个人令牌调用 `POST {base_url}/v1/pm/devices/{id}/checks`：

```json
{
  "installed": true,
  "connected": true,
  "tool": true,
  "accessible_repositories": ["<本机实测 git 可访问的仓库 id>"],
  "evidence": { "runner_check": "passed" }
}
```

3. 确认响应 `readiness == "ready"`（服务端按可验证事实计算，不采信客户端单方面声明）。
4. 启动 `ai-pm-runner`（Windows 建议同时按用户确认配置「登录时启动 + 失败重启」计划任务；Linux 建议配置
   `systemd --user` 服务）。日常任务执行见 `pm-task-execution` skill。

## 失败路径指引（给用户的话）

- `/v1/pm/me` 401：个人令牌无效或已过期——重新登录或提供有效令牌。
- `/v1/pm/me` 200 且 `is_active=false`：账号未激活——联系租户管理员在「成员管理」激活。
- `ai-pm-runner --check` 退出码 2：`cpk_` 无效/已撤销或 Host 不在 `AI_PM_MCP_ALLOWED_HOSTS` 白名单。
- SHA-256 不符：下载不完整或被篡改——重试一次，仍不符停止并报告。
- 登记 404：device_id 属于他人——删除本地 `device.json` 重新登记。
- 自检 `degraded`：部分声明仓库本机不可达——修 git 访问后重跑第 7 步即可，不必重装。
