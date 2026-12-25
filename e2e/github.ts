// GitHub as a test nit sees it: pull request #7 of the test's repository under acme, its review
// threads, and the pull requests waiting on you. It answers the calls nit makes and nothing more;
// tests change its state directly, and what nit posts lands in `threads`.

import { createServer, type IncomingMessage, type ServerResponse } from "node:http";

export interface Thread {
  id: string;
  path: string;
  line: number | null;
  side?: "LEFT" | "RIGHT";
  startLine?: number | null;
  body: string;
  author?: string;
  resolved?: boolean;
  outdated?: boolean;
  file?: boolean;
}

export interface Waiting {
  number: number;
  title: string;
}

export interface FakeGitHub {
  url: string;
  /** The pull request's newest commit; nit compares it with the checkout. */
  head: string;
  /** Whether the pull request is open. A branch's list has only open ones, as nit asks for it. */
  prState: "OPEN" | "MERGED";
  /** Where the repository's main is, which nit asks before fetching it. */
  main: string;
  threads: Thread[];
  waiting: Waiting[];
  /** When set, the search for waiting pull requests answers 503. */
  down: boolean;
  /** When set, a review is refused with these words, as GitHub refuses one it won't take. */
  refuseReview: string | null;
  /** The pull request's description, as its author wrote it. */
  description: string;
  reset(head: string, main: string): void;
  close(): Promise<void>;
}

const page = { hasNextPage: false, endCursor: null };

function threadNode(t: Thread) {
  return {
    id: t.id,
    isResolved: t.resolved ?? false,
    isOutdated: t.outdated ?? false,
    path: t.path,
    line: t.line,
    startLine: t.startLine ?? null,
    diffSide: t.side ?? "RIGHT",
    subjectType: t.file ? "FILE" : "LINE",
    comments: {
      pageInfo: page,
      nodes: [
        {
          id: `${t.id}-c`,
          body: t.body,
          createdAt: "2026-11-20T10:00:00Z",
          url: `https://github.com/acme/shop/pull/7#${t.id}`,
          author: { login: t.author ?? "ann", avatarUrl: "" },
        },
      ],
    },
  };
}

