/**
 * The pull request owner's picture on its host (`https://github.com/acme.png`), for an
 * organisation or a person alike, or null when the address isn't a GitHub pull request's.
 */
export function ownerAvatar(url: string | null): string | null {
  const match = url ? /^(https:\/\/[^/]+)\/([^/]+)\/[^/]+\/pull\/\d+/.exec(url) : null;
  return match ? `${match[1]}/${match[2]}.png?size=64` : null;
}
