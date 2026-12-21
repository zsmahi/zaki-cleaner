# Suivi des tickets : markdown local

Les tickets et les spécifications de ce dépôt sont des fichiers markdown dans `.scratch/`.

## Conventions

- Un répertoire par fonctionnalité : `.scratch/<feature-slug>/`
- La spécification est `.scratch/<feature-slug>/spec.md`
- Un fichier par ticket d'implémentation : `.scratch/<feature-slug>/issues/<NN>-<slug>.md`, numéroté à partir de `01`, jamais un fichier unique regroupant les tickets
- L'état de tri est une ligne `Status:` en haut de chaque ticket (voir `triage-labels.md` pour les valeurs)
- Commentaires et historique s'ajoutent en bas du fichier, sous un titre `## Comments`

## Quand un skill dit « publier dans le suivi des tickets »

Créer un fichier sous `.scratch/<feature-slug>/` (créer le répertoire si besoin).

## Quand un skill dit « récupérer le ticket concerné »

Lire le fichier au chemin indiqué. L'utilisateur donne normalement le chemin ou le numéro du ticket.

## Opérations de wayfinding

Utilisées par `/wayfinder`. La **carte** est un fichier, avec un fichier **enfant** par ticket.

- **Carte** : `.scratch/<effort>/map.md` (corps Notes / Decisions-so-far / Fog).
- **Ticket enfant** : `.scratch/<effort>/issues/NN-<slug>.md`, numéroté à partir de `01`, la question dans le corps. Une ligne `Type:` donne le type (`research`/`prototype`/`grilling`/`task`) ; une ligne `Status:` donne `claimed`/`resolved`.
- **Blocage** : une ligne `Blocked by: NN, NN` en haut. Un ticket est débloqué quand tous les fichiers listés sont `resolved`.
- **Frontière** : parcourir `.scratch/<effort>/issues/` pour trouver les fichiers ouverts, débloqués et non réclamés ; le plus petit numéro l'emporte.
- **Réclamer** : passer à `Status: claimed` et enregistrer avant tout travail.
- **Résoudre** : ajouter la réponse sous un titre `## Answer`, passer à `Status: resolved`, puis ajouter un pointeur (résumé + lien) dans la section Decisions-so-far de `map.md`.
