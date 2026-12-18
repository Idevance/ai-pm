//! DEV-TASK-074 — 071 落地：Requirement 修订内容结构化与收敛检查。
//!
//! 设计基线：`dev-ai-om` `docs/设计/需求-澄清收敛与修订内容结构设计-V1-2026-12-18.md`
//! （Owner 已接受，blob `759d817b`；DEV-决策-009/010）。
//!
//! 修订 `content`（JSONB）在此模型下携带 `items` 数组：五类内容条目
//! （NG/R/EX/A/Q）加 AC 验收标准与 D 决策引用，条目标识跨修订稳定
//! （只增不减、不复用、删除留痕）。C1–C8 为机械检查，挂在
//! `requirement::submit_revision`（draft → pending_confirmation）之前；
//! 不满足即阻止提交确认，返回结构化违规清单。检查是对条目集合的
//! 纯集合运算——模型判断不参与（DEV-计划-006 §6 的对称延伸）。

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// 条目种类与标识前缀一一对应（071 §4/§7.3）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    NonGoal,
    Rule,
    Example,
    Assumption,
    OpenQuestion,
    DecisionRef,
    AcceptanceCriterion,
}

impl ItemKind {
    pub fn prefix(self) -> &'static str {
        match self {
            ItemKind::NonGoal => "NG",
            ItemKind::Rule => "R",
            ItemKind::Example => "EX",
            ItemKind::Assumption => "A",
            ItemKind::OpenQuestion => "Q",
            ItemKind::DecisionRef => "D",
            ItemKind::AcceptanceCriterion => "AC",
        }
    }

    fn from_prefix(prefix: &str) -> Option<ItemKind> {
        Some(match prefix {
            "NG" => ItemKind::NonGoal,
            "R" => ItemKind::Rule,
            "EX" => ItemKind::Example,
            "A" => ItemKind::Assumption,
            "Q" => ItemKind::OpenQuestion,
            "D" => ItemKind::DecisionRef,
            "AC" => ItemKind::AcceptanceCriterion,
            _ => return None,
        })
    }
}

/// "无例子"标注（071 §7.2：R 无例子时写明理由并指向所依据的 NG/Q/D）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoExampleMark {
    pub reason: String,
    /// 依据条目（NG/Q/D）标识。
    #[serde(default)]
    pub based_on: Vec<String>,
}

/// 修订内容中的一个条目。字段并集按种类取用；序列化时省略 None。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClarityItem {
    pub id: String,
    pub kind: ItemKind,
    #[serde(default)]
    pub text: String,
    /// Example 来源：`owner`（用户提供）| `ai_confirmed`（AI 提出、Owner 已确认）。
    #[serde(default)]
    pub origin: Option<String>,
    /// Rule 出处（用户原话或 D 引用）；Q 的来源。
    #[serde(default)]
    pub source: Option<String>,
    /// 出站引用：Example 检查的 R；AC 指向的 R/EX。
    #[serde(default)]
    pub refs: Vec<String>,
    /// OpenQuestion 状态：`open` | `answered` | `deferred`。
    #[serde(default)]
    pub status: Option<String>,
    /// OpenQuestion 答复及出处；Assumption 裁决人+出处。
    #[serde(default)]
    pub answer: Option<String>,
    /// OpenQuestion 延期所依据的 NG/D。
    #[serde(default)]
    pub basis: Vec<String>,
    /// Rule 的"无例子"标注。
    #[serde(default)]
    pub no_example: Option<NoExampleMark>,
    /// AC 验证方式。
    #[serde(default)]
    pub verification: Option<String>,
    /// Assumption 状态：`pending` | `accepted` | `rejected` | `superseded`。
    #[serde(default)]
    pub superseded_by: Option<String>,
    /// 删除留痕（071 §7.3 规则 2）：新修订中保留标识并标注删除。
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub deletion_reason: Option<String>,
    /// 对象合并/拆分时的来源记录（071 §7.3 规则 5）。
    #[serde(default)]
    pub origin_item: Option<String>,
}

