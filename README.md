# ForgeKit

![ForgeKit: plugin and world editor for Skyrim SE and AE](docs/images/github.png)

An open-source plugin and world editor for **Skyrim Special Edition / Anniversary Edition**, written in Rust. It covers a large part of what the Creation Kit does: records, quests, dialogue, scripts, cells, landscape, navmesh, FaceGen, LOD and BSA packing, in one fast window with full undo.

[Download](https://github.com/Ssicaham/ForgeKit-SSE/releases) · [Русская версия](README.ru.md) · [Known issues](KNOWN-ISSUES.md) · [Changelog](CHANGELOG.md) · [How to help](CONTRIBUTING.md)

> **This is an early alpha.** It has been checked against the files of the game, but plugins made with it have **not been systematically tested in the game itself**. Work on a copy of your mod and keep your own backups.

## Before you start

- Windows 10 or 11, 64-bit, a Direct3D 11 video card.
- An installed copy of Skyrim Special Edition or Anniversary Edition. ForgeKit contains no game files: models, textures and shaders are read from your installation.
- The Creation Kit is not required. If it is installed, ForgeKit can use its script sources (`Scripts.zip`) and offers a button for its Papyrus compiler.

## First run

1. Unpack the archive anywhere **outside** the game folder and start `ForgeKit.exe`. There is no installer.
2. Point it at the `Data` folder, check the plugins to load, choose the active plugin (new or existing) and press **Load**.
3. Press **F1** for all keys; almost any of them can be changed in *Edit → Keys*. In the world window (Ctrl+5) choose the camera you like: modern (hold the right button and fly with WASD) or the one of the Creation Kit.

**Mod Organizer 2:** add `ForgeKit.exe` to the list of programs and start it from there, otherwise it will not see your mods.

The interface is in English or Russian. It follows the language of Windows and can be switched on the start screen or in *Edit → Settings*.

To check that your files are read correctly, without changing anything:

    forgekit-cli.exe verify "C:\...\Skyrim Special Edition\Data" > report.txt

The same program builds a mod from a script: faces, distant land, `Seq`, BSA archive, exports, light plugin, reports. Run it without arguments for the list of commands.

## What works

![Where the alpha stands: what works now and what is not there yet](docs/images/status.png)

- **Records:** 132 types, 110 of them can be created. Search by any field (`damage>=10 weight<5`, `kw:silver`, `is:conflict`), batch edit, comparison across plugins, “used by”, broken reference check, FormID change and compaction for ESL, localized plugins.
- **Quests and dialogue:** stages, objectives, aliases, a dialogue graph, scenes on a timeline, AI packages with a procedure tree, story manager. `Seq` files are kept up to date.
- **Voice and text:** all lines with the voice files they need, recording, lip sync and `.fuz` packing (with the tools of the Creation Kit), find and replace in all texts, 22 exports, translation tables.
- **Papyrus:** editor with errors as you type, completion, its own compiler, also for many scripts at once; auto-fill of properties, where a script is used, renaming; fragments are edited next to the stage, info, scene or package they belong to.
- **World:** cells and worldspaces, placing, moving, snapping, gizmos, physics drop, copy and paste, doors, linked references, triggers, rooms and portals, object palette, layers, batch actions on many objects, find and replace across the whole game, merging statics into one model.
- **Balance:** exact chances of what drops from any list, chest or NPC, loot of an encounter zone, costs and NPC stats calculated as the Creation Kit does.
- **Checks:** 15 reports, among them missing files, errors in cells, all loaded plugins, navmeshes, rooms and portals, water seams, model sizes, cell load, unused files in an archive, locks, actors by zone.
- **Landscape and navmesh:** heights, textures, vertex colors; navmesh editing, generation from collision, cover, finalizing, path test and a self-check; regions with object generation.
- **Large world:** heightmap editor with import and export, navmesh for a whole worldspace, moving and deleting cells, max heights, precomputed visibility, water flow, behaviour tests on the navmesh.
- **Preview:** models, effects, animations and whole NPCs, drawn with the game's own shaders.
- **Release:** NPC faces (FaceGen), distant terrain, object and tree LOD, BSA packing with a list of missing files.

## What does not work yet

Rain and snow, graphical editors for perk trees, idle animations and camera paths, uploading to Creations. Of the 152 menu commands of the Creation Kit that a modder needs, 141 are there completely and 10 partly. See [KNOWN-ISSUES.md](KNOWN-ISSUES.md).

## How your files are protected

- Official files can never be the active plugin. Edits of other plugins' records go into your plugin as overrides.
- Only the bytes you touch change. Data ForgeKit does not understand is kept as is; where that would be unsafe, it refuses and explains why.
- Before writing, the file is built in memory, parsed again and compared. The previous version goes to `%APPDATA%\ForgeKit\backups`.
- Unsaved work is stored every 15 seconds and offered back after a crash.
- ForgeKit does not connect to the internet.

## Reporting a problem

Please attach `forgekit.log` and, if there was a crash, `crash.log` from `%APPDATA%\ForgeKit`. They contain file paths from your computer: look through them before posting. Say which plugin and which record or cell it was.

## Building

    cargo test
    cargo build --release

Cross-compiling from Linux needs mingw-w64: `cargo build --release --target x86_64-pc-windows-gnu`.

Code comments and the developer notes in `docs/` are in Russian. Interface texts are translated in one file, `crates/fk-lang/en.txt`.

## How it was made

The code, the translation, this documentation and the program icon were made by an AI assistant (Claude by Anthropic) working under the direction of the project's author, Ssicaham, who set the goals and made the decisions. Automated checks were run on a real installation of the game. The rules of the file formats were worked out by comparing results with the files of the game; how, and with what accuracy, is described in `docs/`.

## License and credits

- ForgeKit's own code: [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your choice.
- Record layouts in `crates/fk-core/schema` are derived from the definitions of [xEdit](https://github.com/TES5Edit/TES5Edit) and are under the [Mozilla Public License 2.0](licenses/MPL-2.0.txt).
- Libraries and their licenses: [licenses/THIRD-PARTY.txt](licenses/THIRD-PARTY.txt). The font is DejaVu Sans.
- Thanks to the authors of xEdit, NifSkope, Mutagen, CommonLibSSE-NG, Skyrim-SE-Shader-Tools, serde-hkx, Recast, Rapier and egui, and to everyone who documented the formats of Skyrim.

ForgeKit is an unofficial project. It is not affiliated with or endorsed by Bethesda Softworks, ZeniMax Media or Microsoft. The Elder Scrolls, Skyrim, Creation Kit and related names are trademarks of their owners.
