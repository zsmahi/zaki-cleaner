# Un cache de navigateur est un tout

Les autres règles prennent des fichiers indépendants, âgés d'au moins 7 jours. Un cache de navigateur est un ensemble lié : sous Windows, le cache des pages de Chrome a un index, des fichiers de blocs et des fichiers séparés. En prendre une partie laisserait un index qui cite des fichiers absents. Il est donc pris en entier, navigateur fermé, et remis en entier ou pas du tout.

- **Sans âge** : tous les fichiers du dossier de cache sont pris, même récents.
- **Navigateur ouvert : écarté, sans option pour forcer.** Vérifié à l'analyse, puis après la confirmation, juste avant son premier fichier. Une liste de processus illisible vaut « ouvert ». Les autres règles continuent.
- **L'index part en premier.** S'il ne peut pas être déplacé, rien d'autre n'est pris dans ce dossier. Sans index, Chrome, Edge, Brave, Opera et Vivaldi redémarrent proprement (essais du 24 décembre 2026, trois passages chacun).
- **Tout le dossier est noté d'abord.** Chaque fichier prévu d'un dossier de cache est écrit au journal et synchronisé avant que le premier ne bouge. Ceux qui sont laissés sont ensuite notés « non exécutés ». Les processus sont relus entre la liste et le premier déplacement.
- **Ouvert pendant le déplacement** : plus rien n'est pris chez lui, et ce qui est déjà en quarantaine y reste.
- **Remise en place du dossier entier ou de rien** : navigateur fermé, index pas recréé, aucun élément déjà purgé, chaque fichier laissé encore à sa place et inchangé, aucune mise de côté plus récente du même dossier. L'index est remis en dernier. Sinon, rien n'est déplacé et la raison est donnée.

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
- Une mise de côté interrompue sait ce qu'elle a laissé. Si ces fichiers sont ensuite effacés ou changés, hors de Zaki ou par une mise de côté plus récente dont il ne reste rien, la remise est refusée. L'essai du 25 décembre 2026 avec les cinq vrais navigateurs avait montré pourquoi : l'index remis citait des fichiers absents, et la première page affichée était fausse.
- Contrepartie : après une interruption, la remise est refusée plus souvent. L'ancien cache peut alors seulement être supprimé.
- Après un arrêt brutal (coupure, processus tué), si le navigateur a depuis effacé, refait ou modifié des fichiers notés mais jamais déplacés, la réconciliation note chacun « introuvable », même des milliers, code 3. Au-delà de 50 pour une règle, la commande en donne le nombre, et la liste à la demande ; l'interface n'en fait qu'une alerte par mise de côté : le disque ne dit pas s'ils avaient bougé (ADR 0002). Fausse alerte, sans perte ; la suppression reste possible. Elle finit alors en code 3, et l'interface la dit « incomplète », même si tout ce qui était de côté est supprimé : on préfère un problème de trop à un problème caché.
- Restent possibles, sans être signalés : un fichier de cache que l'analyse n'a pas retenu (autre propriétaire, illisible à ce moment, lien ou point d'analyse), donc absent de la liste, puis effacé ; un journal coupé de l'extérieur au milieu de la liste ; un fichier effacé pendant la remise elle-même. Seul un cache est concerné, jamais une donnée personnelle.
- Un fichier de cache disparu ou changé entre l'analyse et la mise de côté empêche de remettre ce dossier ensuite. Erreur du côté sûr.
- Un fichier bloqué alors que le navigateur est fermé est un échec ordinaire : les autres continuent.
- Un programme sans rapport qui porte le même nom, ou une version Beta, fait écarter le navigateur : erreur du côté sûr.
- Les caches peuvent compter beaucoup de fichiers. Critère, mesuré avant d'écrire les règles et accepté comme tenu : 50 000 fichiers en environ 5 minutes par commande, sur secteur et PC au repos. La marge est mince, la batterie n'est pas couverte.
- Des essais avec les vrais navigateurs, sur le runner jetable de la CI, confirment tout cela. Un navigateur non prouvé n'est pas livré.
