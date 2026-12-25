# Ask and co-review

With nit Pro, the AI answers questions about the code and reviews the change with you. It never posts, approves or changes code by itself.

## Ask about lines

Select lines and press `key:ask`. The AI reads the code around them with the same go to definition and search you use, checks the project's guidelines, and answers under the lines.

## Co-review

Co-review the diff, in `kbd:Mod+k`, reviews the whole change. Three reviewers read each part from a different angle, and each finding is checked against the code before you see it.

Findings show as proposed comments. `key:accept-proposal` keeps one, and you can edit or drop it. `key:next-finding` and `key:prev-finding` move between findings, and `key:coreview-summary` goes to the co-review's summary. `key:agent-panel` opens the AI panel, with everything the AI is doing.

## Learn from past reviews

Learn from past reviews, in `kbd:Mod+k`, reads the review threads of your repository's last 50 merged pull requests. It adds the problems reviewers raised more than once to REVIEW.md, and the co-review checks every change against them. It needs a GitHub sign-in.

## Turn comments into code

`key:agent-apply` hands your comments to Claude Code, which makes the changes in your working tree. You review them in the diff like any other change.

## Which AI

Pick it in Settings → AI:

- The coding agent you're signed in to: Claude Code or Codex.
- An API key: Anthropic, OpenAI, or any server that speaks OpenAI's chat API, like OpenRouter, Ollama or LM Studio.
- Any agent that speaks the Agent Client Protocol, by the command that starts it.

The AI runs on your own plan or key, so nit adds no AI bill.
