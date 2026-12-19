//! DEV-TASK-074 — 071 落地：Requirement 修订内容结构化与收敛检查。
//!
//! 设计基线：`dev-ai-om` `docs/设计/需求-澄清收敛与修订内容结构设计-V1-2026-12-18.md`
//! （Owner 已接受，blob `759d817b`；DEV-决策-009/010；C9 见 2026-12-19 修订与
//! DEV-决策-012）。
//!
//! 修订 `content`（JSONB）在此模型下携带 `items` 数组：五类内容条目
//! （NG/R/EX/A/Q）加 AC 验收标准与 D 决策引用，条目标识跨修订稳定
//! （只增不减、不复用、删除留痕）。C1–C9 为机械检查，挂在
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

/// "不单独验收"标注（071 §6 C9、§7.2；DEV-决策-012/013：规则没有被任何验收
/// 标准覆盖时，写明理由并指向它所依据的 NG/Q/D/R/AC——R 依据要求所引规则
/// 自身满足 C9 覆盖，AC 依据要求所引验收标准存在）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoAcceptanceMark {
    pub reason: String,
    /// 依据条目（NG/Q/D/R/AC）标识。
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
    /// Rule 的"不单独验收"标注（C9）。
    #[serde(default)]
    pub no_acceptance: Option<NoAcceptanceMark>,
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

    /// 条目的全部出站引用：`refs`、延期/标注的依据、取代指向。C8 的引用
    /// 完整性检查与影响闭包（072 §6 第 1 步）共用这一张边表。
    pub fn outgoing_references(&self) -> impl Iterator<Item = &str> {
        self.refs
            .iter()
            .chain(self.basis.iter())
            .chain(self.no_example.iter().flat_map(|m| m.based_on.iter()))
            .chain(self.no_acceptance.iter().flat_map(|m| m.based_on.iter()))
            .chain(self.superseded_by.iter())
            .map(String::as_str)
    }
}

/// 依据是否至少指向一条现存（未删除）的 NG、Q 或 D。C3 的"无例子"标注使用。
fn cites_ng_q_d(items: &[ClarityItem], based_on: &[String]) -> bool {
    based_on.iter().any(|b| {
        has_ref(
            items,
            b,
            &[
                ItemKind::NonGoal,
                ItemKind::OpenQuestion,
                ItemKind::DecisionRef,
            ],
        )
    })
}

/// "不单独验收"依据是否有效（DEV-决策-013 U1R-05/05a/05b）：至少一条依据
/// 满足下列之一——`NG`/`Q`/`D` 现存；`R` 现存**且自身满足 C9 覆盖**（豁免
/// 规则不得作为依据，防互相豁免环——推论链一跳落地到真实覆盖）；`AC` 现存。
/// `EX` 不是有效依据（检查本规则且被 AC 引用的例子本身已使 C9 满足；未被
/// 引用的例子太弱）。
fn cites_valid_no_acceptance_basis(items: &[ClarityItem], based_on: &[String]) -> bool {
    based_on
        .iter()
        .any(|b| match live(items).find(|i| i.id == *b) {
            Some(item) => match item.kind {
                ItemKind::NonGoal | ItemKind::OpenQuestion | ItemKind::DecisionRef => true,
                ItemKind::AcceptanceCriterion => true,
                ItemKind::Rule => !acceptance_criteria_covering_rule(items, b).is_empty(),
                ItemKind::Example | ItemKind::Assumption => false,
            },
            None => false,
        })
}

/// 覆盖某条规则的验收标准（DEV-决策-012 U-1a）：验收标准直接指向该规则，
/// 或指向一个检查该规则的例子（`AC`→`R` 或 `AC`→`EX`→`R`）。只计未删除的
/// 条目。返回验收标准标识，按修订内的出现顺序。071 的 C9、072 §6 的影响
/// 闭包、073 的 C1 取交付方都以这一函数为覆盖关系的唯一定义。
pub fn acceptance_criteria_covering_rule<'a>(
    items: &'a [ClarityItem],
    rule_id: &str,
) -> Vec<&'a str> {
    let checking_examples: Vec<&str> = live(items)
        .filter(|i| i.kind == ItemKind::Example && i.refs.iter().any(|x| x == rule_id))
        .map(|i| i.id.as_str())
        .collect();
    live(items)
        .filter(|i| i.kind == ItemKind::AcceptanceCriterion)
        .filter(|a| {
            a.refs
                .iter()
                .any(|x| x == rule_id || checking_examples.contains(&x.as_str()))
        })
        .map(|i| i.id.as_str())
        .collect()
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

