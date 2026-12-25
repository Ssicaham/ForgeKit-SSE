# Changelog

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
