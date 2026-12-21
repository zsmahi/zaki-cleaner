# Démarrage

1. Décompresser ce kit dans le dossier vide, puis copier le script dans `legacy/` sous le nom `zaki-cleaner-2009.bat.txt` (l'extension `.txt` évite un double-clic).
2. Vérifier les outils : `git`, `rustup` (Rust stable), Claude Code. Puis `git init`.
3. Installer le skill de pilotage :
   `claude plugin install mattpocock-skills@claude-plugins-official`
4. Lancer `claude`, puis `/setup-matt-pocock-skills` (suivi des tickets : fichiers Markdown locaux).
5. Coller ce prompt :

> Lis CLAUDE.md, docs/design.md et docs/plans/v0.1.md. Signale-moi les incohérences ou les risques avant de coder. Ensuite, implémente la tâche 1 uniquement, montre-moi la sortie des tests, et attends ma validation.

## Plus tard (v0.3, interface Tauri + React)

    /plugin install frontend-design@claude-plugins-official
    /plugin marketplace add pbakaus/impeccable

puis installer Impeccable depuis `/plugin`.
