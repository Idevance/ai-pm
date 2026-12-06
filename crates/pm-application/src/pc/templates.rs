//! PC 对象 Markdown 模板资产与标题结构校验（PC 领域内部；就绪度报告阶段 B/C）。
//!
//! 范围与纪律：
//! * 首批强模板四类 = 领域裁决（2026-12-06）：`product_profile` / `product_vision` /
//!   `business_rule` / `product_decision`；`business_process` 第二批，snapshot 四类
//!   （0027 已废弃）不入注册表。
//! * 模板键 = `pc.object_type.doc_template_key`（kebab-case，字典为选择唯一依据，
//!   pc-document-format-v1 §2）；NULL/未知键 → 无模板 → 维持自由 Markdown 行为。
//! * 校验只看 **标题结构**（必需 H2 章节是否齐全），不是语义真实性校验；章节顺序、
//!   空行、标题大小写/空白差异、收尾 `#` 序列、代码块内 `#` 行一律不产生失败。
//! * 正文表达纪律（空值/未知信息）统一为「待澄清：…」条目——模板骨架内置该占位，
//!   校验不自动补写、不改写用户正文。
//! * 标题识别为 CommonMark ATX 的实用子集：前导空白 ≤3、1~6 个 `#`、fenced code
//!   block（``` / ~~~）内的行不参与；不做完整 Markdown AST 解析。
//! * **当前为兼容模式：校验只产出报告，不阻断写入**。启用强制校验的前提（未达成）：
//!   全部相关调用方（pm-ai identity prompt、人工/Agent 草稿、既有测试正文）已产出
//!   符合模板的正文并有证据；启用点 = `object.rs::upsert_object_draft` 一处由报告改
//!   报错，无需新机制。

/// 模板章节声明（canonical H2 标题 + 必需性 + 用途说明）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateSection {
    /// 章节正典标题（H2）；匹配时按 [`normalize_title`] 归一后比较。
    pub title: &'static str,
    /// true = 必需（缺失即校验失败）；false = 可选（缺失不失败）。
    pub required: bool,
    /// 章节用途说明（模板资产的一部分，供作者与 Agent 理解写什么）。
    pub purpose: &'static str,
}

/// PC 对象文档模板（版本化资产；内容只规定正文结构，不承载审批/发布状态事实）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcDocTemplate {
    /// 稳定模板键 = 字典 `doc_template_key` 值（kebab-case）。
    pub template_key: &'static str,
    /// 模板版本（模板章节语义变更时递增，与键解耦）。
    pub version: &'static str,
    /// 适用对象类型（`pc.object_type.type_key`）。
    pub object_type: &'static str,
    /// 章节声明（全部：必需 + 可选）。
    pub sections: &'static [TemplateSection],
    /// 空值/未知信息的表达规则。
    pub unknown_value_rule: &'static str,
    /// 模板骨架正文（含「待澄清」占位；供生成器与人工起步，校验不使用）。
    pub skeleton: &'static str,
}

/// 结构校验报告（兼容模式下随 [`super::ObjectUpsertReceipt`] 返回并进审计）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TemplateValidation {
    pub template_key: &'static str,
    pub template_version: &'static str,
    /// true = 必需章节齐全。
    pub ok: bool,
    /// 缺失的必需章节（正典标题，按模板声明顺序）。
    pub missing: Vec<String>,
    /// 未在模板中声明的 H2 章节（原文，仅报告，不失败——正文允许合理扩展）。
    pub unrecognized: Vec<String>,
}

/// 空值/未知信息的统一表达规则（四类模板共用）。
const UNKNOWN_RULE: &str =
    "未知或尚未确认的信息写「待澄清：…」条目，不得留空必需章节，不得编造事实";

