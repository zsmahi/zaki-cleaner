# Zaki Cleaner, document de conception

Dec 21, 2026 · @Zakaria SMAHI

Zaki Cleaner devient un outil de nettoyage open source, multiplateforme, qui montre tout ce qu’il va faire avant de le faire.

## Intention et objectifs

Il reprend l’idée du script de 2009, dépanner des amis dont le PC est lent, avec la transparence d’un BleachBit et une interface moderne.

**Objectifs**

- Diagnostiquer : espace disque, démarrage, processus gourmands.
- Nettoyer : temporaires, caches, corbeille, avec taille, raison et risque affichés.
- Explorer les gros fichiers, sans suppression automatique.
- Fonctionner sur Windows, macOS et Linux, en français et en anglais.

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
4. Les racines et les chemins protégés sont dans le code ; seule exception (v0.4), le nom d’un dossier de profil, lu dans la liste du navigateur puis contrôlé : un dossier direct de l’emplacement fixe, ni lien ni jonction (ADR 0009). Une racine résolue n’est acceptée que si elle figure dans la liste blanche de son OS, par égalité exacte des chemins canonisés, et si la liste noire ne la refuse pas. La liste noire des cibles ignore la casse et normalise les préfixes Windows (`\\?\C:` et `C:`). Contrôle au scan, puis à l’exécution sur la cible réelle.
5. Caches régénérables : quarantaine puis purge, comme tout le reste (ADR 0006). Les fichiers temporaires ne sont pas des caches régénérables (pièces jointes ouvertes, sauvegardes automatiques) : quarantaine. L’espace n’est libéré qu’à sa purge, et l’interface le dit. En v0.2, la suppression n’est pas exécutable : un plan qui en contient une est refusé en entier ; cela reste vrai en v0.2.1, dont la seule destruction est la purge (voir Purge).
6. Les règles à risque sont décochées par défaut. En ligne de commande, une règle à risque moyen n’est prise que si elle est nommée (v0.5.1). Un risque élevé n’entre dans aucun plan.
7. L’interface tourne sans privilèges ; seul un assistant séparé et limité est élevé, à la demande.

**Quarantaine** : aucun contenu n’est perdu. Un original n’est retiré qu’une fois son contenu vérifié en quarantaine, et une restauration n’écrase jamais un fichier existant. Le manque d’espace, les droits insuffisants et les fichiers verrouillés produisent un échec explicite, jamais une suppression définitive de repli. Un fichier sur un autre volume que la quarantaine produit un échec explicite de la v0.2 à la v0.2.2 ; à partir de la v0.7, il est copié, vérifié, puis retiré (voir Stockage).

**Assistant privilégié** : il ne fait pas confiance à l’application. Il reçoit des identifiants de règles et de cibles, les revalide avec ses propres règles embarquées, jamais avec des fichiers modifiables par l’utilisateur, et refuse tout le reste. Jusqu’à la v0.8, Zaki s’en passe et se limite aux fichiers de l’utilisateur ; la v0.9 le conçoit, avec son ADR.

**Stockage de la quarantaine** : dans les données applicatives de l’utilisateur, avec chemin d’origine, identité et règle ; jamais sous une racine de la liste blanche ni dans un dossier temporaire. Une zone par volume est écartée : sous Linux, elle tomberait dans `/tmp` ou `/var/tmp`, parfois en mémoire. Même volume : renommage sans écrasement. Entre volumes, à partir de la v0.7 : copie, vérification, puis retrait de l’original, avec un journal qui permet la réconciliation après interruption.

**Tailles** : observée au scan, vérifiée avant l’opération, puis libérée après purge. Les deux premières sont des estimations (liens physiques, fichiers creux, clones). Un fichier qui a des liens physiques hors des chemins examinés n’est jamais annoncé comme libérable. Là où le nombre de liens n’est pas lu (Windows en v0.1), l’interface le dit.

**Âge** : compté depuis la plus récente des dates de modification et de création (`ctime` sous Unix), pour qu’un fichier tout juste extrait d’une archive ne paraisse pas ancien. Un cache de navigateur (v0.4) est pris sans condition d’âge (ADR 0010). Un paquet NuGet ou uv (v0.5.1) est un tout : son âge est celui de son fichier le plus récent (ADR 0013).

**Déterminisme** : à règles et état identiques, mêmes décisions, dans un ordre stable. Les erreurs d’évaluation sont signalées, jamais ignorées : une date dans le futur ou une cible protégée sous une racine acceptée produisent un problème, pas un silence. La version du schéma est indépendante de celle de l’application.

**Exécution** : synchrone, sans Tokio (Tauri l'amène dans l'interface seulement, ADR 0008). Le scan lit les dossiers avec quatre fils de la bibliothèque standard, sans Rayon (mesures : plan v0.3, tâche 16) ; un seul fil évalue les candidats, et le rapport est trié, donc le même quel que soit l’ordre de lecture. Tout le reste est séquentiel.

## Exécution et quarantaine (v0.2)

La v0.2 met en quarantaine et restaure, sur le volume de la quarantaine seulement. Elle ne purge rien, ne supprime rien et ne libère donc aucun espace : le rapport distingue la taille mise en quarantaine de l’espace libéré, qui vaut zéro, et le dit.

**Aucune destruction** : le code ne contient aucun appel qui supprime, remplace ou tronque un fichier, ni `std::fs::rename` (qui remplace). Un test lit les sources et le prouve. La seule exception nommée est la troncature du journal à sa dernière ligne valide.

### Plan et approbation

- Pas de fichier de plan. `zaki clean` scanne, affiche, demande la confirmation et exécute dans le même processus : le plan approuvé n’existe qu’en mémoire. `zaki clean <règle>…` (v0.2.2) n’applique que les règles nommées ; sans nom, toutes celles du système à risque faible, et les autres sont nommées comme laissées (v0.5.1). Un seul nom inconnu refuse tout, avant le scan.
- Avant la confirmation, jusqu’à 50 fichiers, chaque fichier du plan est affiché (chemin, taille, règle). Au-delà (v0.2.2), un résumé par règle (nombre, taille, place sur le disque) est affiché, et la réponse `liste` montre chaque fichier, page par page, puis repose la question ; rien n’approuve depuis ces pages. La liste vient du plan en mémoire : elle est exactement ce qui sera exécuté. Même règle pour `zaki purge`, où chaque fichier « MODIFIÉ » est toujours listé avec son chemin, sans le demander.
- En ligne de commande, seule la réponse `oui`, ou `yes` en anglais (v0.5), approuve, quelle que soit la casse (v0.4.1, ADR 0001), sans espace ni autre caractère ; dans l'interface, un bouton (voir Interface). `liste` et `liste <règle>` (v0.2.2) montrent sans approuver. Chaque page attend une réponse ; aucun mot n'y approuve rien. Toute autre réponse, une ligne vide ou la fin de l’entrée abandonne sans rien toucher (code 4). Sauf pour « non », une ligne vide ou la fin de l'entrée, le refus rappelle le mot attendu (v0.4.1). Aucune option ne saute la confirmation.
- Le plan est construit à partir des constats sélectionnés explicitement ; il est refusé en entier, avec toutes les raisons, s’il est vide, s’il contient une suppression, un risque élevé (autre que faible jusqu’à la v0.5) ou deux fois le même chemin. Exclure des constats est un choix explicite de l’utilisateur, jamais un filtrage silencieux.
- Une règle peut nommer les programmes qui utilisent son cache (v0.2.2) : ceux qui tournent sont annoncés avant la question, avec leur nombre, sans refuser. Zaki lit le nom des processus, n'en ouvre et n'en arrête aucun ; une liste illisible est dite. Un navigateur ouvert (v0.4) est écarté, pas seulement annoncé (voir Navigateurs). S'il s'ouvre après l'analyse, la question dit que son cache sera laissé ; elle dit aussi, pour tout cache de navigateur, qu'il ne revient en général qu'avant de rouvrir le navigateur.
- Compte rendu (v0.2.2) : au-delà de 50 éléments, réussites et ignorés sont comptés par règle ; chaque échec, introuvable ou substitut est listé en entier. Exception (v0.4) : les fichiers introuvables depuis un arrêt brutal sont comptés pour une règle qui en a plus de 50, car un cache de navigateur est noté d'avance (ADR 0010) ; `zaki quarantine <exécution>` les liste. L'interface en fait une seule alerte par mise de côté dès deux. Une ligne d'avancement toutes les 5 secondes, « Préparation… » tant que la liste d'un cache s'écrit au journal ; si elle ne peut pas être écrite, l'exécution continue.
- Un scan qui a une racine refusée ne produit aucun plan. Un cache absent, déplacé par une variable d’environnement, ou atteint par un lien (v0.2.2) n’est pas une racine refusée : sa seule règle est écartée et signalée, et la liste blanche ne s’élargit pas.
- Les constats situés sur un autre volume que la quarantaine n’entrent pas dans le plan : ils sont affichés à part, avec leurs chemins, « non pris en charge en v0.2 ».
- Pas d’expiration : tout est revérifié sur le disque réel à l’exécution.

