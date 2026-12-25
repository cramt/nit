# Less to read

nit puts the files worth reading first, and shows you only what changed since you last looked.

## Set aside

Lockfiles, generated code and changes that only reformat are set aside at the end of the file list, so they don't stand between you and the code. Settings → Diff says what is set aside and what is left out.

## Viewed

`key:viewed` marks a file viewed. If it changes after that, nit shows you only the new change, and `key:next-changed-since-viewed` goes to the next file like that. `key:viewed-all` marks every shown file viewed, and `key:viewed-clear` clears every mark.

On a pull request, files you mark viewed are marked on GitHub too, where only you see them. You can turn that off in Settings → Connections.

## A reading order

With nit Pro, the AI can suggest an order to read the files in. Ask for it at the top of the file list, or with Ask AI for a reading order in `kbd:Mod+k`.
