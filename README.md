# Zaki Cleaner

*In English: Zaki Cleaner is a free PC cleanup tool that shows everything it is about to do before doing it. It moves files aside, where you can put them back, and only deletes them permanently when you ask. The window and the command line speak French and English; this documentation is in French. No version has been released yet: you have to build it from source.*

Un outil de nettoyage de PC, libre, qui montre tout ce qu'il va faire avant de le faire. Il est écrit en Rust et reprend l'idée d'un script batch de 2009, sans reprendre son comportement.

## État

- **Aucune version publiée.** Il n'y a ni installateur ni exécutable à télécharger : il faut compiler le code. Les tags `v0.x` marquent des étapes de développement.
- **Windows seulement.** Les tests tournent aussi sous Linux et macOS, mais ces systèmes ne sont pas encore pris en charge. Leur publication est prévue après la v1.0.
- **En français et en anglais**, selon la langue de Windows. Elle se change en bas à gauche de la fenêtre, ou avec `zaki --lang fr` et `zaki --lang en`. La documentation est en français.
- La version actuelle, 0.5.0, a une ligne de commande et une fenêtre. Elle nettoie le cache de cinq navigateurs, rappelle ce qui est de côté depuis 7 jours, montre l'historique et prépare un rapport de problème sans nom ni chemin, que vous copiez vous-même. La v0.5.1, en préparation, ajoute les modèles d'IA. Firefox est prévu pour la v0.5.2, seulement si les essais le prouvent sûr.

Zaki Cleaner est encore jeune. Gardez une sauvegarde de vos fichiers importants.

## Ce qu'il nettoie

Douze catégories, une règle chacune. Pour ces cinq-là, seulement des fichiers gardés depuis au moins 7 jours :

| Règle | Contenu |
| --- | --- |
| `temp.user` | Fichiers temporaires de l'utilisateur |
| `npm.cache` | Paquets gardés par npm |
| `nuget.http` | Réponses gardées par NuGet |
| `pip.http` | Téléchargements gardés par pip |
| `vscode.vsix` | Paquets d'extensions téléchargés par VS Code |

Pour les navigateurs, tout le cache de chaque profil, même récent :

| Règle | Navigateur |
| --- | --- |
| `chrome.cache` | Google Chrome |
| `edge.cache` | Microsoft Edge |
| `brave.cache` | Brave |
| `opera.cache` | Opera |
| `vivaldi.cache` | Vivaldi |

- **Ce qui est pris** : les dossiers `Cache` et `Code Cache`, c'est-à-dire des copies de pages, d'images et de scripts que le navigateur refait seul. Les sites sont plus lents à la première visite.
- **Ce qui n'est jamais pris** : mots de passe, cookies, favoris, historique, sessions et données de site.
- **Le navigateur doit être fermé**, même sans fenêtre visible. Sinon, son cache reste à sa place et Zaki le dit. Une version Beta ouverte compte aussi, car son programme a le même nom.
- **Un cache ne revient que s'il est encore entier**, et en général avant de rouvrir le navigateur, qui le refait aussitôt. Si la remise s'arrête en route, la même commande la termine, sauf si le navigateur a déjà refait son cache.
- **Pour trouver les profils**, Zaki lit le fichier `Local State` du navigateur. Il n'en garde que les noms de dossiers.
- **Laissés** : les versions Beta, Dev et Canary, et un cache déplacé par un réglage ou une option de lancement.

Pour les modèles d'IA (v0.5.1), seulement des fichiers téléchargés depuis au moins 7 jours :

| Règle | Contenu |
| --- | --- |
| `huggingface.models` | Modèles téléchargés par Hugging Face |
| `whisper.models` | Modèles de transcription téléchargés par Whisper |

- **Jamais pris d'avance** : décochés dans la fenêtre, et à nommer en ligne de commande (`zaki clean whisper.models`).
- **Ils se retéléchargent** au prochain usage, parfois plusieurs Go. Hors ligne, le programme échoue ; un modèle retiré du site ne revient pas.
- **Whisper** : seulement ses modèles officiels. Un autre fichier `.pt` reste à sa place.
- **L'âge compte depuis le téléchargement** : un modèle utilisé hier peut être proposé.
- **Hugging Face sans liens symboliques** (réglage courant sous Windows sans mode développeur) : ses fichiers sont rangés autrement, et Zaki ne les prend pas.

Il ne touche pas au registre, ne défragmente pas et n'optimise pas la mémoire.

## Garanties

Ce sont les règles que le code s'impose et que les tests vérifient. Elles ne remplacent pas une sauvegarde, et le logiciel est fourni sans garantie légale (voir la licence).

- **Analyser ne modifie aucun de vos fichiers.**
- **Rien n'est supprimé directement.** Un fichier est d'abord mis de côté, dans une quarantaine sur le même volume, après votre accord.
- **Une remise en place n'écrase jamais rien.** Si l'emplacement est occupé, le fichier reste en quarantaine.
- **Seule la quarantaine peut être vidée.** La suppression définitive ne porte que sur les fichiers montrés, après une confirmation à part. Un fichier changé entre-temps n'est pas supprimé.
- **Les liens symboliques et les jonctions ne sont pas suivis.** Les dossiers nettoyés sont fixés dans le code, sauf le nom d'un profil de navigateur, contrôlé avant usage.
- **Aucun droit d'administrateur** n'est demandé.
- **Zaki n'envoie lui-même aucune donnée.** Il n'a ni télémétrie ni code réseau. La fenêtre utilise WebView2, un composant de Microsoft, qui peut lui envoyer des données de diagnostic selon vos réglages Windows (Confidentialité et sécurité, Diagnostics et commentaires). La ligne de commande ne l'utilise pas.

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
| `zaki clean [<règle>…]` | Met de côté, après la réponse « oui » (`yes` en anglais) ; sans nom de règle, toutes, navigateurs compris, sauf les modèles d'IA |
| `zaki quarantine [<exécution>]` | Liste ce qui est de côté |
| `zaki restore <exécution> [<élément>…]` | Remet en place |
| `zaki purge <exécution> [<élément>…]` | Supprime **définitivement**, après la réponse « purger » (`delete` en anglais) |

## Le script de 2009

Il est gardé dans [`legacy/`](legacy/) pour l'histoire. **Ne l'exécutez jamais** : il détruit des données.

## Licence

Copyright 2026 Zakaria Smahi.

Distribué sous [licence Apache 2.0](LICENSE).
