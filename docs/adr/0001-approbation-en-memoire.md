# Le plan approuvé n'existe qu'en mémoire

`zaki clean` scanne, affiche chaque fichier, demande la réponse exacte « oui » et exécute dans le même processus : aucun fichier de plan, aucune option `--yes`. Un plan écrit sur le disque pourrait être modifié par n'importe quel programme de l'utilisateur entre l'approbation et l'exécution ; il faudrait le revalider comme une entrée hostile, et l'approbation ne porterait plus sur ce qui est exécuté. Ce qui est affiché est exactement ce qui est exécuté.

> **Amendement, 27 décembre 2026 (v0.4.1) :** `zaki clean` accepte « oui » quelle que soit la casse, et rien d'autre. Raison : lors de l'essai de la v0.4 sur une vraie machine, « Oui » a été refusé sans explication, et l'utilisateur a cru la mise de côté faite. Une majuscule ne laisse aucun doute sur l'intention, et une mise de côté ne détruit rien : elle se défait, sauf en général pour le cache d'un navigateur déjà rouvert, ce que la question dit. La décision ci-dessus, garder le plan en mémoire, ne change pas. `zaki purge`, définitif, exige toujours « purger » exactement.

> **Amendement, 1er janvier 2027 (v0.5) :** le mot suit la langue affichée, et lui seul approuve : « oui » en français, `yes` en anglais, quelle que soit la casse ; pour `zaki purge`, « purger » ou `delete` exactement. Le mot de l'autre langue abandonne : qui l'écrit n'a peut-être pas lu la question. Le mot annoncé et le mot attendu viennent de la même valeur. Le plan en mémoire ne change pas.

## Conséquences

- Pas de nettoyage planifié ni non interactif tant que cette décision tient.
- L'interface (v0.3) garde le plan en mémoire dans le même processus que l'exécution.
