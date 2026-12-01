import { useSyncExternalStore } from "react";
import { settingsStore, type Settings } from "./settings";

/** Current settings; re-renders the component when any setting changes. */
export function useSettings(): Settings {
  return useSyncExternalStore(settingsStore.subscribe, settingsStore.get);
}
