# Le plan approuvé n'existe qu'en mémoire

`zaki clean` scanne, affiche chaque fichier, demande la réponse exacte « oui » et exécute dans le même processus : aucun fichier de plan, aucune option `--yes`. Un plan écrit sur le disque pourrait être modifié par n'importe quel programme de l'utilisateur entre l'approbation et l'exécution ; il faudrait le revalider comme une entrée hostile, et l'approbation ne porterait plus sur ce qui est exécuté. Ce qui est affiché est exactement ce qui est exécuté.

## Conséquences

- Pas de nettoyage planifié ni non interactif tant que cette décision tient.
- L'interface (v0.3) garde le plan en mémoire dans le même processus que l'exécution.
