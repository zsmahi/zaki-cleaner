# Documentation du domaine

Comment les skills d'ingénierie lisent la documentation du domaine de ce dépôt (mono-contexte).

## Avant d'explorer, lire

- **`GLOSSARY.md`** à la racine du dépôt.
- **`docs/adr/`** : les ADR qui touchent la zone où l'on va travailler.

Si ces fichiers n'existent pas, **continuer sans rien dire**. Ne pas signaler leur absence ni proposer de les créer d'avance. Le skill `/domain-modeling` les crée au fil de l'eau, quand un terme ou une décision est réellement tranché.

## Structure

```
/
├── GLOSSARY.md
├── docs/adr/
│   ├── 0001-<decision>.md
│   └── 0002-<decision>.md
└── crates/
```

## Employer le vocabulaire du glossaire

Quand une sortie nomme un concept du domaine (titre de ticket, proposition de refactorisation, hypothèse, nom de test), employer le terme défini dans `GLOSSARY.md`. Ne pas glisser vers des synonymes que le glossaire écarte.

Si le concept n'est pas encore dans le glossaire, c'est un signal : soit on invente un vocabulaire que le projet n'utilise pas (à reconsidérer), soit il y a un vrai manque (à noter pour `/domain-modeling`).

## Signaler les conflits avec un ADR

Si une sortie contredit un ADR existant, le dire explicitement plutôt que de passer outre en silence :

> _Contredit l'ADR-0007 (…), mais mérite d'être rouvert parce que…_
