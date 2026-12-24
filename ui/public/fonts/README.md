# The app's font

JetBrainsMono Nerd Font (JetBrains Mono 2.304, Nerd Fonts 3.5.1), split
so that a browser loads the icons only when a page shows one, such as in
a container's log. `src/fonts.scss` names the characters of each file.

| File | Characters |
|---|---|
| `JetBrainsMonoNerdFont-Regular`, `-Medium`, `-SemiBold`, `-Bold` | The 1600 which aren't icons: Latin, Greek, Cyrillic, punctuation, currency, arrows, mathematics, box drawing, blocks, Braille |
| `JetBrainsMonoNerdFont-Icons` | The 10600 icons: the private use areas (U+E000-F8FF, U+F0000 and up), the power symbols U+23FB-23FE and U+2B58. They look the same in every weight |

The ligatures (`calt`) are left out: `->`, `!=` or `--` in a name, a log
or a command must show the characters it has.

The licenses are in `OFL.txt` (the font) and `ICONS.txt` (each set of
icons, with its authors).

## Making them again

With the four `.ttf` files of a Nerd Fonts release in `$TTF`, from here:

```sh
podman run --rm -i -v "$TTF":/ttf:ro -v "$PWD":/out -w /out \
  docker.io/library/python:3.13-slim sh -e <<'EOF'
pip install -q fonttools==4.60.1 brotli==1.1.0
for weight in Regular Medium SemiBold Bold; do
  pyftsubset /ttf/JetBrainsMonoNerdFont-$weight.ttf --flavor=woff2 \
    --unicodes=U+0-23FA,U+23FF-2B57,U+2B59-DFFF,U+F900-1FFFF \
    --layout-features=ccmp,locl,mark,mkmk \
    --output-file=JetBrainsMonoNerdFont-$weight.woff2
done
pyftsubset /ttf/JetBrainsMonoNerdFont-Regular.ttf --flavor=woff2 \
  --unicodes=U+23FB-23FE,U+2B58,U+E000-F8FF,U+F0000-10FFFF \
  --layout-features= \
  --output-file=JetBrainsMonoNerdFont-Icons.woff2
EOF
```
