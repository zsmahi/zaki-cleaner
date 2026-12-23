# Système de design

Règles visuelles de l'interface de Zaki Cleaner (v0.3). Le comportement est dans `docs/design.md` et dans l'ADR 0007.

## Principes

- **Pour une personne non technicienne.** Une phrase courte par élément, sans jargon. Le détail est à un clic.
- **Sobre.** Fond uni, un seul accent bleu, ni aplat décoratif ni dégradé. Une ombre seulement sous une boîte.
- **L'important d'abord.** Le total, puis l'action, puis les explications.
- **La couleur n'est jamais le seul signal.** Un état a toujours un mot, et au besoin une icône.
- **Aucun avertissement retiré pour alléger.**

## Couleurs

| Jeton | Clair | Sombre | Emploi |
| --- | --- | --- | --- |
| `--color-bg` | `#FFFFFF` | `#1F1F1F` | Fond, boîte, champ |
| `--color-side` | `#F4F4F4` | `#2A2A2A` | Zone « Mis de côté », barre de titre |
| `--color-text` | `#1F1F1F` | `#F4F4F4` | Texte |
| `--color-text-muted` | `#595959` | `#BDBDBD` | Explications, icônes de ligne, élément indisponible, bord d'un contrôle |
| `--color-line` | `#DCDCDC` | `#444444` | Traits de séparation, jamais le seul bord d'un contrôle |
| `--color-accent` | `#1A5FB4` | `#8DBBF2` | Actions, liens, cases, contour de sélection |
| `--color-danger` | `#A3241B` | `#F2A097` | Seulement ce qui est irréversible |
| `--color-on-fill` | `#FFFFFF` | `#1F1F1F` | Texte sur un bouton bleu ou rouge |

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
| Total | 52 / 60 px, `--font-display` | 600 | Le chiffre principal, un seul par écran |
| Titre | 20 / 28 px | 600 | Titre d'écran, de zone, de boîte |
| Élément | 17 / 24 px | 600 | Nom d'une ligne, bouton principal |
| Taille | 17 / 24 px | 400 | Taille d'une ligne, à droite |
| Texte | 15 / 20 px | 400 | Explications ; 600 pour un groupe, un lien, un bouton de boîte |
| Petit | 13 / 18 px | 400 | Dossier d'un fichier dans une liste |
| Fenêtre | 12 / 16 px | 400 | Barre de titre |

Chiffres à largeur fixe (`tabular-nums`). Espace insécable dans « 1,7 Go », « 1 394 » et avant « ? ». Une majuscule au début seulement, jamais un mot entier.

## Espacements et formes

- Échelle : 4, 8, 12, 16, 20, 24, 32, 40 px. La maquette avait des valeurs intermédiaires ; les écrans prennent la plus proche.
- Marges d'une zone : 24 px en haut et en bas, 40 px sur les côtés. Entre deux groupes : 32 px.
- Arrondis : 6 px pour un bouton ou un champ, 8 px pour une boîte.
- Ligne d'élément : 72 px au moins. Toute cible : 24 px de haut au moins.
- Fenêtre de référence : 1280 x 650 px, barre de titre comprise. Deux places : 810 px à gauche, le reste à droite.
- Quand la place manque ou que le texte est agrandi, chaque zone défile ; rien n'est coupé.

## Icônes

- Une par ligne, dessinée au trait : grille de 24 px, trait de 1,5 px, bouts arrondis, couleur du texte secondaire.
- Une alerte ajoute un triangle de 20 px, couleur du texte, devant sa phrase.
- Jamais de logo de marque ni d'emoji. Deux navigateurs partagent la même icône.
- Une icône accompagne toujours un mot ; elle est masquée aux lecteurs d'écran.

## Composants

### Ligne d'élément

Case, icône, nom, une phrase, taille à droite. Le nom coche la case ; la phrase lui est rattachée pour les lecteurs d'écran.

- **Indisponible** : case inactive, triangle, raison, action pour réessayer, taille en texte secondaire.
- **Irréversible** : groupe à part, « À supprimer définitivement », phrase en rouge et en gras.

### Boutons et liens

| Composant | Aspect | Emploi |
| --- | --- | --- |
| Principal | Fond bleu, 48 px, toute la largeur ; 240 px au moins sur l'accueil | Un seul par écran |
| Ouvrir une suppression | Bord et texte rouges, 44 px, points de suspension | Ouvre la boîte, ne détruit rien |
| Supprimer définitivement | Fond rouge, 44 px | Seulement dans la boîte |
| Annuler | Fond de la page, bord en texte secondaire, 44 px | Boîte |
| Lien | Bleu, souligné, gras | Voir une liste, remettre en place, réessayer |

Un bouton dit ce qu'il fait. Sélection au clavier : contour bleu de 2 px, écarté de 2 px. Un bouton inactif est un aplat gris (`--color-line`), sans pointillés, au texte secondaire encore lisible.

### Total

Le chiffre, ce qu'il désigne, puis « La place sera libérée à la suppression. » Vient ensuite le bouton principal, la liste complète et une seule phrase rassurante. Ce qui est détruit n'est jamais additionné à ce qui est mis de côté.

### Boîte de confirmation

Réservée à la suppression définitive. 540 px de large.

1. Titre : « Supprimer définitivement 47 fichiers (2,3 Go) ? »
2. D'où viennent les fichiers, puis « Impossible à récupérer ensuite. » en rouge.
3. Les fichiers modifiés : leur nombre, puis chacun avec son nom et son dossier. Au-delà de la place disponible, la liste défile, au clavier aussi. Un nom long passe à la ligne, il n'est jamais coupé. Sans fichier modifié, cette partie disparaît.
4. Un lien vers la liste complète.
5. « Supprimer définitivement », puis « Annuler », sélectionné à l'ouverture.

La sélection reste dans la boîte, puis revient au bouton qui l'a ouverte. Clavier : ADR 0007.

### Liste de fichiers

Nom en gras, dossier dessous, séparés par un trait. Les caractères invisibles sont écrits comme en ligne de commande.

## Mots de l'interface

| Dans le code et le glossaire | À l'écran |
| --- | --- |
| Quarantaine | Mis de côté |
| Mettre en quarantaine | Mettre de côté |
| Restaurer | Remettre en place |
| Purger | Supprimer définitivement |
| MODIFIÉ | Modifié depuis l'analyse |
| Scan | Analyse |

Ne jamais promettre ce que le moteur ne garantit pas. Exemple : un dossier temporaire peut contenir un document, donc l'écran ne dit pas le contraire.

## Mouvement

Seulement pour montrer un changement, 150 à 200 ms. Aucun si Windows demande de réduire les animations.
