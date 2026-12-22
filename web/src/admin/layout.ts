/** Categories and order of the services on a status page. */

export interface Group {
  /** Empty for the services without a category. */
  name: string;
  services: string[];
}

export interface Layout {
  days: number;
  groups: Group[];
}

/** Follows the services added to the page or removed from it, like the hub does. */
export function arrange(groups: Group[], onPage: string[]): Group[] {
  const missing = new Set(onPage);
  const arranged = groups.map((group) => ({ ...group, services: group.services.filter((id) => missing.delete(id)) }));
  arranged.find((group) => !group.name)?.services.push(...missing);
  return arranged;
}

/** Places a service in a group, before another one or at the end. */
export function place(groups: Group[], id: string, target: number, before?: string): Group[] {
  if (id === before) return groups;
  return groups.map((group, i) => {
    const services = group.services.filter((service) => service !== id);
    if (i === target) services.splice(before ? services.indexOf(before) : services.length, 0, id);
    return { ...group, services };
  });
}

/** One step up or down, through the neighbouring group at the edges. */
export function step(groups: Group[], id: string, delta: -1 | 1): Group[] {
  const current = groups.findIndex((group) => group.services.includes(id));
  const services = groups[current]?.services ?? [];
  const position = services.indexOf(id) + delta;
  if (position >= 0 && position < services.length) {
    // Downwards, it goes before the one after next.
    return place(groups, id, current, services[delta < 0 ? position : position + 1]);
  }
  const next = groups[current + delta];
  return next ? place(groups, id, current + delta, delta > 0 ? next.services[0] : undefined) : groups;
}

/** Moves an element by one position. */
export function shift<T>(items: T[], index: number, delta: -1 | 1): T[] {
  const moved = [...items];
  const [item] = moved.splice(index, 1);
  moved.splice(index + delta, 0, item!);
  return moved;
}
