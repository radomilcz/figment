# Translating Figment

Figment uses standard GNU **gettext** for translations. No Rust knowledge is required!

## Adding a new language

1. Create a new `.po` file from `po/figment.pot` (replace `de` with your language code, e.g. `sk`, `pl`, `fr`, `pt_BR`):
   ```bash
   msginit --locale=de --input=po/figment.pot --output=po/de.po
   ```
   Or open `po/figment.pot` in **Poedit** or **Gtranslator** and save it as `po/<lang>.po`.
2. Translate the strings. Keep `{placeholders}` (like `{port}`, `{filename}`, `{families}`) intact — you can reorder them freely to fit your language's grammar.
3. Add your language code to `po/LINGUAS` (one code per line).
4. Optionally add localized `GenericName[<lang>]`, `Comment[<lang>]`, and `Keywords[<lang>]` entries to `data/io.github.radomilcz.Figment.desktop`.
5. Verify your translation compiles cleanly:
   ```bash
   msgfmt --check --statistics po/de.po -o /dev/null
   ```
6. Open a Pull Request on GitHub!

## Testing your translation locally

```bash
./tools/build-locale.sh
LANG=de_DE.UTF-8 cargo run
```
