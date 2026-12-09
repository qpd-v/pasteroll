# Pasteroll 0.1.0-beta.25

## In short

- Find copied images by the words inside them using local OCR.
- Turn Image OCR off in Settings or manually scan existing images.
- Paste selected text, images, and files into chat composers with one click.
- Ctrl+E opens optional paste controls.

## Details

Windows uses the installed Windows OCR language support. Linux X11 and GNOME 46
Wayland use Tesseract and its installed language data. OCR results are stored with
encrypted image history. The history database upgrades to schema v6, which older
Pasteroll versions cannot open. Use a pre-upgrade backup if you need to downgrade.

Automatic Multi-paste dispatches text and attachments separately to chat composers.
Receiving applications control which items they accept. The updated GNOME companion
is required for staged paste. Functional acceptance in third-party apps remains a
manual check.
