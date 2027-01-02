# Zaki Cleaner

Outil de nettoyage de PC open source (Windows, macOS, Linux), en Rust, né d'un script batch de 2009.

## Sources de vérité
- `docs/design.md` : conception validée. La proposer à la modification avant de s'en écarter.
- `docs/design-system.md` : couleurs, typographie, espacements et composants de l'interface.
- Plan en cours : `docs/plans/v0.5.1.md` (modèles, NuGet, uv), étape A. En attente : Firefox, v0.5.2, étape B de `docs/plans/v0.4.1.md` : script de preuves prêt sur la branche locale `proofs/v0.5.2`, aucun envoi sans accord, aucun code Rust avant l'arrêt 4. Préversion (v0.4.2, ZIP pour testeurs connus) : `docs/plans/preversion.md` ; une correction part du tag `v0.4.2`, sans rien de la v0.5, et prend le numéro v0.4.3. Clos : `docs/plans/v0.5.md` (anglais et français, rappel, historique, rapport de problème, tag `v0.5.0`), étape A de `docs/plans/v0.4.1.md` (tag `v0.4.1`), `docs/plans/v0.4.md` (cache des navigateurs, tag `v0.4.0` ; Edge seul essayé sur une vraie machine), `docs/plans/v0.3.md` (tags `v0.3.0` et `v0.3.1`), `docs/plans/v0.2.2.md` (tag `v0.2.2` ; pip et NuGet prouvés sur le runner Windows seulement), `docs/plans/v0.2.1.md` (tag `v0.2.1`), `docs/plans/v0.2.md` (tag `v0.2.0`).
- `legacy/` : le script de 2009, pour l'histoire. **Ne jamais l'exécuter** : il détruit des données. Ne pas porter son comportement.

## Règles non négociables
- v0.2.1 : rien n'est jamais détruit hors de la quarantaine. Dans la quarantaine, la seule
  destruction est celle d'un élément du plan montré à l'utilisateur, un par un ou en résumé avec
  sa liste complète à la demande, tout élément MODIFIÉ étant toujours nommé ; confirmé par
  « purger » (`delete` en anglais) en ligne de commande, ou par le bouton « Supprimer définitivement » de la boîte de
  confirmation dans l'interface (ADR 0007), relu juste avant et inchangé : un fichier à la fois, jamais un dossier. Elle n'existe que dans
  `zaki-infra/src/destroy.rs` (test `destruction_only_in_purge`). Aucune élévation de privilèges.
  Un original ne quitte sa place que par un renommage sans écrasement vers la quarantaine,
  sur le même volume ; une restauration n'écrase jamais rien. Seule troncature : celle du journal.
- L'agent ne lance jamais `zaki purge` sur la machine de l'utilisateur, et ne tape jamais
  « purger », `delete`, « oui » ni `yes` à sa place, et ne clique jamais « Supprimer définitivement » ni
  « Delete permanently ».
- v0.2.2 : aucun essai sur les vrais caches de l'utilisateur, `zaki scan` compris, avant son accord (arrêt 4 du plan).
- Aucun test ne touche autre chose qu'un répertoire temporaire créé par le test.
- Aucun test ne lance `zaki clean`, `zaki restore` ni `zaki purge` sur le vrai système, sauf l'essai de
  bout en bout `.github/scripts/e2e-windows.ps1`, qui ne tourne que sur le runner Windows de la CI.
- Seconde exception, limitée au seul fichier `.github/scripts/e2e-desktop-windows.ps1` : il ne s'exécute que sur le
  runner GitHub jetable et refuse de tourner ailleurs. L'agent ne le lance jamais sur la machine de l'utilisateur
  et ne contourne jamais son garde-fou, copie modifiée comprise.
- Troisième exception (v0.4), limitée au seul fichier `.github/scripts/e2e-browsers-windows.ps1`. Mêmes conditions :
  seulement sur le runner GitHub jetable, jamais lancé sur la machine de l'utilisateur, garde-fou jamais contourné, copie
  modifiée comprise.
- Quatrième exception (v0.5.2), limitée au seul fichier `.github/scripts/proof-firefox-windows.ps1` (preuves Firefox, sur la
  branche `proofs/v0.5.2` seulement, retirée à la fin de la v0.5.2). Mêmes conditions : seulement sur le runner GitHub
  jetable, jamais lancé sur la machine de l'utilisateur, garde-fou jamais contourné, copie modifiée comprise. Deux envois au
  plus, chacun avec son accord.
- v0.4 : rien ne lit les profils de navigateur de l'utilisateur, noms de dossiers et `zaki scan` compris, avant son accord
  (arrêt 6 du plan). Avant toute mise de côté, lui rappeler d'exporter ses favoris.
- Aucun garde-fou d'un script n'est retiré ou contourné sur ma machine, même dans une copie ou pour une
  répétition. Si un essai l'exige, demande-moi d'abord.
- `zaki-domain` ne dépend que de la bibliothèque standard.
- Pas de Rayon sans besoin mesuré. Tokio : jamais utilisé directement, ni hors de `zaki-desktop`, où Tauri l'amène (ADR 0008).
- Ne reprendre ni code ni définitions de BleachBit (GPL).

## Toolchain
- Rust est installé dans `D:\rust`. Ne pas lancer `rustup default stable` ni réinstaller.
- Avant toute commande `cargo` : `RUSTUP_HOME=D:\rust\rustup`, `CARGO_HOME=D:\rust\cargo`, et `D:\rust\cargo\bin` en tête du `PATH`.
  - Bash : `export RUSTUP_HOME='D:\rust\rustup' CARGO_HOME='D:\rust\cargo' PATH="/d/rust/cargo/bin:$PATH"`
  - PowerShell : `$env:RUSTUP_HOME='D:\rust\rustup'; $env:CARGO_HOME='D:\rust\cargo'; $env:PATH="D:\rust\cargo\bin;$env:PATH"`

## Façon de travailler
- Une tâche du plan à la fois : `tdd`, puis `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, puis `code-review`, puis commit.
- Avant chaque push, en plus : `cargo clippy --locked --workspace --exclude zaki-desktop --all-targets --target <cible> -- -D warnings` pour `x86_64-unknown-linux-gnu` et `aarch64-apple-darwin`. `zaki-desktop` ne se vérifie sur ces OS que dans la CI.
- `domain-modeling` pour tenir le glossaire et les ADR ; `diagnosing-bugs` pour les bugs difficiles.
- S'arrêter et demander avant : nouvelle dépendance, changement d'un invariant, fin d'une version.
- Ne jamais annoncer qu'une tâche est finie sans montrer la sortie des commandes.
- Messages utilisateur en français et en anglais, écrits ensemble ; documentation en français ; code en anglais.

## Skills
- Actifs dès la v0.1 : mattpocock-skills.
- À partir de la v0.3 (interface) : frontend-design et Impeccable.
- Ne pas installer un second workflow de pilotage (superpowers, 100x) en parallèle.

## Agent skills

### Issue tracker

Un seul suivi : les cases à cocher du plan de la version en cours (`docs/plans/`). Pas de `.scratch/` ni de libellés de tri. Voir `docs/agents/issue-tracker.md`.

### Domain docs

Mono-contexte : `GLOSSARY.md` et `docs/adr/` à la racine. Voir `docs/agents/domain.md`.
