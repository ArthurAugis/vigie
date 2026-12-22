import type { Service } from "../../api";

export type Kind = Service["kind"];

/** In display order. */
export const KINDS: Record<Kind, { title: string; name: string; icon: string }> = {
  http: {
    title: "Websites",
    name: "Website",
    icon: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M3 12h18M12 3c5 5 5 13 0 18M12 3c-5 5-5 13 0 18",
  },
  pterodactyl: {
    title: "Game servers",
    name: "Pterodactyl",
    icon: "M7 7h10a5 5 0 0 1 4.800 6.300l-.7 2.600a2.500 2.500 0 0 1-4.300 1L15 15H9l-1.800 1.900a2.500 2.500 0 0 1-4.300-1l-.7-2.600A5 5 0 0 1 7 7M8 9.500v3M6.500 11h3M15.500 10v.01M17.500 12v.01",
  },
  pm2: {
    title: "PM2",
    name: "PM2",
    icon: "M4 5h16v14H4zM8 10l2.500 2.500L8 15M13 15h3",
  },
  docker: {
    title: "Docker",
    name: "Docker",
    icon: "M12 3l8 4.500v9L12 21l-8-4.500v-9zM4 7.500l8 4.500 8-4.500M12 12v9",
  },
};
export const ORDER = Object.keys(KINDS) as Kind[];

export function KindIcon({ kind }: { kind: Kind }) {
  return (
    <svg
      viewBox="0 0 24 24"
      width={20}
      height={20}
      className="shrink-0 text-accent"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.75}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      <path d={KINDS[kind].icon} />
    </svg>
  );
}
