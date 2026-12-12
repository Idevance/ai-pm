-- 0064: TEAM-COLLAB Greenfield —— 废止 Project Approver 显式授权模型。
-- 正式知识确认（requirement / PC / ProjC / interaction 域）统一为 owning Team
-- 有效人类成员（一名确认即可，作者自认允许；见 pm-application approver.rs /
-- authz.rs）。`core.approver_grant` 是旧「Lead OR 显式 Approver」双轨的唯一
-- 写入面，Greenfield 不保留兼容层：直接删表（AGENTS.md 规则 1，无存量数据）。
-- 历史审计行不受影响（governance.audit_log 独立存储，approver.granted/revoked
-- 词表不再产生新行）。

DROP TABLE IF EXISTS core.approver_grant;
