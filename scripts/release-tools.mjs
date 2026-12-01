// Shared rules for the release assets, the download statistics and the release retention
// (docs/releasing.md). Pure functions only: the scripts around them talk to GitHub.

/** Prefix of the updater's copy of an installer people also download by hand. */
export const UPDATER_PREFIX = 'updater-';

/** The plain app releases (`v0.9.41`); everything else (models, pre-release tags) is a resource. */
const APP_TAG = /^v(\d+)\.(\d+)\.(\d+)$/;

/** Installers that are both a manual download and what the in-app updater installs. */
const SHARED_INSTALLER = [/_x64-setup\.exe$/, /\.AppImage$/, /\.deb$/, /\.rpm$/];

export function isAppTag(tag) {
  return APP_TAG.test(tag);
}

export function isSharedInstaller(name) {
  return !name.startsWith(UPDATER_PREFIX) && SHARED_INSTALLER.some(re => re.test(name));
}

export function updaterCopyName(name) {
  return UPDATER_PREFIX + name;
}

/** The system an asset is for, or null when it is not an app package. */
export function platformOf(name) {
  const n = name.startsWith(UPDATER_PREFIX) ? name.slice(UPDATER_PREFIX.length) : name;
  if (/-setup\.exe$/.test(n)) return 'windows';
  if (/\.msi$/.test(n)) return 'windows-msi';
  if (/\.AppImage$/.test(n)) return 'linux-appimage';
  if (/\.deb$/.test(n)) return 'linux-deb';
  if (/\.rpm$/.test(n)) return 'linux-rpm';
  if (/\.dmg$/.test(n) || /\.app\.tar\.gz$/.test(n)) return 'macos';
  return null;
}

/**
 * What a download of this asset means.
 * - `manual`: an installer a person downloaded.
 * - `update`: a package the in-app updater downloaded.
 * - `shared`: an installer from a release before the split, served to both (not separable).
 * - `manifest`: `latest.json`, fetched by every update check of every running copy.
 * - `signature`: a `.sig` (the updater reads the signature from latest.json, not these).
 * - `resource`: anything in a non-app release (AI models and other downloads the app needs).
 * - `other`: an app release file that is none of the above.
 * `split` is whether the release has updater copies (see `hasUpdaterCopies`).
 */
export function channelOf(name, { split, app = true }) {
  if (!app) return 'resource';
  if (name === 'latest.json') return 'manifest';
  if (name.endsWith('.sig')) return 'signature';
  if (name.startsWith(UPDATER_PREFIX) || name.endsWith('.app.tar.gz')) return 'update';
  if (SHARED_INSTALLER.some(re => re.test(name))) return split ? 'manual' : 'shared';
  if (platformOf(name)) return 'manual';
  return 'other';
}

export function hasUpdaterCopies(assetNames) {
  return assetNames.some(n => n.startsWith(UPDATER_PREFIX));
}

/**
 * Points every platform of the updater manifest at the updater copy of a shared installer.
 * Throws when a copy is missing, so a manifest can never point at a file that is not there.
 */
export function rewriteManifest(manifest, assetNames) {
  const names = new Set(assetNames);
  const platforms = {};
  for (const [key, entry] of Object.entries(manifest.platforms ?? {})) {
    const slash = entry.url.lastIndexOf('/');
    const file = decodeURIComponent(entry.url.slice(slash + 1));
    let url = entry.url;
    if (isSharedInstaller(file)) {
      const copy = updaterCopyName(file);
      if (!names.has(copy)) throw new Error(`latest.json ${key}: the release has no ${copy}`);
      url = entry.url.slice(0, slash + 1) + encodeURIComponent(copy);
    }
    platforms[key] = { ...entry, url };
  }
  return { ...manifest, platforms };
}

/** One day's statistics from the GitHub API's repository and release objects. */
export function snapshot(date, repo, releases) {
  const rels = releases
    .filter(r => !r.draft)
    .map(r => {
      const app = isAppTag(r.tag_name);
      const split = hasUpdaterCopies(r.assets.map(a => a.name));
      return {
        tag: r.tag_name,
        published_at: r.published_at,
        prerelease: r.prerelease,
        kind: app ? 'app' : 'resource',
        assets: r.assets
          .filter(a => a.state === 'uploaded')
          .map(a => ({
            name: a.name,
            channel: channelOf(a.name, { split, app }),
            platform: platformOf(a.name),
            downloads: a.download_count,
          }))
          .sort((a, b) => a.name.localeCompare(b.name)),
      };
    })
    .sort((a, b) => compareTags(b.tag, a.tag));
  return {
    date,
    repo: { stars: repo.stargazers_count, forks: repo.forks_count },
    totals: totals(rels),
    releases: rels,
  };
}

