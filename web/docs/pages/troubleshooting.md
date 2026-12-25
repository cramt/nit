# When something goes wrong

What to try when nit doesn't answer, a page breaks, or GitHub won't load.

## nit didn't answer

If nit stopped, run `nit` in a terminal. The tab loads again by itself once nit is back.

## See what nit logged

`nit logs` shows what the server logged, and `nit logs -f` keeps following it. `nit --attach` opens the review and keeps the terminal: you see the log, and `o` opens the tab and `r` restarts the server.

## Start again

`nit stop` stops the server and every agent and language server it runs. The next `nit` starts it again. Your reviews, drafts and settings are kept.

## GitHub didn't answer

The Launchpad says so beside its title; point at it to see why. Check that nit can sign in: your `gh` login, or a token in Settings → Connections.

## Something broke on this page

Your comments are saved. Reload the page.

## Help for a command

`nit <command> --help` says what a command is for, its options and examples.
