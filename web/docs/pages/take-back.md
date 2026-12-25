# Take a change back

Put the base's lines back, or apply a suggested change, in your working tree.

## Revert a change

With the cursor on a change, `key:revert-change` puts the base's lines back in your working tree. A toast undoes it, and nothing is written if the file changed since the diff was read.

## Apply a suggestion

On a comment that suggests a change, `key:apply-suggestion` writes it into your working tree.

Both leave the commit to you.
