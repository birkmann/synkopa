# Synkopa release statistics

Written once a day by `.github/workflows/release-stats.yml` on `main` from GitHub's public
counters (nothing is collected from the app). Counts are cumulative; a day's change is the
difference from the day before.

* `repo.csv`: stars and forks.
* `downloads.csv`: downloads per release, channel and platform.
* `daily/<date>.json`: every asset of every release that day.
* `history.json`: the last counts of every release ever seen, including deleted ones
  (`deleted_at`), and their lifetime totals.
* `deletions.csv`: releases the retention policy deleted, with their final counts.

Channels: `manual` installers people downloaded; `update` packages installed copies downloaded
(`updater-` copies and the macOS `.app.tar.gz`); `shared` installers of releases before the
updater copies existed, which count both; `manifest` `latest.json`, fetched by every update
check (its counter restarts when a release re-uploads it); `signature` `.sig` files;
`resource` models and other files the app downloads.

A manual download is not a unique installation, and an update download is not a finished update.
