# Les profils viennent de la liste du navigateur, leur emplacement du code

Un navigateur a un cache par profil : une règle de navigateur a donc plusieurs racines. Zaki lit la liste officielle du navigateur pour savoir quels profils existent, mais n'y prend que des noms de dossiers. Le début et la fin du chemin restent écrits dans le code.

**Portée (arrêt 1, 24 décembre 2026) :** la v0.4 ne lit que `Local State`. Tout ce qui concerne Firefox, `profiles.ini`, sa base SQLite et `rusqlite` compris, attend la v0.5.1 ; c'est gardé ici comme point de départ. **Décidé le 27 décembre 2026 :** `profiles.ini` seul, sans la base SQLite ni `rusqlite`. Un profil qui n'est que dans la base est signalé et laissé. Tout ce qui suit sur la base et `rusqlite` est donc écarté, et gardé pour mémoire.

- Famille Chrome : les clés de `profile.info_cache`, dans `Local State`. Opera garde ce fichier et `Code Cache` sous `<Roaming>`, mais `Cache` sous `<Local>` : le nom lu dans l'un vaut pour les deux emplacements fixes. Firefox : `profiles.ini`, puis la base SQLite de son nouveau sélecteur de profils, dans `Profile Groups`.
- Un profil n'est accepté que s'il est un dossier direct de l'emplacement fixe du navigateur : ni chemin absolu, ni `..`, ni séparateur dans le nom, ni lien, ni jonction.
- Un profil rangé ailleurs, ou un dossier Firefox qui a un cache sans être dans les listes, est signalé et jamais touché.
- Ces listes sont des entrées non fiables : n'importe quel programme de l'utilisateur peut les modifier. Elles peuvent seulement faire choisir un dossier parmi ceux que le code accepte déjà.
- À l'analyse, rien n'est lu tant que le navigateur est ouvert. À la remise en place, la présence des fichiers du dossier de cache est contrôlée avant de lire les processus ; rien n'est déplacé. Le nom du profil et celui du compte ne sont ni affichés, ni conservés, ni écrits au journal.
- À la purge, avec une sélection ou si un fichier est écarté, l'emplacement du dossier de cache d'origine est consulté (existence et type des dossiers de son chemin) pour savoir si une partie du cache restera seule de côté. Son contenu n'est pas lu, rien n'y est écrit, et la liste des profils n'est pas relue. À part, la réconciliation peut consulter la place d'origine d'un fichier dont le sort était resté incertain.
- La base SQLite est lue par Zaki en lecture seule, puis ouverte en mémoire par `rusqlite` : SQLite n'accède jamais au dossier de Firefox, et n'y crée aucun fichier. `rusqlite` n'est pris que par `zaki-infra`.

Ouvre une exception dans l'invariant 4 de `design.md` : la liste blanche d'un navigateur n'est plus entièrement écrite dans le code. Une liste falsifiée peut au pire désigner un autre dossier direct de l'emplacement fixe, où seuls `Cache`, `Code Cache` ou `cache2` seraient pris. L'égalité exacte, la liste noire et le double contrôle ne changent pas.

## La base de Firefox

- Fichier : `%APPDATA%\Mozilla\Firefox\Profile Groups\<StoreID>.sqlite`. `StoreID` vient de `profiles.ini` : il est contrôlé comme un nom de profil, sans séparateur ni `..`.
- Lu : la colonne `path` de la table `Profiles`, par `SELECT path FROM Profiles`, après avoir vérifié dans `sqlite_schema` que `Profiles` est une vraie table. Une vue, dans une base falsifiée, pourrait faire tourner une requête sans fin.
- La copie en mémoire contient tout le fichier, donc aussi les noms et les avatars, jamais demandés ; elle est abandonnée après la requête.
- Firefox met sa base en mode WAL, que SQLite refuse en mémoire. Les octets 18 et 19 de l'en-tête sont mis à 1, dans la copie seulement, comme le dit la documentation de `sqlite3_deserialize`.
- La lecture a une taille maximale, fixée dans le plan.

