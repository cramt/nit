import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createRoot } from "react-dom/client";
import { MenuBar } from "./launchpad/MenuBar";
import { IconContext } from "./ui/icons";

// The menu bar icon's panel (crates/nit/src/menubar.rs), which keeps this page loaded for as long
// as nit's server runs. So it is a page of its own, with the panel and nothing else: none of the
// review's code, its services or its stores. The theme is the one the server puts in the page
// before first paint.
createRoot(document.getElementById("root") as HTMLElement).render(
  <QueryClientProvider client={new QueryClient()}>
    <IconContext.Provider value={{ size: 14 }}>
      <MenuBar />
    </IconContext.Provider>
  </QueryClientProvider>,
);
