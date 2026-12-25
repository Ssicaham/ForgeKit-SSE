# How to help

## Testing in the game
This is the most useful thing you can do. Make something small on a copy of a mod and tell us what worked and what did not:
- a door that leads somewhere and back, and whether a follower goes through it;
- an NPC walking on a new or edited navmesh;
- a hill and a texture across the border of two cells;
- a simple quest with dialogue and a script on an item;
- a generated face, a packed archive, distant terrain.

## Bug reports
Say what you did, what you expected and what happened. Attach `forgekit.log` and `crash.log` from `%APPDATA%\ForgeKit` after looking through them: they contain paths from your computer. Do not attach files of the game or of other people's mods.

## Translations
All interface texts are in `crates/fk-lang/en.txt`: the Russian text, a tab, the translation. A missing line stops the build, so nothing can be forgotten. Another language needs a table of the same kind and an entry in `crates/fk-lang/src/lib.rs`; open an issue first and we will prepare the place for it.

## Code
- `cargo test` must pass. `FORGEKIT_CORPUS=<folder with mods> cargo test` also re-saves real plugins and compares them.
- Every edit goes through `Session` and must be undoable; the window never waits for the disk.
- Files are written through a temporary file, and the previous version is kept.
- Do not guess file formats: say what is proven, what is assumed and what is unknown.
- No files of the game, of the Creation Kit or of other mods in the repository, and no code under the GPL: ForgeKit is MIT/Apache-2.0.
- Comments are in Russian or English, whichever you prefer.
- If you used an AI assistant, say so in the pull request.
