# Known issues

State of 0.9.0-alpha.2. The detailed list, with measurements, is kept in Russian in `docs/KNOWN-ISSUES.md`; the comparison with the Creation Kit, command by command, is in `docs/CK-100.md`.

## The most important one
No version has been systematically tested **in the game**. What has been checked is the files: ForgeKit reads and writes them the way the game's own files are written. Please test your mod on a copy and report what does not work.

## Not implemented
- Heightmap import and export; moving or deleting a rectangle of exterior cells.
- Rain, snow, moons and bloom in the world window; named animations of placed objects (banners and mechanisms stand in the pose from the file).
- Graphical editors for perk trees, idle animations and camera paths. The fields can be edited.
- Navmesh generation for a whole worldspace at once; precomputed visibility; large reference data (`-LargeRef`).
- *Current Cell Only*, map marker export, *Update NPC Body Tint Colors*, *Align tangent space at NIF intersection* and *Find equipment with 100% condition rating*. *Test All Cells* checks records and files but does not load every cell.
- Of the 152 menu commands of the Creation Kit that a modder needs, 101 are there completely, 16 partly and 35 not at all.
- Uploading to Creations, Bethesda.net login, version control.

## Known limits
- **Voice:** lip files and compression are made by the tools of the Creation Kit. Without them only a `.wav` is written. Recording from a microphone and the result in the game have not been tested yet. For languages with non-Latin letters the text is passed to LipGenerator by sound.
- **Voices of a line** are worked out from its conditions and match the voice files of the game completely for 31,431 lines of 35,446. Pick the voice by hand where the list is wrong.
- **Renaming a script** does not change its name inside strings, `.ini` and `.json` files, and leaves the old files on disk.
- **Papyrus compiler:** default parameter values cannot be read from compiled `.pex` files. For the game's scripts you need the sources from the Creation Kit (`Data\Scripts.zip`).
- **Navmesh generation:** about 83 % of the generated area inside and 93 % outside matches the game's navmesh; the rest is mostly edges and floor that Bethesda did not cover. Steep exterior slopes may still leave gaps; the self-check outlines them in red. Look through the result by hand.
- **Merged statics** are ordinary `STAT` records with one model, not `SCOL`: neither the game nor about 200 mod plugins we looked at use `SCOL`. The game has not been tried with a merged static yet. Objects with animation, particles, their own settings or a scale other than 1 (when the model has collision) are left out. Undo keeps the model file.
- **Keys:** arrows, Esc, Enter, copy and paste, and keys held together with the mouse cannot be changed. The F1 help still lists the default keys.
- **Find and replace** swaps an object only for one of the same kind: a static for a static, an NPC for an NPC.
- **Layers** belong to the editor and are not written to the plugin. They remember objects by FormID.
- **Auto-calc** was compared with the numbers in the game's own files: NPC stats match for 1,908 of 1,935 NPCs, spell costs for 956 of 1,042, ingredients for 108 of 115. Potions and enchantments differ more often, mostly because the base cost of their effects was changed later.
- **What drops** follows the description of the Creation Kit and has not been compared with the game.
- **Command line LOD** takes tree pictures only from the game's own set; for your own trees use the window.
- **LOD:** objects are not divided into large references, so with large references enabled a model and its distant copy may be visible together.
- **Archive packing:** files named only in `.ini`, `.json` or menu files are not found automatically. Add them with the button.
- **Doors and gates** are shown closed, as in their files.
- **Snow and moss on top of rocks and buildings** (directional materials) are not drawn in the world window.
- **PBR materials** (mods for Community Shaders) are drawn with the game's own shaders, so only approximately: roughness, metal and height maps are not used. In 0.7.0-alpha.6 and earlier such models, for example when started through Mod Organizer 2, were almost white; this is fixed in 0.8.
- **Preview light** has not been compared with the Creation Kit.
- **New races** take their skeleton, animations and phonemes from a base race.
- Some messages in the log and the names of old undo steps stay in the language in which they were created. Texts that come from Windows itself, such as “file not found”, are in the language of Windows.

## First-run problems
- **Windows SmartScreen** may warn about an unknown publisher: the program is not signed. Compare the SHA-256 of the download with the one on the release page, or build it from source.
- **Mods are missing from the list:** start ForgeKit from Mod Organizer 2.
- **No picture in Preview or the world window:** a Direct3D 11 video card and the game's `Skyrim - Shaders.bsa` are required.
