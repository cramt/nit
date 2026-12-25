import { expect, test } from "bun:test";
import type { At } from "./api";
import { HoverService } from "./hoverService";

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** A word on the page: enough of an element for the service to mark it and place the card. */
function fakeWord(name: string) {
  const attributes = new Set<string>();
  return {
    name,
    setAttribute: (key: string) => void attributes.add(key),
    removeAttribute: (key: string) => void attributes.delete(key),
    isMarked: () => attributes.has("data-nit-hover"),
    getBoundingClientRect: () => ({ top: 0, left: 0, bottom: 0, right: 0 }),
  } as unknown as Element & { name: string; isMarked(): boolean };
}

const at = (line: number): At => ({ path: "a.ts", side: "additions", line });

function setUp() {
  const asked: number[] = [];
  const window = new EventTarget();
  const hover = new HoverService(async (where) => {
    asked.push(where.line);
    return { markdown: `card for line ${where.line}` };
  }, window);
  return { hover, asked, window };
}

test("passing over a word shows nothing; resting shows its card; the next word's follows at once", async () => {
  const { hover, asked } = setUp();
  const first = fakeWord("first");
  const second = fakeWord("second");
  hover.enterWord(first, at(1), 0);
  await wait(100);
  hover.leaveWord(first);
  await wait(400);
  expect(asked).toEqual([]);

  hover.enterWord(first, at(2), 0);
  await wait(350);
  expect(hover.card?.markdown).toBe("card for line 2");
  expect(first.isMarked()).toBe(true);

  hover.leaveWord(first);
  hover.enterWord(second, at(3), 0);
  await wait(20);
  expect(hover.card?.markdown).toBe("card for line 3");
  expect(first.isMarked()).toBe(false);
  hover.dispose();
});

test("the card stays while the pointer is in it, and goes when it leaves or the page is scrolled", async () => {
  const { hover, window } = setUp();
  const word = fakeWord("word");
  hover.pinCard(word, "a package");
  hover.leaveWord(word);
  hover.setPointerInCard(true);
  await wait(200);
  expect(hover.card?.isPinned).toBe(true);
  hover.setPointerInCard(false);
  hover.leaveWord(null);
  await wait(200);
  expect(hover.card).toBeNull();

  hover.pinCard(word, "a package");
  window.dispatchEvent(new Event("wheel"));
  expect(hover.card).toBeNull();
  hover.dispose();
  hover.pinCard(word, "after");
  window.dispatchEvent(new Event("wheel"));
  expect(hover.card?.markdown).toBe("after"); // disposed: nothing listens any more
});

test("expanding puts the small card away, and no card opens behind the expanded one until it closes", async () => {
  const { hover, asked } = setUp();
  const word = fakeWord("word");
  hover.pinCard(word, "a long hover");
  hover.expandCard();
  expect(hover.card).toBeNull();
  expect(hover.expandedCard?.markdown).toBe("a long hover");
  hover.enterWord(fakeWord("behind"), at(7), 0);
  hover.pinCard(word, "another");
  await wait(350);
  expect(asked).toEqual([]);
  expect(hover.card).toBeNull();
  hover.closeExpandedCard();
  expect(hover.expandedCard).toBeNull();
  hover.enterWord(fakeWord("after"), at(8), 0);
  await wait(350);
  expect(asked).toEqual([8]);
  hover.dispose();
});

test("a pinned card outlives the hover answer already on its way, and an answer for a card put away stays away", async () => {
  let answer: (markdown: string | null) => void = () => {};
  const window = new EventTarget();
  const hover = new HoverService(
    () =>
      new Promise<string | null>((resolve) => {
        answer = resolve;
      }).then((markdown) => (markdown ? { markdown } : null)),
    window,
  );
  const word = fakeWord("react");
  // Rested on long enough that the language server is being asked, then clicked.
  hover.enterWord(word, at(1), 0);
  await wait(350);
  hover.pinCard(word, "asking the registry");
  answer(null); // the server says nothing about a string
  await wait(10);
  expect(hover.card?.markdown).toBe("asking the registry");
  // The registry answers while the card shows: it is filled in.
  hover.updatePinnedCard(word, "react 18");
  expect(hover.card?.markdown).toBe("react 18");
  // Put away (a scroll), then a late answer: the card doesn't come back.
  window.dispatchEvent(new Event("wheel"));
  expect(hover.card).toBeNull();
  hover.updatePinnedCard(word, "late");
  expect(hover.card).toBeNull();
  hover.dispose();
});

test("Esc with a card showing closes the card and goes no further; with none it is left alone", () => {
  const { hover, window } = setUp();
  const word = fakeWord("x");
  const press = () => {
    const event = new Event("keydown") as Event & { key: string };
    event.key = "Escape";
    let stopped = false;
    event.stopPropagation = () => {
      stopped = true;
    };
    window.dispatchEvent(event);
    return stopped;
  };
  hover.pinCard(word, "card");
  expect(press()).toBe(true);
  expect(hover.card).toBeNull();
  expect(press()).toBe(false);
  hover.dispose();
});
