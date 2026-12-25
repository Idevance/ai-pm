//! `ai.project_document` / `ai.document_revision` 使用方集合冻结守卫
//! （承继原 kb-pc-contracts::guard_ai_container_users，ADR-06a 规约的机械化）。
//!
//! 两张表是 AI-PM **自有共享文档容器**（Git 知识空间、Goal、Discovery、
//! Task Contract、Requirement Projection 等共用）。旧 PC/KB/ProjC 领域退役后
//! 容器完整保留为 AI-PM 资产；红线不变：**禁止新增使用方**。本测试把该规约
//! 变成 CI 断言：静态扫描生产代码（`apps/*/src`、`crates/*/src`）与迁移面，
//! 凡出现两表名（SQL 字符串/注释中的引用即算使用证据）的文件集合必须与
//! 白名单**全等**——多了拒绝（新增接入），少了也拒绝（基线过期，须人工更新
//! 白名单）。迁移面（2026-11-09 基线合并后）：唯一合法落点 =
//! `0001_baseline.sql`，其余迁移文件零命中（退役迁移只删旧领域 schema，
//! 不触碰本容器）。
//!
//! 白名单基线 = 2026-12-17 退役清理后全仓 grep 实测（原 V1.1 §4.7.1 全集
//! 减去已退役的 reference_targets.rs）。测试文件（`tests/`）不计入。

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

const TABLE_A: &str = "ai.project_document";
const TABLE_B: &str = "ai.document_revision";

/// 生产代码白名单（相对仓库根；按使用方职责组织）。
const CODE_WHITELIST: &[&str] = &[
    // Git 知识空间（读写主体）
    "crates/pm-application/src/knowledge.rs",
    "crates/pm-application/src/knowledge_write_coordinator.rs",
    "crates/pm-application/src/knowledge_proposal/submit.rs",
    "crates/pm-application/src/knowledge_proposal/veto.rs",
    "crates/pm-application/src/knowledge_quality.rs",
    "crates/pm-application/src/knowledge_index.rs",
    "crates/pm-application/src/knowledge_indexer.rs",
    "crates/pm-application/src/knowledge_search.rs",
    "crates/pm-application/src/knowledge_migrate.rs",
    // Project Goal（Platform）
    "crates/pm-application/src/project_goal.rs",
    // Discovery 提案红线（Platform/S01）
    "crates/pm-application/src/discovery/proposal.rs",
    "crates/pm-mcp/src/tools.rs",
    // Requirement Projection / Command Center / Run Context / pm_write（Platform）
    "crates/pm-application/src/requirement_projection.rs",
    // WorkPackage 修订投影（DEV-TASK-075；DEV-决策-010 授权的一等使用方，
    // doc_type = "work-package"，与 Requirement Projection 同类）
    "crates/pm-application/src/work_package_projection.rs",
    // Command Center（批 C-2 拆为目录；两表引用仅落 project.rs）
    "crates/pm-application/src/command_center/project.rs",
    "crates/pm-application/src/run_context.rs",
    "crates/pm-application/src/pm_write/task.rs",
    "crates/pm-application/src/command_executor/executor.rs",
    // 文档适配层（直查 ai.document*；批 B 域11 守卫查询迁仓储后落点
    // pm-infrastructure）
    "crates/pm-infrastructure/src/repo_guard_query.rs",
];

