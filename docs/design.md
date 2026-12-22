# Zaki Cleaner, document de conception

Dec 21, 2026 · @Zakaria SMAHI

Zaki Cleaner devient un outil de nettoyage open source, multiplateforme, qui montre tout ce qu’il va faire avant de le faire.

## Intention et objectifs

Il reprend l’idée du script de 2009, dépanner des amis dont le PC est lent, avec la transparence d’un BleachBit et une interface moderne.

**Objectifs**

- Diagnostiquer : espace disque, démarrage, processus gourmands.
- Nettoyer : temporaires, caches, corbeille, avec taille, raison et risque affichés.
- Explorer les gros fichiers, sans suppression automatique.
- Fonctionner sur Windows, macOS et Linux, en français d’abord, puis en anglais.

**Non-objectifs** : nettoyage du registre, optimiseur de RAM, défragmentation, réparation de disque, redémarrage forcé, télémétrie.

**L’échec serait** de supprimer une donnée que l’utilisateur voulait garder, même si l’outil libère beaucoup d’espace.

## Approches

L’application de bureau Tauri, avec une CLI sur le même cœur Rust, est retenue.

| Approche | Atout | Limite | Décision |
| --- | --- | --- | --- |
| CLI seule | Rapide à livrer | Intimidante pour le grand public | Écartée comme produit final |
| CLI + TUI (`ratatui`) | Un binaire léger | Reste dans un terminal | Écartée |
| Tauri + CLI | Interface moderne, cœur partagé | Front web, installateurs, signature | Retenue |

## Domaine et sécurité

Le domaine décide ce qui peut être supprimé sans risque ; l’exécution ne fait qu’appliquer un plan approuvé.

| Concept | Rôle |
| --- | --- |
| `RègleDeNettoyage` | Cible, OS, conditions, niveau de risque, explication |
| `Constat` | Identité de la cible (volume, identifiant de fichier, taille, date), règle et sa version, risque, explication, action proposée |
| `PlanDeNettoyage` | Sélection immuable de constats |
| `PlanApprouvé` | Seul type accepté et consommé par l’exécuteur ; champs privés, construit uniquement par l’approbation |
| `Rapport` | Actions réussies, ignorées, échouées, espace libéré |

**Invariants**

1. Le scan ne modifie rien.
2. Un plan approuvé n’autorise que les actions approuvées sur les cibles examinées. L’identité est revérifiée à l’exécution ; une cible changée est ignorée. Windows permet de supprimer par le handle vérifié. Linux et macOS suppriment par nom : on opère depuis le descripteur du dossier parent, on renomme en zone d’attente, puis on revérifie avant de supprimer.
3. Les liens symboliques et jonctions ne sont jamais suivis, ni pour parcourir, ni pour lire l’identité, la taille ou la date d’une cible.
4. Les racines et les chemins protégés sont dans le code. Une racine résolue n’est acceptée que si elle figure dans la liste blanche de son OS, par égalité exacte des chemins canonisés, et si la liste noire ne la refuse pas. La liste noire des cibles ignore la casse et normalise les préfixes Windows (`\\?\C:` et `C:`). Contrôle au scan, puis à l’exécution sur la cible réelle.
5. Caches régénérables : suppression directe. Tout le reste : quarantaine restaurable. Les fichiers temporaires ne sont pas des caches régénérables (pièces jointes ouvertes, sauvegardes automatiques) : quarantaine. L’espace n’est libéré qu’à sa purge, et l’interface le dit. En v0.2, la suppression n’est pas exécutable : un plan qui en contient une est refusé en entier.
6. Les règles à risque sont décochées par défaut.
7. L’interface tourne sans privilèges ; seul un assistant séparé et limité est élevé, à la demande.

**Quarantaine** : aucun contenu n’est perdu. Un original n’est retiré qu’une fois son contenu vérifié en quarantaine, et une restauration n’écrase jamais un fichier existant. Le manque d’espace, les droits insuffisants et les fichiers verrouillés produisent un échec explicite, jamais une suppression définitive de repli. Un fichier sur un autre volume que la quarantaine produit un échec explicite en v0.2 ; à partir de la v0.2.x, il est copié, vérifié, puis retiré (voir Stockage).

**Assistant privilégié** : il ne fait pas confiance à l’application. Il reçoit des identifiants de règles et de cibles, les revalide avec ses propres règles embarquées, jamais avec des fichiers modifiables par l’utilisateur, et refuse tout le reste. La v0.x s’en passe et se limite aux fichiers de l’utilisateur.

