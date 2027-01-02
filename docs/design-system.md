# Système de design

Règles visuelles de l'interface de Zaki Cleaner (v0.3). Le comportement est dans `docs/design.md` et dans l'ADR 0007.

## Principes

- **Pour une personne non technicienne.** Une phrase courte par élément, sans jargon. Le détail est à un clic.
- **Une application Windows, pas une page web.** Gris neutres, un bleu pour agir, petits arrondis, cases et icônes du système, comme les Paramètres de Windows.
- **Rien du style commun des interfaces faites par IA.** Ni fond bleu-noir, ni vert menthe, ni tuile pastel derrière une icône, ni gros arrondis, ni étincelles, ni chiffre géant, ni dégradé, ni halo, ni emoji, ni icône dessinée à la main. Une ombre seulement sous une boîte.
- **Aucun chiffre inventé.** Ni score de santé, ni alarme, ni pourcentage estimé.
- **L'important d'abord.** Le total, puis l'action, puis les explications.
- **La couleur n'est jamais le seul signal.** Un état a toujours un mot, et au besoin une icône.
- **Aucun avertissement retiré pour alléger.**

## Couleurs

| Jeton | Clair | Sombre | Emploi |
| --- | --- | --- | --- |
| `--color-bg` | `#F3F3F3` | `#202020` | Fond |
| `--color-side` | `#EAEAEA` | `#1A1A1A` | Navigation, bandeau |
| `--color-here` | `#DADADA` | `#333333` | Entrée de navigation affichée |
| `--color-card` | `#FDFDFD` | `#2B2B2B` | Carte, boîte, champ |
| `--color-line` | `#D6D6D6` | `#3D3D3D` | Bord d'une carte, fond de l'anneau, jamais le seul bord d'un contrôle actif |
| `--color-text` | `#1B1B1B` | `#F3F3F3` | Texte |
| `--color-text-muted` | `#5A5A5A` | `#B8B8B8` | Explications, élément indisponible, bord d'un contrôle |
| `--color-accent` | `#1A5FB4` | `#8DBBF2` | Actions, liens, cases, anneau, contour de sélection |
| `--color-on-fill` | `#FFFFFF` | `#1B1B1B` | Texte sur un bouton plein |
| `--color-off` | `#DCDCDC` | `#3A3A3A` | Bouton inactif, icône d'une catégorie indisponible |
| `--color-warn` | `#8A5A00` | `#E0B45C` | Avertissement, toujours avec son triangle et sa phrase |
| `--color-danger` | `#A3241B` | `#F2A097` | Seulement ce qui est irréversible |

Une couleur par catégorie, peu saturée, la même pour l'icône et la bande de la barre. Les navigateurs en partagent une, les modèles d'IA une autre :

| Catégorie | Clair | Sombre | Icône de Windows |
| --- | --- | --- | --- |
| Fichiers temporaires | `#3B6EA5` | `#82A9D4` | Historique, `E81C` |
| npm | `#94701F` | `#CFAE6B` | Boîte, `E7B8` |
| NuGet | `#97506F` | `#CF97AF` | Nuage, `E753` |
| pip | `#33757A` | `#7DB5B9` | Téléchargement, `E896` |
| VS Code | `#6E5A9E` | `#AB9BD0` | Pièce de puzzle, `EA86` |
| Navigateurs, tous | `#5C7A35` | `#A9C283` | Globe, `E774` |
| Modèles d'IA | `#37785A` | `#86C2A3` | Robot, `E99A` |

Jamais de rouge pour une catégorie : il est réservé à ce qui détruit.

- Contraste minimal : 4,5 pour 1 pour un texte, 3 pour 1 pour un contrôle, une icône ou le contour de sélection.
- Le thème suit celui de Windows.
- Avec les contrastes élevés de Windows (`forced-colors`), les couleurs du système remplacent les nôtres.
- Voile derrière une boîte : noir à 40 % en clair, à 60 % en sombre.

## Typographie

La police du système, sans fichier embarqué ni téléchargé :

```css
--font-text: "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
--font-display: "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif;
```

Le nom « Segoe UI Variable » seul n'est pas reconnu par Edge : il faut « Text » ou « Display ».

| Rôle | Taille / ligne | Graisse | Emploi |
| --- | --- | --- | --- |
| Total, espace libre | 28 / 36 px, `--font-display` | 600 | Le chiffre principal, un seul par écran |
| Titre | 20 / 28 px | 600 | Titre d'écran, de zone, de boîte |
| Élément | 15 / 20 px | 600 | Nom d'une carte, bouton ; 17 / 24 pour la règle en cours d'analyse |
| Taille | 15 / 20 px | 400 | Taille d'une ligne, à droite |
| Texte | 15 / 20 px | 400 | Explications ; 600 pour un groupe, un lien, un bouton de boîte |
| Petit | 13 / 18 px | 400 | Dossier d'un fichier dans une liste, nom du disque, place dans la navigation |
| Fenêtre | 12 / 16 px | 400 | Barre de titre |

