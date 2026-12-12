# Curated Release Notes

Each public release `vX.Y.Z` must have a curated markdown file here at:

```text
docs/release-notes/vX.Y.Z.md
```

The release workflow (`.github/workflows/release.yml`) uses this file as the
release body instead of GitHub's auto-generated PR notes. Keep entries short,
plain, and player-facing using `## What's New` and `## Bug Fixes` sections so
the launcher's What's New banner parses them cleanly.
