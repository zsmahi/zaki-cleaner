//! Lecture stricte des règles intégrées (format TOML).

use std::time::Duration;

use serde::Deserialize;
use zaki_domain::{Platform, ProposedAction, RiskLevel, RootVar, Rule, RuleId};

const SCHEMA_VERSION: u32 = 1;
const BUILTIN: [&str; 1] = [include_str!("../rules/temp-user.toml")];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleError {
    Syntax(String),
    UnsupportedSchema(u32),
    NoPlatform,
    /// Champ vide ou fait d'espaces.
    EmptyField(&'static str),
    DuplicatePlatform,
    ZeroMinAge,
}

/// Règles livrées avec le binaire ; aucun fichier externe n'est lu en v0.1.
pub fn builtin_rules() -> Result<Vec<Rule>, RuleError> {
    BUILTIN.into_iter().map(parse_rule).collect()
}

pub fn parse_rule(source: &str) -> Result<Rule, RuleError> {
    // La version se lit seule d'abord : un schéma futur peut avoir d'autres champs.
    let probe: SchemaProbe = toml::from_str(source).map_err(syntax)?;
    if probe.schema_version != SCHEMA_VERSION {
        return Err(RuleError::UnsupportedSchema(probe.schema_version));
    }
    let dto: RuleDto = toml::from_str(source).map_err(syntax)?;
    if dto.platforms.is_empty() {
        return Err(RuleError::NoPlatform);
    }
    for (name, value) in [("id", &dto.id), ("explanation", &dto.explanation)] {
        if value.trim().is_empty() {
            return Err(RuleError::EmptyField(name));
        }
    }
    if dto.min_age_days == 0 {
        return Err(RuleError::ZeroMinAge);
    }
    let platforms: Vec<Platform> = dto.platforms.into_iter().map(Into::into).collect();
    if (1..platforms.len()).any(|i| platforms[..i].contains(&platforms[i])) {
        return Err(RuleError::DuplicatePlatform);
    }
    Ok(Rule {
        id: RuleId(dto.id),
        version: dto.version,
        platforms,
        root: dto.root.into(),
        min_age: Duration::from_secs(u64::from(dto.min_age_days) * 24 * 60 * 60),
        risk: dto.risk.into(),
        action: dto.action.into(),
        explanation: dto.explanation,
    })
}

fn syntax(error: toml::de::Error) -> RuleError {
    RuleError::Syntax(error.to_string())
}

#[derive(Deserialize)]
struct SchemaProbe {
    schema_version: u32,
}

// Le domaine ne dépend pas de serde : ces miroirs fixent le vocabulaire du fichier.

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleDto {
    #[expect(
        dead_code,
        reason = "lu par SchemaProbe ; déclaré pour deny_unknown_fields"
    )]
    schema_version: u32,
    id: String,
    version: u32,
    platforms: Vec<PlatformDto>,
    root: RootDto,
    min_age_days: u32,
    risk: RiskDto,
    action: ActionDto,
    explanation: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum PlatformDto {
    Windows,
    MacOs,
    Linux,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RootDto {
    UserTemp,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum RiskDto {
    Low,
    Medium,
    High,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum ActionDto {
    Delete,
    Quarantine,
}

impl From<PlatformDto> for Platform {
    fn from(dto: PlatformDto) -> Self {
        match dto {
            PlatformDto::Windows => Self::Windows,
            PlatformDto::MacOs => Self::MacOs,
            PlatformDto::Linux => Self::Linux,
        }
    }
}

impl From<RootDto> for RootVar {
    fn from(dto: RootDto) -> Self {
        match dto {
            RootDto::UserTemp => Self::UserTemp,
        }
    }
}

impl From<RiskDto> for RiskLevel {
    fn from(dto: RiskDto) -> Self {
        match dto {
            RiskDto::Low => Self::Low,
            RiskDto::Medium => Self::Medium,
            RiskDto::High => Self::High,
        }
    }
}

impl From<ActionDto> for ProposedAction {
    fn from(dto: ActionDto) -> Self {
        match dto {
            ActionDto::Delete => Self::Delete,
            ActionDto::Quarantine => Self::Quarantine,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = BUILTIN[0];

    #[test]
    fn loads_builtin_rules() {
        assert_eq!(builtin_rules().unwrap()[0].id.0, "temp.user");
    }

    #[test]
    fn temp_files_go_to_quarantine() {
        assert!(matches!(
            builtin_rules().unwrap()[0].action,
            ProposedAction::Quarantine
        ));
    }

    #[test]
    fn rejects_unknown_field() {
        let src = format!("{VALID}\ncommand = \"rm -rf /\"");
        assert!(matches!(parse_rule(&src), Err(RuleError::Syntax(_))));
    }

    #[test]
    fn rejects_free_path_as_root() {
        let src = VALID.replace("\"user_temp\"", "\"/etc\"");
        assert!(matches!(parse_rule(&src), Err(RuleError::Syntax(_))));
    }

    #[test]
    fn rejects_future_schema() {
        let src = VALID.replace("schema_version = 1", "schema_version = 2");
        assert!(matches!(
            parse_rule(&src),
            Err(RuleError::UnsupportedSchema(2))
        ));
    }

    #[test]
    fn rejects_empty_platforms() {
        let src = VALID.replace(r#"["windows", "macos", "linux"]"#, "[]");
        assert!(matches!(parse_rule(&src), Err(RuleError::NoPlatform)));
    }

    #[test]
    fn reports_future_schema_before_its_new_fields() {
        let src = format!(
            "{}\nnew_field = 1",
            VALID.replace("schema_version = 1", "schema_version = 2")
        );
        assert!(matches!(
            parse_rule(&src),
            Err(RuleError::UnsupportedSchema(2))
        ));
    }

    #[test]
    fn rejects_empty_id() {
        let src = VALID.replace("id = \"temp.user\"", "id = \"  \"");
        assert_eq!(parse_rule(&src), Err(RuleError::EmptyField("id")));
    }

    #[test]
    fn rejects_empty_explanation() {
        let src = VALID.replace("Fichiers temporaires âgés d'au moins 7 jours.", " \\t ");
        assert_eq!(parse_rule(&src), Err(RuleError::EmptyField("explanation")));
    }

    #[test]
    fn rejects_duplicate_platform() {
        let src = VALID.replace(
            r#"["windows", "macos", "linux"]"#,
            r#"["linux", "windows", "linux"]"#,
        );
        assert_eq!(parse_rule(&src), Err(RuleError::DuplicatePlatform));
    }

    #[test]
    fn rejects_zero_min_age() {
        let src = VALID.replace("min_age_days = 7", "min_age_days = 0");
        assert_eq!(parse_rule(&src), Err(RuleError::ZeroMinAge));
    }
}