impl ClarityItem {
    /// 标识前缀与种类一致；序号为正整数。
    pub fn validate_id(&self) -> Result<(), String> {
        let (prefix, rest) = self
            .id
            .split_once('-')
            .ok_or_else(|| format!("item id {:?} is not <PREFIX>-<n>", self.id))?;
        let kind = ItemKind::from_prefix(prefix)
            .ok_or_else(|| format!("item id {:?} has unknown prefix", self.id))?;
        if kind != self.kind {
            return Err(format!(
                "item id {:?} prefix does not match kind {:?}",
                self.id, self.kind
            ));
        }
        let n: u32 = rest
            .parse()
            .map_err(|_| format!("item id {:?} suffix is not a number", self.id))?;
        if n == 0 {
            return Err(format!("item id {:?} must be numbered from 1", self.id));
        }
        Ok(())
    }
}

/// 从修订 `content` 读取条目；缺 `items` 视为空集合（C5/C7 随即失败）。
pub fn parse_items(content: &serde_json::Value) -> Result<Vec<ClarityItem>, String> {
    let Some(items) = content.get("items") else {
        return Ok(Vec::new());
    };
    serde_json::from_value(items.clone())
        .map_err(|e| format!("content.items is not a valid item array: {e}"))
}

/// 一条检查违规。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Violation {
    pub check: &'static str,
    pub item: Option<String>,
    pub message: String,
}

fn live(items: &[ClarityItem]) -> impl Iterator<Item = &ClarityItem> {
    items.iter().filter(|i| !i.deleted)
}

fn has_ref(items: &[ClarityItem], id: &str, kinds: &[ItemKind]) -> bool {
    live(items).any(|i| i.id == id && kinds.contains(&i.kind))
}

