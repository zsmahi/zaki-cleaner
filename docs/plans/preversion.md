# Zaki Cleaner : plan de la préversion pour testeurs connus

> **État : arrêt 0 passé le 27 décembre 2026.** Plan et cinq décisions acceptés ; `design.md` reçoit en plus la nouvelle feuille de route. Tâches 1 à 4 et 6 à 8 faites en local. **Arrêt 1 passé le 27 décembre 2026 :** accord pour envoyer `main`, puis, CI verte, lancer « Navigateurs » et « Préversion » une fois chacun. CI de `3472af4` verte sur les trois OS (52134181734) ; « Navigateurs » n° 5 (52137304446) et « Préversion » n° 1 (52137306361) verts, un seul lancement chacun. Ce premier ZIP a expiré sans être téléchargé. « Préversion » n° 2 (53122240801), relancée avec accord le 1er janvier 2027 sur le même commit, verte. Ce deuxième ZIP (`32DB65D8…01C69BD`) a réussi l'essai, mais son guide ne disait pas comment fermer Edge : il n'est pas transmis. Guide corrigé dans `6c66d15`, CI verte sur les trois OS (53140038041), « Préversion » n° 3 verte (53142237573). **ZIP à transmettre : SHA-256 `788D4A0B6C4CAEB36C96FBD034C96F8580386DF6300E16F70C6EEF6C9CC32A65`**, artefact supprimé de GitHub après téléchargement. **Arrêt 2 : essai dans Windows Sandbox réussi le 1er janvier 2027 avec ce ZIP. Arrêt 3 passé le même jour :** tag `v0.4.2` posé sur `6c66d15`. Reste la transmission, par l'utilisateur, puis l'arrêt 4.
>
> **Pour Claude :** exécuter tâche par tâche avec les skills `tdd` puis `code-review` (mattpocock-skills). Ces cases sont le seul suivi du projet.
>
> **Sur la machine de l'utilisateur :** mêmes interdits que dans les plans v0.4 et v0.4.1. L'utilisateur lance lui-même l'essai sur un Windows neuf (tâche 5).
>
> **Envois :** aucun sans accord, demandé à chaque fois.

> **Depuis le 1er janvier 2027 :** Firefox passe en **v0.5.1**, puis en **v0.5.2** le 2 janvier, après la v0.5 (`v0.5.md`). La v0.5 n'attend pas les retours. Une correction de la préversion part du tag `v0.4.2` et prend le numéro v0.4.3.

**But :** remettre à quelques personnes connues un ZIP qui démarre sur leur Windows, avec un guide d'une page, et recevoir leurs retours sans leurs données personnelles.

**Hors périmètre :** signature (SignPath, Certum), installeur, page Release, annonce publique, Firefox, Windows 10, nouvelles règles, mise à jour automatique.

## Ce qui a été vérifié pour écrire ce plan

| Constat | Comment |
| --- | --- |
| `zaki.exe` demande `VCRUNTIME140.dll`, qu'un Windows neuf n'a pas forcément. `zaki-desktop.exe` ne la demande pas : Tauri la lie déjà | Lecture des imports (`dumpbin`) |
| Avec `+crt-static`, aucun des deux programmes ne la demande. `zaki.exe` passe de 1,57 à 1,62 Mo | Constructions d'essai hors du dépôt. `zaki.exe` y affiche son aide ; la fenêtre n'a pas été ouverte |
| « github » vient de l'identifiant de l'application, faute de `bundle.publisher`. Avec ce réglage, la fenêtre affiche le bon éditeur | Même construction d'essai |
| `zaki.exe` n'a ni éditeur, ni nom, ni version | Propriétés du fichier |
| Le runner a déjà la DLL : Visual C++ 2022 y est installé | Liste officielle de l'image `windows-2025` |
| Un artefact de CI d'un dépôt public se télécharge par **toute personne connectée à GitHub**, jusqu'à son expiration | Documentation de GitHub |
| Windows Sandbox existe pour Windows 11 Pro et repart de zéro à chaque lancement. Il n'est pas activé sur la machine de l'utilisateur | Documentation de Microsoft, lecture locale |
| **Pas trouvé :** si Windows Sandbox contient WebView2 ou `VCRUNTIME140.dll` | La tâche 5 le vérifie d'abord |

## Décisions (acceptées le 27 décembre 2026)

