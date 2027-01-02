# L'interface est une page locale sans pouvoir

L'interface est une application Tauri dont la page, embarquée dans le programme, ne peut rien faire elle-même. Elle reçoit des textes et des nombres à afficher, et n'envoie que des choix : règles cochées, plans désignés par un identifiant à usage unique, et mises de côté désignées par leur numéro, accepté seulement si Rust l'a déjà montré à la page. Tout le reste est fait en Rust, par les mêmes cas d'usage que la ligne de commande.

- La page n'a accès ni aux fichiers, ni au réseau, ni à un programme. Aucune commande de Tauri ne lui est ouverte, seulement les nôtres. Seule exception, codée dans Tauri : la lecture des réponses que Rust lui a déjà adressées.
- Sa politique de contenu n'autorise que ses propres fichiers et le canal vers Rust. La fenêtre refuse toute navigation hors de la page.
- HTML, CSS et JavaScript simples : ni framework, ni npm, ni étape de construction.
- Tauri dépend de Tokio. Tokio n'est jamais utilisé directement, et ne sort pas de `zaki-desktop`.
- Tauri n'est pris que par `zaki-desktop`, en version exacte, avec le moins d'options possible.

> **Amendement, 1er janvier 2027 (v0.5) :** la page garde la langue choisie, dans les données que WebView2 a déjà (`localStorage`), et les cases changées par l'utilisateur, le temps que la fenêtre reste ouverte (`sessionStorage`). Elle ne contient aucun texte à elle, sauf les noms des deux langues : elle demande à Rust ceux de la langue choisie. Changer de langue recharge la page et abandonne tout plan montré ; Rust le refuse pendant une opération.

> **Amendement, 2 janvier 2027 (v0.5) :** la page peut écrire dans le presse-papiers, sur un clic de « Copier » et seulement le rapport de problème affiché (ADR 0012). C'est le navigateur de la fenêtre qui le fait : aucune permission de Tauri n'est ajoutée. Elle ne lit jamais le presse-papiers.

## Considered Options

- Framework web et npm : écartés, des centaines de paquets de plus pour sept écrans.
- Interface native propre à Windows : écartée, elle empêcherait Linux et macOS.
- Interface Rust sans page web : écartée au profit de Tauri dans la conception.

## Conséquences

- `rust-version` passe à 1.92, exigé par Tauri.
- Tauri amène beaucoup de paquets : leurs licences et leurs failles connues sont vérifiées à l'ajout et à chaque mise à jour.
- Sous Windows, WebView2 garde ses propres données dans `%LOCALAPPDATA%\io.github.zsmahi.zaki-cleaner`. Il peut envoyer à Microsoft des données de diagnostic, selon les réglages de Windows : le README le dit.
- Des tests vérifient que les commandes de Tauri sont refusées à la page, que la fenêtre ne la quitte pas, et qu'elle ne contient aucune adresse extérieure.
