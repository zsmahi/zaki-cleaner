# Le schéma 2 du journal est déclaré par une ligne ajoutée, pas par l'en-tête

Avant la première « purge prévue » d'une exécution, une ligne « schéma 2 » est ajoutée au journal et synchronisée ; l'en-tête reste au schéma 1. La v0.2.0 écarte une dernière ligne qu'elle ne comprend pas, puis l'efface à l'ajout suivant : un journal qui finirait par une seule « purge prévue » perdrait la trace de la purge (constaté en exécutant le code du tag `v0.2.0`). Avec deux lignes inconnues, elle déclare l'exécution illisible et ne touche à rien.

## Considered Options

- Rester au schéma 1 : écarté, trace effacée dans le cas ci-dessus.
- Schéma 2 dans l'en-tête : écarté, il rendrait illisible par la v0.2.0 une exécution jamais purgée, et ne protégerait pas les journaux déjà écrits, dont l'en-tête ne se réécrit pas.

## Conséquences

- Une « purge prévue » sans « schéma 2 » avant elle rend le journal incohérent.
- Une dernière ligne à la somme juste mais au contenu inconnu n'est pas une écriture interrompue : elle vient d'une version plus récente. L'exécution est illisible, la ligne n'est jamais écartée.
