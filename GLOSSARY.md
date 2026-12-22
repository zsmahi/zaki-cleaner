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
Dossier où une règle cherche ses candidats, désigné par une variable d'une liste fermée (dossier temporaire de l'utilisateur, par exemple), jamais par un chemin libre.
_En code_ : `RootVar`
_À éviter_ : dossier cible, chemin de la règle

**Scan** :
Parcours en lecture seule des racines, qui évalue chaque candidat sans rien modifier.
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
Ce que la règle ferait d'un constat : suppression (caches régénérables seulement) ou quarantaine.
_En code_ : `ProposedAction`
_À éviter_ : opération, traitement

**Taille récupérable** :
Estimation de l'espace qu'une action libérerait ; nulle pour un fichier qui a des liens physiques hors des chemins examinés.
_À éviter_ : espace libéré (réservé à l'espace effectivement rendu après purge), gain

**Problème** :
Fait anormal signalé pendant le scan sans l'arrêter : dossier illisible, fichier disparu, date dans le futur, racine refusée.
_En code_ : `ScanIssue` ; `EvaluationIssue` pour un problème relevé en évaluant un candidat
_À éviter_ : erreur (sauf quand le scan s'arrête), avertissement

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
Racine écartée avant tout parcours, parce qu'introuvable, absente de la liste blanche ou protégée, ou parce que la liste protégée est invalide.
_À éviter_ : racine invalide, racine bloquée

### Exécution (à partir de la v0.2)

**Quarantaine** :
Mise à l'écart restaurable d'un fichier ; l'espace n'est libéré qu'à la purge.
_À éviter_ : corbeille, suppression douce

**Journal** :
Enregistrement durable d'une exécution, écrit avant et après chaque déplacement, qui sert aussi d'historique ; lu depuis le disque, il n'est jamais cru sans revérification.
_À éviter_ : log, rapport d'exécution, historique (comme objet distinct)

**Réconciliation** :
Remise en accord du journal avec le disque après un arrêt ; elle n'ajoute que des enregistrements et ne déplace aucun fichier, ni ne continue le plan.
_À éviter_ : reprise, rejeu, récupération

**Purge** :
Suppression définitive de fichiers en quarantaine.
_À éviter_ : vidage, nettoyage final

**Plan de nettoyage** :
Sélection immuable de constats, soumise à l'utilisateur.
_À éviter_ : sélection, liste d'actions

**Plan approuvé** :
Plan de nettoyage validé par l'utilisateur ; seule entrée acceptée par l'exécution.
_À éviter_ : plan validé, ordre de nettoyage

**Abandon** :
Toute réponse autre que « oui » à la confirmation d'un plan ; rien n'est touché.
_À éviter_ : annulation, refus (réservé à un plan ou une racine refusés)

**Exécution** :
Application d'un plan approuvé, une seule fois, avec son journal et ses éléments en quarantaine.
_À éviter_ : nettoyage, session, lancement

**Élément en quarantaine** :
Fichier déplacé par une exécution, numéroté, avec son chemin d'origine, son identité et sa règle.
_À éviter_ : fichier en quarantaine (ambigu avec le contenu seul), entrée

**Substitut conservé** :
Dossier, lien ou jonction qui a pris la place d'une cible entre sa vérification et son déplacement, déplacé en quarantaine sans pouvoir être remis ; conservé, jamais restauré par l'outil, ni purgé sans confirmation explicite.
_À éviter_ : élément introuvable, élément perdu, élément modifié

**Action ignorée** :
Action non faite parce que la cible a changé depuis le scan (identité, protection, règle) ; ce n'est pas un échec.
_À éviter_ : action sautée, action échouée

**Action échouée** :
Action impossible sur une cible inchangée : verrouillage, droits, autre volume, emplacement occupé, système de fichiers incapable de renommer sans écraser, erreur d'entrée-sortie.
_À éviter_ : erreur (seul), action ignorée

**Restauration** :
Retour d'un élément en quarantaine à son chemin d'origine revalidé, sans jamais écraser.
_À éviter_ : récupération, annulation

**Taille mise en quarantaine** :
Taille des fichiers déplacés en quarantaine par une exécution ; elle n'est pas encore de l'espace libéré.
_À éviter_ : espace libéré, gain

**Rapport d'exécution** :
Actions réussies, ignorées et échouées d'un plan approuvé, avec la taille mise en quarantaine et l'espace libéré.
_À éviter_ : journal, log
