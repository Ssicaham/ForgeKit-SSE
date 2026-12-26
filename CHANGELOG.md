# Changelog

## 0.9.0-alpha.2

**New**
- Modern camera in the world window: hold the right button to look around and fly with WASD, Q and E; the wheel changes the speed and zooms to the point under the cursor; Alt+left orbits. It is the default; the Creation Kit controls are one click away in *Edit → Settings*. Gizmo keys W, E, R can be switched separately.
- Auto-calc: spell, scroll, enchantment, potion and ingredient costs and NPC health, magicka, stamina and skills are calculated as the Creation Kit does; stale numbers are shown on the record and can be recalculated for many records at once.
- Zone loot: what can be taken from all cells of an encounter zone and what it is worth.
- Batch actions (`-` in the world window): 21 actions on all selected objects at once, such as owner, enable parent, linked ref, script, flags, alignment and numbered EditorIDs. One undo step; objects an action does not fit are skipped and counted.
- Record flags of placed objects depend on what is placed, so doors, lights and trees show their own flags.
- Find and replace objects in the selection, the open cell, the whole world or the whole game (Ctrl+F in the world window). Matches are listed; a click opens their cell. A replace is one undo step.
- *Pick* menu in the world window: choose which kinds of objects the mouse can select.
- *Edit → Keys*: change the key of almost any command. Menus and hints show the new keys.
- Fixed: Ctrl+1, Ctrl+2 and Ctrl+H did not reach the navmesh tools, because the program took them first.
- Layers in the world window: hide or lock many objects at once. New objects can go to a chosen layer. Layers belong to the editor and are not written to the plugin.
- *Merge into one static*: selected statics become one model and one object, with their collision. The result can be taken apart again.
- *Check* menu with nine reports: missing models, icons and textures; errors in cells; all loaded plugins; stale bounds and texture lists, with one-click update; model sizes; load of the open cell; unused files in the mod archive; all locks; actors by encounter zone. Every table can be sorted, searched and copied, and a click leads to the record or the place.
- `forgekit-cli` can now do the work of a build script: plugin check, nine reports, NPC faces, distant land, `Seq`, BSA packing, exports and conversion to a light plugin. Run it without arguments for the list.
- “What drops” card on leveled lists, containers, outfits and NPCs: exact chances at any player level and a random example.

## 0.8.0-alpha.2

**New**
- Voice pane (Ctrl+6): every line with the voice files it needs, filters by NPC, voice and missing files, recording, loading, lip sync, `.fuz` packing. Lip sync and compression use the tools of the Creation Kit.
- Listening to sound records, lines and music (`.wav`, `.xwm`, `.fuz`).
- Text and exports (Ctrl+H): find and replace in all texts, 21 exports, translation tables that can be loaded back.
- *Record → Mod scripts*: compile many scripts at once, see where a script is used, rename a script together with records and sources.
- The voice pane explains what to do when it is empty and warns when a recording would replace the voice of another plugin.
- Auto-fill of script properties; where a quest alias is used.
- The dialogue graph can be viewed for a chosen speaker and quest stage: lines that cannot be said are dimmed, with the reason in the tooltip.

**Changed**
- The world window opens in an even white light that shows the textures in their own colors, as the Creation Kit does. The *A* key turns on the light, fog and lamps of the cell or weather.
- Draft voice files (`.wav`, `.xwm`, `.lip`) lying next to a finished `.fuz` are no longer packed into the archive.

**Fixed**
- In low or narrow panes the two parts of a pane no longer cover each other.
- Models with PBR materials (mods for Community Shaders) were almost white, most often when ForgeKit was started through Mod Organizer 2. PBR land textures no longer get a false highlight.

## 0.7.0-alpha.6 — first public version

**New**
- English interface. The language follows Windows and can be switched on the start screen, in *Edit → Settings* or with `--lang en|ru`.
- License files, a list of third-party libraries, a program icon and version information in the `.exe`.

**Fixed**
- Scenes showed “no topic set” although a topic was set: none of the 8,784 topics used by the game's scenes has a name of its own. The first line is shown instead, or the FormID if there are no lines.

**Included from earlier internal versions**
- 0.7: BSA packing, FaceGen, LOD for land, objects and trees; navmesh generation without gaps, cover rules measured on the game's own navmeshes; every cell of the game compared for composition (931,085 placed objects).
- 0.6: landscape, navmesh, regions, weather, sky, fog, grass, decals.
- 0.5: Cell View and world window, placing and editing objects.
- 0.4: model, animation and NPC preview with the game's shaders.
- 0.3: quests, dialogue, scenes, AI packages, Papyrus editor and compiler.
- 0.2: all record types, races, localized plugins, scripts on records.
- 0.1: items, NPCs, magic.