**Stockage de la quarantaine** : dans les données applicatives de l’utilisateur, avec chemin d’origine, identité et règle ; jamais sous une racine de la liste blanche ni dans un dossier temporaire. Une zone par volume est écartée : sous Linux, elle tomberait dans `/tmp` ou `/var/tmp`, parfois en mémoire. Même volume : renommage sans écrasement. Entre volumes, à partir de la v0.2.x avec la purge : copie, vérification, puis retrait de l’original, avec un journal qui permet la réconciliation après interruption.

**Tailles** : observée au scan, vérifiée avant l’opération, puis libérée après purge. Les deux premières sont des estimations (liens physiques, fichiers creux, clones). Un fichier qui a des liens physiques hors des chemins examinés n’est jamais annoncé comme libérable. Là où le nombre de liens n’est pas lu (Windows en v0.1), l’interface le dit.

**Âge** : compté depuis la plus récente des dates de modification et de création (`ctime` sous Unix), pour qu’un fichier tout juste extrait d’une archive ne paraisse pas ancien.

**Déterminisme** : à règles et état identiques, mêmes décisions, dans un ordre stable. Les erreurs d’évaluation sont signalées, jamais ignorées : une date dans le futur ou une cible protégée sous une racine acceptée produisent un problème, pas un silence. La version du schéma est indépendante de celle de l’application.

**Exécution** : synchrone, sans Tokio. Parcours séquentiel d’abord ; Rayon si les mesures le justifient.

## Exécution et quarantaine (v0.2)

La v0.2 met en quarantaine et restaure, sur le volume de la quarantaine seulement. Elle ne purge rien, ne supprime rien et ne libère donc aucun espace : le rapport distingue la taille mise en quarantaine de l’espace libéré, qui vaut zéro, et le dit.

**Aucune destruction** : le code ne contient aucun appel qui supprime, remplace ou tronque un fichier, ni `std::fs::rename` (qui remplace). Un test lit les sources et le prouve. La seule exception nommée est la troncature du journal à sa dernière ligne valide.

### Plan et approbation

- Pas de fichier de plan. `zaki clean` scanne, affiche, demande la confirmation et exécute dans le même processus : le plan approuvé n’existe qu’en mémoire.
- Avant la confirmation, chaque fichier du plan est affiché (chemin, taille, règle). Ce qui est affiché est exactement ce qui sera exécuté.
- Seule la réponse exacte `oui` approuve. Toute autre réponse, une ligne vide ou la fin de l’entrée abandonne sans rien toucher (code 4). Aucune option ne saute la confirmation.
- Le plan est construit à partir des constats sélectionnés explicitement ; il est refusé en entier, avec toutes les raisons, s’il est vide, s’il contient une suppression, un risque autre que faible (v0.2) ou deux fois le même chemin. Exclure des constats est un choix explicite de l’utilisateur, jamais un filtrage silencieux.
- Un scan qui a une racine refusée ne produit aucun plan.
- Les constats situés sur un autre volume que la quarantaine n’entrent pas dans le plan : ils sont affichés à part, avec leurs chemins, « non pris en charge en v0.2 ».
- Pas d’expiration : tout est revérifié sur le disque réel à l’exécution.

### Vérification à l’exécution

À l’exécution, le scan n’est plus cru. Pour chaque cible :

1. La racine est résolue de nouveau et recontrôlée (liste blanche exacte, chemins protégés) ; la cible doit être dessous.
2. La cible est ouverte sans suivre aucun lien. Unix : descente composant par composant depuis la racine (`openat` avec `O_NOFOLLOW | O_DIRECTORY`), identité lue depuis le dossier parent. Windows : handle ouvert avec `FILE_FLAG_OPEN_REPARSE_POINT`, accès `DELETE`, partage en lecture seule ; son chemin réel doit être sous la racine résolue et hors des chemins protégés. macOS : le chemin réel (`F_GETPATH`) est aussi contrôlé.
3. Le scan et l’exécution lisent l’identité par la même fonction. Le candidat relu est réévalué par le domaine : même règle, même version, même identité, sinon la cible est ignorée.
4. Déplacement sans écrasement vers la quarantaine, relatif au dossier déjà ouvert (Windows : par le handle vérifié, avec `NtSetInformationFile(FileRenameInformation)`, `RootDirectory` et `ReplaceIfExists` faux ; Linux : `renameat2(RENAME_NOREPLACE)` ; macOS : `renameatx_np(RENAME_EXCL)`), puis seconde lecture de l’identité. Si elle diffère, le fichier est remis en place sans écrasement ; si sa place est prise, il reste en quarantaine, marqué modifié, ou, si ce n’est pas un fichier ordinaire (dossier, lien, jonction substitués), conservé comme substitut. Un système de fichiers qui ne sait pas renommer sans écraser produit un échec explicite. Sous Windows, kernel32 (`SetFileInformationByHandle(FileRenameInfo)`) refuse un `RootDirectory` non nul (erreur 87, constaté à la tâche 2 du plan v0.2) : on passe donc par ntdll. Seul `STATUS_SUCCESS` est un succès ; tout autre NTSTATUS, même informatif ou inconnu, est un échec.

