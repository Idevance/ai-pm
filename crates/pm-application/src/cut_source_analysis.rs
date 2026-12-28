//! Source-analysis CUT draft pipeline (DEV-TASK-181 WP-C).
//!
//! Per-member independent LLM analysis over read-only repository objects,
//! evidence verification via `pm_domain::cut_evidence`, and draft import via
//! `CutUseCases` (always `status = draft`, never auto-confirmed).
//!
//! Read-only boundary: repository access is limited to `git show <commit>:<path>`
//! and `git cat-file -e <commit>^{commit}` with no network / no worktree writes.
//! Credentials never travel through this layer: the caller points at an
//! already-synced bare/cached repo root; no remote auth or key material is used.

use std::path::{Path, PathBuf};
use std::process::Command;

use pm_domain::cut_evidence::{
    error_verdict, unverifiable_verdict, verify_repo_file_quote, EvidenceState, EvidenceVerdict,
    VerifyReason,
};
use serde_json::{json, Value};

use crate::cut::{CutRecord, CutUseCaseError, CutUseCases};

/// Read-only repository object access. No mutation method exists on purpose.
pub trait ReadOnlyRepo {
    fn commit_exists(&self, commit: &str) -> bool;
    /// Raw blob bytes for `<commit>:<path>`.
    fn read_blob(&self, commit: &str, path: &str) -> Result<Vec<u8>, RepoReadError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepoReadError {
    CommitNotFound,
    PathNotFound,
    GitError,
}

/// Local git repository reader (`git show` / `git cat-file`, no network).
/// Read-only subprocesses with a hard timeout; no credentials are provided —
/// the root must already be a synced bare/cache clone.
pub struct GitReadOnlyRepo {
    pub root: PathBuf,
    pub timeout: std::time::Duration,
}

impl GitReadOnlyRepo {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            timeout: std::time::Duration::from_secs(15),
        }
    }

    fn run(&self, args: &[&str]) -> Result<std::process::Output, RepoReadError> {
        // Minimal env: no GIT_ASKPASS / SSH agent prompts, no optional locks.
        let mut cmd = Command::new("git");
        cmd.arg("-C")
            .arg(&self.root)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env_remove("GIT_ASKPASS")
            .env_remove("SSH_AUTH_SOCK");
        let mut child = cmd.spawn().map_err(|_| RepoReadError::GitError)?;
        let deadline = std::time::Instant::now() + self.timeout;
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(RepoReadError::GitError);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => return Err(RepoReadError::GitError),
            }
        }
        child
            .wait_with_output()
            .map_err(|_| RepoReadError::GitError)
    }
}

impl ReadOnlyRepo for GitReadOnlyRepo {
    fn commit_exists(&self, commit: &str) -> bool {
        let spec = format!("{commit}^{{commit}}");
        self.run(&["cat-file", "-e", &spec])
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn read_blob(&self, commit: &str, path: &str) -> Result<Vec<u8>, RepoReadError> {
        if !self.commit_exists(commit) {
            return Err(RepoReadError::CommitNotFound);
        }
        let spec = format!("{commit}:{path}");
        let out = self.run(&["show", "--no-textconv", "--no-ext-diff", &spec])?;
        if out.status.success() {
            return Ok(out.stdout);
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        if stderr.contains("exists on disk, but not in")
            || stderr.contains("does not exist in")
            || stderr.contains("invalid object name")
            || stderr.contains("Not a valid object name")
        {
            Err(RepoReadError::PathNotFound)
        } else {
            Err(RepoReadError::GitError)
        }
    }
}

/// One AI-team member: its role key and its own independent LLM caller.
/// Each member is invoked in a separate call; responses are never merged
/// through a single multi-role prompt.
pub trait MemberLlm {
    /// Returns the model's raw single draft candidate JSON string.
    fn analyze(&self, role_key: &str, prompt: &str) -> Result<String, String>;
}

pub struct SourceAnalysisMember<'a> {
    pub member_id: &'a str,
    pub role_key: &'a str,
    pub llm: &'a dyn MemberLlm,
}

/// Input contract for a human-triggered source analysis task.
#[derive(Debug, Clone)]
pub struct SourceAnalysisRequest<'a> {
    pub tenant_id: &'a str,
    pub task_id: &'a str,
    pub execution_id: &'a str,
    pub repository_id: &'a str,
    /// Full OID with `sha1:` / `sha256:` prefix, pinned for the whole analysis.
    pub commit_sha: &'a str,
    pub focus: &'a str,
    pub created_by_id: Option<&'a str>,
    pub now: &'a str,
}

