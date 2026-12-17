# DeezRust brand

Source: "DeezRust app logo design" (v3.0), extracted as SVG.

| File | Use |
|---|---|
| `icon.svg` | **Signature** (default): white glyph on Rouille squircle |
| `icon-dark.svg` | **Sombre**: Rouille glyph on Encre squircle |
| `icon-light.svg` | **Clair**: Encre glyph on white squircle (light backgrounds) |
| `icon-tinted.svg` | **Teinté**: monochrome, light-grey glyph on graphite |
| `glyph-mono.svg` | The glyph alone, white, no background (recolour freely) |

Colours: Rouille `#FF4F1F`, Encre `#0E0E10`, Papier `#FFFFFF`.
Wordmark: "DeezRust", capital D and R, Inter Bold (700), letter-spacing -0.05em. Tagline: « Le son, en version Rust. »
Glyph: 7-unit strokes with round caps (viewBox 0 0 100 100).

## Flow

Flow (and its moods / genres) wears a cover of its own: a warm gradient (Rouille `#FF4F1F` →
magenta `#E0245E` → violet `#6B21A8` → night `#140A26`) crossed by silky ribbons, the endless
music, with the glyph top-left. The app writes "Flow" on it, bottom-left in its bold, once the
cover is big enough to read it (above 72 px).

It is drawn by `cargo run -p deezrust --example gen_brand` (the curves are sines), into
`generated/`:

| File | Use |
|---|---|
| `flow-base.png` | The still layer: gradient, glows, glyph (512 px) |
| `flow-waves.png` | The waves alone, on a strip 1.5 periods wide that repeats seamlessly: the app shows a square window of it, which slides slowly while Flow plays |
| `flow-small-128.png` | A bolder drawing for 40 to 72 px (no fine lines, no glyph, no name) |
| `flow-512.png`, `../flow.svg` | The whole cover, for reference (not embedded) |
