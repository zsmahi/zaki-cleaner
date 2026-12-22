# Zaki Cleaner v0.2.2 : plan des caches de développement (premier lot)

> **État : en cours, v0.2.2.** Arrêt 0 passé le 23 décembre 2026 : les huit décisions et l'ADR 0006 sont acceptés, avec deux corrections (fichiers « MODIFIÉ » toujours listés ; essai des vrais outils qui prouve quelque chose).
>
> **Pour Claude :** exécuter tâche par tâche avec les skills `tdd` puis `code-review` (mattpocock-skills). Cocher les étapes au fur et à mesure : ces cases sont le seul suivi du projet.
>
> **Sur la machine de l'utilisateur** : aucun essai sur ses vrais caches avant son accord (arrêt 4), scan compris. L'agent n'y lance jamais `zaki purge` et ne saisit jamais « purger » ni « oui ».

**But :** `zaki clean` met en quarantaine quatre caches de développement sous Windows ; `zaki purge` rend ensuite la place. Rien d'autre n'est détruit, et l'invariant de l'ADR 0004 ne change pas.

**Mesure de départ (22 décembre 2026, machine de l'utilisateur) :** environ 11 000 fichiers et 5,6 Go âgés d'au moins 7 jours. La part de pip compte tout son cache, alors que la règle n'en prend qu'une partie.

**Hors périmètre :** quarantaine entre volumes ; suppression directe ; macOS et Linux ; `.nuget\packages`, `_npx`, uv, navigateurs, modèles ; VS Code Insiders ; caches déplacés ; suppression des dossiers vidés.

## Décisions prises (arrêt 0)

| N° | Question | Décision |
| --- | --- | --- |
| 1 | Numéro de version | Ce lot devient la v0.2.2 et la quarantaine entre volumes la v0.2.3, pour que les tags restent dans l'ordre. La tâche 1 corrige les renvois. |
| 2 | Caches en quarantaine, pas en suppression directe | Oui : ADR 0006 ci-dessous. |
| 3 | pip | `http-v2` seulement. Le dossier `wheels` contient des paquets compilés sur place : les refaire peut demander un compilateur ou une source disparue. |
| 4 | Cache déplacé par une variable | Règle écartée et signalée. La liste blanche ne s'élargit pas. |
| 5 | Outil en cours d'utilisation | Avertissement avant « oui », sans refus. |
| 6 | Fonctionnalité `Win32_System_Diagnostics_ToolHelp` de `windows-sys`, déjà présent | Oui : lire les noms des processus. Aucune nouvelle crate. |
| 7 | Affichage | Résumé par règle au-delà de 50 fichiers ; réponse `liste` pour tout voir. Cela modifie une règle de `design.md`. |
| 8 | `zaki clean` sans argument | Toutes les règles, comme aujourd'hui ; `zaki clean <règle>…` pour choisir. |

## Contraintes

- Celles de `docs/plans/v0.2.1.md` restent : destruction dans `destroy.rs` seulement, `unsafe` dans `sys.rs` et `destroy.rs` seulement, journal et disque non fiables, `zaki-domain` sur std seule, synchrone, messages en français.
- Aucun test ne touche autre chose qu'un répertoire temporaire qu'il a créé. Exception : l'essai de bout en bout, sur le runner Windows de la CI.
- Mutations : seulement sur un runner jetable, après accord pour chaque envoi de branche.
- Zaki ne lance aucun outil (`npm`, `dotnet`, `pip`, `code`) et ne ferme ni ne tue aucun processus.
- Après chaque tâche : `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.

## 1. Écart à `design.md` : ADR 0006 (texte proposé)

> # Les caches passent par la quarantaine
>
> La conception prévoyait la suppression directe des caches régénérables. Ils sont mis en quarantaine, puis purgés, comme les fichiers temporaires.
>
> Une suppression directe détruirait hors de la quarantaine et rouvrirait l'ADR 0004. « Régénérable » est aussi une hypothèse : un paquet peut avoir été retiré de sa source, ou la machine être hors ligne. En quarantaine, une règle fausse se répare.
>
> ## Considered Options
>
> - Suppression directe : écartée, elle demanderait un second endroit qui détruit, pour gagner une seule étape.
> - Appeler `npm cache clean`, `dotnet nuget locals`, `pip cache purge` : écarté. Zaki n'exécute aucune commande, et ces commandes vident sans tenir compte de l'âge ni montrer de liste.
>
> ## Conséquences
>
> - La place n'est rendue qu'à la purge, et l'outil le dit. Sur le même volume, la mise en quarantaine est un renommage : elle marche aussi sur un disque presque plein, au journal près.
> - `ProposedAction::Delete` reste refusé par tout plan.

**Changements de `design.md` :**

| Passage | Aujourd'hui | Proposé |
| --- | --- | --- |
| Invariant 5 | « Caches régénérables : suppression directe. » | « Caches régénérables : quarantaine puis purge (ADR 0006). » |
| Plan et approbation | Chaque fichier est affiché avant la confirmation | Résumé par règle au-delà de 50 fichiers ; liste complète par `liste`, tirée du plan qui sera exécuté |
| Racines | Une racine introuvable refuse tout | Vrai pour le dossier temporaire ; un cache absent ou déplacé écarte sa seule règle |
| Étapes | v0.2.2 : entre volumes | Selon la décision 1 |

`GLOSSARY.md` : « Action proposée » perd « suppression (caches régénérables seulement) » ; ajouter « Règle écartée » et « Résumé du plan ».

## 2. Les quatre règles

Communes : Windows, au moins 7 jours, risque faible, action `quarantine`, version 1.

| Règle | Dossier exact | Variables qui le déplacent |
| --- | --- | --- |
| `npm.cache` | `<Local>\npm-cache\_cacache` | `npm_config_cache` (casse libre) ; `LOCALAPPDATA` |
| `nuget.http` | `<Local>\NuGet\v3-cache` | `NUGET_HTTP_CACHE_PATH` ; `LOCALAPPDATA` |
| `vscode.vsix` | `<Roaming>\Code\CachedExtensionVSIXs` | `VSCODE_PORTABLE`, puis `VSCODE_APPDATA`, puis `APPDATA` |
| `pip.http` | `<Local>\pip\Cache\http-v2` | `PIP_CACHE_DIR` ; `LOCALAPPDATA` à vérifier (tâche 3) |

`<Local>` et `<Roaming>` viennent de Windows (`dirs`), jamais d'une variable. Pour npm, NuGet et pip, la variable désigne un dossier parent ou le cache entier : la tâche 3 y ajoute la même fin de chemin que l'outil avant de comparer.

**États d'une racine :**

| État | Effet |
| --- | --- |
| Présente à sa place | Parcourue |
| Absente (outil non installé) | Règle écartée, une ligne dans le rapport, code inchangé |
| Déplacée : une variable mène ailleurs | Règle écartée, avec la variable et le chemin. Ni l'ancien dossier ni le nouveau ne sont parcourus |
| Lien ou jonction dans la partie fixe du chemin | Règle écartée et signalée |
| Protégée ou hors liste blanche | Refus de tout, comme aujourd'hui |

Une variable qui mène au même dossier réel est acceptée : npm la définit lui-même pour les scripts qu'il lance.

**Aucun débordement :**

- La fin du chemin est fixe dans le code. Seule la base est canonisée ; chaque dossier suivant est vérifié et ne doit être ni un lien ni une jonction. Sans cela, `npm-cache` devenu une jonction vers `D:\Projets` serait accepté : aujourd'hui la racine et la liste blanche sont canonisées de la même façon.
- Les noms sont comparés sans la casse, puis la forme réelle du disque sert de racine : la documentation écrit `pip\Cache`, le disque de l'utilisateur `pip\cache`.
- Dessous, les protections actuelles s'appliquent : aucun lien suivi, chemin réel relu à l'exécution, chemins protégés.
- Les dossiers voisins ne sont jamais des racines : `_npx`, `_logs`, `plugins-cache`, `pip\Cache\wheels`, `Code\User`.

**Limite dite dans l'aide :** Zaki ne lit ni `.npmrc`, ni `pip.ini`, ni les options `--user-data-dir` et `--extensions-download-dir`. Un cache déplacé ainsi n'est pas vu. Le dossier par défaut est alors un ancien cache, et le nettoyer reste sans danger.

**Une exécution ne dépend pas des outils installés :** `validate_quarantine_dir` exige aujourd'hui que toutes les racines soient résolues. Sans changement, l'absence de npm bloquerait `clean`, `restore` et `purge`. Pour un cache absent, le recouvrement avec la quarantaine est contrôlé sur son chemin attendu.

## 3. Outil en cours d'utilisation

| Règle | Processus cherchés |
| --- | --- |
| `npm.cache` | `node.exe` |
| `nuget.http` | `devenv.exe`, `MSBuild.exe`, `dotnet.exe`, `nuget.exe` |
| `vscode.vsix` | `Code.exe` |
| `pip.http` | `pip.exe`, `python.exe`, `pythonw.exe`, `py.exe` |

- La liste est dans le TOML de la règle (`used_by`, schéma 2). Zaki lit les noms, rien d'autre : ni ligne de commande, ni mémoire. Il n'ouvre aucun processus.
- Avant « oui » : « Peut-être en cours d'utilisation : node.exe (88). Fermez npm avant de continuer, ou laissez : un fichier tenu en écriture restera à sa place. »
- **Pas de refus :** la machine de l'utilisateur avait 88 processus `node.exe`, et rien ne dit qu'un seul était npm. Un refus rendrait la règle inutilisable.
- Liste illisible : « vérification impossible », jamais un silence.
- Un outil lancé après la question n'est pas vu. La protection réelle est fichier par fichier : au moins 7 jours, identité relue, et ouverture refusée si un programme écrit dans le fichier (échec explicite, code 3).
- Si un outil cherche un fichier déplacé, il le retélécharge : npm le documente (« self-healing »), NuGet passe à la source, pip refait la requête, VS Code télécharge s'il ne trouve pas le fichier. Hors ligne, l'installation échoue : le texte de la règle le dit.

## 4. Affichage à grande échelle

```text
À mettre en quarantaine :
  npm.cache     9 012 fichiers   taille 2,0 Go   2,0 Go de place sur le disque
                C:\Users\…\npm-cache\_cacache
                Peut-être en cours d'utilisation : node.exe (88)
  vscode.vsix      41 fichiers   taille 1,5 Go   1,5 Go de place sur le disque
Règles écartées :
  pip.http      déplacé par PIP_CACHE_DIR vers D:\pip
Total : 9 053 fichiers, taille 3,5 Go, 3,5 Go de place sur le disque.
La place ne sera rendue qu'à la purge.
Tapez « oui » pour mettre en quarantaine, « liste » pour voir chaque fichier :
```

(Chiffres d'exemple.)

- Jusqu'à 50 fichiers : chaque fichier est affiché, comme aujourd'hui. Au-delà : le résumé.
- `liste`, ou `liste <règle>`, montre le plan en mémoire, celui qui sera exécuté, par pages de 100 : Entrée pour la suite, toute autre réponse pour revenir à la question. **Dans les pages, « oui » et « purger » n'approuvent jamais.** La question est ensuite reposée en entier. Toute autre réponse à la question abandonne, code 4.
- La lecture reste bornée d'après la plus longue réponse possible. Une réponse trop longue abandonne, dans les pages aussi : sinon, son reste serait lu comme la réponse suivante et pourrait finir par « oui ».
- `zaki purge` : même résumé, par règle. **Chaque fichier « MODIFIÉ » est toujours listé, avec son numéro et son chemin, sans avoir à demander `liste` et sans troncature** : il n'est plus celui que l'utilisateur a mis en quarantaine. Toujours visibles aussi : le nombre de fichiers à plusieurs liens physiques, et chaque élément exclu parce qu'il est introuvable, substitué ou illisible.
- Compte rendu final : les réussites et les éléments ignorés sont comptés par règle. **Chaque échec, introuvable ou substitut est listé en entier, jamais tronqué.**
- `zaki quarantine` : résumé par exécution et par règle. `zaki quarantine <exécution>` : tous les éléments et leur numéro.
- Une ligne d'avancement toutes les 5 secondes pendant l'exécution. Si elle ne s'écrit pas, l'exécution continue.
- La place sur le disque est lue au scan (déjà disponible sous Windows par le même appel que les liens). Elle n'entre pas dans l'identité.

## 5. Performance

**Coûts repérés à la lecture du code, pas encore mesurés :**

| Coût | Où | Croissance |
| --- | --- | --- |
| Deux synchronisations du journal par fichier, soit environ 22 000 | `execute`, `purge_one`, `restore_one` | Linéaire |
| Liste protégée et racines recalculées pour chaque fichier (des dizaines de chemins canonisés) | `verify`, `destination_check` | Linéaire, coûteux |
| Recherche de chaque élément nommé dans toute la liste | `select` | Quadratique |
| Recherche de l'origine de chaque élément réconcilié | `with_paths` | Quadratique |
| Toutes les exécutions relues au début de chaque commande | `begin` | Linéaire en historique |

**Garanties qui ne bougent pas :** « prévu » est synchronisé avant le déplacement ou la destruction ; l'issue est synchronisée avant l'élément suivant ; un échec du journal arrête tout avant le prochain fichier ; journal en ajout seul, avec ses sommes de contrôle.

**Leviers, dans l'ordre, seulement si la mesure les justifie :**

1. Supprimer les deux recherches quadratiques. Aucun effet sur les garanties : fait d'office (tâche 7).
2. Garder la liste protégée pour toute la commande, en résolvant et en contrôlant toujours la racine pour chaque fichier. Un dossier protégé qui changerait pendant la commande ne serait pas vu : **accord demandé**.
3. Pour `clean` seulement, écrire les « prévu » par groupes, synchronisés ensemble avant le premier déplacement du groupe. Environ moitié moins de synchronisations ; chaque issue reste synchronisée seule. Après un arrêt, plus d'éléments sont « prévus » et la réconciliation les dit restés à leur place : **accord demandé**.

**Écartés :** grouper les issues, ou les « purge prévue » (un fichier disparu pour une autre raison serait noté « purgé ») ; retirer une synchronisation ; `sync_data` (même appel que `sync_all` sous Windows).

**Critère proposé, à confirmer à l'arrêt 1 :** pour 11 000 fichiers, 5 minutes au plus par commande sur la machine de l'utilisateur, et au plus 12 fois le temps de 1 100 fichiers.

## 6. Restauration et purge partielles

- `zaki restore` et `zaki purge` acceptent, après l'exécution, des numéros, des plages et des règles : `zaki purge 4 12 100-250 pip.http`. Une règle contient toujours un point, donc aucune confusion.
- Une plage est comparée aux éléments connus, jamais développée : `0-18446744073709551615` ne coûte rien. Bornes inconnues ou inversées, règle absente de l'exécution : tout est refusé, code 1, rien n'est touché. Les doublons comptent une fois.
- Chaque élément garde son état au journal : on peut restaurer une partie, purger une autre, puis revenir au reste. Purger sans liste prend ce qui reste en quarantaine.
- **Place déjà reprise :** si l'outil a retéléchargé un fichier, la restauration de celui-ci échoue sans rien écraser (code 3), et l'élément reste en quarantaine. Les autres sont restaurés.
- **Racine disparue** (après `npm cache clean`, par exemple) ou déplacée depuis : rien n'est restauré, et le message nomme le dossier attendu. Zaki ne recrée pas une racine.
- Une restauration partielle d'un cache est sans danger : l'outil retélécharge ce qui manque.
- Arrêt au milieu : pas de reprise (ADR 0002). La réconciliation règle les éléments commencés ; relancer la commande traite le reste.
- Les dossiers vidés restent, et le compte rendu le dit.

---

## Tâches

**ARRÊT 0 : accord sur les huit décisions et l'ADR 0006.** Donné le 23 décembre 2026.

### Tâche 1 : documents

- [ ] ADR 0006, `design.md`, `GLOSSARY.md`, `CLAUDE.md` (plan en cours, aucun essai sur les vrais caches avant accord), renvois de version. Commit `docs: caches go through quarantine`

### Tâche 2 : mesure de départ, avant tout changement

**Fichier :** créer `crates/zaki-infra/tests/scale.rs`.

- [ ] **Étape 1 :** test `#[ignore]`, lancé à la demande en `--release`. Il fabrique dans son dossier temporaire 1 100 puis 11 000 fichiers de 1 Kio datés de 30 jours, dans une arborescence à deux niveaux de 256 dossiers comme celle de npm. Racine et quarantaine sont injectées, sur le même volume. Aucun vrai cache, aucun outil lancé.
- [ ] **Étape 2 :** avec le vrai journal, mesurer séparément scan, `clean`, `quarantine`, `restore`, `purge`, et une réconciliation de 11 000 éléments. Relever la part des synchronisations, le nombre d'appels et la taille du journal. Trois passages, médiane et écart.
- [ ] **Étape 3 :** le lancer sur la machine de l'utilisateur (environ 50 Mo dans `Temp`, sur demande : `C:` est presque plein) et sur le runner Windows. Noter les chiffres ici. Commit `test(infra): scale measurement`

**ARRÊT 1 : chiffres, critère de temps, et accord ou non sur les leviers 2 et 3.**

### Tâche 3 : preuves, racines sans débordement

**Fichiers :** `crates/zaki-domain/src/rule.rs`, `crates/zaki-infra/src/env.rs`, `crates/zaki-application/src/{scan,quarantine,execute,restore}.rs`.

La résolution est une fonction pure : base, valeurs des variables et disque en entrée, pour être éprouvée dans un dossier temporaire sans modifier l'environnement du test.

- [ ] **Étape 1 : vérifier dans les sources** de npm, NuGet, pip et VS Code la fin de chemin ajoutée à chaque variable, une valeur vide ou relative, et la base que pip utilise. Noter les constats ici.
- [ ] **Étape 2 : tests**, avec un dossier témoin voisin comparé avant et après :
  - `default_cache_root_is_accepted`, `disk_case_is_kept` (`Cache` et `cache`).
  - `missing_cache_skips_only_its_rule` ; `missing_cache_does_not_block_restore_nor_purge`.
  - `variable_elsewhere_skips_the_rule`, une par variable ; `variable_to_same_folder_is_accepted` ; `empty_or_relative_variable` ; `npm_variable_ignores_case`.
  - `junction_in_fixed_part_is_refused`, à chaque niveau ; `junction_below_root_is_not_followed`.
  - `sibling_folders_are_never_scanned` : `_npx`, `_logs`, `wheels`, `User`.
  - `root_turned_into_junction_after_scan_moves_nothing`.
  - `missing_temp_still_refuses_everything` : le comportement actuel ne change pas.
  - `quarantine_overlapping_absent_cache_is_refused`.
- [ ] **Étape 3 :** rouge, implémentation, vert. Commit `feat(infra): fixed cache roots`

### Tâche 4 : les quatre règles

**Fichiers :** créer `crates/zaki-application/rules/{npm-cache,nuget-http,vscode-vsix,pip-http}.toml` ; modifier `rules.rs`, `clean.rs`, `main.rs`.

- [ ] **Étape 1 : tests** : `cache_rules_are_low_risk_quarantine_windows_only`, `schema_2_requires_used_by`, `unknown_field_is_refused`, `each_rule_finds_only_its_root`, `clean_named_rules_only`, `unknown_rule_is_refused` (code 1), `skipped_rule_is_always_shown`.
- [ ] **Étape 2 :** rouge, implémentation, vert. Source de chaque règle notée dans son TOML. Commit `feat(app): developer cache rules`

**ARRÊT 2 : relecture des racines et des règles, CI des trois OS.**

### Tâche 5 : outils en cours d'utilisation

**Fichiers :** `sys.rs`, `ports.rs` (port `Processes`), `clean.rs`.

- [ ] **Étape 1 : tests**, processus injectés : `running_tool_is_announced_before_question`, `count_per_name`, `name_ignores_case`, `unreadable_process_list_is_said`, `warning_does_not_refuse`, `no_process_is_ever_opened` (garde des sources : `OpenProcess` et `TerminateProcess` interdits).
- [ ] **Étape 2 :** `written_file_stays_in_place` : un fichier tenu en écriture par le test échoue, les autres passent. `file_read_by_sharing_reader` : constater ce qui arrive à un fichier lu par un programme qui partage tout, comme node, et le noter ici.
- [ ] **Étape 3 :** Commit `feat(cli): warn about running tools`

### Tâche 6 : affichage

**Fichiers :** `render.rs`, `clean.rs`, `purge.rs`, `restore.rs`, `main.rs`, `identity.rs`.

- [ ] **Étape 1 : tests**
  - `fifty_files_are_listed`, `fifty_one_files_are_summarized`.
  - `summary_equals_sum_of_list` : nombre, taille, place, par règle.
  - `list_is_the_executed_plan` : les chemins de `liste` sont les « prévu » du journal, dans l'ordre. Même test pour `purge`.
  - `approval_word_inside_pages_never_approves`, pour « oui » et « purger » ; `end_of_input_in_pages_abandons` ; `overlong_answer_never_leaves_an_approval_behind` ; `display_failure_executes_nothing`.
  - `question_is_asked_again_after_list` ; `answer_bound_still_holds`.
  - `every_failure_is_listed` : 200 échecs, 200 lignes.
  - `every_modified_file_is_listed_before_purger` : 11 000 éléments dont 200 « MODIFIÉ », répartis dans plusieurs règles ; les 200 chemins complets sont affichés avant la question, sans `liste`, et aucun autre.
  - `special_cases_are_visible_without_list` ; `unknown_allocated_is_at_least`.
  - `quarantine_summary_and_detail` ; `hidden_characters_in_list`.
  - `progress_failure_does_not_stop`.
- [ ] **Étape 2 :** rouge, implémentation, vert. Les tests actuels de la question passent sans changement jusqu'à 50 fichiers. Commit `feat(cli): summary per rule and full list on demand`

### Tâche 7 : sélection partielle et coûts

- [ ] **Étape 1 : tests**
  - `ranges_rules_and_numbers`, `overlap_counts_once`, `unknown_bound_refuses_everything`, `reversed_range_is_refused`, `huge_range_costs_nothing`.
  - `restore_part_purge_part_then_rest` : 2 000 éléments, états exacts à chaque étape.
  - `occupied_places_do_not_stop_others` ; `missing_root_is_named` ; `moved_root_restores_nothing`.
  - `two_syncs_per_file_in_order` : l'ordre des appels est enregistré ; adapté si le levier 3 est accepté, avec « prévu » toujours synchronisé avant.
  - `killed_process_in_large_execution_then_reconcile` : 2 000 éléments, arrêt au milieu d'une mise en quarantaine, d'une restauration et d'une purge. Aucun contenu perdu hors de l'élément dont la purge était prévue.
- [ ] **Étape 2 :** sélection et réconciliation par table, puis les seuls leviers acceptés, chacun dans son commit. Commit `feat(app): partial restore and purge`
- [ ] **Étape 3 :** refaire la mesure de la tâche 2, noter avant et après ici.

**ARRÊT 3 : relecture, chiffres, CI des trois OS.**

### Tâche 8 : mutations

- [ ] Runner jetable, après accord. Une par protection : lien dans la partie fixe, comparaison de la variable, cache absent, recouvrement de la quarantaine, « oui » dans les pages, liste différente du plan, échec tronqué, borne inconnue, ordre des synchronisations, processus illisibles. Chacune tuée par une assertion. Noter le résultat ici.

### Tâche 9 : essai de bout en bout sur la CI

- [ ] `.github/scripts/e2e-windows.ps1`, runner jetable seulement : faux fichiers anciens dans les quatre dossiers et témoins dans leurs voisins. `clean` par règle, `liste`, restauration d'une plage, purge d'une règle, puis du reste ; une règle écartée par sa variable ; un dossier remplacé par une jonction. Témoins identiques du début à la fin. Commit `ci: end-to-end developer caches`
- [ ] **Vrais outils sur le runner : npm, NuGet, pip.** Pour chacun, dans l'ordre, chaque étape arrêtant l'essai si elle échoue :
  1. Installer un petit projet à versions fixées : le cache se remplit.
  2. Antidater de 30 jours les fichiers du cache, **création et modification** : l'âge prend la plus récente des deux.
  3. Preuve que le cache sert : supprimer ce qui a été installé et réinstaller **hors réseau** (npm `--offline` ; NuGet et pip, voir ci-dessous) ; réussite. Antidater de nouveau.
  4. `oui | zaki clean <règle>` : code 0 et **nombre de fichiers déplacés non nul**, lu au journal et sur le disque ; les paquets du projet ne sont plus dans le cache.
  5. Preuve que le cache est vidé et que l'outil le consulte : supprimer de nouveau ce qui a été installé, réinstaller hors réseau ; **échec attendu**.
  6. Réinstaller avec le réseau : réussite, et le cache contient de nouveau des fichiers.
  7. Restaurer l'exécution : les places reprises sont refusées sans écrasement, le reste revient.

  Sans les étapes 3 à 5, une installation réussie ne prouverait rien. « Supprimer ce qui a été installé » vise tout ce qui éviterait le cache : `node_modules` pour npm ; pour NuGet, un `NUGET_PACKAGES` neuf et vide à chaque installation, sinon `restore` ne regarde jamais `v3-cache` ; pour pip, un environnement virtuel neuf. NuGet et pip n'ont pas d'option hors réseau qui garde leur cache HTTP : couper leur accès par un mandataire injoignable (`HTTPS_PROXY`), et constater d'abord que l'étape 3 réussit ainsi. Si elle ne peut pas réussir (requête de revalidation), prouver l'usage du cache par les journaux détaillés de l'outil aux étapes 3 et 6, et le noter ici.
- [ ] VS Code n'est pas éprouvé ici : essai manuel, tâche 10.

**ARRÊT 4 : relecture. Aucun essai sur les vrais caches avant l'accord de l'utilisateur.**

### Tâche 10 : essai manuel, par l'utilisateur

L'agent prépare les commandes et lit les résultats. L'utilisateur les lance et tape les réponses.

- [ ] `zaki scan` : tailles et règles écartées comparées à la mesure du 22 décembre.
- [ ] `vscode.vsix` d'abord (environ 50 fichiers) : `clean`, restauration d'une plage, `clean` du reste, VS Code ouvert et une extension mise à jour, puis purge.
- [ ] Ensuite `pip.http`, `nuget.http`, `npm.cache`, un à la fois, chacun suivi d'une installation avant la purge. Noter temps, échecs et place réellement rendue.

**ARRÊT 5 : demander avant de déclarer la version finie et de poser le tag.**

## Risques

| Risque | Réponse |
| --- | --- |
| Paquet retiré de sa source | Restaurable jusqu'à la purge ; le texte de la règle le dit |
| Fichier téléchargé il y a 8 jours mais utilisé hier | Pris : l'âge ne voit pas la dernière utilisation, qui n'est pas fiable sous Windows. Il sera retéléchargé |
| L'outil change l'emplacement de son cache | Dossier absent : règle écartée. Une nouvelle version de la règle suit |
| Antivirus pendant le déplacement | Échec explicite de l'élément ; mesuré à la tâche 2 |
| Résumé approuvé sans lire la liste | Mise en quarantaine réversible ; « purger » reste un second mot |

## Sources

- NuGet : [emplacements et variables](https://learn.microsoft.com/en-us/nuget/consume-packages/managing-the-global-packages-and-cache-folders)
- npm : [cache](https://docs.npmjs.com/cli/commands/npm-cache), [définition de `cache`](https://github.com/npm/cli/blob/latest/workspaces/config/lib/definitions/definitions.js)
- pip : [cache](https://pip.pypa.io/en/stable/topics/caching/)
- VS Code : [emplacement](https://github.com/microsoft/vscode/blob/main/src/vs/platform/environment/common/environmentService.ts), [variables](https://github.com/microsoft/vscode/blob/main/src/vs/platform/environment/node/userDataPath.ts), [téléchargement](https://github.com/microsoft/vscode/blob/main/src/vs/platform/extensionManagement/node/extensionDownloader.ts)
