import { create } from "zustand";
import { getAppIcon } from "@/lib/tauri";

const MAX_CACHED_ICONS = 512;
const inFlightRequests = new Map<string, Promise<string | null>>();

export interface AppIconState {
  icons: Record<string, string | null>;
  order: string[];
  generation: number;
  loadIcon: (appId: string) => Promise<string | null>;
  reset: () => void;
}

/** Bounded in-memory cache and in-flight deduplicator for per-app icons. */
export const useAppIconStore = create<AppIconState>((set, get) => ({
  icons: {},
  order: [],
  generation: 0,

  loadIcon: (appId: string) => {
    if (!appId) {
      return Promise.resolve(null);
    }

    const current = get();
    if (Object.prototype.hasOwnProperty.call(current.icons, appId)) {
      return Promise.resolve(current.icons[appId]);
    }

    const existing = inFlightRequests.get(appId);
    if (existing) {
      return existing;
    }

    const requestGen = current.generation;
    const promise = getAppIcon(appId)
      .then((result) => result ?? null)
      .catch(() => null)
      .then((uri) => {
        inFlightRequests.delete(appId);
        set((state) => {
          if (
            state.generation !== requestGen ||
            Object.prototype.hasOwnProperty.call(state.icons, appId)
          ) {
            return state;
          }
          const nextIcons: Record<string, string | null> = {
            ...state.icons,
            [appId]: uri,
          };
          const nextOrder = [...state.order, appId];
          while (nextOrder.length > MAX_CACHED_ICONS) {
            const evicted = nextOrder.shift();
            if (evicted !== undefined) {
              delete nextIcons[evicted];
            }
          }
          return { icons: nextIcons, order: nextOrder };
        });
        return uri;
      });

    inFlightRequests.set(appId, promise);
    return promise;
  },

  reset: () => {
    inFlightRequests.clear();
    set((state) => ({
      icons: {},
      order: [],
      generation: state.generation + 1,
    }));
  },
}));
