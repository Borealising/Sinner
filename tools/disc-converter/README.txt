OpenFayth Disc Converter
========================

Creates the optional files of OpenFayth from disc images of Final Fantasy X
(PlayStation 2) that you own:

  European disc (English, French, German, Italian, Spanish)
      -> language-<name>.bin   (about 42 MB)
  Japanese disc (SLPS-25050)
      -> japanese-voices.bin     (about 1.1 GB, Japanese voices)

The American and International versions are not supported. Compressed images
(.chd, .cso, .zip, .7z...) must be converted or unpacked to .iso first.
Your disc image is only read, never modified.

How to use
----------
1. Start the program:
     Windows: openfayth-disc-converter.exe
     Linux:   ./openfayth-disc-converter   (chmod +x it first if needed)
2. Drop your disc images on the window, or click "Choose a disc image".
3. Check the output folder (by default, the folder of the program), then
   click "Convert".
4. Copy the files next to the game, then choose the language in the menu, Audio.

Command line
------------
  openfayth-disc-converter --check <image>
  openfayth-disc-converter --convert <image> [--out <folder>] [--force]

Exit code: 0 done, 1 bad arguments, 2 image refused or failure,
3 already converted (use --force).
On Windows the program has no console of its own: in scripts, use
"start /wait" to wait for it.

Requirements
------------
64-bit Windows or Linux with OpenGL. On Linux: an X11 or Wayland desktop;
under X11 the package libxkbcommon-x11 is needed (most desktops have it).
The file dialog uses the desktop portal (or zenity). Under a Wayland session
without XWayland, files cannot be dropped on the window: use the button.

The interface follows the system language (English, French, German, Italian,
Spanish). Set OPENFAYTH_LANG=en (fr, de, it, es) to choose it.

Licence: GPL-3.0-or-later. Built with egui/eframe, winit and rfd.
This project is not affiliated with Square Enix.
