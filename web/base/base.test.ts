import { expect, test } from "bun:test";
import { CancellationTokenSource, disposableTimeout, RunOnceScheduler, retryEachFrame, whenPainted } from "./async";
import { Emitter, Event, onDom } from "./event";
import { DisposableStore, MutableDisposable, toDisposable } from "./lifecycle";

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

test("a store disposes what it holds once, newest first, and at once after it is disposed", () => {
  const order: string[] = [];
  const store = new DisposableStore();
  store.add(toDisposable(() => order.push("first")));
  store.add(toDisposable(() => order.push("second")));
  store.dispose();
  store.dispose();
  expect(order).toEqual(["second", "first"]);
  store.add(toDisposable(() => order.push("late")));
  expect(order).toEqual(["second", "first", "late"]);
});

test("a mutable disposable holds one thing: the next disposes the last", () => {
  const disposed: number[] = [];
  const slot = new MutableDisposable();
  slot.value = toDisposable(() => disposed.push(1));
  slot.value = toDisposable(() => disposed.push(2));
  expect(disposed).toEqual([1]);
  slot.dispose();
  slot.value = toDisposable(() => disposed.push(3));
  expect(disposed).toEqual([1, 2, 3]);
});

test("an emitter tells listeners in order, and one that leaves mid-fire is not told after", () => {
  const emitter = new Emitter<number>();
  const heard: string[] = [];
  const second = { dispose() {} };
  emitter.event((n) => {
    heard.push(`a${n}`);
    second.dispose();
  });
  Object.assign(
    second,
    emitter.event((n) => heard.push(`b${n}`)),
  );
  emitter.fire(1);
  expect(heard).toEqual(["a1"]);
  expect(emitter.hasListeners).toBe(true);
});

test("once, map, filter and any", () => {
  const numbers = new Emitter<number>();
  const others = new Emitter<number>();
  const heard: (number | string)[] = [];
  Event.once(numbers.event)((n) => heard.push(`once${n}`));
  Event.map(
    Event.filter(numbers.event, (n) => n % 2 === 0),
    (n) => n * 10,
  )((n) => heard.push(n));
  const both = Event.any(numbers.event, others.event)((n) => heard.push(`any${n}`));
  numbers.fire(1);
  numbers.fire(2);
  others.fire(3);
  both.dispose();
  others.fire(4);
  expect(heard).toEqual(["once1", "any1", 20, "any2", "any3"]);
});

test("a debounced event fires once with the last value, and not at all once disposed", async () => {
  const typed = new Emitter<string>();
  const heard: string[] = [];
  const subscription = Event.debounced(typed.event, 10)((text) => heard.push(text));
  typed.fire("a");
  typed.fire("ab");
  await wait(30);
  expect(heard).toEqual(["ab"]);
  typed.fire("abc");
  subscription.dispose();
  await wait(30);
  expect(heard).toEqual(["ab"]);
});

test("a timeout disposed first never runs; a scheduler asked twice runs once", async () => {
  let ran = 0;
  disposableTimeout(() => ran++, 5).dispose();
  const scheduler = new RunOnceScheduler(() => ran++, 10);
  scheduler.schedule();
  scheduler.schedule();
  expect(scheduler.isScheduled).toBe(true);
  await wait(30);
  expect(ran).toBe(1);
  expect(scheduler.isScheduled).toBe(false);
  scheduler.schedule();
  scheduler.dispose();
  await wait(30);
  expect(ran).toBe(1);
});

test("cancelling aborts the signal; a DOM listener is removed with its disposable", () => {
  const source = new CancellationTokenSource();
  expect(source.isCancelled).toBe(false);
  source.dispose();
  expect(source.signal.aborted).toBe(true);
  const target = new EventTarget();
  let heard = 0;
  const listener = onDom(target, "ping", () => heard++);
  target.dispatchEvent(new globalThis.Event("ping"));
  listener.dispose();
  target.dispatchEvent(new globalThis.Event("ping"));
  expect(heard).toBe(1);
});

test("a retry each frame stops once it succeeds, or after its frames, or when disposed", async () => {
  Object.assign(globalThis, {
    requestAnimationFrame: (run: () => void) => setTimeout(run, 0),
    cancelAnimationFrame: (handle: number) => clearTimeout(handle),
  });
  let tries = 0;
  retryEachFrame(() => ++tries === 3, 10);
  await wait(30);
  expect(tries).toBe(3);
  let failing = 0;
  retryEachFrame(() => {
    failing++;
    return false;
  }, 4);
  await wait(30);
  expect(failing).toBe(5); // now, and four frames after
  let stopped = 0;
  retryEachFrame(() => {
    stopped++;
    return false;
  }, 10).dispose();
  await wait(30);
  expect(stopped).toBe(1);
});

test("waiting for a paint gives up after a moment where no frame comes (a hidden tab)", async () => {
  const startedAt = performance.now();
  await whenPainted(20);
  expect(performance.now() - startedAt).toBeLessThan(200);
});