Issues d’un élément : réussie, ignorée (la cible a changé, ce n’est pas un échec), remise en place, conservée en quarantaine (modifiée), substitut conservé, échouée (verrouillage, droits, autre volume, erreur d’entrée-sortie).

Un substitut conservé (dossier, lien ou jonction qui a pris la place de la cible et n’a pas pu être remis) reste en quarantaine. L’outil ne le restaure pas : le rapport donne son chemin complet en quarantaine et le chemin d’origine, pour un traitement à la main. Aucune purge future ne le supprimera sans confirmation explicite.

### Journal et réconciliation

- Un dossier par exécution dans la quarantaine : un journal et les fichiers numérotés. Le journal est en ajout seul, une ligne par enregistrement avec sa somme de contrôle, chemins encodés sans perte. Il sert d’historique.
- Une seule commande à la fois touche la quarantaine (verrou exclusif du système, libéré si le processus meurt).
- Pour chaque élément : `prévu` et synchronisation du journal, vérification et déplacement, synchronisation des dossiers (Unix), seconde vérification, puis l’issue et synchronisation. Sous Unix, les dossiers sont aussi synchronisés à la création de l’exécution et du journal.
- Si l’écriture ou la synchronisation du journal échoue, plus rien n’est déplacé.
- Si les dossiers ne se synchronisent pas après un déplacement, aucune issue n’est écrite : l’élément reste « prévu », tout s’arrête (code 3) et la réconciliation lira le disque. Même règle à la restauration.
- Après un arrêt, on ne reprend pas le plan : l’approbation est morte avec le processus. La réconciliation remet le journal en accord avec le disque au début de toute commande qui touche la quarantaine. Le cas d’usage la fait lui-même, après la validation du dossier et la prise du verrou : aucun appelant ne peut l’oublier. Une exécution qui ne peut pas être réconciliée (journal illisible, disque illisible) est signalée, code 3, et n’empêche pas la commande, les exécutions étant indépendantes. Un journal vide (en-tête jamais écrit) n’a aucun élément. Elle n’ajoute que des enregistrements et ne déplace aucun fichier. Un élément `prévu` sans issue devient : réussi (en quarantaine, même identité), conservé modifié (en quarantaine, autre identité), substitut conservé (en quarantaine, pas un fichier ordinaire), non exécuté (absent de la quarantaine et présent à l’origine avec la même identité) ou introuvable (tout autre cas, signalé en évidence). Le disque est lu avant tout ajout ; s’il ne se lit pas, rien n’est ajouté.
- Le journal est une entrée non fiable. Avant tout ajout, il est tronqué à sa dernière ligne complète et valide. Une ligne invalide ailleurs rend l’exécution illisible : ni réconciliée ni restaurable. Un nom en quarantaine doit être un enfant direct du dossier des fichiers, en chiffres seulement.

### Restauration

- Le chemin d’origine lu dans le journal est revalidé à chaque fois : sous une racine acceptée maintenant, hors des chemins protégés. Un journal ne fait jamais écrire dans un dossier protégé.
- Le dossier parent est ouvert depuis la racine, composant par composant, sans suivre de lien ; sous Unix, chaque dossier sous la racine doit appartenir à l’utilisateur courant. Un dossier disparu est recréé sous la racine seulement, en 0700 sous Unix, et noté au journal. Unix : `openat` et `mkdirat` relatifs au dossier ouvert ; macOS : le chemin réel du parent est aussi contrôlé. Windows : chaque dossier de la descente est ouvert sans partage en suppression et gardé ouvert, ce qui empêche de renommer ou remplacer ses ancêtres ; une jonction est refusée ; le chemin réel du parent doit être le chemin attendu.
- La restauration prévue est notée au journal avec l’identité lue en quarantaine juste avant : après un arrêt, la réconciliation reconnaît à l’origine le fichier déplacé, même modifié. Si les dossiers ne se synchronisent pas après le déplacement, aucune issue n’est écrite et tout s’arrête : la réconciliation lira le disque.
- Le déplacement se fait sans écrasement, relativement au dossier vérifié. Emplacement occupé (fichier, dossier, lien, autre casse) : échec explicite, l’élément reste en quarantaine.
- La source en quarantaine doit être un fichier ordinaire ; si son identité diffère du journal, elle est restaurée et le rapport le signale.
- Restaurer un élément déjà restauré ne fait rien et n’est pas un échec. Pas de confirmation : une restauration ne peut rien écraser.

