import type { HostWeb } from "./types";

/** The host as people call it; one nit doesn't know by its own name. */
export function hostName(host: HostWeb) {
  const known = /github/.test(host.host)
    ? "GitHub"
    : { gitlab: "GitLab", bitbucket: "Bitbucket", gitea: "Gitea" }[host.kind as string];
  return known ?? host.host;
}

const encoded = (path: string) => path.split("/").map(encodeURIComponent).join("/");

/**
 * The address of a file's lines on the host, at a commit the host has. Built from the origin's
 * address alone: it needs no sign-in, so it works on a machine with no token and no `gh`.
 * Null when the branch was never pushed and no commit is given.
 */
export function fileLink(host: HostWeb, path: string, lines?: { start: number; end: number }, commit = host.commit) {
  if (!commit) return null;
  const file = encoded(path);
  const one = !lines || lines.start === lines.end;
  switch (host.kind) {
    case "gitlab":
      return `${host.url}/-/blob/${commit}/${file}${lines ? `#L${lines.start}${one ? "" : `-${lines.end}`}` : ""}`;
    case "bitbucket":
      return `${host.url}/src/${commit}/${file}${lines ? `#lines-${lines.start}${one ? "" : `:${lines.end}`}` : ""}`;
    case "gitea":
      return `${host.url}/src/commit/${commit}/${file}${lines ? `#L${lines.start}${one ? "" : `-L${lines.end}`}` : ""}`;
    default:
      return `${host.url}/blob/${commit}/${file}${lines ? `#L${lines.start}${one ? "" : `-L${lines.end}`}` : ""}`;
  }
}

const hex = async (algorithm: "SHA-1" | "SHA-256", text: string) =>
  [...new Uint8Array(await crypto.subtle.digest(algorithm, new TextEncoder().encode(text)))]
    .map((b) => b.toString(16).padStart(2, "0"))
    .join("");

/** A line of the diff as its page counts it (`lines.ts`, `diffLineAt`). */
type DiffLine = { old: number; new: number };

/**
 * The address of lines in the pull request's own diff on the host, where a reader sees them as a
 * change: GitHub's Files changed names a line by the path's SHA-256, its side and its number;
 * GitLab's Changes by the path's SHA-1 and both sides' counts, one line at a time. `path` is the
 * file's name in the change. Null with no pull request, and for a host whose diff page nit can't
 * address: the file's own link (`fileLink`) is the one to give then.
 */
export async function diffLink(
  host: HostWeb,
  path: string,
  side: "additions" | "deletions",
  from: DiffLine,
  to = from,
) {
  if (!host.pr) return null;
  if (host.kind === "github") {
    const [letter, key] = side === "deletions" ? (["L", "old"] as const) : (["R", "new"] as const);
    const range = `${letter}${from[key]}${to[key] === from[key] ? "" : `-${letter}${to[key]}`}`;
    return `${host.url}/pull/${host.pr}/files#diff-${await hex("SHA-256", path)}${range}`;
  }
  if (host.kind === "gitlab")
    return `${host.url}/-/merge_requests/${host.pr}/diffs#${await hex("SHA-1", path)}_${from.old}_${from.new}`;
  return null;
}

/** The change's own page on the host: its pull request when the review has one, else its branch. Null for a branch never pushed. */
export function changeLink(host: HostWeb) {
  if (host.pr) {
    const pulls =
      { gitlab: "-/merge_requests", bitbucket: "pull-requests", gitea: "pulls" }[host.kind as string] ?? "pull";
    return `${host.url}/${pulls}/${host.pr}`;
  }
  if (!host.branch) return null;
  const branch = encoded(host.branch);
  const tree = { gitlab: "-/tree", bitbucket: "branch", gitea: "src/branch" }[host.kind as string] ?? "tree";
  return `${host.url}/${tree}/${branch}`;
}

/** The scheme nit's Mac app opens links at (`nit`; `nit-dev` for a build of your own): none off a Mac. */
export const appScheme = (): string | null => (window as { nitApp?: string | null }).nitApp ?? null;

const PULL = /^https?:\/\/([^/?#]+\/[^/?#]+\/[^/?#]+\/pull\/\d+)(?=$|[/?#])/;

/**
 * nit's link to a pull request: its address on the forge after nit's scheme
 * (`nit://github.com/acme/shop/pull/7`). It opens the review on whoever's nit opens it.
 */
export function nitLink(pullRequest: string, scheme: string) {
  const at = PULL.exec(pullRequest)?.[1];
  return at ? `${scheme}://${at}` : null;
}

/**
 * A bookmark that opens the pull request on the page in nit. A page of the pull request's files
 * or commits opens it too; any other page says what it needs.
 */
export function bookmarklet(scheme: string) {
  const open = `const m=location.pathname.match(/^\\/[^/]+\\/[^/]+\\/pull\\/\\d+/);m?location.assign("${scheme}://"+location.host+m[0]):alert("Open a pull request first: this opens it in nit.")`;
  return `javascript:(()=>{${open}})()`;
}
