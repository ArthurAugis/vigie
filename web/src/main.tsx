import { lazy, StrictMode, Suspense } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";

// Visitors of the public page do not download the administration panel.
const Page =
  /^\/admin(\/|$)/.test(location.pathname)
    ? lazy(() => import("./admin/Admin"))
    : lazy(() => import("./Public"));

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Suspense>
      <Page />
    </Suspense>
  </StrictMode>,
);