const PROFILE_SECTIONS: &[TemplateSection] = &[
    TemplateSection {
        title: "产品定位",
        required: true,
        purpose: "一句话说明该产品是什么（领域与形态）",
    },
    TemplateSection {
        title: "目标用户",
        required: true,
        purpose: "产品服务的用户群体",
    },
    TemplateSection {
        title: "核心问题",
        required: false,
        purpose: "产品要解决的核心问题",
    },
    TemplateSection {
        title: "核心价值",
        required: false,
        purpose: "产品提供的核心价值主张",
    },
    TemplateSection {
        title: "产品边界",
        required: true,
        purpose: "明确不是什么（不做的范围）",
    },
    TemplateSection {
        title: "关键约束",
        required: false,
        purpose: "合规/技术/资源等关键约束",
    },
    TemplateSection {
        title: "未确认事项",
        required: false,
        purpose: "尚待确认的认知缺口（待澄清条目）",
    },
];

const VISION_SECTIONS: &[TemplateSection] = &[
    TemplateSection {
        title: "愿景陈述",
        required: true,
        purpose: "产品长期方向的陈述",
    },
    TemplateSection {
        title: "长期目标",
        required: false,
        purpose: "可度量的长期目标",
    },
    TemplateSection {
        title: "目标用户与价值",
        required: true,
        purpose: "为谁创造什么价值",
    },
    TemplateSection {
        title: "战略方向",
        required: false,
        purpose: "达成愿景的路径取舍",
    },
    TemplateSection {
        title: "非目标",
        required: false,
        purpose: "明确不追求的方向",
    },
    TemplateSection {
        title: "成功标准",
        required: false,
        purpose: "愿景达成的判据",
    },
    TemplateSection {
        title: "假设与未确认事项",
        required: false,
        purpose: "前提假设与待澄清条目",
    },
];

const RULE_SECTIONS: &[TemplateSection] = &[
    TemplateSection {
        title: "规则名称与目的",
        required: false,
        purpose: "规则的命名动机（通常与对象标题一致）",
    },
    TemplateSection {
        title: "适用范围",
        required: true,
        purpose: "规则约束的对象/流程/角色范围",
    },
    TemplateSection {
        title: "触发条件",
        required: true,
        purpose: "规则生效的条件",
    },
    TemplateSection {
        title: "规则内容",
        required: true,
        purpose: "规则本身的陈述",
    },
    TemplateSection {
        title: "例外情况",
        required: false,
        purpose: "规则不适用的例外",
    },
    TemplateSection {
        title: "冲突处理",
        required: false,
        purpose: "与其他规则冲突时的裁决方式",
    },
    TemplateSection {
        title: "来源与确认状态",
        required: false,
        purpose: "来源说明（不替代证据登记）与确认状态描述",
    },
];

const DECISION_SECTIONS: &[TemplateSection] = &[
    TemplateSection {
        title: "决策背景",
        required: true,
        purpose: "促成决策的背景事实",
    },
    TemplateSection {
        title: "待解决问题",
        required: false,
        purpose: "决策要解决的问题",
    },
    TemplateSection {
        title: "决策内容",
        required: true,
        purpose: "决定了什么",
    },
    TemplateSection {
        title: "考虑过的选项",
        required: false,
        purpose: "候选方案与取舍",
    },
    TemplateSection {
        title: "决策理由",
        required: true,
        purpose: "为什么选该方案",
    },
    TemplateSection {
        title: "影响与后果",
        required: false,
        purpose: "决策影响面与后续后果",
    },
    TemplateSection {
        title: "状态及确认依据",
        required: false,
        purpose: "状态描述与确认依据（不改变权威状态）",
    },
];

