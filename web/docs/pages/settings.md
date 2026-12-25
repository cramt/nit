# Settings and .nit.toml

Make nit look and work the way you like, for every review or for one repository.

`key:settings` opens Settings from a review, and the gear opens it from the Launchpad. A change applies at once and is kept for every review. Type in its search to find a setting on any page.

## Where they're kept

Your settings are in `~/.config/nit/config.toml`. You can edit it by hand: nit reads it again when Settings opens. A repository's `.nit.toml` overrides them for that repository.

## What's in it

- Appearance: a theme for light and one for dark, the code's size, and the layout.
- Diff: what is set aside and what is left out.
- Notifications: when nit tells you something, like someone asking for your review.
- AI and MCP: which AI nit uses, and what your agent's tools may do.
- Languages: the languages nit reads, and the language servers it can ask.
- Connections: your GitHub token and the Open in nit bookmark.
- Commands: your editor, which `key:open-in-editor` opens, and how pull requests are checked out.
- About: your version, updates and every release's notes.

Keyboard shortcuts, at the foot of the list, are on their own page: see [Keyboard](#keyboard).
