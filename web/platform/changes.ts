/** One release's notes, from `CHANGES.md`: its version, and what it brings as Markdown. */
export type ReleaseNotes = { version: string; notes: string };

/** "1.10.0" is newer than "1.9.2": numbers, not text. */
export function isNewer(version: string, than: string) {
  const [a, b] = [version, than].map((v) => v.split(".").map(Number));
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    const by = (a[i] ?? 0) - (b[i] ?? 0);
    if (by) return by > 0;
  }
  return false;
}

/** The releases `CHANGES.md` has notes for, newest first, as it lists them. */
export function releasesOf(changes: string): ReleaseNotes[] {
  return changes
    .split(/^## /m)
    .slice(1)
    .map((part) => {
      const end = part.indexOf("\n");
      return { version: part.slice(0, end).trim(), notes: part.slice(end + 1).trim() };
    })
    .filter((r) => r.notes);
}

/** The releases after `from` (from the first, with none) up to `to`, newest first. */
export function notesBetween(releases: ReleaseNotes[], from: string | null, to: string) {
  return releases.filter((r) => !isNewer(r.version, to) && (from === null || isNewer(r.version, from)));
}
