# Zaki Cleaner

Outil de nettoyage qui montre tout ce qu'il ferait avant de le faire. Les termes sont en français, comme la documentation ; l'identifiant anglais utilisé dans le code est donné après « En code ».

## Langage

### Règles et scan

**Règle** :
Description versionnée d'un nettoyage possible : plateformes, racine, conditions, niveau de risque, action proposée et explication.
_En code_ : `Rule`
_À éviter_ : règle de nettoyage, définition, nettoyeur

**Plateforme** :
Système d'exploitation visé par une règle : Windows, macOS ou Linux.
_En code_ : `Platform`
_À éviter_ : OS cible, système

**Racine** :
Dossier où une règle cherche ses candidats, désigné par une variable d'une liste fermée (dossier temporaire de l'utilisateur, par exemple), jamais par un chemin libre. Une règle de navigateur a une racine par profil et par dossier de cache.
_En code_ : `RootVar`
_À éviter_ : dossier cible, chemin de la règle

**Cache de navigateur** :
Copies de pages, d'images et de scripts compilés que le navigateur refait seul ; pris en entier, sans condition d'âge. Ne comprend jamais les données de site, qu'une application web peut garder pour marcher hors ligne.
_À éviter_ : données de navigation, fichiers internet temporaires

**Index de cache** :
Fichier par lequel un navigateur retrouve le contenu d'un dossier de cache ; mis de côté en premier et remis en dernier, car sans lui le navigateur refait un cache vide, et avec lui seul il cite des fichiers absents.
_En code_ : `is_cache_index`
_À éviter_ : table, fichier principal

**Profil** :
Espace d'un utilisateur dans un navigateur, avec son propre cache ; connu par la liste du navigateur, et accepté seulement à son emplacement fixe.
_À éviter_ : compte, session, utilisateur

**Navigateur ouvert** :
Navigateur dont au moins un processus tourne, même sans fenêtre visible, ou dont on ne peut pas savoir s'il tourne ; sa règle est écartée.
_À éviter_ : navigateur actif, navigateur en cours d'utilisation

**Scan** :
Parcours en lecture seule des racines, qui évalue chaque candidat sans rien modifier. Sous Windows, un fichier que les dates de son dossier disent trop récent, ou que sa règle ne prend pas, est compté, mais écarté sans être lu.
_À éviter_ : analyse, nettoyage

**Candidat** :
Fichier rencontré pendant le scan, avant que la règle ne le retienne ou l'écarte.
_En code_ : `Candidate`
_À éviter_ : fichier trouvé, entrée

**Âge** :
Temps écoulé depuis la plus récente des dates de modification et de création d'un candidat.
_À éviter_ : ancienneté, date de modification seule

### Constats

**Constat** :
Candidat retenu par une règle, avec son identité, la règle et sa version, le risque, l'explication et l'action proposée.
_En code_ : `Finding`
_À éviter_ : résultat, correspondance, élément

**Identité de la cible** :
Ce qui distingue un fichier précis au moment du scan : volume, identifiant de fichier, taille et date de modification ; revérifiée avant toute action.
_En code_ : `TargetIdentity`
_À éviter_ : empreinte, signature

**Niveau de risque** :
Gravité d'une erreur de la règle pour l'utilisateur : faible, moyen ou élevé.
_En code_ : `RiskLevel`
_À éviter_ : danger, criticité

**Action proposée** :
Ce que la règle ferait d'un constat : la quarantaine, caches compris. La suppression existe dans le format des règles, mais tout plan qui en contient une est refusé.
_En code_ : `ProposedAction`
_À éviter_ : opération, traitement

