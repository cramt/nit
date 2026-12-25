import { web } from "@e2e-dev/web";
import type { E2EConfig } from "e2e";

// Each worker starts its own nit on a free port (test.ts), so the address here is only where
// pages open from: tests open the sign-in link nit gives for each review.
export default {
  tests: ["**/*.e2e.ts"],
  targets: [
    {
      engine: web({ viewport: { width: 1400, height: 900 } }),
      app: {
        url: "http://nit.localhost",
        // A test reads what nit copied, as a paste would.
        permissions: { "clipboard-read": "grant", "clipboard-write": "grant" },
      },
    },
  ],
  timeout: 60_000,
} satisfies E2EConfig;
