# The Launchpad

nit's home page lists your reviews, the comments you haven't posted, and the pull requests waiting for you.

It is at `http://nit.localhost:5486`. Your reviews are grouped by repository, newest first, each with the comments you haven't posted yet. Type in the search box to filter them.

## Waiting for you

Pull requests that ask for your review are listed too. nit asks GitHub for them when the page opens, and again when you press `kbd:r`. If GitHub doesn't answer, the Launchpad says so beside its title.

## Keys

| Key | What it does |
| --- | --- |
| `kbd:j` `kbd:k` | Move down and up the list |
| `kbd:Enter` | Open the review |
| `kbd:e` | Archive the review |
| `kbd:Mod+z` | Undo |
| `kbd:r` | Ask GitHub again |

## Open a pull request from GitHub

On a Mac, put `nit://` in front of a pull request's address to open it in nit, as in `nit://github.com/acme/shop/pull/7`. The Open in nit bookmark, in Settings → Connections, does this from the pull request's page.
