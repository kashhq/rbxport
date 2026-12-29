/** @vitest-environment jsdom */
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { publishController } from "./connection";
import { ModeSwitch } from "./ModeSwitch";

const runCommand = vi.hoisted(() => vi.fn(() => true));
vi.mock("@/lib/commands", () => ({ runCommand }));

declare global {
  var IS_REACT_ACT_ENVIRONMENT: boolean;
}

let root: Root;
let box: HTMLElement;
const offer = () => box.querySelector('[data-testid="controller-offer"]');
const show = (performing: boolean) => act(() => root.render(<ModeSwitch performing={performing} />));

beforeEach(() => {
  globalThis.IS_REACT_ACT_ENVIRONMENT = true;
  runCommand.mockClear();
  box = document.createElement("div");
  root = createRoot(box);
});
afterEach(() => {
  act(() => {
    root.unmount();
    publishController(null);
  });
});

it("offers PERFORM when a controller connects, and never switches by itself", () => {
  show(false);
  expect(offer()).toBeNull();
  act(() => publishController("DDJ-FLX4"));
  expect(offer()).not.toBeNull();
  expect(runCommand).not.toHaveBeenCalled();
  show(true);
  expect(offer()).toBeNull();
});

it("runs the command only for the side that is not showing", () => {
  show(false);
  const [library, perform] = [...box.querySelectorAll("button")];
  act(() => library?.click());
  expect(runCommand).not.toHaveBeenCalled();
  act(() => perform?.click());
  expect(runCommand).toHaveBeenCalledExactlyOnceWith("togglePerformMode");
});
