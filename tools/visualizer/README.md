# Thespis Studio Offline Stage Visualizer

A standalone, local-only HTML viewer for Thespis Studio portable visualizer snapshots.

## Use

1. Export a snapshot from the GUI using **Export Visualizer Snapshot**, or from the TUI with **Ctrl+E**.
2. The exported file is `.thespis/visualizer-state.json`.
3. Open `tools/visualizer/index.html` in a browser.
4. Select **Open Visualizer Snapshot** and choose the exported JSON file.

The viewer renders the stage, set pieces, active actor positions, and active lighting wash.
It does not use a network connection, automatically read local files, or control external systems.
