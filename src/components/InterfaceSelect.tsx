import { useEffect, useMemo, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { listInterfaces } from "@/lib/tauri";
import { ALL_INTERFACES_KEY, useNetworkStore } from "@/store/networkStore";

const EMPTY_NAMES: string[] = [];

interface InterfaceSelectProps {
  /** Controlled interface value (`"all"` for aggregate). Defaults to Live store selection. */
  value?: string;
  /** Controlled change handler. Defaults to Live store `selectInterface`. */
  onValueChange?: (value: string) => void;
  /** Additional interface names (e.g. historical interfaces) to merge into options. */
  extraInterfaces?: string[];
  /** Accessible label for the select trigger. */
  ariaLabel?: string;
  /** Optional width/class override for the trigger. */
  className?: string;
}

/** Dropdown selector for choosing `"all"` (aggregate) or a specific network interface. */
export function InterfaceSelect({
  value,
  onValueChange,
  extraInterfaces = EMPTY_NAMES,
  ariaLabel = "Network interface",
  className = "w-48 bg-background",
}: InterfaceSelectProps = {}) {
  const storeSelected = useNetworkStore((state) => state.selectedInterface);
  const storeSelect = useNetworkStore((state) => state.selectInterface);
  const tickInterfaces = useNetworkStore(
    useShallow(
      (state) => state.latestTick?.interfaces.map((i) => i.name) ?? EMPTY_NAMES,
    ),
  );
  const [initialInterfaces, setInitialInterfaces] = useState<string[]>([]);

  useEffect(() => {
    let cancelled = false;
    void listInterfaces()
      .then((names) => {
        if (!cancelled) {
          setInitialInterfaces(names);
        }
      })
      .catch((err: unknown) => {
        console.error("Failed to list interfaces:", err);
      });

    return () => {
      cancelled = true;
    };
  }, []);

  const options = useMemo(() => {
    const merged = new Set<string>([
      ...initialInterfaces,
      ...tickInterfaces,
      ...extraInterfaces,
    ]);
    return Array.from(merged).sort();
  }, [extraInterfaces, initialInterfaces, tickInterfaces]);

  const activeValue = value ?? storeSelected;
  const handleChange = onValueChange ?? storeSelect;

  return (
    <Select value={activeValue} onValueChange={handleChange}>
      <SelectTrigger aria-label={ariaLabel} className={className}>
        <SelectValue placeholder="All interfaces" />
      </SelectTrigger>
      <SelectContent position="popper">
        <SelectItem value={ALL_INTERFACES_KEY}>All interfaces</SelectItem>
        {options.map((name) => (
          <SelectItem key={name} value={name}>
            {name}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
