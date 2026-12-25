// Writes the Homebrew formula for a release from its checksums:
// `bun scripts/formula.ts <dir with nit-*.tar.gz.sha256> > nit.rb`. scripts/release.ts commits
// it to sidwebworks/homebrew-tap, so `brew install sidwebworks/tap/nit` gets the new version.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import pkg from "../package.json" with { type: "json" };

// The same names install.sh and the Rust binary's `nit update` (crates/nit/src/app/selfcmd.rs) use.
const VERSION = pkg.version;
const assetName = (os: string, arch: string) => `nit-${os}-${arch}.tar.gz`;
const assetUrl = (version: string, asset: string) =>
  `https://github.com/sidwebworks/nit/releases/download/v${version}/${asset}`;
/** The hash in a .sha256 file, "<hash>  <name>" as `shasum -a 256` prints it. */
const sha256Of = (file: string) => file.trim().split(/\s+/)[0];

const dir = process.argv[2] ?? "dist/release";
const asset = (os: string, arch: string) => `
      url "${assetUrl(VERSION, assetName(os, arch))}"
      sha256 "${sha256Of(readFileSync(join(dir, `${assetName(os, arch)}.sha256`), "utf8"))}"`;

console.log(`class Nit < Formula
  desc "Keyboard-first local code review, with Claude as a second reader"
  homepage "https://nit.sidwebworks.com"
  version "${VERSION}"
  license "AGPL-3.0-only"

  on_macos do
    on_arm do${asset("darwin", "arm64")}
    end
    on_intel do${asset("darwin", "x64")}
    end
  end

  on_linux do
    on_arm do${asset("linux", "arm64")}
    end
    on_intel do${asset("linux", "x64")}
    end
  end

  def install
    bin.install "nit"
  end

  def caveats
    "Claude features need Claude Code: https://claude.com/claude-code"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/nit --version")
  end
end`);
