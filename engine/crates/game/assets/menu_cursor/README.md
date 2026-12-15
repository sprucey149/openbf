Menu cursor ("Ion / Clear", original art). `menu_cursor.svg` is the source. The game draws the cursor at the
display's size (32 px at 100 %, 48 at 150 %, 64 at 200 %, ... up to 256) from `rendered/menu_cursor_<px>.png`, that
SVG drawn at every side from 32 to 256 px, straight RGBA, and hands it to the OS as the cursor. Hotspot (3, 3) in the
SVG's 32-unit space. To replace the cursor, replace the SVG and keep a 32 x 32 viewBox with the tip at (3, 3) (or
change `HOTSPOT` in `src/main/windowed/mouse.rs`), then rewrite the PNGs and the export's list of them
(`scripts/public_images.txt`) with `cargo test -p game --lib prerendered -- --ignored`. The test
`prerendered::the_pngs_draw_exactly_what_the_svgs_drew` fails until they match the SVG.
