import { expect, test } from "bun:test";
import { ownerAvatar } from "./owner";

test("a GitHub pull request's owner has a picture on its host, an organisation or a person alike", () => {
  expect(ownerAvatar("https://github.com/acme/shop/pull/2139")).toBe("https://github.com/acme.png?size=64");
  expect(ownerAvatar("https://github.com/sidwebworks/nit/pull/7#discussion_r1")).toBe(
    "https://github.com/sidwebworks.png?size=64",
  );
  expect(ownerAvatar("https://git.example.com/team/app/pull/3")).toBe("https://git.example.com/team.png?size=64");
});

test("no pull request, or one that isn't on GitHub, has no picture, so nit's own icon stays", () => {
  expect(ownerAvatar(null)).toBeNull();
  expect(ownerAvatar("https://gitlab.com/team/app/-/merge_requests/3")).toBeNull();
  expect(ownerAvatar("https://gitea.example.com/team/app/pulls/3")).toBeNull();
  expect(ownerAvatar("https://github.com/acme/shop")).toBeNull();
});