/// 迁移面基线（2026-11-09 基线合并）：`ai.document*` 的合法迁移落点 =
/// 0001_baseline.sql（pg_dump 终态）+ 明确豁免的扩展迁移（每条须有决策链
/// 出处并只做容器规则扩展，不得读写容器行数据）。当前豁免：
/// - 0069_wp_doc_type.sql：doc_type CHECK 扩展 `work-package` 值
///   （DEV-TASK-075；DEV-决策-010 授权的 WorkPackage 一等使用方）。
/// - 0081_acceptance_revision_evidence_projection.sql：`ai.project_document`
///   增补 Product scope（owner_product_id 列 + scope 互斥 CHECK + FK；
///   DEV-TASK-140 V0.15 §4「Product 文档投影」，规划 blob 7b9d0067 §5.4，
///   迁移 0078 头部声明基线出处）。仅容器规则扩展，不读写容器行数据。
///
/// 其余新迁移（0002+）命中两表名即违规（容器冻结）。
const MIGRATION_WHITELIST: &[&str] = &[
    "0001_baseline.sql",
    "0069_wp_doc_type.sql", // doc_type CHECK 扩展 work-package（DEV-决策-010）
    // DEV-TASK-140：Product 文档投影（owner_product_id 列/约束扩展，见上）
    "0081_acceptance_revision_evidence_projection.sql",
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("repo root must exist")
}

fn walk_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_rs_files(&path, out);
        } else if path.extension().map(|e| e == "rs").unwrap_or(false) {
            out.push(path);
        }
    }
}

/// 扫生产代码（`apps/*/src` + `crates/*/src`），返回命中表名的文件集合
/// （相对仓库根、统一正斜杠）。
fn scan_code_hits(root: &Path) -> BTreeSet<String> {
    let mut files = Vec::new();
    for base in ["apps", "crates"] {
        let base_dir = root.join(base);
        let Ok(entries) = std::fs::read_dir(&base_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let src = entry.path().join("src");
            if src.is_dir() {
                walk_rs_files(&src, &mut files);
            }
        }
    }
    files
        .into_iter()
        .filter(|path| {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            text.contains(TABLE_A) || text.contains(TABLE_B)
        })
        .map(|path| {
            path.strip_prefix(root)
                .unwrap_or(path.as_path())
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect()
}

/// 扫 migrations/ 目录，返回命中表名的迁移文件名集合。
fn scan_migration_hits(root: &Path) -> BTreeSet<String> {
    let mut hits = BTreeSet::new();
    let dir = root.join("migrations");
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.ends_with(".sql") {
                let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
                if text.contains(TABLE_A) || text.contains(TABLE_B) {
                    hits.insert(name);
                }
            }
        }
    }
    hits
}

fn diff(actual: &BTreeSet<String>, expected: &[&str]) -> (Vec<String>, Vec<String>) {
    let expected: BTreeSet<String> = expected.iter().map(|s| s.to_string()).collect();
    let extra: Vec<String> = actual.difference(&expected).cloned().collect();
    let missing: Vec<String> = expected.difference(actual).cloned().collect();
    (extra, missing)
}

#[test]
fn ai_document_container_user_set_does_not_grow() {
    let root = repo_root();
    let hits = scan_code_hits(&root);
    let (extra, missing) = diff(&hits, CODE_WHITELIST);
    assert!(
        extra.is_empty() && missing.is_empty(),
        "ai.document* container guard tripped:\n  unexpected new users (FORBIDDEN, frozen container): {extra:?}\n  stale whitelist entries (update baseline): {missing:?}"
    );
}

#[test]
fn ai_document_container_migration_set_is_frozen() {
    let root = repo_root();
    let whitelist: std::collections::BTreeSet<String> =
        MIGRATION_WHITELIST.iter().map(|s| s.to_string()).collect();
    let extra: Vec<String> = scan_migration_hits(&root)
        .into_iter()
        .filter(|name| !whitelist.contains(name))
        .collect();
    assert!(
        extra.is_empty(),
        "migration files referencing ai.document* changed:\n  合法落点 = {MIGRATION_WHITELIST:?}（基线 + 明确豁免的扩展迁移，每条须有决策链出处）；新迁移不得触碰 ai.project_document/ai.document_revision（frozen shared container）: {extra:?}"
    );
}

#[test]
fn whitelist_entries_exist_on_disk() {
    let root = repo_root();
    for rel in CODE_WHITELIST {
        assert!(
            root.join(rel).is_file(),
            "whitelist entry no longer on disk (remove it from the baseline): {rel}"
        );
    }
}
