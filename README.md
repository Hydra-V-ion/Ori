# Ori

Ori est un petit assistant qui tourne sur ton ordinateur. Il répond à tes questions, lit ce que tu copies et peut travailler dans un dossier de ton choix. Tout reste en local : rien ne quitte ta machine.

## Installation en 3 étapes

### 1. Installe Ollama

Ollama est le moteur qui fait tourner l'intelligence artificielle sur ton ordinateur. Il se lance ensuite tout seul en arrière-plan.

1. Ouvre [ollama.com/download](https://ollama.com/download).
2. Télécharge la version pour ton système (Windows ou Linux) et installe-la comme n'importe quel logiciel.

### 2. Télécharge Ori

1. Ouvre la page **Releases** du projet : `https://github.com/VOTRE-COMPTE/ori/releases` (remplace par l'adresse réelle du dépôt).
2. Télécharge le fichier de ton système :
   - **Windows** : `Ori_x.y.z_x64-setup.exe` (ou le `.msi`).
   - **Linux** : le fichier `.AppImage` ou `.deb`.
3. Installe-le ou lance-le. L'installeur fait environ quelques mégaoctets (taille à confirmer à la première version publiée).

Windows peut afficher un avertissement « Éditeur inconnu » car l'installeur n'est pas signé. Choisis « Informations complémentaires », puis « Exécuter quand même ».

### 3. Lance Ori et télécharge les modèles

1. Ouvre Ori. Au premier lancement, il vérifie qu'Ollama est présent.
   - Si Ollama manque, un bouton t'envoie vers la page de téléchargement. Clique ensuite sur **Réessayer**.
   - Si les modèles manquent, clique sur **Télécharger les modèles (6,7 Go)**. Une barre de progression s'affiche. Ce téléchargement n'a lieu qu'une fois.
2. Quand la barre disparaît, Ori est prêt.

## Utiliser Ori

- **Ctrl + Alt + Espace** : ouvre la fenêtre rapide, où que tu sois. Tape ta question et appuie sur Entrée.
- **Ton presse-papiers** : copie un texte, puis demande à Ori de l'expliquer ou de le corriger.
- **Les niveaux** (en haut de la fenêtre) :
  - *Auto* choisit seul : le modèle rapide pour les questions simples, le modèle plus fort pour le reste.
  - *Rapide* et *Moyen* te laissent décider.
- **Un dossier de travail** : choisis un projet dans la liste en haut. Ori peut alors lire, créer et modifier des fichiers de ce dossier uniquement. Les suppressions demandent toujours ta validation, et chaque modification peut être annulée.
- **Pièces jointes** : le trombone accepte les fichiers texte, les PDF et les images (ces dernières utilisent un modèle de vision, à télécharger seulement si tu en joins une).

## Autres fonctions

- **Mascotte flottante** : Ori reste visible en bas à droite de l'écran. Clic : ouvre la conversation. Clic droit : menu rapide. Glisser : déplace-la. Elle se désactive dans Paramètres.
- **Actions rapides** : Expliquer, Debug, Refactorer, Documenter, Résumer, au-dessus de la zone de saisie. Elles utilisent le texte copié, les fichiers joints ou le projet actif.
- **Commandes dans un projet** : Ori peut lancer `cargo`, `npm`, `git status` et autres commandes dans le dossier du projet. Les commandes sensibles (suppressions, `git reset --hard`, commandes hors liste) demandent ta validation. Tu peux désactiver cette confirmation dans Paramètres.
- **Fournisseurs cloud (optionnel)** : Paramètres → Fournisseur, puis Gemini ou Claude avec ta clé API. Ollama reste le choix par défaut, gratuit et local.

> **Attention** : avec Gemini ou Claude, ce que tu envoies (messages, texte copié, fichiers lus dans le projet) quitte ta machine et est traité par le fournisseur choisi. Les images restent toujours en local. Ta clé est enregistrée dans le fichier de réglages de ton compte Ori, en clair.

## En cas de problème

- **« Ollama hors ligne »** : vérifie qu'Ollama est installé, puis relance Ori ou clique sur Réessayer.
- **Réponses lentes** : le modèle se charge à la première question. Les suivantes sont plus rapides.

## Pour les développeurs

Le code source, les scripts d'installation (`scripts/install.ps1`, `scripts/install.sh`) et la configuration des modèles (`config/models.json`) sont dans le dépôt. Le build de release est lancé par `.github/workflows/release.yml` à chaque tag `v*`.
