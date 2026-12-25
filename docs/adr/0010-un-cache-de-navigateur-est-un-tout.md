# Un cache de navigateur est un tout

Les autres règles prennent des fichiers indépendants, âgés d'au moins 7 jours. Un cache de navigateur est un ensemble lié : sous Windows, le cache des pages de Chrome a un index, des fichiers de blocs et des fichiers séparés. En prendre une partie laisserait un index qui cite des fichiers absents. Il est donc pris en entier, navigateur fermé, et remis en entier ou pas du tout.

- **Sans âge** : tous les fichiers du dossier de cache sont pris, même récents.
- **Navigateur ouvert : écarté, sans option pour forcer.** Vérifié à l'analyse, puis après la confirmation, juste avant son premier fichier. Une liste de processus illisible vaut « ouvert ». Les autres règles continuent.
- **L'index part en premier.** S'il ne peut pas être déplacé, rien d'autre n'est pris dans ce dossier. Sans index, Chrome, Edge, Brave, Opera et Vivaldi redémarrent proprement (essais du 24 décembre 2026, trois passages chacun).
- **Ouvert pendant le déplacement** : plus rien n'est pris chez lui, et ce qui est déjà en quarantaine y reste.
- **Remise en place du dossier entier ou de rien** : navigateur fermé, index pas recréé, aucun élément déjà purgé, aucune mise de côté plus récente du même dossier. L'index est remis en dernier. Sinon, rien n'est déplacé et la raison est donnée.

Le déplacement reste fait un fichier à la fois, chacun montré, vérifié et noté au journal : « en entier » décrit ce qui est choisi, pas une opération sur un dossier. L'ADR 0004 ne change pas.

**Firefox (v0.4.1) :** il n'écrit son index qu'après environ deux minutes d'usage. Un cache sans index y est normal : les règles sur l'index seront à revoir pour lui.

## Considered Options

- 7 jours par fichier, comme les autres règles : écarté, l'index et les blocs sont presque toujours récents et resteraient seuls.
- Avertir sans refuser, comme pour npm : écarté, le nom d'un processus de navigateur est un bon signe que son cache sert, ce que `node.exe` n'est pas pour npm.
- Renommer le dossier d'un seul coup : écarté, il emporterait des fichiers apparus après l'affichage, et mettrait en quarantaine un dossier que la purge ne sait pas détruire.
- Remettre aussitôt en place après un arrêt : écarté, Zaki écrirait dans le cache d'un navigateur ouvert.
- Remettre fichier par fichier, ou écarter le nouveau cache pour remettre l'ancien : écartés, l'un mélange deux caches, l'autre déplace des fichiers jamais montrés.

## Conséquences

- Un navigateur refait son cache dès qu'il est rouvert : la remise en place ne marche en général qu'avant. L'écran de confirmation le dit.
- Entre deux vérifications, un navigateur peut démarrer sans être vu. L'index parti en premier limite l'effet.
- Le journal ne note pas ce qu'une mise de côté interrompue a laissé. Si ces fichiers sont ensuite effacés hors de Zaki, sans que le navigateur soit rouvert, ou si le dossier d'une mise de côté plus récente est supprimé à la main, une remise peut rendre un index qui cite des fichiers absents, sans le signaler. Limite connue : seul un cache est concerné, jamais une donnée personnelle. Acceptée à l'arrêt 3 de la v0.4, sous réserve de l'essai avec chaque vrai navigateur (tâche 15 du plan) ; s'il échoue, elle est rouverte.
- Même effet si le journal d'une mise de côté plus récente a été coupé de l'extérieur après quelques lignes. Vide à côté de fichiers, ou illisible, il fait refuser la remise.
- Un fichier de cache disparu ou changé entre l'analyse et la mise de côté empêche de remettre ce dossier ensuite. Erreur du côté sûr.
- Un fichier bloqué alors que le navigateur est fermé est un échec ordinaire : les autres continuent.
- Un programme sans rapport qui porte le même nom, ou une version Beta, fait écarter le navigateur : erreur du côté sûr.
- Les caches peuvent compter beaucoup de fichiers. Critère, mesuré avant d'écrire les règles et accepté comme tenu : 50 000 fichiers en environ 5 minutes par commande, sur secteur et PC au repos. La marge est mince, la batterie n'est pas couverte.
- Des essais avec les vrais navigateurs, sur le runner jetable de la CI, confirment tout cela. Un navigateur non prouvé n'est pas livré.