### Emplacement et droits de la quarantaine

- Windows et macOS : `ZakiCleaner/quarantine` sous les données locales de l’utilisateur ; Linux : `zaki-cleaner/quarantine` sous `$XDG_DATA_HOME` (par défaut `~/.local/share`).
- Contrôlé au début de chaque commande : chemin canonique, sous le dossier personnel, ni égal, ni dessous, ni ancêtre d’une racine de la liste blanche, pas sous le dossier temporaire résolu. Sinon, code 1 et rien n’est fait. La quarantaine est un sous-arbre protégé.
- Unix : dossiers créés en 0700 ; un dossier existant doit appartenir à l’utilisateur et n’ouvrir aucun droit au groupe ni aux autres. Windows : ACL héritée du profil, sans manipulation en v0.2.

### Codes de sortie

0 : succès, même avec des cibles ignorées. 1 : refus (racine, liste protégée, quarantaine invalide ou verrouillée, plan refusé, règle invalide). 2 : usage. 3 : au moins un élément a échoué, est introuvable ou est un substitut conservé, ou le journal n’a pas pu être écrit. 4 : abandon à la confirmation.

## Architecture

```text
  app-desktop (Tauri)      cli            assemblent le tout
            |               |
            v               v
  application (cas d'usage, ports)  <---  infra-* (adaptateurs des ports)
            |
            v
  domain (règles, plan, invariants, sans I/O)

  Les flèches indiquent les dépendances de compilation.
```

Les dépendances pointent vers `domain` : les crates `infra-*` implémentent les ports déclarés par `application`. Les règles sont du code sensible : TOML à schéma strict et versionné (identifiant, OS, conditions, risque, explication, action autorisée). Les variables de chemins viennent d’une liste fermée résolue par les adaptateurs, et aucune commande arbitraire n’est possible.

## Interface

```text
+----------------+------------------------------------------------+
| Zaki Cleaner   | 3,2 Go récupérables                            |
|                | Exemple. Rien n'a encore été supprimé.         |
| > Nettoyage    |                                                |
|   Diagnostic   | [x] Fichiers temporaires   1,4 Go  risque faible|
|   Gros fichiers| [x] Cache des navigateurs  1,1 Go  risque faible|
|   Démarrage    | [ ] Corbeille              0,7 Go  définitif    |
|   Historique   |            [Voir le détail] [Vérifier le plan] |
+----------------+------------------------------------------------+
```

Le parcours est toujours scanner, examiner, confirmer, puis lire le rapport. Thèmes clair et sombre, navigation au clavier. Cette esquisse fixe la structure ; le style visuel reste à maquetter.

## Étapes, tests et open source

Aucune suppression n’est livrée avant que le scan et la simulation soient fiables.

| Version | Contenu | Critère de sortie |
| --- | --- | --- |
| **v0.1** | Domaine, règles, CLI en lecture seule, temporaires sur les trois OS | Scan sans effet de bord ; sur des arborescences témoins, aucun fichier interdit n’est signalé |
| **v0.2** | Exécution, quarantaine et restauration sur un même volume, historique | Rien n’est touché hors du plan approuvé ; aucun contenu n’est perdu |
| **v0.2.x** | Purge, quarantaine entre volumes | Aucun contenu n’est perdu avant la purge demandée |
| **v0.3** | Interface Tauri pour le nettoyage | L’écran reflète exactement le plan du moteur |
| **v0.4** | Diagnostic, gros fichiers, démarrage réversible | Le diagnostic ne détruit rien |
| **v1.0** | Installateurs, signature, anglais | Distribution reproductible et signée |

**Tests** : unitaires sur le domaine, tests par propriétés sur les chemins protégés, intégration sur des arborescences temporaires, CI sur les trois OS dès la première tâche. Aucune variable d’environnement ni option ne permet d’élargir la liste blanche, même pour les tests : ceux-ci injectent un `Environment` de test.

**Open source (proposition)** : licence Apache-2.0 et règles rédigées indépendamment, avec leur source notée, sans copier le code ni les définitions de BleachBit, sous GPL. Chaque nouvelle règle passe par une revue et un test.

**Laissé à l’implémentation** : framework front, format exact du journal (ses exigences sont fixées plus haut), durée de quarantaine.

## Annexe : dépendances de compilation

- `zaki-domain` : std seule.
- `zaki-application` → `zaki-domain`.
- `zaki-infra` → `zaki-application`, `zaki-domain` (implémente les ports).
- `zaki-cli` (puis l'application Tauri) → assemble le tout.

En v0.1, une seule crate `zaki-infra` avec des modules par OS remplace les trois crates `infra-*`.