### Vérification à l’exécution

À l’exécution, le scan n’est plus cru. Pour chaque cible :

1. La racine est résolue de nouveau et recontrôlée (liste blanche exacte, chemins protégés) ; la cible doit être dessous.
2. La cible est ouverte sans suivre aucun lien. Unix : descente composant par composant depuis la racine (`openat` avec `O_NOFOLLOW | O_DIRECTORY`), identité lue depuis le dossier parent. Windows : handle ouvert avec `FILE_FLAG_OPEN_REPARSE_POINT`, accès `DELETE`, partage en lecture seule ; son chemin réel doit être sous la racine résolue et hors des chemins protégés. macOS : le chemin réel (`F_GETPATH`) est aussi contrôlé.
3. Le scan et l’exécution lisent l’identité par la même fonction. Le candidat relu est réévalué par le domaine : même règle, même version, même identité, sinon la cible est ignorée.
4. Déplacement sans écrasement vers la quarantaine, relatif au dossier déjà ouvert (Windows : par le handle vérifié, avec `NtSetInformationFile(FileRenameInformation)`, `RootDirectory` et `ReplaceIfExists` faux ; Linux : `renameat2(RENAME_NOREPLACE)` ; macOS : `renameatx_np(RENAME_EXCL)`), puis seconde lecture de l’identité. Si elle diffère, le fichier est remis en place sans écrasement ; si sa place est prise, il reste en quarantaine, marqué modifié, ou, si ce n’est pas un fichier ordinaire (dossier, lien, jonction substitués), conservé comme substitut. Un système de fichiers qui ne sait pas renommer sans écraser produit un échec explicite. Sous Windows, kernel32 (`SetFileInformationByHandle(FileRenameInfo)`) refuse un `RootDirectory` non nul (erreur 87, constaté à la tâche 2 du plan v0.2) : on passe donc par ntdll. Seul `STATUS_SUCCESS` est un succès ; tout autre NTSTATUS, même informatif ou inconnu, est un échec.

Issues d’un élément : réussie, ignorée (la cible a changé, ce n’est pas un échec), remise en place, conservée en quarantaine (modifiée), substitut conservé, échouée (verrouillage, droits, autre volume, erreur d’entrée-sortie).

Un substitut conservé (dossier, lien ou jonction qui a pris la place de la cible et n’a pas pu être remis) reste en quarantaine. L’outil ne le restaure pas : le rapport donne son chemin complet en quarantaine et le chemin d’origine, pour un traitement à la main. L’outil ne le purge pas non plus (voir Purge).

### Journal et réconciliation

- Un dossier par exécution dans la quarantaine : un journal et les fichiers numérotés. Le journal est en ajout seul, une ligne par enregistrement avec sa somme de contrôle, chemins encodés sans perte. Il dit seul où est chaque fichier. Les dates des suppressions et des remises en place sont notées à part (v0.5, ADR 0011).
- Une seule commande à la fois touche la quarantaine (verrou exclusif du système, libéré si le processus meurt).
- Pour chaque élément : `prévu` et synchronisation du journal, vérification et déplacement, synchronisation des dossiers (Unix), seconde vérification, puis l’issue et synchronisation. Sous Unix, les dossiers sont aussi synchronisés à la création de l’exécution et du journal. Pour un cache de navigateur, tous les `prévu` d’un dossier sont écrits et synchronisés avant son premier déplacement, et ceux qui sont laissés reçoivent « non exécuté » (ADR 0010).
- Si l’écriture ou la synchronisation du journal échoue, plus rien n’est déplacé.
- Si les dossiers ne se synchronisent pas après un déplacement, aucune issue n’est écrite : l’élément reste « prévu », tout s’arrête (code 3) et la réconciliation lira le disque. Même règle à la restauration.
- Après un arrêt, on ne reprend pas le plan : l’approbation est morte avec le processus. La réconciliation remet le journal en accord avec le disque au début de toute commande qui touche la quarantaine. Le cas d’usage la fait lui-même, après la validation du dossier et la prise du verrou : aucun appelant ne peut l’oublier. Une exécution qui ne peut pas être réconciliée (journal illisible, disque illisible) est signalée, code 3, et n’empêche pas la commande, les exécutions étant indépendantes. Un journal vide (en-tête jamais écrit) n’a aucun élément. Elle n’ajoute que des enregistrements et ne déplace aucun fichier. Un élément `prévu` sans issue devient : réussi (en quarantaine, même identité), conservé modifié (en quarantaine, autre identité), substitut conservé (en quarantaine, pas un fichier ordinaire), non exécuté (absent de la quarantaine et présent à l’origine avec la même identité) ou introuvable (tout autre cas, signalé en évidence). Le disque est lu avant tout ajout ; s’il ne se lit pas, rien n’est ajouté.
- Le journal est une entrée non fiable. Avant tout ajout, il est tronqué à sa dernière ligne complète et valide. Une ligne invalide ailleurs rend l’exécution illisible : ni réconciliée ni restaurable. Un nom en quarantaine doit être un enfant direct du dossier des fichiers, en chiffres seulement.

### Restauration

