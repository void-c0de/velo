# Velo – Hinweise für ChatGPT/Codex und andere Agenten

**Lies zuerst `CLAUDE.md`.** Dort stehen Arbeitsregeln, Prüfbefehle, Aufbau, Entscheidungen und offene Aufgaben. Alles dort gilt auch für dich. Halte den Stand dort aktuell, nicht hier.

## Ordner
`target/` (Build), `dist/` (Erweiterung, Installer) und `schluessel/` sind nicht im Git. `schluessel/` nie löschen oder committen, kein `git clean -x`.

## Updates veröffentlichen
Ein Push auf `main` löst kein Update aus, Velo findet nur GitHub-Releases. Wenn eine Funktion fertig und committet ist:
```
python tools/publish_release.py <X.Y.Z> "<Neuerungen>"
```
