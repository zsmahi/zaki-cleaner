//! Lecture stricte des règles intégrées (format TOML).

use std::time::Duration;

use serde::Deserialize;
use zaki_domain::{Platform, ProposedAction, RiskLevel, RootVar, Rule, RuleId};

/// Schéma 2 : `used_by` obligatoire. Schéma 1 : ce champ n'existe pas.
const SCHEMA_VERSIONS: [u32; 2] = [1, 2];
const BUILTIN: [&str; 5] = [
    include_str!("../rules/temp-user.toml"),
    include_str!("../rules/npm-cache.toml"),
    include_str!("../rules/nuget-http.toml"),
    include_str!("../rules/vscode-vsix.toml"),
    include_str!("../rules/pip-http.toml"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleError {
    Syntax(String),
    UnsupportedSchema(u32),
    NoPlatform,
    /// Champ vide ou fait d'espaces.
    EmptyField(&'static str),
    DuplicatePlatform,
    ZeroMinAge,
    /// Schéma 2 sans `used_by`.
    MissingUsedBy,
}

/// Règles livrées avec le binaire ; aucun fichier externe n'est lu en v0.1.
pub fn builtin_rules() -> Result<Vec<Rule>, RuleError> {
    BUILTIN.into_iter().map(parse_rule).collect()
}

/// Règles livrées pour `platform`, dans le même ordre.
pub fn rules_for(platform: Platform) -> Result<Vec<Rule>, RuleError> {
    let mut rules = builtin_rules()?;
    rules.retain(|rule| rule.platforms.contains(&platform));
    Ok(rules)
}

pub fn parse_rule(source: &str) -> Result<Rule, RuleError> {
    // La version se lit seule d'abord : un schéma futur peut avoir d'autres champs.
    let probe: SchemaProbe = toml::from_str(source).map_err(syntax)?;
    if !SCHEMA_VERSIONS.contains(&probe.schema_version) {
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
    let used_by = match (dto.schema_version, dto.used_by) {
        (1, None) => Vec::new(),
        (1, Some(_)) => {
            return Err(RuleError::Syntax(
                "« used_by » demande « schema_version = 2 »".into(),
            ));
        }
        (_, None) => return Err(RuleError::MissingUsedBy),
        (_, Some(names)) if names.is_empty() || names.iter().any(|n| n.trim().is_empty()) => {
            return Err(RuleError::EmptyField("used_by"));
        }
        (_, Some(names)) => names,
    };
    Ok(Rule {
        id: RuleId(dto.id),
        version: dto.version,
        platforms,
        root: dto.root.into(),
        min_age: Duration::from_secs(u64::from(dto.min_age_days) * 24 * 60 * 60),
        risk: dto.risk.into(),
        action: dto.action.into(),
        explanation: dto.explanation,
        used_by,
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
    schema_version: u32,
    id: String,
    version: u32,
    platforms: Vec<PlatformDto>,
    root: RootDto,
    min_age_days: u32,
    risk: RiskDto,
    action: ActionDto,
    explanation: String,
    used_by: Option<Vec<String>>,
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
    NpmCache,
    NugetHttp,
    VscodeVsix,
    PipHttp,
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
            RootDto::NpmCache => Self::NpmCache,
            RootDto::NugetHttp => Self::NugetHttp,
            RootDto::VscodeVsix => Self::VscodeVsix,
            RootDto::PipHttp => Self::PipHttp,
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
        let src = VALID.replace("schema_version = 1", "schema_version = 3");
        assert!(matches!(
            parse_rule(&src),
            Err(RuleError::UnsupportedSchema(3))
        ));
    }

    const CACHES: [(&str, RootVar); 4] = [
        ("npm.cache", RootVar::NpmCache),
        ("nuget.http", RootVar::NugetHttp),
        ("vscode.vsix", RootVar::VscodeVsix),
        ("pip.http", RootVar::PipHttp),
    ];

    #[test]
    fn cache_rules_are_low_risk_quarantine_windows_only() {
        let rules = builtin_rules().unwrap();
        assert_eq!(rules.len(), 1 + CACHES.len());
        for (id, root) in CACHES {
            let rule = rules.iter().find(|rule| rule.id.0 == id).unwrap();
            assert_eq!(rule.root, root);
            assert_eq!(rule.version, 1);
            assert_eq!(rule.platforms, [Platform::Windows]);
            assert_eq!(rule.min_age, Duration::from_secs(7 * 24 * 60 * 60));
            assert_eq!(rule.risk, RiskLevel::Low);
            assert_eq!(rule.action, ProposedAction::Quarantine);
            // Hors ligne, une installation peut échouer : la règle le dit.
            assert!(rule.explanation.contains("ors ligne"), "{id}");
            // L'âge n'est pas celui de la dernière utilisation : la règle le dit aussi.
            let age = "L'âge compte depuis le téléchargement : \
                       des fichiers utilisés récemment peuvent être pris.";
            assert!(rule.explanation.contains(age), "{id}");
        }
    }

    /// Un nom de règle contient un point : jamais confondu avec un numéro d'élément
    /// ni avec un mot de la ligne de commande.
    #[test]
    fn rule_ids_are_unique_and_have_a_dot() {
        let mut ids: Vec<_> = builtin_rules()
            .unwrap()
            .into_iter()
            .map(|r| r.id.0)
            .collect();
        assert!(ids.iter().all(|id| id.contains('.')));
        let count = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), count);
    }

    #[test]
    fn rules_for_keeps_only_the_platform() {
        let ids = |platform| -> Vec<String> {
            let rules = rules_for(platform).unwrap();
            rules.into_iter().map(|rule| rule.id.0).collect()
        };
        assert_eq!(ids(Platform::Linux), ["temp.user"]);
        assert_eq!(ids(Platform::MacOs), ["temp.user"]);
        assert_eq!(ids(Platform::Windows).len(), 5);
    }

    /// Processus du plan (section 3).
    #[test]
    fn cache_rules_name_their_tools() {
        let rules = builtin_rules().unwrap();
        let used_by = |id: &str| -> Vec<String> {
            rules
                .iter()
                .find(|rule| rule.id.0 == id)
                .unwrap()
                .used_by
                .clone()
        };
        assert_eq!(used_by("temp.user"), Vec::<String>::new());
        assert_eq!(used_by("npm.cache"), ["node.exe"]);
        assert_eq!(
            used_by("nuget.http"),
            ["devenv.exe", "MSBuild.exe", "dotnet.exe", "nuget.exe"]
        );
        assert_eq!(used_by("vscode.vsix"), ["Code.exe"]);
        assert_eq!(
            used_by("pip.http"),
            ["pip.exe", "python.exe", "pythonw.exe", "py.exe"]
        );
    }

    #[test]
    fn schema_2_requires_used_by() {
        let schema_2 = VALID.replace("schema_version = 1", "schema_version = 2");
        assert_eq!(parse_rule(&schema_2), Err(RuleError::MissingUsedBy));
        let with = |list: &str| parse_rule(&format!("{schema_2}\nused_by = {list}"));
        assert_eq!(with(r#"["a.exe"]"#).unwrap().used_by, ["a.exe"]);
        assert_eq!(with("[]"), Err(RuleError::EmptyField("used_by")));
        assert_eq!(
            with(r#"["a.exe", " "]"#),
            Err(RuleError::EmptyField("used_by"))
        );
        // Schéma 1 : le champ n'existe pas.
        let schema_1 = format!("{VALID}\nused_by = [\"a.exe\"]");
        assert!(matches!(parse_rule(&schema_1), Err(RuleError::Syntax(_))));
    }

    #[test]
    fn unknown_field_is_refused() {
        for source in BUILTIN {
            let source = format!("{source}\nroot_path = 'C:\\'");
            assert!(matches!(parse_rule(&source), Err(RuleError::Syntax(_))));
        }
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
            VALID.replace("schema_version = 1", "schema_version = 3")
        );
        assert!(matches!(
            parse_rule(&src),
            Err(RuleError::UnsupportedSchema(3))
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