- Le chemin d’origine lu dans le journal est revalidé à chaque fois : sous une racine acceptée maintenant, hors des chemins protégés. Un journal ne fait jamais écrire dans un dossier protégé.
- Le dossier parent est ouvert depuis la racine, composant par composant, sans suivre de lien ; sous Unix, chaque dossier sous la racine doit appartenir à l’utilisateur courant. Un dossier disparu est recréé sous la racine seulement, en 0700 sous Unix, et noté au journal. Unix : `openat` et `mkdirat` relatifs au dossier ouvert ; macOS : le chemin réel du parent est aussi contrôlé. Windows : chaque dossier de la descente est ouvert sans partage en suppression et gardé ouvert, ce qui empêche de renommer ou remplacer ses ancêtres ; une jonction est refusée ; le chemin réel du parent doit être le chemin attendu, sans tenir compte de la casse (v0.2.2 : un outil peut recréer `pip\cache` en `pip\Cache`).
- Racine absente, remplacée par un lien, ou réglée ailleurs par une variable (v0.2.2) : rien n'est restauré, le dossier attendu et la cause sont nommés, code 3. Zaki ne recrée jamais une racine.
- Un cache de navigateur (v0.4) n'est remis que s'il est encore entier ; arrêtée en route, la remise laisse son index de côté et se relance (voir Navigateurs).
- La restauration prévue est notée au journal avec l’identité lue en quarantaine juste avant : après un arrêt, la réconciliation reconnaît à l’origine le fichier déplacé, même modifié. Si les dossiers ne se synchronisent pas après le déplacement, aucune issue n’est écrite et tout s’arrête : la réconciliation lira le disque.
- Le déplacement se fait sans écrasement, relativement au dossier vérifié. Emplacement occupé (fichier, dossier, lien, autre casse) : échec explicite, l’élément reste en quarantaine.
- La source en quarantaine doit être un fichier ordinaire ; si son identité diffère du journal, elle est restaurée et le rapport le signale.
- Restaurer un élément déjà restauré ne fait rien et n’est pas un échec. Pas de confirmation : une restauration ne peut rien écraser.

### Emplacement et droits de la quarantaine

- Windows et macOS : `ZakiCleaner/quarantine` sous les données locales de l’utilisateur ; Linux : `zaki-cleaner/quarantine` sous `$XDG_DATA_HOME` (par défaut `~/.local/share`).
- Contrôlé au début de chaque commande : chemin canonique, sous le dossier personnel, ni égal, ni dessous, ni ancêtre d’une racine de la liste blanche, pas sous le dossier temporaire résolu. Sinon, code 1 et rien n’est fait. La quarantaine est un sous-arbre protégé.
- Unix : dossiers créés en 0700 ; un dossier existant doit appartenir à l’utilisateur et n’ouvrir aucun droit au groupe ni aux autres. Windows : ACL héritée du profil, sans manipulation en v0.2.

### Codes de sortie

0 : succès, même avec des cibles ignorées. 1 : refus (racine, liste protégée, quarantaine invalide ou verrouillée, plan refusé, règle invalide ou inconnue (`zaki clean <règle>`, v0.2.2)). 2 : usage. 3 : au moins un élément a échoué, est introuvable ou est un substitut conservé, ou le journal n’a pas pu être écrit. 4 : abandon à la confirmation. `zaki quarantine`, qui ne fait que lister, a sa propre règle (voir plus bas).

## Purge (v0.2.1)

`zaki purge <exécution> [<élément>…]` détruit définitivement des fichiers en quarantaine, après affichage et confirmation. Sans liste, elle porte sur tous les éléments en quarantaine de l'exécution. La quarantaine entre volumes attend la v0.7 ; un plan de nettoyage qui contient une suppression reste refusé.

**Invariant** : rien n'est jamais détruit hors de la quarantaine. Dans la quarantaine, la seule destruction est celle d'un élément du plan montré à l'utilisateur, un par un ou en résumé avec sa liste complète à la demande, tout élément MODIFIÉ étant toujours nommé ; il est confirmé par « purger », ou `delete` en anglais, en ligne de commande, ou par le bouton « Supprimer définitivement » de la boîte de confirmation dans l'interface (ADR 0007), relu juste avant et inchangé. Elle porte sur un fichier à la fois, jamais sur un dossier, un lien ou une jonction.

### Sélection et confirmation