/// C1–C8（071 §6）。全部通过返回空表。
pub fn run_convergence_checks(items: &[ClarityItem]) -> Vec<Violation> {
    let mut v = Vec::new();

    // C1：没有未决开放问题；延期须有理由与依据（NG/D）。
    for i in live(items).filter(|i| i.kind == ItemKind::OpenQuestion) {
        match i.status.as_deref() {
            Some("answered") if i.answer.as_deref().is_some_and(|s| !s.trim().is_empty()) => {}
            Some("deferred") => {
                if i.answer.as_deref().is_none_or(|s| s.trim().is_empty()) {
                    v.push(Violation {
                        check: "C1",
                        item: Some(i.id.clone()),
                        message: "deferred question needs a reason".into(),
                    });
                }
                if !i
                    .basis
                    .iter()
                    .any(|b| has_ref(items, b, &[ItemKind::NonGoal, ItemKind::DecisionRef]))
                {
                    v.push(Violation {
                        check: "C1",
                        item: Some(i.id.clone()),
                        message: "deferred question must cite an existing NG or D basis".into(),
                    });
                }
            }
            _ => v.push(Violation {
                check: "C1",
                item: Some(i.id.clone()),
                message: "open question is unresolved (answer or defer with basis)".into(),
            }),
        }
    }

    // C2：每条假设已接受/已拒绝/已被取代（指向现存条目）。
    for i in live(items).filter(|i| i.kind == ItemKind::Assumption) {
        match i.status.as_deref() {
            Some("accepted") | Some("rejected") => {}
            Some("superseded") => {
                let target = i.superseded_by.as_deref().unwrap_or_default();
                if !has_ref(items, target, &[ItemKind::Assumption]) {
                    v.push(Violation {
                        check: "C2",
                        item: Some(i.id.clone()),
                        message: format!(
                            "superseded_by {target:?} does not point to a live assumption"
                        ),
                    });
                }
            }
            _ => v.push(Violation {
                check: "C2",
                item: Some(i.id.clone()),
                message: "assumption is undecided".into(),
            }),
        }
    }

    // C3：每条规则被至少一个例子覆盖，或有"无例子"标注（理由+依据 NG/Q/D）。
    for r in live(items).filter(|i| i.kind == ItemKind::Rule) {
        let covered =
            live(items).any(|e| e.kind == ItemKind::Example && e.refs.iter().any(|x| x == &r.id));
        if covered {
            continue;
        }
        match &r.no_example {
            Some(mark) => {
                if mark.reason.trim().is_empty() {
                    v.push(Violation {
                        check: "C3",
                        item: Some(r.id.clone()),
                        message: "no-example mark needs a reason".into(),
                    });
                }
                if !mark.based_on.iter().any(|b| {
                    has_ref(
                        items,
                        b,
                        &[
                            ItemKind::NonGoal,
                            ItemKind::OpenQuestion,
                            ItemKind::DecisionRef,
                        ],
                    )
                }) {
                    v.push(Violation {
                        check: "C3",
                        item: Some(r.id.clone()),
                        message: "no-example mark must cite an existing NG, Q or D".into(),
                    });
                }
            }
            None => v.push(Violation {
                check: "C3",
                item: Some(r.id.clone()),
                message: "rule has no covering example and no no-example mark".into(),
            }),
        }
    }

    // C4：每个例子用户提供，或 AI 提出且经用户确认。
    for e in live(items).filter(|i| i.kind == ItemKind::Example) {
        if !matches!(e.origin.as_deref(), Some("owner") | Some("ai_confirmed")) {
            v.push(Violation {
                check: "C4",
                item: Some(e.id.clone()),
                message: "example origin must be `owner` or `ai_confirmed`".into(),
            });
        }
    }

    // C5：至少一条非目标；确无时写明"无"。
    let n_goal = live(items).filter(|i| i.kind == ItemKind::NonGoal).count();
    if n_goal == 0 {
        v.push(Violation {
            check: "C5",
            item: None,
            message: "no non-goal item; add one or a NonGoal with text `无`".into(),
        });
    }

    // C6：每条验收标准指向至少一条规则/例子，并写明验证方式。
    for a in live(items).filter(|i| i.kind == ItemKind::AcceptanceCriterion) {
        if !a
            .refs
            .iter()
            .any(|r| has_ref(items, r, &[ItemKind::Rule, ItemKind::Example]))
        {
            v.push(Violation {
                check: "C6",
                item: Some(a.id.clone()),
                message: "acceptance criterion must point to at least one live rule or example"
                    .into(),
            });
        }
        if a.verification
            .as_deref()
            .is_none_or(|s| s.trim().is_empty())
        {
            v.push(Violation {
                check: "C6",
                item: Some(a.id.clone()),
                message: "acceptance criterion needs a verification method".into(),
            });
        }
    }

    // C7：至少一条规则且至少一条验收标准；空集合不视为满足。
    let rules = live(items).filter(|i| i.kind == ItemKind::Rule).count();
    let acs = live(items)
        .filter(|i| i.kind == ItemKind::AcceptanceCriterion)
        .count();
    if rules == 0 {
        v.push(Violation {
            check: "C7",
            item: None,
            message: "no rule items".into(),
        });
    }
    if acs == 0 {
        v.push(Violation {
            check: "C7",
            item: None,
            message: "no acceptance-criterion items".into(),
        });
    }

    // C8：引用完整——被引用者存在且未删除。
    for i in live(items) {
        let mut refs: Vec<String> = i.refs.clone();
        refs.extend(i.basis.clone());
        if let Some(m) = &i.no_example {
            refs.extend(m.based_on.clone());
        }
        if let Some(t) = &i.superseded_by {
            refs.push(t.clone());
        }
        for r in refs {
            if !live(items).any(|x| x.id == r) {
                v.push(Violation {
                    check: "C8",
                    item: Some(i.id.clone()),
                    message: format!("reference {r:?} does not exist or is deleted"),
                });
            }
        }
    }

    v
}

