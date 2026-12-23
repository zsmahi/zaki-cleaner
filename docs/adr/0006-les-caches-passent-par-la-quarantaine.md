# Les caches passent par la quarantaine

> Depuis le 23 décembre 2026, la quarantaine entre volumes est la v1.1 : lire « v1.1 » là où ce texte dit « v0.2.3 ».

La conception prévoyait la suppression directe des caches régénérables. Ils sont mis en quarantaine, puis purgés, comme les fichiers temporaires.

Une suppression directe détruirait hors de la quarantaine et rouvrirait l'ADR 0004. « Régénérable » est aussi une hypothèse : un paquet peut avoir été retiré de sa source, ou la machine être hors ligne. En quarantaine, une règle fausse se répare.

## Considered Options

- Suppression directe : écartée, elle demanderait un second endroit qui détruit, pour gagner une seule étape.
- Appeler `npm cache clean`, `dotnet nuget locals`, `pip cache purge` : écarté. Zaki n'exécute aucune commande, et ces commandes vident sans tenir compte de l'âge ni montrer de liste.

## Conséquences

- La place n'est rendue qu'à la purge, et l'outil le dit. Sur le même volume, la mise en quarantaine est un renommage : elle marche aussi sur un disque presque plein, au journal près.
- `ProposedAction::Delete` reste refusé par tout plan.
- La v0.2.2 porte les caches de développement ; la quarantaine entre volumes devient la v0.2.3.
