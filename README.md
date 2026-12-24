# Zaki Cleaner

Un outil de nettoyage de PC, libre, qui montre tout ce qu'il va faire avant de le faire. Il est écrit en Rust et reprend l'idée d'un script batch de 2009, sans reprendre son comportement.

## État

- **Aucune version publiée.** Il n'y a ni installateur ni exécutable à télécharger : il faut compiler le code. Les tags `v0.x` marquent des étapes de développement.
- **Windows seulement.** Les tests tournent aussi sous Linux et macOS, mais ces systèmes ne sont pas encore pris en charge. Leur publication est prévue après la v1.0.
- **En français seulement** pour l'instant.
- La version actuelle, 0.3.1, a une ligne de commande et une fenêtre. La prochaine, la v0.4, doit ajouter le cache des navigateurs.

Zaki Cleaner est encore jeune. Gardez une sauvegarde de vos fichiers importants.

## Ce qu'il nettoie

Seulement des fichiers gardés depuis au moins 7 jours :

| Règle | Contenu |
| --- | --- |
| `temp.user` | Fichiers temporaires de l'utilisateur |
| `npm.cache` | Paquets gardés par npm |
| `nuget.http` | Réponses gardées par NuGet |
| `pip.http` | Téléchargements gardés par pip |
| `vscode.vsix` | Paquets d'extensions téléchargés par VS Code |

Il ne touche pas au registre, ne défragmente pas et n'optimise pas la mémoire.

## Garanties

Ce sont les règles que le code s'impose et que les tests vérifient. Elles ne remplacent pas une sauvegarde, et le logiciel est fourni sans garantie légale (voir la licence).

- **Analyser ne modifie aucun de vos fichiers.**
- **Rien n'est supprimé directement.** Un fichier est d'abord mis de côté, dans une quarantaine sur le même volume, après votre accord.
- **Une remise en place n'écrase jamais rien.** Si l'emplacement est occupé, le fichier reste en quarantaine.
- **Seule la quarantaine peut être vidée.** La suppression définitive ne porte que sur les fichiers montrés, après une confirmation à part. Un fichier changé entre-temps n'est pas supprimé.
- **Les liens symboliques et les jonctions ne sont pas suivis.** Les dossiers nettoyés sont fixés dans le code.
- **Aucun droit d'administrateur** n'est demandé.
- **Zaki n'envoie aucune donnée.** Il n'a ni télémétrie ni code réseau.

Mettre de côté ne libère pas de place : elle n'est rendue qu'à la suppression définitive. Celle-ci n'efface pas le contenu de façon sécurisée.

Le détail est dans la [conception](docs/design.md) et les [décisions](docs/adr/).

## Compiler sous Windows

Il faut [Rust](https://rustup.rs), avec les outils de compilation C++ de Visual Studio. `rustup` installe de lui-même la version fixée dans `rust-toolchain.toml` ; la version minimale est la 1.92. La fenêtre utilise aussi [WebView2](https://developer.microsoft.com/microsoft-edge/webview2/), déjà présent sous Windows 11.

```powershell
cargo build --release --locked -p zaki-cli -p zaki-desktop
```

Les deux programmes sont alors dans `target\release` : `zaki.exe` et `zaki-desktop.exe`.

Pour essayer la fenêtre sur des fichiers d'exemple, sans analyser les vôtres :

```powershell
cargo run --locked -p zaki-desktop --example demo
```

## Ligne de commande

| Commande | Effet |
| --- | --- |
| `zaki scan` | Montre ce qui serait proposé, sans rien modifier |
| `zaki clean [<règle>…]` | Met de côté, après la réponse « oui » |
| `zaki quarantine [<exécution>]` | Liste ce qui est de côté |
| `zaki restore <exécution> [<élément>…]` | Remet en place |
| `zaki purge <exécution> [<élément>…]` | Supprime **définitivement**, après la réponse « purger » |

## Le script de 2009

Il est gardé dans [`legacy/`](legacy/) pour l'histoire. **Ne l'exécutez jamais** : il détruit des données.

## Licence

Copyright 2026 Zakaria Smahi.

Distribué sous [licence Apache 2.0](LICENSE).
