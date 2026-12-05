import { create } from "zustand";
import { getConnections } from "@/lib/tauri";
import type { ConnectionInfo } from "@/types/generated/ConnectionInfo";
import type { ConnectionPage } from "@/types/generated/ConnectionPage";

export interface ConnectionsState {
  page: ConnectionPage | null;
  appId: string;
  states: string[];
  search: string;
  includeListening: boolean;
  loading: boolean;
  error: string | null;
  isHoveringTable: boolean;
  frozenOrder: string[] | null;
  refresh: () => Promise<void>;
  setAppId: (appId: string) => void;
  toggleState: (stateName: string) => void;
  clearStates: () => void;
  setSearch: (search: string) => void;
  setIncludeListening: (include: boolean) => void;
  setHoveringTable: (hovering: boolean) => void;
  reset: () => void;
}

const INITIAL_STATE = {
  page: null as ConnectionPage | null,
  appId: "",
  states: [] as string[],
  search: "",
  includeListening: false,
  loading: false,
  error: null as string | null,
  isHoveringTable: false,
  frozenOrder: null as string[] | null,
};

let activeRequestSeq = 0;

export function selectOrderedConnections(
  page: ConnectionPage | null,
  isHoveringTable: boolean,
  frozenOrder: string[] | null,
): ConnectionInfo[] {
  const items = page?.items ?? [];
  if (!isHoveringTable || !frozenOrder || frozenOrder.length === 0) {
    return items;
  }
  const byCookie = new Map(items.map((item) => [item.cookie, item]));
  const ordered: ConnectionInfo[] = [];
  for (const cookie of frozenOrder) {
    const found = byCookie.get(cookie);
    if (found) {
      ordered.push(found);
      byCookie.delete(cookie);
    }
  }
  for (const newcomer of byCookie.values()) {
    ordered.push(newcomer);
  }
  return ordered;
}

export const useConnectionsStore = create<ConnectionsState>()((set, get) => ({
  ...INITIAL_STATE,

  refresh: async () => {
    const seq = ++activeRequestSeq;
    const { appId, states, search, includeListening } = get();
    set({ loading: true });
    try {
      const next = await getConnections({
        ...(appId ? { appId } : {}),
        ...(states.length > 0 ? { state: states } : {}),
        ...(search.trim() ? { search: search.trim() } : {}),
        limit: 200,
        offset: 0,
        includeListening,
      });
      if (seq !== activeRequestSeq) {
        return;
      }
      set((state) => ({
        page: next,
        loading: false,
        error: null,
        frozenOrder: state.isHoveringTable
          ? (state.frozenOrder ?? next.items.map((i) => i.cookie))
          : null,
      }));
    } catch (err: unknown) {
      if (seq !== activeRequestSeq) {
        return;
      }
      set({
        loading: false,
        error:
          err instanceof Error ? err.message : "Failed to load connections",
      });
    }
  },

  setAppId: (appId) => {
    set({ appId, frozenOrder: null });
    void get().refresh();
  },

  toggleState: (stateName) => {
    set((state) => {
      const exists = state.states.includes(stateName);
      const next = exists
        ? state.states.filter((s) => s !== stateName)
        : [...state.states, stateName];
      return { states: next, frozenOrder: null };
    });
    void get().refresh();
  },

  clearStates: () => {
    set({ states: [], frozenOrder: null });
    void get().refresh();
  },

  setSearch: (search) => {
    set({ search, frozenOrder: null });
    void get().refresh();
  },

  setIncludeListening: (includeListening) => {
    set({ includeListening });
    void get().refresh();
  },

  setHoveringTable: (hovering) =>
    set((state) => ({
      isHoveringTable: hovering,
      frozenOrder: hovering
        ? (state.frozenOrder ?? state.page?.items.map((i) => i.cookie) ?? null)
        : null,
    })),

  reset: () => {
    activeRequestSeq += 1;
    set({ ...INITIAL_STATE });
  },
}));
