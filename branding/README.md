# V branding resources

The current product mark is the provided blue circle with a white V. Its canonical,
metadata-free source is `source/classroom-v.png` (512 × 512 RGBA). Existing resource
filenames remain unchanged for installer and upgrade compatibility.

Generate all current PNG, ICO, embedded-raster SVG, monochrome, tray and logo
resources using Python with Pillow:

```powershell
python -I branding/tools/build.py
```

To import the original source explicitly, then regenerate:

```powershell
python -I branding/tools/build_v.py --import-source C:\path\to\V.png
```

Run from the project directory, not the directory containing an untrusted input.
The SVG exports embed the approved raster source; they are not vector tracings.
The previous vector sources remain available for historical reference, but the
standard build selects the V pipeline whenever `source/classroom-v.png` exists.

EXE, installer and shortcut icons use the fixed blue mark. In-app logos use the
appearance palette's accent and secondary colours. Monochrome exports retain the
white V shape; tray icons remain black or white according to the system theme.
Changing appearance does not invalidate Windows Explorer's cached EXE icons.