| N° | Question | Proposition |
| --- | --- | --- |
| 1 | Numéro de version | **0.4.2 pour la préversion, Firefox passe en v0.4.3.** Les programmes changent, donc pas « 0.4.1 ». Garder v0.4.2 pour Firefox mettrait deux contenus sous un numéro |
| 2 | Éditeur affiché | **« Zakaria Smahi »**, déjà public dans le README. Sans signature, ce nom informe mais ne prouve rien |
| 3 | Éditeur de `zaki.exe` | **Ajouter `tauri-winres` 0.3.7 (MIT) à la construction de `zaki-cli`.** Déjà dans `Cargo.lock` par Tauri, mais c'est une nouvelle dépendance pour cette crate. Sans accord, `zaki.exe` reste sans propriétés et le guide le dit |
| 4 | Artefact visible | **L'accepter un jour au plus** : expiration à 1 jour, et l'utilisateur le supprime dès son téléchargement. Le code est public ; seul le ZIP circulerait trop tôt |
| 5 | Testeurs | **5 au plus pour commencer, sous Windows 11** |

## Tâches

### Tâche 1. Les deux programmes sans `VCRUNTIME140.dll`

**Fichier :** `.cargo/config.toml` (nouveau).

```toml
[target.x86_64-pc-windows-msvc]
rustflags = ["-C", "target-feature=+crt-static"]
```

- [x] Contrôle rouge d'abord (vu échouer sur l'ancien `zaki.exe` : « zaki.exe demande VCRUNTIME140.dll ») : un script de CI lit les imports de `zaki.exe` et échoue sur `VCRUNTIME`, `MSVCP` ou `CONCRT`.
- [x] Ajouter le réglage : le contrôle passe pour les deux programmes, en version `release`.
- [x] Tous les tests passent : ce réglage vaut aussi pour eux.

**Limite acceptée :** une faille de cette bibliothèque se corrige en reconstruisant Zaki, plus par Windows Update.

### Tâche 2. Éditeur, nom et version

- [x] `tauri.conf.json` : `"bundle": { "publisher": "Zakaria Smahi" }`. Aucun installeur n'est construit pour autant.
- [x] `zaki-cli/build.rs`, si la décision 3 est acceptée : éditeur, nom, version, sous Windows seulement.
- [x] Contrôle de CI : les propriétés des deux programmes ont l'éditeur et la version attendus.
- [x] Version 0.4.2 dans `Cargo.toml` et `Cargo.lock`.

### Tâche 3. Licences jointes

**Fichier :** `.github/scripts/licenses.ps1` (nouveau), à partir de `cargo metadata`. Aucun outil à installer.

- [x] `LICENCES-TIERS.txt` : nom, version, licence, adresse du code et texte de chaque paquet lié. Aujourd'hui, 202 paquets pour la fenêtre et 25 pour la commande, en partie les mêmes. Aucun sous GPL.
- [x] Les 5 paquets MPL-2.0 (`option-ext`, `selectors`, `cssparser`, `cssparser-macros`, `dtoa-short`) : dire où est leur code source.
- [x] Les 4 paquets sans texte de licence (`selectors`, `webview2-com`, `webview2-com-macros`, `webview2-com-sys`) : texte pris dans leur dépôt, gardé dans le nôtre.
- [x] Mention de Microsoft pour le chargeur WebView2, et licences de la bibliothèque standard de Rust, fournies avec Rust.
- [x] Vérifier les conditions de Microsoft pour la bibliothèque C liée à la tâche 1. **Doute accepté par l'utilisateur le 27 décembre 2026, pour cette préversion seulement :** la liste des fichiers distribuables de Visual Studio 2022 ne parle pas de la liaison statique, et la question posée sur le forum de Microsoft est restée sans réponse officielle. Les fenêtres Tauri sont déjà liées ainsi. **À trancher avant la v1.0.**
- [x] Le script échoue si un paquet n'a ni texte ni licence connue.

### Tâche 4. Le ZIP, construit par la CI

**Fichier :** `.github/workflows/preview.yml` (nouveau), lancé à la main seulement, avec un jeton en lecture seule.

Contenu exact de `zaki-cleaner-0.4.2-preversion.zip` :

```text
zaki-desktop.exe
zaki.exe
LISEZ-MOI.txt
LICENSE.txt
LICENCES-TIERS.txt
LICENCES-RUST.html
```

`LICENCES-RUST.html` : licences de la bibliothèque standard, telles que Rust les fournit.

- [x] Construction `--release --locked`, puis contrôles des tâches 1 à 3.
- [x] Le ZIP est extrait, et ce sont **ces programmes-là** qui passent `window-windows.ps1` et `e2e-windows.ps1`. La CI actuelle n'essaie que des versions `debug`.
- [x] SHA-256 du ZIP et numéro du commit affichés dans le résumé du travail.
- [x] Dépôt par `actions/upload-artifact`, version fixée, avec `archive: false` pour que le ZIP ne soit pas emballé une seconde fois, et `retention-days: 1`.
- [x] Construit par la CI et non sur la machine de l'utilisateur : les programmes contiennent des chemins de construction, qui seront ceux du runner.

