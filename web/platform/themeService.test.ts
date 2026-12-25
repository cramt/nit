import { expect, test } from "bun:test";
import { NotificationService, type ToastManager } from "./notificationService";
import { type SavedTheme, ThemeService } from "./themeService";

// The service waits a frame before turning colour transitions back on.
Object.assign(globalThis, {
  requestAnimationFrame: (run: () => void) => setTimeout(run, 0),
  cancelAnimationFrame: (handle: number) => clearTimeout(handle),
});
const wait = (ms = 20) => new Promise((resolve) => setTimeout(resolve, ms));
/** Waits for what the service does in its own time (a theme loads before a save is sent), however busy the machine. */
async function until(done: () => boolean) {
  for (let tries = 0; tries < 300 && !done(); tries++) await wait(10);
}

function fakeRoot() {
  const properties = new Map<string, string>();
  return {
    dataset: {} as Record<string, string>,
    style: {
      colorScheme: "",
      setProperty: (key: string, value: string) => void properties.set(key, value),
      removeProperty: (key: string) => void properties.delete(key),
    },
    offsetWidth: 0,
    properties,
  };
}

function setUp(saved: SavedTheme | null, answer: () => Promise<unknown>) {
  const toasts: string[] = [];
  const manager = { add: (t: { title: string }) => void toasts.push(t.title) } as unknown as ToastManager;
  const root = fakeRoot();
  const sent: SavedTheme[] = [];
  const themes = new ThemeService(
    new NotificationService(manager),
    (theme) => {
      sent.push(theme);
      return answer();
    },
    saved,
    { root: root as never, startViewTransition: () => null },
  );
  return { themes, toasts, root, sent };
}

const DARK: SavedTheme = { mode: "dark", lightThemeName: "pierre-light", darkThemeName: "pierre-dark" };

test("the saved choice is put on the page as it starts", () => {
  const { themes, root } = setUp(DARK, async () => ({}));
  expect(themes.controller.getState().mode).toBe("dark");
  expect(root.dataset.scheme).toBe("dark");
  expect(root.style.colorScheme).toBe("dark");
  themes.dispose();
});

test("a refused save puts back the last saved choice and says why: by the row if one listens, else a toast", async () => {
  const { themes, toasts, sent } = setUp(DARK, async () => {
    throw new Error("the file is read-only");
  });
  await themes.selectColorMode("light");
  await until(() => toasts.length > 0);
  expect(sent.at(-1)?.mode).toBe("light");
  expect(themes.controller.getState().mode).toBe("dark");
  expect(themes.refusal).toBe("the file is read-only");
  expect(toasts).toEqual(["Couldn't save the theme: the file is read-only"]);

  const row = themes.onDidChangeRefusal(() => {});
  await themes.selectColorMode("light");
  // The refusal is handled in the same turn the save is answered: one more turn and it is done.
  await until(() => sent.length === 2);
  await wait();
  expect(toasts.length).toBe(1);
  row.dispose();
  themes.dispose();
});

test("a theme chosen elsewhere is shown without being saved again", async () => {
  const { themes, sent } = setUp(DARK, async () => ({}));
  await wait(200); // the other scheme's theme preloads, as it has long before in the page
  const before = sent.length;
  themes.applySharedTheme({ ...DARK, mode: "light" });
  await wait();
  expect(themes.controller.getState().mode).toBe("light");
  expect(sent.length).toBe(before);
  themes.dispose();
});