/// 模板注册表（模板键 → 资产一一对应；新增强模板在此追加并配字典键）。
const TEMPLATES: &[PcDocTemplate] = &[
    PcDocTemplate {
        template_key: "product-profile",
        version: "v1",
        object_type: "product_profile",
        sections: PROFILE_SECTIONS,
        unknown_value_rule: UNKNOWN_RULE,
        skeleton: concat!(
            "# {产品名}\n\n",
            "## 产品定位\n\n待澄清：这是什么系统（领域一句话）。\n\n",
            "## 目标用户\n\n待澄清：目标用户群体。\n\n",
            "## 核心问题\n\n待澄清：要解决的核心问题。\n\n",
            "## 核心价值\n\n待澄清：核心价值主张。\n\n",
            "## 产品边界\n\n待澄清：不是什么（不做的范围）。\n\n",
            "## 关键约束\n\n待澄清：关键约束。\n\n",
            "## 未确认事项\n\n待澄清：未确认事项清单。\n",
        ),
    },
    PcDocTemplate {
        template_key: "product-vision",
        version: "v1",
        object_type: "product_vision",
        sections: VISION_SECTIONS,
        unknown_value_rule: UNKNOWN_RULE,
        skeleton: concat!(
            "# {产品名} 产品愿景\n\n",
            "## 愿景陈述\n\n待澄清：愿景一句话。\n\n",
            "## 长期目标\n\n待澄清：长期目标。\n\n",
            "## 目标用户与价值\n\n待澄清：为谁创造什么价值。\n\n",
            "## 战略方向\n\n待澄清：战略方向。\n\n",
            "## 非目标\n\n待澄清：明确不追求的方向。\n\n",
            "## 成功标准\n\n待澄清：成功标准。\n\n",
            "## 假设与未确认事项\n\n待澄清：假设与未确认事项。\n",
        ),
    },
    PcDocTemplate {
        template_key: "business-rule",
        version: "v1",
        object_type: "business_rule",
        sections: RULE_SECTIONS,
        unknown_value_rule: UNKNOWN_RULE,
        skeleton: concat!(
            "# {规则名}\n\n",
            "## 规则名称与目的\n\n待澄清：规则目的。\n\n",
            "## 适用范围\n\n待澄清：适用范围。\n\n",
            "## 触发条件\n\n待澄清：触发条件。\n\n",
            "## 规则内容\n\n待澄清：规则内容。\n\n",
            "## 例外情况\n\n待澄清：例外情况。\n\n",
            "## 冲突处理\n\n待澄清：冲突处理。\n\n",
            "## 来源与确认状态\n\n待澄清：来源与确认状态。\n",
        ),
    },
    PcDocTemplate {
        template_key: "product-decision",
        version: "v1",
        object_type: "product_decision",
        sections: DECISION_SECTIONS,
        unknown_value_rule: UNKNOWN_RULE,
        skeleton: concat!(
            "# {决策名}\n\n",
            "## 决策背景\n\n待澄清：决策背景。\n\n",
            "## 待解决问题\n\n待澄清：待解决问题。\n\n",
            "## 决策内容\n\n待澄清：决策内容。\n\n",
            "## 考虑过的选项\n\n待澄清：考虑过的选项。\n\n",
            "## 决策理由\n\n待澄清：决策理由。\n\n",
            "## 影响与后果\n\n待澄清：影响与后果。\n\n",
            "## 状态及确认依据\n\n待澄清：状态及确认依据。\n",
        ),
    },
];

/// 按字典模板键解析模板（NULL/未知键 → None = 该类型维持自由 Markdown）。
pub fn resolve_template(doc_template_key: Option<&str>) -> Option<&'static PcDocTemplate> {
    let key = doc_template_key?;
    TEMPLATES.iter().find(|t| t.template_key == key)
}

/// 按对象类型解析模板（字典键映射的静态镜像；测试与生成器使用）。
pub fn template_for_object_type(object_type: &str) -> Option<&'static PcDocTemplate> {
    TEMPLATES.iter().find(|t| t.object_type == object_type)
}