**Transmission, par l'utilisateur :**

1. Télécharger le ZIP, comparer son empreinte à celle du résumé, supprimer l'artefact.
2. L'envoyer par un moyen, et l'empreinte par un **autre** : courriel et téléphone, par exemple. Dans le même message, une copie modifiée pourrait venir avec sa propre empreinte.
3. Certaines messageries refusent un ZIP contenant un programme : utiliser alors un lien privé.

### Tâche 5. Prouver le démarrage sur un Windows neuf

La CI ne peut pas le prouver : le runner a déjà la DLL. Lire les imports (tâche 1) est un bon garde-fou, mais ne voit pas une DLL chargée en cours de route. La preuve se fait dans **Windows Sandbox**, sur le ZIP exact qui sera transmis.

**Préparation, par l'utilisateur :** activer « Bac à sable Windows » dans les fonctionnalités de Windows (droits d'administrateur, redémarrage possible). Mettre dans `D:\git\Work\zaki-cleaner-kit\target\zaki-essai` le ZIP et un `zaki.exe` construit avant la tâche 1, renommé `ancien-zaki.exe`. Ouvrir ce fichier `.wsb` :

```xml
<Configuration>
  <Networking>Disable</Networking>
  <MappedFolders>
    <MappedFolder>
      <HostFolder>D:\git\Work\zaki-cleaner-kit\target\zaki-essai</HostFolder>
      <SandboxFolder>C:\essai</SandboxFolder>
      <ReadOnly>true</ReadOnly>
    </MappedFolder>
  </MappedFolders>
</Configuration>
```

| N° | Dans le bac à sable | Attendu |
| --- | --- | --- |
| 1 | `Test-Path C:\Windows\System32\vcruntime140.dll` | `False`. Sinon ce Windows n'est pas « neuf » : l'essai ne prouve rien |
| 2 | Lancer `ancien-zaki.exe` | **Échec**, DLL manquante. C'est le témoin : sans cet échec, la suite ne prouve rien |
| 3 | `Get-FileHash` du ZIP, puis l'extraire dans `C:\Zaki` | L'empreinte de la CI |
| 4 | `C:\Zaki\zaki.exe` sans argument, puis `$LASTEXITCODE` | L'aide, code 2 |
| 5 | `C:\Zaki\zaki.exe quarantine` | « La quarantaine est vide. », code 0 |
| 6 | Double-clic sur `zaki-desktop.exe` | L'accueil, avec le bouton « Analyser » |
| 7 | Refaire la ligne 1 | Toujours `False` |

- [x] Les sept lignes, et le résultat noté ici. Essai fait le 1er janvier 2027 par Claude, à la demande de l'utilisateur, avec un script qui refuse de tourner hors du bac à sable :
  - Windows 11 24H2 (26100.10253), sans réseau ; WebView2 159.0.4402.78 déjà présent.
  - Lignes 1 et 7 : `vcruntime140.dll` absente, avant et après.
  - Ligne 2 : l'ancien `zaki.exe` échoue, code `0xC0000135` (DLL introuvable). Le témoin est valable.
  - Ligne 3 : empreinte `32DB65D8…01C69BD`, celle du deuxième ZIP.
  - Lignes 4 et 5 : aide et code 2 ; « La quarantaine est vide. » et code 0.
  - Ligne 6 : accueil affiché avec « Analyser », vu aussi sur une capture. Lancé par le script, pas par un double-clic.
  - Pas prouvé : un Windows sans WebView2, et un compte sans droits d'administrateur.
