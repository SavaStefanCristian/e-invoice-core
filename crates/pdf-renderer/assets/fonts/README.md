# Bundled Static Fonts (`crates/pdf-renderer`)

All bundled fonts are static Regular and Bold TrueType (`.ttf`) faces distributed under the **SIL Open Font License 1.1 (`OFL-1.1`)** and embedded directly into `e-invoice-pdf` via `include_bytes!` for 100% offline, deterministic, sandboxed PDF/A-3b and SVG rendering (zero host font discovery).

All three font families include full Latin Extended coverage (German `ä/ö/ü/ß/ẞ`, French `é/è/ê/ë/à/â/ç/œ/«/»`, Romanian comma-below `ș/Ș/ț/Ț/ă/Ă/â/Â/î/Î`, Polish, Slovak, Spanish, Dutch) and currency symbols (`€`, `£`, `$`).

| Family | Upstream Release | License | Files & SHA-256 |
| :--- | :--- | :--- | :--- |
| **Inter** | [`rsms/inter` `v4.1`](https://github.com/rsms/inter/releases/tag/v4.1) (`Inter-4.1.zip`, `extras/ttf/`) | [SIL OFL 1.1](inter/OFL.txt) | `inter/Inter-Regular.ttf` (`40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82`)<br>`inter/Inter-Bold.ttf` (`288316099b1e0a47a4716d159098005eef7c0066921f34e3200393dbdb01947f`) |
| **IBM Plex Sans** | [`IBM/plex` `@ibm/plex-sans@1.3.6`](https://github.com/IBM/plex/releases/tag/%40ibm%2Fplex-sans%401.3.6) (`ibm-plex-sans.zip`, `fonts/complete/ttf/`) | [SIL OFL 1.1](ibm-plex-sans/OFL.txt) | `ibm-plex-sans/IBMPlexSans-Regular.ttf` (`b47ebd72b5ce53b60f909033ff84d6fc12358cc147e2981f8c321ad3f36246b6`)<br>`ibm-plex-sans/IBMPlexSans-Bold.ttf` (`22f59d358e8b9b9fb38ac6ee26a7ea7263ffa1c89a9056c101acff5add91f5d6`) |
| **Liberation Sans** | [`liberationfonts/liberation-fonts` `2.1.5`](https://github.com/liberationfonts/liberation-fonts/releases/tag/2.1.5) (`liberation-fonts-ttf-2.1.5.tar.gz`) | [SIL OFL 1.1](liberation-sans/OFL.txt) | `liberation-sans/LiberationSans-Regular.ttf` (`76d04c18ea243f426b7de1f3ad208e927008f961dc5945e5aad352d0dfde8ee8`)<br>`liberation-sans/LiberationSans-Bold.ttf` (`788abee4c806d660e8aee46689dd8540cd4bb98da03dcc9d171ce3efd99a9173`) |
