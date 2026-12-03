//! ai-pm-runner：用户 PC 客户端（V0.5 目标 1 三方通信的执行端载体，WP-3）。
//! 循环主体在 [`ai_pm_runner::runner_loop`]（F-12：lib 化供测试驱动）；
//! 本 bin 做环境配置装载、日志面（§8.2：stdout + 滚动文件）与退出码语义。
//!
//! 退出码：0 = 正常退出；2 = 凭据被拒（401/403，fail-closed——人工处置后
//! supervisor 重启）；1 = 其余致命错误。
//!
//! 非目标（V0.5 基线 §八）：多 Runner 高可用、自动升级、LLM 凭据透传。

use ai_pm_runner::env_file;
use ai_pm_runner::mcp;
use ai_pm_runner::runner_loop::{self, Config};
use ai_pm_runner::workspace;
use std::path::PathBuf;
use uuid::Uuid;

const EXIT_OK: i32 = 0;
const EXIT_ERROR: i32 = 1;
const EXIT_CREDENTIAL: i32 = 2;

#[derive(Debug, Default, PartialEq, Eq)]
struct CliArgs {
    version: bool,
    help: bool,
    check: bool,
    env_file: Option<PathBuf>,
}

fn parse_cli_args<I, S>(args: I) -> Result<CliArgs, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut parsed = CliArgs::default();
    let mut iter = args.into_iter().map(Into::into).skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--version" | "-V" => parsed.version = true,
            "--help" | "-h" => parsed.help = true,
            "--check" => parsed.check = true,
            "--env-file" => {
                let path = iter
                    .next()
                    .ok_or_else(|| "--env-file requires a path argument".to_string())?;
                parsed.env_file = Some(PathBuf::from(path));
            }
            other if other.starts_with("--env-file=") => {
                let path = other.trim_start_matches("--env-file=");
                if path.is_empty() {
                    return Err("--env-file requires a non-empty path".to_string());
                }
                parsed.env_file = Some(PathBuf::from(path));
            }
            other => return Err(format!("unknown argument: {other} (try --help)")),
        }
    }
    Ok(parsed)
}