**Taille récupérable** :
Estimation de l'espace qu'une action libérerait ; nulle pour un fichier qui a des liens physiques hors des chemins examinés.
_À éviter_ : espace libéré (réservé à l'espace effectivement rendu après purge), gain

**Problème** :
Fait anormal signalé pendant le scan sans l'arrêter : dossier illisible, fichier disparu, date dans le futur, racine refusée.
_En code_ : `ScanIssue` ; `EvaluationIssue` pour un problème relevé en évaluant un candidat
_À éviter_ : erreur (sauf quand le scan s'arrête), avertissement

**Règle écartée** :
Règle non appliquée parce que son cache est absent, illisible, déplacé par une variable d'environnement, ou qu'un lien ou un fichier est à la place d'un de ses dossiers, ou parce que son navigateur est ouvert ou sa liste de profils illisible ; signalée, sans empêcher les autres règles. Celle d'un navigateur peut n'être écartée qu'en partie : un profil ou un dossier laissé, les autres pris.
_En code_ : `SkippedRule`
_À éviter_ : racine refusée (qui empêche tout plan), règle désactivée

**Rapport de scan** :
Ensemble trié des constats et des problèmes d'un scan.
_En code_ : `ScanReport`
_À éviter_ : rapport (seul, réservé au rapport d'exécution), résultat du scan

### Protection

**Liste blanche des racines** :
Racines acceptées pour une plateforme ; une racine résolue doit y figurer exactement.
_À éviter_ : racines autorisées, dossiers permis

**Chemins protégés** :
Liste noire de chemins que Zaki Cleaner ne touche jamais : un chemin protégé exact (le dossier lui-même, pas son contenu) ou un sous-arbre protégé (tout ce qui est dessous).
_En code_ : `ProtectedPaths`
_À éviter_ : exclusions, dossiers interdits

**Racine refusée** :
Racine écartée avant tout parcours, parce qu'introuvable (dossier temporaire seulement ; pour un cache, voir « règle écartée »), absente de la liste blanche ou protégée, ou parce que la liste protégée est invalide.
_À éviter_ : racine invalide, racine bloquée

### Exécution (à partir de la v0.2)

**Quarantaine** :
Mise à l'écart restaurable d'un fichier ; l'espace n'est libéré qu'à la purge.
_À éviter_ : corbeille, suppression douce

**Journal** :
Enregistrement durable d'une exécution, écrit avant et après chaque déplacement, qui dit seul où est chaque fichier ; tout un dossier de cache de navigateur y est noté avant que son premier fichier ne bouge ; lu depuis le disque, il n'est jamais cru sans revérification.
_À éviter_ : log, rapport d'exécution, historique

**Historique** :
Ce que sont devenus les fichiers de chaque exécution, même vidée, avec la date et l'espace libéré de chaque suppression et remise en place quand ils ont été notés, sinon « inconnu ». Il se lit seulement : il ne décide jamais de ce qui peut être remis ou supprimé.
_À éviter_ : journal, log, rapport d'exécution

**Purge prévue** :
Intention de détruire un élément, notée au journal avant sa destruction ; après un arrêt, la réconciliation note « constaté » si l'élément n'est plus là, sinon « non exécutée ».
_À éviter_ : purge en cours, purge commencée

**Réconciliation** :
Remise en accord du journal avec le disque après un arrêt ; elle n'ajoute que des enregistrements, ne déplace ni ne détruit aucun fichier, et ne continue aucun plan.
_À éviter_ : reprise, rejeu, récupération

**Purge** :
Destruction définitive de fichiers en quarantaine, un par un, après affichage et confirmation ; jamais d'un dossier, d'un lien ou d'une jonction.
_À éviter_ : vidage, nettoyage final

**Plan de purge** :
Sélection immuable d'éléments en quarantaine d'une même exécution, montrée à l'utilisateur, un par un ou en résumé avec sa liste complète à la demande, tout élément MODIFIÉ étant toujours nommé ; rien d'autre n'est détruit.
_En code_ : `PurgePlan`
_À éviter_ : liste de purge, plan de suppression

**Plan de purge approuvé** :
Plan de purge confirmé par l'utilisateur, avec le mot de la langue affichée en ligne de commande (« purger » ou `delete`), ou le bouton « Supprimer définitivement » de la boîte de confirmation dans l'interface ; seule entrée acceptée par la destruction, une seule fois.
_En code_ : `ApprovedPurge`
_À éviter_ : plan approuvé (réservé au nettoyage), purge validée

**Plan de nettoyage** :
Sélection immuable de constats, soumise à l'utilisateur.
_À éviter_ : sélection, liste d'actions

**Résumé du plan** :
Nombre de fichiers, taille et place sur le disque par règle, affichés avant la confirmation d'un grand plan ; la liste complète, tirée du même plan, reste consultable.
_À éviter_ : aperçu, estimation

**Plan approuvé** :
Plan de nettoyage confirmé par l'utilisateur, avec le mot de la langue affichée en ligne de commande (« oui » ou `yes`), ou le bouton « Mettre de côté » dans l'interface ; seule entrée acceptée par l'exécution. Pour une purge, voir « plan de purge approuvé ».
_À éviter_ : plan validé, ordre de nettoyage

**Abandon** :
Toute réponse autre que le mot attendu dans la langue affichée (casse indifférente pour un nettoyage, mot exact pour une purge), ou que la demande de la liste, à la confirmation d'un plan de nettoyage ou d'un plan de purge ; dans l'interface, quitter l'écran de confirmation d'un nettoyage, ou « Annuler », Échap et la fermeture pour une suppression. Rien n'est touché.
_À éviter_ : annulation, refus (réservé à un plan ou une racine refusés)

**Exécution** :
Application d'un plan approuvé, une seule fois, avec son journal et ses éléments en quarantaine.
_À éviter_ : nettoyage, session, lancement

**Élément en quarantaine** :
Fichier déplacé par une exécution, numéroté, avec son chemin d'origine, son identité et sa règle.
_À éviter_ : fichier en quarantaine (ambigu avec le contenu seul), entrée

**Substitut conservé** :
Dossier, lien ou jonction trouvé en quarantaine à la place d'un fichier : il a pris la place d'une cible entre sa vérification et son déplacement, sans pouvoir être remis, ou celle d'un élément en quarantaine ; conservé, ni restauré ni purgé par l'outil, à traiter à la main.
_À éviter_ : élément introuvable, élément perdu, élément modifié

**Action ignorée** :
Action non faite parce que la cible a changé depuis le scan (identité, protection, règle) ou, pour une purge, parce que le fichier a changé depuis l'affichage mais reste en quarantaine ; ce n'est pas un échec.
_À éviter_ : action sautée, action échouée

**Action échouée** :
Action impossible sur une cible inchangée : verrouillage, droits, autre volume, emplacement occupé, système de fichiers incapable de renommer sans écraser, erreur d'entrée-sortie. Pour une purge, aussi : élément disparu de la quarantaine, ou remplacé par un substitut, depuis l'affichage.
_À éviter_ : erreur (seul), action ignorée

**Restauration** :
Retour d'un élément en quarantaine à son chemin d'origine revalidé, sans jamais écraser. Un dossier de cache de navigateur ne revient que s'il est encore entier, son index en dernier.
_À éviter_ : récupération, annulation

**Taille mise en quarantaine** :
Taille des fichiers déplacés en quarantaine par une exécution ; elle n'est pas encore de l'espace libéré.
_À éviter_ : espace libéré, gain

**Taille** :
Longueur du contenu d'un fichier ; elle ne dit pas ce qu'il occupe.
_À éviter_ : place, espace

**Place sur le disque** :
Ce que le système de fichiers alloue à un fichier ; différente de sa taille pour un fichier creux ou compressé.
_À éviter_ : taille (seul), poids

**Espace libéré** :
Place sur le disque, rendue par une purge, des fichiers détruits qui n'avaient aucun autre lien physique ; toujours une estimation.
_À éviter_ : gain, taille récupérable (estimée au scan)

**Taille occupée** :
Place sur le disque des fichiers qui se trouvent en quarantaine au moment où on la lit, par exécution ou au total, sans ceux qui ont un autre lien physique.
_À éviter_ : taille mise en quarantaine (somme des tailles, figée au moment de l'exécution), espace libérable

**Durée en quarantaine** :
Temps écoulé depuis l'approbation d'une exécution, affiché à titre d'information ; inconnue si la date est future ou incohérente, et jamais un critère de sélection. Elle décide seulement si le rappel s'affiche.
_À éviter_ : âge (réservé aux candidats), ancienneté, expiration

**Rappel** :
Phrase qui dit la place occupée par ce qui est de côté depuis 7 jours ou plus. Elle ne désigne, ne coche et ne supprime rien.
_À éviter_ : notification, alerte, expiration, nettoyage automatique

**Rapport de problème** :
Texte que la fenêtre prépare pour signaler un problème : ce qu'elle a vu depuis son ouverture, en mots prévus et en nombres, sans nom ni chemin. L'utilisateur le relit, le copie et l'envoie lui-même. Toujours en entier : « rapport » seul est le rapport d'exécution.
_À éviter_ : rapport (seul), rapport de bug, journal, diagnostic, rapport anonyme

**Rapport d'exécution** :
Actions réussies, ignorées et échouées d'un plan approuvé ou d'un plan de purge approuvé, avec la taille mise en quarantaine ou l'espace libéré.
_À éviter_ : journal, log