/** Downloads per channel, and per platform within it. */
export function totals(releases) {
  const out = {};
  for (const r of releases) {
    for (const a of r.assets) {
      const t = (out[a.channel] ??= { total: 0, platforms: {} });
      t.total += a.downloads;
      if (a.platform) t.platforms[a.platform] = (t.platforms[a.platform] ?? 0) + a.downloads;
    }
  }
  return out;
}

/**
 * Adds a snapshot to the lifetime record, which outlives deleted releases: their last counts
 * stay, marked with the day they were first missing. Counts never go down (re-uploading
 * latest.json restarts its counter at zero).
 */
export function mergeHistory(history, snap) {
  const releases = { ...(history?.releases ?? {}) };
  const seen = new Set();
  for (const r of snap.releases) {
    seen.add(r.tag);
    const prev = releases[r.tag];
    const assets = { ...(prev?.assets ?? {}) };
    for (const a of r.assets) {
      const before = assets[a.name]?.downloads ?? 0;
      assets[a.name] = { channel: a.channel, platform: a.platform, downloads: Math.max(before, a.downloads) };
    }
    releases[r.tag] = {
      kind: r.kind,
      published_at: r.published_at,
      first_seen: prev?.first_seen ?? snap.date,
      last_seen: snap.date,
      assets,
    };
  }
  for (const [tag, r] of Object.entries(releases)) {
    if (!seen.has(tag) && !r.deleted_at) releases[tag] = { ...r, deleted_at: snap.date };
  }
  const all = Object.values(releases).map(r => ({
    assets: Object.entries(r.assets).map(([name, a]) => ({ name, ...a })),
  }));
  return { updated: snap.date, repo: snap.repo, lifetime: totals(all), releases };
}

/** Rows of downloads.csv: cumulative downloads per release, channel and platform on a day. */
export function downloadRows(snap) {
  const rows = [];
  for (const r of snap.releases) {
    const sums = new Map();
    for (const a of r.assets) {
      const key = `${a.channel},${a.platform ?? ''}`;
      sums.set(key, (sums.get(key) ?? 0) + a.downloads);
    }
    for (const [key, n] of [...sums].sort()) rows.push(`${snap.date},${r.tag},${key},${n}`);
  }
  return rows;
}

/** Replaces the rows of `date` in a CSV (first column) and appends the new ones. */
export function upsertCsv(csv, header, date, rows) {
  const keep = (csv ?? '')
    .split('\n')
    .filter(l => l && l !== header && !l.startsWith(date + ','));
  return [header, ...keep, ...rows].join('\n') + '\n';
}

export function compareTags(a, b) {
  const pa = APP_TAG.exec(a);
  const pb = APP_TAG.exec(b);
  if (pa && pb) {
    for (let i = 1; i <= 3; i++) if (+pa[i] !== +pb[i]) return +pa[i] - +pb[i];
    return 0;
  }
  return a.localeCompare(b);
}

/** The release tags an updater manifest downloads from. */
export function manifestTags(manifest) {
  const tags = new Set();
  for (const e of Object.values(manifest?.platforms ?? {})) {
    const m = /\/releases\/download\/([^/]+)\//.exec(e.url);
    if (m) tags.add(decodeURIComponent(m[1]));
  }
  return tags;
}

/**
 * Which releases the retention policy deletes. Only plain app releases (`v1.2.3`, not drafts or
 * pre-releases) are ever candidates: models and other resources the app downloads live under other
 * tags. Kept: the newest `keep_latest`, the `milestones`, anything matching `protect`, the
 * latest release, and every release the current updater manifest points into.
 */
export function retentionPlan(releases, policy, { latestTag, manifest }) {
  const keepLatest = policy.keep_latest;
  if (!Number.isInteger(keepLatest) || keepLatest < 1) throw new Error('keep_latest must be at least 1');
  if (!latestTag) throw new Error('the latest release is unknown: refusing to delete anything');
  const milestones = new Set(policy.milestones ?? []);
  const protect = (policy.protect ?? []).map(p => new RegExp(p));
  const needed = manifestTags(manifest);
  if (manifest && needed.size === 0) throw new Error('latest.json points into no release: refusing to delete anything');

  const keep = [];
  const remove = [];
  const app = releases
    .filter(r => !r.draft && !r.prerelease && isAppTag(r.tag_name))
    .sort((a, b) => compareTags(b.tag_name, a.tag_name));
  app.forEach((r, i) => {
    const tag = r.tag_name;
    const reason =
      i < keepLatest ? 'latest' :
      tag === latestTag ? 'current' :
      needed.has(tag) ? 'updater' :
      milestones.has(tag) ? 'milestone' :
      protect.some(re => re.test(tag)) ? 'protected' :
      null;
    (reason ? keep : remove).push(reason ? { tag, reason } : { tag, id: r.id });
  });
  return { keep, remove };
}