- [x] Facultatif, puis fermer : suivre le guide avec l'Edge du bac à sable. Aucune donnée personnelle ne s'y trouve. Fait le 1er janvier 2027 par un script, avec le ZIP `32DB65D8…01C69BD`, Edge 159.0.4402.78 et un petit site local :
  - Premier essai : 29 fichiers (9,5 Mo) mis de côté, tous dans `Cache` et `Code Cache`, puis remis en place. Les 297 fichiers du profil ont alors la même empreinte qu'avant. Edge rouvert : site toujours connecté, favori et historique présents, cache réutilisé.
  - Deuxième essai : Edge rouvert refait son cache, site toujours connecté, favori présent. La remise en place est refusée avec le bon message, et les 29 fichiers restent de côté.
  - **Obstacle :** fenêtre fermée, Edge reste ouvert en fond (`--no-startup-window`), et Zaki refuse alors son cache. C'est voulu, mais ni le guide ni le message ne disent comment le quitter. Le script a arrêté ces programmes de force. Réglage d'Edge coupé par une stratégie (`StartupBoostEnabled` à 0), plus rien ne reste en fond. Dans les textes français d'Edge, il s'appelle « Démarrage rapide ». **Guide corrigé le même jour**, à la demande de l'utilisateur : il dit de couper ce réglage. Vérifié à l'écran dans un bac à sable neuf : la recherche des paramètres d'Edge le trouve ; activé, 5 programmes restent après la fermeture ; coupé, aucun, même après avoir rouvert Edge. Le ZIP `32DB65D8…01C69BD` ne sera donc pas transmis : un nouveau le remplace, avec un nouvel essai.
  - **Petit défaut, sans danger :** une fois, « Analyser » pressé par le script dès l'ouverture est revenu à l'accueil sans analyse. Cause probable, lue dans `app.js` : l'accueil du démarrage arrive après le clic et annule l'analyse. Pas revu en cinq autres lancements. À corriger dans une prochaine version.
  - Pas essayé : les onglets, « Supprimer définitivement », quelques jours d'usage.
- [x] Nouvel essai avec le ZIP `788D4A0B…9CC32A65`, le 1er janvier 2027, dans un bac à sable neuf. Les sept lignes donnent le même résultat. Le guide corrigé est ensuite suivi avec Edge : « Démarrage rapide » coupé à l'écran, Edge se ferme à chaque fois sans rien laisser en fond, sans aide du script. Premier essai : 29 fichiers mis de côté puis remis, les 300 fichiers du profil identiques. Deuxième essai : même résultat que plus haut.

**Si WebView2 manque :** la fenêtre doit afficher son message en français. Cela prouve que le programme démarre, pas que l'accueil s'affiche. Relancer alors le bac à sable avec le réseau, installer WebView2 depuis le site de Microsoft, puis refaire les lignes 1 et 6.

**Si la ligne 1 ou 2 échoue :** machine virtuelle Hyper-V avec l'image officielle de Windows 11, même tableau.

**Ce que cet essai ne prouve pas :** l'avertissement SmartScreen (le fichier ne vient pas d'Internet), Smart App Control, et un compte sans droits d'administrateur.

### Tâche 6. Ce qu'un testeur peut envoyer

Lu dans le code le 27 décembre 2026, aucune commande lancée sur les vrais caches :

| Sortie | Contient | Envoyer ? |
| --- | --- | --- |
| `zaki` sans argument | L'aide seulement | Oui, sans intérêt |
| `zaki scan` | Des totaux, mais aussi le chemin complet de chaque cache absent ou écarté, et jusqu'à 3 exemples par problème. **Un seul navigateur absent suffit à montrer le nom de compte** | **Non** |
| `zaki scan --json` | Le chemin de chaque fichier trouvé | **Non** |
| `zaki clean` | Les chemins des fichiers ou des dossiers, et celui de la quarantaine dès qu'un fichier est déplacé | **Non** |
| `zaki quarantine` | Des totaux par règle, mais des chemins au moindre problème | **Non** |
| `zaki quarantine <n>`, `restore`, `purge` | Des chemins, sauf dans certains résumés | **Non** |
| Fenêtre : accueil, résultats, confirmation | Noms, tailles, nombre de profils ; pas de chemin tant que les éléments non vérifiés sont repliés, sauf dans un message d'erreur (par exemple une quarantaine refusée, dès l'accueil) | Recopier les chiffres |
| Fenêtre : « Mis de côté », rapports, refus, suppression, listes | Des chemins, toujours ou en cas de problème | **Non** |
| Journal, dans `%LOCALAPPDATA%\ZakiCleaner` | Tous les chemins. **Ils semblent chiffrés, mais sont seulement écrits en hexadécimal : n'importe qui peut les relire** | **Jamais** |

Trois fuites hors de Zaki : l'invite `PS C:\Users\<nom>>` d'un terminal copié, une capture d'écran qui montre le bureau, et `winver`, qui affiche le titulaire de Windows.

**Règle retenue : rien ne se copie ni ne se joint. Le testeur recopie à la main quelques réponses** (guide ci-dessous). Aucun code à écrire, et rien à masquer qui puisse être oublié. Une commande de diagnostic sans chemins ne se justifie que si ces réponses ne suffisent pas.

- [x] Relire ce tableau sur le code final, juste avant l'envoi du guide. Fait le 1er janvier 2027 sur `3472af4` : code des cinq commandes relu, aucune ligne à changer. Dans la démonstration, accueil, résultats et confirmation n'ont montré aucun chemin.

