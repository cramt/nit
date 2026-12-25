<p align="center"><img src="https://raw.githubusercontent.com/sidwebworks/nit/main/docs/logo/icon.svg" width="96" height="96" alt=""></p>

<h1 align="center">nit</h1>

<p align="center">Code review for power users.<br><a href="https://nit.sidwebworks.com">Website</a> · <a href="https://nit.sidwebworks.com/docs/">Docs</a></p>

![nit reviewing a pull request: the files in reading order beside a side-by-side diff](docs/media/hero.png)

## Install

```sh
brew install sidwebworks/tap/nit
```

Or without Homebrew:

```sh
curl -fsSL https://raw.githubusercontent.com/sidwebworks/nit/main/install.sh | sh
```

Then run `nit` in a git repository.

## Build it yourself

You need [mise](https://mise.jdx.dev), which installs the right Rust and Bun:

```sh
git clone https://github.com/sidwebworks/nit && cd nit
mise install
mise install:local -- --pro
```

That installs nit in `~/.local/bin` with everything in it, the AI features included. The official downloads ask for a licence key for those: that is nit Pro, and it pays for the work on nit.

[CONTRIBUTING.md](CONTRIBUTING.md) says how the code is laid out and how to run the tests.

## Issues

Report bugs and ask for features in [Issues](https://github.com/sidwebworks/nit/issues). For a security problem, see [SECURITY.md](SECURITY.md).

## Licence

[AGPL-3.0](LICENSE), © 2026 Sidharth Rathi and contributors. The nit name and logo aren't included, so call your version something else.
