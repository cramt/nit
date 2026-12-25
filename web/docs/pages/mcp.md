# nit for your agent

Give your own coding agent the code tools nit's AI uses, over MCP. It's part of nit Pro.

## Add it

```sh
claude mcp add nit -- nit mcp
```

`nit mcp add claude-desktop` or `nit mcp add opencode` adds it to those apps. Started outside a repository, the tools follow the review open in nit.

## The tools

Each tool does one job: `review`, `impact`, `diff`, `read`, `symbol`, `search`, `checks` and `source`. Together they tell your agent what a change can break, which checks failed, the diff by syntax with reformatting set aside, and a dependency's own source at the version you use.

The `comment` tool leaves the agent's comments in nit as drafts, for you to keep or drop.

## Your comments, worked through

On a review of your own branch, your agent can work through your comments. Tell it to: the Agent button at the foot of the file list has the line to paste, "Work through my comments in nit". Its `comments` tool hands over the open ones, it changes the code, and its `reply` tool answers under each comment with the files it changed. The review takes those changes in as the answer arrives, or once you're done writing; the bar over the code counts them, a dot marks each file, and Show (`r`) opens just those changes. Resolve (`x`) and the comment goes; reply (`r`) and it goes back to the agent. While it waits for more, new comments reach it once you're done writing them.

`comment` and `reply` are the only tools that write, and only to nit. Nothing posts to GitHub.

## Skills

`nit mcp skill` installs five skills that teach an agent when to use the tools: `nit-review-pr`, `nit-what-breaks`, `nit-ci-to-diff`, `nit-library-source` and `nit-pr-body`. They go in `~/.agents/skills`, where Codex, Cursor, Gemini CLI and opencode read them, and are linked into Claude Code's.

Settings → MCP says what the tools may do, like fetch a dependency's source that isn't installed.