### Tâche 7. Guide du testeur

**Fichier :** `docs/testeur.txt`, livré sous le nom `LISEZ-MOI.txt`. Une page.

Le texte est dans [`docs/testeur.txt`](../testeur.txt).

- [x] Suivre le guide dans la démonstration (fichiers d'exemple) : chaque bouton cité existe sous ce nom. Fait le 1er janvier 2027 avec Edge seul coché, étapes 2 à 4 : 50 fichiers mis de côté, puis 50 remis en place, et l'entrée quitte la page « Mis de côté ». « Supprimer définitivement… » vu, jamais pressé.
- [x] Imprimé, il tient sur une page : 54 lignes, aucune coupée, pour 54, donc sans marge sur une page A4 du Bloc-notes (Consolas 11, marges de 20 et 25 mm). Calculé, pas imprimé.

### Tâche 8. README et documents

- [x] README, « Garanties ». Le texte actuel, « **Zaki n'envoie aucune donnée.** Il n'a ni télémétrie ni code réseau. », devient :

  > **Zaki n'envoie lui-même aucune donnée.** Il n'a ni télémétrie ni code réseau. La fenêtre utilise WebView2, un composant de Microsoft, qui peut lui envoyer des données de diagnostic selon vos réglages Windows (Confidentialité et sécurité, Diagnostics et commentaires). La ligne de commande ne l'utilise pas.

- [x] README, « État » : version 0.4.2, Firefox en v0.4.3. « Aucune version publiée » reste vrai.
- [x] Le même point sur WebView2 dans l'ADR 0008, s'il y manque.
- [x] Firefox en v0.4.3 : ADR 0009 et 0010, plan v0.4.1, `CLAUDE.md` (plan en cours).
- [x] `design.md`, après accord.

## Changement de `design.md`

Fait, avec la feuille de route demandée par l'utilisateur le 27 décembre 2026 : étapes v0.4.2 à v1.2, paragraphe sur la préversion, numéros de Firefox, de Safari et de la quarantaine entre volumes, et phrase sur l'assistant privilégié (« jusqu'à la v0.8 »).

## Arrêts

- **ARRÊT 0 : ce plan**, ses cinq décisions, le texte du guide et le changement de `design.md`.
- **ARRÊT 1 : relecture et chiffres**, tâches 1 à 4 et 6 à 8 faites en local. Accord avant l'envoi de `main`, puis, CI verte, avant de lancer « Navigateurs » une fois (la tâche 1 change la construction de `zaki.exe`) et `preview.yml` une fois.
- **ARRÊT 2 : essai de l'utilisateur dans Windows Sandbox** (tâche 5), sur le ZIP de la CI. Un échec revient aux tâches 1 à 4, avec un nouveau ZIP et une nouvelle empreinte.
- **ARRÊT 3 : accord avant le tag `v0.4.2`**, posé sur le commit exact du ZIP, pour que chaque testeur puisse en trouver le code source. Ensuite seulement, l'utilisateur transmet le ZIP.
- **ARRÊT 4 : bilan des retours**, avant tout élargissement.

**On arrête la préversion**, et l'utilisateur prévient chaque testeur, si un fichier est perdu, si autre chose qu'un cache est touché, ou si une remise en place faite avant de rouvrir le navigateur échoue sans raison donnée.

## Risques

| Risque | Réponse |
| --- | --- |
| Perte de données chez un testeur | Un seul navigateur d'abord, remise en place essayée avant tout, aucune suppression avant une semaine |
| Seul Edge a été essayé sur une vraie machine ; les autres navigateurs, sur des runners | Le dire aux testeurs en transmettant le ZIP |
| Windows ou un antivirus bloque le programme | Le testeur s'arrête. Aucune protection n'est désactivée. À noter pour décider plus tard de la signature |
| Le ZIP circule plus loin | Artefact supprimé, demande écrite dans le guide. Rien ne l'empêche vraiment |
| Un testeur envoie quand même un chemin ou une capture | Supprimer le message, ne rien recopier dans le dépôt |

## Sources

- [Bibliothèques Visual C++ à redistribuer](https://learn.microsoft.com/en-us/cpp/windows/determining-which-dlls-to-redistribute)
- [Windows Sandbox](https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/) et [son fichier de réglages](https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-configure-using-wsb-file)
- [Contenu du runner Windows](https://github.com/actions/runner-images/blob/main/images/windows/Windows2025-Readme.md)
- [Qui peut télécharger un artefact](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/download-workflow-artifacts) et [`upload-artifact`](https://github.com/actions/upload-artifact)
- [Données envoyées par WebView2](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/data-privacy)
