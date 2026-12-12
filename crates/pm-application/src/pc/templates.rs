//! PC 领域 Markdown 模板注册表与显式结构校验。
//!
//! 校验只在调用方显式请求时执行；草稿写入入口暂不强制，避免在 Agent
//! 产物完成模板适配前改变现有写入行为。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PcTemplateSpec {
    pub key: &'static str,
    pub object_type: &'static str,
    pub required_headings: &'static [&'static str],
    pub optional_headings: &'static [&'static str],
}

const TEMPLATES: &[PcTemplateSpec] = &[
    PcTemplateSpec {
        key: "product-profile",
        object_type: "product_profile",
        required_headings: &["产品定位", "核心信息"],
        optional_headings: &["目标用户", "产品边界", "事实与来源", "待确认事项"],
    },
    PcTemplateSpec {
        key: "product-vision",
        object_type: "product_vision",
        required_headings: &["愿景陈述", "目标与价值"],
        optional_headings: &[
            "目标用户与场景",
            "战略方向",
            "非目标",
            "衡量方式",
            "假设与待确认事项",
        ],
    },
    PcTemplateSpec {
        key: "business-rule",
        object_type: "business_rule",
        required_headings: &["规则陈述", "适用范围"],
        optional_headings: &[
            "触发条件",
            "约束与例外",
            "执行结果",
            "依据与来源",
            "待确认事项",
        ],
    },
    PcTemplateSpec {
        key: "product-decision",
        object_type: "product_decision",
        required_headings: &["决策结论", "背景与问题", "方案评估", "决策理由"],
        optional_headings: &["影响范围", "后果与权衡", "证据与来源", "复审条件"],
    },
];

pub(super) fn template_for_key(key: &str) -> Option<&'static PcTemplateSpec> {
    TEMPLATES.iter().find(|template| template.key == key)
}

/// 验证指定模板的必需章节。未知模板键返回错误；不检查章节顺序或语义真实性。
pub fn validate_markdown_template(key: &str, markdown: &str) -> Result<(), String> {
    let template = template_for_key(key)
        .ok_or_else(|| format!("unknown PC Markdown template key `{key}`"))?;
    let mut in_fence = false;
    let mut headings = Vec::new();
    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let hashes = trimmed.chars().take_while(|ch| *ch == '#').count();
        if hashes == 0 || hashes > 6 {
            continue;
        }
        let heading = trimmed[hashes..].trim();
        if !heading.is_empty() {
            headings.push(heading.to_string());
        }
    }

    let missing: Vec<&str> = template
        .required_headings
        .iter()
        .copied()
        .filter(|required| !headings.iter().any(|heading| heading == required))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "PC template `{}` is missing required headings: {}",
            template.key,
            missing.join(", ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_contains_only_the_four_approved_object_types() {
        assert_eq!(TEMPLATES.len(), 4);
        assert_eq!(
            template_for_key("product-profile").unwrap().object_type,
            "product_profile"
        );
        assert_eq!(
            template_for_key("product-vision").unwrap().object_type,
            "product_vision"
        );
        assert_eq!(
            template_for_key("business-rule").unwrap().object_type,
            "business_rule"
        );
        assert_eq!(
            template_for_key("product-decision").unwrap().object_type,
            "product_decision"
        );
        assert!(template_for_key("business-process").is_none());
    }

    #[test]
    fn validator_accepts_required_headings_and_ignores_optional_headings() {
        let markdown = "# 业务规则\n\n## 规则陈述\n内容\n\n## 适用范围\n内容";
        assert!(validate_markdown_template("business-rule", markdown).is_ok());
    }

    #[test]
    fn validator_reports_missing_required_headings() {
        let error = validate_markdown_template("product-decision", "# 决策结论\n内容")
            .unwrap_err();
        assert!(error.contains("背景与问题"));
        assert!(error.contains("方案评估"));
        assert!(error.contains("决策理由"));
    }

    #[test]
    fn headings_inside_fenced_code_blocks_do_not_satisfy_requirements() {
        let markdown = "```markdown\n## 规则陈述\n## 适用范围\n```";
        assert!(validate_markdown_template("business-rule", markdown).is_err());
    }

    #[test]
    fn validator_rejects_unknown_template_key() {
        assert!(validate_markdown_template("not-registered", "").unwrap_err().contains("unknown"));
    }
}