/// 条目级静态校验：ID 形态、前缀与种类一致、修订内唯一。
pub fn validate_item_set(items: &[ClarityItem]) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for i in items {
        i.validate_id()?;
        if !seen.insert(i.id.clone()) {
            return Err(format!("duplicate item id {} in revision", i.id));
        }
    }
    Ok(())
}

/// 跨修订 ID 连续性（071 §7.3 规则 1/2）：上一已确认修订的每个标识
/// （含删除留痕）必须在下一修订中出现；不允许复活为其他种类。
pub fn validate_id_continuity(prev: &[ClarityItem], next: &[ClarityItem]) -> Result<(), String> {
    let next_ids: BTreeSet<&str> = next.iter().map(|i| i.id.as_str()).collect();
    for p in prev {
        if !next_ids.contains(p.id.as_str()) {
            return Err(format!(
                "item {} existed in the confirmed revision and must appear in the new revision (live or tombstoned)",
                p.id
            ));
        }
    }
    let prev_kinds: std::collections::BTreeMap<&str, ItemKind> =
        prev.iter().map(|i| (i.id.as_str(), i.kind)).collect();
    for n in next {
        if let Some(kind) = prev_kinds.get(n.id.as_str()) {
            if *kind != n.kind {
                return Err(format!("item {} changed kind across revisions", n.id));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, kind: ItemKind) -> ClarityItem {
        ClarityItem {
            id: id.into(),
            kind,
            text: "t".into(),
            origin: None,
            source: None,
            refs: vec![],
            status: None,
            answer: None,
            basis: vec![],
            no_example: None,
            verification: None,
            superseded_by: None,
            deleted: false,
            deletion_reason: None,
            origin_item: None,
        }
    }

    fn sample_passing() -> Vec<ClarityItem> {
        let mut ng = item("NG-1", ItemKind::NonGoal);
        ng.text = "不处理导入".into();
        let mut r1 = item("R-1", ItemKind::Rule);
        r1.source = Some("owner".into());
        let mut ex1 = item("EX-1", ItemKind::Example);
        ex1.origin = Some("owner".into());
        ex1.refs = vec!["R-1".into()];
        let mut ac1 = item("AC-1", ItemKind::AcceptanceCriterion);
        ac1.refs = vec!["R-1".into()];
        ac1.verification = Some("界面场景".into());
        vec![ng, r1, ex1, ac1]
    }

    #[test]
    fn passing_set_has_no_violations() {
        assert!(run_convergence_checks(&sample_passing()).is_empty());
    }

    #[test]
    fn c1_open_question_blocks() {
        let mut items = sample_passing();
        let mut q = item("Q-1", ItemKind::OpenQuestion);
        q.status = Some("open".into());
        items.push(q);
        let v = run_convergence_checks(&items);
        assert!(v.iter().any(|x| x.check == "C1"));
    }

    #[test]
    fn c1_deferred_needs_live_basis() {
        let mut items = sample_passing();
        let mut q = item("Q-1", ItemKind::OpenQuestion);
        q.status = Some("deferred".into());
        q.answer = Some("本期不处理".into());
        q.basis = vec!["NG-9".into()]; // 不存在
        items.push(q);
        let v = run_convergence_checks(&items);
        assert!(v
            .iter()
            .any(|x| x.check == "C1" && x.item.as_deref() == Some("Q-1")));
    }

    #[test]
    fn c2_pending_assumption_blocks_and_supersede_needs_live_target() {
        let mut items = sample_passing();
        let mut a = item("A-1", ItemKind::Assumption);
        a.status = Some("pending".into());
        items.push(a.clone());
        assert!(run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C2"));
        a.status = Some("superseded".into());
        a.superseded_by = Some("A-9".into());
        items.pop();
        items.push(a);
        assert!(run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C2"));
    }

    #[test]
    fn c3_rule_without_example_or_mark_blocks() {
        let mut items = sample_passing();
        items.push(item("R-2", ItemKind::Rule));
        let v = run_convergence_checks(&items);
        assert!(v
            .iter()
            .any(|x| x.check == "C3" && x.item.as_deref() == Some("R-2")));
        // 补"无例子"标注后通过；依据缺失仍失败。
        let mut r2 = items.pop().unwrap();
        r2.no_example = Some(NoExampleMark {
            reason: "纯内部约束".into(),
            based_on: vec!["NG-9".into()],
        });
        items.push(r2);
        assert!(run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C3"));
        r2 = items.pop().unwrap();
        r2.no_example = Some(NoExampleMark {
            reason: "纯内部约束".into(),
            based_on: vec!["NG-1".into()],
        });
        items.push(r2);
        assert!(!run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C3"));
    }

    #[test]
    fn c4_unconfirmed_example_blocks() {
        let mut items = sample_passing();
        let mut ex2 = item("EX-2", ItemKind::Example);
        ex2.origin = Some("ai_proposed".into());
        ex2.refs = vec!["R-1".into()];
        items.push(ex2);
        assert!(run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C4"));
    }

    #[test]
    fn c5_c7_empty_set_fails() {
        let v = run_convergence_checks(&[]);
        assert!(v.iter().any(|x| x.check == "C5"));
        assert!(v.iter().filter(|x| x.check == "C7").count() == 2);
    }

    #[test]
    fn c6_ac_needs_ref_and_verification() {
        let mut items = sample_passing();
        let mut ac2 = item("AC-2", ItemKind::AcceptanceCriterion);
        ac2.verification = Some("api 场景".into());
        items.push(ac2.clone());
        assert!(run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C6" && x.item.as_deref() == Some("AC-2")));
        ac2.refs = vec!["R-1".into()];
        items.pop();
        items.push(ac2);
        assert!(!run_convergence_checks(&items)
            .iter()
            .any(|x| x.item.as_deref() == Some("AC-2")));
    }

    #[test]
    fn c8_reference_to_deleted_item_blocks() {
        let mut items = sample_passing();
        let mut ng2 = item("NG-2", ItemKind::NonGoal);
        ng2.deleted = true;
        ng2.deletion_reason = Some("范围移出".into());
        items.push(ng2.clone());
        let mut r2 = item("R-2", ItemKind::Rule);
        r2.no_example = Some(NoExampleMark {
            reason: "r".into(),
            based_on: vec!["NG-2".into()],
        });
        items.push(r2);
        let v = run_convergence_checks(&items);
        assert!(v
            .iter()
            .any(|x| x.check == "C8" && x.item.as_deref() == Some("R-2")));
        // ng2 自身引用无关；删除条目不参与覆盖计算（EX-1 不覆盖 R-2）。
        assert!(!v.iter().any(|x| x.item.as_deref() == Some("NG-2")));
    }

    #[test]
    fn id_continuity_requires_tombstone_and_kind_stability() {
        let prev = sample_passing();
        // 丢失 R-1 → 失败
        let next: Vec<ClarityItem> = prev.iter().filter(|i| i.id != "R-1").cloned().collect();
        assert!(validate_id_continuity(&prev, &next).is_err());
        // 留痕（删除）即可
        let mut next2 = prev.clone();
        next2.retain(|i| i.id != "R-1");
        let mut tomb = item("R-1", ItemKind::Rule);
        tomb.deleted = true;
        tomb.deletion_reason = Some("合并入 R-2".into());
        next2.push(tomb);
        assert!(validate_id_continuity(&prev, &next2).is_ok());
        // 变更种类 → 失败
        let mut next3 = prev.clone();
        let ac = next3.iter_mut().find(|i| i.id == "AC-1").unwrap();
        ac.kind = ItemKind::Rule;
        assert!(validate_id_continuity(&prev, &next3).is_err());
    }

    #[test]
    fn parse_items_absent_is_empty() {
        let content = serde_json::json!({ "markdown": "x" });
        assert!(parse_items(&content).unwrap().is_empty());
        assert!(!run_convergence_checks(&parse_items(&content).unwrap()).is_empty());
    }
}