- Une exécution, ou des éléments nommés de cette exécution ; à partir de la v0.2.2, nommés aussi par plage de numéros ou par règle, pour `restore` comme pour `purge`. Une plage est comparée aux éléments connus, jamais développée ; une borne ou une règle inconnue, ou une plage inversée, refuse tout. Un élément désigné par son numéro mais resté à sa place est un échec (code 3), comme, pour `purge`, un élément restauré ; restaurer un élément déjà restauré ou purger un élément déjà purgé n'en est pas un. Une plage ou une règle passe ces éléments. Ni sélection par durée, ni « tout ».
- La quarantaine est validée, verrouillée et réconciliée avant l'affichage. Le verrou est tenu pendant la question : une autre commande est refusée (« La quarantaine est utilisée par une autre commande zaki. »).
- Avant la question (résumé par règle au-delà de 50 éléments, voir Plan et approbation) : pour chaque élément, son numéro, son chemin d'origine, sa taille et sa place sur le disque ; les éléments « MODIFIÉ » marqués et comptés à part ; ceux qui ont un autre lien physique, qui ne libéreront rien ; ce qui ne sera pas purgé et pourquoi ; puis les totaux et « Suppression définitive : `zaki restore` ne pourra plus les rendre. »
- En ligne de commande, seule la réponse exacte `purger`, ou `delete` en anglais (v0.5), approuve ; dans l'interface, la boîte de l'ADR 0007. `liste` et `liste <règle>` (v0.2.2) montrent sans approuver. Toute autre réponse, dont `oui` et `yes`, une ligne vide ou la fin de l'entrée abandonne sans rien détruire (code 4). Sauf pour « non », une ligne vide ou la fin de l'entrée, le refus rappelle le mot attendu (v0.4.1). Aucune option ne saute la question. Un mot différent de `oui` évite que l'habitude d'une action réversible approuve une action définitive.
- La lecture de la réponse est bornée d'après le mot attendu : sa longueur, plus 2 pour la fin de ligne, plus 1 pour voir un caractère de trop (6 octets pour `oui` et `yes`, 9 pour `purger` et `delete`). Avec `liste <règle>` (v0.2.2), la borne suit la plus longue réponse possible ; une réponse trop longue abandonne, et son reste n'est jamais lu comme une réponse. `clean` et `purge` partagent cette fonction.
- Le plan de purge n'existe qu'en mémoire (même raison que l'ADR 0001). S'il est vide, aucune question n'est posée.

### Deux comparaisons d'identité

| Moment | Référence | Constat | Résultat |
| --- | --- | --- | --- |
| À l'affichage | La dernière identité notée au journal | Autre volume ou autre identifiant | Ignoré et signalé |
| À l'affichage | La même | Même fichier, taille ou date changée | « MODIFIÉ », purgeable |
| Juste avant la destruction | Ce qui a été affiché | Toujours un fichier, mais tout écart, nombre de liens physiques compris | Ignoré et signalé : code 0 |
| Juste avant la destruction | La même | Plus rien, ou un dossier, un lien ou une jonction à sa place | Échoué : code 3, comme à l'affichage |

- La dernière identité notée est celle de la conservation pour un élément conservé modifié, pas celle du scan ; il est toujours affiché « MODIFIÉ ».
- Limite : Linux peut redonner à un nouveau fichier le numéro d'un fichier effacé. Un fichier mis par un autre programme à la place d'un élément effacé de la quarantaine peut alors passer pour le même fichier, changé : il est nommé « MODIFIÉ » et purgeable après confirmation, au lieu d'être refusé comme autre fichier.
- Le nombre de liens compte : si l'autre nom d'un fichier disparaît pendant la question, la purge détruirait le dernier exemplaire de ce qu'on a annoncé conservé ailleurs.
- Ignoré veut dire : le fichier est resté en quarantaine, rien n'est perdu, et une nouvelle purge l'affichera « MODIFIÉ » ou le refusera comme autre fichier. Échoué veut dire : quelque chose demande l'attention de l'utilisateur.
- Le verrou ne protège que contre `zaki`. C'est la seconde comparaison qui protège du reste. Rien n'est détruit hors du plan montré à l'utilisateur.

### Ne jamais sortir de la quarantaine

- Le journal ne fournit que des numéros, et un numéro ne désigne qu'un enfant direct de `files`. Le chemin d'origine est affiché, jamais utilisé.
- La quarantaine, le dossier de l'exécution et `files` sont ouverts un niveau à la fois, sans suivre de lien ni de jonction, et tous sur le même volume. Leur chemin réel est vérifié : Windows, chemin du handle, chaque dossier étant tenu sans partage en suppression ; Unix, le chemin validé doit désigner le dossier ouvert (même volume, même identifiant) ; macOS, `F_GETPATH` en plus. Sous Unix, où un dossier ouvert peut être déplacé, la vérification est refaite avant chaque destruction ; un écart arrête tout.
- La destruction est relative à `files` ouvert. Unix : `unlinkat` avec le drapeau `0`, qui refuse un dossier. Windows : un seul handle, ouvert sans suivre de point d'analyse et en ne partageant que la lecture, sert à relire, comparer et détruire ; personne ne peut donc ouvrir le fichier en écriture entre la comparaison et la destruction, qui a un effet immédiat sur le nom. Un système de fichiers qui ne le permet pas, ou un fichier en lecture seule, donne un échec explicite, sans repli ni changement d'attribut.
- Une seule fonction détruit, dans `zaki-infra/src/destroy.rs`. Elle n'accepte qu'un `ElementToDestroy` à champs privés, construit en ouvrant un numéro dans un `files` vérifié et en le comparant à ce qui a été affiché. Le test des sources (`destruction_only_in_purge`) interdit tout le reste, dans ce fichier aussi, et exige exactement un appel système destructeur par famille de systèmes et un seul appel de la fonction.
- Un journal illisible ou incohérent, ou une exécution non réconciliée, refuse la purge de toute l'exécution. `zaki quarantine` donne son dossier et sa taille occupée, pour un traitement à la main.
- Un fichier de `files` que le journal n'attend pas là n'est jamais purgé ; `zaki quarantine` le signale.
- Un élément qui a un autre lien physique est purgé : seul son nom en quarantaine disparaît, l'autre garde le contenu.

### Substituts conservés

Un substitut n'est jamais purgé par l'outil. Tout rapport qui le cite dit ce que c'est, d'après le disque au moment de l'affichage, donne ses deux chemins, et comment le retirer :

| Type lu | Ce que dit le rapport |
| --- | --- |
| Lien vers un dossier, ou jonction (Windows) | PowerShell : `[IO.Directory]::Delete('<chemin>')`, qui n'est pas récursif |
| Lien vers un fichier (Windows) | PowerShell : `[IO.File]::Delete('<chemin>')` |
| Lien (Unix) | `unlink '<chemin>'` |
| Dossier | Aucune commande : l'ouvrir et vérifier son contenu avant de le supprimer |
| Autre, ou illisible | Aucune commande : le type n'est pas connu |

Ces commandes retirent le lien seul, jamais sa cible, et échouent sur un dossier plein qui aurait pris sa place. Les apostrophes sont échappées ; un chemin qui ne s'écrit pas fidèlement (non Unicode, caractère invisible) ne donne aucune commande. Un substitut absent du disque est affiché « substitut retiré » et ne compte plus comme un problème.

### Déroulé, arrêt et réconciliation

- Avant la première purge d'une exécution, la ligne « schéma 2 » est ajoutée et synchronisée (ADR 0005).
- Pour chaque élément : `purge prévue` avec l'identité affichée et synchronisation du journal, dossiers vérifiés, relecture et comparaison, journal vérifié, destruction, synchronisation de `files` (Unix), absence constatée, puis l'issue et synchronisation.
- Après une purge ignorée, échouée ou non exécutée, l'élément reste en quarantaine, restaurable et purgeable de nouveau, avec une nouvelle confirmation.
- Avant chaque destruction, le journal du disque doit être celui qui est ouvert (même volume, même identifiant, un seul lien) et avoir la longueur écrite. Effacé, déplacé, remplacé, raccourci ou rallongé par un autre programme, il ne garderait pas la bonne trace : tout s'arrête, code 3. Il est vérifié encore après chaque issue écrite. Aucune commande n'ajoute à un journal dont la longueur a changé depuis son ouverture.
- Tout ce qui est affiché se voit : dans toutes les listes de toutes les commandes, les caractères invisibles d'un nom ou d'un message (contrôle, sens d'écriture, sans largeur, et tout ce qu'Unicode dit ignorable à l'affichage) sont écrits `\u{…}`. `zaki scan --json` les écrit `\uXXXX`, relus à l'identique. Un nom ne peut ni effacer sa ligne ni en forger une avant « purger ». Aucune commande n'est proposée pour un tel chemin.
- Un élément en échec n'arrête pas les autres. Si le journal ne s'écrit plus, plus rien n'est détruit. Si `files` ne se synchronise pas, ou si l'élément est encore visible après sa destruction, aucune issue n'est écrite et tout s'arrête (code 3) : la réconciliation lira le disque.
- Après un arrêt, la purge n'est jamais reprise (ADR 0002). La réconciliation ne détruit rien et ajoute :

| Ce que montre `files` | Issue ajoutée |
| --- | --- |
| Un fichier, même modifié | Purge non exécutée : il reste en quarantaine |
| Autre chose qu'un fichier | Purge non exécutée, signalé, jamais purgé par l'outil |
| Plus rien | Purgé, constaté après un arrêt : code 0, espace non compté |
| Disque illisible, ou dossiers non vérifiés | Rien, code 3 |

- « Plus rien » n'est conclu que si `files` a été ouvert et vérifié comme avant une destruction. Toute réconciliation utilise cette ouverture.
- Une dernière ligne à la somme juste mais au contenu inconnu rend l'exécution illisible ; seule une ligne incomplète ou à la somme fausse est écartée.

### Taille et place sur le disque

- « Taille » désigne toujours la taille du fichier, « place sur le disque » ce que le système lui alloue. En ligne de commande, aucun chiffre n'est affiché sans l'un de ces libellés, `zaki clean` compris.
- Dans l'interface, une seule mention par écran, près du total : « de place sur le disque ». Les cartes et les lignes du même écran suivent la même mesure. Une liste de fichiers montre la taille de chacun, et le dit sous son titre ; leur somme peut différer du total.
- **Espace libéré** : somme des places sur le disque, lues juste avant la destruction, des éléments dont la destruction est constatée pendant cette commande et qui n'avaient aucun autre lien physique. Tout le reste compte zéro, et le rapport dit pourquoi. Libellé : « Espace libéré : environ … de place sur le disque ».
- **Taille occupée** : même mesure, pour les fichiers ordinaires présents dans `files`. Les fichiers à plusieurs liens physiques sont cités à part, non comptés. Une place illisible est dite inconnue, et le total devient « au moins ».
- « Environ », parce que le système peut garder la place : instantané, clone, ou programme qui a encore le fichier ouvert.
- `zaki clean` annonce toujours « Espace libéré : 0 octet ».

### `zaki quarantine`

- Par exécution : durée en quarantaine, taille occupée, éléments avec leur état et leur taille. À partir de la v0.2.2, `zaki quarantine` résume les éléments par règle, et `zaki quarantine <exécution>` les donne tous. À la fin : le total de la taille occupée.
- La durée est donnée en jours entiers écoulés (« moins d'un jour » le premier jour). Date d'approbation future, antérieure au scan ou à 1970, ou en-tête absent : « durée inconnue ». Elle ne sélectionne jamais rien à remettre ni à supprimer ; elle décide seulement si le rappel s'affiche (v0.5).
- Codes de sortie. 0 : la liste est donnée, même si elle montre un problème déjà noté au journal (introuvable, substitut conservé), ou un élément disparu, ou remplacé par autre chose qu'un fichier, depuis sa mise en quarantaine. 3 : la réconciliation faite par cette commande découvre un problème (un élément introuvable ou un substitut conservé ; une fois noté, il ne donne plus que 0) ou en rencontre un (exécution illisible ou non réconciliée ; code 3 tant que cela dure). 1 : quarantaine invalide ou verrouillée. 2 : usage.

### Codes de sortie de `zaki purge`

0 : tout ce qui devait l'être est purgé, même avec des éléments ignorés, ou il n'y a rien à purger ; un élément déjà purgé, nommé ou non, donne 0. 1 : refus (quarantaine invalide ou verrouillée, exécution inconnue, illisible ou non réconciliée, élément inconnu), ou plan qui n'a pas pu être affiché. 2 : usage. 3 : au moins un élément a échoué, est introuvable ou est un substitut conservé encore présent, un élément nommé n'est pas en quarantaine pour une autre raison qu'une purge (resté à sa place, restauré), la réconciliation a un problème, ou le journal n'a pas pu être écrit. 4 : abandon.

## Navigateurs (v0.4)

La v0.4 nettoie le cache de cinq navigateurs sous Windows, en version stable : Chrome, Edge, Brave, Opera et Vivaldi. Firefox est prévu en v0.5.2, s'il est prouvé. Mots de passe, cookies, favoris, historique, sessions et données de site ne sont jamais touchés.

### Ce qui est pris

| Navigateur | Emplacement fixe | Dossiers de cache, dans chaque profil |
| --- | --- | --- |
| Chrome | `<Local>\Google\Chrome\User Data` | `Cache`, `Code Cache` |
| Edge | `<Local>\Microsoft\Edge\User Data` | `Cache`, `Code Cache` |
| Brave | `<Local>\BraveSoftware\Brave-Browser\User Data` | `Cache`, `Code Cache` |
| Vivaldi | `<Local>\Vivaldi\User Data` | `Cache`, `Code Cache` |
| Opera | `<Local>\Opera Software\Opera Stable` | `Cache` |
| Opera | `<Roaming>\Opera Software\Opera Stable` | `Code Cache` |

- La liste est fermée. Le Cache Storage des sites n'est pas un cache : il garde ce dont une application web se sert hors ligne. Les caches de la carte graphique, communs à tous les profils, sont laissés.
- Tout le cache est pris, sans condition d'âge (ADR 0010). Le texte de la règle dit que les sites seront plus lents à la première visite.
- Risque faible, carte cochée d'avance. `zaki clean` sans nom de règle prend aussi les navigateurs.
- Emplacements constatés avec les vrais navigateurs, le 24 décembre 2026 (plan v0.4, tâche 3).
- La liste des profils, `Local State`, est dans l'emplacement fixe ; pour Opera, dans celui de `<Roaming>`.

### Trouver les profils

- Zaki lit la liste du navigateur, dont il ne prend que des noms de dossiers (ADR 0009). Navigateur ouvert : rien n'est lu.
- Un profil rangé ailleurs, atteint par un lien, ou absent des listes est signalé, jamais touché.
- Les profils internes « Invité » (`Guest Profile`) et « Système » (`System Profile`) sont laissés sans le dire : le navigateur les crée lui-même et ne les met pas dans sa liste.
- Un cache déplacé par une option de lancement, un réglage ou une stratégie d'entreprise n'est pas cherché ; l'aide le dit. Le dossier par défaut contient alors au pire un ancien cache.

### Navigateur ouvert

- Reconnu au nom de son processus. Zaki n'ouvre et ne ferme aucun processus.
- À l'analyse : sa règle est écartée, avec sa raison ; le code de sortie ne change pas, comme pour un cache absent. L'interface montre la carte « Indisponible », sans taille ni part du total : « Chrome est ouvert, peut-être sans fenêtre visible. Quittez-le, en confirmant s'il vous le demande, puis cliquez sur « Analyser à nouveau ». » Brave et Vivaldi peuvent demander cette confirmation ; Zaki ne la donne jamais à la place de l'utilisateur.
- Après la confirmation, juste avant son premier fichier : rouvert, son cache reste en place et le rapport le dit.
- Pendant le déplacement : les processus sont relus régulièrement, et dès qu'un fichier est bloqué. Navigateur vu ouvert : plus rien n'est pris chez lui, les autres règles continuent, code 3. La fréquence est fixée par une mesure : tous les 200 fichiers, environ une seconde, et au début de chaque dossier de cache.
- L'index du cache part en premier ; s'il est bloqué, rien d'autre n'est pris dans ce dossier, code 3.
- Un dossier de cache qui a des fichiers sans leur index, absent ou illisible, est laissé et signalé dès l'analyse : son format est inconnu, ou il a déjà été pris en partie.

### Remise en place

- Le dossier de cache entier ou rien : navigateur fermé, index pas recréé, aucun élément déjà purgé. L'index est remis en dernier. Sinon, rien n'est déplacé dans ce dossier, la raison est donnée, code 3 ; les autres règles de l'exécution sont remises normalement.
- Tout le dossier est contrôlé avant son premier fichier : chacun présent en quarantaine, et chaque place d'origine libre. Un seul fichier refait par le navigateur suffit à refuser.
- Un fichier déjà revenu, ou resté à sa place, doit y être encore, inchangé.
- Si une mise de côté plus récente a pris des fichiers du même dossier, ou ne se lit pas (journal illisible, ou vide à côté de fichiers), l'ancienne n'est pas remise : son index pourrait citer des fichiers emportés depuis. Prise pour de bon, l'ancienne ne peut plus revenir et peut être supprimée ; dans le doute, l'écran dit de tout garder.
- Un fichier modifié pendant qu'il était de côté revient et est signalé, comme pour les autres règles.
- Une mise de côté interrompue a noté ce qu'elle a laissé : si l'un de ces fichiers a disparu ou changé, elle n'est pas remise. Ce qui reste possible est dans l'ADR 0010.
- Le dossier et le profil doivent être à leur emplacement fixe, sans lien. La liste des profils n'est pas relue : elle peut avoir changé, et la remise ne fait que rendre des fichiers pris là.
- Un fichier qui ne revient pas, ou le navigateur ouvert en route : ce dossier s'arrête et son index reste de côté. La même commande, relancée, termine ce qui reste si les conditions sont de nouveau réunies.
- Nommer seulement une partie d'un dossier de cache à `zaki restore` est refusé, code 1 : rien n'est touché.
- Après une suppression partielle (`zaki purge` avec des numéros, ou une suppression interrompue ou en échec), la ligne de « Mis de côté » garde le nombre de fichiers et la place qui restent. « Supprimer définitivement… », ou `zaki purge <exécution>`, prend tout le reste.
- La remise en place de ce cache est alors refusée : « Une partie du cache de Chrome a déjà été supprimée. Le reste ne peut plus être remis en place ; vous pouvez le supprimer. » Si la ligne n'a rien d'autre à remettre, cette phrase remplace le bouton « Remettre en place ».
- `zaki purge` le dit avant la question, et la boîte de l'interface aussi (v0.4.1), dès qu'une partie d'un cache qui pouvait revenir restera de côté : non choisie, ou choisie mais illisible ou remplacée, donc écartée. Rien n'est dit si un fichier choisi avait déjà disparu, ou si un dossier ou un lien a pris sa place.
  - Limite : l'avertissement s'affiche quand même si le cache ne pouvait déjà plus revenir pour une autre raison (cache déjà refait par le navigateur, fichier disparu hors de la sélection, exécution plus récente, dossier d'origine absent ou devenu un lien). La phrase est alors superflue, pas fausse ; le savoir demanderait de relire tout le dossier et les autres journaux.
  - Pour cela, une purge avec une sélection, ou dont un fichier est écarté, consulte l'emplacement du dossier de cache d'origine : l'existence et le type des dossiers de son chemin. Elle ne lit pas son contenu et n'y écrit rien. À part, la réconciliation qui précède toute commande peut consulter la place d'origine d'un fichier dont le sort était resté incertain.
- La purge reste possible navigateur ouvert : elle ne touche que la quarantaine.

### Ce que dit l'interface

- Une carte par navigateur, tous profils réunis, avec leur nombre s'il y en a plusieurs. Le nom des profils n'est jamais montré.
- Phrase : « Copies de pages et d'images gardées pour aller plus vite. Vos mots de passe, favoris, historique et sites connectés ne changent pas. Les sites seront un peu plus lents à la première visite. »
- L'écran de confirmation dit que la remise en place ne marche en général qu'avant de rouvrir le navigateur, et que des copies de pages visitées restent sur le disque jusqu'à la suppression définitive.
- Pendant le déplacement, l'écran demande de ne pas ouvrir les navigateurs.
- Le rapport nomme le navigateur ouvert entre-temps, ou qui a déjà refait son cache.
- « Mis de côté » : la phrase ne propose de supprimer que si toute la ligne est perdue ; sinon, elle compte ce qui ne peut plus revenir.

### Hors périmètre

- **Firefox** : v0.5.2, livré seulement si les preuves réussissent ; deux envois de preuves au plus, puis il est reporté et les acquis restent notés (plan v0.4.1). Son redémarrage n'est pas encore prouvé, et un cache sans index y est normal : les conditions sur l'index, écrites ici pour la famille Chrome, ne lui conviennent pas. Pas de `rusqlite` : seul `profiles.ini` sera lu, et un profil qui n'y est pas sera signalé et laissé.
- **Safari** : livré avec macOS, en v1.2. Il faudra d'abord savoir, sur un vrai Mac, s'il demande l'accès complet au disque.
- **Internet Explorer** : écarté. Son cache, `INetCache`, est partagé par tous les programmes qui utilisent WinINet, et Outlook peut y garder des pièces jointes ouvertes. `INetCache` est un sous-arbre protégé, à son emplacement habituel seulement (`<Local>\Microsoft\Windows\INetCache`) : s'il a été déplacé, son nouvel emplacement n'est pas protégé.
- Versions Beta, Dev et Canary ; Firefox du Microsoft Store, qui range ses profils ailleurs.

### Preuve

- Essai de bout en bout avec les cinq vrais navigateurs, sur le runner Windows jetable de la CI et des profils créés pour lui : emplacements, listes de profils, navigateur ouvert, arrêt au milieu, remise en place acceptée puis refusée. Un cookie, un favori et l'historique créés avant sont toujours là après, et rien n'a changé hors des dossiers de cache.
- Un navigateur dont l'essai échoue ou n'est pas possible n'est pas livré en v0.4.
- 50 000 fichiers fabriqués : **environ 5 minutes par commande, sur secteur et PC au repos**. Critère accepté comme tenu le 25 décembre 2026, avant d'écrire les règles : mise de côté 4 min 0 s, remise en place 3 min 54 s, suppression 2 min 2 s. Limites : la marge est mince (environ 5 min 5 s et 4 min 55 s par calcul, quand le PC est plus lent), et **la batterie n'est pas couverte** : 11 à 16 minutes mesurées avant les deux leviers, rien depuis (plan v0.4, arrêt 1).

## Paquets et modèles (v0.5.1)

Trois sortes de caches que les outils retéléchargent, sous Windows : modèles d'IA, paquets NuGet, cache d'uv. Étape A livrée d'abord ; les deux autres suivent le plan v0.5.1.

### Ce qui est pris

| Règle | Emplacement fixe | Seulement | Déplacé par |
| --- | --- | --- | --- |
| `huggingface.models` | `<Profil>\.cache\huggingface\hub` | `models--<nom>\blobs\<empreinte>` et `blobs\<xx>\<empreinte>` | `HF_HUB_CACHE`, `HUGGINGFACE_HUB_CACHE`, `HF_HOME`, `XDG_CACHE_HOME`, `USERPROFILE` |
| `whisper.models` | `<Profil>\.cache\whisper` | modèles officiels, par leur nom (`tiny.pt` à `large-v3-turbo.pt`) | `XDG_CACHE_HOME`, `USERPROFILE` |
| NuGet (étape B) | `<Profil>\.nuget\packages` | paquets venus de `api.nuget.org` | `NUGET_PACKAGES` |
| uv (étape C) | `<Local>\uv\cache` et `<Profil>\scoop\persist\uv\cache` | `wheels-v7`, puis `archive-v0` | `UV_CACHE_DIR` |

- L'emplacement est dans le code. Le filtre « Seulement » porte sur la forme du chemin à l'intérieur et ne peut que retirer des fichiers : le nom d'un modèle n'est ni choisi, ni conservé. Un fichier laissé par le filtre n'est pas signalé.
- Un autre emplacement écarte la règle, comme pour npm. Une variable n'ajoute jamais de dossier.

### Modèles

- Whisper : un `.pt` de l'utilisateur ne se retélécharge pas ; seuls les douze noms publiés par Whisper sont pris.
- Risque moyen : décochés par défaut, à nommer dans `zaki clean`. Plusieurs Go à retélécharger, et un modèle peut avoir été retiré du site.
- Chaque fichier est indépendant : 7 jours d'âge, mise de côté et remise fichier par fichier, comme npm.
- Hugging Face, sans liens symboliques : ses fichiers sont dans `snapshots`, qui n'est pas pris. Le gain est alors nul.
- Python ouvert : avertissement, sans refus.

### Paquets (étapes B et C)

- Un paquet est un tout et ses repères partent en premier (ADR 0013) : NuGet et uv croient installé un paquet dont le repère est là.
- Outil ouvert : règle écartée, comme un navigateur.

### Hors périmètre

- **Puppeteer** : il refuse de se réinstaller si son dossier existe sans le programme, et Zaki laisse les dossiers.
- Ollama (modèles installés par l'utilisateur), Docker (données), historique de Hyperframes (projets).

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

Les dépendances pointent vers `domain` : les crates `infra-*` implémentent les ports déclarés par `application`. Les règles sont du code sensible : TOML à schéma strict et versionné (identifiant, OS, conditions, risque, explication en français et en anglais, action autorisée). Les variables de chemins viennent d’une liste fermée résolue par les adaptateurs, et aucune commande arbitraire n’est possible.

## Interface (v0.3)

```text
+--------------+-------------------------------------------------+
| Zaki Cleaner | Vous pouvez mettre de côté                      |
|              | 1,7 Go                            [ Continuer ] |
| > Nettoyage  | ===================== barre de répartition ==== |
|   Mis de côté| +---------------------------------------------+ |
|   640 Mo     | | Fichiers temporaires            1,4 Go  [x] | |
|              | | Vieux de plus de 7 jours.                   | |
|              | +---------------------------------------------+ |
|              | | Paquets gardés par npm          310 Mo  [x] | |
|              | +---------------------------------------------+ |
|              | La place sera libérée à la suppression.         |
|              | Voir les 1 394 fichiers   Analyser à nouveau    |
+--------------+-------------------------------------------------+
```

L'interface s'adresse d'abord à une personne non technicienne. La navigation, à gauche, n'a que deux entrées : « Nettoyage » et « Mis de côté », avec sa place occupée. Dessous, le choix de la langue (v0.5), qui n'est pas une entrée. Aucun score de santé, aucune alarme, aucun chiffre que le moteur ou le système n'a pas donné. Le style est fixé par `docs/design-system.md`.

Le parcours est toujours accueil, analyser, examiner, confirmer, puis lire le rapport. Thèmes clair et sombre, tout au clavier. La liste complète des fichiers est à un clic, jamais imposée. L'interface couvre les règles existantes ; elle ne contient rien qui empêche macOS ou Linux.

### Accueil

- L'application n'analyse jamais d'elle-même : elle s'ouvre sur l'accueil, et seul « Analyser » lance l'analyse.
- Un anneau montre le disque du dossier personnel : la place libre et la taille, lues au système, et la part occupée en bleu. Illisible, l'anneau reste vide et l'écran dit « Espace libre inconnu ».
- Une phrase dit que l'analyse ne déplace et ne supprime rien. « Analyser » est le seul bouton hors de la navigation, sélectionné à l'ouverture. Le rappel (v0.5) est une phrase, sans bouton ni lien.
- « Arrêter » pendant l'analyse ramène à l'accueil. Aucun plan ne sort d'une analyse arrêtée.
- S'il existe des fichiers mis de côté, la navigation dit leur place sur tous les écrans et mène à leur page, « Mis de côté ». Les lire réconcilie leur journal, comme `zaki quarantine`. S'il n'y en a jamais eu, rien n'est créé.

### Résultats

- En haut, le total coché et « Continuer » restent toujours en vue ; les cartes défilent dessous.
- La barre donne la part de chaque catégorie cochée dans le total, dans l'ordre des cartes.
- Une carte par catégorie : icône, nom, phrase, avertissement, taille, case. Toute la carte coche sa case.
- Une analyse qui se termine pendant que « Mis de côté » est affiché ne prend pas sa place.

### Mettre de côté

- « Continuer » fige le plan et ouvre l'écran de confirmation : nombre de fichiers, taille, règles, et la liste complète à la demande.
- La mise de côté se confirme par un simple bouton, « Mettre de côté » : ni mot à taper, ni boîte, parce qu'elle est réversible ; pour un navigateur, elle ne l'est en général qu'avant de le rouvrir, et l'écran le dit. Quitter l'écran abandonne sans rien toucher.
- Le bouton approuve le plan figé, tenu en mémoire côté Rust (ADR 0001). La page n'envoie qu'un identifiant à usage unique, jamais un chemin ni une liste.
- Une touche maintenue ou répétée depuis l'écran précédent est ignorée.
- L'écran dit que la place n'est libérée qu'à la suppression.
- Pendant le déplacement, l'avancement est celui du moteur (« Préparation… » tant que la liste d'un cache de navigateur s'écrit au journal), et la fenêtre ne se ferme pas : elle dit qu'elle pourra être fermée à la fin. Le rapport s'affiche ensuite, pour qu'un échec soit vu.
- Le rapport dit ce qui est de côté, puis chaque raison pour laquelle un fichier est resté, avec leur nombre et leur liste. Un seul fichier resté, ou un arrêt, et le titre dit « Mise de côté incomplète ».
- Après un déplacement, l'examen ne vaut plus : le nettoyage repart de l'accueil.
- Un programme ouvert qui utilise un cache est annoncé sur sa ligne, sans refuser, comme en ligne de commande. Un navigateur ouvert (v0.4) est écarté.

### Supprimer définitivement

La purge se confirme par la boîte décrite dans l'ADR 0007. Elle porte sur les éléments en quarantaine d'une même exécution, comme `zaki purge`, et nomme toujours chaque fichier MODIFIÉ.

- « Annuler » est sélectionné à l'ouverture : Entrée abandonne. Échap et la fermeture abandonnent toujours.
- Entrée ou Espace n'activent « Supprimer définitivement » que si l'utilisateur y a lui-même déplacé la sélection.
- Une touche maintenue ou répétée depuis l'écran précédent est ignorée.
- « Supprimer définitivement… », sur chaque ligne de « Mis de côté », ouvre la boîte. Une analyse en cours est alors arrêtée : elle aurait besoin de la quarantaine. Une analyse terminée reste valable si la boîte est abandonnée.
- La boîte dit aussi ce qui ne sera pas supprimé (introuvable, illisible, remplacé) et ce qui ne libérera rien (autre lien physique).
- La liste complète s'ouvre dans la boîte, qui reste ouverte.
- Le rapport donne le nombre de fichiers supprimés et la place libérée, environ, puis chaque raison pour laquelle un fichier est resté. Un seul resté, et le titre dit « Suppression incomplète ».

### Déjà mis de côté

La page « Mis de côté », à un clic de tout écran, a une ligne par mise de côté, la plus récente d'abord : date, nombre de fichiers, place, « Remettre en place », « Supprimer définitivement… » et « Voir les fichiers ».

- Une remise en place ne demande pas de confirmation : elle ne peut rien écraser. Un fichier dont la place est prise reste de côté, et le rapport le dit.
- Un fichier modifié depuis sa mise de côté est remis en place tel quel, et signalé.
- Un problème qui touche ces fichiers est annoncé sur l'accueil, les résultats et les rapports, et détaillé ici, jusqu'à la fermeture de la fenêtre.
- En bas, deux liens (v0.5) : « Voir l'historique » et « Signaler un problème… ».

### Quand quelque chose manque

- La fenêtre ne peut pas s'ouvrir, par exemple sans WebView2 : un message du système dit pourquoi et que faire, jamais un double-clic sans effet.
- La quarantaine est utilisée ailleurs, ou une action est refusée : une phrase, puis « Actualiser » ou « Recommencer ».
- Une mise de côté au journal illisible n'est pas touchée : sa ligne donne son dossier.

### Tests de l'interface

- Le plan affiché est celui du moteur : mêmes fichiers, mêmes totaux.
- Un identifiant de plan inconnu, déjà utilisé ou abandonné est refusé.
- Clavier de la boîte : les cas énumérés dans l'ADR 0007.
- Mise de côté : une touche maintenue depuis « Continuer » n'approuve rien ; quitter l'écran ne touche à rien.

## Langues, rappel, historique et rapport de problème (v0.5)

### Français et anglais

- Fenêtre : le choix de l'utilisateur, sinon la langue de Windows. Français si elle est française, anglais pour toutes les autres. Le choix est gardé par la page, dans les données de WebView2 ; en changer ramène à l'accueil et abandonne tout plan affiché.
- Ligne de commande : `--lang fr` ou `--lang en`, sinon la langue du système. Rien n'est retenu.
- La langue ne change que les textes : jamais les fichiers trouvés, le plan, les codes de sortie, le journal, ni les noms de commandes, de règles et de champs JSON.
- Seul le mot de la langue affichée approuve. Celui de l'autre langue abandonne, avec la raison.
- Chaque phrase est écrite une fois, avec ses deux versions : en oublier une ne compile pas. Un test refuse toute phrase écrite ailleurs, un autre compare les deux versions de chacune.
- Un message du système est montré tel quel, dans sa langue, et annoncé comme tel.

### Rappel

- Une phrase, sur l'accueil et à la fin de `zaki quarantine`, dit la place de ce qui est de côté depuis 7 jours ou plus, et où le supprimer : « Mis de côté » dans la fenêtre, `zaki purge` en ligne de commande. Une durée inconnue ne compte pas.
- Zaki ne supprime rien de lui-même, quelle que soit la durée. Le rappel ne coche, n'ouvre et ne désigne rien. Ni notification, ni programme en tâche de fond.

### Historique

- Un écran en lecture, ouvert depuis « Mis de côté » : par mise de côté, même vidée, sa date, puis chaque suppression et chaque remise en place avec sa date, son nombre de fichiers et, pour une suppression, l'espace libéré ; enfin ce qui est encore de côté, à vérifier, resté à sa place ou introuvable. Aucune action n'y est possible. En ligne de commande, `zaki quarantine` donne déjà l'état de chaque fichier, sans ces dates.
- Dates et espace libéré sont notés dans `history`, à côté du journal, qui ne change pas (ADR 0011). Deux lignes par opération, en ajout seul. Rien de ce qui remet, supprime ou réconcilie ne lit ce fichier ; s'il ne s'écrit pas, le rapport le dit, avec le même résultat et le même code de sortie.
- Ce que `history` ne dit pas, ou que le journal ne confirme pas, est « inconnu », jamais estimé : opération d'une version plus ancienne, ligne abîmée, suppression sans fin notée.
- L'espace est celui de « Taille et place sur le disque ». Il s'écrit « Espace libéré noté : environ X », puis le nombre de fichiers non mesurés ; si rien n'est connu, « inconnu ». Jamais « au moins » : la place gagnée peut être moindre.
- Zaki n'efface pas l'historique.

### Rapport de problème

- Ouvert par « Signaler un problème… » : sur un refus, sur un rapport incomplet, et toujours en bas de l'accueil, de « Mis de côté » et de l'historique.
- Dans la fenêtre seulement : versions, règles, nombres, tailles, causes et numéros d'erreur, depuis l'ouverture de la fenêtre. Il ne lance aucune lecture.
- Jamais de chemin, de nom, de date, de message du système ni de texte tapé. Rien n'est masqué : le type d'une ligne n'a pas de place pour un texte libre.
- Montré en entier, puis copié sur un clic, à l'identique. Zaki ne l'envoie jamais.
- Il montre quels programmes Zaki a trouvés, et l'écran le dit. Il est « sans nom ni chemin », pas « anonyme ».
- Preuve : le même scénario, joué avec d'autres noms de compte, de profils et de fichiers, donne exactement le même rapport ; hors des mots prévus, il ne contient que des chiffres et de la ponctuation.

## Étapes, tests et open source

Aucune suppression n’est livrée avant que le scan et la simulation soient fiables.

| Version | Contenu | Critère de sortie |
| --- | --- | --- |
| **v0.1** | Domaine, règles, CLI en lecture seule, temporaires sur les trois OS | Scan sans effet de bord ; sur des arborescences témoins, aucun fichier interdit n’est signalé |
| **v0.2** | Exécution, quarantaine et restauration sur un même volume, historique | Rien n’est touché hors du plan approuvé ; aucun contenu n’est perdu |
| **v0.2.1** | Purge de la quarantaine | Rien n’est détruit hors de la quarantaine, ni sans avoir été affiché et confirmé |
| **v0.2.2** | Caches de développement sous Windows : npm, NuGet, VS Code, pip | Aucun fichier hors des quatre dossiers fixes n’est touché ; 11 000 fichiers restent lisibles et traitables |
| **v0.3** | Interface Tauri, avec les règles actuelles | L’écran reflète exactement le plan du moteur |
| **v0.4** | Cache de cinq navigateurs, sous Windows : Chrome, Edge, Brave, Opera, Vivaldi | Mots de passe, cookies, favoris, historique et sessions jamais touchés, prouvé avec chaque vrai navigateur livré |
| **v0.4.1** | Corrections de la v0.4 : avertissement de la purge, réponses à la question | Les cinq navigateurs repassent leur essai |
| **v0.4.2** | Préversion pour quelques testeurs connus, sous Windows 11 : ZIP non signé, transmis à la main | Les deux programmes démarrent sur un Windows neuf ; aucun retour demandé n'expose de chemin personnel |
| **v0.4.3** | Seulement au besoin : corrections de la préversion, depuis le tag `v0.4.2` | Rien de la v0.5 ; mêmes essais que la v0.4.2 |
| **v0.5** | Anglais et français ; rappel de l'espace mis de côté ; historique ; rapport de problème | Aucun texte non traduit ; rien n'est supprimé automatiquement ; le rapport est montré en entier avant d'être copié, ne contient ni chemin ni nom, et Zaki ne l'envoie pas |
| **v0.5.1** | Modèles d'IA, paquets NuGet et cache d'uv, sous Windows | Une mise de côté interrompue ne casse ni une compilation ni une installation ; rien hors des dossiers fixes |
| **v0.5.2** | Cache de Firefox, sous Windows, s'il est prouvé | Même critère que la v0.4 ; redémarrage et profils prouvés d'abord |
| **v0.6** | Corbeille ; exclusions choisies par l'utilisateur | Conception et ADR propres, acceptés avant le code ; une exclusion ne peut que retirer des fichiers, jamais en ajouter |
| **v0.7** | Mise de côté entre volumes ; diagnostic en lecture seule des gros fichiers et des programmes au démarrage | Aucun original n’est retiré avant que sa copie soit vérifiée ; le diagnostic ne modifie rien |
| **v0.8** | Autres caches d'applications et de développeur | Chaque dossier prouvé avec la vraie application ; aucun autre dossier touché |
| **v0.9** | Nettoyage de Windows, hors registre | Droits d'administrateur : conception et ADR propres, acceptés avant le code |
| **v1.0** | Publication signée, sous Windows 10 et 11 : installateur, avertissement de nouvelle version | Distribution reproductible et signée ; l'avertissement ne télécharge et n'installe rien |
| **v1.1** | Publication sous Linux | Mêmes garanties que sous Windows |
| **v1.2** | Publication sous macOS, cache de Safari | Mêmes garanties que sous Windows |

Feuille de route revue le 27 décembre 2026, le 1er et le 2 janvier 2027. Après la v1.0, sans numéro : analyse planifiée, qui n'approuve ni ne nettoie rien (ADR 0001), et recherche de doublons. Seule la désactivation réversible des programmes au démarrage, prévue avant en v1.4, n'a pas encore de place.

**Préversion (v0.4.2)** : ce n'est pas une publication. Le ZIP est construit par la CI et transmis par l'auteur à des personnes qu'il connaît, avec son empreinte par un autre moyen. Ni page Release, ni annonce, ni signature. Les programmes ne dépendent d'aucune bibliothèque Visual C++ à installer. Un testeur recopie ses constats à la main : les sorties, les écrans de détail et le journal contiennent des chemins personnels. Les retours ne bloquent pas la v0.5 ; une correction part du tag `v0.4.2`, puis est reportée sur `main`.

La CI reste obligatoire sur les trois OS dans toutes les versions.

**Tests** : unitaires sur le domaine, tests par propriétés sur les chemins protégés, intégration sur des arborescences temporaires, CI sur les trois OS dès la première tâche. Aucune variable d’environnement ni option ne permet d’élargir la liste blanche, même pour les tests : ceux-ci injectent un `Environment` de test.

**Open source (proposition)** : licence Apache-2.0 et règles rédigées indépendamment, avec leur source notée, sans copier le code ni les définitions de BleachBit, sous GPL. Chaque nouvelle règle passe par une revue et un test.

**Laissé à l’implémentation** : format exact du journal (ses exigences sont fixées plus haut).

## Annexe : dépendances de compilation

- `zaki-domain` : std seule.
- `zaki-application` → `zaki-domain`.
- `zaki-infra` → `zaki-application`, `zaki-domain` (implémente les ports).
- `zaki-cli` (puis l'application Tauri) → assemble le tout.

En v0.1, une seule crate `zaki-infra` avec des modules par OS remplace les trois crates `infra-*`.
