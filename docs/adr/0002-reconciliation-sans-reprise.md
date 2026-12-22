# Après un arrêt, on réconcilie le journal, on ne reprend pas le plan

Si l'exécution s'arrête en plein milieu, la commande suivante remet le journal en accord avec le disque (réconciliation) sans déplacer aucun fichier, et ne continue pas le plan. L'approbation est morte avec le processus, et le journal, lu depuis le disque, est une entrée non fiable : en reprendre le plan reviendrait à exécuter ce que personne n'a approuvé dans cette session. L'utilisateur relance un scan s'il le souhaite.

## Conséquences

- Écriture en avance : `prévu`, synchronisé, avant chaque déplacement ; l'issue ensuite.
- Un élément `prévu` sans issue devient réussi, conservé modifié, substitut conservé, non exécuté ou introuvable selon ce que montre le disque ; un autre fichier au même chemin donne « introuvable », jamais « non exécuté » ; autre chose qu'un fichier en quarantaine (dossier, lien, jonction), « substitut conservé », jamais « introuvable ».
