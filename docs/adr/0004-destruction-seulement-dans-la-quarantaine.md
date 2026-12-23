# La seule destruction est la purge, dans la quarantaine

> Depuis l'ADR 0006, la quarantaine entre volumes est la v0.2.3 : lire « v0.2.3 » là où ce texte dit « v0.2.2 ».
>
> L'ADR 0007 ajoute la confirmation de la purge dans l'interface.

À partir de la v0.2.1, le code peut détruire, mais à un seul endroit : une fonction de `zaki-infra/src/destroy.rs` qui supprime un fichier à la fois, relativement au dossier `files` ouvert et vérifié d'une exécution. Elle ne reçoit ni chemin ni nom, seulement un élément ouvert par son numéro et comparé à ce qui a été affiché. Jamais un dossier, donc rien de récursif : un substitut conservé se traite à la main. Le type empêche de viser un autre fichier, et un test des sources empêche un second appel destructeur.

Remplace l'ADR 0003 sur un point : la purge (v0.2.1) et la quarantaine entre volumes (v0.2.2) ne sont plus livrées ensemble. La purge ne dépend pas de la copie, et la copie détruit un original **hors** de la quarantaine.

## Considered Options

- Un marqueur de plus dans `sys.rs`, comme pour la troncature du journal : écarté, trop facile à étendre.
- Une crate séparée : écartée, trop lourd pour une fonction.
- Purge des substituts avec une confirmation à part : écartée, elle demanderait une suppression récursive et le journal ne note pas leur identité.

## Conséquences

- La v0.2.2 devra rouvrir cet invariant, avec sa propre conception.
- Le dossier d'une exécution et son journal restent après une purge complète : ils servent d'historique.
