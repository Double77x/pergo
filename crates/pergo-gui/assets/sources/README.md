# Package source icons

Small SVG icons shown beside package sources in the GUI.

| File | Source |
|------|--------|
| `winget.svg` | [Windows Package Manager logo (proposed)](https://commons.wikimedia.org/wiki/File:Windows_Package_Manager_logo.svg), Wikimedia Commons |
| `scoop.svg` | [Scoop logo](https://scoop.sh/logo/scoop.svg) |
| `choco.svg` | [Simple Icons: Chocolatey](https://simpleicons.org/?q=chocolatey) (CC0) |
| `npm.svg` | [Simple Icons: npm](https://simpleicons.org/?q=npm) (CC0) |
| `pnpm.svg` | [Simple Icons: pnpm](https://simpleicons.org/?q=pnpm) (CC0) |
| `pip.svg` | [Simple Icons: PyPI](https://simpleicons.org/?q=pypi) (CC0) |
| `uv.svg` | [Simple Icons: uv](https://simpleicons.org/?q=uv) (CC0) |
| `cargo.svg` | [vscode-icons: Cargo](https://github.com/vscode-icons/vscode-icons/blob/master/icons/file_type_cargo.svg) (MIT), based on the [Cargo logo](https://github.com/rust-lang/cargo/blob/master/doc/book/src/images/Cargo-Logo-Small.png) by the Rust Foundation (CC-BY 4.0) |
| `store.svg` | [Microsoft Store logo light](https://commons.wikimedia.org/wiki/File:Microsoft_Store_logo_light.svg), Wikimedia Commons |
| `programs.svg` | Microsoft four-square logo, drawn in the brand colors |
| `vscode.svg` | [Simple Icons: Visual Studio Code](https://simpleicons.org/?q=visualstudiocode) (CC0), recoloured to the brand blue |

Each root `<svg>` has explicit 64x64 dimensions so GPUI decodes a small
bitmap and scales it down for the 14 px row slot.
