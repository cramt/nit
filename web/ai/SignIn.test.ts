import { expect, test } from "bun:test";

// The dialog reads its query from platform/query, which reads the page's address and the window's
// width as it loads.
Object.assign(globalThis, {
  location: { pathname: "/" },
  matchMedia: () => ({ matches: false, addEventListener() {} }),
});
const { signInStep } = await import("./SignIn");
Reflect.deleteProperty(globalThis, "matchMedia");

test("a sign-in reruns the job only once it is seen to happen, so an expired login that reads as signed in never loops", () => {
  expect(signInStep(false, undefined)).toBe("wait");
  expect(signInStep(false, false)).toBe("wait");
  expect(signInStep(true, true)).toBe("retry");
  // Signed in when the dialog opens, and again when a failed rerun opens it afresh: you're asked.
  expect(signInStep(false, true)).toBe("signedIn");
});
