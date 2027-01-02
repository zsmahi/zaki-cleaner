//! Lecture stricte des règles intégrées (format TOML).

use std::time::Duration;

use serde::Deserialize;
use zaki_domain::{Platform, ProposedAction, RiskLevel, RootVar, Rule, RuleId};

/// Schéma 1 : un âge minimal. Schéma 2 : `used_by` en plus, obligatoire. Schéma 3 : tout le
/// cache d'un navigateur fermé, sans âge ; seulement pour une racine de navigateur (ADR 0010).
const SCHEMA_VERSIONS: [u32; 3] = [1, 2, 3];
const BUILTIN: [&str; 12] = [
    include_str!("../rules/temp-user.toml"),
    include_str!("../rules/npm-cache.toml"),
    include_str!("../rules/nuget-http.toml"),
    include_str!("../rules/vscode-vsix.toml"),
    include_str!("../rules/pip-http.toml"),
    include_str!("../rules/chrome-cache.toml"),
    include_str!("../rules/edge-cache.toml"),
    include_str!("../rules/brave-cache.toml"),
    include_str!("../rules/opera-cache.toml"),
    include_str!("../rules/vivaldi-cache.toml"),
    include_str!("../rules/huggingface-models.toml"),
    include_str!("../rules/whisper-models.toml"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleError {
    /// Message de `toml`, en anglais.
    Syntax(String),
    Refused(RuleProblem),
    UnsupportedSchema(u32),
    NoPlatform,
    /// Champ vide ou fait d'espaces.
    EmptyField(&'static str),
    DuplicatePlatform,
    ZeroMinAge,
    /// Schéma 2 sans `used_by`.
    MissingUsedBy,
}

/// Champs qui ne vont pas avec le schéma.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleProblem {
    /// Le schéma 3 et une racine de navigateur vont toujours ensemble.
    BrowserSchema,
    /// « min_age_days » ou « used_by » au schéma 3.
    AgeInSchema3,
    WholeCacheNotTrue,
    SkipIfOpenMissing,
    /// « whole_cache » ou « skip_if_open » hors du schéma 3.
    BrowserFields,
    MinAgeMissing,
    /// « used_by » au schéma 1.
    UsedByInSchema1,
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
    for (name, value) in [
        ("id", &dto.id),
        ("explanation", &dto.explanation),
        ("explanation_en", &dto.explanation_en),
    ] {
        if value.trim().is_empty() {
            return Err(RuleError::EmptyField(name));
        }
    }
    let platforms: Vec<Platform> = dto.platforms.into_iter().map(Into::into).collect();
    if (1..platforms.len()).any(|i| platforms[..i].contains(&platforms[i])) {
        return Err(RuleError::DuplicatePlatform);
    }
    let root: RootVar = dto.root.into();
    if root.is_browser() != (dto.schema_version == 3) {
        return Err(RuleError::Refused(RuleProblem::BrowserSchema));
    }
    let (min_age_days, used_by) = if dto.schema_version == 3 {
        if dto.min_age_days.is_some() || dto.used_by.is_some() {
            return Err(RuleError::Refused(RuleProblem::AgeInSchema3));
        }
        if dto.whole_cache != Some(true) {
            return Err(RuleError::Refused(RuleProblem::WholeCacheNotTrue));
        }
        let names = dto.skip_if_open;
        let names = names.ok_or(RuleError::Refused(RuleProblem::SkipIfOpenMissing))?;
        (0, programs("skip_if_open", names)?)
    } else {
        if dto.whole_cache.is_some() || dto.skip_if_open.is_some() {
            return Err(RuleError::Refused(RuleProblem::BrowserFields));
        }
        let age = dto.min_age_days;
        let age = age.ok_or(RuleError::Refused(RuleProblem::MinAgeMissing))?;
        if age == 0 {
            return Err(RuleError::ZeroMinAge);
        }
        let used_by = match (dto.schema_version, dto.used_by) {
            (1, None) => Vec::new(),
            (1, Some(_)) => return Err(RuleError::Refused(RuleProblem::UsedByInSchema1)),
            (_, None) => return Err(RuleError::MissingUsedBy),
            (_, Some(names)) => programs("used_by", names)?,
        };
        (age, used_by)
    };
    Ok(Rule {
        id: RuleId(dto.id),
        version: dto.version,
        platforms,
        root,
        min_age: Duration::from_secs(u64::from(min_age_days) * 24 * 60 * 60),
        risk: dto.risk.into(),
        action: dto.action.into(),
        explanation: [dto.explanation, dto.explanation_en],
        used_by,
    })
}

/// Au moins un nom, aucun vide.
fn programs(field: &'static str, names: Vec<String>) -> Result<Vec<String>, RuleError> {
    if names.is_empty() || names.iter().any(|name| name.trim().is_empty()) {
        return Err(RuleError::EmptyField(field));
    }
    Ok(names)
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
    min_age_days: Option<u32>,
    risk: RiskDto,
    action: ActionDto,
    explanation: String,
    explanation_en: String,
    used_by: Option<Vec<String>>,
    whole_cache: Option<bool>,
    skip_if_open: Option<Vec<String>>,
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
    Chrome,
    Edge,
    Brave,
    Opera,
    Vivaldi,
    HuggingFace,
    Whisper,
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
            RootDto::Chrome => Self::Chrome,
            RootDto::Edge => Self::Edge,
            RootDto::Brave => Self::Brave,
            RootDto::Opera => Self::Opera,
            RootDto::Vivaldi => Self::Vivaldi,
            RootDto::HuggingFace => Self::HuggingFace,
            RootDto::Whisper => Self::Whisper,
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
        let src = VALID.replace("schema_version = 1", "schema_version = 4");
        assert!(matches!(
            parse_rule(&src),
            Err(RuleError::UnsupportedSchema(4))
        ));
    }

    const CACHES: [(&str, RootVar); 4] = [
        ("npm.cache", RootVar::NpmCache),
        ("nuget.http", RootVar::NugetHttp),
        ("vscode.vsix", RootVar::VscodeVsix),
        ("pip.http", RootVar::PipHttp),
    ];

    const MODELS: [(&str, RootVar); 2] = [
        ("huggingface.models", RootVar::HuggingFace),
        ("whisper.models", RootVar::Whisper),
    ];

    /// Risque moyen : jamais pris sans être nommé ou coché.
    #[test]
    fn model_rules_are_the_only_medium_risk() {
        let rules = builtin_rules().unwrap();
        let medium: Vec<_> = rules
            .iter()
            .filter(|rule| rule.risk != RiskLevel::Low)
            .map(|rule| (rule.id.0.as_str(), rule.root))
            .collect();
        assert_eq!(medium, MODELS);
        for rule in rules.iter().filter(|rule| rule.risk != RiskLevel::Low) {
            assert_eq!(rule.risk, RiskLevel::Medium);
            assert_eq!(rule.platforms, [Platform::Windows]);
            assert_eq!(rule.min_age, Duration::from_secs(7 * 24 * 60 * 60));
            assert_eq!(rule.action, ProposedAction::Quarantine);
            assert_eq!(rule.used_by, ["python.exe", "pythonw.exe", "py.exe"]);
            assert!(rule.explanation[0].contains("ors ligne"));
            assert!(rule.explanation[1].contains("ffline"));
        }
    }

    #[test]
    fn cache_rules_are_low_risk_quarantine_windows_only() {
        let rules = builtin_rules().unwrap();
        assert_eq!(
            rules.len(),
            1 + CACHES.len() + BROWSERS.len() + MODELS.len()
        );
        for (id, root) in CACHES {
            let rule = rules.iter().find(|rule| rule.id.0 == id).unwrap();
            assert_eq!(rule.root, root);
            assert_eq!(rule.version, 1);
            assert_eq!(rule.platforms, [Platform::Windows]);
            assert_eq!(rule.min_age, Duration::from_secs(7 * 24 * 60 * 60));
            assert_eq!(rule.risk, RiskLevel::Low);
            assert_eq!(rule.action, ProposedAction::Quarantine);
            // Hors ligne, une installation peut échouer : la règle le dit.
            assert!(rule.explanation[0].contains("ors ligne"), "{id}");
            assert!(rule.explanation[1].contains("ffline"), "{id}");
            // L'âge n'est pas celui de la dernière utilisation : la règle le dit aussi.
            let age = "L'âge compte depuis le téléchargement : \
                       des fichiers utilisés récemment peuvent être pris.";
            assert!(rule.explanation[0].contains(age), "{id}");
            let age = "The age counts from the download: files used recently may be taken.";
            assert!(rule.explanation[1].contains(age), "{id}");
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
        assert_eq!(ids(Platform::Windows).len(), 12);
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

    const BROWSERS: [(&str, RootVar, &str); 5] = [
        ("chrome.cache", RootVar::Chrome, "chrome.exe"),
        ("edge.cache", RootVar::Edge, "msedge.exe"),
        ("brave.cache", RootVar::Brave, "brave.exe"),
        ("opera.cache", RootVar::Opera, "opera.exe"),
        ("vivaldi.cache", RootVar::Vivaldi, "vivaldi.exe"),
    ];

    /// Processus relevés avec les vrais navigateurs (plan v0.4, tâche 3).
    #[test]
    fn browser_rules_take_the_whole_cache_of_a_closed_browser() {
        let rules = builtin_rules().unwrap();
        assert_eq!(rules.iter().filter(|r| r.root.is_browser()).count(), 5);
        for (id, root, program) in BROWSERS {
            let rule = rules.iter().find(|rule| rule.id.0 == id).unwrap();
            assert_eq!((rule.root, rule.min_age), (root, Duration::ZERO));
            assert_eq!(rule.used_by, [program]);
            assert_eq!(rule.platforms, [Platform::Windows]);
            assert_eq!(rule.risk, RiskLevel::Low);
            assert_eq!(rule.action, ProposedAction::Quarantine);
            assert!(rule.explanation[0].contains("plus lents"), "{id}");
            assert!(rule.explanation[1].contains("slower"), "{id}");
        }
    }

    /// « Tout le cache » ne peut être donné à aucune autre racine, ni un navigateur pris avec
    /// un âge ou un simple avertissement.
    #[test]
    fn schema_3_is_only_for_browsers() {
        let chrome = BUILTIN[5];
        assert!(chrome.contains("chrome.cache") && parse_rule(chrome).is_ok());
        let refused = |source: &str| {
            let parsed = parse_rule(source);
            assert!(matches!(parsed, Err(RuleError::Refused(_))), "{source}");
        };
        for root in [
            "user_temp",
            "npm_cache",
            "nuget_http",
            "vscode_vsix",
            "pip_http",
            "hugging_face",
            "whisper",
        ] {
            refused(&chrome.replace("root = \"chrome\"", &format!("root = \"{root}\"")));
        }
        for old in &BUILTIN[..5] {
            let line = old
                .lines()
                .find(|line| line.starts_with("root = "))
                .unwrap();
            refused(&old.replace(line, "root = \"chrome\""));
            refused(&format!("{old}\nwhole_cache = true"));
            refused(&format!("{old}\nskip_if_open = [\"a.exe\"]"));
        }
        refused(&chrome.replace("whole_cache = true", ""));
        refused(&chrome.replace("whole_cache = true", "whole_cache = false"));
        refused(&chrome.replace("skip_if_open", "used_by"));
        refused(&format!("{chrome}\nmin_age_days = 7"));
        refused(&format!("{chrome}\nused_by = [\"a.exe\"]"));
        refused(&chrome.replace("skip_if_open = [\"chrome.exe\"]", ""));
        for empty in ["[]", "[\" \"]"] {
            assert_eq!(
                parse_rule(&chrome.replace("[\"chrome.exe\"]", empty)),
                Err(RuleError::EmptyField("skip_if_open"))
            );
        }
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
        assert!(matches!(
            parse_rule(&schema_1),
            Err(RuleError::Refused(RuleProblem::UsedByInSchema1))
        ));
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
            VALID.replace("schema_version = 1", "schema_version = 4")
        );
        assert!(matches!(
            parse_rule(&src),
            Err(RuleError::UnsupportedSchema(4))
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
        let src = VALID.replace("Temporary files at least 7 days old.", " ");
        assert_eq!(
            parse_rule(&src),
            Err(RuleError::EmptyField("explanation_en"))
        );
        let src = VALID.replace("explanation_en = ", "# ");
        assert!(matches!(parse_rule(&src), Err(RuleError::Syntax(_))));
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
