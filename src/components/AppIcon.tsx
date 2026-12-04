import { useEffect, useState } from "react";
import { AppWindow } from "lucide-react";
import { cn } from "@/lib/utils";
import { useAppIconStore } from "@/store/appIconStore";

export interface AppIconProps {
  appId: string;
  name: string;
  size?: number;
  className?: string;
}

const FALLBACK_TONES = [
  "bg-sky-500/15 text-sky-600 dark:text-sky-400",
  "bg-emerald-500/15 text-emerald-600 dark:text-emerald-400",
  "bg-amber-500/15 text-amber-600 dark:text-amber-400",
  "bg-violet-500/15 text-violet-600 dark:text-violet-400",
  "bg-rose-500/15 text-rose-600 dark:text-rose-400",
];

function toneClassFor(appId: string): string {
  let hash = 0;
  for (let i = 0; i < appId.length; i += 1) {
    hash = (hash * 31 + appId.charCodeAt(i)) | 0;
  }
  const index = Math.abs(hash) % FALLBACK_TONES.length;
  return FALLBACK_TONES[index];
}

/** Lazy-loads, caches, and renders an application's icon with a crisp Lucide fallback. */
export function AppIcon({ appId, name, size = 20, className }: AppIconProps) {
  const iconUri = useAppIconStore((state) => state.icons[appId]);
  const hasEntry = useAppIconStore((state) =>
    Object.prototype.hasOwnProperty.call(state.icons, appId),
  );
  const loadIcon = useAppIconStore((state) => state.loadIcon);
  const [failedUri, setFailedUri] = useState<string | null>(null);

  useEffect(() => {
    if (!hasEntry) {
      void loadIcon(appId);
    }
  }, [appId, hasEntry, loadIcon]);

  if (iconUri && iconUri !== failedUri) {
    return (
      <img
        src={iconUri}
        alt={name}
        width={size}
        height={size}
        onError={() => setFailedUri(iconUri)}
        style={{ width: size, height: size }}
        className={cn("shrink-0 rounded-sm object-contain", className)}
      />
    );
  }

  return (
    <span
      data-testid="app-icon-fallback"
      aria-hidden="true"
      style={{ width: size, height: size }}
      className={cn(
        "inline-flex shrink-0 items-center justify-center rounded-sm",
        toneClassFor(appId),
        className,
      )}
    >
      <AppWindow className="size-3.5" />
    </span>
  );
}
