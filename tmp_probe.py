import subprocess, re, os
from collections import Counter

env = dict(os.environ)
env["DATABASE_URL"] = "postgres://postgres:postgres@127.0.0.1:16437/postgres"
suites = [
    "discovery", "conversation_router", "project_members", "i6b_db_constraints",
    "pc_proposal", "ai_conversations", "task_dependencies", "v2_tenant_isolation",
    "ai_team_monitor", "projc_formal_chain", "ai_interactions", "principal_identity",
    "retrieval_service", "retrieval_traversal", "viz_live_graph", "design_s03",
    "pc_model", "ai_roles", "ai_team_policies", "context_items",
    "security_p0_regression", "viz_handlers", "context_reads", "command_center",
    "command_center_acceptance", "analysis_reports", "customers", "pm_lists",
    "b1_policy_guard", "conversation_router", "ai_conversations", "team_members",
    "org_model_phase1", "team_onboarding_qa", "tenant_isolation", "visibility",
    "pm_devices", "run_scope_snapshot", "run_claim_lifecycle", "pm_writes",
    "project_members", "kb_memory", "imports_e2e", "import_contract", "intake",
    "documents", "doc_write", "pm_requirement", "repositories", "ai_context_items",
    "pm_runs", "e2e_flow", "mcp_permission", "l2_security",
]
causes = Counter()
detail = {}
for s in sorted(set(suites)):
    r = subprocess.run(
        ["cargo", "test", "-p", "pm-api", "--test", s, "--", "--skip q10"],
        cwd=r"C:\projects\ai-pm", env=env, capture_output=True, text=True, timeout=420,
    )
    out = r.stdout + r.stderr
    fails = re.findall(r"^test (\S+) ... FAILED", out, re.M)
    panics = re.findall(
        r"panicked at [^:]+:(\d+):\d+:\s*(.+?)(?:\n|$)", out
    )
    key_msgs = Counter()
    for _, msg in panics[:60]:
        msg = msg[:120]
        if "TeamNotFound" in msg:
            key = "TeamNotFound(cross-tenant fixture team)"
        elif "out of shared memory" in msg:
            key = "max_locks"
        elif "42601" in msg or "syntax error" in msg:
            key = "SQL syntax (sweep artifact?)"
        elif "assertion `left == right` failed" in msg:
            key = "assert mismatch"
        else:
            key = "other"
        key_msgs[key] += 1
    causes[tuple(sorted(key_msgs.items()))] += 0
    detail[s] = (len(fails), dict(key_msgs), [p[1][:90] for p in panics[:2]])
    print(f"{s}: failed={len(fails)} {dict(key_msgs)}")
    for d in detail[s][2]:
        print("   e.g.", d)
