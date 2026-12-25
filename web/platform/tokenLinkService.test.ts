import { expect, test } from "bun:test";
import type { At } from "./api";
import type { IHoverService } from "./hoverService";
import { TokenLinkService } from "./tokenLinkService";

const wait = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));

function fakeToken() {
  const attributes = new Set<string>();
  return {
    setAttribute: (key: string) => void attributes.add(key),
    removeAttribute: (key: string) => void attributes.delete(key),
    toggleAttribute: (key: string, on: boolean) => void (on ? attributes.add(key) : attributes.delete(key)),
    isLinked: () => attributes.has("data-nit-link"),
  } as unknown as Element & { isLinked(): boolean };
}

const key = (type: string, held: boolean) => Object.assign(new Event(type), { metaKey: held, ctrlKey: false });
const pointer = (held: boolean) => ({ metaKey: held, ctrlKey: false }) as PointerEvent;
const at: At = { path: "a.ts", side: "additions", line: 4 };

function setUp() {
  const hovered: string[] = [];
  const hover = {
    enterWord: () => void hovered.push("enter"),
    leaveWord: () => void hovered.push("leave"),
  } as unknown as IHoverService;
  const window = new EventTarget();
  // `useState` starts at column 8 on line 4; nothing else on it is an identifier.
  const links = new TokenLinkService(
    hover,
    async () => [{ name: "useState", col: 8 }],
    () => false,
    window,
  );
  return { links, hovered, window };
}

test("holding ⌘ over an identifier underlines it, and letting go or leaving the window removes it", async () => {
  const { links, hovered, window } = setUp();
  const token = fakeToken();
  links.enterToken(token, pointer(false), at, 10);
  await wait();
  expect(token.isLinked()).toBe(false);
  expect(hovered).toEqual(["enter"]);

  window.dispatchEvent(key("keydown", true));
  await wait();
  expect(token.isLinked()).toBe(true);
  window.dispatchEvent(key("keyup", false));
  await wait();
  expect(token.isLinked()).toBe(false);

  window.dispatchEvent(key("keydown", true));
  await wait();
  window.dispatchEvent(new Event("blur"));
  await wait();
  expect(token.isLinked()).toBe(false);
  links.dispose();
});

test("a word that isn't an identifier is never a link, and ⌘-click knows which are", async () => {
  const { links } = setUp();
  const token = fakeToken();
  links.enterToken(token, pointer(true), at, 2);
  await wait();
  expect(token.isLinked()).toBe(false);
  expect(await links.isIdentifierAt(at, 9)).toBe(true);
  expect(await links.isIdentifierAt(at, 16)).toBe(false);
  links.leaveToken(token);
  links.dispose();
});
