# Ori — copilote IA local

Application desktop (Tauri v2 + Rust) qui parle à Ollama en local. Elle tourne dans la barre d'état système et répond via un raccourci global (`Ctrl+Alt+Espace`) qui capture le texte sélectionné.

## Installation en une commande

**Windows 11** (PowerShell, dans le dossier du projet) :

```powershell
powershell -ExecutionPolicy Bypass -File scripts\install.ps1
```

**Linux** (Arch / EndeavourOS, Debian / Ubuntu / Kali) :

```bash
bash scripts/install.sh
```

Les scripts installent Rust, Node.js, les dépendances système, Ollama et les modèles de `config/models.json`, puis compilent le binaire release (`ori.exe` ou `ori`). Ils proposent ensuite un lancement au démarrage de la session.

## Lancer en développement

```bash
npm install
npm run icon          # génère les icônes à partir de assets/ori.svg (à faire une fois)
npm run tauri dev
```

Les modèles doivent être présents :

```bash
ollama pull qwen2.5:3b
ollama pull qwen2.5-coder:7b
ollama pull qwen2.5-coder:14b
ollama pull qwen2.5vl:7b     # modèle vision, pour les images jointes
```

Les modèles texte sont listés dans `config/models.json`. Le modèle vision se règle via `vision_model` dans `settings.json`.

## Configuration

- **Modèles par niveau** : `config/models.json` (valeurs par défaut, lues à la compilation).
- **Réglages utilisateur** : `settings.json` dans le dossier de configuration de l'app
  - Windows : `%APPDATA%\com.hydrav.ori\settings.json`
  - Linux : `~/.config/com.hydrav.ori/settings.json`

  Ce fichier prime sur les valeurs par défaut. Pour changer un modèle, édite-le puis redémarre Ori.

## Routage des niveaux

| Niveau | Quand (en Auto) | Modèle par défaut |
|---|---|---|
| Rapide | requête courte (moins de 15 mots), sans contexte | `qwen2.5:3b` |
| Moyen | contexte sélectionné, ou requête longue | `qwen2.5-coder:7b` |
| Complexe | mots-clés de projet (`crée`, `génère`, `projet`, `dossier`, `architecture`, `fichier`) | `qwen2.5-coder:14b` |
| Vision | au moins une image jointe | `qwen2.5vl:7b` |

- Dans un projet actif, une demande sur des fichiers ou du code (`fichier`, `bug`, `fonction`, un nom de fichier comme `main.py`…) ne descend jamais sous Moyen, en mode Auto.
- Le niveau Rapide n'a pas accès aux outils fichiers ni à l'arborescence du projet : le petit modèle ne touche jamais aux fichiers.
- Le sélecteur en haut de la fenêtre principale force un niveau. « Auto » rétablit le routage.
- Un message avec image part toujours sur le modèle vision, sans outils.

## Mascotte

Ori est rendu en SVG à partir de `src/mascot/ori.json` (format Open Bot Avatar : forme du corps et position des yeux).

- Couleur du corps selon le niveau : Rapide vert, Moyen bleu, Complexe ambre, Vision violet, erreur rouge.
- États : `idle` (respiration), `listening` (tu écris ou tu joins un fichier, ou une validation est en attente), `thinking` (le modèle réfléchit ou utilise un outil), `speaking` (la réponse s'écrit), `happy` (2 s après une réponse), `error`.
- Les yeux suivent le curseur et clignent toutes les 2,5 à 5 s.

## Projets et outils fichiers

- Sélecteur de projet dans la barre supérieure : « + Ajouter un dossier… » ouvre la boîte de dialogue native. Le projet actif est mémorisé dans `settings.json`.
- L'arborescence du projet est fournie au modèle, fichiers cachés inclus (`.gitignore`, `.env.example`…). Sont exclus : `.git`, `node_modules`, `target`, `dist`.
- Outils exposés au modèle : `list_files`, `read_file`, `search_files` (lecture libre dans le projet) et `write_file`.
- Chaque écriture affiche un diff compact (lignes ajoutées et supprimées) et attend ton accord : « Autoriser » ou « Refuser ». Sans réponse au bout de 5 min, elle est refusée. Rien n'est créé avant ton accord.
- Sandbox : chemins absolus, `..` et `.git` refusés ; liens symboliques résolus et vérifiés pour rester dans le projet.
- Si un modèle écrit l'appel d'outil en texte brut au lieu de l'appeler proprement, Ori le reconnaît, l'exécute, et masque le JSON dans la conversation.

## Pièces jointes

- Bouton 📎 (ou glisser-déposer sur la fenêtre) : les fichiers apparaissent en puces au-dessus de la zone de saisie, avec une croix pour les retirer.
- Texte et code : le contenu est joint au message (200 Ko maximum).
- PDF : le texte est extrait et joint (60 000 caractères maximum). Un PDF scanné sans couche de texte est refusé.
- Images (PNG, JPEG, WebP) : envoyées au modèle vision (8 Mo maximum).
- Les pièces jointes ne sont envoyées qu'avec le message où elles ont été ajoutées.

## Tester les étapes 2 et 3

1. Ollama est en ligne : la pastille en haut à gauche est verte.
2. Pose « Qu'est-ce qu'une closure ? » : la réponse est en streaming, avec l'étiquette « Rapide · qwen2.5:3b ».
3. Sélectionne un bloc de code dans un éditeur, appuie sur `Ctrl+Alt+Espace`, puis écris « explique ce code » : le badge indique le contexte, et la réponse est « Moyen ».
4. Écris « Crée un projet avec un dossier src et un fichier main.py » : la réponse part en « Complexe ».
5. Ajoute un projet, puis demande « Liste les fichiers du projet » : une puce d'outil apparaît, et la réponse s'appuie sur la liste réelle.
6. Demande « Crée un fichier notes.txt avec trois idées » : une carte de validation s'affiche avec le diff. Refuse une fois, accepte une fois.
7. Joins un PDF, puis pose « résume ce document » : la réponse s'appuie sur le texte extrait.
8. Joins une capture d'écran (après `ollama pull qwen2.5vl:7b`) et pose « que vois-tu ? ».
9. Dans la fenêtre rapide, clique sur « Ouvrir dans l'application complète » : la conversation s'ouvre dans la fenêtre principale.
10. `Échap` masque la fenêtre vers la barre d'état. Un clic gauche sur l'icône la ré-affiche.
11. Arrête Ollama et envoie un message : la mascotte passe en état d'erreur, avec le message explicatif.

## Limites actuelles

- Pas encore de sauvegarde ni de synchronisation des conversations (étape 4, Firebase).
- Pas d'annulation de génération en cours.
- Pas d'écran de réglages : les modèles, le modèle vision et les projets se règlent via `settings.json` ou la barre supérieure.
- Les petits modèles gèrent mal les outils ; le niveau Rapide n'en a pas, et un modèle Moyen peut encore écrire un appel d'outil de travers.
- Les tours avec image n'ont pas d'outils fichiers.
- L'extraction PDF couvre le texte simple ; les mises en page complexes, tableaux et scans sont imparfaits.
- Code non compilé dans l'environnement de génération : première compilation à valider (`npm run tauri dev`).
