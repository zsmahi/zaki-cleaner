# Zaki Cleaner

Outil de nettoyage de PC open source (Windows, macOS, Linux), en Rust, né d'un script batch de 2009.

## Sources de vérité
- `docs/design.md` : conception validée. La proposer à la modification avant de s'en écarter.
- `docs/plans/v0.1.md` : plan en cours.
- `legacy/` : le script de 2009, pour l'histoire. **Ne jamais l'exécuter** : il détruit des données. Ne pas porter son comportement.

## Règles non négociables
- v0.1 : aucune suppression, quarantaine ni élévation de privilèges.
- Aucun test ne touche autre chose qu'un répertoire temporaire créé par le test.
- `zaki-domain` ne dépend que de la bibliothèque standard.
- Pas de Tokio ni de Rayon sans besoin mesuré.
- Ne reprendre ni code ni définitions de BleachBit (GPL).

## Façon de travailler
- Une tâche du plan à la fois : `tdd`, puis `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test`, puis `code-review`, puis commit.
- `domain-modeling` pour tenir le glossaire et les ADR ; `diagnosing-bugs` pour les bugs difficiles.
- S'arrêter et demander avant : nouvelle dépendance, changement d'un invariant, fin d'une version.
- Ne jamais annoncer qu'une tâche est finie sans montrer la sortie des commandes.
- Code et identifiants en anglais, messages utilisateur et documentation en français.

## Skills
- Actifs dès la v0.1 : mattpocock-skills.
- À partir de la v0.3 (interface) : frontend-design et Impeccable.
- Ne pas installer un second workflow de pilotage (superpowers, 100x) en parallèle.

## Agent skills

### Issue tracker

Tickets en markdown local sous `.scratch/<feature>/`. Voir `docs/agents/issue-tracker.md`.

### Triage labels

Les cinq libellés par défaut (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). Voir `docs/agents/triage-labels.md`.

### Domain docs

Mono-contexte : `GLOSSARY.md` et `docs/adr/` à la racine. Voir `docs/agents/domain.md`.
