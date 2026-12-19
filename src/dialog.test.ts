// @vitest-environment jsdom
// Questions asked one after another (src/components/Dialog.tsx), as before quitting or installing an update.
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, expect, it } from "vitest";
import { useDialog } from "./components/Dialog";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let ask: ReturnType<typeof useDialog>[1];
function Host() {
  const [dialog, open] = useDialog();
  ask = open;
  return dialog;
}
const confirm = (title: string) => new Promise<boolean>((resolve) => ask({ title, confirm: "Go on", onSubmit: () => resolve(true), onCancel: () => resolve(false) }));

let box: HTMLElement;
let root: ReturnType<typeof createRoot>;
beforeEach(async () => {
  box = document.body.appendChild(document.createElement("div"));
  root = createRoot(box);
  await act(async () => root.render(createElement(Host)));
});
afterEach(async () => {
  await act(async () => root.unmount());
  box.remove();
});
const goOn = () =>
  act(async () => {
    [...box.querySelectorAll("button")].find((b) => b.textContent === "Go on")!.click();
    await new Promise((r) => setTimeout(r, 20));
  });

// The same title twice too: the dialog then stays the same component
it.each([["first", "second"], ["same", "same"]])("shows the next question after the first is confirmed (%s, %s)", async (a, b) => {
  let result: boolean | "pending" = "pending";
  await act(async () => {
    void (async () => {
      result = (await confirm(a)) && (await confirm(b));
    })();
  });
  expect(box.textContent).toContain(a);
  await goOn();
  expect(box.textContent).toContain(b);
  expect(result).toBe("pending");
  await goOn();
  expect(box.textContent).toBe("");
  expect(result).toBe(true);
});