| Cas | Effet |
| --- | --- |
| Firefox ouvert | Rien n'est lu |
| Base absente | Rien à signaler, sauf un dossier qui a un cache sans être dans les listes |
| Illisible, verrouillée par un autre programme, ou trop grande | Écartée et signalée, sans attente ni nouvel essai |
| Verrou de SQLite, qui peut ne pas empêcher la lecture | Taille et date comparées avant et après ; un écart écarte la base |
| Fichier `-wal` non vide | Base incomplète : écartée et signalée |
| Base abîmée, format inconnu, table ou colonne absente | La requête échoue : écartée et signalée |
| Schéma plus récent que la version 8, celle lue en décembre 2026 | Accepté si la requête réussit : Firefox impose des changements compatibles, et chaque chemin est contrôlé |

Une base écartée ne touche que les profils qu'elle seule désigne ; ceux de `profiles.ini` continuent.

## Inventaire de `rusqlite`

Relevé le 24 décembre 2026 dans un projet jetable, hors du dépôt : `rusqlite` 0.44.0, sans ses options par défaut, avec `bundled` et `serialize`. SQLite inclus : 3.55.0.

| Point | Constat |
| --- | --- |
| Paquets | 11 au total. 5 nouveaux dans `Cargo.lock` : `rusqlite`, `libsqlite3-sys`, `fallible-iterator`, `fallible-streaming-iterator`, `vcpkg`. Les 6 autres y sont déjà dans la même version : `bitflags`, `cc`, `find-msvc-tools`, `pkg-config`, `shlex`, `smallvec`. Les 11 sont nouveaux pour `zaki-cli`, qui n'en prend aucun aujourd'hui |
| Licences | `rusqlite` et `libsqlite3-sys` : MIT. Les 9 autres : MIT ou Apache-2.0, au choix. Compatibles avec Apache-2.0 |
| Failles connues | Aucune dans la base OSV pour ces 11 versions. Page officielle de SQLite : aucune faille corrigée après la 3.55.0, la version incluse ; les dix dernières le sont depuis la 3.54.0 |
| Rust | 1.89 au moins ; le projet demande 1.92 |
| Compilation, machine de l'utilisateur (12 fils), depuis zéro | Projet jetable seul : 8,5 et 7,8 s en développement (deux passages), 27,4 s en version finale (un passage). Rien à refaire ensuite tant que la dépendance ne change pas |

**Reste à vérifier avant l'ajout :**

- la durée ajoutée au projet entier, et sur les trois OS de la CI, où un compilateur C est nécessaire ;
- la taille ajoutée aux deux programmes ;
- les failles de nouveau, le jour de l'ajout, puis à chaque version : OSV ne suit pas forcément le SQLite inclus, d'où la lecture de la page de SQLite ;
- par un essai, que la lecture en mémoire marche sur une vraie base de Firefox et ne change rien sur le disque ;
- que `profiles.ini` ne désigne bien que le profil principal d'un groupe. Sinon, SQLite est inutile et n'est pas ajouté.

## Considered Options

- Reconnaître les profils au nom de leurs dossiers (`Default`, `Profile 1`…), sans lire aucun fichier du profil : écarté au profit de la liste officielle, plus fidèle, malgré la lecture de fichiers personnels.
- Suivre aussi les chemins absolus de `profiles.ini` : écarté, un fichier modifiable déciderait où Zaki déplace des fichiers. Le cache d'un tel profil est en plus dans le profil lui-même.
- `profiles.ini` seul, sans SQLite : écarté d'abord, **retenu le 27 décembre 2026** : on nettoie moins, sans rien risquer de plus. Il ne désigne que le profil principal d'un groupe du nouveau sélecteur (lu dans le code de Firefox, pas encore confirmé par un essai).
- Le SQLite de Windows (`winsqlite3.dll`) : écarté, il demanderait du code `unsafe` de plus, et sa version change avec Windows.

## Conséquences

- `rusqlite` amène SQLite, écrit en C : un compilateur C pour construire Zaki, et ses failles à suivre. L'inventaire est refait et montré à l'utilisateur avant l'ajout.
- Liste `Local State` ou `profiles.ini` absente ou illisible : ce navigateur est écarté, avec la raison.
- Un essai vérifie qu'une analyse ne crée ni ne modifie aucun fichier chez Firefox.
