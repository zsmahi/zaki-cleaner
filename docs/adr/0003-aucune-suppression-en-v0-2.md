# Aucune suppression en v0.2 : même volume seulement, copie et purge en v0.2.x

> Remplacé en partie par l'ADR 0004 : la purge arrive en v0.2.1, la copie entre volumes en v0.7 (numéro changé par l'ADR 0006, puis les 23 et 27 décembre 2026).

La v0.2 ne fait que des renommages sans écrasement, sur le volume de la quarantaine ; un fichier situé sur un autre volume est affiché à part et non traité. La copie entre volumes exigerait de retirer l'original (zone d'attente, revérification, `unlinkat`) et trois états de réconciliation de plus : c'est l'appareil de la purge, livré avec elle en v0.2.x. En échange, aucun appel qui supprime, remplace ou tronque n'existe dans le code de la v0.2, hors de la troncature du journal, et un test le prouve.

## Considered Options

- Zone de quarantaine par volume : écartée, elle tomberait sous Linux dans `/tmp` ou `/var/tmp`, scannés et parfois en mémoire.
- Copie, vérification, puis retrait dès la v0.2 : écartée pour la raison ci-dessus.

## Conséquences

- Sous Linux avec `/tmp` en mémoire ou `/home` sur une autre partition, la v0.2 ne traite qu'une partie des constats, et le dit.
- L'espace libéré vaut zéro en v0.2.
