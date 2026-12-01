export const UPDATER_PREFIX: string;
export function isAppTag(tag: string): boolean;
export function isSharedInstaller(name: string): boolean;
export function updaterCopyName(name: string): string;
export function platformOf(name: string): string | null;
export function channelOf(name: string, opts: { split: boolean; app?: boolean }): string;
export function hasUpdaterCopies(assetNames: string[]): boolean;
export function rewriteManifest(manifest: any, assetNames: string[]): any;
export function snapshot(date: string, repo: any, releases: any[]): any;
export function totals(releases: any[]): Record<string, { total: number; platforms: Record<string, number> }>;
export function mergeHistory(history: any, snap: any): any;
export function downloadRows(snap: any): string[];
export function upsertCsv(csv: string, header: string, date: string, rows: string[]): string;
export function compareTags(a: string, b: string): number;
export function manifestTags(manifest: any): Set<string>;
export function retentionPlan(
  releases: any[],
  policy: { keep_latest: number; milestones?: string[]; protect?: string[] },
  ctx: { latestTag: string; manifest: any },
): { keep: { tag: string; reason: string }[]; remove: { tag: string; id: number }[] };
