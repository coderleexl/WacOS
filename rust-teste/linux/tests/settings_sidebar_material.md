# Native Settings sidebar material regression

Run only this material scope, without the unrelated Settings controls:

```sh
python3 tests/settings_window_ui.py --sidebar-material \
  --binary artifacts/native-frost-candidate/wacos-linux-preview \
  --output artifacts/settings-sidebar-material
```

The standalone entry is `python3 tests/settings_sidebar_material.py --binary ...`.
Its optional `--state light|dark|reduced-light|reduced-dark` is a single-state
diagnostic, never evidence that all four states passed. Python, Pillow, Xvfb,
xdotool and dbus-run-session are required. Local IPC permissions are necessary;
the fixture owns a private Xvfb display obtained with `-displayfd`, explicitly
rejects `:0`, uses a private session bus and temporary config, and replaces
hardware commands with rejecting stubs. All processes are reaped on failure.

Each state starts the frozen actual application with explicit appearance and
reduce-transparency preferences. It waits for a native F12 screenshot before
focusing the search field, gives the click a UI frame, and types a real unmatched
query. Search-field change and account removal have separate image assertions.
The initial and both subsequent screenshots remain available, including visible
query text; a material oracle passing alone is not the input-state assertion.

## Independent source reference

This checks the original `apps/ajustes/src/main.rs:867–872,2183–2200,2342–2343`
panel and `comum/src/tahoe.rs:275–291,369–381,451–469` material:

- The application uses `icones/bloqueio/tahoe-claro.jpg` or `tahoe-escuro.jpg`
  through `main.rs::wallpaper`, without `--live-backdrop`. Both images are
  1920×1080. An 801×625 native canvas uses center-cover, scale 1.728 image pixels
  per UI point, and source Gaussian sigma 27.648 for 16 physical pixels at ppp1.
- The oracle imports only the independent Pillow mirror blur and bilinear image
  sampling helpers from `tests/glass_gpu/verify.py`. It does not execute or
  translate the production GLSL/Rust kernel, paired sampling or blur cache.
- Source saturation 1.65, UNORM8 face colors/alpha, application overlay and
  panel sheen are computed separately. Face alpha is 181/255 light, 189/255
  dark, and 247/255 in both reduced states. It never substitutes a plain fill
  for reduce transparency.
- The source panel is `(7,7,246,floor(height−7))`, radius 19. Body samples start
  below the search shadow at y112. An unmatched query removes all account and
  sidebar rows; sample masks document the exact unobstructed points.
- Straight top/bottom/left/right inner edges compare the actual panel-diagonal
  four-stop gradient. Corners and traffic lights are excluded. The outside black
  stroke is compared against adjacent unchanged opaque content pixels, avoiding
  assumptions about wallpaper tint in the content background. This verifies
  the stroke's relation to that background, not the background color itself.

Thresholds are unchanged from the existing native renderer reference: mean RGB
error below 1.25/255 for body and outer rim, below 1.5/255 for the inner rim.
Additional discrimination checks require the source reference to outperform
references missing sheen/inner/outer rim, and the former solid reduce fill.
The independent Pillow Gaussian is not a claim of Windows D2D BALANCED bit
identity; this is a source-parameter and native-caller integration regression.

The report records the frozen executable hash, harness/reference hashes,
wallpaper hashes, each state and its metrics. `reference-samples.png` and
`sample-mask.png` show where the oracle applies; magenta/black untested pixels
are intentional. First attempts whose search input did not land remain failed
artifacts; their thresholds were not adjusted.

This focused scope covers four startup material states and straight rims at
ppp1 using sparse samples and mean error. It does not replace interactive preference transitions, 2× renderer
fixtures, curved-corner geometry, monitor/live-backdrop integration, font
rasterization or the complete Settings fidelity ledger.