/// 章节标题归一：trim、小写、连续空白折叠为单空格（顺序/空行/大小写不参与比较）。
fn normalize_title(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

struct Heading {
    level: u8,
    title: String,
}

/// 提取 ATX 标题（fenced code block 内的 `#` 行不算；前导空白 >3 不算；空标题不算）。
fn extract_headings(markdown: &str) -> Vec<Heading> {
    let mut headings = Vec::new();
    // 已开围栏的围栏字符（'`' 或 '~'）；None = 不在围栏内。
    let mut fence: Option<char> = None;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        let leading = line.len() - trimmed.len();
        if let Some(f) = fence {
            // 闭合围栏：仅由同一围栏字符 ≥3 个组成（忽略首尾空白）
            if leading <= 3 {
                let chars: Vec<char> = trimmed.chars().collect();
                if chars.len() >= 3 && chars.iter().all(|c| *c == f) {
                    fence = None;
                }
            }
            continue;
        }
        // 开围栏：≥3 个同一围栏字符开头（允许 info string，如 ```markdown）
        if leading <= 3 && (trimmed.starts_with("```") || trimmed.starts_with("~~~")) {
            fence = Some(trimmed.chars().next().unwrap_or('`'));
            continue;
        }
        if leading > 3 {
            continue;
        }
        // ATX 标题：1~6 个 `#` + 空白（或行尾）
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        if hashes == 0 || hashes > 6 {
            continue;
        }
        let rest = &trimmed[hashes..];
        if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
            continue;
        }
        let mut title = rest.trim().to_string();
        // 收尾闭合序列 ` ###`
        while title.ends_with('#') {
            title.pop();
        }
        let title = title.trim().to_string();
        if title.is_empty() {
            continue;
        }
        headings.push(Heading {
            level: hashes as u8,
            title,
        });
    }
    headings
}

