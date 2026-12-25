# DEV-TASK-140 Alpha Cutover Runbook（fresh bootstrap，破坏性，未获执行授权前禁止运行）

> **状态：工具与方案就绪；切换执行未授权。** 本目录是 DEV-TASK-140 Alpha 实现规划
> V0.1 §7（fresh bootstrap 切换方案）的可执行化（T-08）。**任何破坏性步骤必须由
> Product Owner 单独授权 + 操作者按 §3 逐项确认后执行**；10.1.1.20 为 Owner 宣告的
> 测试环境（2026-12-24），但仍须走完整确认流程。
>
> 设计基线：dev-ai-om `docs/开发/计划/DEV-TASK-140-Alpha实现规划-V0.1.md`（blob
> `7b9d0067…`）§7；数据策略：无历史业务数据保留要求（Owner 2026-12-25 实现授权，
> dispatch §5）。

## 1. 模式与边界

- **模式：fresh bootstrap（受控全库重建）。** 选择理由：与受控破坏性 reset 的丢弃
  范围完全相同（全部 ai-pm 业务库），但路径唯一、迁移链重放即验证、`_sqlx_migrations`
  由链重放自然重建（0001–0075 原样 + 0076+ 追加，不篡改历史）。
- **丢弃**：ai-pm 应用库全部 schema（`core/delivery/ai/plan/design/governance/…` 全部
  业务表与行）——WorkPackage/Task/Acceptance/beneficiary/Evidence/evaluation/
  projection/operational rows 全部落此（V0.15 §13 分类）。
- **不触碰**：
  - LMMS 平台库（IAM/token/gateway 的身份与凭据——用户账号保留，首次登录重供应
    ai-pm 侧 `core.principal` / `core.principal_identity`）；
  - SEM 库（`idevance-sem-server-1` 独立库）；
  - dev-ai-om 治理仓库（决策/评审/Git 历史）；
  - 本目录之外的部署审计（`infrastructure/alpha-single-node/README.md` 镜像
    provenance 记录）。
- **禁止**：改写 0001–0075 已应用迁移文件；部分删除（要么全库重建，要么不动）。

## 2. 前提（全部满足才可继续）

1. 实现已合并 Owner 授权分支（DEV-TASK-140 Alpha PR）且镜像经已批准管道构建
   （TB-012 来源），镜像 tag 已记录；
2. Product Owner 已单独授权本次切换执行（时间窗 + 操作者指名）；
3. 目标环境身份已确认（`DATABASE_URL` 指向的主机/库打印并核对——**禁止在未确认
   环境身份前执行任何破坏性步骤**）；
4. 迁移链完整：仓库 `migrations/` 文件数 = `_sqlx_migrations` 预期计数（重建后校验）。

## 3. 操作者确认步骤（runbook 硬门禁）

按顺序执行并在下方勾选（执行记录归档 dev-ai-om `result/DEV-TASK-140/`）：

```text
[ ] 1. echo $DATABASE_URL —— 打印目标库 DSN 并与授权单核对（主机/库名）
[ ] 2. docker ps —— 确认 postgres 容器身份
[ ] 3. 备份完成且 sha256 已记录（§4 步骤 2）
[ ] 4. 新镜像 tag 已记录：__________
[ ] 5. 输入确认短语（执行 reset 时脚本强制要求 CONFIRM="I-UNDERSTAND-DATA-LOSS"）
```

## 4. 切换步骤（顺序执行）

```bash
# 1) 停 ai-pm 应用容器（SEM/前端/LMMS 容器不动）
docker compose --project-directory infrastructure/alpha-single-node \
  -f infrastructure/alpha-single-node/docker-compose.alpha.yml stop

# 2) 备份（运维恢复用途，非业务数据保留义务）
PG_CONTAINER=<lmms-postgres-容器名> bash infrastructure/alpha-single-node/cutover-dev-task-140/backup-db.sh
#    产物：./cutover-backups/<ts>/db.dump + sha256.txt

# 3) 重建数据库（DROP + CREATE，TEMPLATE template0，拒绝污染模板）
PG_CONTAINER=<lmms-postgres-容器名> \
  CONFIRM="I-UNDERSTAND-DATA-LOSS" \
  bash infrastructure/alpha-single-node/cutover-dev-task-140/reset-db.sh

# 4) 部署新镜像（迁移随 pm-api 启动自动执行：main.rs sqlx::migrate!）
#    —— 更新 compose 的 image tag 后 up -d；启动日志确认 0076/0077/0078 应用

# 5) 冒烟验证
PG_CONTAINER=<lmms-postgres-容器名> bash infrastructure/alpha-single-node/cutover-dev-task-140/verify.sh
```

## 5. 切换后验证（verify.sh 覆盖 + 人工步骤）

- `_sqlx_migrations` 计数与校验和 == 仓库迁移链（脚本比对版本号清单）；
- schema 负例：双 owner 列同插被 `ck_task_owner_xor` 拒；无 owner 插入被拒；
- 首次登录供应：既有 IAM 账号登录 200，`core.principal_identity` 出现新行
  （R-06 核验点：租户供应路径与 2026-12-19 首次部署一致）；
- 冒烟链：创建 Product/Project/link → Product-owned Task（unbound，PT 段）→
  transitions 拒绝（unbound）→ 绑定（active link）→ mark-ready 成功 →
  WP（Product）→ 跨 Project membership → acceptance（stale revision 负例 +
  current 正例）→ Completed；
- Project-owned 回归：普通 Project Task 创建/ready 链不回归。

## 6. 失败恢复

- 新镜像启动/迁移失败：`docker compose ... stop` → 用 backup-db.sh 产物恢复
  （`restore-db.sh`）→ 回滚镜像 tag → 启动旧镜像 → 登录验证；
- 两阶段皆失败：停止操作，归档现场（日志 + dump + sha256），升级 Owner。

## 7. 测试库与本地演练

- 本包已在本地 `mig_smoke_140`（scratch 库）演练全链 0001–0078 重放 + XOR/PT 发号
  行为冒烟（DEV-TASK-140 实现记录）；
- 本地开发/测试库（wp6/aipm-dev 等）**不在本 runbook 范围**；带数据旧库直接应用
  0076+ 会因「空表前提」约束失败——属预期（部署顺序门禁：先 reset 后部署）。