/// C1–C9（071 §6；C9 见 DEV-决策-012）。全部通过返回空表。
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
                if !cites_ng_q_d(items, &mark.based_on) {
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
        for r in i.outgoing_references() {
            if !live(items).any(|x| x.id == r) {
                v.push(Violation {
                    check: "C8",
                    item: Some(i.id.clone()),
                    message: format!("reference {r:?} does not exist or is deleted"),
                });
            }
        }
    }

    // C9：每条规则被至少一条验收标准覆盖（直接指向，或经检查该规则的例子），
    // 或有"不单独验收"标注（理由+依据 NG/Q/D）。
    for r in live(items).filter(|i| i.kind == ItemKind::Rule) {
        if !acceptance_criteria_covering_rule(items, &r.id).is_empty() {
            continue;
        }
        match &r.no_acceptance {
            Some(mark) => {
                if mark.reason.trim().is_empty() {
                    v.push(Violation {
                        check: "C9",
                        item: Some(r.id.clone()),
                        message: "no-acceptance mark needs a reason".into(),
                    });
                }
                if !cites_valid_no_acceptance_basis(items, &mark.based_on) {
                    v.push(Violation {
                        check: "C9",
                        item: Some(r.id.clone()),
                        message: "no-acceptance mark must cite an existing NG, Q, D, R (itself \
                                  covered) or AC"
                            .into(),
                    });
                }
            }
            None => v.push(Violation {
                check: "C9",
                item: Some(r.id.clone()),
                message: "rule is covered by no acceptance criterion and has no \
                          no-acceptance mark"
                    .into(),
            }),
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
            no_acceptance: None,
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

    /// 071 §9 示例形态：验收标准指向例子，例子检查规则（AC→EX→R）。
    fn canonical_via_example() -> Vec<ClarityItem> {
        let ng = item("NG-1", ItemKind::NonGoal);
        let mut r1 = item("R-1", ItemKind::Rule);
        r1.source = Some("owner".into());
        let mut r2 = item("R-2", ItemKind::Rule);
        r2.source = Some("owner".into());
        let mut ex1 = item("EX-1", ItemKind::Example);
        ex1.origin = Some("owner".into());
        ex1.refs = vec!["R-1".into(), "R-2".into()];
        let mut ac1 = item("AC-1", ItemKind::AcceptanceCriterion);
        ac1.refs = vec!["EX-1".into()];
        ac1.verification = Some("界面场景".into());
        vec![ng, r1, r2, ex1, ac1]
    }

    #[test]
    fn c9_rule_covered_directly_or_via_example_passes() {
        // AC→R
        assert!(run_convergence_checks(&sample_passing()).is_empty());
        // AC→EX→R；一个例子检查两条规则，两条都算被覆盖。
        assert!(run_convergence_checks(&canonical_via_example()).is_empty());
        assert_eq!(
            acceptance_criteria_covering_rule(&canonical_via_example(), "R-2"),
            vec!["AC-1"]
        );
    }

    #[test]
    fn c9_uncovered_rule_blocks_until_marked() {
        let mut items = sample_passing();
        let mut r2 = item("R-2", ItemKind::Rule);
        r2.no_example = Some(NoExampleMark {
            reason: "内部约束".into(),
            based_on: vec!["NG-1".into()],
        });
        items.push(r2.clone());
        // 有"无例子"豁免，但没有任何验收标准覆盖 → C9 阻断。
        assert!(run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C9" && x.item.as_deref() == Some("R-2")));

        // 标注缺理由 → C9。
        r2.no_acceptance = Some(NoAcceptanceMark {
            reason: "  ".into(),
            based_on: vec!["NG-1".into()],
        });
        items.pop();
        items.push(r2.clone());
        assert!(run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C9" && x.item.as_deref() == Some("R-2")));

        // 标注依据不存在 → C9；依据同时进入 C8 的引用完整性。
        r2.no_acceptance = Some(NoAcceptanceMark {
            reason: "由架构评审保障".into(),
            based_on: vec!["NG-9".into()],
        });
        items.pop();
        items.push(r2.clone());
        let v = run_convergence_checks(&items);
        assert!(v
            .iter()
            .any(|x| x.check == "C9" && x.item.as_deref() == Some("R-2")));
        assert!(v
            .iter()
            .any(|x| x.check == "C8" && x.item.as_deref() == Some("R-2")));

        // 标注完整（理由 + 现存 NG 依据）→ 无 C9、无 C8。
        r2.no_acceptance = Some(NoAcceptanceMark {
            reason: "由架构评审保障".into(),
            based_on: vec!["NG-1".into()],
        });
        items.pop();
        items.push(r2);
        let v = run_convergence_checks(&items);
        assert!(!v.iter().any(|x| x.check == "C9" || x.check == "C8"));
    }

    #[test]
    fn c9_r_ac_basis_kinds_per_dev_decision_013() {
        // 071 §9 形态：AC-1 经 EX-1 覆盖 R-1、R-2（R-1/R-2 满足 C9 覆盖）。
        let mut items = canonical_via_example();

        // ① R 依据（所引规则 R-1 自身被覆盖）→ 有效，无 C9。
        let mut r3 = item("R-3", ItemKind::Rule);
        r3.no_acceptance = Some(NoAcceptanceMark {
            reason: "R-3 是 R-1 的推论，AC-1 经 EX-1 间接检验".into(),
            based_on: vec!["R-1".into()],
        });
        items.push(r3.clone());
        assert!(!run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C9" && x.item.as_deref() == Some("R-3")));

        // ② 防循环：R-4 引用豁免规则 R-3（自身无覆盖）→ 无效，C9 触发。
        let mut r4 = item("R-4", ItemKind::Rule);
        r4.no_acceptance = Some(NoAcceptanceMark {
            reason: "R-4 是 R-3 的推论".into(),
            based_on: vec!["R-3".into()],
        });
        items.push(r4);
        assert!(run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C9" && x.item.as_deref() == Some("R-4")));

        // ③ AC 依据（所引 AC 现存）→ 有效。
        let mut r5 = item("R-5", ItemKind::Rule);
        r5.no_acceptance = Some(NoAcceptanceMark {
            reason: "AC-1 的边界用例间接检验".into(),
            based_on: vec!["AC-1".into()],
        });
        items.push(r5.clone());
        assert!(!run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C9" && x.item.as_deref() == Some("R-5")));

        // ④ EX 依据 → 无效（DEV-决策-013 U1R-05c：不在允许集）。
        let mut r6 = item("R-6", ItemKind::Rule);
        r6.no_acceptance = Some(NoAcceptanceMark {
            reason: "EX-1 覆盖了它".into(),
            based_on: vec!["EX-1".into()],
        });
        items.push(r6);
        assert!(run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C9" && x.item.as_deref() == Some("R-6")));
    }

    #[test]
    fn c9_r_basis_invalid_when_cited_rule_uncovered() {
        // 所引规则自身未被覆盖（它自己都带豁免标注）→ R 依据无效。
        let mut items = canonical_via_example();
        let mut r3 = item("R-3", ItemKind::Rule);
        r3.no_acceptance = Some(NoAcceptanceMark {
            reason: "内部约束".into(),
            based_on: vec!["NG-1".into()],
        });
        items.push(r3.clone());
        let mut r4 = item("R-4", ItemKind::Rule);
        r4.no_acceptance = Some(NoAcceptanceMark {
            reason: "R-4 是 R-3 的推论".into(),
            based_on: vec!["R-3".into()],
        });
        items.push(r4);
        assert!(run_convergence_checks(&items)
            .iter()
            .any(|x| x.check == "C9" && x.item.as_deref() == Some("R-4")));
    }

    #[test]
    fn no_acceptance_field_is_optional_in_json() {
        // 已确认修订的内容没有该字段，必须仍能解析（DEV-决策-012 U-1c 不追溯）。
        let legacy: Vec<ClarityItem> = serde_json::from_value(
            serde_json::json!([{ "id": "R-1", "kind": "rule", "text": "t" }]),
        )
        .unwrap();
        assert!(legacy[0].no_acceptance.is_none());
        let marked: Vec<ClarityItem> = serde_json::from_value(serde_json::json!([
            {
                "id": "R-1",
                "kind": "rule",
                "text": "t",
                "no_acceptance": { "reason": "由架构评审保障", "based_on": ["NG-1"] }
            }
        ]))
        .unwrap();
        assert_eq!(
            marked[0].no_acceptance.as_ref().unwrap().based_on,
            vec!["NG-1".to_string()]
        );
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