Chiffres à largeur fixe (`tabular-nums`). Espace insécable dans « 1,7 Go », « 1 394 » et avant « ? ». Une majuscule au début seulement, jamais un mot entier.

## Espacements et formes

- Échelle : 4, 8, 12, 16, 20, 24, 32, 40 px. La maquette avait des valeurs intermédiaires ; les écrans prennent la plus proche.
- Marges d'une zone : 24 px en haut et en bas, 40 px sur les côtés. Entre deux groupes : 32 px.
- Arrondis : 4 px partout, 8 px pour une boîte, comme Windows.
- Carte : 72 px de haut au moins, 4 px entre deux. Toute cible : 24 px de haut au moins.
- Fenêtre de référence : 1280 x 650 px, barre de titre comprise. Navigation : 208 px, 156 px en petite fenêtre.
- Quand la place manque ou que le texte est agrandi, les cartes défilent ; le total, « Continuer » et les liens restent en vue, rien n'est coupé.

## Icônes

- Celles de Windows : police « Segoe Fluent Icons » (Windows 11) ou « Segoe MDL2 Assets » (Windows 10), installée avec le système, jamais embarquée. Aucune icône dessinée à la main.
- Une par carte, 20 px, à la couleur de sa catégorie, sans tuile. 16 px dans la navigation et pour une alerte.
- Sans cette police (macOS, Linux), aucune icône : le nom suffit.
- Une alerte ajoute un triangle ambre devant sa phrase, écrite dans la couleur du texte.
- Jamais de logo de marque ni d'emoji. Deux navigateurs partagent la même icône.
- Une icône accompagne toujours un mot ; elle est masquée aux lecteurs d'écran.

## Composants

### Navigation

« Zaki Cleaner » en entier, sur une ligne : 20 px, 17 en petite fenêtre. Deux entrées. Celle affichée a un fond, un texte plus gras et `aria-current`. « Mis de côté » porte la place occupée.

Tout en bas, « Français » et « English », côte à côte, chacun dans sa langue : 13 px, celle affichée marquée comme une entrée. Pas de liste à dérouler : une flèche du clavier y changerait la langue sans le vouloir. Bloqués pendant une opération.

### Anneau du disque

208 px, 168 en petite fenêtre, bouts droits. En bleu, la part occupée ; au centre, la place libre, la taille et le nom du disque. La couleur ne change jamais selon la place : ce n'est pas une alarme. Pendant l'analyse, un arc tourne à la même place, sans pourcentage.

### Barre de répartition

8 px de haut, une bande par carte cochée qui occupe de la place, dans le même ordre, large comme sa part du total, 4 px au moins pour rester visible. Elle double les tailles écrites sur les cartes : un lecteur d'écran l'ignore.

### Carte de catégorie

Icône, nom, une phrase, taille puis case du système à droite. Toute la carte coche la case ; la phrase lui est rattachée pour les lecteurs d'écran. Une règle à risque moyen (v0.5.1) est décochée d'avance, et sa phrase dit pourquoi ; cochée, elle le reste jusqu'à la mise de côté, puis attend un nouveau choix.

- **Indisponible** : case inactive, triangle, raison. Sans taille : son dossier n'a pas été analysé. « Analyser à nouveau » réessaie.
- **Irréversible** : groupe à part, « À supprimer définitivement », phrase en rouge et en gras.

### Boutons et liens

| Composant | Aspect | Emploi |
| --- | --- | --- |
| Principal | Fond bleu, 40 px, 160 au moins sur l'accueil | Un seul par écran |
| Ouvrir une suppression | Bord et texte rouges, 44 px, points de suspension | Ouvre la boîte, ne détruit rien |
| Supprimer définitivement | Fond rouge, 44 px | Seulement dans la boîte |
| Annuler | Fond de la page, bord en texte secondaire, 44 px | Boîte |
| Secondaire | Fond de carte, bord en texte secondaire, 40 px | Retour, arrêter, remettre en place |
| Lien | Bleu, souligné, gras | Voir une liste, réessayer |

Un bouton dit ce qu'il fait. Sélection au clavier : contour bleu de 2 px, écarté de 2 px. Un bouton inactif est un aplat gris (`--color-off`), sans pointillés, au texte secondaire encore lisible.

### Total

« Vous pouvez mettre de côté », le chiffre suivi de « de place sur le disque » en texte secondaire, puis le bouton principal à droite. En bas : « La place sera libérée à la suppression. Rien n'est supprimé à cette étape. » et la liste complète. Le texte ne dit pas « récupérable » : le cache d'un navigateur rouvert ne l'est en général plus. Ce qui est détruit n'est jamais additionné à ce qui est mis de côté.

