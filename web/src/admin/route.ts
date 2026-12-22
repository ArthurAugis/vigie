import { useEffect, useState } from "react";

export function navigate(path: string) {
  history.pushState(null, "", path);
  dispatchEvent(new PopStateEvent("popstate"));
  scrollTo(0, 0);
}

/** Segments after `/admin`. Links to the panel change the page without reloading it. */
export function useRoute(): string[] {
  const [path, setPath] = useState(location.pathname);
  useEffect(() => {
    const update = () => setPath(location.pathname);
    const follow = (e: MouseEvent) => {
      if (e.defaultPrevented || e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
      const link = (e.target as Element).closest("a");
      if (link?.origin !== location.origin || !/^\/admin(\/|$)/.test(link.pathname)) return;
      e.preventDefault();
      navigate(link.pathname);
    };
    addEventListener("popstate", update);
    addEventListener("click", follow);
    return () => {
      removeEventListener("popstate", update);
      removeEventListener("click", follow);
    };
  }, []);
  return path.split("/").slice(2);
}