#[derive(Debug, Clone)]
pub struct SourceAnalysisOutcome {
    pub draft: CutRecord,
    pub evidence_verdicts: Vec<EvidenceVerdict>,
    /// True when every evidence item is `verified` (still never auto-confirmed).
    pub all_verified: bool,
}

/// Verify one `repo_file` evidence item against the pinned commit blob.
pub fn verify_repo_file_evidence(repo: &dyn ReadOnlyRepo, evidence: &Value) -> EvidenceVerdict {
    let Some(obj) = evidence.as_object() else {
        return error_verdict(VerifyReason::GitError);
    };
    if obj.get("kind").and_then(Value::as_str) != Some("repo_file") {
        // Non-repo evidence is not verifiable by source analysis; keep
        // unverified so the confirmation guard still applies.
        return EvidenceVerdict::failed(EvidenceState::Unverified, VerifyReason::RepoNotSynced);
    }
    let Some(commit) = obj.get("commit").and_then(Value::as_str) else {
        return unverifiable_verdict(VerifyReason::CommitNotFound);
    };
    let valid_oid = is_full_commit_oid(commit);
    if !valid_oid || !repo.commit_exists(commit) {
        return unverifiable_verdict(VerifyReason::CommitNotFound);
    }
    let Some(path) = obj.get("path").and_then(Value::as_str) else {
        return unverifiable_verdict(VerifyReason::PathNotFound);
    };
    if path.is_empty() || path.starts_with('/') || path.contains("..") {
        return EvidenceVerdict::failed(EvidenceState::Mismatch, VerifyReason::PathNotFound);
    }
    let ls = obj.get("line_start").and_then(Value::as_u64).unwrap_or(0) as usize;
    let le = obj.get("line_end").and_then(Value::as_u64).unwrap_or(0) as usize;
    if ls == 0 || le < ls {
        return EvidenceVerdict::failed(EvidenceState::Mismatch, VerifyReason::LineOutOfRange);
    }
    match repo.read_blob(commit, path) {
        Ok(blob) => {
            let claimed = obj.get("quote_sha256").and_then(Value::as_str);
            verify_repo_file_quote(&blob, ls, le, claimed)
        }
        Err(RepoReadError::CommitNotFound) => unverifiable_verdict(VerifyReason::CommitNotFound),
        Err(RepoReadError::PathNotFound) => unverifiable_verdict(VerifyReason::PathNotFound),
        Err(RepoReadError::GitError) => error_verdict(VerifyReason::GitError),
    }
}

/// Worst evidence state (for confirmation display/guard).
pub fn worst_evidence_state(verdicts: &[EvidenceVerdict]) -> EvidenceState {
    let rank = |s: EvidenceState| match s {
        EvidenceState::Verified => 0,
        EvidenceState::Unverifiable | EvidenceState::Error => 1,
        EvidenceState::Mismatch => 2,
        EvidenceState::Unverified => 3,
    };
    verdicts
        .iter()
        .map(|v| v.state)
        .max_by_key(|s| rank(*s))
        .unwrap_or(EvidenceState::Unverified)
}

fn is_full_commit_oid(oid: &str) -> bool {
    match oid.strip_prefix("sha1:") {
        Some(h) => h.len() == 40 && h.bytes().all(|b| b.is_ascii_hexdigit()),
        None => match oid.strip_prefix("sha256:") {
            Some(h) => h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()),
            None => false,
        },
    }
}

fn contains_forbidden_material(text: &str) -> bool {
    const PATTERNS: [&str; 7] = [
        "PRIVATE KEY-----",
        "ghp_",
        "gho_",
        "github_pat_",
        "AKIA",
        "password=",
        "secret=",
    ];
    PATTERNS.iter().any(|p| text.contains(p))
}