### Confirmation d'un déplacement, avancement et rapport

Le même squelette que les résultats : titre et taille en haut, détail qui défile, boutons en bas, toujours en vue. À la confirmation, les cartes n'ont plus leur case ; « Mettre de côté » est loin de « Continuer », pour qu'un double-clic n'approuve rien. Pendant un déplacement ou une suppression, la barre de progression du système, avec « 12 sur 61 », ou « Préparation… » tant que rien ne bouge encore.

### Ligne d'une mise de côté

Une carte sans case ni couleur de catégorie : date en gras, taille à droite, nombre de fichiers, puis « Remettre en place », « Supprimer définitivement… » et le lien « Voir les fichiers ».

### Historique

Un écran à part, avec « Retour », ouvert par un lien en bas de « Mis de côté ». En haut, l'espace libéré noté en tout, en gras, et ce que ce chiffre mesure en texte secondaire ; rien si rien n'a été supprimé. Une mise de côté illisible y est dite « pas comptée ». Puis une carte par mise de côté, sans bouton : date et nombre de fichiers en gras, et une ligne par opération.

### Rapport de problème

Un écran à part, avec « Retour », ouvert par le lien « Signaler un problème… » : sur un refus, sur un rapport incomplet et en bas de l'accueil, de « Mis de côté » et de l'historique. Sur l'accueil, il reste au bas de la fenêtre même quand les messages défilent. D'abord « Ce texte est sans nom ni chemin. » et, en texte secondaire, ce qu'il montre et ce que devient la copie. Puis le texte entier dans un seul cadre, dans la police de l'interface, jamais replié ni coupé. « Copier », bouton principal, est dessous, suivi de « Copié. ». Si la copie échoue, le texte est sélectionné et l'écran demande Ctrl+C.

### Boîte de confirmation

Réservée à la suppression définitive. 540 px de large.

1. Titre : « Supprimer définitivement 47 fichiers (2,3 Go) ? »
2. D'où viennent les fichiers, puis « Impossible à récupérer ensuite. » en rouge.
3. Les fichiers modifiés : leur nombre, puis chacun avec son nom et son dossier. Au-delà de la place disponible, la liste défile, au clavier aussi. Un nom long passe à la ligne, il n'est jamais coupé. La même zone dit, au besoin, ce qui existe aussi ailleurs et ce qui ne sera pas supprimé. Sans rien à dire, elle disparaît.
4. Un lien vers la liste complète, qui s'ajoute dans la boîte, sous les fichiers modifiés.
5. « Supprimer définitivement », puis « Annuler », sélectionné à l'ouverture.

La sélection reste dans la boîte, puis revient au bouton qui l'a ouverte. Clavier : ADR 0007.

### Liste de fichiers

Un écran à part, avec « Retour ». Nom en gras et taille, dossier dessous, séparés par un trait ; 200 fichiers à la fois, puis « Afficher la suite ». Les caractères invisibles sont écrits comme en ligne de commande.

## Mots de l'interface

| Dans le code et le glossaire | À l'écran | En anglais |
| --- | --- | --- |
| Quarantaine | Mis de côté | Set aside |
| Mettre en quarantaine | Mettre de côté | Set aside |
| Restaurer | Remettre en place | Put back |
| Purger | Supprimer définitivement | Delete permanently |
| MODIFIÉ | Modifié depuis l'analyse | Changed since the scan |
| Scan | Analyse, Analyser | Scan |
| Nettoyage | Nettoyage | Cleanup |

La ligne de commande anglaise garde les mots techniques : *quarantine*, *restore*, *purge*, *run* (exécution), *item* (élément), *rule*.

Ne jamais promettre ce que le moteur ne garantit pas. Exemple : un dossier temporaire peut contenir un document, donc l'écran ne dit pas le contraire.

## Accessibilité

- Tout s'atteint avec Tab, et le contour de sélection se voit toujours.
- Le texte à 200 % de Windows agrandit toute la page. Sous 360 px de haut, l'écran défile en entier, et à la plus petite taille toute la page ; les deux boutons de la boîte de suppression restent en vue.
- Le Narrateur lit une carte avec sa taille, sa phrase et son avertissement, la boîte avec tout ce qu'elle annonce, et une ligne de fichier avec une pause entre le nom, la taille, le dossier et la note.
- `layout-windows.ps1` vérifie sur chaque écran que tout s'atteint avec Tab, que rien n'est coupé, que chaque élément a un nom, et que les lignes de fichiers se lisent sans mots collés. Le contour de sélection et l'écoute du Narrateur se vérifient à la main.

## Mouvement

Seulement pour montrer un changement, 150 à 200 ms, et l'arc qui tourne pendant l'analyse. Aucun si Windows demande de réduire les animations.
