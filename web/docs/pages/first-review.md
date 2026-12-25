# Your first review

Run nit in a repository, read the change, and post your review to GitHub.

## Open a review

In a terminal, in your repository:

```sh
nit            # this branch against its default base
nit main       # against another branch or commit
nit 128        # a pull request, by number or URL, in its own worktree
```

nit opens the review in a tab and gives you your terminal back. One nit runs in the background and serves every review until you run `nit stop`.

## Read the change

The changed files are on the left and the diff is on the right. `key:next-file` and `key:prev-file` move between files, and `key:next-change` and `key:prev-change` between changes. `key:viewed` marks a file viewed, and `key:next-unviewed` goes to the next file you haven't viewed.

To see where a name comes from, put the cursor on its line and press `key:definition`. `kbd:Mod+k` finds any file or command.

## Comment

Select lines and press `key:comment`. The comment waits in your review until you post it. More in [Comment as you read](#comments).

## Post your review

`key:review` opens your review: the comments in it, a summary, and Comment, Approve or Request changes. More in [Post your review](#post-review).