export async function startGitHub(): Promise<FakeGitHub> {
  let made = 0;
  const state = {
    head: "",
    main: "",
    prState: "OPEN" as "OPEN" | "MERGED",
    threads: [] as Thread[],
    waiting: [] as Waiting[],
    down: false,
    refuseReview: null as string | null,
    description: "",
  };

  const graphql = (query: string, variables: Record<string, unknown>) => {
    const pr = (fields: object) => ({ data: { repository: { pullRequest: fields } } });
    if (query.trimStart().startsWith("mutation")) {
      const name = query.match(/(\w+)\(input/)?.[1] ?? "unknown";
      if (name === "addPullRequestReviewThread") {
        const input = variables.input as {
          path: string;
          line?: number;
          side?: "LEFT" | "RIGHT";
          startLine?: number;
          body: string;
          subjectType?: string;
        };
        state.threads.push({
          id: `posted-${++made}`,
          path: input.path,
          line: input.line ?? null,
          side: input.side,
          startLine: input.startLine,
          body: input.body,
          author: "me",
          file: input.subjectType === "FILE",
        });
        return { data: { addPullRequestReviewThread: { thread: { id: `posted-${made}` } } } };
      }
      if (name === "addPullRequestReview" && state.refuseReview)
        return { data: { addPullRequestReview: null }, errors: [{ message: state.refuseReview }] };
      if (name === "addPullRequestReview")
        return { data: { addPullRequestReview: { pullRequestReview: { id: "review-1" } } } };
      if (name === "submitPullRequestReview")
        return {
          data: { submitPullRequestReview: { pullRequestReview: { url: "https://github.com/acme/shop/pull/7" } } },
        };
      return { data: { [name]: { thread: { id: variables.id }, comment: { id: "c" } } } };
    }
    if (query.includes("states: PENDING")) return pr({ reviews: { nodes: [] } });
    if (query.includes("viewerViewedState"))
      return pr({ headRefOid: state.head, files: { pageInfo: page, nodes: [] } });
    if (query.includes("reviewThreads"))
      return pr({ reviewThreads: { pageInfo: page, nodes: state.threads.map(threadNode) } });
    if (query.includes("statusCheckRollup"))
      return pr({
        title: "Totals round to cents",
        state: state.prState,
        body: state.description,
        headRefOid: state.head,
        baseRefName: "main",
        isDraft: false,
        createdAt: "2026-11-01T00:00:00Z",
        author: { login: "ann", avatarUrl: "" },
        reviewDecision: "REVIEW_REQUIRED",
        mine: { nodes: [] },
        commits: { nodes: [] },
      });
    if (query.includes("search(")) return { data: { search: { nodes: [] } } };
    if (query.includes("viewer"))
      return {
        data: {
          viewer: { login: "me" },
          repository: {
            pullRequest: {
              id: "PR_7",
              number: 7,
              title: "Totals round to cents",
              url: "https://github.com/acme/shop/pull/7",
              state: state.prState,
              headRefOid: state.head,
            },
          },
        },
      };
    return { data: {} };
  };

  const rest = (path: string): [number, unknown] => {
    if (/^\/repos\/acme\/[\w.-]+\/pulls\?/.test(path)) return [200, state.prState === "OPEN" ? [{ number: 7 }] : []];
    const commit = /^\/repos\/acme\/[\w.-]+\/commits\/(\w+)\/pulls/.exec(path);
    if (commit)
      return commit[1] === state.head
        ? [200, [{ number: 7, head: { label: "acme:feat" } }]]
        : [422, { message: `No commit found for SHA: ${commit[1]}` }];
    const pull = /^\/repos\/(acme\/[\w.-]+)\/pulls\/7(?:$|\?)/.exec(path);
    if (pull)
      return [
        200,
        {
          number: 7,
          title: "Totals round to cents",
          state: "open",
          html_url: `https://github.com/${pull[1]}/pull/7`,
          merged_at: null,
          head: { ref: "feat", sha: state.head, repo: { full_name: pull[1] } },
          base: { ref: "main" },
        },
      ];
    if (/^\/repos\/acme\/[\w.-]+\/git\/ref\/heads\/main$/.test(path)) return [200, { object: { sha: state.main } }];
    if (path.startsWith("/search/issues")) {
      if (state.down) return [503, { message: "Service unavailable" }];
      return [
        200,
        {
          items: state.waiting.map((w) => ({
            repository_url: "https://api.github.com/repos/acme/shop",
            number: w.number,
            title: w.title,
            html_url: `https://github.com/acme/shop/pull/${w.number}`,
            user: { login: "ann" },
            updated_at: "2026-11-30T00:00:00Z",
            draft: false,
          })),
        },
      ];
    }
    return [200, []];
  };

  const answer = (res: ServerResponse, status: number, body: unknown) => {
    res.writeHead(status, { "content-type": "application/json" });
    res.end(JSON.stringify(body));
  };

  const server = createServer(async (req: IncomingMessage, res) => {
    if (req.method === "POST") {
      let text = "";
      for await (const chunk of req) text += chunk;
      const { query, variables } = JSON.parse(text);
      return answer(res, 200, graphql(query, variables ?? {}));
    }
    const [status, body] = rest(req.url ?? "/");
    answer(res, status, body);
  });
  await new Promise<void>((done) => server.listen(0, "127.0.0.1", done));
  const address = server.address();
  const port = typeof address === "object" && address ? address.port : 0;

  return Object.assign(state, {
    url: `http://127.0.0.1:${port}`,
    reset(head: string, main: string) {
      Object.assign(state, {
        head,
        main,
        prState: "OPEN",
        threads: [],
        waiting: [],
        down: false,
        refuseReview: null,
        description: "",
      });
    },
    close: () => new Promise<void>((done) => server.close(() => done())),
  });
}
