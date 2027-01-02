# Un paquet est un tout, et ses repères partent en premier

Zaki retire des fichiers et laisse les dossiers. NuGet et uv croient un paquet présent tant que certains de ses fichiers le sont : retiré à moitié, il casse une compilation ou une installation (essais du 2 janvier 2027, plan v0.5.1, section 1). Un paquet est donc pris en entier, et ses repères partent en premier : sans eux, l'outil le refait.

- **Repères de NuGet** : `.nupkg.metadata`, `*.nupkg.sha512` et `*.nupkg`, les trois ensemble. Le premier seul ne suffit pas.
- **Repères d'uv** : tout `wheels-v7`, avant le premier fichier d'`archive-v0`.
- **Un repère bloqué** : rien d'autre n'est pris dans ce paquet, ou dans ce cache pour uv.
- **Âge** : celui du fichier le plus récent du paquet.
- **Remise en place** : les repères en dernier ; refusée si l'outil les a déjà refaits.

C'est la règle de l'index des navigateurs (ADR 0010), étendue. Le déplacement reste fait un fichier à la fois. Les modèles d'IA ne sont pas concernés : leurs fichiers sont indépendants.

## Considered Options

- Retirer des dossiers : écarté, l'invariant est « un fichier à la fois, jamais un dossier ».
- Appeler `dotnet nuget locals` ou `uv cache clean` : déjà écarté par l'ADR 0006.
- Prendre les fichiers un par un, selon leur âge : écarté, c'est ce qui casse les paquets.

## Conséquences

- Une mise de côté interrompue laisse des restes inutiles, jamais un paquet cassé.
- Ces repères dépendent des versions des outils : un dossier d'uv au numéro inconnu est laissé, jamais deviné.
- Essayé avec de petits paquets seulement ; à confirmer sur le runner avant de livrer les étapes B et C.
