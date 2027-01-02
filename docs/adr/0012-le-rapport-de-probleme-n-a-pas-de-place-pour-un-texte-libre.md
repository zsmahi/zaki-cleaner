# Le rapport de problème n'a pas de place pour un texte libre

> **État : accepté le 1er janvier 2027, avec le plan de la v0.5.**

Un testeur doit pouvoir dire ce qui s'est passé sans envoyer son nom de compte ni ses chemins. La fenêtre prépare donc un rapport de problème, que l'utilisateur relit, copie et colle lui-même. **Rien n'y est masqué : ce qui est personnel n'y entre pas.**

- **Une ligne est un cas énuméré et des nombres.** Son type est `Copy + 'static` : un texte ou un chemin lu pendant l'exécution n'y entre pas, l'ajouter ne compile pas. La conversion d'une erreur garde son cas et, au plus, un nombre (numéro d'erreur, rang d'une ligne, quantité), et laisse tout le reste.
- **Une erreur nouvelle doit être rangée.** Chaque conversion nomme tous les cas : en ajouter un sans dire ce que le rapport en garde ne compile pas.
- **Une règle est nommée par son rang** dans la liste des règles intégrées. Toute autre est « autre ».
- **Il ne lit rien.** Il dit ce que la fenêtre sait depuis son ouverture : dernière analyse, dernière opération, ce qui est de côté, problèmes vus. Il s'ouvre donc même si la quarantaine est tenue ou illisible.
- **Montré en entier, copié à l'identique, jamais envoyé.** Ni zone à remplir, ni adresse, ni lien `mailto:`. Un test interdit les modules réseau dans toutes les sources.

## Considered Options

- **Masquer les chemins et les noms dans les messages existants :** écarté. Il faudrait reconnaître tout ce qui est personnel, et un cas oublié partirait sans que personne le voie.
- **Un fichier de journal technique à joindre :** écarté. Personne ne le relit avant de l'envoyer.
- **Un envoi depuis Zaki :** écarté. Il faudrait un serveur, un accord et le réseau, que la page et le programme n'ont pas.
- **Le même rapport en ligne de commande :** écarté. Chaque commande s'arrête avec son résultat : il faudrait enregistrer ce qui s'est passé, ou relancer une lecture.

## Conséquences

- « Sans nom ni chemin » ne veut pas dire « anonyme » : il montre quels programmes Zaki a trouvés et des quantités, et celui qui le reçoit sait qui l'envoie. L'écran le dit.
- Un cas connu mais mal décrit demande une nouvelle version : on ajoute un cas ou un nombre, jamais un texte libre.
- Un fichier verrouillé n'a pas de numéro d'erreur : le moteur ne garde que « verrouillé ».
- La page écrit dans le presse-papiers (amendement de l'ADR 0008). Si l'historique du presse-papiers est synchronisé, Windows peut en envoyer une copie à Microsoft : l'écran le dit.