fn print_usage() {
    println!(
        "ai-pm-runner {}\n\n\
         Usage:\n  \
           ai-pm-runner [--env-file <path>] [--check]\n  \
           ai-pm-runner --version\n\n\
         Options:\n  \
           --env-file <path>   Load environment variables from a .env file (default: auto-load .env beside exe or cwd)\n  \
           --check             Validate config, git-map, workspace root, and verify /mcp tools/list connectivity, then exit\n  \
           -V, --version       Print version and exit\n  \
           -h, --help          Print this help and exit",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() {
    let code = real_main();
    std::process::exit(code);
}

fn real_main() -> i32 {
    let cli = match parse_cli_args(std::env::args()) {
        Ok(cli) => cli,
        Err(message) => {
            eprintln!("[cli] {message}");
            return EXIT_ERROR;
        }
    };
    if cli.version {
        println!("ai-pm-runner {}", env!("CARGO_PKG_VERSION"));
        return EXIT_OK;
    }
    if cli.help {
        print_usage();
        return EXIT_OK;
    }
    let loaded_env = match env_file::auto_load_dotenv(cli.env_file.as_deref()) {
        Ok(loaded) => loaded,
        Err(message) => {
            eprintln!("[config] {message}");
            return EXIT_ERROR;
        }
    };
    if !cli.check {
        init_tracing();
    }
    if let Some(ref path) = loaded_env {
        if !cli.check {
            tracing::info!(env_file = %path.display(), "loaded runner .env");
        }
    }
    let cfg = match load_config() {
        Ok(cfg) => cfg,
        Err(message) => {
            eprintln!("[config] {message}");
            return EXIT_ERROR;
        }
    };
    if let Err(message) = cfg.validate() {
        eprintln!("[config] {message}");
        return EXIT_ERROR;
    }
    let bearer_token = std::env::var("AI_PM_RUNNER_TOKEN")
        .unwrap_or_default()
        .trim()
        .to_string();
    let client = mcp::McpClient::new(&cfg.platform_mcp_url, &bearer_token);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime builds");

    if cli.check {
        return run_check(&runtime, &cfg, &client, loaded_env.as_deref());
    }

    tracing::info!(
        project = %cfg.project_id,
        client = %cfg.client_name,
        adapter = %cfg.adapter,
        "ai-pm-runner starting"
    );
    match runtime.block_on(async {
        ai_pm_runner::metrics::start_from_env();
        runner_loop::run_loop(&cfg, &client).await
    }) {
        Ok(()) => EXIT_OK,
        Err(e) if e.is_unauthorized() => {
            // 已在循环内告警；此处保证进程退出码可被 supervisor 区分。
            eprintln!("[credential] {e}");
            EXIT_CREDENTIAL
        }
        Err(e) => {
            eprintln!("[fatal] {e}");
            EXIT_ERROR
        }
    }
}

fn run_check(
    runtime: &tokio::runtime::Runtime,
    cfg: &Config,
    client: &mcp::McpClient,
    env_path: Option<&std::path::Path>,
) -> i32 {
    if let Err(e) = std::fs::create_dir_all(&cfg.workspace_root) {
        eprintln!(
            "[check] workspace_root {} is not creatable: {e}",
            cfg.workspace_root.display()
        );
        return EXIT_ERROR;
    }
    if let Some(ref git_map_path) = cfg.git_map {
        if let Err(e) = workspace::load_git_map(Some(git_map_path.as_path())) {
            eprintln!(
                "[check] git_map {} failed to load: {e}",
                git_map_path.display()
            );
            return EXIT_ERROR;
        }
    }
    match runtime.block_on(client.list_tools()) {
        Ok(tools) => {
            let summary = serde_json::json!({
                "ok": true,
                "version": env!("CARGO_PKG_VERSION"),
                "env_file": env_path.map(|p| p.display().to_string()),
                "platform_mcp_url": cfg.platform_mcp_url,
                "project_id": cfg.project_id,
                "client_name": cfg.client_name,
                "adapter": cfg.adapter,
                "workspace_root": cfg.workspace_root.display().to_string(),
                "tools_count": tools.len(),
            });
            println!(
                "{}",
                serde_json::to_string_pretty(&summary).unwrap_or_else(|_| "{}".to_string())
            );
            EXIT_OK
        }
        Err(e) if e.is_unauthorized() => {
            eprintln!("[credential] {e}");
            EXIT_CREDENTIAL
        }
        Err(e) => {
            eprintln!("[check] mcp connectivity failed: {e}");
            EXIT_ERROR
        }
    }
}

fn init_tracing() {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::EnvFilter;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    match std::env::var("AI_PM_RUNNER_LOG_DIR")
        .ok()
        .filter(|d| !d.is_empty())
    {
        Some(dir) => {
            std::fs::create_dir_all(&dir).expect("log dir creatable");
            let appender = tracing_appender::rolling::daily(dir, "runner.log");
            // non_blocking guard 常驻进程生命周期——刻意 forget 以保证 flush。
            let (file_writer, guard) = tracing_appender::non_blocking(appender);
            std::mem::forget(guard);
            let file_layer = tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(file_writer);
            let stdout_layer = tracing_subscriber::fmt::layer();
            tracing_subscriber::registry()
                .with(filter)
                .with(stdout_layer)
                .with(file_layer)
                .init();
        }
        None => {
            tracing_subscriber::fmt().with_env_filter(filter).init();
        }
    }
}

fn load_config() -> Result<Config, String> {
    let url = std::env::var("AI_PM_PLATFORM_URL").map_err(|_| {
        "AI_PM_PLATFORM_URL is required (e.g. http://192.168.2.10:8090/mcp)".to_string()
    })?;
    if std::env::var("AI_PM_RUNNER_TOKEN")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .is_none()
    {
        return Err("AI_PM_RUNNER_TOKEN is required (Bearer credential for /mcp; cpk_ on the client channel)".to_string());
    }
    let project_id: Uuid = std::env::var("AI_PM_RUNNER_PROJECT_ID")
        .map_err(|_| "AI_PM_RUNNER_PROJECT_ID is required (V1: single-project runner)".to_string())?
        .parse()
        .map_err(|_| "AI_PM_RUNNER_PROJECT_ID is not a UUID".to_string())?;
    // V-05-1（0049）：client_name = 设备登记名（登记制，须与 devenv.device.name
    // 一致）；不再拼 `runner:` 前缀（前缀已降级为兼容识别，不新签）。
    let client_name =
        std::env::var("AI_PM_RUNNER_CLIENT_NAME").unwrap_or_else(|_| runner_loop::hostname());
    let workspace_root = std::env::var("AI_PM_RUNNER_WORKSPACE_ROOT")
        .map_err(|_| "AI_PM_RUNNER_WORKSPACE_ROOT is required".to_string())?
        .into();
    let adapter = std::env::var("AI_PM_RUNNER_ADAPTER").unwrap_or_else(|_| "custom".into());
    let agent_cmd = std::env::var("AI_PM_RUNNER_AGENT_CMD").unwrap_or_default();
    if adapter == "custom" && agent_cmd.is_empty() {
        return Err(
            "AI_PM_RUNNER_AGENT_CMD is required when AI_PM_RUNNER_ADAPTER=custom \
             (agent launch template; zcode|codex|dsh use built-in starter templates)"
                .to_string(),
        );
    }
    let git_map = std::env::var("AI_PM_RUNNER_GIT_MAP")
        .ok()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    Ok(Config {
        platform_mcp_url: url,
        project_id,
        client_name,
        workspace_root,
        adapter,
        agent_cmd,
        git_map,
        // 平台 AI_PM_RUN_LEASE_SECS 的镜像值（默认 300，须与平台一致）。
        lease_secs: runner_loop::env_num("AI_PM_RUN_LEASE_SECS", 300),
        claim_interval_secs: runner_loop::env_num("AI_PM_RUNNER_CLAIM_INTERVAL_SECS", 10),
        heartbeat_secs: runner_loop::env_num("AI_PM_RUNNER_HEARTBEAT_SECS", 60),
        detect_interval_secs: runner_loop::env_num("AI_PM_INTERACTION_DETECT_INTERVAL_SECS", 5),
        command_poll_secs: runner_loop::env_num("AI_PM_COMMAND_POLL_INTERVAL_SECS", 3),
        terminate_attempts: Config::terminate_attempts_default(),
        terminate_timeout_secs: Config::terminate_timeout_secs_default(),
        backoff_base_ms: runner_loop::env_num("AI_PM_RUNNER_BACKOFF_BASE_MS", 2000),
        backoff_cap_ms: runner_loop::env_num("AI_PM_RUNNER_BACKOFF_CAP_MS", 60_000),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cli_args_supports_version_check_and_env_file() {
        let a = parse_cli_args(["ai-pm-runner", "--version"]).unwrap();
        assert!(a.version);
        assert!(!a.check);

        let b = parse_cli_args(["ai-pm-runner", "--env-file", "/tmp/r.env", "--check"]).unwrap();
        assert!(b.check);
        assert_eq!(b.env_file, Some(PathBuf::from("/tmp/r.env")));

        let c = parse_cli_args(["ai-pm-runner", "--env-file=/etc/aipm.env"]).unwrap();
        assert_eq!(c.env_file, Some(PathBuf::from("/etc/aipm.env")));

        assert!(parse_cli_args(["ai-pm-runner", "--env-file"]).is_err());
        assert!(parse_cli_args(["ai-pm-runner", "--unknown"]).is_err());
    }
}