/// 结构校验：必需 H2 章节齐全性（不是语义校验；不发现正文内容问题）。
pub fn validate_markdown(template: &PcDocTemplate, markdown: &str) -> TemplateValidation {
    let h2: Vec<(String, String)> = extract_headings(markdown)
        .iter()
        .filter(|h| h.level == 2)
        .map(|h| (h.title.clone(), normalize_title(&h.title)))
        .collect();
    let declared: Vec<String> = template
        .sections
        .iter()
        .map(|s| normalize_title(s.title))
        .collect();

    let missing: Vec<String> = template
        .sections
        .iter()
        .filter(|s| s.required && !h2.iter().any(|(_, n)| *n == normalize_title(s.title)))
        .map(|s| s.title.to_string())
        .collect();
    let unrecognized: Vec<String> = h2
        .iter()
        .filter(|(_, n)| !declared.contains(n))
        .map(|(raw, _)| raw.clone())
        .collect();

    TemplateValidation {
        template_key: template.template_key,
        template_version: template.version,
        ok: missing.is_empty(),
        missing,
        unrecognized,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_templates_load_and_map() {
        assert_eq!(TEMPLATES.len(), 4);
        for t in TEMPLATES {
            // 模板键与对象类型可互查（键唯一、类型唯一）
            assert_eq!(
                resolve_template(Some(t.template_key)).map(|x| x.object_type),
                Some(t.object_type),
                "key {}",
                t.template_key
            );
            assert_eq!(
                template_for_object_type(t.object_type).map(|x| x.template_key),
                Some(t.template_key)
            );
        }
        assert_eq!(
            template_for_object_type("product_profile")
                .unwrap()
                .template_key,
            "product-profile"
        );
        assert_eq!(
            template_for_object_type("product_vision")
                .unwrap()
                .template_key,
            "product-vision"
        );
        assert_eq!(
            template_for_object_type("business_rule")
                .unwrap()
                .template_key,
            "business-rule"
        );
        assert_eq!(
            template_for_object_type("product_decision")
                .unwrap()
                .template_key,
            "product-decision"
        );
        // NULL / 未知键 → 无模板
        assert_eq!(resolve_template(None), None);
        assert_eq!(resolve_template(Some("")), None);
        assert_eq!(resolve_template(Some("no-such-template")), None);
    }

    /// 未配置模板的活跃类型与已废弃 snapshot 类型都不入注册表。
    #[test]
    fn unconfigured_and_deprecated_types_have_no_template() {
        for t in [
            "business_domain",
            "business_capability",
            "feature_module",
            "feature",
            "actor",
            "scenario",
            "business_process", // 第二批
            "page",
            "interaction",
            "domain_object",
            // 0027 已废弃 snapshot 四类
            "repository",
            "tech_stack",
            "delivery_activity",
            "module",
        ] {
            assert!(
                template_for_object_type(t).is_none(),
                "{t} must not have a template"
            );
        }
    }

    /// 模板骨架自洽：每个声明章节都在骨架里以 H2 出现，且骨架本身校验通过。
    #[test]
    fn skeleton_is_self_consistent() {
        for t in TEMPLATES {
            let report = validate_markdown(t, t.skeleton);
            assert!(
                report.ok,
                "{} skeleton must satisfy its own template: {:?}",
                t.template_key, report.missing
            );
            assert!(report.missing.is_empty());
            assert!(report.unrecognized.is_empty());
            for s in t.sections {
                let as_h2 = format!("## {}", s.title);
                assert!(
                    t.skeleton.contains(&as_h2),
                    "{} skeleton misses {}",
                    t.template_key,
                    s.title
                );
            }
        }
    }

    #[test]
    fn missing_required_sections_detected() {
        let t = template_for_object_type("product_profile").unwrap();
        let report = validate_markdown(t, "# 产品画像\n\n只有定位。\n\n## 产品定位\n");
        assert!(!report.ok);
        assert!(report.missing.contains(&"目标用户".to_string()));
        assert!(report.missing.contains(&"产品边界".to_string()));
        assert!(!report.missing.contains(&"产品定位".to_string()));
        assert_eq!(report.template_key, "product-profile");
        assert_eq!(report.template_version, "v1");
    }

    #[test]
    fn complete_document_passes_regardless_of_order_whitespace_and_case() {
        let t = template_for_object_type("business_rule").unwrap();
        // 乱序 + 多空行 + 收尾 ## 闭合 + 标题内多余空白
        let doc = concat!(
            "# 规则\n\n",
            "## 规则内容 ##\n\n正文。\n\n\n\n",
            "## 来源与确认状态\n\n待澄清。\n\n",
            "## 适用范围\n\n全团队。\n\n",
            "## 触发条件\n\n当 X 时。\n\n",
            "## 冲突处理\n\n待澄清。\n\n",
            "## 例外情况\n\n待澄清。\n\n",
            "## 规则名称与目的\n\n待澄清。\n",
        );
        let report = validate_markdown(t, doc);
        assert!(report.ok, "missing: {:?}", report.missing);
        assert!(report.missing.is_empty());
        assert!(report.unrecognized.is_empty());
    }

    #[test]
    fn optional_absence_and_extra_sections_reported_not_failing() {
        let t = template_for_object_type("product_decision").unwrap();
        let doc = concat!(
            "# 决策\n\n",
            "## 决策背景\n\n背景。\n\n",
            "## 决策内容\n\n内容。\n\n",
            "## 决策理由\n\n理由。\n\n",
            "## 团队备注\n\n模板外章节。\n",
        );
        let report = validate_markdown(t, doc);
        assert!(
            report.ok,
            "optional sections must not fail: {:?}",
            report.missing
        );
        assert_eq!(report.unrecognized, vec!["团队备注".to_string()]);
    }

    #[test]
    fn heading_extraction_ignores_fences_h1_and_h3() {
        let t = template_for_object_type("product_vision").unwrap();
        let doc = concat!(
            "# 产品愿景\n\n",
            "```markdown\n",
            "## 愿景陈述\n",
            "```\n\n",
            "    ## 目标用户与价值\n\n", // 前导 4 空格：不算标题
            "### 愿景陈述\n\n",          // H3 不满足 H2 必需节
            "## 愿景陈述\n\n",           // 真正的 H2
            "# 愿景陈述\n",              // H1 不算章节
        );
        let report = validate_markdown(t, doc);
        // 只有「愿景陈述」在位；「目标用户与价值」缺失；代码块/缩进/H1/H3 均未误判
        assert!(!report.ok);
        assert_eq!(report.missing, vec!["目标用户与价值".to_string()]);
        assert!(report.unrecognized.is_empty(), "{:?}", report.unrecognized);
    }
}
