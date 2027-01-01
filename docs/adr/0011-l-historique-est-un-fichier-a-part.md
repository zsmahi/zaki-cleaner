# L'historique est un fichier à part, que rien d'autre ne lit

> **État : accepté le 1er janvier 2027.**

Les dates des suppressions et des remises en place, et l'espace libéré, sont notés dans un fichier `history`, à côté du `journal` de chaque exécution. **Le journal ne change pas.** Il reste seul à dire où est chaque fichier, et seul à décider de ce qui peut être remis ou supprimé. `history` ne sert qu'à l'écran de l'historique.

- **Deux lignes par opération.** « Commencée », écrite avant le premier fichier ; « terminée », écrite après le dernier. Même forme qu'une ligne du journal : une somme de contrôle, puis des champs. Ni chemin, ni nom, ni texte.
- **« Terminée » se suffit :** genre, date de début, partie du journal écrite par l'opération (rang de la première et de la dernière ligne), espace libéré en octets, et nombre de fichiers mesurés, non comptés (autre lien physique) et de place inconnue.
- **Le nombre de fichiers vient du journal,** jamais de `history`. Une opération n'est crue que si sa partie du journal existe, ne recouvre pas celle d'une autre et ne contient que des lignes de son genre. L'espace n'est cru que si les trois nombres font exactement les suppressions notées au journal dans cette partie.
- **Le reste est « inconnu ».** Une ligne abîmée, absente ou contradictoire ne fait perdre que sa propre opération.
- **Jamais « au moins ».** L'espace affiché est celui qui a été noté : « Espace libéré noté : environ X », puis le nombre de fichiers non mesurés. Ce qui manque n'est ni estimé, ni présenté comme un minimum : la place gagnée peut être moindre que le chiffre noté. Si rien n'est connu : « inconnu ».
- **Écrire peut échouer sans conséquence.** L'opération continue, avec le même résultat et le même code de sortie ; le rapport dit qu'elle n'a pas pu être notée dans l'historique.
- **Ajout seulement.** Jamais tronqué ni réécrit : après une ligne coupée, l'ajout suivant commence par un retour à la ligne. Ouvert sous le verrou, dans le dossier vérifié de l'exécution, sans suivre de lien ; autre chose qu'un fichier ordinaire à un seul lien n'est ni lu ni écrit.

## Considered Options

- **Une ligne de plus dans le journal :** écarté. Le code du tag `v0.4.2` déclare alors l'exécution illisible : plus de remise ni de suppression avec lui. Surtout, une ligne abîmée au milieu du journal le rend illisible, et sa somme fausse empêche de savoir si ce n'était « que » de l'historique. Une date abîmée bloquerait donc une remise en place.
- **Des champs de plus sur les lignes existantes :** écarté, même effet sur la v0.4.2.
- **Une ligne par fichier dans `history` :** écarté. Une synchronisation de plus par fichier, pour une date par fichier que l'écran ne montre pas.
- **Un seul fichier pour toute la quarantaine :** écarté. Abîmé, il ferait tout perdre, et il faudrait le relier aux exécutions.
- **Se servir des dates de Windows** (dernière écriture du journal) : écarté, ce serait une estimation.

## Conséquences

- La v0.4.2 et les corrections de la préversion ignorent `history`. Ce qu'elles font ensuite est au journal, hors de toute opération notée : « date inconnue ».
- Une opération interrompue garde sa date de début. Ses fichiers et son espace sont « inconnus » : rien ne dit où elle s'est arrêtée si une version plus ancienne est passée ensuite.
- Les dates viennent de l'horloge du PC. Future, ou antérieure à la mise de côté : « inconnue ».
- L'ADR 0005 ne change pas, et la seule troncature permise reste celle du journal.
