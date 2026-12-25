# Known issues

State of 0.7.0-alpha.6. The detailed list, with measurements, is kept in Russian in `docs/KNOWN-ISSUES.md`; the comparison with the Creation Kit, command by command, is in `docs/CK-100.md`.

## The most important one
No version has been systematically tested **in the game**. What has been checked is the files: ForgeKit reads and writes them the way the game's own files are written. Please test your mod on a copy and report what does not work.

## Not implemented
- Voice: recording, `.lip` files, `.fuz` packing, listening to sounds.
- Heightmap import and export; moving or deleting a rectangle of exterior cells.
- Rain, snow, moons and bloom in the world window; named animations of placed objects (banners and mechanisms stand in the pose from the file).
- Graphical editors for perk trees, idle animations and camera paths. The fields can be edited.
- Preview of leveled list results, automatic calculation of spell cost and NPC stats, batch actions on many references, layers, static collections.
- Navmesh generation for a whole worldspace at once; precomputed visibility; large reference data (`-LargeRef`).
- The reports and exports of the *File → Export* and *World → Testing* menus; compiling many scripts at once.
- Uploading to Creations, Bethesda.net login, version control.

## Known limits
- **Papyrus compiler:** default parameter values cannot be read from compiled `.pex` files. For the game's scripts you need the sources from the Creation Kit (`Data\Scripts.zip`).
- **Navmesh generation:** about 83 % of the generated area inside and 93 % outside matches the game's navmesh; the rest is mostly edges and floor that Bethesda did not cover. Steep exterior slopes may still leave gaps; the self-check outlines them in red. Look through the result by hand.
- **LOD:** objects are not divided into large references, so with large references enabled a model and its distant copy may be visible together.
- **Archive packing:** files named only in `.ini`, `.json` or menu files are not found automatically. Add them with the button.
- **Doors and gates** are shown closed, as in their files.
- **Preview light** has not been compared with the Creation Kit.
- **New races** take their skeleton, animations and phonemes from a base race.
- Some messages in the log and the names of old undo steps stay in the language in which they were created. Texts that come from Windows itself, such as “file not found”, are in the language of Windows.

## First-run problems
- **Windows SmartScreen** may warn about an unknown publisher: the program is not signed. Compare the SHA-256 of the download with the one on the release page, or build it from source.
- **Mods are missing from the list:** start ForgeKit from Mod Organizer 2.
- **No picture in Preview or the world window:** a Direct3D 11 video card and the game's `Skyrim - Shaders.bsa` are required.