fn prompt_for(role_key: &str, req: &SourceAnalysisRequest<'_>, candidate_note: &str) -> String {
    format!(
        "你是 AI-PM 项目认知分析成员（role_key={role_key}）。只读分析仓库源码，禁止修改仓库、禁止写认知服务。\n\
         仓库 repository_id={repo}，固定提交 {sha}，分析重点：{focus}。\n\
         仅输出一个 JSON 对象：{{\"title\":\"≤200字\",\"summary\":\"≤1000字\",\"statement\":\"正文\",\
         \"evidence\":[{{\"kind\":\"repo_file\",\"repo\":\"{repo}\",\"commit\":\"{sha}\",\"path\":\"相对路径\",\
         \"line_start\":1,\"line_end\":1,\"quote_sha256\":\"sha256:<64hex>\"}}]}}。\n\
         每条证据必须可机械核验（完整 OID + 1-based 闭区间行号 + 可选 quote_sha256 规范化摘要）；\
         无法核验的主张必须写为推断/待确认，不得冒充源码事实；不得包含凭据、密钥或本机绝对路径。\n{candidate_note}",
        repo = req.repository_id,
        sha = req.commit_sha,
        focus = req.focus,
    )
}

/// Run one source-analysis task for all supplied members. Each member makes
/// its own LLM call and yields its own draft (never merged, never confirmed).
pub fn run_source_analysis(
    use_cases: &CutUseCases,
    repo: &dyn ReadOnlyRepo,
    req: &SourceAnalysisRequest<'_>,
    members: &[SourceAnalysisMember<'_>],
) -> Result<Vec<SourceAnalysisOutcome>, CutUseCaseError> {
    if !is_full_commit_oid(req.commit_sha) {
        return Err(CutUseCaseError::Validation(vec![
            "commit_sha must be a full sha1:/sha256: OID".into(),
        ]));
    }
    if !repo.commit_exists(req.commit_sha) {
        return Err(CutUseCaseError::Validation(vec![
            "pinned commit not present in synced local repository".into(),
        ]));
    }
    if members.is_empty() {
        return Err(CutUseCaseError::Validation(vec![
            "no analysis member supplied".into(),
        ]));
    }
    let mut out = Vec::with_capacity(members.len());
    for member in members {
        let prompt = prompt_for(member.role_key, req, "");
        let raw = member
            .llm
            .analyze(member.role_key, &prompt)
            .map_err(|e| CutUseCaseError::Validation(vec![format!("member LLM failed: {e}")]))?;
        let candidate: Value = serde_json::from_str(&raw).map_err(|e| {
            CutUseCaseError::Validation(vec![format!("member output is not JSON: {e}")])
        })?;
        if contains_forbidden_material(&raw) {
            return Err(CutUseCaseError::Validation(vec![
                "candidate contains credential-like or forbidden material (D15-4)".into(),
            ]));
        }
        let obj = candidate.as_object().ok_or_else(|| {
            CutUseCaseError::Validation(vec!["candidate must be a JSON object".into()])
        })?;
        let title = obj
            .get("title")
            .and_then(Value::as_str)
            .ok_or_else(|| CutUseCaseError::Validation(vec!["missing title".into()]))?;
        let summary = obj
            .get("summary")
            .and_then(Value::as_str)
            .ok_or_else(|| CutUseCaseError::Validation(vec!["missing summary".into()]))?;
        let statement = obj
            .get("statement")
            .and_then(Value::as_str)
            .ok_or_else(|| CutUseCaseError::Validation(vec!["missing statement".into()]))?;
        let evidence = obj
            .get("evidence")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut verdicts = Vec::new();
        let mut annotated = Vec::with_capacity(evidence.len());
        for ev in &evidence {
            let verdict = verify_repo_file_evidence(repo, ev);
            let mut with_status = ev.clone();
            if let Some(map) = with_status.as_object_mut() {
                let mut verification = json!({"state": verdict.state.as_str()});
                if let Some(reason) = verdict.reason {
                    verification["reason"] = json!(reason.as_str());
                }
                map.insert("verification".into(), verification);
            }
            annotated.push(with_status);
            verdicts.push(verdict);
        }
        let worst = worst_evidence_state(&verdicts);
        let all_verified = !verdicts.is_empty() && worst == EvidenceState::Verified;
        let source_ref = json!({
            "task_id": req.task_id,
            "execution_id": req.execution_id,
            "repository_id": req.repository_id,
            "commit_sha": req.commit_sha,
            "role_key": member.role_key,
            "member_id": member.member_id,
        });
        let payload = json!({
            "summary": summary,
            "statement": statement,
            "source": {
                "kind": "source_analysis",
                "ref": source_ref,
            },
            "evidence": annotated,
            // Unverified/mismatched claims are explicitly marked as inference.
            "claim_status": if all_verified { "evidence_backed" } else { "inferred_pending_confirmation" },
        });
        let draft = use_cases.create_draft(
            req.tenant_id,
            title,
            payload,
            "source_analysis",
            Some(source_ref),
            "ai_member",
            req.created_by_id,
            req.now,
        )?;
        out.push(SourceAnalysisOutcome {
            draft,
            evidence_verdicts: verdicts,
            all_verified,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const T: &str = "11111111-1111-4111-8111-111111111111";
    const SHA: &str = "sha1:0123456789abcdef0123456789abcdef01234567";

    struct FakeRepo {
        commit: String,
        files: HashMap<String, Vec<u8>>,
    }

    impl ReadOnlyRepo for FakeRepo {
        fn commit_exists(&self, commit: &str) -> bool {
            commit == self.commit
        }
        fn read_blob(&self, commit: &str, path: &str) -> Result<Vec<u8>, RepoReadError> {
            if commit != self.commit {
                return Err(RepoReadError::CommitNotFound);
            }
            self.files
                .get(path)
                .cloned()
                .ok_or(RepoReadError::PathNotFound)
        }
    }

    fn fake_repo() -> FakeRepo {
        let mut files = HashMap::new();
        files.insert(
            "src/lib.rs".to_string(),
            b"pub fn hello() {\r\n    println!(\"hi\");\r\n}\r\n".to_vec(),
        );
        FakeRepo {
            commit: SHA.to_string(),
            files,
        }
    }

    struct FakeMember {
        output: String,
        calls: std::cell::RefCell<Vec<(String, String)>>,
    }

    impl MemberLlm for FakeMember {
        fn analyze(&self, role_key: &str, prompt: &str) -> Result<String, String> {
            self.calls
                .borrow_mut()
                .push((role_key.to_string(), prompt.to_string()));
            Ok(self.output.clone())
        }
    }

    fn quote_of(blob: &[u8], ls: usize, le: usize) -> String {
        pm_domain::cut_evidence::quote_sha256(blob, ls, le).unwrap()
    }

    fn req() -> SourceAnalysisRequest<'static> {
        SourceAnalysisRequest {
            tenant_id: T,
            task_id: "task-1",
            execution_id: "exec-1",
            repository_id: "repo-1",
            commit_sha: SHA,
            focus: "architecture",
            created_by_id: Some("u-1"),
            now: "2026-12-28T00:00:00.000Z",
        }
    }

    #[test]
    fn verified_candidate_creates_evidence_backed_draft_never_confirmed() {
        let repo = fake_repo();
        let blob = repo.files.get("src/lib.rs").unwrap();
        let q = quote_of(blob, 1, 1);
        let candidate = json!({
            "title": "模块入口约定",
            "summary": "lib.rs 暴露 hello",
            "statement": "入口函数为 hello",
            "evidence": [{
                "kind": "repo_file", "repo": "repo-1", "commit": SHA,
                "path": "src/lib.rs", "line_start": 1, "line_end": 1, "quote_sha256": q
            }]
        });
        let llm = FakeMember {
            output: candidate.to_string(),
            calls: Default::default(),
        };
        let uc = CutUseCases::new();
        let out = run_source_analysis(
            &uc,
            &repo,
            &req(),
            &[SourceAnalysisMember {
                member_id: "m-1",
                role_key: "project_cognition",
                llm: &llm,
            }],
        )
        .unwrap();
        assert_eq!(out.len(), 1);
        assert!(out[0].all_verified);
        assert_eq!(
            out[0].draft.status,
            pm_domain::cut_lifecycle::CutStatus::Draft
        );
        assert_eq!(out[0].draft.source_kind, "source_analysis");
        assert_eq!(out[0].draft.payload["claim_status"], "evidence_backed");
        assert_eq!(
            out[0].draft.source_ref.as_ref().unwrap()["task_id"],
            "task-1"
        );
        // Draft is persisted but not confirmed.
        let stored = uc.get(T, &out[0].draft.id).unwrap();
        assert_eq!(stored.confirmed_at, None);
        let calls = llm.calls.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "project_cognition");
        assert!(calls[0].1.contains(SHA));
    }

    #[test]
    fn mismatch_and_missing_path_mark_inferred_and_never_verified() {
        let repo = fake_repo();
        let candidate = json!({
            "title": "推断",
            "summary": "s",
            "statement": "st",
            "evidence": [
                {"kind":"repo_file","repo":"repo-1","commit":SHA,"path":"src/lib.rs","line_start":1,"line_end":1,"quote_sha256": format!("sha256:{}", "0".repeat(64))},
                {"kind":"repo_file","repo":"repo-1","commit":SHA,"path":"nope.rs","line_start":1,"line_end":1}
            ]
        });
        let llm = FakeMember {
            output: candidate.to_string(),
            calls: Default::default(),
        };
        let uc = CutUseCases::new();
        let out = run_source_analysis(
            &uc,
            &repo,
            &req(),
            &[SourceAnalysisMember {
                member_id: "m-1",
                role_key: "project_cognition",
                llm: &llm,
            }],
        )
        .unwrap();
        assert!(!out[0].all_verified);
        assert_eq!(out[0].evidence_verdicts[0].state, EvidenceState::Mismatch);
        assert_eq!(
            out[0].evidence_verdicts[0].reason,
            Some(VerifyReason::QuoteMismatch)
        );
        assert_eq!(
            out[0].evidence_verdicts[1].state,
            EvidenceState::Unverifiable
        );
        assert_eq!(
            out[0].evidence_verdicts[1].reason,
            Some(VerifyReason::PathNotFound)
        );
        assert_eq!(
            out[0].draft.payload["claim_status"],
            "inferred_pending_confirmation"
        );
    }

    #[test]
    fn each_member_makes_its_own_llm_call_and_credential_output_rejected() {
        let repo = fake_repo();
        let candidate = json!({"title":"t","summary":"s","statement":"st","evidence":[]});
        let m1 = FakeMember {
            output: candidate.to_string(),
            calls: Default::default(),
        };
        let m2 = FakeMember {
            output: json!({"title":"t2","summary":"s","statement":"st","evidence":[]}).to_string(),
            calls: Default::default(),
        };
        let uc = CutUseCases::new();
        let out = run_source_analysis(
            &uc,
            &repo,
            &req(),
            &[
                SourceAnalysisMember {
                    member_id: "m-1",
                    role_key: "project_cognition",
                    llm: &m1,
                },
                SourceAnalysisMember {
                    member_id: "m-2",
                    role_key: "product_cognition",
                    llm: &m2,
                },
            ],
        )
        .unwrap();
        assert_eq!(out.len(), 2);
        assert_ne!(out[0].draft.id, out[1].draft.id);
        assert_eq!(m1.calls.borrow().len(), 1);
        assert_eq!(m2.calls.borrow().len(), 1);
        assert_eq!(m1.calls.borrow()[0].0, "project_cognition");
        assert_eq!(m2.calls.borrow()[0].0, "product_cognition");

        let leak = FakeMember {
            output: json!({"title":"t","summary":"ghp_abcdef","statement":"st","evidence":[]})
                .to_string(),
            calls: Default::default(),
        };
        let err = run_source_analysis(
            &uc,
            &repo,
            &req(),
            &[SourceAnalysisMember {
                member_id: "m-1",
                role_key: "project_cognition",
                llm: &leak,
            }],
        );
        assert!(matches!(err, Err(CutUseCaseError::Validation(_))));
    }

    #[test]
    fn rejects_bad_oid_and_unknown_commit() {
        let repo = fake_repo();
        let llm = FakeMember {
            output: "{}".into(),
            calls: Default::default(),
        };
        let uc = CutUseCases::new();
        let mut r = req();
        r.commit_sha = "abc123";
        assert!(matches!(
            run_source_analysis(
                &uc,
                &repo,
                &r,
                &[SourceAnalysisMember {
                    member_id: "m",
                    role_key: "project_cognition",
                    llm: &llm
                }]
            ),
            Err(CutUseCaseError::Validation(_))
        ));
        let mut r = req();
        r.commit_sha = "sha1:ffffffffffffffffffffffffffffffffffffffff";
        assert!(matches!(
            run_source_analysis(
                &uc,
                &repo,
                &r,
                &[SourceAnalysisMember {
                    member_id: "m",
                    role_key: "project_cognition",
                    llm: &llm
                }]
            ),
            Err(CutUseCaseError::Validation(_))
        ));
    }
}
