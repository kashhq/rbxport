/**
 * Whether a controller is connected, for the parts of the window outside the
 * bridge. Its one writer is `usePerformBridge.ts`; `ModeSwitch.tsx` reads it.
 */
import { useSyncExternalStore } from "react";

let connected: string | null = null;
const listeners = new Set<() => void>();

/** The connected controller's port name, or null. */
export function publishController(name: string | null): void {
  if (connected === name) return;
  connected = name;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function useController(): string | null {
  return useSyncExternalStore(subscribe, () => connected);
}
