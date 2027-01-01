# Dans l'interface, la purge se confirme par une boîte

La ligne de commande garde le mot « purger ». L'interface demande la confirmation dans une boîte : un mot à taper n'est pas un usage Windows pour une personne non technicienne.

> **Amendement, 1er janvier 2027 (v0.5) :** en anglais, le mot de la ligne de commande est `delete`, et `yes` ne purge jamais (ADR 0001). La boîte ne change pas : ses textes sont traduits, « Supprimer définitivement » devient « Delete permanently », « Annuler » devient « Cancel ».

- Le titre donne le nombre de fichiers et la taille. La boîte dit que la suppression est irréversible.
- Chaque fichier MODIFIÉ y est nommé, dans une liste défilante s'ils sont nombreux. La liste complète du plan s'ouvre depuis la boîte.
- « Annuler » est sélectionné à l'ouverture : Entrée abandonne.
- Échap et la fermeture, de la boîte ou de la fenêtre, abandonnent toujours.
- Entrée ou Espace n'activent « Supprimer définitivement » que si l'utilisateur y a lui-même déplacé la sélection.
- Une touche maintenue ou répétée depuis l'écran précédent est ignorée : il faut la relâcher, puis appuyer de nouveau.
- Le plan est figé avant l'ouverture et reste en mémoire, côté Rust. La page n'envoie qu'un identifiant à usage unique, jamais un chemin ni une liste.
- Le verrou de la quarantaine est tenu tant que la boîte est ouverte.

Complète l'ADR 0004 sans changer ce qui peut être détruit : seulement dans la quarantaine, un fichier à la fois, relu juste avant.

## Considered Options

- Mot à taper dans l'interface : écarté, inhabituel pour ce public.
- Bouton sans boîte : écarté, un seul clic détruirait.
- « Supprimer définitivement » sélectionné par défaut : écarté, Entrée détruirait par habitude.
- Entrée sans effet sur « Supprimer définitivement », même sélectionné : écarté, un bouton que l'utilisateur a choisi au clavier doit répondre comme les autres.

## Conséquences

- Un clic demande moins d'attention qu'un mot. La boîte compense par le bouton par défaut, les fichiers modifiés nommés et le verbe complet.
- Des tests vérifient :
  - « Annuler » sélectionné à l'ouverture, et Entrée qui abandonne ;
  - Échap et la fermeture qui abandonnent, même quand « Supprimer définitivement » est sélectionné ;
  - Entrée et Espace qui activent « Supprimer définitivement » après un déplacement de la sélection par l'utilisateur, et jamais avant ;
  - Entrée ou Espace maintenue ou répétée depuis l'écran précédent, sans effet jusqu'au relâchement ;
  - l'identifiant refusé s'il est inconnu, déjà utilisé ou abandonné.
- La corbeille reste hors de cette décision : la vider détruit hors de la quarantaine et demandera son propre ADR (v0.6).
